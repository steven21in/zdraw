//! PDF files in the window: reading (scrolling, zooming, finding and copying words), marking
//! (highlighter, pen, text), and the pages side by side: turning, moving, deleting, adding
//! those of other files and pictures, and saving some of them as a file of their own.

use super::*;
use crate::field::{Edit, Field, NoClip, To};
use crate::pdf::{self, Book, Leaf, Link, Mark, Trouble, Words};
use crate::text::{Align, Text};
use alloc::boxed::Box;
use alloc::rc::Rc;
use core::ops::Range;

/// What was touched while a PDF is open.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum P {
    /// Reading (false) or the pages side by side.
    Pages(bool),
    Tool(T),
    Color(u8),
    Width(u8),
    /// The small pages at the right, one of them.
    Strip,
    Thumb(u16),
    /// The search.
    Find,
    FindBox,
    FindNext(bool),
    FindClose,
    /// The selected words.
    Copy,
    Light,
    TypeDone,
    /// A page among the others, and what is behind them.
    Cell(u16),
    Grid,
    Turn(bool),
    Shift(bool),
    Delete,
    Add,
    Extract,
    ToPicture,
    All,
    /// The password sheet.
    Password,
    Unlock,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum T {
    Hand,
    Select,
    Light,
    Pen,
    Text,
    Rub,
}

#[rustfmt::skip]
const TOOLS: [(Icon, T, &str); 6] = [
    (Icon::Hand, T::Hand, "Read and follow links"), (Icon::Beam, T::Select, "Select words"), (Icon::Marker, T::Light, "Highlight"),
    (Icon::Pen, T::Pen, "Pen"), (Icon::Text, T::Text, "Add text"), (Icon::Eraser, T::Rub, "Erase what was added"),
];
/// Colours of the highlighter, and of pen and text.
const LIGHTS: [u32; 4] = [0xFFEE58, 0xA5E887, 0x9AD8FF, 0xFFB3D1];
const INKS: [u32; 4] = [0x202020, 0xD93025, 0x1A5FD0, 0x188038];
/// Pen widths and letter heights (points).
const WIDTHS: [f32; 3] = [1.5, 3.0, 7.0];
const LETTERS: [(&str, f32); 3] = [("Small", 14.0), ("Medium", 22.0), ("Large", 36.0)];

/// Around the pages, and between them.
const PAD: i32 = 20;
const STRIP: i32 = 200;
const THUMB_H: i32 = 236;
/// A page among the others: its cell, and the picture's most.
const CELL: (i32, i32) = (216, 290);
const PIC: (i32, i32) = (184, 230);
/// Pixels of one drawn page at most, and of all kept.
const SHARP: usize = 12_000_000;
const KEPT: usize = 32_000_000;
const ZOOMS: (f32, f32) = (0.1, 10.0);
const STEPS: usize = 100;

/// A page of the file as it will be saved.
#[derive(Clone)]
struct Item {
    book: Rc<Book>,
    page: usize,
    turn: u8,
    marks: Rc<Vec<Mark>>,
}

impl Item {
    fn same(&self, o: &Item) -> bool {
        self.looks(o) && Rc::ptr_eq(&self.marks, &o.marks)
    }

    /// The same page, whatever is marked on it.
    fn looks(&self, o: &Item) -> bool {
        Rc::ptr_eq(&self.book, &o.book) && (self.page, self.turn) == (o.page, o.turn)
    }

    fn own(&self) -> (f32, f32) {
        self.book.size(self.page)
    }

    fn size(&self) -> (f32, f32) {
        pdf::turned(self.own(), self.turn)
    }
}

fn same(a: &[Item], b: &[Item]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|p| p.0.same(p.1))
}

/// A drawn page.
struct Shot {
    of: Item,
    w: usize,
    h: usize,
    px: Vec<u32>,
    used: u64,
}

#[derive(Clone, Copy, PartialEq)]
enum Fit {
    Width,
    Page,
    Free,
}

/// Words being typed on a page.
struct Typing {
    item: usize,
    text: Text,
    turn: u8,
    before: Vec<Item>,
}

/// A mark being drawn on a page (in its own places).
enum Draft {
    Ink(usize, Vec<(f32, f32)>),
    /// Highlighting a box where there are no words.
    Box(usize, (f32, f32), (f32, f32)),
    /// Moving words: page, mark, where the finger was.
    Move(usize, usize, (f32, f32)),
}

pub(super) struct Reader {
    main: Rc<Book>,
    items: Vec<Item>,
    /// As in the file.
    filed: Vec<Item>,
    undo: Vec<Vec<Item>>,
    redo: Vec<Vec<Item>>,
    pages: bool,
    tool: T,
    light: usize,
    ink: usize,
    width: usize,
    letters: usize,
    /// Pixels a point, and how far it is scrolled.
    zoom: f32,
    x: f32,
    y: f32,
    fit: Fit,
    strip: bool,
    strip_y: i32,
    grid_y: i32,
    /// Scrolling on by itself: pixels a millisecond, and when it moved last.
    speed: f32,
    moved: u64,
    flung: bool,
    /// Selected letters: page, first touched, last touched.
    select: Option<(usize, usize, usize)>,
    draft: Option<Draft>,
    typing: Option<Typing>,
    /// The state before what is being erased or moved.
    before: Option<Vec<Item>>,
    tapped: (u64, i32, i32),
    chosen: Vec<bool>,
    /// The chosen pages are being moved: before which one they go.
    drag: Option<usize>,
    pub(super) adding: bool,
    finding: bool,
    find: Field,
    /// Pages still to look at, places found (page and boxes), and the one shown.
    look: Range<usize>,
    found: Vec<(usize, Vec<[f32; 4]>)>,
    at: Option<usize>,
    words: Vec<(Item, Rc<Words>)>,
    shots: Vec<Shot>,
    clock: u64,
}

/// A PDF waiting for its password.
pub(super) struct Locked {
    name: String,
    data: Vec<u8>,
    ours: bool,
    add: bool,
    row: usize,
    wrong: bool,
    field: Field,
}

/// The size a page is drawn at to be shown `w` x `h`.
fn sharp(w: i32, h: i32) -> (usize, usize) {
    let (w, h) = (w.max(1) as usize, h.max(1) as usize);
    if w * h <= SHARP {
        return (w, h);
    }
    let k = libm::sqrtf(SHARP as f32 / (w as f32 * h as f32));
    ((w as f32 * k) as usize, (h as f32 * k) as usize)
}

fn blit(c: &mut Canvas, r: Rect, px: &[u32], w: usize, h: usize) {
    let a = r.area().and(c.limit).and(Area::new(0, 0, c.w as i32, c.h as i32));
    if a.empty() {
        return;
    }
    let same = (w, h) == (r.w as usize, r.h as usize);
    let xs: Vec<usize> = if same { Vec::new() } else { (a.x0..a.x1).map(|x| (((x - r.x) as usize * 2 + 1) * w / (2 * r.w as usize)).min(w - 1)).collect() };
    for y in a.y0..a.y1 {
        let out = &mut c.px[y as usize * c.w + a.x0 as usize..][..(a.x1 - a.x0) as usize];
        let row = (((y - r.y) as usize * 2 + 1) * h / (2 * r.h as usize)).min(h - 1);
        let from = &px[row * w..][..w];
        if same {
            out.copy_from_slice(&from[(a.x0 - r.x) as usize..][..out.len()]);
        } else {
            out.iter_mut().zip(&xs).for_each(|(o, &x)| *o = from[x]);
        }
    }
}

fn hue_box(c: &mut Canvas, r: Rect, t: &str, s: bool) {
    c.round(r, 12, if s { BLUE } else { BTN });
    c.label(r, t, 24, false, TEXT);
}

impl Reader {
    fn new(book: Book, marks: Vec<Vec<Mark>>, wide: bool) -> Reader {
        let main = Rc::new(book);
        let items = Reader::items_of(&main, marks);
        Reader {
            main,
            filed: items.clone(),
            chosen: vec![false; items.len()],
            items,
            undo: Vec::new(),
            redo: Vec::new(),
            pages: false,
            tool: T::Hand,
            light: 0,
            ink: 1,
            width: 1,
            letters: 0,
            zoom: 1.0,
            x: 0.0,
            y: 0.0,
            fit: Fit::Width,
            strip: wide,
            strip_y: 0,
            grid_y: 0,
            speed: 0.0,
            moved: 0,
            flung: false,
            select: None,
            draft: None,
            typing: None,
            before: None,
            tapped: (0, 0, 0),
            drag: None,
            adding: false,
            finding: false,
            find: Field::default(),
            look: 0..0,
            found: Vec::new(),
            at: None,
            words: Vec::new(),
            shots: Vec::new(),
            clock: 0,
        }
    }

    fn items_of(book: &Rc<Book>, marks: Vec<Vec<Mark>>) -> Vec<Item> {
        marks.into_iter().enumerate().map(|(page, m)| Item { book: book.clone(), page, turn: 0, marks: Rc::new(m) }).collect()
    }

    pub(super) fn dirty(&self) -> bool {
        !same(&self.items, &self.filed) || self.typing.as_ref().is_some_and(|t| !t.text.words.trim().is_empty())
    }

    // ---- where things are ----

    /// The pages in the window, reading.
    fn rects(&self, s: Rect) -> Vec<Rect> {
        let px = |v: f32| (libm::roundf(v * self.zoom) as i32).max(1);
        let sizes: Vec<(i32, i32)> = self.items.iter().map(|i| i.size()).map(|z| (px(z.0), px(z.1))).collect();
        let wide = sizes.iter().map(|z| z.0).max().unwrap_or(1);
        let mut y = s.y + PAD - self.y as i32;
        sizes
            .into_iter()
            .map(|(w, h)| {
                let x = if wide + 2 * PAD <= s.w { s.x + (s.w - w) / 2 } else { s.x + PAD + (wide - w) / 2 - self.x as i32 };
                y += h + PAD;
                Rect::new(x, y - h - PAD, w, h)
            })
            .collect()
    }

    fn hold(&mut self, s: Rect) {
        let r = self.rects(s);
        let wide = r.iter().map(|r| r.w).max().unwrap_or(1);
        let high = r.last().map_or(0, |l| l.y + l.h - r[0].y) + 2 * PAD;
        self.x = self.x.clamp(0.0, (wide + 2 * PAD - s.w).max(0) as f32);
        let most = (high - s.h).max(0) as f32;
        if self.flung && (self.y <= 0.0 || self.y >= most) {
            self.flung = false;
        }
        self.y = self.y.clamp(0.0, most);
    }

    /// The page being read.
    fn current(&self, s: Rect) -> usize {
        let line = s.y + s.h / 3;
        self.rects(s).iter().rposition(|r| r.y <= line).unwrap_or(0)
    }

    /// Zoom to `z` with what is at (x, y) staying there.
    fn zoom_to(&mut self, z: f32, x: f32, y: f32, s: Rect) {
        let r = self.rects(s);
        let k = r.iter().rposition(|r| r.y as f32 <= y).unwrap_or(0);
        let (fx, fy) = ((x - r[k].x as f32) / r[k].w as f32, (y - r[k].y as f32) / r[k].h as f32);
        self.zoom = z.clamp(ZOOMS.0, ZOOMS.1);
        let q = self.rects(s)[k];
        self.x += q.x as f32 + fx * q.w as f32 - x;
        self.y += q.y as f32 + fy * q.h as f32 - y;
        self.hold(s);
    }

    /// As wide as fits, or a whole page, at the page being read.
    fn refit(&mut self, s: Rect) {
        if self.fit == Fit::Free {
            return self.hold(s);
        }
        let k = self.current(s);
        let r = self.rects(s)[k];
        let far = ((s.y + PAD - r.y) as f32 / r.h as f32).max(0.0);
        let room = ((s.w - 2 * PAD).max(50) as f32, (s.h - 2 * PAD).max(50) as f32);
        let z = self.items[k].size();
        let wide = self.items.iter().map(|i| i.size().0).fold(1.0, f32::max);
        // (A page that lies on its side shows whole.)
        let all = (room.0 / z.0).min(room.1 / z.1);
        self.zoom = if self.fit == Fit::Page { all } else if z.0 > z.1 { all.max(room.0 / wide * 0.6).min(room.0 / wide) } else { room.0 / wide }.clamp(ZOOMS.0, ZOOMS.1);
        let q = self.rects(s)[k];
        self.y += (q.y - s.y - PAD) as f32 + far * q.h as f32;
        self.hold(s);
    }

    fn go(&mut self, k: usize, s: Rect) {
        self.flung = false;
        self.y += (self.rects(s)[k.min(self.items.len() - 1)].y - s.y - PAD) as f32;
        self.hold(s);
    }

    /// The page at (x, y) of the window, and where on it (its own places).
    fn on_page(&self, x: i32, y: i32, s: Rect) -> Option<(usize, (f32, f32))> {
        let r = self.rects(s);
        let k = r.iter().position(|r| r.grow(PAD / 2).has(x, y))?;
        Some((k, self.place(k, r[k], x, y)))
    }

    fn place(&self, k: usize, r: Rect, x: i32, y: i32) -> (f32, f32) {
        let i = &self.items[k];
        pdf::unturn(i.own(), i.turn, ((x - r.x) as f32 / self.zoom, (y - r.y) as f32 / self.zoom))
    }

    /// A box on page `k` in the window, where that page is at `r`.
    fn shown(&self, k: usize, r: Rect, b: [f32; 4]) -> Rect {
        let i = &self.items[k];
        let b = pdf::turn_box(i.own(), i.turn, b).map(|v| v * self.zoom);
        Rect::new(r.x + b[0] as i32, r.y + b[1] as i32, (b[2] - b[0]) as i32 + 1, (b[3] - b[1]) as i32 + 1)
    }

    /// The cell of page `k` among the others, and how many go in a row.
    fn cell(&self, k: usize, s: Rect) -> Rect {
        let n = self.columns(s);
        let left = s.x + (s.w - n * CELL.0) / 2;
        Rect::new(left + k as i32 % n * CELL.0, s.y + 12 + k as i32 / n * CELL.1 - self.grid_y, CELL.0, CELL.1)
    }

    fn columns(&self, s: Rect) -> i32 {
        ((s.w - 20) / CELL.0).max(1)
    }

    fn hold_grid(&mut self, s: Rect) {
        let rows = (self.items.len() as i32 + self.columns(s) - 1) / self.columns(s);
        // (Room for the bar below.)
        let most = (rows * CELL.1 + 24 + 100 - s.h).max(0);
        if self.flung && (self.grid_y <= 0 || self.grid_y >= most) {
            self.flung = false;
        }
        self.grid_y = self.grid_y.clamp(0, most);
    }

    fn strip_rect(&self, s: Rect) -> Rect {
        Rect::new(s.x + s.w, s.y, STRIP, s.h)
    }

    fn scroll(&mut self, dx: f32, dy: f32, s: Rect) {
        if self.pages {
            self.grid_y += libm::roundf(dy) as i32;
            self.hold_grid(s);
        } else {
            self.x += dx;
            self.y += dy;
            self.hold(s);
        }
    }

    // ---- drawn pages ----

    fn shot(&self, i: &Item, w: usize, h: usize) -> Option<usize> {
        self.shots.iter().position(|t| (t.w, t.h) == (w, h) && t.of.same(i))
    }

    fn draw_page(&mut self, c: &mut Canvas, r: Rect, k: usize) {
        self.clock += 1;
        let (w, h) = sharp(r.w, r.h);
        let i = &self.items[k];
        let best = self.shot(i, w, h).or_else(|| {
            // Until it is drawn: another size of it, else as it was before a change.
            let near = |same: bool| self.shots.iter().enumerate().filter(|t| if same { t.1.of.same(i) } else { t.1.of.looks(i) }).max_by_key(|t| t.1.w).map(|t| t.0);
            near(true).or_else(|| near(false))
        });
        match best {
            Some(n) => {
                self.shots[n].used = self.clock;
                let t = &self.shots[n];
                blit(c, r, &t.px, t.w, t.h);
            }
            None => c.fill_own(r, 0xFFFFFF),
        }
    }

    /// The next page to draw: those in view first. `s`: the stage; `hurry`: only ones that
    /// show nothing yet.
    fn wanted(&self, s: Rect, hurry: bool) -> Option<(usize, usize, usize)> {
        let need = |k: usize, w: i32, h: i32| {
            let (w, h) = sharp(w, h);
            let i = &self.items[k];
            let missing = if hurry { !self.shots.iter().any(|t| t.of.looks(i)) } else { self.shot(i, w, h).is_none() };
            missing.then_some((k, w, h))
        };
        let seen = |r: &Rect, all: Rect| r.y < all.y + all.h && r.y + r.h > all.y;
        let small = |k: usize, w: i32, h: i32| pdf::fitted(self.items[k].size(), w as usize, h as usize);
        if self.pages {
            return (0..self.items.len()).filter(|&k| seen(&self.cell(k, s), s)).find_map(|k| {
                let (w, h) = small(k, PIC.0, PIC.1);
                need(k, w as i32, h as i32)
            });
        }
        let r = self.rects(s);
        let on: Vec<usize> = (0..r.len()).filter(|&k| seen(&r[k], s)).collect();
        on.iter()
            .find_map(|&k| need(k, r[k].w, r[k].h))
            .or_else(|| {
                let t = self.strip_rect(s);
                let near = |k: &usize| self.strip && seen(&self.thumb(*k, t), t);
                (0..self.items.len()).filter(near).find_map(|k| {
                    let (w, h) = small(k, STRIP - 48, THUMB_H - 44);
                    need(k, w as i32, h as i32)
                })
            })
            .or_else(|| {
                // The next page, for turning to it at once (large ones would push each other out).
                let k = on.last()? + 1;
                let q = r.get(k)?;
                if hurry || q.w as usize * q.h as usize > KEPT / 6 { None } else { need(k, q.w, q.h) }
            })
    }

    fn thumb(&self, k: usize, t: Rect) -> Rect {
        Rect::new(t.x, t.y + 8 + k as i32 * THUMB_H - self.strip_y, t.w, THUMB_H)
    }

    fn render(&mut self, k: usize, w: usize, h: usize) {
        let i = self.items[k].clone();
        let mut px = i.book.draw(i.page, i.turn, w, h);
        pdf::paint(&i.marks, &mut px, w, i.own(), i.turn);
        // (Old looks of it, and what wasn't seen for longest, make room.)
        self.shots.retain(|t| !(t.of.looks(&i) && (t.w, t.h) == (w, h)));
        let mut all: usize = self.shots.iter().map(|t| t.px.len()).sum::<usize>() + px.len();
        while all > KEPT {
            let Some(n) = self.shots.iter().enumerate().min_by_key(|t| t.1.used).map(|t| t.0) else { break };
            all -= self.shots.remove(n).px.len();
        }
        self.clock += 1;
        self.shots.push(Shot { of: i, w, h, px, used: self.clock });
    }

    fn words(&mut self, k: usize) -> Rc<Words> {
        let i = &self.items[k];
        // (Words are the same however the page is turned.)
        if let Some(w) = self.words.iter().find(|w| Rc::ptr_eq(&w.0.book, &i.book) && w.0.page == i.page) {
            return w.1.clone();
        }
        let w = Rc::new(i.book.words(i.page));
        if self.words.len() > 40 {
            self.words.remove(0);
        }
        self.words.push((i.clone(), w.clone()));
        w
    }

    // ---- changes ----

    /// What follows is one step to undo.
    fn step(&mut self) {
        let now = self.items.clone();
        self.stepped(now);
    }

    fn stepped(&mut self, before: Vec<Item>) {
        self.undo.push(before);
        if self.undo.len() > STEPS {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// Other pages than before: what counted them starts afresh.
    fn repaged(&mut self, s: Rect) {
        if self.chosen.len() != self.items.len() {
            self.chosen = vec![false; self.items.len()];
        }
        self.select = None;
        self.hold(s);
        self.hold_grid(s);
        self.search();
    }

    fn back(&mut self, redo: bool, s: Rect) -> bool {
        let from = if redo { &mut self.redo } else { &mut self.undo };
        let Some(was) = from.pop() else { return false };
        let now = core::mem::replace(&mut self.items, was);
        if redo { self.undo.push(now) } else { self.redo.push(now) }
        self.repaged(s);
        true
    }

    fn add_mark(&mut self, k: usize, m: Mark) {
        let was = self.items[k].clone();
        let mut all = (*was.marks).clone();
        all.push(m);
        self.items[k].marks = Rc::new(all);
        // Its pictures get it right away.
        let i = self.items[k].clone();
        for t in self.shots.iter_mut().filter(|t| t.of.same(&was)) {
            pdf::paint(&i.marks[i.marks.len() - 1..], &mut t.px, t.w, i.own(), i.turn);
            t.of = i.clone();
        }
    }

    fn remove_mark(&mut self, k: usize, n: usize) -> Mark {
        let mut all = (*self.items[k].marks).clone();
        let m = all.remove(n);
        self.items[k].marks = Rc::new(all);
        m
    }

    fn typing_done(&mut self) {
        let Some(t) = self.typing.take() else { return };
        if !t.text.words.trim().is_empty() {
            self.add_mark(t.item, Mark::Words { text: t.text, turn: t.turn });
        }
        if !same(&t.before, &self.items) {
            self.stepped(t.before);
        }
    }

    /// The chosen pages (reading: the one on screen).
    fn picked(&self, s: Rect) -> Vec<usize> {
        if self.pages { (0..self.items.len()).filter(|&k| self.chosen[k]).collect() } else { vec![self.current(s)] }
    }

    /// The chosen pages go before page `to`.
    fn put(&mut self, to: usize) {
        let (mut head, mut mid, mut tail) = (Vec::new(), Vec::new(), Vec::new());
        for (k, i) in self.items.iter().enumerate() {
            if self.chosen[k] { &mut mid } else if k < to { &mut head } else { &mut tail }.push(i.clone());
        }
        let first = head.len();
        let n = mid.len();
        head.append(&mut mid);
        head.append(&mut tail);
        if !same(&head, &self.items) {
            self.step();
            self.items = head;
        }
        self.chosen = (0..self.items.len()).map(|k| k >= first && k < first + n).collect();
    }

    // ---- searching ----

    fn search(&mut self) {
        self.found.clear();
        self.at = None;
        self.look = if self.finding && !self.find.trim().is_empty() { 0..self.items.len() } else { 0..0 };
    }

    /// Look at one more page. `s`: where the pages show.
    fn search_on(&mut self, s: Rect) {
        let Some(k) = self.look.next() else { return };
        let w = self.words(k);
        for r in w.find(&self.find) {
            self.found.push((k, w.boxes(r)));
        }
        // The first one from here on comes into view.
        if self.at.is_none() {
            let here = self.current(s);
            let last = self.look.is_empty();
            if let Some(n) = self.found.iter().position(|f| f.0 >= here).or((last && !self.found.is_empty()).then_some(0)) {
                self.show_found(n, s);
            }
        }
    }

    fn show_found(&mut self, n: usize, s: Rect) {
        self.at = Some(n);
        self.flung = false;
        let (k, b) = (self.found[n].0, self.found[n].1.first().copied());
        let r = self.rects(s)[k];
        let q = b.map_or(r, |b| self.shown(k, r, b));
        if q.y < s.y + 90 || q.y + q.h > s.y + s.h - 60 {
            self.y += (q.y - s.y - s.h / 3) as f32;
        }
        if q.x < s.x || q.x + q.w > s.x + s.w {
            self.x += (q.x - s.x - s.w / 3) as f32;
        }
        self.hold(s);
    }

    fn selected(&self) -> Option<(usize, Range<usize>)> {
        self.select.map(|(k, a, b)| (k, a.min(b)..a.max(b) + 1))
    }
}

impl App {
    // ---- opening ----

    /// Open a PDF file. `row`: what to call it to the desktop.
    pub(super) fn pdf_load(&mut self, host: &mut dyn Host, name: String, data: Vec<u8>, ours: bool, row: usize, password: &str) -> bool {
        // (Kept until it is known that no password is needed.)
        let copy = data.clone();
        match pdf::open(data, password) {
            Ok((book, marks)) => {
                self.set_doc(Doc::blank(16, 16, 0xFFFFFF), name.clone(), false);
                self.saved = (ours && book.ours && !book.locked).then_some(name);
                self.filed = Filed::Yes;
                self.editing = false;
                self.pdf = Some(Box::new(Reader::new(book, marks, self.w >= 1100)));
                self.making.keys = true;
                self.pdf_fit();
                host.opened(row);
                true
            }
            Err(Trouble::Locked) => {
                self.locked = Some(Box::new(Locked { name, data: copy, ours, add: false, row, wrong: !password.is_empty(), field: Field::new(120).secret() }));
                self.making.keys = true;
                self.sheet = Sheet::Password;
                self.stale_all = true;
                false
            }
            Err(Trouble::Bad(e)) => {
                let now = host.clock();
                self.say(e, now);
                false
            }
        }
    }

    /// Pages of another file (or a picture) for the open one.
    pub(super) fn pdf_add(&mut self, host: &mut dyn Host, name: String, data: Vec<u8>, password: &str) {
        let s = self.stage();
        let r = if pdf::is_pdf(&data) {
            let copy = data.clone();
            match pdf::open(data, password) {
                Err(Trouble::Locked) => {
                    self.locked = Some(Box::new(Locked { name, data: copy, ours: false, add: true, row: 0, wrong: !password.is_empty(), field: Field::new(120).secret() }));
                    self.making.keys = true;
                    self.sheet = Sheet::Password;
                    self.stale_all = true;
                    return;
                }
                Err(Trouble::Bad(e)) => Err(e),
                Ok(b) => Ok(b),
            }
        } else {
            let doc = if ora::is_ora(&data) { ora::read(&data) } else if psd::is_psd(&data) { psd::read(&data).map(|o| o.doc) } else { file::read(&data).map(|p| Doc::from_picture(&p)) };
            doc.and_then(|d| pdf::picture(&d)).and_then(|d| Book::open(d, "").map(|b| (b, vec![Vec::new()])).map_err(|_| String::from("The picture could not be added.")))
        };
        let now = host.clock();
        let Some(p) = self.pdf.as_mut() else { return };
        match r {
            Ok((book, marks)) => {
                let n = marks.len();
                let at = p.chosen.iter().rposition(|c| *c).map_or(p.items.len(), |k| k + 1);
                let new = Reader::items_of(&Rc::new(book), marks);
                p.step();
                p.items.splice(at..at, new);
                p.chosen = (0..p.items.len()).map(|k| k >= at && k < at + n).collect();
                p.pages = true;
                p.repaged(s);
                let c = p.cell(at, s);
                p.grid_y += c.y - s.y - 40;
                p.hold_grid(s);
                self.say(if n == 1 { String::from("Added 1 page") } else { format!("Added {n} pages") }, now);
            }
            Err(e) => self.say(e, now),
        }
        self.stale_all = true;
    }

    fn unlock(&mut self, host: &mut dyn Host) {
        let Some(l) = self.locked.take() else { return };
        self.sheet = Sheet::None;
        let l = *l;
        if l.add { self.pdf_add(host, l.name, l.data, &l.field) } else { let _ = self.pdf_load(host, l.name, l.data, l.ours, l.row, &l.field); }
        self.stale_all = true;
    }

    // ---- saving ----

    /// `new`: as another file than before.
    pub(super) fn pdf_save(&mut self, host: &mut dyn Host, new: bool) -> bool {
        self.busy(host, "Saving...");
        let Some(p) = self.pdf.as_mut() else { return false };
        p.typing_done();
        let leaves: Vec<Leaf> = p.items.iter().map(|i| Leaf { book: &i.book, page: i.page, turn: i.turn, marks: &i.marks }).collect();
        let data = pdf::write(&leaves, Some(&p.main));
        drop(leaves);
        let stem = self.name.rsplit_once('.').map_or(self.name.as_str(), |n| n.0);
        let (name, again) = match &self.saved {
            Some(n) if !new => (n.clone(), true),
            // (The file that was opened is never written over.)
            _ => (format!("{stem}{}.pdf", if p.main.ours || stem.ends_with(" edited") { "" } else { " edited" }), false),
        };
        let r = host.save(&name, again, &data);
        let now = host.clock();
        self.stale_all = true;
        match r {
            Ok((n, folder)) => {
                p.filed = p.items.clone();
                let open = if p.items.iter().any(|i| i.book.locked) { ". It opens without a password" } else { "" };
                self.filed = Filed::Yes;
                self.say(format!("Saved as {n} in {folder}{open}"), now);
                self.saved = Some(n);
                true
            }
            Err(e) => {
                self.say(format!("Not saved: {e}"), now);
                false
            }
        }
    }

    /// The chosen pages as a file of their own.
    fn extract(&mut self, host: &mut dyn Host) {
        let s = self.stage();
        let Some(p) = self.pdf.as_ref() else { return };
        let which = p.picked(s);
        let now = host.now();
        if which.is_empty() {
            return self.say(String::from("Tap the pages to save first"), now);
        }
        let leaves: Vec<Leaf> = which.iter().map(|&k| &p.items[k]).map(|i| Leaf { book: &i.book, page: i.page, turn: i.turn, marks: &i.marks }).collect();
        let data = pdf::write(&leaves, None);
        // "page 3", "pages 2-5", or how many when they aren't in a row.
        let (a, b) = (which[0] + 1, which[which.len() - 1] + 1);
        let what = if a == b { format!("page {a}") } else if b - a + 1 == which.len() { format!("pages {a}-{b}") } else { format!("{} pages", which.len()) };
        let stem = self.name.rsplit_once('.').map_or(self.name.as_str(), |n| n.0);
        let r = host.save(&format!("{stem} {what}.pdf"), false, &data);
        let now = host.clock();
        match r {
            Ok((n, folder)) => {
                // (The desktop takes the last file saved for the open one.)
                self.filed = Filed::No;
                self.say(format!("Saved as {n} in {folder}"), now);
            }
            Err(e) => self.say(format!("Not saved: {e}"), now),
        }
    }

    /// Page `k` becomes a picture to paint on; the PDF is closed.
    pub(super) fn pdf_picture(&mut self, host: &mut dyn Host, k: usize) {
        self.busy(host, "Making a picture...");
        let Some(p) = self.pdf.take() else { return };
        let Some(i) = p.items.get(k) else { return };
        let (w, h) = pdf::fitted(i.size(), 2600, 2600);
        let mut px = i.book.draw(i.page, i.turn, w, h);
        pdf::paint(&i.marks, &mut px, w, i.own(), i.turn);
        px.iter_mut().for_each(|p| *p |= 0xFF00_0000);
        let stem = self.name.rsplit_once('.').map_or(self.name.as_str(), |n| n.0);
        let name = format!("{stem} page {}", k + 1);
        self.set_doc(Doc::from_pixels(w, h, &px), name, false);
        (self.saved, self.filed) = (None, Filed::No);
    }

    // ---- fingers ----

    fn pdf_fit(&mut self) {
        let s = self.stage();
        if let Some(p) = self.pdf.as_mut() {
            p.refit(s);
            p.hold_grid(s);
        }
        self.stale_all = true;
    }

    pub(super) fn pdf_go(&mut self, k: usize) {
        let s = self.stage();
        if let Some(p) = self.pdf.as_mut() {
            p.go(k, s);
        }
    }

    pub(super) fn pdf_resized(&mut self) {
        self.pdf_fit();
    }

    pub(super) fn pdf_down(&mut self, host: &mut dyn Host, slot: u32, x: i32, y: i32) {
        self.fingers.retain(|f| f.slot != slot);
        let now = host.now();
        let act = self.hits.iter().rev().find(|(r, _)| r.has(x, y)).map(|h| h.1);
        let s = self.stage();
        let stage = act.is_none() && s.has(x, y);
        self.fingers.push(Finger { slot, x, y, x0: x, y0: y, t0: now, act, stage, moved: false });
        let Some(p) = self.pdf.as_mut() else { return };
        // (A finger stops what still rolls: that is no tap.)
        if core::mem::take(&mut p.flung) {
            if let Some(f) = self.fingers.last_mut() {
                f.moved = true;
            }
        }
        (p.speed, p.moved) = (0.0, now);
        if let Some(a) = act {
            if let Act::Key(k) = a {
                self.screen_key(k, now);
            }
            self.stale_all = true;
            return self.draw_changes(host);
        }
        if !stage {
            return;
        }
        let on: Vec<Finger> = self.fingers.iter().filter(|f| f.stage).copied().collect();
        if on.len() == 2 && self.pinch.is_none() {
            let first = on[0];
            if now - first.t0 < 250 || !first.moved || p.draft.is_none() {
                p.draft = None;
                if let Some(b) = p.before.take() {
                    p.items = b;
                }
                let (ax, ay, bx, by) = (first.x as f32, first.y as f32, x as f32, y as f32);
                self.pinch = Some(Pinch { a: first.slot, b: slot, mx: (ax + bx) / 2.0, my: (ay + by) / 2.0, d: libm::hypotf(ax - bx, ay - by).max(1.0), t0: now, moved: 0.0 });
                self.stale_stage = true;
            }
            return self.draw_changes(host);
        }
        if on.len() != 1 || p.pages {
            return;
        }
        let Some((k, q)) = p.on_page(x, y, s) else { return };
        let far = 14.0 / p.zoom;
        match p.tool {
            T::Pen => p.draft = Some(Draft::Ink(k, vec![q])),
            T::Select | T::Light => {
                let w = p.words(k);
                p.select = w.letter(q.0, q.1, far).map(|n| (k, n, n));
                if p.select.is_none() && p.tool == T::Light {
                    p.draft = Some(Draft::Box(k, q, q));
                }
            }
            T::Text => {
                let hit = p.items[k].marks.iter().rposition(|m| matches!(m, Mark::Words { .. }) && m.hit(p.items[k].own(), q, far / 2.0));
                if let (Some(n), None) = (hit, &p.typing) {
                    p.draft = Some(Draft::Move(k, n, q));
                }
            }
            T::Rub => {
                p.before = Some(p.items.clone());
                self.rub(k, q);
            }
            T::Hand => {}
        }
        self.stale_stage = true;
        self.draw_changes(host);
    }

    fn rub(&mut self, k: usize, q: (f32, f32)) {
        let Some(p) = self.pdf.as_mut() else { return };
        let (own, far) = (p.items[k].own(), 10.0 / p.zoom);
        while let Some(n) = p.items[k].marks.iter().rposition(|m| m.hit(own, q, far)) {
            p.remove_mark(k, n);
            self.stale_stage = true;
        }
    }

    pub(super) fn pdf_moved(&mut self, host: &mut dyn Host, slot: u32, x: i32, y: i32) {
        let now = host.now();
        let s = self.stage();
        let Some(f) = self.fingers.iter_mut().find(|f| f.slot == slot) else { return };
        let (dx, dy) = ((x - f.x) as f32, (y - f.y) as f32);
        (f.x, f.y) = (x, y);
        if (x - f.x0).abs() + (y - f.y0).abs() > 14 {
            f.moved = true;
        }
        let f = *f;
        let at = |s: u32| self.fingers.iter().find(|f| f.slot == s).map(|f| (f.x as f32, f.y as f32));
        let two = self.pinch.map(|q| (at(q.a), at(q.b)));
        let Some(p) = self.pdf.as_mut() else { return };
        // How fast it goes, for rolling on.
        let roll = |p: &mut Reader| {
            let dt = (now - p.moved).max(1) as f32;
            p.speed = if dt > 80.0 { 0.0 } else { p.speed * 0.5 + (dy / dt).clamp(-12.0, 12.0) * 0.5 };
            p.moved = now;
        };
        if let Some(a) = f.act {
            if !f.moved {
                return;
            }
            match a {
                Act::Pdf(P::Strip | P::Thumb(_)) => {
                    p.strip_y -= dy as i32;
                    self.stale_all = true;
                }
                Act::Pdf(P::Cell(k)) if p.chosen.get(k as usize) == Some(&true) => {
                    // Near an edge the others scroll along.
                    p.grid_y += if y < s.y + 60 { -14 } else if y > s.y + s.h - 150 { 14 } else { 0 };
                    p.hold_grid(s);
                    let n = p.items.len();
                    let c = (0..n).min_by_key(|&k| {
                        let (mx, my) = p.cell(k, s).mid();
                        (mx - x).abs() + (my - y).abs() * 4
                    });
                    p.drag = c.map(|k| k + (x > p.cell(k, s).mid().0) as usize);
                    self.stale_stage = true;
                }
                Act::Pdf(P::Cell(_) | P::Grid) => {
                    p.scroll(0.0, -dy, s);
                    roll(p);
                    self.stale_stage = true;
                }
                _ => {}
            }
            return;
        }
        if let Some(mut q) = self.pinch {
            if let Some((Some(a), Some(b))) = two {
                let (mx, my) = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
                let d = libm::hypotf(a.0 - b.0, a.1 - b.1).max(1.0);
                q.moved += libm::hypotf(mx - q.mx, my - q.my) + libm::fabsf(d - q.d);
                if q.moved > 16.0 {
                    p.scroll(q.mx - mx, q.my - my, s);
                    // (Two fingers never keep their distance exactly: small changes only scroll.)
                    if !p.pages && libm::fabsf(d / q.d - 1.0) > 0.004 {
                        p.zoom_to(p.zoom * d / q.d, mx, my, s);
                        p.fit = Fit::Free;
                    }
                    self.stale_stage = true;
                }
                (q.mx, q.my, q.d) = (mx, my, d);
                self.pinch = Some(q);
            }
            return;
        }
        if !f.stage {
            return;
        }
        if p.pages || p.tool == T::Hand || (p.tool == T::Text && p.draft.is_none()) {
            if f.moved {
                p.scroll(-dx, -dy, s);
                roll(p);
                self.stale_stage = true;
            }
            return;
        }
        let r = p.rects(s);
        match &mut p.draft {
            Some(Draft::Ink(k, l)) => {
                let (k, zoom) = (*k, p.zoom);
                let i = &p.items[k];
                let q = pdf::unturn(i.own(), i.turn, ((x - r[k].x) as f32 / zoom, (y - r[k].y) as f32 / zoom));
                if l.last().is_none_or(|o| libm::hypotf(o.0 - q.0, o.1 - q.1) > 0.8 / zoom) && l.len() < 20_000 {
                    l.push(q);
                }
            }
            Some(Draft::Box(k, _, to)) => {
                let k = *k;
                let i = &p.items[k];
                *to = pdf::unturn(i.own(), i.turn, ((x - r[k].x) as f32 / p.zoom, (y - r[k].y) as f32 / p.zoom));
            }
            Some(Draft::Move(k, n, from)) => {
                let (k, n) = (*k, *n);
                let i = &p.items[k];
                let q = pdf::unturn(i.own(), i.turn, ((x - r[k].x) as f32 / p.zoom, (y - r[k].y) as f32 / p.zoom));
                let was = core::mem::replace(from, q);
                if f.moved && p.before.is_none() {
                    p.before = Some(p.items.clone());
                }
                if let Some(Mark::Words { text, turn }) = p.items[k].marks.get(n).cloned() {
                    let own = p.items[k].own();
                    let (a, b) = (pdf::turn(own, turn, was), pdf::turn(own, turn, q));
                    let text = Text { x: text.x + b.0 - a.0, y: text.y + b.1 - a.1, ..text };
                    let mut all = (*p.items[k].marks).clone();
                    all[n] = Mark::Words { text, turn };
                    p.items[k].marks = Rc::new(all);
                }
            }
            None if p.tool == T::Rub => {
                if let Some((k, q)) = p.on_page(x, y, s) {
                    self.rub(k, q);
                }
                return;
            }
            None => {
                if let Some((k, a, _)) = p.select {
                    let q = p.place(k, r[k], x, y);
                    let w = p.words(k);
                    if let Some(n) = w.letter(q.0, q.1, 400.0) {
                        p.select = Some((k, a, n));
                    }
                }
            }
        }
        self.stale_stage = true;
    }

    pub(super) fn pdf_up(&mut self, host: &mut dyn Host, slot: u32) {
        let now = host.now();
        let s = self.stage();
        let Some(i) = self.fingers.iter().position(|f| f.slot == slot) else { return };
        let f = self.fingers.remove(i);
        if let Some(q) = self.pinch.filter(|p| p.a == slot || p.b == slot) {
            self.pinch = None;
            self.fingers.iter_mut().for_each(|g| g.stage = false);
            self.stale_all = true;
            if q.moved <= 16.0 && now - q.t0 < 350 {
                self.act(host, Act::Undo);
            }
            return self.draw_changes(host);
        }
        let Some(p) = self.pdf.as_mut() else { return };
        let rolls = matches!(f.act, Some(Act::Pdf(P::Cell(_) | P::Grid))) || (f.stage && (p.pages || matches!(p.tool, T::Hand | T::Text)));
        if let Some(to) = p.drag.take() {
            p.put(to);
            p.repaged(s);
            self.stale_all = true;
            return self.draw_changes(host);
        }
        if rolls && f.moved && p.draft.is_none() {
            // It rolls on.
            p.flung = libm::fabsf(p.speed) > 0.25 && now - p.moved < 60;
            p.moved = now;
            self.stale_all = true;
            return self.draw_changes(host);
        }
        if let Some(a) = f.act {
            let still = self.hits.iter().rev().find(|(r, _)| r.has(f.x, f.y)).map(|h| h.1) == Some(a);
            if still && !(f.moved && matches!(a, Act::Pdf(P::Thumb(_)))) {
                self.act(host, a);
            }
            self.stale_all = true;
            return self.draw_changes(host);
        }
        if !f.stage {
            return self.draw_changes(host);
        }
        self.stale_all = true;
        let twice = now - p.tapped.0 < 400 && (f.x - p.tapped.1).abs() + (f.y - p.tapped.2).abs() < 40;
        p.tapped = if f.moved || twice { (0, 0, 0) } else { (now, f.x, f.y) };
        match p.draft.take() {
            Some(Draft::Ink(k, l)) => {
                p.step();
                p.add_mark(k, Mark::Ink { color: INKS[p.ink], width: WIDTHS[p.width], lines: vec![l] });
            }
            Some(Draft::Box(k, a, b)) if f.moved => {
                let b = [a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)];
                p.step();
                p.add_mark(k, Mark::Light { color: LIGHTS[p.light], boxes: vec![b] });
            }
            Some(Draft::Box(..)) => self.say(String::from("Drag over what to highlight"), now),
            Some(Draft::Move(k, n, _)) => match p.before.take() {
                Some(b) => p.stepped(b),
                None => {
                    // A tap: these words are changed.
                    let before = p.items.clone();
                    if let Mark::Words { text, turn } = p.remove_mark(k, n) {
                        let i = &p.items[k];
                        let to = i.turn & 3;
                        let mut text = text;
                        if turn != to {
                            // (Upright again, at about the same place.)
                            let b = pdf::turn_box(i.own(), to, Mark::Words { text: text.clone(), turn }.bounds(i.own()));
                            (text.x, text.y) = (b[0], b[1]);
                        }
                        p.ink = INKS.iter().position(|c| *c == text.color).unwrap_or(p.ink);
                        self.making.words.set(&text.words);
                        p.typing = Some(Typing { item: k, text, turn: to, before });
                        self.pdf_in_view();
                    }
                }
            },
            None => match p.tool {
                T::Rub => {
                    if let Some(b) = p.before.take().filter(|b| !same(b, &p.items)) {
                        p.stepped(b);
                    }
                }
                T::Light => {
                    if let (Some((k, r)), true) = (p.selected(), f.moved) {
                        let boxes = p.words(k).boxes(r);
                        p.step();
                        p.add_mark(k, Mark::Light { color: LIGHTS[p.light], boxes });
                    }
                    p.select = None;
                }
                T::Select if !f.moved => {
                    p.select = match p.select {
                        Some((k, a, _)) if twice => {
                            let r = p.words(k).word(a);
                            Some((k, r.start, r.end.max(1) - 1))
                        }
                        _ => None,
                    };
                }
                T::Select => {}
                T::Text => {
                    if p.typing.is_some() {
                        p.typing_done();
                    } else if let Some((k, q)) = p.on_page(f.x, f.y, s) {
                        let i = &p.items[k];
                        let (turn, size) = (i.turn & 3, LETTERS[p.letters].1);
                        let q = pdf::turn(i.own(), turn, q);
                        let text = Text { words: String::new(), face: 0, bold: false, align: Align::Left, size, color: INKS[p.ink], x: q.0, y: q.1 - size * 0.6 };
                        p.typing = Some(Typing { item: k, text, turn, before: p.items.clone() });
                        self.making.words.set("");
                        self.making.shift = 1;
                        self.pdf_in_view();
                    }
                }
                T::Hand => {
                    let link = p.on_page(f.x, f.y, s).and_then(|(k, q)| p.items[k].book.link(p.items[k].page, q.0, q.1).map(|l| (k, l)));
                    match link {
                        Some((k, Link::Page(n))) => {
                            // (Where that page is now.)
                            let to = p.items.iter().position(|i| Rc::ptr_eq(&i.book, &p.items[k].book) && i.page == n);
                            match to {
                                Some(to) => p.go(to, s),
                                None => self.say(String::from("That page isn't in this file any more"), now),
                            }
                        }
                        Some((_, Link::Out(u))) => {
                            host.copy_text(&u);
                            self.say(format!("Copied the link: {u}"), now);
                        }
                        None if twice => self.act(host, Act::Fit),
                        None => {}
                    }
                }
                _ => {}
            },
        }
        self.draw_changes(host);
    }

    pub(super) fn pdf_cancel(&mut self, host: &mut dyn Host) {
        self.fingers.clear();
        self.pinch = None;
        if let Some(p) = self.pdf.as_mut() {
            (p.draft, p.drag, p.flung) = (None, None, false);
            if let Some(b) = p.before.take() {
                p.items = b;
            }
        }
        self.stale_all = true;
        self.draw_changes(host);
    }

    pub(super) fn pdf_wheel(&mut self, host: &mut dyn Host, x: i32, y: i32, steps: i32, zoom: bool) {
        let s = self.stage();
        let Some(p) = self.pdf.as_mut() else { return };
        p.flung = false;
        if !p.pages && p.strip && x >= s.x + s.w {
            p.strip_y -= steps * 60;
            self.stale_all = true;
        } else if zoom && !p.pages {
            p.fit = Fit::Free;
            p.zoom_to(p.zoom * libm::powf(1.15, steps as f32), x as f32, y as f32, s);
        } else {
            p.scroll(0.0, -steps as f32 * 60.0, s);
        }
        self.stale_stage = true;
        self.draw_changes(host);
    }

    // ---- keys and commands ----

    /// Something is typed into: words on a page, the search or a password.
    pub(super) fn writing(&self) -> bool {
        self.typing() || self.sheet == Sheet::Password || (self.sheet == Sheet::None && self.pdf.as_ref().is_some_and(|p| p.typing.is_some() || p.finding))
    }

    /// A letter for the text box in use here. False: there is none.
    pub(super) fn pdf_letter(&mut self, c: char) -> bool {
        self.pdf_edit(|f| match c {
            '\u{8}' => f.back(),
            '\u{7f}' => f.edit(Edit::Remove(To::Right), &mut NoClip),
            '\u{2190}' => f.edit(Edit::Go(To::Left, false), &mut NoClip),
            '\u{2192}' => f.edit(Edit::Go(To::Right, false), &mut NoClip),
            c if c.is_control() && c != '\n' => {}
            c => f.insert(c),
        })
    }

    fn pdf_edit(&mut self, change: impl FnOnce(&mut Field)) -> bool {
        self.stale_all |= self.sheet == Sheet::Password;
        if let (Sheet::Password, Some(l)) = (&self.sheet, self.locked.as_mut()) {
            change(&mut l.field);
            l.wrong = false;
            return true;
        }
        let Some(p) = self.pdf.as_mut().filter(|_| self.sheet == Sheet::None) else { return false };
        if let Some(t) = p.typing.as_mut() {
            change(&mut self.making.words);
            t.text.words = String::from(&*self.making.words);
            self.pdf_in_view();
        } else if p.finding {
            let was = String::from(&*p.find);
            change(&mut p.find);
            if *p.find != *was {
                p.search();
            }
        } else {
            return false;
        }
        self.stale_all = true;
        true
    }

    /// Return where a text box is in use. False: not here.
    pub(super) fn pdf_enter(&mut self, host: &mut dyn Host) -> bool {
        if self.sheet == Sheet::Password {
            self.unlock(host);
            return true;
        }
        match self.pdf.as_ref().filter(|_| self.sheet == Sheet::None) {
            Some(p) if p.typing.is_some() => self.pdf_letter('\n'),
            Some(p) if p.finding => {
                self.pdf_act(host, P::FindNext(true));
                true
            }
            _ => false,
        }
    }

    /// An editing key (`edit_key`). True: it was for us.
    pub(super) fn pdf_edit_key(&mut self, host: &mut dyn Host, mods: u8, code: u8) -> bool {
        if self.sheet != Sheet::Password && (self.pdf.is_none() || self.sheet != Sheet::None) {
            return false;
        }
        if self.writing() {
            self.real_keys();
            if let Some(e) = crate::field::edit(mods, code) {
                let mut clip = Board(host);
                self.pdf_edit(|f| f.edit(e, &mut clip));
                return true;
            }
        }
        let s = self.stage();
        let Some(p) = self.pdf.as_mut() else { return true };
        let page = s.h as f32 * 0.9;
        match code {
            0x4B => p.scroll(0.0, -page, s),
            0x4E => p.scroll(0.0, page, s),
            0x4A => p.scroll(0.0, -1e9, s),
            0x4D => p.scroll(0.0, 1e9, s),
            0x4C if p.pages => self.pdf_act(host, P::Delete),
            _ => {}
        }
        self.stale_all = true;
        true
    }

    /// A key while a PDF is open (or its password asked for).
    pub(super) fn pdf_key(&mut self, host: &mut dyn Host, c: char) {
        let s = self.stage();
        if self.writing() {
            match c {
                '\u{1b}' if self.sheet == Sheet::Password => self.act(host, Act::Close),
                '\u{1b}' => self.pdf_act(host, if self.pdf.as_ref().is_some_and(|p| p.typing.is_some()) { P::TypeDone } else { P::FindClose }),
                '\r' => {
                    self.pdf_enter(host);
                }
                c => {
                    self.pdf_letter(c);
                }
            }
            return self.draw_changes(host);
        }
        let Some(p) = self.pdf.as_mut() else { return };
        self.stale_all = true;
        match c.to_ascii_lowercase() {
            '\u{2191}' => p.scroll(0.0, -80.0, s),
            '\u{2193}' => p.scroll(0.0, 80.0, s),
            '\u{2190}' | '\u{2192}' if !p.pages => {
                let k = p.current(s);
                p.go(if c == '\u{2190}' { k.saturating_sub(1) } else { k + 1 }, s);
            }
            ' ' => p.scroll(0.0, s.h as f32 * 0.9, s),
            '\u{1b}' => {
                p.select = None;
                p.chosen.fill(false);
            }
            '\u{7f}' if p.pages => self.pdf_act(host, P::Delete),
            'h' => self.pdf_act(host, P::Tool(T::Hand)),
            's' => self.pdf_act(host, P::Tool(T::Select)),
            'l' => self.pdf_act(host, P::Tool(T::Light)),
            'p' => self.pdf_act(host, P::Tool(T::Pen)),
            't' => self.pdf_act(host, P::Tool(T::Text)),
            'e' => self.pdf_act(host, P::Tool(T::Rub)),
            '+' | '=' => return self.pdf_command(host, Cmd::ZoomIn),
            '-' => return self.pdf_command(host, Cmd::ZoomOut),
            '0' => self.act(host, Act::Fit),
            '1' => return self.pdf_command(host, Cmd::Actual),
            _ => {}
        }
        self.draw_changes(host);
    }

    pub(super) fn pdf_command(&mut self, host: &mut dyn Host, c: Cmd) {
        let now = host.now();
        let s = self.stage();
        let Some(p) = self.pdf.as_mut() else { return };
        self.stale_all = true;
        match c {
            Cmd::New => self.act(host, Act::New),
            Cmd::Open => self.act(host, Act::Open),
            Cmd::Save => self.act(host, Act::Save),
            Cmd::SaveAs => {
                self.pdf_save(host, true);
            }
            Cmd::Undo => self.act(host, Act::Undo),
            Cmd::Redo => self.act(host, Act::Redo),
            Cmd::Find => self.pdf_act(host, P::Find),
            Cmd::Copy => self.pdf_act(host, P::Copy),
            Cmd::Paste if p.typing.is_some() || p.finding => {
                if let Some(t) = host.paste_text() {
                    self.pdf_edit(|f| f.insert_text(&t));
                }
            }
            Cmd::SelectAll if p.pages => p.chosen.fill(true),
            Cmd::SelectAll => {
                let k = p.current(s);
                let n = p.words(k).letters.len();
                p.tool = T::Select;
                p.select = n.checked_sub(1).map(|n| (k, 0, n));
            }
            Cmd::Deselect => {
                p.chosen.fill(false);
                p.select = None;
            }
            Cmd::TurnRight | Cmd::TurnLeft => self.pdf_act(host, P::Turn(c == Cmd::TurnRight)),
            Cmd::Fit => self.act(host, Act::Fit),
            Cmd::ZoomIn | Cmd::ZoomOut | Cmd::Actual if !p.pages => {
                let z = match c {
                    Cmd::ZoomIn => p.zoom * 1.25,
                    Cmd::ZoomOut => p.zoom * 0.8,
                    // (150 dots an inch: about as large as on paper on a tablet's screen.)
                    _ => 150.0 / 72.0,
                };
                p.fit = Fit::Free;
                p.zoom_to(z, (s.x + s.w / 2) as f32, (s.y + s.h / 2) as f32, s);
            }
            Cmd::ZoomIn | Cmd::ZoomOut | Cmd::Actual => {}
            _ => self.say(String::from("That works on pictures. Pages has \"To picture\" for it."), now),
        }
        self.draw_changes(host);
    }

    /// Buttons that pictures have too. False: not ours.
    pub(super) fn pdf_takes(&mut self, host: &mut dyn Host, a: Act) -> bool {
        let now = host.now();
        let s = self.stage();
        let Some(p) = self.pdf.as_mut() else { return false };
        match a {
            Act::Undo | Act::Redo => {
                // (Undoing what is being typed takes it all back.)
                if let Some(t) = p.typing.take() {
                    p.items = t.before;
                } else if !p.back(a == Act::Redo, s) {
                    self.say(String::from(if a == Act::Undo { "Nothing to undo" } else { "Nothing to redo" }), now);
                }
            }
            Act::Save => {
                self.pdf_save(host, false);
            }
            Act::Fit => {
                p.fit = if p.fit == Fit::Width { Fit::Page } else { Fit::Width };
                p.refit(s);
            }
            Act::Panel => {
                p.strip = !p.strip;
                self.pdf_fit();
            }
            Act::Keys => self.making.keys = !self.making.keys,
            Act::Open => {
                p.adding = false;
                return false;
            }
            _ => return false,
        }
        self.stale_all = true;
        true
    }

    pub(super) fn pdf_act(&mut self, host: &mut dyn Host, a: P) {
        let now = host.now();
        let s = self.stage();
        self.stale_all = true;
        match a {
            P::Unlock => return self.unlock(host),
            P::Password => {
                self.making.keys = true;
                return;
            }
            _ => {}
        }
        let Some(p) = self.pdf.as_mut() else { return };
        if p.typing.is_some() && !matches!(a, P::Color(_) | P::Width(_) | P::Tool(T::Text)) {
            p.typing_done();
        }
        match a {
            P::Pages(on) => {
                if on != p.pages {
                    let k = if on { p.current(s) } else { p.chosen.iter().position(|c| *c).unwrap_or(p.current(s)) };
                    (p.pages, p.select, p.flung) = (on, None, false);
                    let s = self.stage();
                    let Some(p) = self.pdf.as_mut() else { return };
                    if on {
                        let c = p.cell(k, s);
                        p.grid_y += c.y - s.y - 40;
                        p.hold_grid(s);
                    } else {
                        p.refit(s);
                        p.go(k, s);
                    }
                }
            }
            P::Tool(t) => {
                p.tool = t;
                p.select = None;
            }
            P::Color(k) => {
                if p.tool == T::Light || p.tool == T::Select {
                    p.light = k as usize & 3;
                } else {
                    p.ink = k as usize & 3;
                    if let Some(t) = p.typing.as_mut() {
                        t.text.color = INKS[k as usize & 3];
                    }
                }
            }
            P::Width(k) => {
                if p.tool == T::Text {
                    p.letters = k as usize % 3;
                    if let Some(t) = p.typing.as_mut() {
                        t.text.size = LETTERS[k as usize % 3].1;
                    }
                } else {
                    p.width = k as usize % 3;
                }
            }
            P::Thumb(k) => p.go(k as usize, s),
            P::Find => {
                (p.finding, p.pages) = (true, false);
                p.find.select_all();
                p.search();
                self.pdf_fit();
            }
            P::FindBox => self.making.keys = true,
            P::FindNext(on) => {
                let n = p.found.len();
                if n > 0 {
                    let at = match p.at {
                        Some(k) => (k + if on { 1 } else { n - 1 }) % n,
                        None => 0,
                    };
                    p.show_found(at, s);
                } else if p.look.is_empty() && !p.find.trim().is_empty() {
                    self.say(String::from("Not in this file"), now);
                }
            }
            P::FindClose => {
                p.finding = false;
                p.search();
            }
            P::Copy => match p.selected() {
                Some((k, r)) => {
                    let t = p.words(k).text(r);
                    host.copy_text(&t);
                    self.say(String::from("Copied"), now);
                }
                None => {
                    p.tool = if p.pages { p.tool } else { T::Select };
                    self.say(String::from("Drag over words to select them first"), now);
                }
            },
            P::Light => {
                if let Some((k, r)) = p.selected() {
                    let boxes = p.words(k).boxes(r);
                    p.step();
                    p.add_mark(k, Mark::Light { color: LIGHTS[p.light], boxes });
                    p.select = None;
                }
            }
            P::TypeDone | P::Strip | P::Grid | P::Unlock | P::Password => {}
            P::Cell(k) => {
                if let Some(c) = p.chosen.get_mut(k as usize) {
                    *c = !*c;
                }
            }
            P::All => {
                let all = p.chosen.iter().all(|c| *c);
                p.chosen.fill(!all);
            }
            P::Add => {
                p.adding = true;
                self.open_window(host);
            }
            P::Extract => self.extract(host),
            P::Turn(_) | P::Delete | P::Shift(_) | P::ToPicture => {
                let which = p.picked(s);
                let Some(&first) = which.first() else {
                    return self.say(String::from("Tap the pages to change first"), now);
                };
                match a {
                    P::Turn(right) => {
                        p.step();
                        which.iter().for_each(|&k| p.items[k].turn = (p.items[k].turn + if right { 1 } else { 3 }) & 3);
                        p.select = None;
                        p.refit(s);
                    }
                    P::Delete if which.len() == p.items.len() => self.say(String::from("One page at least has to stay"), now),
                    P::Delete => {
                        p.step();
                        let mut k = 0;
                        p.items.retain(|_| {
                            k += 1;
                            !which.contains(&(k - 1))
                        });
                        p.chosen = vec![false; p.items.len()];
                        p.repaged(s);
                        let n = which.len();
                        self.say(if n == 1 { String::from("Deleted 1 page") } else { format!("Deleted {n} pages") }, now);
                    }
                    P::Shift(later) => {
                        let last = which[which.len() - 1];
                        p.put(if later { (last + 2).min(p.items.len()) } else { first.saturating_sub(1) });
                        p.repaged(s);
                    }
                    _ => self.go_or_ask(host, After::Picture(first as u16)),
                }
            }
        }
    }

    // ---- time ----

    /// Time alone may have changed what the desktop knows: a page rolled on, words were found.
    pub fn news(&self) -> bool {
        self.pdf.as_ref().is_some_and(|p| !p.flung)
    }

    pub(super) fn pdf_wait(&self) -> Option<u32> {
        let p = self.pdf.as_ref()?;
        if p.flung {
            return Some(8);
        }
        if self.sheet != Sheet::None {
            return None;
        }
        let s = self.stage();
        (p.wanted(s, !self.fingers.is_empty()).is_some() || !p.look.is_empty()).then_some(0)
    }

    /// Nothing else to do: roll on, draw a page, look for words.
    pub(super) fn pdf_idle(&mut self, host: &mut dyn Host) {
        let s = self.stage();
        let now = host.now();
        let busy = !self.fingers.is_empty();
        let Some(p) = self.pdf.as_mut() else { return };
        if p.flung {
            let dt = (now - p.moved).min(60) as f32;
            p.moved = now;
            p.scroll(0.0, -p.speed * dt, s);
            p.speed *= libm::expf(-dt / 380.0);
            p.flung &= libm::fabsf(p.speed) > 0.03;
            // (Once it is slow or over, all of the window is right again.)
            self.stale_stage = true;
            self.stale_all |= !p.flung;
        }
        if self.sheet != Sheet::None {
            return;
        }
        if let Some((k, w, h)) = p.wanted(s, busy || p.flung) {
            p.render(k, w, h);
            if p.pages || w > STRIP as usize { self.stale_stage = true } else { self.stale_all = true }
        } else if !p.look.is_empty() {
            p.search_on(s);
            self.stale_all = true;
        }
    }

    // ---- drawing ----

    /// The caret of what is typed on a page: x, top, bottom.
    fn pdf_caret(&self) -> Option<(f32, f32, f32)> {
        let p = self.pdf.as_ref()?;
        let t = p.typing.as_ref()?;
        let r = p.rects(self.stage())[t.item];
        let l = t.text.laid();
        let f = &self.making.words;
        let (x, line) = l.at[f[..f.at()].chars().count().min(l.at.len() - 1)];
        let top = l.lines[line].2;
        Some((r.x as f32 + x * p.zoom, r.y as f32 + top * p.zoom, r.y as f32 + (top + l.high) * p.zoom))
    }

    fn pdf_in_view(&mut self) {
        let Some((_, top, low)) = self.pdf_caret() else { return };
        let s = self.stage();
        let end = self.pdf_bar().map_or(s.y + s.h, |b| b.y) as f32 - 12.0;
        if let Some(p) = self.pdf.as_mut() {
            if low > end || top < s.y as f32 + 10.0 {
                p.y += top - s.y as f32 - (end - s.y as f32) / 2.0;
                // (Lower than the last page would let it: the keyboard is in the way.)
                p.y = p.y.max(0.0);
            }
        }
        self.stale_stage = true;
    }

    /// For the desktop's suggested words.
    pub(super) fn pdf_spot(&self) -> String {
        match self.pdf_caret() {
            Some((x, a, b)) => self.making.words.spot((x as i32, a as i32, (b - a) as i32), self.making.keys, true),
            None => String::new(),
        }
    }

    pub(super) fn pdf_stage(&self) -> Rect {
        let p = self.pdf.as_ref();
        let (pages, strip) = p.map_or((false, false), |p| (p.pages, p.strip));
        let x = if pages { 0 } else { RAIL };
        let right = if strip && !pages && self.w as i32 >= 700 { STRIP } else { 0 };
        Rect::new(x, TOP, (self.w as i32 - x - right).max(1), (self.h as i32 - TOP).max(1))
    }

    /// The bar at the bottom.
    pub(super) fn pdf_bar(&self) -> Option<Rect> {
        let p = self.pdf.as_ref()?;
        let s = self.stage();
        let (w, h) = if p.pages {
            if s.w >= 1230 { (1206, 92) } else { (9 * 60 + 16, 68) }
        } else {
            match p.tool {
                T::Hand => return None,
                T::Select => (if p.select.is_some() { 520 } else { 440 }, 68),
                T::Light => (560, 68),
                T::Pen => (430, 68),
                T::Text => (if p.typing.is_some() { 700 } else { 506 }, 68),
                T::Rub => (460, 68),
            }
        };
        let w = w.min(s.w - 20);
        let up = self.keyboard().map_or(0, |k| k.h - 6);
        Some(Rect::new(s.x + (s.w - w) / 2, s.y + s.h - up - h - 14, w, h))
    }

    fn draw_pdf_bar(&mut self, c: &mut Canvas) {
        let (Some(b), Some(p)) = (self.pdf_bar(), self.pdf.as_ref()) else { return };
        let (pages, tool, some, typing) = (p.pages, p.tool, p.select.is_some(), p.typing.is_some());
        let picked = p.chosen.iter().filter(|c| **c).count();
        let color = if matches!(tool, T::Light | T::Select) { p.light } else { p.ink };
        let size = if tool == T::Text { p.letters } else { p.width };
        c.round(b, 20, CARD);
        self.hits.push((b, Act::Nothing));
        let (mut x, y) = (b.x + 8, b.y + 9);
        if pages {
            let wide = b.h > 80;
            let w = if wide { (b.w - 16) / 9 } else { 60 };
            #[rustfmt::skip]
            let all = [
                (Icon::Tiles, "All", P::All, true), (Icon::TurnLeft, "Left", P::Turn(false), picked > 0), (Icon::Turn, "Right", P::Turn(true), picked > 0),
                (Icon::Back, "Earlier", P::Shift(false), picked > 0), (Icon::Forward, "Later", P::Shift(true), picked > 0), (Icon::Bin, "Delete", P::Delete, picked > 0),
                (Icon::Plus, "Add file", P::Add, true), (Icon::Split, "Save apart", P::Extract, picked > 0), (Icon::Picture, "To picture", P::ToPicture, picked > 0),
            ];
            for (i, t, a, usable) in all {
                let (r, a) = (Rect::new(x, b.y + 6, w, b.h - 12), Act::Pdf(a));
                if self.held(a) {
                    c.round(r.grow(-2), 14, BTN);
                }
                let col = if usable { 0xD5D9E2 } else { OFF };
                c.icon(i, r.x + w / 2, r.y + if wide { 24 } else { r.h / 2 }, 32, col);
                if wide {
                    c.label(Rect::new(r.x, r.y + 48, w, 24), t, 24, false, col);
                }
                self.hits.push((r, a));
                x += w;
            }
            return;
        }
        let say = |c: &mut Canvas, x: i32, t: &str| c.text_fit(x + 12, y + 13, t, 24, false, DIM, b.x + b.w - x - 24);
        let colours = |s: &mut App, c: &mut Canvas, x: &mut i32, all: &[u32; 4]| {
            for (k, &col) in all.iter().enumerate() {
                let q = Rect::new(*x, y, 50, 50);
                if k == color {
                    c.round(q.grow(-1), 13, mark());
                    c.round(q.grow(-4), 10, CARD);
                }
                c.round_own(q.grow(-8), 8, col);
                s.hits.push((q, Act::Pdf(P::Color(k as u8))));
                *x += 52;
            }
            *x += 8;
        };
        match tool {
            T::Select if some => {
                self.button(c, Rect::new(x, y, 100, 50), "Copy", Act::Pdf(P::Copy), BLUE);
                self.button(c, Rect::new(x + 108, y, 140, 50), "Highlight", Act::Pdf(P::Light), BTN);
                x += 262;
                colours(self, c, &mut x, &LIGHTS);
            }
            T::Select => {
                say(c, x, "Drag over words to select them");
            }
            T::Light => {
                colours(self, c, &mut x, &LIGHTS);
                say(c, x, "Drag over words or a picture");
            }
            T::Pen => {
                colours(self, c, &mut x, &INKS);
                for (k, w) in WIDTHS.into_iter().enumerate() {
                    let q = Rect::new(x, y, 60, 50);
                    if size == k {
                        c.round(q, 14, BLUE);
                    }
                    c.disc(x as f32 + 30.0, y as f32 + 25.0, w + 2.0, TEXT);
                    self.hits.push((q, Act::Pdf(P::Width(k as u8))));
                    x += 64;
                }
            }
            T::Text => {
                colours(self, c, &mut x, &INKS);
                for (k, (t, _)) in LETTERS.into_iter().enumerate() {
                    let q = Rect::new(x, y, c.text_width(t, 24, false) + 26, 50);
                    hue_box(c, q, t, size == k);
                    self.hits.push((q, Act::Pdf(P::Width(k as u8))));
                    x += q.w + 6;
                }
                if typing {
                    let end = b.x + b.w - 8;
                    self.icon_button(c, Rect::new(end - 142, y, 50, 50), Icon::Keyboard, Act::Keys, self.making.keys, true);
                    self.button(c, Rect::new(end - 86, y, 86, 50), "Done", Act::Pdf(P::TypeDone), BLUE);
                }
            }
            T::Rub => {
                say(c, x, "Rub over what you added");
            }
            T::Hand => {}
        }
    }

    /// A text box: what is in it, its caret.
    fn draw_field(&self, c: &mut Canvas, r: Rect, f: &Field, hint: &str, secret: bool) {
        c.round(r, 12, 0x14161E);
        let (x, y, room) = (r.x + 16, r.y + (r.h - 24) / 2, r.w - 32);
        if f.is_empty() {
            c.text_fit(x + 4, y, hint, 24, false, DIM, room);
            c.fill(Rect::new(x, y - 4, 2, 32), BLUE);
            return;
        }
        // (A password's letters stay hidden.)
        let stars = |t: &str| if secret { t.chars().map(|_| '*').collect() } else { String::from(t) };
        let part = f.window(room as usize, |t| c.text_width(&stars(t), 24, false) as usize);
        let to = |c: &Canvas, k: usize| x + c.text_width(&stars(&f[part.start..k.clamp(part.start, part.end)]), 24, false);
        let (a, b, at) = (to(c, f.selected().start), to(c, f.selected().end), to(c, f.at()));
        c.fill(Rect::new(a, y - 4, b - a, 32), 0x2A5CB8);
        c.text(x, y, &stars(&f[part]), 24, false, TEXT);
        c.fill(Rect::new(at, y - 4, 2, 32), BLUE);
    }

    fn draw_find(&mut self, c: &mut Canvas) {
        let s = self.stage();
        let Some(p) = self.pdf.as_ref().filter(|p| p.finding && !p.pages) else { return };
        let w = 640.min(s.w - 20);
        let b = Rect::new(s.x + s.w - w - 10, s.y + 10, w, 66);
        c.round(b, 20, CARD);
        self.hits.push((b, Act::Nothing));
        let q = Rect::new(b.x + 8, b.y + 8, w - 8 - 164 - 140, 50);
        self.draw_field(c, q, &p.find, "Find in this file", false);
        let t = match (p.at, p.found.len()) {
            _ if p.find.trim().is_empty() => String::new(),
            (Some(k), n) => format!("{} of {n}{}", k + 1, if p.look.is_empty() { "" } else { "+" }),
            _ if p.look.is_empty() => String::from("Not found"),
            _ => String::from("..."),
        };
        let some = !p.found.is_empty();
        c.label(Rect::new(q.x + q.w, b.y, 140, b.h), &t, 24, false, DIM);
        self.hits.push((q, Act::Pdf(P::FindBox)));
        for (k, (i, a, on)) in [(Icon::Up, P::FindNext(false), some), (Icon::Down, P::FindNext(true), some), (Icon::Close, P::FindClose, true)].into_iter().enumerate() {
            self.icon_button(c, Rect::new(b.x + w - 162 + k as i32 * 52, b.y + 8, 50, 50), i, Act::Pdf(a), false, on);
        }
    }

    pub(super) fn draw_pdf_stage(&mut self, c: &mut Canvas) {
        let s = self.stage();
        c.fill(s, 0x0F1117);
        c.limit = s.area();
        let Some(mut p) = self.pdf.take() else { return };
        if p.pages {
            self.draw_cells(c, s, &mut p);
        } else {
            let all = p.rects(s);
            for (k, r) in all.iter().enumerate().filter(|(_, r)| r.y < s.y + s.h && r.y + r.h > s.y) {
                p.draw_page(c, *r, k);
                for (n, f) in p.found.iter().enumerate().filter(|f| f.1.0 == k) {
                    let on = p.at == Some(n);
                    f.1.iter().for_each(|&b| c.round_alpha(p.shown(k, *r, b).grow(2), 3, if on { 0xFF7A00 } else { 0xFFC400 }, if on { 130 } else { 90 }));
                }
                if let Some((_, l)) = p.selected().filter(|l| l.0 == k) {
                    let (boxes, light) = (p.words(k).boxes(l), p.tool == T::Light);
                    boxes.iter().for_each(|&b| c.round_alpha(p.shown(k, *r, b), 2, if light { LIGHTS[p.light] } else { BLUE }, if light { 150 } else { 90 }));
                }
                let i = &p.items[k];
                match &p.draft {
                    Some(Draft::Ink(n, l)) if *n == k => {
                        let at = |q: (f32, f32)| {
                            let q = pdf::turn(i.own(), i.turn, q);
                            (r.x as f32 + q.0 * p.zoom, r.y as f32 + q.1 * p.zoom)
                        };
                        let wide = (WIDTHS[p.width] * p.zoom).max(0.7);
                        c.limit = s.area().and(r.area());
                        l.windows(2).for_each(|w| c.line(at(w[0]), at(w[1]), wide, INKS[p.ink]));
                        if let [q] = l[..] {
                            c.line(at(q), at(q), wide, INKS[p.ink]);
                        }
                        c.limit = s.area();
                    }
                    Some(Draft::Box(n, a, b)) if *n == k => {
                        let b = [a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)];
                        c.round_alpha(p.shown(k, *r, b), 2, LIGHTS[p.light], 150);
                    }
                    _ => {}
                }
                if let Some(t) = p.typing.as_ref().filter(|t| t.item == k) {
                    let big = Text { size: t.text.size * p.zoom, x: t.text.x * p.zoom, y: t.text.y * p.zoom, ..t.text.clone() };
                    let b = big.laid().bounds();
                    frame(c, Rect::new(r.x + b.0 as i32 - 10, r.y + b.1 as i32 - 4, (b.2 - b.0) as i32 + 20, (b.3 - b.1) as i32 + 8), BLUE);
                    let on = big.draw(Area::new(s.x - r.x, s.y - r.y, s.x + s.w - r.x, s.y + s.h - r.y));
                    let l = c.limit.and(Area::new(0, 0, c.w as i32, c.h as i32));
                    for (n, &v) in on.px.iter().enumerate().filter(|v| *v.1 != 0) {
                        let (x, y) = (r.x + on.x + (n % on.w) as i32, r.y + on.y + (n / on.w) as i32);
                        if x >= l.x0 && x < l.x1 && y >= l.y0 && y < l.y1 {
                            let o = &mut c.px[y as usize * c.w + x as usize];
                            *o = over(v, *o | 0xFF00_0000) & 0xFF_FFFF;
                        }
                    }
                }
            }
            // How far through the file this is.
            let high = all.last().map_or(0, |l| l.y + l.h - all[0].y) + 2 * PAD;
            if high > s.h {
                let bh = (s.h as i64 * s.h as i64 / high as i64).max(48) as i32;
                c.round(Rect::new(s.x + s.w - 9, s.y + (p.y * (s.h - bh) as f32 / (high - s.h) as f32) as i32, 6, bh), 3, OFF);
            }
        }
        self.pdf = Some(p);
        if let Some((x, a, b)) = self.pdf_caret() {
            c.round(Rect::new(x as i32 - 1, a as i32 - 6, 3, (b - a) as i32 + 12), 1, BLUE);
        }
        c.limit = EVERYWHERE;
        self.draw_pdf_bar(c);
        self.draw_find(c);
        self.draw_keyboard(c, s.area());
        let low = self.pdf_bar().map_or(s.y + s.h - 104, |b| b.y - 12).min(s.y + s.h - 104);
        self.draw_toast(c, s, low);
    }

    fn draw_cells(&mut self, c: &mut Canvas, s: Rect, p: &mut Reader) {
        self.hits.push((s, Act::Pdf(P::Grid)));
        for k in 0..p.items.len() {
            let r = p.cell(k, s);
            if r.y >= s.y + s.h || r.y + r.h <= s.y {
                continue;
            }
            let on = p.chosen[k];
            if on || self.held(Act::Pdf(P::Cell(k as u16))) {
                c.round(r.grow(-5), 14, if on { ROW_ON } else { BTN });
            }
            let (w, h) = pdf::fitted(p.items[k].size(), PIC.0 as usize, PIC.1 as usize);
            let q = Rect::new(r.x + (r.w - w as i32) / 2, r.y + 14 + (PIC.1 - h as i32) / 2, w as i32, h as i32);
            p.draw_page(c, q, k);
            // (White pages on a white window.)
            frame(c, q.grow(1), 0x565C6A);
            c.label(Rect::new(r.x, r.y + PIC.1 + 22, r.w, 24), &format!("{}", k + 1), 24, on, if on { TEXT } else { DIM });
            let a = r.area().and(s.area());
            self.hits.push((Rect::new(a.x0, a.y0, a.x1 - a.x0, a.y1 - a.y0), Act::Pdf(P::Cell(k as u16))));
        }
        if let Some(to) = p.drag {
            // Where they go, and how many under the finger.
            let q = if to < p.items.len() { p.cell(to, s) } else { p.cell(to - 1, s) };
            // (At a row's end rather than at the next one's start, if the finger is there.)
            let f = self.fingers.first().copied();
            let end = to > 0 && f.is_some_and(|f| p.cell(to - 1, s).area().y0 <= f.y && f.y < p.cell(to - 1, s).area().y1);
            let q = if end { p.cell(to - 1, s) } else { q };
            c.round(Rect::new(if end || to >= p.items.len() { q.x + q.w - 3 } else { q.x - 3 }, q.y + 10, 6, q.h - 24), 3, BLUE);
            if let Some(f) = f {
                let n = p.chosen.iter().filter(|c| **c).count();
                let t = if n == 1 { String::from("1 page") } else { format!("{n} pages") };
                let w = c.text_width(&t, 24, false) + 40;
                let r = Rect::new(f.x - w / 2, f.y - 80, w, 48);
                c.round(r, 24, BLUE);
                c.label(r, &t, 24, true, 0xFFFFFF);
            }
        }
    }

    fn draw_strip(&mut self, c: &mut Canvas) {
        let s = self.stage();
        let here = self.pdf.as_ref().map_or(0, |p| p.current(s));
        let Some(mut p) = self.pdf.take() else { return };
        let t = Rect::new(s.x + s.w, s.y, self.w as i32 - s.x - s.w, s.h);
        if t.w > 0 && !p.pages {
            c.fill(t, SIDE_BG);
            self.hits.push((t, Act::Pdf(P::Strip)));
            c.limit = t.area();
            // The page being read stays in view, unless a finger is on them.
            if !self.fingers.iter().any(|f| matches!(f.act, Some(Act::Pdf(P::Strip | P::Thumb(_))))) && self.fingers.iter().any(|f| f.stage) | p.flung {
                p.strip_y = here as i32 * THUMB_H - (t.h - THUMB_H) / 2;
            }
            p.strip_y = p.strip_y.clamp(0, (p.items.len() as i32 * THUMB_H + 16 - t.h).max(0));
            for k in 0..p.items.len() {
                let r = p.thumb(k, t);
                if r.y >= t.y + t.h || r.y + r.h <= t.y {
                    continue;
                }
                if k == here {
                    c.round(Rect::new(r.x + 8, r.y, r.w - 16, r.h - 4), 12, ROW_ON);
                }
                let (w, h) = pdf::fitted(p.items[k].size(), STRIP as usize - 48, THUMB_H as usize - 44);
                let q = Rect::new(r.x + (r.w - w as i32) / 2, r.y + 8 + (THUMB_H - 44 - h as i32) / 2, w as i32, h as i32);
                p.draw_page(c, q, k);
                frame(c, q.grow(1), 0x565C6A);
                c.label(Rect::new(r.x, r.y + r.h - 33, r.w, 24), &format!("{}", k + 1), 24, k == here, if k == here { TEXT } else { DIM });
                let a = r.area().and(t.area());
                self.hits.push((Rect::new(a.x0, a.y0, a.x1 - a.x0, a.y1 - a.y0), Act::Pdf(P::Thumb(k as u16))));
            }
            c.limit = EVERYWHERE;
        }
        self.pdf = Some(p);
    }

    /// Which page this is, and how large it shows.
    pub(super) fn draw_pdf_where(&mut self, c: &mut Canvas) {
        let s = self.stage();
        let Some(p) = self.pdf.as_ref() else { return };
        let r = self.pdf_where();
        c.fill(r, BAR_BG);
        let n = p.items.len();
        let picked = p.chosen.iter().filter(|c| **c).count();
        let t = if !p.pages {
            format!("{} of {n}   {}%", p.current(s) + 1, (p.zoom * 72.0 / 150.0 * 100.0 + 0.5) as u32)
        } else if picked > 0 {
            format!("{picked} of {n} chosen")
        } else {
            format!("{n} page{}", if n == 1 { "" } else { "s" })
        };
        c.label(r, &t, 24, false, DIM);
    }

    pub(super) fn pdf_where(&self) -> Rect {
        Rect::new(self.w as i32 - 376 - 200 - 62, 0, 200, TOP)
    }

    pub(super) fn draw_pdf(&mut self, c: &mut Canvas) {
        let (w, h) = (self.w as i32, self.h as i32);
        self.draw_pdf_stage(c);
        self.draw_strip(c);
        c.fill(Rect::new(0, 0, w, TOP), BAR_BG);
        let Some(p) = self.pdf.as_ref() else { return };
        let (pages, tool, strip, finding, dirty) = (p.pages, p.tool, p.strip, p.finding, p.dirty());
        let (undo, redo) = (!p.undo.is_empty() || p.typing.is_some(), !p.redo.is_empty());
        let mut x = 14;
        for (i, a, on) in [(Icon::Undo, Act::Undo, undo), (Icon::Redo, Act::Redo, redo)] {
            self.icon_button(c, Rect::new(x, 8, 56, 56), i, a, false, on);
            x += 62;
        }
        let wide = w >= 1100;
        let end = if wide { self.pdf_where().x } else { w - 376 - 62 };
        // (What a narrow window has no room for is in the menus too.)
        for (t, a, from) in [("New", Act::New, 960), ("Open", Act::Open, 860)] {
            let r = Rect::new(x + 6, 11, c.text_width(t, 24, false) + 36, 50);
            if w < from {
                continue;
            }
            self.button(c, r, t, a, BTN);
            x = r.x + r.w + 4;
        }
        // Reading or the pages.
        let r = Rect::new(end - 230, 11, 226, 50);
        c.round(r, 14, BTN);
        for (k, t) in ["Read", "Pages"].into_iter().enumerate() {
            let q = Rect::new(r.x + k as i32 * r.w / 2, r.y, r.w / 2, r.h);
            let on = pages == (k == 1);
            if on {
                c.round(q.grow(-4), 11, 0x5B6173);
            }
            c.label(q, t, 24, on, if on { TEXT } else { DIM });
            self.hits.push((q, Act::Pdf(P::Pages(k == 1))));
        }
        let room = r.x - x - 40;
        if room > 80 {
            let more = if dirty { "  (not saved)" } else { "" };
            let more_w = c.text_width(more, 24, false);
            let to = c.text_fit(x + 22, 24, &self.name.clone(), 24, false, TEXT, if room - more_w > 120 { room - more_w } else { room });
            if to + more_w < r.x {
                c.text(to, 24, more, 24, false, DIM);
            }
        }
        if wide {
            self.draw_pdf_where(c);
        }
        self.icon_button(c, Rect::new(w - 430, 8, 56, 56), Icon::Search, Act::Pdf(if finding { P::FindClose } else { P::Find }), finding, true);
        if !pages {
            self.icon_button(c, Rect::new(w - 368, 8, 56, 56), Icon::Fit, Act::Fit, false, true);
            self.icon_button(c, Rect::new(w - 306, 8, 56, 56), Icon::Panel, Act::Panel, strip, true);
        }
        self.button(c, Rect::new(w - 134, 11, 116, 50), "Save", Act::Save, BLUE);
        if !pages {
            c.fill(Rect::new(0, TOP, RAIL, h - TOP), SIDE_BG);
            for (k, (i, t, _)) in TOOLS.into_iter().enumerate() {
                let r = Rect::new(14, TOP + 10 + k as i32 * 66, 56, 56);
                self.icon_button(c, r, i, Act::Pdf(P::Tool(t)), tool == t, true);
            }
        }
    }

    pub(super) fn draw_password(&mut self, c: &mut Canvas) {
        let Some(l) = self.locked.take() else { return };
        let up = self.keyboard().map_or(0, |k| k.h);
        let r = centre(self.w as i32, self.h as i32 - up, 640, 300);
        self.sheet_head(c, r, "This PDF is locked");
        c.text_fit(r.x + 26, r.y + 78, &l.name, 24, false, DIM, r.w - 52);
        let q = Rect::new(r.x + 24, r.y + 116, r.w - 48, 56);
        self.draw_field(c, q, &l.field, "Its password", true);
        self.hits.push((q, Act::Pdf(P::Password)));
        if l.wrong {
            c.text(r.x + 28, r.y + 180, "That isn't its password.", 24, false, 0xFF6B60);
        }
        let half = (r.w - 60) / 2;
        self.button(c, Rect::new(r.x + 24, r.y + 220, half, 60), "Open", Act::Pdf(P::Unlock), BLUE);
        self.button(c, Rect::new(r.x + 36 + half, r.y + 220, half, 60), "Cancel", Act::Close, BTN);
        self.locked = Some(l);
        let all = Area::new(0, 0, self.w as i32, self.h as i32);
        self.draw_keyboard(c, all);
    }

    // ---- for the desktop ----

    pub(super) fn pdf_report(&self) -> String {
        let s = self.stage();
        let Some(p) = self.pdf.as_ref() else { return String::new() };
        let marks: usize = p.items.iter().map(|i| i.marks.len()).sum();
        let mut t = format!(
            "undo {}\nredo {}\ndirty {}\nsheet {}\npdf 1\npages {}\npage {}\nzoom {}\nview {}\ntool {:?}\nchosen {}\nmarks {marks}\n",
            (!p.undo.is_empty() || p.typing.is_some()) as u8,
            !p.redo.is_empty() as u8,
            p.dirty() as u8,
            self.sheet_name(),
            p.items.len(),
            p.current(s) + 1,
            (p.zoom * 100.0 + 0.5) as u32,
            if p.pages { "pages" } else { "read" },
            p.tool,
            p.chosen.iter().filter(|c| **c).count(),
        );
        if p.finding {
            t.push_str(&format!("find {} of {}{}\n", p.at.map_or(0, |k| k + 1), p.found.len(), if p.look.is_empty() { "" } else { " so far" }));
        }
        if let Some((k, r)) = p.selected() {
            t.push_str(&format!("words {} on {}\n", r.len(), k + 1));
        }
        t.push_str(&if self.filed == Filed::Yes { format!("file {} {}\n", self.saved.is_some() as u8, p.current(s) + 1) } else { String::from("file none\n") });
        t
    }

    pub(super) fn pdf_tip(&self, a: P) -> Option<&'static str> {
        Some(match a {
            P::Tool(t) => TOOLS.iter().find(|x| x.1 == t)?.2,
            P::Find | P::FindClose => if a == P::Find { "Find words" } else { "Close the search" },
            P::FindNext(on) => if on { "Next place" } else { "Place before" },
            P::Turn(right) => if right { "Turn right" } else { "Turn left" },
            P::Shift(later) => if later { "Move later" } else { "Move earlier" },
            P::Delete => "Delete the chosen pages",
            P::Add => "Add pages of another file or a picture",
            P::Extract => "Save the chosen pages as a file",
            P::ToPicture => "Paint on this page as a picture",
            P::All => "Choose all or none",
            _ => return None,
        })
    }
}

#[cfg(test)]
#[path = "pdf_tests.rs"]
mod tests;
