//! Letters for pictures: typefaces as outlines, lines of text laid out, and drawn at
//! any size. The files are made by fonts/mkfonts.py.

use crate::raster::Raster;
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Align {
    Left,
    Middle,
    Right,
}

/// Name, file, and the bold one (some have only one weight).
pub const FACES: [(&str, &[u8], Option<&[u8]>); 5] = [
    ("Sans", include_bytes!("../fonts/sans.lzo"), Some(include_bytes!("../fonts/sans-bold.lzo"))),
    ("Serif", include_bytes!("../fonts/serif.lzo"), Some(include_bytes!("../fonts/serif-bold.lzo"))),
    ("Mono", include_bytes!("../fonts/mono.lzo"), Some(include_bytes!("../fonts/mono-bold.lzo"))),
    ("Hand", include_bytes!("../fonts/hand.lzo"), Some(include_bytes!("../fonts/hand-bold.lzo"))),
    ("Poster", include_bytes!("../fonts/poster.lzo"), None),
];

/// Longest text of one layer (letters).
pub const LONGEST: usize = 2000;
pub const SIZES: (f32, f32) = (6.0, 1000.0);

/// What a text layer says, and how.
#[derive(Clone, PartialEq, Debug)]
pub struct Text {
    pub words: String,
    pub face: u8,
    pub bold: bool,
    pub align: Align,
    /// Pixels from line to line, about.
    pub size: f32,
    /// 0xRRGGBB
    pub color: u32,
    /// The top of the first line; its left end, middle or right end.
    pub x: f32,
    pub y: f32,
}

/// A piece of a letter's outline.
pub enum Step {
    Move((f32, f32)),
    Line((f32, f32)),
    Curve((f32, f32), (f32, f32), (f32, f32)),
}

struct Font<'a>(&'a [u8]);

impl<'a> Font<'a> {
    fn u16(&self, at: usize) -> usize {
        self.0.get(at..at + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]) as usize)
    }

    fn i16(&self, at: usize) -> f32 {
        self.u16(at) as u16 as i16 as f32
    }

    /// Where each letter's record begins, by its number; then where the pairs begin.
    fn letters(&self) -> Vec<usize> {
        let mut at = 16;
        let mut v = Vec::from([at]);
        for _ in 0..self.u16(10) {
            let n = self.u16(at + 4);
            at += 6;
            for _ in 0..n {
                at += 1 + 4 * (self.0.get(at).copied().unwrap_or(0).max(1) as usize);
            }
            v.push(at);
        }
        v
    }
}

/// A typeface ready for use.
struct Face<'a> {
    font: Font<'a>,
    letters: Vec<usize>,
    /// Units per em, ascent, height of a line.
    em: f32,
    up: f32,
    line: f32,
}

impl Face<'_> {
    fn get(face: u8, bold: bool) -> Face<'static> {
        let f = &FACES[face as usize % FACES.len()];
        let font = Font(f.2.filter(|_| bold).unwrap_or(f.1));
        let (em, up, down) = (font.u16(4) as f32, font.i16(6), font.i16(8));
        Face { letters: font.letters(), em, up, line: up - down, font }
    }

    fn find(&self, c: char) -> usize {
        let n = self.letters.len() - 1;
        let at = |c: char| self.letters[..n].binary_search_by_key(&(c as usize), |&a| self.font.u16(a)).ok();
        at(c).or_else(|| at('?')).map_or(0, |i| self.letters[i])
    }

    fn width(&self, letter: usize) -> f32 {
        self.font.u16(letter + 2) as f32
    }

    /// How much closer (or further apart) these two are.
    fn pair(&self, a: char, b: char) -> f32 {
        let at = self.letters[self.letters.len() - 1];
        let (mut lo, mut hi) = (0, self.font.u16(12) | self.font.u16(14) << 16);
        while lo < hi {
            let m = (lo + hi) / 2;
            let e = at + m * 6;
            match (self.font.u16(e), self.font.u16(e + 2)).cmp(&(a as usize, b as usize)) {
                core::cmp::Ordering::Equal => return self.font.i16(e + 4),
                core::cmp::Ordering::Less => lo = m + 1,
                core::cmp::Ordering::Greater => hi = m,
            }
        }
        0.0
    }
}

/// Text laid out: where each letter is.
pub struct Laid {
    /// For every letter and one past the last: its left end and its line.
    pub at: Vec<(f32, usize)>,
    /// The left end, width and top of each line.
    pub lines: Vec<(f32, f32, f32)>,
    /// How high a line is.
    pub high: f32,
}

impl Laid {
    /// Left, top, right and bottom of it all.
    pub fn bounds(&self) -> (f32, f32, f32, f32) {
        let mut b = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for &(x, w, y) in &self.lines {
            b = (b.0.min(x), b.1.min(y), b.2.max(x + w), b.3.max(y + self.high));
        }
        b
    }

    /// The letter a point is before.
    pub fn letter(&self, x: f32, y: f32) -> usize {
        let line = (((y - self.lines[0].2) / self.high).max(0.0) as usize).min(self.lines.len() - 1);
        let mut best = (f32::MAX, 0);
        for (i, a) in self.at.iter().enumerate().filter(|a| a.1.1 == line) {
            let d = libm::fabsf(a.0 - x);
            if d < best.0 {
                best = (d, i);
            }
        }
        best.1
    }
}

impl Text {
    pub fn laid(&self) -> Laid {
        self.lay(&Face::get(self.face, self.bold))
    }

    fn lay(&self, f: &Face) -> Laid {
        let k = self.size / f.em;
        let high = f.line * k;
        let (mut at, mut lines) = (Vec::new(), Vec::new());
        for (n, line) in self.words.split('\n').enumerate() {
            let first = at.len();
            let (mut x, mut last) = (0.0, None);
            for c in line.chars() {
                x += last.map_or(0.0, |l| f.pair(l, c)) * k;
                at.push((x, n));
                x += f.width(f.find(c)) * k;
                last = Some(c);
            }
            at.push((x, n));
            let left = self.x - match self.align {
                Align::Left => 0.0,
                Align::Middle => x / 2.0,
                Align::Right => x,
            };
            at[first..].iter_mut().for_each(|a| a.0 += left);
            lines.push((left, x, self.y + n as f32 * high));
        }
        Laid { at, lines, high }
    }

    /// The letters as pixels (colours multiplied by alpha), inside `within`.
    pub fn draw(&self, within: crate::doc::Area) -> Raster {
        let f = Face::get(self.face, self.bold);
        let laid = self.lay(&f);
        let b = laid.bounds();
        // (Some letters reach over their place.)
        let q = self.size * 0.5 + 2.0;
        let i = |v: f32| v.clamp(-1e6, 1e6) as i32;
        let a = crate::doc::Area::new(i(b.0 - q) - 1, i(b.1 - q) - 1, i(b.2 + q) + 1, i(b.3 + q) + 1).and(within);
        if a.empty() {
            return Raster { x: 0, y: 0, w: 0, h: 0, px: Vec::new() };
        }
        let mut ink = Ink::new((a.x1 - a.x0) as usize, (a.y1 - a.y0) as usize);
        let k = self.size / f.em;
        for (c, &(x, line)) in self.words.chars().zip(&laid.at).filter(|c| c.0 != '\n') {
            let base = laid.lines[line].2 + f.up * k;
            ink.letter(&f, f.find(c), x - a.x0 as f32, base - a.y0 as f32, k);
        }
        let c = self.color & 0xFF_FFFF | 0xFF00_0000;
        Raster { x: a.x0, y: a.y0, w: ink.w, h: ink.h, px: ink.done().into_iter().map(|v| crate::doc::scale(c, v as u32)).collect() }
    }

    /// The letters' outlines, each a closed figure (filled where they wind around a place).
    pub fn outline(&self, mut step: impl FnMut(Step)) {
        let f = Face::get(self.face, self.bold);
        let laid = self.lay(&f);
        let k = self.size / f.em;
        for (c, &(x, line)) in self.words.chars().zip(&laid.at).filter(|c| c.0 != '\n') {
            let y = laid.lines[line].2 + f.up * k;
            let at = f.find(c);
            let (n, mut o) = (f.font.u16(at + 4), at + 6);
            let mut now = (0.0, 0.0);
            for _ in 0..n {
                let what = f.font.0.get(o).copied().unwrap_or(0);
                let p = |i: usize| (x + f.font.i16(o + 1 + i * 4) * k, y - f.font.i16(o + 3 + i * 4) * k);
                // (A curve with one handle is the same as one with two, each two thirds there.)
                let two = |a: (f32, f32), b: (f32, f32)| (a.0 + (b.0 - a.0) * 2.0 / 3.0, a.1 + (b.1 - a.1) * 2.0 / 3.0);
                step(match what {
                    0 => Step::Move(p(0)),
                    1 => Step::Line(p(0)),
                    2 => Step::Curve(two(now, p(0)), two(p(1), p(0)), p(1)),
                    _ => Step::Curve(p(0), p(1), p(2)),
                });
                now = p(what.max(1) as usize - 1);
                o += 1 + 4 * (what.max(1) as usize);
            }
        }
    }

    /// For the layered file: "face bold align size colour x y words".
    pub fn to_file(&self) -> String {
        let words: String = self.words.chars().flat_map(|c| match c {
            '\n' => ['\\', 'n'].into_iter().take(2),
            '\\' => ['\\', '\\'].into_iter().take(2),
            c => [c, ' '].into_iter().take(1),
        }).collect();
        format!("{} {} {} {:.2} {:06x} {:.2} {:.2} {words}", self.face, self.bold as u8, self.align as u8, self.size, self.color & 0xFF_FFFF, self.x, self.y)
    }

    pub fn from_file(t: &str) -> Option<Text> {
        let mut p = t.splitn(8, ' ');
        let mut n = || p.next();
        let num = |t: Option<&str>| t?.parse::<f32>().ok().filter(|v| v.is_finite() && libm::fabsf(*v) < 1e6);
        let face = n()?.parse().ok().filter(|&f: &u8| (f as usize) < FACES.len())?;
        let bold = n()? == "1";
        let align = match n()? {
            "0" => Align::Left,
            "1" => Align::Middle,
            "2" => Align::Right,
            _ => return None,
        };
        let size = num(n()).filter(|s| (SIZES.0..=SIZES.1).contains(s))?;
        let color = u32::from_str_radix(n()?, 16).ok()? & 0xFF_FFFF;
        let (x, y) = (num(n())?, num(n())?);
        let (mut words, mut slash) = (String::new(), false);
        for c in n()?.chars().take(LONGEST * 2) {
            match c {
                _ if slash => words.push(if c == 'n' { '\n' } else { c }),
                '\\' => {}
                c => words.push(c),
            }
            slash = c == '\\' && !slash;
        }
        Some(Text { words, face, bold, align, size, color, x, y })
    }
}

/// Outlines being filled: each edge leaves behind how much it covers in the pixels it
/// crosses, and adding those up along a row gives how much of each pixel is inside.
struct Ink {
    w: usize,
    h: usize,
    /// One more than `w` across.
    sum: Vec<f32>,
}

impl Ink {
    fn new(w: usize, h: usize) -> Ink {
        Ink { w, h, sum: vec![0.0; (w + 2) * h] }
    }

    fn letter(&mut self, f: &Face, at: usize, x: f32, y: f32, k: f32) {
        let (n, mut o) = (f.font.u16(at + 4), at + 6);
        let (mut first, mut now) = ((0.0, 0.0), (0.0, 0.0));
        for _ in 0..n {
            let what = f.font.0.get(o).copied().unwrap_or(0);
            let p = |i: usize| (x + f.font.i16(o + 1 + i * 4) * k, y - f.font.i16(o + 3 + i * 4) * k);
            match what {
                0 => {
                    self.edge(now, first);
                    (first, now) = (p(0), p(0));
                }
                1 => {
                    self.edge(now, p(0));
                    now = p(0);
                }
                _ => {
                    // (Finer for larger letters.)
                    let (a, b, c) = (p(0), if what == 2 { p(0) } else { p(1) }, p(what as usize - 1));
                    let long = libm::hypotf(a.0 - now.0, a.1 - now.1) + libm::hypotf(b.0 - a.0, b.1 - a.1) + libm::hypotf(c.0 - b.0, c.1 - b.1);
                    let steps = (libm::sqrtf(long) as usize + 2).min(48);
                    let from = now;
                    for i in 1..=steps {
                        let t = i as f32 / steps as f32;
                        let u = 1.0 - t;
                        let q = if what == 2 {
                            (u * u * from.0 + 2.0 * u * t * a.0 + t * t * c.0, u * u * from.1 + 2.0 * u * t * a.1 + t * t * c.1)
                        } else {
                            let (e, g, h, j) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
                            (e * from.0 + g * a.0 + h * b.0 + j * c.0, e * from.1 + g * a.1 + h * b.1 + j * c.1)
                        };
                        self.edge(now, q);
                        now = q;
                    }
                }
            }
            o += 1 + 4 * (what.max(1) as usize);
        }
        self.edge(now, first);
    }

    fn edge(&mut self, a: (f32, f32), b: (f32, f32)) {
        if a.1 == b.1 {
            return;
        }
        let (sign, a, b) = if a.1 < b.1 { (1.0, a, b) } else { (-1.0, b, a) };
        let slope = (b.0 - a.0) / (b.1 - a.1);
        let (top, end) = (a.1.max(0.0), b.1.min(self.h as f32));
        let mut y = top;
        while y < end {
            let row = y as usize;
            let next = ((row + 1) as f32).min(end);
            let dy = next - y;
            let limit = |x: f32| x.clamp(0.0, self.w as f32);
            let (x0, x1) = (limit(a.0 + (y - a.1) * slope), limit(a.0 + (next - a.1) * slope));
            let (l, r) = (x0.min(x1), x0.max(x1));
            let line = &mut self.sum[row * (self.w + 2)..][..self.w + 2];
            let (first, last) = (l as usize, r as usize);
            if first == last {
                // Within one pixel: what is right of the edge there, the rest further on.
                let part = 1.0 - (l + r) / 2.0 + first as f32;
                line[first] += sign * dy * part;
                line[first + 1] += sign * dy * (1.0 - part);
            } else {
                // How much of the edge's height lies in each pixel it passes.
                let per = dy / (r - l);
                let mut before = 0.0;
                for i in first..=last {
                    let (p, q) = (l.max(i as f32), r.min((i + 1) as f32));
                    let h = (q - p) * per;
                    // Covered in pixel i: right of what has passed, and half of this.
                    let cover = before + h * (1.0 - ((p + q) / 2.0 - i as f32));
                    let after = before + h;
                    line[i] += sign * (cover - before);
                    line[i + 1] += sign * (after - cover);
                    before = after;
                }
            }
            y = next;
        }
    }

    /// 0..=255 for each pixel.
    fn done(self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.w * self.h);
        for row in self.sum.chunks_exact(self.w + 2) {
            let mut v = 0.0;
            for d in &row[..self.w] {
                v += d;
                out.push((libm::fabsf(v).min(1.0) * 255.0 + 0.5) as u8);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::Area;

    fn text(words: &str) -> Text {
        Text { words: String::from(words), face: 0, bold: false, align: Align::Left, size: 100.0, color: 0x112233, x: 50.0, y: 40.0 }
    }

    const ALL: Area = Area { x0: 0, y0: 0, x1: 2000, y1: 1000 };

    #[test]
    fn edges_cover_what_they_enclose() {
        let mut i = Ink::new(20, 20);
        let p = [(2.5, 3.0), (10.25, 5.5), (12.0, 15.75), (4.0, 12.0)];
        let mut area = 0.0;
        for k in 0..4 {
            let (a, b) = (p[k], p[(k + 1) % 4]);
            i.edge(a, b);
            area += (a.0 * b.1 - b.0 * a.1) / 2.0;
        }
        let sum: f32 = i.done().iter().map(|&v| v as f32 / 255.0).sum();
        assert!((sum - area).abs() < 0.3, "{sum} {area}");
    }

    #[test]
    fn faces_are_whole() {
        for (n, f) in FACES.iter().enumerate() {
            for bold in [false, true] {
                let face = Face::get(n as u8, bold);
                for c in ' '..='~' {
                    assert_eq!(face.font.u16(face.find(c)), c as usize, "{} {c}", f.0);
                }
                let end = face.letters[face.letters.len() - 1] + 6 * (face.font.u16(12) | face.font.u16(14) << 16);
                assert_eq!(end, face.font.0.len(), "{}", f.0);
            }
        }
        // Kerning: A and V go together.
        assert!(Face::get(0, false).pair('A', 'V') < 0.0);
    }

    #[test]
    fn lines_and_places() {
        let mut t = text("Hello\nto all");
        let l = t.laid();
        assert_eq!((l.at.len(), l.lines.len()), (13, 2));
        assert_eq!(l.letter(0.0, 50.0), 0);
        assert_eq!(l.letter(1900.0, 50.0), 5);
        assert_eq!(l.letter(1900.0, 1000.0), 12);
        assert_eq!(l.letter(l.at[8].0 + 1.0, l.lines[1].2 + 5.0), 8);
        t.align = Align::Right;
        let r = t.laid();
        assert!((r.at[5].0 - 50.0).abs() < 0.01 && (r.at[12].0 - 50.0).abs() < 0.01);
        let px = text("I").draw(ALL);
        // An "I" 100 high: a stem of solid colour, nothing beside it.
        assert!(px.px.iter().any(|&p| p == 0xFF11_2233) && px.px.iter().filter(|&&p| p != 0).count() > 300);
        assert!(text("I").draw(Area::new(0, 0, 10, 10)).px.is_empty() || text("I").draw(Area::new(0, 0, 10, 10)).px.iter().all(|&p| p == 0));
    }

    #[test]
    fn there_and_back() {
        for w in ["", "Hello  world", "a\\nb\nc \\", "\"<&>\" 5 % "] {
            let t = Text { align: Align::Middle, bold: true, face: 3, ..text(w) };
            assert_eq!(Text::from_file(&t.to_file()), Some(t));
        }
        for t in ["", "9 0 0 20 000000 0 0 x", "0 0 0 nan 0 0 0 x", "0 0 0 20 0 0 0"] {
            assert_eq!(Text::from_file(t), None, "{t}");
        }
    }

    #[test]
    #[ignore = "a picture to look at"]
    fn picture() {
        let mut out = vec![0xFFFF_FFFFu32; 1400 * 1100];
        let mut y = 20.0;
        for n in 0..5u8 {
            for (bold, size) in [(false, 80.0), (true, 80.0), (false, 24.0)] {
                let mut t = text("AVATAR Text, Quick (fox) & 42% gjpqy @");
                (t.face, t.bold, t.size, t.y, t.x) = (n, bold, size, y, 20.0);
                let r = t.draw(Area::new(0, 0, 1400, 1100));
                for (i, &p) in r.px.iter().enumerate() {
                    let o = &mut out[(r.y as usize + i / r.w) * 1400 + r.x as usize + i % r.w];
                    *o = crate::doc::over(p, *o);
                }
                y += t.laid().high * 0.9;
            }
        }
        std::fs::write("/tmp/shots/text.png", crate::file::write_png(&crate::doc::Doc::from_pixels(1400, 1100, &out))).unwrap();
    }
}
