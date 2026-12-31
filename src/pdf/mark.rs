//! What is drawn on pages: pen lines, highlights and words. They stay apart from the page, so
//! that they can be taken off again, also after the file was saved and opened once more.

use super::{pixels, quarter, turn, turn_box, turned, unturn};
use crate::doc::Area;
use crate::text::Text;
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

/// Most points or boxes one mark read from a file may have.
const MOST: usize = 100_000;

#[derive(Clone, PartialEq, Debug)]
pub enum Mark {
    Ink { color: u32, width: f32, lines: Vec<Vec<(f32, f32)>> },
    /// Highlighted: what is below shows through.
    Light { color: u32, boxes: Vec<[f32; 4]> },
    /// Words, upright (and at `text`'s x and y) once the page is turned `turn` quarters.
    Words { text: Text, turn: u8 },
}

fn numbers<const N: usize>(t: &str) -> Option<[f32; N]> {
    let mut out = [0.0; N];
    let mut p = t.split(',');
    for o in &mut out {
        *o = p.next()?.parse().ok().filter(|v: &f32| v.is_finite() && v.abs() < 1e5)?;
    }
    p.next().is_none().then_some(out)
}

impl Mark {
    pub fn to_file(&self) -> String {
        match self {
            Mark::Ink { color, width, lines } => {
                let mut t = format!("i {color:06x} {width:.2} ");
                for (k, l) in lines.iter().enumerate() {
                    t += if k > 0 { ";" } else { "" };
                    for (n, p) in l.iter().enumerate() {
                        t += &format!("{}{:.2},{:.2}", if n > 0 { " " } else { "" }, p.0, p.1);
                    }
                }
                t
            }
            Mark::Light { color, boxes } => {
                let mut t = format!("l {color:06x} ");
                for (k, b) in boxes.iter().enumerate() {
                    t += &format!("{}{:.2},{:.2},{:.2},{:.2}", if k > 0 { ";" } else { "" }, b[0], b[1], b[2], b[3]);
                }
                t
            }
            Mark::Words { text, turn } => format!("t {turn} {}", text.to_file()),
        }
    }

    pub fn from_file(t: &str) -> Option<Mark> {
        let (kind, rest) = t.split_once(' ')?;
        let (first, rest) = rest.split_once(' ')?;
        let color = || u32::from_str_radix(first, 16).ok().filter(|c| *c <= 0xFF_FFFF);
        match kind {
            "i" => {
                let (width, rest) = rest.split_once(' ')?;
                let [width] = numbers(width)?;
                let mut lines = Vec::new();
                let mut n = 0;
                for l in rest.split(';') {
                    let l: Vec<(f32, f32)> = l.split(' ').map(|p| numbers(p).map(|[x, y]| (x, y))).collect::<Option<_>>()?;
                    n += l.len();
                    if n > MOST {
                        return None;
                    }
                    lines.push(l);
                }
                Some(Mark::Ink { color: color()?, width: width.clamp(0.1, 200.0), lines })
            }
            "l" => {
                let boxes: Vec<[f32; 4]> = rest.split(';').take(MOST).map(numbers).collect::<Option<_>>()?;
                Some(Mark::Light { color: color()?, boxes })
            }
            "t" => Some(Mark::Words { turn: first.parse().ok().filter(|t| *t < 4)?, text: Text::from_file(rest)? }),
            _ => None,
        }
    }

    /// The same on the page of `size` once that page's own turn is `t` quarters more.
    pub(super) fn turned(&self, size: (f32, f32), t: u8) -> Mark {
        match self {
            Mark::Ink { color, width, lines } => Mark::Ink { color: *color, width: *width, lines: lines.iter().map(|l| l.iter().map(|&p| turn(size, t, p)).collect()).collect() },
            Mark::Light { color, boxes } => Mark::Light { color: *color, boxes: boxes.iter().map(|&b| turn_box(size, t, b)).collect() },
            Mark::Words { text, turn } => Mark::Words { text: text.clone(), turn: (turn + 4 - (t & 3)) & 3 },
        }
    }

    /// The box around it, on the page of `size`.
    pub fn bounds(&self, size: (f32, f32)) -> [f32; 4] {
        let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        let mut add = |x0: f32, y0: f32, x1: f32, y1: f32| b = [b[0].min(x0), b[1].min(y0), b[2].max(x1), b[3].max(y1)];
        match self {
            Mark::Ink { width, lines, .. } => {
                let r = width / 2.0;
                lines.iter().flatten().for_each(|p| add(p.0 - r, p.1 - r, p.0 + r, p.1 + r));
            }
            Mark::Light { boxes, .. } => boxes.iter().for_each(|b| add(b[0], b[1], b[2], b[3])),
            Mark::Words { text, turn } => {
                let a = text.laid().bounds();
                let (p, q) = (unturn(size, *turn, (a.0, a.1)), unturn(size, *turn, (a.2, a.3)));
                add(p.0.min(q.0), p.1.min(q.1), p.0.max(q.0), p.1.max(q.1));
            }
        }
        b
    }

    /// Whether it is within `far` points of `p`.
    pub fn hit(&self, size: (f32, f32), p: (f32, f32), far: f32) -> bool {
        let inside = |b: [f32; 4]| p.0 >= b[0] - far && p.0 <= b[2] + far && p.1 >= b[1] - far && p.1 <= b[3] + far;
        match self {
            Mark::Ink { width, lines, .. } => lines.iter().any(|l| {
                let near = |a: (f32, f32), b| apart(p, a, b) <= far + width / 2.0;
                l.windows(2).any(|w| near(w[0], w[1])) || l.first().is_some_and(|&a| near(a, a))
            }),
            Mark::Light { boxes, .. } => boxes.iter().any(|&b| inside(b)),
            Mark::Words { .. } => inside(self.bounds(size)),
        }
    }
}

/// How far `p` is from the line from `a` to `b`.
fn apart(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let long = dx * dx + dy * dy;
    let t = if long > 0.0 { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / long).clamp(0.0, 1.0) } else { 0.0 };
    libm::hypotf(p.0 - a.0 - dx * t, p.1 - a.1 - dy * t)
}

/// `c` over `under`, `v` of 255.
fn mix(c: u32, under: u32, v: u32) -> u32 {
    let f = |s: u32| {
        let (a, b) = (c >> s & 255, under >> s & 255);
        ((a * v + b * (255 - v) + 127) / 255) << s
    };
    f(16) | f(8) | f(0)
}

fn times(c: u32, under: u32) -> u32 {
    let f = |s: u32| ((c >> s & 255) * (under >> s & 255) / 255) << s;
    f(16) | f(8) | f(0)
}

/// Draw marks on the picture `px` (`w` across) of a page of `size` turned `t` quarters.
pub fn paint(marks: &[Mark], px: &mut [u32], w: usize, size: (f32, f32), t: u8) {
    let h = px.len() / w.max(1);
    let k = w as f32 / turned(size, t).0;
    let all = Area::new(0, 0, w as i32, h as i32);
    let m = quarter(size, t);
    let at = |(x, y): (f32, f32)| ((m[0] * x + m[2] * y + m[4]) * k, (m[1] * x + m[3] * y + m[5]) * k);
    for mark in marks {
        match mark {
            Mark::Ink { color, width, lines } => {
                // (Never thinner than a hair, else it vanishes on small pages.)
                let r = (width * k / 2.0).max(0.35);
                let b = turn_box(size, t, mark.bounds(size)).map(|v| v * k);
                let a = pixels([b[0] - 1.0, b[1] - 1.0, b[2] + 1.0, b[3] + 1.0]).and(all);
                if a.empty() {
                    continue;
                }
                // How much of each pixel is covered, by the line's nearest part.
                let aw = (a.x1 - a.x0) as usize;
                let mut ink = vec![0u8; aw * (a.y1 - a.y0) as usize];
                for l in lines {
                    let pts: Vec<(f32, f32)> = l.iter().map(|&p| at(p)).collect();
                    let mut piece = |p: (f32, f32), q: (f32, f32)| {
                        let s = pixels([p.0.min(q.0) - r - 1.0, p.1.min(q.1) - r - 1.0, p.0.max(q.0) + r + 1.0, p.1.max(q.1) + r + 1.0]).and(a);
                        for y in s.y0..s.y1 {
                            let row = &mut ink[(y - a.y0) as usize * aw..][..aw];
                            for x in s.x0..s.x1 {
                                let v = r + 0.5 - apart((x as f32 + 0.5, y as f32 + 0.5), p, q);
                                let o = &mut row[(x - a.x0) as usize];
                                *o = (*o).max((v.clamp(0.0, 1.0) * 255.0) as u8);
                            }
                        }
                    };
                    pts.windows(2).for_each(|p| piece(p[0], p[1]));
                    if let [p] = pts[..] {
                        piece(p, p);
                    }
                }
                for (i, &v) in ink.iter().enumerate().filter(|v| *v.1 > 0) {
                    let o = &mut px[(a.y0 as usize + i / aw) * w + a.x0 as usize + i % aw];
                    *o = mix(*color, *o, v as u32);
                }
            }
            Mark::Light { color, boxes } => {
                let done: Vec<Area> = boxes.iter().map(|&b| pixels(turn_box(size, t, b).map(|v| v * k)).and(all)).collect();
                for (n, a) in done.iter().enumerate().filter(|a| !a.1.empty()) {
                    for y in a.y0..a.y1 {
                        for x in a.x0..a.x1 {
                            // (Where two boxes meet, once is enough.)
                            if !done[n.saturating_sub(3)..n].iter().any(|b| x >= b.x0 && x < b.x1 && y >= b.y0 && y < b.y1) {
                                let o = &mut px[y as usize * w + x as usize];
                                *o = times(*color, *o);
                            }
                        }
                    }
                }
            }
            Mark::Words { text, turn } => {
                // Upright first, then turned as the page is.
                let up = turned(size, *turn);
                let big = Text { size: text.size * k, x: text.x * k, y: text.y * k, ..text.clone() };
                let r = big.draw(Area::new(-20, -20, libm::ceilf(up.0 * k) as i32 + 20, libm::ceilf(up.1 * k) as i32 + 20));
                let q = quarter((up.0 * k, up.1 * k), (t + 4 - turn) & 3);
                for (i, &p) in r.px.iter().enumerate().filter(|p| p.1 >> 24 != 0) {
                    let (x, y) = (r.x as f32 + (i % r.w) as f32 + 0.5, r.y as f32 + (i / r.w) as f32 + 0.5);
                    let (x, y) = (libm::floorf(q[0] * x + q[2] * y + q[4]) as i32, libm::floorf(q[1] * x + q[3] * y + q[5]) as i32);
                    if x >= 0 && y >= 0 && x < all.x1 && y < all.y1 {
                        let o = &mut px[y as usize * w + x as usize];
                        *o = crate::doc::over(p, *o | 0xFF00_0000) & 0xFF_FFFF;
                    }
                }
            }
        }
    }
}
