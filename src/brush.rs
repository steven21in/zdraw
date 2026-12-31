//! Brushes: the tip's shape, and turning finger points into evenly spaced dabs.

use crate::doc::{Area, Doc, Look};
use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicPtr, Ordering};

/// Entries of a tip's table (by squared distance).
pub const STEPS: usize = 2048;

/// How strong a dab is (0..=65535) by the squared distance from its centre, where
/// `STEPS` is (radius + 1) squared: no square roots while painting.
pub struct Tip(pub [u16; STEPS]);

impl Tip {
    /// `hard`: 1 = a solid disc with a smooth edge, 0 = soft from the centre out.
    pub fn new(r: f32, hard: f32) -> Tip {
        let reach = r + 1.0;
        let mut t = [0u16; STEPS];
        // The edge is always at least about a pixel wide, so it isn't jagged.
        let inner = (r * hard.clamp(0.0, 1.0)).min(r - 0.5).max(0.0);
        let outer = r + 0.5;
        // A brush under a pixel wide paints fainter instead of narrower.
        let top = if r < 0.75 { (r / 0.75).max(0.2) } else { 1.0 };
        for (i, v) in t.iter_mut().enumerate() {
            let d = libm::sqrtf((i as f32 + 0.5) / STEPS as f32) * reach;
            let k = ((outer - d) / (outer - inner)).clamp(0.0, 1.0);
            let k = if hard > 0.95 { k } else { k * k * (3.0 - 2.0 * k) };
            *v = (k * top * 65535.0) as u16;
        }
        Tip(t)
    }
}

/// What can be set about a brush, each 0..=100 (`Brush::set`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Set {
    /// How crisp the edge is.
    Hard,
    /// How much paint one dab leaves.
    Flow,
    /// How far apart the dabs are, in percent of the width.
    Gap,
    /// How flat the tip is, and how it is turned (100: half a turn).
    Flat,
    Angle,
    /// How much the paper shows through.
    Grain,
    /// How far the hairs stand apart.
    Bristle,
    /// Small drops all over the width instead of one tip.
    Spray,
    /// How much thinner a fast line gets.
    Thin,
    /// How far the line lags behind the finger, evening it out.
    Smooth,
}

pub const SETS: usize = 10;

impl Set {
    pub const ALL: [(&'static str, Set); SETS] = [
        ("Hard edge", Set::Hard),
        ("Paint", Set::Flow),
        ("Spacing", Set::Gap),
        ("Flat tip", Set::Flat),
        ("Angle", Set::Angle),
        ("Paper grain", Set::Grain),
        ("Bristles", Set::Bristle),
        ("Spray", Set::Spray),
        ("Thin when fast", Set::Thin),
        ("Smooth line", Set::Smooth),
    ];
}

/// A brush's settings, by `Set`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Brush(pub [u8; SETS]);

impl Brush {
    #[rustfmt::skip]
    pub const READY: [(&'static str, Brush); 8] = [
        //                       hard flow gap flat angle grain hairs spray thin smooth
        ("Round",         Brush([100, 100,  8,  0,  0,    0,    0,    0,    0,   0])),
        ("Ink pen",       Brush([100, 100,  8,  0,  0,    0,    0,    0,   65,  30])),
        ("Soft airbrush", Brush([  0,  28, 12,  0,  0,    0,    0,    0,    0,   0])),
        ("Dry bristle",   Brush([ 90, 100,  4,  0,  0,    3,   62,    0,    0,  20])),
        ("Pencil",        Brush([ 60,  45, 10,  0,  0,   50,    0,    0,   25,   0])),
        ("Chalk",         Brush([ 80, 100,  8,  0,  0,   62,    0,    0,    0,   0])),
        ("Marker",        Brush([100, 100,  5, 72, 25,    0,    0,    0,    0,  10])),
        ("Spray can",     Brush([ 70,  60,  5,  0,  0,    0,    0,   90,    0,   0])),
    ];
    pub const ROUND: Brush = Brush::READY[0].1;
    pub const SOFT: Brush = Brush::READY[2].1;
    /// Whole in the middle, fading towards the edge (retouching).
    pub const FIRM: Brush = Brush([70, 100, 8, 0, 0, 0, 0, 0, 0, 0]);

    pub fn get(&self, s: Set) -> f32 {
        self.0[s as usize] as f32 / 100.0
    }
}

/// Noise that is as often in any part of 0..=255 as in any other. It repeats after
/// `NOISE` steps both ways.
const NOISE: usize = 256;

struct Textures {
    /// Paper: blotches a few pixels wide.
    paper: Vec<u8>,
    /// Hairs: across the brush, and slowly changing along the line.
    hairs: Vec<u8>,
}

fn hash(x: u32, y: u32) -> u32 {
    let mut h = x.wrapping_mul(0x9E37_79B1) ^ y.wrapping_mul(0x85EB_CA77) ^ 0x5bd1_e995;
    h = (h ^ h >> 15).wrapping_mul(0x2C1B_3C6D);
    h = (h ^ h >> 12).wrapping_mul(0x297A_2D39);
    h ^ h >> 15
}

impl Textures {
    /// Made the first time a brush needs them, then kept.
    fn get() -> &'static Textures {
        static KEPT: AtomicPtr<Textures> = AtomicPtr::new(core::ptr::null_mut());
        let p = KEPT.load(Ordering::Acquire);
        if !p.is_null() {
            // SAFETY: it came from `Box::leak` below and never changes.
            return unsafe { &*p };
        }
        let t: &'static mut Textures = Box::leak(Box::new(Textures::new()));
        KEPT.store(t, Ordering::Release);
        t
    }

    fn new() -> Textures {
        Textures { paper: noise(&[(8, 8, 0.35), (2, 2, 1.0), (1, 1, 0.9)]), hairs: noise(&[(32, 32, 0.5), (8, 64, 1.0), (4, 64, 1.0), (2, 32, 0.4)]) }
    }
}

/// Smooth noise from grids (cell width, cell height, weight), spread evenly.
fn noise(grids: &[(usize, usize, f32)]) -> Vec<u8> {
    let mut v = vec![0f32; NOISE * NOISE];
    for (g, &(cw, ch, weight)) in grids.iter().enumerate() {
        let (nx, ny) = (NOISE / cw, NOISE / ch);
        let at = |x: usize, y: usize| (hash((x % nx) as u32 + g as u32 * 977, (y % ny) as u32) & 0xFFFF) as f32 / 65535.0;
        let ease = |t: f32| t * t * (3.0 - 2.0 * t);
        for y in 0..NOISE {
            let (gy, fy) = (y / ch, ease((y % ch) as f32 / ch as f32));
            for x in 0..NOISE {
                let (gx, fx) = (x / cw, ease((x % cw) as f32 / cw as f32));
                let a = at(gx, gy) + (at(gx + 1, gy) - at(gx, gy)) * fx;
                let b = at(gx, gy + 1) + (at(gx + 1, gy + 1) - at(gx, gy + 1)) * fx;
                v[y * NOISE + x] += (a + (b - a) * fy) * weight;
            }
        }
    }
    let mut order: Vec<u32> = (0..v.len() as u32).collect();
    order.sort_unstable_by(|&a, &b| v[a as usize].total_cmp(&v[b as usize]));
    let mut out = vec![0u8; v.len()];
    for (rank, &i) in order.iter().enumerate() {
        out[i as usize] = (rank * 256 / v.len()) as u8;
    }
    out
}

/// How much paint can stay where the texture is `n` high, for a texture this strong,
/// where the brush presses `p` hard (all 0..=1).
#[inline]
fn holds(n: f32, strong: f32, p: f32, crisp: f32) -> f32 {
    let edge = strong * 1.35 - 0.45 + (1.0 - p) * strong * 0.6;
    ((n - edge) * crisp).clamp(0.0, 1.0)
}

/// A stroke being drawn: smooths the finger's points and places the dabs.
pub struct Pen {
    b: Brush,
    /// Radius at full width (picture pixels).
    r: f32,
    tip: Tip,
    /// The table's radius (where the width changes, the tip follows in steps).
    tip_r: f32,
    /// Smoothed point, and the middle between it and the one before.
    at: (f32, f32),
    mid: (f32, f32),
    /// Distance left until the next dab, and the width now.
    left: f32,
    width: f32,
    /// The width it is on its way to.
    want: f32,
    /// Which way the line goes (None: it hasn't gone anywhere), and how far it went.
    dir: Option<(f32, f32)>,
    gone: f32,
    textures: Option<&'static Textures>,
    rand: u32,
}

impl Pen {
    /// Put the pen down (one dab, unless the brush has to know which way it goes).
    pub fn down(doc: &mut Doc, b: Brush, size: f32, x: f32, y: f32) -> Pen {
        let r = (size / 2.0).max(0.3);
        let width = 1.0 - b.get(Set::Thin) * 0.6923;
        let grainy = b.0[Set::Grain as usize] > 0 || b.0[Set::Bristle as usize] > 0;
        let mut p = Pen {
            b,
            r,
            tip: Tip::new(1.0, 1.0),
            tip_r: 0.0,
            at: (x, y),
            mid: (x, y),
            left: 0.0,
            width,
            want: width,
            dir: None,
            gone: 0.0,
            textures: grainy.then(Textures::get),
            rand: hash(x.to_bits(), y.to_bits()),
        };
        if b.0[Set::Bristle as usize] == 0 {
            p.dab(doc, x, y);
            p.left = p.gap();
        }
        p
    }

    fn gap(&self) -> f32 {
        let d = 2.0 * self.r * self.width * (1.0 - self.b.get(Set::Flat) * 0.7);
        // (Sprayed drops cover the width together.)
        (d * self.b.get(Set::Gap).max(0.01)).max(0.5)
    }

    /// The next random number, 0..1.
    fn dice(&mut self) -> f32 {
        self.rand = hash(self.rand, 0x1234_5677);
        (self.rand >> 8) as f32 / (1 << 24) as f32
    }

    fn dab(&mut self, doc: &mut Doc, x: f32, y: f32) {
        let spray = self.b.get(Set::Spray);
        let full = self.r * self.width;
        if spray == 0.0 {
            return self.touch(doc, x, y, full);
        }
        let r = (full * (1.0 - spray) * (1.0 - spray) + 0.3 * spray * libm::sqrtf(full)).max(0.7);
        // Enough drops for a cover that gets denser with every pass.
        let n = (libm::sqrtf(full / r) * 3.0) as usize + 1;
        for _ in 0..n.min(24) {
            let (a, d) = (self.dice() * 6.2832, self.dice());
            // (More of them near the middle.)
            let d = (full - r).max(0.0) * d * spray;
            self.touch(doc, x + libm::cosf(a) * d, y + libm::sinf(a) * d, r);
        }
    }

    /// One tip `r` in radius at (x, y).
    fn touch(&mut self, doc: &mut Doc, x: f32, y: f32, r: f32) {
        if (r - self.tip_r).abs() > self.tip_r * 0.012 {
            self.tip = Tip::new(r, self.b.get(Set::Hard));
            self.tip_r = r;
        }
        let (r, flow) = (self.tip_r, (self.b.get(Set::Flow) * 256.0 + 0.5) as u32);
        let (flat, grain, hairs) = (self.b.get(Set::Flat), self.b.get(Set::Grain), self.b.get(Set::Bristle));
        if flat + grain + hairs == 0.0 {
            return doc.dab(x, y, r, &self.tip, flow);
        }
        let reach = r + 1.0;
        let inv = STEPS as f32 / (reach * reach);
        let a = self.b.get(Set::Angle) * core::f32::consts::PI;
        let (co, si) = (libm::cosf(a), libm::sinf(a));
        // (Never thinner than about a pixel.)
        let squeeze = 1.0 / (1.0 - flat * 0.9).max((1.0 / r).min(1.0));
        let (dx, dy) = self.dir.unwrap_or((1.0, 0.0));
        // Where in the hairs' table this dab is: across, and along the line.
        let hair = (NOISE as f32 / 4.0) / r.max(4.0) * (r / 40.0).clamp(0.5, 2.0);
        let along = (self.gone / (r.max(4.0) * 0.12)) as usize % NOISE * NOISE;
        let (tip, textures) = (&self.tip, self.textures);
        doc.dab_rows(x, y, reach, |row, x0, y0| {
            let oy = y0 as f32 + 0.5 - y;
            let paper = textures.map(|t| &t.paper[(y0.rem_euclid(NOISE as i32)) as usize * NOISE..][..NOISE]);
            for (i, v) in row.iter_mut().enumerate() {
                let ox = (x0 + i as i32) as f32 + 0.5 - x;
                let (u, w) = (ox * co + oy * si, (oy * co - ox * si) * squeeze);
                let q = ((u * u + w * w) * inv) as usize;
                if q >= STEPS || tip.0[q] == 0 {
                    continue;
                }
                let press = tip.0[q] as u32;
                let mut most = 1.0;
                if let (Some(t), Some(paper)) = (textures, paper) {
                    let p = press as f32 / 65535.0;
                    if grain > 0.0 {
                        let n = paper[((x0 + i as i32) & (NOISE as i32 - 1)) as usize] as f32 / 255.0;
                        most *= holds(n, grain, p, 1.7);
                    }
                    if hairs > 0.0 {
                        let c = ((oy * dx - ox * dy) * hair + NOISE as f32 * 4.0) as usize % NOISE;
                        most *= holds(t.hairs[along + c] as f32 / 255.0, hairs, p, 2.6);
                    }
                }
                let most = (most * 65535.0) as u32;
                if (*v as u32) < most {
                    *v += ((most - *v as u32) * (press * flow >> 8) >> 16) as u16;
                }
            }
        });
    }

    /// The finger moved to (x, y), `ms` after the last point.
    pub fn to(&mut self, doc: &mut Doc, x: f32, y: f32, ms: f32) {
        // The panel's points come in small steps on one axis at a time: ease towards
        // them, and curve through the middles.
        let ease = 0.5 * (1.0 - 0.94 * self.b.get(Set::Smooth));
        self.ease(doc, x, y, ms, ease);
    }

    fn ease(&mut self, doc: &mut Doc, x: f32, y: f32, ms: f32, ease: f32) {
        let (px, py) = self.at;
        let n = (px + (x - px) * ease, py + (y - py) * ease);
        let thin = self.b.get(Set::Thin);
        if thin > 0.0 {
            // Faster is thinner, slower is thicker.
            let v = libm::hypotf(n.0 - px, n.1 - py) * 2.0 / ms.max(1.0) / self.r.max(1.0);
            let want = (1.1 - v * 1.5).clamp(1.0 - thin, 1.0);
            self.want += (want - self.want) * 0.25;
        }
        let m = ((px + n.0) / 2.0, (py + n.1) / 2.0);
        self.curve(doc, self.mid, self.at, m);
        self.mid = m;
        self.at = n;
    }

    /// The finger lifted at (x, y): finish the line there.
    pub fn up(&mut self, doc: &mut Doc, x: f32, y: f32) {
        // A line that lags behind catches up in a few steps, so it keeps its curve.
        let mut n = (self.b.get(Set::Smooth) * 12.0) as usize;
        while n > 0 && libm::hypotf(x - self.at.0, y - self.at.1) > 1.0 {
            self.ease(doc, x, y, 8.0, 0.35);
            n -= 1;
        }
        self.curve(doc, self.mid, self.at, (x, y));
        if self.dir.is_none() && self.b.0[Set::Bristle as usize] > 0 {
            self.dab(doc, x, y); // (only a tap)
        }
    }

    /// Dabs along a curve from `a` to `c` bending towards `b`.
    fn curve(&mut self, doc: &mut Doc, a: (f32, f32), b: (f32, f32), c: (f32, f32)) {
        let len = libm::hypotf(b.0 - a.0, b.1 - a.1) + libm::hypotf(c.0 - b.0, c.1 - b.1);
        let n = (len / 2.0) as usize + 1;
        let mut last = a;
        for i in 1..=n.min(4000) {
            let t = i as f32 / n.min(4000) as f32;
            let u = 1.0 - t;
            let p = (u * u * a.0 + 2.0 * u * t * b.0 + t * t * c.0, u * u * a.1 + 2.0 * u * t * b.1 + t * t * c.1);
            let mut seg = libm::hypotf(p.0 - last.0, p.1 - last.1);
            if seg > 0.01 {
                let to = ((p.0 - last.0) / seg, (p.1 - last.1) / seg);
                // (Turning takes a moment, so the hairs don't jump.)
                let k = (seg / (self.r * 0.5).max(1.0)).min(1.0);
                let d = self.dir.map_or(to, |d| (d.0 + (to.0 - d.0) * k, d.1 + (to.1 - d.1) * k));
                let l = libm::hypotf(d.0, d.1);
                self.dir = Some(if l > 0.1 { (d.0 / l, d.1 / l) } else { to });
            }
            while seg >= self.left && seg > 0.0 {
                let k = self.left / seg;
                last = (last.0 + (p.0 - last.0) * k, last.1 + (p.1 - last.1) * k);
                seg -= self.left;
                self.dab(doc, last.0, last.1);
                self.left = self.gap();
                self.width += (self.want - self.width) * (self.left / self.r).min(1.0);
                self.gone += self.left;
            }
            self.left -= seg;
            last = p;
        }
    }
}

/// What a brush's line looks like: how strong it is at each pixel of a `w` x `h` box.
pub fn sample(b: Brush, size: f32, w: usize, h: usize) -> Vec<u8> {
    let mut d = Doc::for_layers(w, h, Area::new(0, 0, w as i32, h as i32));
    d.load_layer(Look::plain("sample"), true, &crate::file::Picture::new(1, 1, alloc::vec![0]), 0, 0);
    let mut d = d.loaded(0);
    let at = |t: f32| (h as f32 * 0.3 + t * (w as f32 - h as f32 * 0.6), h as f32 * (0.5 - 0.2 * libm::sinf(t * 6.0)));
    d.stroke_begin(0, 255, false);
    let p = at(0.0);
    let mut pen = Pen::down(&mut d, b, size, p.0, p.1);
    let n = 40;
    for i in 1..=n {
        let t = i as f32 / n as f32;
        // Slow, fast in the middle, slow.
        let p = at(t);
        pen.to(&mut d, p.0, p.1, 6.0 + 30.0 * (1.0 - libm::sinf(t * 3.14)));
    }
    let p = at(1.0);
    pen.up(&mut d, p.0, p.1);
    d.stroke_end();
    (0..w * h).map(|i| (d.layer_at(0, (i % w) as i32, (i / w) as i32) >> 24) as u8).collect()
}

/// A line of plain dabs through `pts` (tests).
#[cfg(test)]
pub fn dab_all(doc: &mut Doc, pts: &[(f32, f32)], r: f32, tip: &Tip) -> crate::doc::Area {
    for w in pts.windows(2) {
        let n = (libm::hypotf(w[1].0 - w[0].0, w[1].1 - w[0].1) / (r * 0.2)) as usize + 1;
        for i in 0..=n {
            let t = i as f32 / n as f32;
            doc.dab(w[0].0 + (w[1].0 - w[0].0) * t, w[0].1 + (w[1].1 - w[0].1) * t, r, tip, 256);
        }
    }
    doc.stroke_apply()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tips() {
        let t = Tip::new(20.0, 1.0);
        assert_eq!(t.0[0], 65535);
        assert_eq!(t.0[STEPS - 1], 0);
        let s = Tip::new(20.0, 0.0);
        assert!(s.0.windows(2).all(|w| w[0] >= w[1]));
        assert!(s.0[STEPS / 4] < 50000 && s.0[STEPS / 4] > 10000);
    }

    fn draw(b: Brush, size: f32) -> Doc {
        let mut d = Doc::blank(800, 300, 0xFFFFFF);
        d.stroke_begin(0, 255, false);
        let mut p = Pen::down(&mut d, b, size, 50.0, 150.0);
        for i in 1..15 {
            p.to(&mut d, 50.0 + i as f32 * 50.0, 150.0, 8.0);
        }
        p.up(&mut d, 750.0, 150.0);
        d.stroke_end();
        d
    }

    #[test]
    fn a_stroke_has_no_gaps() {
        for (name, b) in Brush::READY {
            for size in [1.0, 12.0, 60.0] {
                if ["Spray can", "Pencil", "Chalk"].contains(&name) || size == 1.0 && name != "Round" {
                    continue; // (these are meant to be broken, or faint)
                }
                let d = draw(b, size);
                for x in 55..740 {
                    let r = (size / 2.0) as i32 + 2;
                    let v = (150 - r..=150 + r).map(|y| d.color_at(x, y).unwrap() & 0xFF).min().unwrap();
                    assert!(v < 175, "{name} {size}: gap at {x} ({v})");
                }
            }
        }
    }

    /// How much of the line's middle is covered, 0..=1.
    fn cover(d: &Doc, half: i32) -> f32 {
        let mut n = 0;
        for y in 150 - half..150 + half {
            for x in 200..600 {
                n += 255 - (d.color_at(x, y).unwrap() & 0xFF);
            }
        }
        n as f32 / (400 * 2 * half * 255) as f32
    }

    #[test]
    fn textures() {
        let c = |i: usize| cover(&draw(Brush::READY[i].1, 60.0), 20);
        assert!(c(0) > 0.99);
        for i in [3, 4, 5] {
            assert!((0.2..0.85).contains(&c(i)), "{}: {}", Brush::READY[i].0, c(i));
        }
        assert!((0.05..0.95).contains(&c(7)), "spray {}", c(7));
        // Hairs run along the line: rows differ, columns hardly.
        let d = draw(Brush::READY[3].1, 60.0);
        let at = |x: i32, y: i32| (d.color_at(x, y).unwrap() & 0xFF) as i32;
        let (mut along, mut across) = (0, 0);
        for y in 135..165 {
            for x in 200..600 {
                along += (at(x, y) - at(x + 3, y)).abs();
                across += (at(x, y) - at(x, y + 3)).abs();
            }
        }
        assert!(across > along * 2, "{along} {across}");
        // The same place of the paper shows the same grain, whatever the stroke.
        assert_eq!(noise(&[(2, 2, 1.0)]), noise(&[(2, 2, 1.0)]));
    }

    #[test]
    fn smoothing_evens_out_a_shaky_line() {
        let wobble = |smooth: u8| {
            let mut b = Brush::ROUND;
            b.0[Set::Smooth as usize] = smooth;
            let mut d = Doc::blank(1200, 300, 0xFFFFFF);
            d.stroke_begin(0, 255, false);
            let mut p = Pen::down(&mut d, b, 4.0, 50.0, 150.0);
            for i in 1..200 {
                p.to(&mut d, 50.0 + i as f32 * 5.0, 150.0 + if i / 2 % 2 == 0 { 6.0 } else { -6.0 }, 8.0);
            }
            p.up(&mut d, 1050.0, 150.0);
            d.stroke_end();
            // It still ends where the finger did.
            assert!(d.color_at(1049, 150).unwrap() & 0xFF < 100);
            let ys = |x: i32| (100..200).filter(|&y| d.color_at(x, y).unwrap() & 0xFF < 128).map(|y| (y - 150).abs()).max().unwrap();
            (300..700).map(ys).max().unwrap()
        };
        assert!(wobble(80) < wobble(0), "{} {}", wobble(80), wobble(0));
        assert!(wobble(80) <= 3);
    }

    #[test]
    #[ignore = "a picture to look at"]
    fn picture() {
        let mut d = Doc::blank(1600, 1400, 0xFFFFFF);
        for (i, (_, b)) in Brush::READY.iter().enumerate() {
            for (k, size) in [12.0, 40.0, 100.0].into_iter().enumerate() {
                let (x0, y0) = (40.0 + k as f32 * 520.0, 100.0 + i as f32 * 165.0);
                d.stroke_begin(0x1F4E8C, 255, false);
                let mut p = Pen::down(&mut d, *b, size, x0, y0);
                for j in 1..=60 {
                    let t = j as f32 / 60.0;
                    p.to(&mut d, x0 + t * 420.0, y0 - 50.0 * libm::sinf(t * 6.0), 8.0);
                }
                p.up(&mut d, x0 + 420.0, y0 - 50.0 * libm::sinf(6.0));
                d.stroke_end();
            }
        }
        std::fs::write("/tmp/shots/brushes.png", crate::file::write_png(&d)).unwrap();
    }
}
