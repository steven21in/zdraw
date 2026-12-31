//! Writing PDF files: pages of open files, in any order, with their marks. Everything a page
//! uses is copied as it is (only numbered anew); the file itself is new, so what was taken out
//! is really gone.

use super::{Book, Mark, catalog};
use crate::doc::Doc;
use crate::file;
use crate::text::Step;
use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use hayro::hayro_syntax::object::{Array, Dict, MaybeRef, Name, Number, ObjRef, Object, ObjectIdentifier, Stream};
use hayro::hayro_syntax::page::Rotation;
use hayro::kurbo::{Affine, Point, Rect};
use miniz_oxide::deflate::compress_to_vec_zlib;

/// In the catalog of files Draw wrote.
pub(super) const OURS: &[u8] = b"ZarusDraw";
/// In a mark's annotation: the mark as `Mark::to_file` has it.
pub(super) const MARK: &[u8] = b"ZarusMark";
/// Things deeper inside each other than this are left out.
const DEEP: u8 = 60;
/// A picture's longer side becomes this many points at most (A4's).
const LONG: f32 = 842.0;

/// One page of the new file.
#[derive(Clone, Copy)]
pub struct Leaf<'a> {
    pub book: &'a Book,
    pub page: usize,
    /// Quarters to the right, on top of the page's own.
    pub turn: u8,
    pub marks: &'a [Mark],
}

struct Source<'a> {
    book: &'a Book,
    /// New numbers of its objects.
    new: BTreeMap<(u32, i32), u32>,
}

#[derive(Default)]
struct Out<'a> {
    /// Finished objects, by number less one: what it is, and a stream's data.
    objects: Vec<(Vec<u8>, Option<Vec<u8>>)>,
    sources: Vec<Source<'a>>,
    /// Still to be copied: source, old and new number.
    todo: Vec<(usize, ObjRef, u32)>,
}

fn name(out: &mut Vec<u8>, n: &[u8]) {
    out.push(b'/');
    for &b in n {
        if b.is_ascii_alphanumeric() || b"-_.+*:,@&=!$^~|'\"?;".contains(&b) {
            out.push(b);
        } else {
            out.extend_from_slice(format!("#{b:02X}").as_bytes());
        }
    }
    out.push(b' ');
}

fn string(out: &mut Vec<u8>, s: &[u8]) {
    out.push(b'<');
    for b in s {
        out.extend_from_slice(format!("{b:02X}").as_bytes());
    }
    out.push(b'>');
}

fn number(n: &Number) -> String {
    let f = n.as_f64();
    if f == f as i64 as f64 { format!("{} ", f as i64) } else { format!("{f:.6} ") }
}

/// Text for a PDF: UTF-16 once a letter needs it.
fn words(t: &str) -> Vec<u8> {
    if t.is_ascii() {
        return t.as_bytes().to_vec();
    }
    [0xFE, 0xFF].into_iter().chain(t.encode_utf16().flat_map(u16::to_be_bytes)).collect()
}

impl<'a> Out<'a> {
    fn number(&mut self) -> u32 {
        self.objects.push(Default::default());
        self.objects.len() as u32
    }

    fn put(&mut self, n: u32, what: Vec<u8>, data: Option<Vec<u8>>) {
        self.objects[n as usize - 1] = (what, data);
    }

    fn add(&mut self, what: String, data: Option<Vec<u8>>) -> u32 {
        let n = self.number();
        self.put(n, what.into_bytes(), data);
        n
    }

    fn source(&mut self, book: &'a Book) -> usize {
        self.sources.iter().position(|s| core::ptr::eq(s.book, book)).unwrap_or_else(|| {
            self.sources.push(Source { book, new: BTreeMap::new() });
            self.sources.len() - 1
        })
    }

    fn reference(&mut self, s: usize, r: ObjRef, out: &mut Vec<u8>) {
        let key = (r.obj_number, r.gen_number);
        let n = match self.sources[s].new.get(&key) {
            Some(&n) => n,
            None => {
                let n = self.number();
                self.sources[s].new.insert(key, n);
                self.todo.push((s, r, n));
                n
            }
        };
        // (0: a page that isn't in the new file.)
        out.extend_from_slice(if n == 0 { String::from("null ") } else { format!("{n} 0 R ") }.as_bytes());
    }

    fn either(&mut self, s: usize, o: &MaybeRef<Object<'_>>, out: &mut Vec<u8>, deep: u8) {
        match o {
            MaybeRef::Ref(r) => self.reference(s, *r, out),
            MaybeRef::NotRef(o) => self.value(s, o, out, deep),
        }
    }

    fn value(&mut self, s: usize, o: &Object<'_>, out: &mut Vec<u8>, deep: u8) {
        if deep > DEEP {
            out.extend_from_slice(b"null ");
            return;
        }
        match o {
            Object::Null(_) | Object::Stream(_) => out.extend_from_slice(b"null "),
            Object::Boolean(b) => out.extend_from_slice(if *b { b"true " } else { b"false " }),
            Object::Number(n) => out.extend_from_slice(number(n).as_bytes()),
            Object::String(t) => string(out, t.as_bytes()),
            Object::Name(n) => name(out, n),
            Object::Array(a) => {
                out.push(b'[');
                for o in a.raw_iter() {
                    self.either(s, &o, out, deep + 1);
                }
                out.push(b']');
            }
            Object::Dict(d) => {
                out.extend_from_slice(b"<<");
                self.entries(s, d, &[], out, deep);
                out.extend_from_slice(b">>");
            }
        }
    }

    fn entries(&mut self, s: usize, d: &Dict<'_>, skip: &[&[u8]], out: &mut Vec<u8>, deep: u8) {
        for (k, v) in d.entries().filter(|(k, _)| !skip.contains(&&k[..])) {
            name(out, &k);
            self.either(s, &v, out, deep + 1);
        }
    }

    fn stream(&mut self, s: usize, n: u32, st: &Stream<'_>) {
        let (d, mut what) = (st.dict(), Vec::new());
        what.extend_from_slice(b"<<");
        // A stream that names how it was locked: it isn't any more, so that goes.
        let first = d.get::<Name>(b"Filter").or_else(|| d.get::<Array>(b"Filter")?.iter::<Name>().next());
        let crypt = first.is_some_and(|f| &*f == b"Crypt");
        self.entries(s, d, if crypt { &[b"Length", b"Filter", b"DecodeParms"] } else { &[b"Length"] }, &mut what, 0);
        if crypt {
            for key in [b"Filter".as_slice(), b"DecodeParms"] {
                if let Some(a) = d.get::<Array>(key) {
                    name(&mut what, key);
                    what.push(b'[');
                    for o in a.raw_iter().skip(1) {
                        self.either(s, &o, &mut what, 0);
                    }
                    what.push(b']');
                }
            }
        }
        what.extend_from_slice(b">>");
        self.put(n, what, Some(st.raw_data().into_owned()));
    }

    /// Copy what was referred to, and what that refers to.
    fn copy(&mut self) {
        while let Some((s, r, n)) = self.todo.pop() {
            let book = self.sources[s].book;
            match book.pdf().xref().get::<Object>(ObjectIdentifier::new(r.obj_number, r.gen_number)) {
                Some(Object::Stream(st)) => self.stream(s, n, &st),
                o => {
                    let mut what = Vec::new();
                    self.value(s, &o.unwrap_or(Object::Boolean(false)), &mut what, 0);
                    self.put(n, what, None);
                }
            }
        }
    }

    fn page(&mut self, l: &Leaf<'a>, n: u32, pages: u32, main: bool) {
        let s = self.source(l.book);
        let page = l.book.page(l.page);
        let raw = page.raw();
        let mut out = format!("<</Type/Page/Parent {pages} 0 R ").into_bytes();
        let mut skip: Vec<&[u8]> = vec![b"Type", b"Parent", b"Rotate", b"Annots", b"MediaBox", b"CropBox", b"Resources", b"PieceInfo"];
        if !main {
            // (They point into lists that stay behind.)
            skip.extend([b"StructParents".as_slice(), b"B"]);
        }
        self.entries(s, raw, &skip, &mut out, 0);
        // What pages can have from the groups they are in.
        for key in [b"Resources".as_slice(), b"CropBox"] {
            if let Some(v) = inherited(raw, key) {
                name(&mut out, key);
                self.either(s, &v, &mut out, 0);
            }
        }
        let m = page.media_box();
        out.extend_from_slice(format!("/MediaBox[{} {} {} {}]", m.x0, m.y0, m.x1, m.y1).as_bytes());
        let own = match page.rotation() {
            Rotation::None => 0,
            Rotation::Horizontal => 1,
            Rotation::Flipped => 2,
            Rotation::FlippedHorizontal => 3,
        };
        out.extend_from_slice(format!("/Rotate {}", (own + l.turn as u32) % 4 * 90).as_bytes());
        let mut notes = Vec::new();
        if let Some(a) = raw.get::<Array>(b"Annots") {
            let drawn = a.iter::<Object>().map(|o| matches!(&o, Object::Dict(d) if d.contains_key(MARK))).collect::<Vec<_>>();
            // (Counted alike only if none is missing.)
            let known = drawn.len() == a.raw_iter().count();
            for (k, o) in a.raw_iter().enumerate().filter(|(k, _)| !known || !drawn[*k]) {
                let _ = k;
                self.either(s, &o, &mut notes, 0);
            }
        }
        for m in l.marks {
            let r = self.mark(l, m, n);
            notes.extend_from_slice(format!("{r} 0 R ").as_bytes());
        }
        if !notes.is_empty() {
            out.extend_from_slice(b"/Annots[");
            out.append(&mut notes);
            out.push(b']');
        }
        out.extend_from_slice(b">>");
        self.put(n, out, None);
    }

    /// A mark as an annotation every reader shows; returns its number.
    fn mark(&mut self, l: &Leaf, m: &Mark, page: u32) -> u32 {
        let size = l.book.size(l.page);
        let back: Affine = l.book.to_ours(l.page).inverse();
        let c = back.as_coeffs();
        let scale = libm::sqrt((c[0] * c[3] - c[1] * c[2]).abs()) as f32;
        let at = |x: f32, y: f32| {
            let p = back * Point::new(x as f64, y as f64);
            (p.x, p.y)
        };
        let b = m.bounds(size).map(|v| v as f64);
        let r = back.transform_rect_bbox(Rect::new(b[0] - 1.0, b[1] - 1.0, b[2] + 1.0, b[3] + 1.0));
        let rect = format!("[{:.2} {:.2} {:.2} {:.2}]", r.x0, r.y0, r.x1, r.y1);
        let color = |c: u32| format!("{:.4} {:.4} {:.4}", (c >> 16 & 255) as f32 / 255.0, (c >> 8 & 255) as f32 / 255.0, (c & 255) as f32 / 255.0);
        let (mut draw, mut more, mut res) = (String::new(), String::new(), "");
        match m {
            Mark::Ink { color: c, width, lines } => {
                let wide = width * scale;
                draw += &format!("{} RG {wide:.2} w 1 J 1 j\n", color(*c));
                more += &format!("/Subtype/Ink/C[{}]/BS<</W {wide:.2}>>/InkList[", color(*c));
                for l in lines {
                    more.push('[');
                    for (k, &(x, y)) in l.iter().enumerate() {
                        let (x, y) = at(x, y);
                        draw += &format!("{x:.2} {y:.2} {}\n", if k == 0 { "m" } else { "l" });
                        more += &format!("{x:.2} {y:.2} ");
                    }
                    if let [(x, y)] = l[..] {
                        // (A dot: a line without length gets its round ends.)
                        let (x, y) = at(x, y);
                        draw += &format!("{x:.2} {y:.2} l\n");
                    }
                    draw += "S\n";
                    more.push(']');
                }
                more.push(']');
            }
            Mark::Light { color: c, boxes } => {
                draw += &format!("/G gs {} rg\n", color(*c));
                more += &format!("/Subtype/Highlight/C[{}]/QuadPoints[", color(*c));
                res = "/ExtGState<</G<</BM/Multiply>>>>";
                for b in boxes {
                    let q = [at(b[0], b[1]), at(b[2], b[1]), at(b[0], b[3]), at(b[2], b[3])];
                    q.iter().for_each(|p| more += &format!("{:.2} {:.2} ", p.0, p.1));
                    for (k, p) in [q[0], q[1], q[3], q[2]].iter().enumerate() {
                        draw += &format!("{:.2} {:.2} {} ", p.0, p.1, if k == 0 { "m" } else { "l" });
                    }
                    draw += "h\n";
                }
                draw += "f\n";
                more.push(']');
            }
            Mark::Words { text, turn } => {
                let at = |p: (f32, f32)| {
                    let (x, y) = super::unturn(size, *turn, p);
                    at(x, y)
                };
                draw += &format!("{} rg\n", color(text.color));
                text.outline(|s| {
                    let mut put = |p: &[(f32, f32)], what: &str| {
                        p.iter().for_each(|&p| draw += &format!("{:.2} {:.2} ", at(p).0, at(p).1));
                        draw += what;
                        draw.push('\n');
                    };
                    match s {
                        Step::Move(p) => put(&[p], "m"),
                        Step::Line(p) => put(&[p], "l"),
                        Step::Curve(a, b, c) => put(&[a, b, c], "c"),
                    }
                });
                draw += "f\n";
                more += &format!("/Subtype/FreeText/DA(/Helv {:.1} Tf {} rg)/Contents", text.size * scale, color(text.color));
                let mut t = Vec::new();
                string(&mut t, &words(&text.words));
                more += core::str::from_utf8(&t).unwrap_or("()");
            }
        }
        let look = self.add(format!("<</Type/XObject/Subtype/Form/BBox{rect}/Resources<<{res}>>/Filter/FlateDecode>>"), Some(compress_to_vec_zlib(draw.as_bytes(), 6)));
        let mut keep = Vec::new();
        string(&mut keep, m.turned(size, l.turn).to_file().as_bytes());
        let keep = String::from_utf8(keep).unwrap_or_default();
        self.add(format!("<</Type/Annot/F 4/P {page} 0 R/Rect{rect}/AP<</N {look} 0 R>>{more}/ZarusMark {keep}>>"), None)
    }

    /// The whole file.
    fn finish(mut self, root: u32, info: u32) -> Vec<u8> {
        let mut out = b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n".to_vec();
        // Where each object is: (kind, place, place in its group).
        let mut places: Vec<(u8, u32, u16)> = vec![(0, 0, 65535)];
        places.resize(self.objects.len() + 1, (0, 0, 0));
        let start = |out: &mut Vec<u8>, places: &mut Vec<(u8, u32, u16)>, n: usize, what: &[u8], data: &[u8]| {
            places[n] = (1, out.len() as u32, 0);
            out.extend_from_slice(format!("{n} 0 obj\n").as_bytes());
            out.extend_from_slice(&what[..what.len() - 2]);
            out.extend_from_slice(format!("/Length {}>>\nstream\n", data.len()).as_bytes());
            out.extend_from_slice(data);
            out.extend_from_slice(b"\nendstream\nendobj\n");
        };
        let mut small = Vec::new();
        for (k, (what, data)) in self.objects.iter_mut().enumerate() {
            match data.take() {
                Some(d) => start(&mut out, &mut places, k + 1, what, &d),
                None => small.push(k),
            }
        }
        // Everything else in groups, packed together.
        for group in small.chunks(100) {
            let (mut list, mut all) = (String::new(), Vec::new());
            let n = places.len();
            places.push((0, 0, 0));
            for (i, &k) in group.iter().enumerate() {
                list += &format!("{} {} ", k + 1, all.len());
                places[k + 1] = (2, n as u32, i as u16);
                all.extend_from_slice(&self.objects[k].0);
                all.push(b'\n');
            }
            let what = format!("<</Type/ObjStm/N {}/First {}/Filter/FlateDecode>>", group.len(), list.len());
            let mut data = list.into_bytes();
            data.append(&mut all);
            start(&mut out, &mut places, n, what.as_bytes(), &compress_to_vec_zlib(&data, 6));
        }
        let (at, n) = (out.len(), places.len());
        places.push((1, at as u32, 0));
        let table: Vec<u8> = places.iter().flat_map(|p| [p.0].into_iter().chain(p.1.to_be_bytes()).chain(p.2.to_be_bytes())).collect();
        let what = format!("<</Type/XRef/Size {}/W[1 4 2]/Root {root} 0 R/Info {info} 0 R/Filter/FlateDecode>>", n + 1);
        start(&mut out, &mut Vec::from_iter(vec![(0, 0, 0); n + 1]), n, what.as_bytes(), &compress_to_vec_zlib(&table, 6));
        out.extend_from_slice(format!("startxref\n{at}\n%%EOF\n").as_bytes());
        out
    }
}

fn inherited<'a>(page: &Dict<'a>, key: &[u8]) -> Option<MaybeRef<Object<'a>>> {
    let mut at = page.clone();
    for _ in 0..40 {
        if let Some(v) = at.get_raw::<Object>(key) {
            return Some(v);
        }
        at = at.get::<Dict>(b"Parent")?;
    }
    None
}

/// A new file of these pages. `main`: the file they mostly come from, whose contents list,
/// forms and named places are kept.
pub fn write(leaves: &[Leaf], main: Option<&Book>) -> Vec<u8> {
    let mut o = Out::default();
    let (root, pages, info) = (o.number(), o.number(), o.number());
    let numbers: Vec<u32> = leaves.iter().map(|_| o.number()).collect();
    // References to pages lead to where they are now; to pages left out, nowhere.
    for (l, &n) in leaves.iter().zip(&numbers) {
        let s = o.source(l.book);
        let page = l.book.page(l.page).raw().obj_id();
        if let Some(id) = page {
            o.sources[s].new.entry((id.obj_number, id.gen_number)).or_insert(n);
        }
    }
    for s in &mut o.sources {
        for p in s.book.pdf().pages().iter() {
            if let Some(id) = p.raw().obj_id() {
                s.new.entry((id.obj_number, id.gen_number)).or_insert(0);
            }
        }
    }
    for (l, &n) in leaves.iter().zip(&numbers) {
        o.page(l, n, pages, main.is_some_and(|m| core::ptr::eq(m, l.book)));
    }
    let kids: String = numbers.iter().map(|n| format!("{n} 0 R ")).collect();
    o.put(pages, format!("<</Type/Pages/Count {}/Kids[{kids}]>>", numbers.len()).into_bytes(), None);
    let mut c = format!("<</Type/Catalog/Pages {pages} 0 R/ZarusDraw true").into_bytes();
    let mut i = b"<</Producer(Draw)".to_vec();
    if let Some(m) = main {
        if let Some(d) = catalog(m.pdf()) {
            let s = o.source(m);
            // (Page numbers and signatures' rights fit only the file as it was.)
            let skip: [&[u8]; 6] = [b"Type", b"Pages", b"Perms", b"PageLabels", b"Extensions", OURS];
            o.entries(s, &d, &skip, &mut c, 0);
        }
        let d = m.pdf().metadata();
        for (key, v) in [(b"Title".as_slice(), &d.title), (b"Author", &d.author), (b"Subject", &d.subject), (b"Keywords", &d.keywords), (b"Creator", &d.creator)] {
            if let Some(v) = v {
                name(&mut i, key);
                string(&mut i, v);
            }
        }
    }
    c.extend_from_slice(b">>");
    i.extend_from_slice(b">>");
    o.put(root, c, None);
    o.put(info, i, None);
    o.copy();
    o.finish(root, info)
}

/// The data of a PNG made by `file::png_of`.
fn inside(png: &[u8]) -> Vec<u8> {
    let (mut at, mut out) = (8, Vec::new());
    while let Some(h) = png.get(at..at + 8) {
        let n = u32::from_be_bytes([h[0], h[1], h[2], h[3]]) as usize;
        if &h[4..] == b"IDAT" {
            out.extend_from_slice(&png[at + 8..at + 8 + n]);
        }
        at += n + 12;
    }
    out
}

/// A picture as a file of one page.
pub fn picture(doc: &Doc) -> Result<Vec<u8>, String> {
    let (w, h) = (doc.w, doc.h);
    let clear = doc.has_alpha();
    let jpeg = file::write_jpeg(doc, 92)?;
    // Drawings stay exact; photos would get many times larger that way.
    let exact = (w * h <= 6_000_000).then(|| {
        inside(&file::png_of(w, h, 3, |y, row| {
            if !clear {
                return doc.row_for_file(y, false, row);
            }
            // (White where nothing is painted.)
            let mut all = Vec::new();
            doc.row_for_file(y, true, &mut all);
            for p in all.chunks_exact(4) {
                row.extend(p[..3].iter().map(|&c| ((c as u32 * p[3] as u32 + 255 * (255 - p[3] as u32) + 127) / 255) as u8));
            }
        }))
    });
    let (data, how) = match exact {
        Some(e) if e.len() < jpeg.len() * 3 / 2 => (e, format!("/Filter/FlateDecode/DecodeParms<</Predictor 15/Colors 3/BitsPerComponent 8/Columns {w}>>")),
        _ => (jpeg, String::from("/Filter/DCTDecode")),
    };
    let k = (LONG / w.max(h) as f32).min(0.75);
    let (pw, ph) = (w as f32 * k, h as f32 * k);
    let mut o = Out::default();
    let (root, pages, info) = (o.number(), o.number(), o.number());
    let image = o.add(format!("<</Type/XObject/Subtype/Image/Width {w}/Height {h}/ColorSpace/DeviceRGB/BitsPerComponent 8{how}>>"), Some(data));
    let draw = o.add(String::from("<<>>"), Some(format!("q {pw:.3} 0 0 {ph:.3} 0 0 cm /I Do Q").into_bytes()));
    let page = o.add(format!("<</Type/Page/Parent {pages} 0 R/MediaBox[0 0 {pw:.3} {ph:.3}]/Contents {draw} 0 R/Resources<</XObject<</I {image} 0 R>>>>>>"), None);
    o.put(pages, format!("<</Type/Pages/Count 1/Kids[{page} 0 R]>>").into_bytes(), None);
    o.put(root, format!("<</Type/Catalog/Pages {pages} 0 R/ZarusDraw true>>").into_bytes(), None);
    o.put(info, b"<</Producer(Draw)>>".to_vec(), None);
    Ok(o.finish(root, info))
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
