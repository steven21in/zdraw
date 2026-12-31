//! PDF files: reading them, drawing their pages, finding their words, and writing new ones
//! from pages of one or several files, with what was marked on them.
//!
//! Pages are drawn by hayro (Apache-2.0 or MIT). Writing is ours (`write`): every object a page
//! needs is copied as it is, so links, forms and pictures stay as they were.
//!
//! Places on a page are in points (1/72 inch) from its top left corner, as it shows when it
//! is opened (`Leaf::turn` comes on top of that).

mod mark;
mod words;
mod write;

pub use mark::{Mark, paint};
pub use words::{Letter, Page as Words};
pub use write::{Leaf, picture, write};

use crate::doc::Area;
use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::{Cell, RefCell};
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::object::{Array, Dict, Name, Object, String as Text};
use hayro::hayro_syntax::page::Page;
use hayro::hayro_syntax::{DecryptionError, LoadPdfError, Pdf};
use hayro::kurbo::{Affine, Point};
use hayro::vello_cpu::{Pixmap, RasterizerSettings, RenderContext, Resources, TargetInit, color::palette::css::WHITE};
use hayro::{RenderCache, RenderSettings, render_into};

/// Largest page drawn (pixels).
pub const LARGEST: usize = 20_000_000;
/// Letters and pictures of so many drawn pages are kept ready; then it starts afresh.
const KEEP: u32 = 60;

/// Why a file didn't open.
#[derive(Debug, PartialEq)]
pub enum Trouble {
    /// It needs a password (another one, if one was given).
    Locked,
    Bad(String),
}

/// An open PDF file.
pub struct Book {
    /// From `Box::into_raw`; what is borrowed from it below never leaves this struct.
    pdf: *mut Pdf,
    cache: RefCell<Option<RenderCache<'static>>>,
    drawn: Cell<u32>,
    /// It had a password.
    pub locked: bool,
    /// Draw wrote it.
    pub ours: bool,
}

impl Drop for Book {
    fn drop(&mut self) {
        // (What borrows from the file goes first.)
        self.cache.borrow_mut().take();
        // SAFETY: made by `Box::into_raw` in `open`, and nothing borrows from it any more:
        // `pdf` ties every other borrow to `self`.
        drop(unsafe { Box::from_raw(self.pdf) });
    }
}

pub fn is_pdf(d: &[u8]) -> bool {
    // (Some have a few odd bytes first.)
    d[..d.len().min(1024)].windows(5).any(|w| w == b"%PDF-")
}

impl Book {
    pub fn open(data: Vec<u8>, password: &str) -> Result<Book, Trouble> {
        let pdf = Pdf::new_with_password(data, password).map_err(|e| match e {
            LoadPdfError::Decryption(DecryptionError::PasswordProtected) => Trouble::Locked,
            LoadPdfError::Decryption(_) => Trouble::Bad(String::from("This PDF is locked in a way Draw can't open.")),
            LoadPdfError::Invalid => Trouble::Bad(String::from("This PDF is damaged and can't be read.")),
        })?;
        if pdf.pages().is_empty() {
            return Err(Trouble::Bad(String::from("This PDF has no pages.")));
        }
        let ours = catalog(&pdf).is_some_and(|c| c.contains_key(write::OURS));
        Ok(Book { pdf: Box::into_raw(Box::new(pdf)), cache: RefCell::new(None), drawn: Cell::new(0), locked: !password.is_empty(), ours })
    }

    fn pdf(&self) -> &Pdf {
        // SAFETY: it lives as long as `self` does (see `Drop`) and is never changed.
        unsafe { &*self.pdf }
    }

    pub fn pages(&self) -> usize {
        self.pdf().pages().len()
    }

    fn page(&self, k: usize) -> &Page<'_> {
        &self.pdf().pages()[k]
    }

    /// Width and height of page `k` in points.
    pub fn size(&self, k: usize) -> (f32, f32) {
        self.page(k).render_dimensions()
    }

    /// From the file's own places on page `k` to ours.
    fn to_ours(&self, k: usize) -> Affine {
        Affine::new(self.page(k).initial_transform(true).as_coeffs())
    }

    /// Page `k`, turned `turn` quarters to the right, as `w` x `h` pixels (0x00RRGGBB).
    pub fn draw(&self, k: usize, turn: u8, w: usize, h: usize) -> Vec<u32> {
        let (w, h) = (w.clamp(1, 16_000), h.clamp(1, 16_000));
        // SAFETY: only the cache keeps this longer than the call, and it goes before the file.
        let pdf: &'static Pdf = unsafe { &*self.pdf };
        let page = &pdf.pages()[k];
        let size = page.render_dimensions();
        let (tw, th) = turned(size, turn);
        let turning = Affine::new(quarter(size, turn).map(|v| v as f64));
        let at = Affine::scale_non_uniform(w as f64 / tw as f64, h as f64 / th as f64) * turning * self.to_ours(k);
        if self.drawn.replace(self.drawn.get() + 1) >= KEEP {
            self.drawn.set(0);
            self.cache.borrow_mut().take();
        }
        let mut keep = self.cache.borrow_mut();
        let cache = keep.get_or_insert_with(RenderCache::new);
        let mut ctx = RenderContext::new(w as u16, h as u16);
        render_into(page, cache, &InterpreterSettings::default(), &RenderSettings::default(), &mut ctx, at);
        ctx.flush();
        let mut map = Pixmap::new(w as u16, h as u16);
        ctx.render_with(&mut map, &mut Resources::default(), RasterizerSettings { target_init: TargetInit::Clear(WHITE), ..Default::default() });
        map.data_as_u8_slice().chunks_exact(4).map(|p| (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32).collect()
    }

    /// The marks an earlier Draw left on page `k`, to go on with.
    fn marks(&self, k: usize) -> Vec<Mark> {
        let Some(list) = self.page(k).raw().get::<Array>(b"Annots") else { return Vec::new() };
        list.iter::<Dict>().filter_map(|a| Mark::from_file(core::str::from_utf8(a.get::<Text>(write::MARK)?.as_bytes()).ok()?)).collect()
    }

    /// The file's own title.
    pub fn title(&self) -> Option<String> {
        let t = self.pdf().metadata().title.as_ref()?;
        let t = words::text(t);
        let t = t.trim();
        (!t.is_empty()).then(|| String::from(t))
    }

    /// Where a link at (x, y) of page `k` leads.
    pub fn link(&self, k: usize, x: f32, y: f32) -> Option<Link> {
        let page = self.page(k);
        let p = self.to_ours(k).inverse() * Point::new(x as f64, y as f64);
        let list = page.raw().get::<Array>(b"Annots")?;
        for a in list.iter::<Dict>() {
            if a.get::<Name>(b"Subtype").as_deref() != Some(b"Link") {
                continue;
            }
            let Some(r) = a.get::<Array>(b"Rect").map(|r| r.iter::<f32>().map(f64::from).collect::<Vec<_>>()).filter(|r| r.len() == 4) else { continue };
            if p.x < r[0].min(r[2]) || p.x > r[0].max(r[2]) || p.y < r[1].min(r[3]) || p.y > r[1].max(r[3]) {
                continue;
            }
            let act = a.get::<Dict>(b"A");
            if let Some(u) = act.as_ref().and_then(|a| a.get::<Text>(b"URI")) {
                return Some(Link::Out(words::text(u.as_bytes())));
            }
            let to = a.get::<Object>(b"Dest").or_else(|| act?.get::<Object>(b"D"))?;
            return self.place(to, 0).map(Link::Page);
        }
        None
    }

    /// The page a destination names.
    fn place(&self, to: Object<'_>, deep: u8) -> Option<usize> {
        if deep > 4 {
            return None;
        }
        match to {
            Object::Array(a) => {
                let first = a.raw_iter().next()?;
                match first.as_obj_ref() {
                    Some(r) => self.pdf().pages().iter().position(|p| p.raw().obj_id().is_some_and(|i| (i.obj_number, i.gen_number) == (r.obj_number, r.gen_number))),
                    None => a.iter::<u32>().next().map(|n| n as usize).filter(|&n| n < self.pages()),
                }
            }
            Object::Dict(d) => self.place(d.get::<Object>(b"D")?, deep + 1),
            Object::Name(n) => self.place(catalog(self.pdf())?.get::<Dict>(b"Dests")?.get::<Object>(&*n)?, deep + 1),
            Object::String(s) => {
                let root = catalog(self.pdf())?.get::<Dict>(b"Names")?.get::<Dict>(b"Dests")?;
                self.place(named(&root, s.as_bytes(), 0)?, deep + 1)
            }
            _ => None,
        }
    }

    /// The words on page `k`.
    pub fn words(&self, k: usize) -> Words {
        words::read(self, k)
    }
}

pub enum Link {
    Page(usize),
    /// An address outside the file.
    Out(String),
}

fn catalog(pdf: &Pdf) -> Option<Dict<'_>> {
    pdf.xref().get::<Dict>(pdf.xref().root_id())
}

/// What `key` stands for in a tree of names.
fn named<'a>(node: &Dict<'a>, key: &[u8], deep: u8) -> Option<Object<'a>> {
    if let Some(list) = node.get::<Array>(b"Names") {
        let all: Vec<Object> = list.iter::<Object>().collect();
        return all.chunks_exact(2).find(|p| matches!(&p[0], Object::String(s) if s.as_bytes() == key)).map(|p| p[1].clone());
    }
    if deep > 12 {
        return None;
    }
    node.get::<Array>(b"Kids")?.iter::<Dict>().find_map(|k| named(&k, key, deep + 1))
}

/// Open a file for the window: the book, and each page's marks from an earlier time (they are
/// taken out of the book, so that they can be changed again).
pub fn open(data: Vec<u8>, password: &str) -> Result<(Book, Vec<Vec<Mark>>), Trouble> {
    let mut b = Book::open(data, password)?;
    let marks: Vec<Vec<Mark>> = (0..b.pages()).map(|k| b.marks(k)).collect();
    if marks.iter().any(|m| !m.is_empty()) {
        let leaves: Vec<Leaf> = (0..b.pages()).map(|page| Leaf { book: &b, page, turn: 0, marks: &[] }).collect();
        let bare = write(&leaves, Some(&b));
        let locked = b.locked;
        b = Book::open(bare, "")?;
        b.locked = locked;
    }
    Ok((b, marks))
}

/// The first page, small, for lists of files.
pub fn small(d: &[u8], w: usize, h: usize) -> Option<crate::file::Picture> {
    if !is_pdf(d) {
        return None;
    }
    let b = Book::open(d.to_vec(), "").ok()?;
    let (w, h) = fitted(b.size(0), w, h);
    Some(crate::file::Picture::new(w, h, b.draw(0, 0, w, h).into_iter().map(|p| p | 0xFF00_0000).collect()))
}

/// The largest size like `size` that fits into `w` x `h`.
pub fn fitted(size: (f32, f32), w: usize, h: usize) -> (usize, usize) {
    let k = (w as f32 / size.0).min(h as f32 / size.1);
    (((size.0 * k) as usize).max(1), ((size.1 * k) as usize).max(1))
}

/// A page's size after `turn` quarters.
pub fn turned(size: (f32, f32), turn: u8) -> (f32, f32) {
    if turn & 1 == 1 { (size.1, size.0) } else { size }
}

/// How places on a page of `size` move when it is turned `turn` quarters to the right:
/// x' = ax + cy + e, y' = bx + dy + f.
pub fn quarter(size: (f32, f32), turn: u8) -> [f32; 6] {
    let (w, h) = size;
    match turn & 3 {
        0 => [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        1 => [0.0, 1.0, -1.0, 0.0, h, 0.0],
        2 => [-1.0, 0.0, 0.0, -1.0, w, h],
        _ => [0.0, -1.0, 1.0, 0.0, 0.0, w],
    }
}

/// (x, y) of a page of `size`, where it is after `turn` quarters.
pub fn turn(size: (f32, f32), turn: u8, (x, y): (f32, f32)) -> (f32, f32) {
    let m = quarter(size, turn);
    (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
}

/// And back.
pub fn unturn(size: (f32, f32), t: u8, p: (f32, f32)) -> (f32, f32) {
    turn(turned(size, t), (4 - (t & 3)) & 3, p)
}

/// The box [left, top, right, bottom] after `t` quarters.
pub fn turn_box(size: (f32, f32), t: u8, b: [f32; 4]) -> [f32; 4] {
    let (p, q) = (turn(size, t, (b[0], b[1])), turn(size, t, (b[2], b[3])));
    [p.0.min(q.0), p.1.min(q.1), p.0.max(q.0), p.1.max(q.1)]
}

/// The whole pixels a box covers.
fn pixels(b: [f32; 4]) -> Area {
    Area::new(libm::floorf(b[0]) as i32, libm::floorf(b[1]) as i32, libm::ceilf(b[2]) as i32, libm::ceilf(b[3]) as i32)
}
