//! The words on a page and where each letter is, for finding, copying and highlighting.

use super::Book;
use alloc::string::String;
use alloc::vec::Vec;
use core::ops::Range;
use hayro::hayro_interpret::font::{Glyph, GlyphRun};
use hayro::hayro_interpret::hayro_cmap::BfString;
use hayro::hayro_interpret::{BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps, InterpreterCache, InterpreterSettings, SoftMask, interpret_page};
use hayro::kurbo::{Affine, BezPath, Point, Rect};

/// Most letters read from one page.
const MOST: usize = 200_000;

pub struct Letter {
    pub c: char,
    /// Left, top, right, bottom (empty for a space or line end that isn't in the file).
    pub at: [f32; 4],
}

/// The letters in the order the file has them.
#[derive(Default)]
pub struct Page {
    pub letters: Vec<Letter>,
}

/// Text of a PDF string: UTF-16 or UTF-8 if it says so, else one letter a byte.
pub(super) fn text(b: &[u8]) -> String {
    if let Some(b) = b.strip_prefix(b"\xFE\xFF") {
        return char::decode_utf16(b.chunks_exact(2).map(|p| u16::from_be_bytes([p[0], p[1]]))).map(|c| c.unwrap_or('?')).collect();
    }
    let b = b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(b);
    match core::str::from_utf8(b) {
        Ok(t) => String::from(t),
        Err(_) => b.iter().map(|&b| b as char).collect(),
    }
}

struct Reading {
    out: Vec<Letter>,
    /// Where the last letter ended, which way it went (one em long).
    last: Option<(Point, Point, Point)>,
}

pub(super) fn read(book: &Book, k: usize) -> Page {
    let page = book.page(k);
    let size = page.render_dimensions();
    let cache = InterpreterCache::new();
    let area = Rect::new(0.0, 0.0, size.0 as f64, size.1 as f64);
    let mut cx = Context::new(book.to_ours(k), area, &cache, page.xref(), InterpreterSettings::default());
    let mut r = Reading { out: Vec::new(), last: None };
    interpret_page(page, &mut cx, &mut r);
    Page { letters: r.out }
}

impl Reading {
    fn glyph(&mut self, g: &Glyph<'_>, m: Affine) {
        let wide = match g {
            Glyph::Outline(g) => g.advance_width(),
            Glyph::Type3(g) => g.advance_width(),
        };
        let wide = wide.filter(|w| w.is_finite() && *w > 0.0).unwrap_or(500.0) as f64;
        let mut one = [0; 4];
        let long;
        let t = match g.as_unicode() {
            Some(BfString::Char(c)) => &*c.encode_utf8(&mut one),
            Some(BfString::String(s)) => {
                long = s;
                long.as_str()
            }
            None => return,
        };
        let n = t.chars().filter(|c| !c.is_control()).count();
        if n == 0 || self.out.len() > MOST {
            return;
        }
        let o = m * Point::new(0.0, 0.0);
        let along = m * Point::new(1000.0, 0.0) - o;
        let up = m * Point::new(0.0, 1000.0) - o;
        let (em, high) = (along.hypot(), up.hypot());
        if !(em > 0.01 && high > 0.01 && o.is_finite() && em.is_finite() && high.is_finite()) {
            return;
        }
        // A gap or a new line since the last letter?
        if let Some((end, way, _)) = self.last {
            let d = o - end;
            let (ahead, aside) = (d.dot(along) / em, d.cross(along) / em);
            let turned = Point::new(way.x, way.y).to_vec2().dot(along) < 0.8 * em * way.to_vec2().hypot();
            let c = if turned || aside.abs() > high * 0.4 || ahead < -em {
                Some('\n')
            } else if ahead > em * 0.18 {
                Some(' ')
            } else {
                None
            };
            let spaced = self.out.last().is_none_or(|l| l.c == ' ' || l.c == '\n');
            match c {
                Some('\n') if self.out.last().is_some_and(|l| l.c == ' ') => {
                    let l = self.out.len() - 1;
                    self.out[l] = Letter { c: '\n', at: [0.0; 4] };
                }
                Some(c) if !spaced && !t.starts_with(' ') || c == '\n' && !spaced => self.out.push(Letter { c, at: [0.0; 4] }),
                _ => {}
            }
        }
        for (i, c) in t.chars().filter(|c| !c.is_control()).enumerate() {
            let (a, b) = (wide * i as f64 / n as f64, wide * (i + 1) as f64 / n as f64);
            let r = m.transform_rect_bbox(Rect::new(a, -230.0, b, 810.0));
            self.out.push(Letter { c: if c == '\u{A0}' { ' ' } else { c }, at: [r.x0 as f32, r.y0 as f32, r.x1 as f32, r.y1 as f32] });
        }
        self.last = Some((m * Point::new(wide, 0.0), along.to_point(), o));
    }
}

impl<'a> Device<'a> for Reading {
    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, _: &DrawMode) {
        for g in run.glyphs() {
            self.glyph(g, props.transform * g.transform());
        }
    }

    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode, _: bool, _: bool) {}
    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

/// Letters that count as the same when looking for words.
fn plain(c: char) -> char {
    match c {
        '\n' => ' ',
        '\u{2018}' | '\u{2019}' => '\'',
        '\u{201C}' | '\u{201D}' => '"',
        '\u{2010}'..='\u{2014}' => '-',
        c => c.to_lowercase().next().unwrap_or(c),
    }
}

impl Page {
    /// Every place of `what`, whatever its capitals; line ends count as spaces.
    pub fn find(&self, what: &str) -> Vec<Range<usize>> {
        let what: Vec<char> = what.chars().map(plain).collect();
        let all: Vec<char> = self.letters.iter().map(|l| plain(l.c)).collect();
        let (mut out, mut i) = (Vec::new(), 0);
        while !what.is_empty() && i + what.len() <= all.len() {
            if all[i..i + what.len()] == what[..] {
                out.push(i..i + what.len());
                i += what.len();
            } else {
                i += 1;
            }
        }
        out
    }

    /// The letter at (x, y), or the nearest within `far` points.
    pub fn letter(&self, x: f32, y: f32, far: f32) -> Option<usize> {
        let mut best = (far, None);
        for (i, l) in self.letters.iter().enumerate().filter(|(_, l)| l.at[2] > l.at[0]) {
            let a = l.at;
            let dx = (a[0] - x).max(x - a[2]).max(0.0);
            // (Rather a letter further along the line than one of the next line.)
            let dy = (a[1] - y).max(y - a[3]).max(0.0) * 3.0;
            let d = libm::hypotf(dx, dy);
            if d < best.0 || d == 0.0 {
                best = (d, Some(i));
                if d == 0.0 {
                    break;
                }
            }
        }
        best.1
    }

    /// The word letter `i` is in.
    pub fn word(&self, i: usize) -> Range<usize> {
        let ends = |c: char| !(c.is_alphanumeric() || c == '\'' || c == '\u{2019}' || c == '-' || c == '_');
        if self.letters.get(i).is_none_or(|l| ends(l.c)) {
            return i..(i + 1).min(self.letters.len());
        }
        let a = self.letters[..i].iter().rposition(|l| ends(l.c)).map_or(0, |k| k + 1);
        let b = self.letters[i..].iter().position(|l| ends(l.c)).map_or(self.letters.len(), |k| i + k);
        a..b
    }

    pub fn text(&self, r: Range<usize>) -> String {
        self.letters.get(r).unwrap_or(&[]).iter().map(|l| l.c).collect()
    }

    /// One box for each piece of a line in `r`.
    pub fn boxes(&self, r: Range<usize>) -> Vec<[f32; 4]> {
        let mut out: Vec<[f32; 4]> = Vec::new();
        let mut fresh = true;
        for l in self.letters.get(r).unwrap_or(&[]) {
            if l.c == '\n' {
                fresh = true;
            }
            let a = l.at;
            if a[2] <= a[0] {
                continue;
            }
            match out.last_mut().filter(|_| !fresh) {
                Some(b) => *b = [b[0].min(a[0]), b[1].min(a[1]), b[2].max(a[2]), b[3].max(a[3])],
                None => out.push(a),
            }
            fresh = false;
        }
        out
    }
}
