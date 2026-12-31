//! Turning, mirroring and resizing: a layer's pixels taken out of their tiles, changed
//! as one piece, and put back.

use crate::doc::Area;
use crate::doc::fine::{parts, wide};
use alloc::vec;
use alloc::vec::Vec;
use core::arch::x86_64::*;

/// A block of pixels (multiplied by alpha) with its top left at (x, y) of the picture.
pub struct Raster {
    pub x: i32,
    pub y: i32,
    pub w: usize,
    pub h: usize,
    pub px: Vec<u32>,
}

/// A change of the whole picture's shape.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Shape {
    /// Turned by `angle` degrees (clockwise) about its middle, then this part of it.
    Crop { angle: f32, to: Area },
    Right,
    Left,
    /// Mirrored left to right, or top to bottom.
    FlipX,
    FlipY,
    Resize(usize, usize),
}

impl Shape {
    /// The new size of a `w` x `h` picture.
    pub fn size(&self, w: usize, h: usize) -> (usize, usize) {
        match *self {
            Shape::Crop { to, .. } => ((to.x1 - to.x0).max(1) as usize, (to.y1 - to.y0).max(1) as usize),
            Shape::Right | Shape::Left => (h, w),
            Shape::FlipX | Shape::FlipY => (w, h),
            Shape::Resize(nw, nh) => (nw.max(1), nh.max(1)),
        }
    }

    /// Where a part `a` of a `w` x `h` picture ends up (the box around it).
    pub fn area(&self, w: usize, h: usize, a: Area) -> Area {
        if a.empty() {
            return a;
        }
        let (iw, ih) = (w as i32, h as i32);
        match *self {
            Shape::Crop { angle, to } => {
                let b = if angle == 0.0 {
                    a
                } else {
                    let c = [(a.x0, a.y0), (a.x1, a.y0), (a.x0, a.y1), (a.x1, a.y1)].map(|(x, y)| spin(w, h, angle, x as f32, y as f32));
                    let (lo, hi) = (c.iter().fold((f32::MAX, f32::MAX), |m, p| (m.0.min(p.0), m.1.min(p.1))), c.iter().fold((f32::MIN, f32::MIN), |m, p| (m.0.max(p.0), m.1.max(p.1))));
                    Area::new(libm::floorf(lo.0) as i32, libm::floorf(lo.1) as i32, libm::ceilf(hi.0) as i32, libm::ceilf(hi.1) as i32)
                };
                Area::new(b.x0 - to.x0, b.y0 - to.y0, b.x1 - to.x0, b.y1 - to.y0)
            }
            Shape::Right => Area::new(ih - a.y1, a.x0, ih - a.y0, a.x1),
            Shape::Left => Area::new(a.y0, iw - a.x1, a.y1, iw - a.x0),
            Shape::FlipX => Area::new(iw - a.x1, a.y0, iw - a.x0, a.y1),
            Shape::FlipY => Area::new(a.x0, ih - a.y1, a.x1, ih - a.y0),
            Shape::Resize(nw, nh) => {
                let f = |v: i32, n: usize, o: usize, up: bool| {
                    let v = v as i64 * n as i64;
                    let o = o as i64;
                    (if up { -(-v).div_euclid(o) } else { v.div_euclid(o) }) as i32
                };
                Area::new(f(a.x0, nw, w, false), f(a.y0, nh, h, false), f(a.x1, nw, w, true), f(a.y1, nh, h, true))
            }
        }
    }

    /// Do it to a piece of a `w` x `h` picture.
    pub fn apply(&self, w: usize, h: usize, r: Raster) -> Raster {
        let a = self.area(w, h, Area::new(r.x, r.y, r.x + r.w as i32, r.y + r.h as i32));
        let (nw, nh) = ((a.x1 - a.x0).max(0) as usize, (a.y1 - a.y0).max(0) as usize);
        let (rw, rh, px) = (r.w, r.h, &r.px);
        let from = |f: &dyn Fn(usize, usize) -> usize| (0..nw * nh).map(|i| px[f(i % nw, i / nw)]).collect();
        let px: Vec<u32> = match *self {
            Shape::Crop { angle: 0.0, .. } => r.px,
            Shape::Crop { .. } | Shape::Resize(..) => self.between(w, h, &r, &|i| unpack(px[i])).1.into_iter().map(pack).collect(),
            Shape::Right => from(&|x, y| (rh - 1 - x) * rw + y),
            Shape::Left => from(&|x, y| x * rw + rw - 1 - y),
            Shape::FlipX => from(&|x, y| y * rw + rw - 1 - x),
            Shape::FlipY => from(&|x, y| (rh - 1 - y) * rw + x),
        };
        Raster { x: a.x0, y: a.y0, w: nw, h: nh, px }
    }
}

impl Shape {
    /// `apply` to a layer with finer colours: its pixels, and what was rounded off them.
    pub fn apply_fine(&self, w: usize, h: usize, px: Raster, rest: Raster) -> (Raster, Raster) {
        // (Where pixels only change places, both do the same.)
        if !matches!(self, Shape::Resize(..)) && !matches!(self, Shape::Crop { angle, .. } if *angle != 0.0) {
            return (self.apply(w, h, px), self.apply(w, h, rest));
        }
        let v = |i: usize| wide(px.px[i], rest.px[i]);
        let (a, out) = self.between(w, h, &px, &v);
        let mut p = Raster { x: a.x0, y: a.y0, w: (a.x1 - a.x0).max(0) as usize, h: (a.y1 - a.y0).max(0) as usize, px: Vec::with_capacity(out.len()) };
        let mut f = Vec::with_capacity(out.len());
        for v in out {
            let (a, b) = parts(v);
            p.px.push(a);
            f.push(b);
        }
        let f = Raster { px: f, ..p };
        (p, f)
    }

    /// Resize or turn by any angle: the pixels fall between the old ones. `at` gives
    /// an old one.
    fn between(&self, w: usize, h: usize, r: &Raster, at: &impl Fn(usize) -> __m128) -> (Area, Vec<__m128>) {
        let a = self.area(w, h, Area::new(r.x, r.y, r.x + r.w as i32, r.y + r.h as i32));
        let (nw, nh) = ((a.x1 - a.x0).max(0) as usize, (a.y1 - a.y0).max(0) as usize);
        let out = match *self {
            Shape::Resize(tw, th) => {
                let (kx, ky) = (tw as f64 / w as f64, th as f64 / h as f64);
                let across = weights(nw, r.w, kx, a.x0 as f64 - r.x as f64 * kx);
                let down = weights(nh, r.h, ky, a.y0 as f64 - r.y as f64 * ky);
                resample(at, r.w, r.h, &across, &down)
            }
            Shape::Crop { angle, to } => {
                let (sin, cos) = (libm::sinf(-angle.to_radians()), libm::cosf(-angle.to_radians()));
                let (mx, my) = (w as f32 / 2.0, h as f32 / 2.0);
                let mut out = Vec::with_capacity(nw * nh);
                for y in 0..nh {
                    let dy = (a.y0 + to.y0) as f32 + y as f32 + 0.5 - my;
                    for x in 0..nw {
                        let dx = (a.x0 + to.x0) as f32 + x as f32 + 0.5 - mx;
                        out.push(smooth(&r.px, at, r.w, r.h, mx + dx * cos - dy * sin - r.x as f32, my + dx * sin + dy * cos - r.y as f32));
                    }
                }
                out
            }
            _ => Vec::new(),
        };
        (a, out)
    }
}

/// Where a point goes when a `w` x `h` picture turns by `angle` about its middle.
pub fn spin(w: usize, h: usize, angle: f32, x: f32, y: f32) -> (f32, f32) {
    let (sin, cos) = (libm::sinf(angle.to_radians()), libm::cosf(angle.to_radians()));
    let (mx, my) = (w as f32 / 2.0, h as f32 / 2.0);
    let (dx, dy) = (x - mx, y - my);
    (mx + dx * cos - dy * sin, my + dx * sin + dy * cos)
}

/// The usual sharp cubic (Catmull-Rom) at distance `t`.
fn cubic(t: f32) -> f32 {
    let t = libm::fabsf(t);
    if t < 1.0 {
        (1.5 * t - 2.5) * t * t + 1.0
    } else if t < 2.0 {
        ((-0.5 * t + 2.5) * t - 4.0) * t + 2.0
    } else {
        0.0
    }
}

/// Four channel sums back into a pixel whose colours don't exceed its alpha.
#[inline(always)]
pub fn pack(v: __m128) -> u32 {
    // SAFETY: SSE2 is part of x86-64.
    unsafe {
        let v = _mm_max_ps(v, _mm_setzero_ps());
        let v = _mm_min_ps(v, _mm_min_ps(_mm_shuffle_ps(v, v, 0xFF), _mm_set1_ps(255.0)));
        let i = _mm_cvtps_epi32(v);
        let i = _mm_packs_epi32(i, i);
        _mm_cvtsi128_si32(_mm_packus_epi16(i, i)) as u32
    }
}

#[inline(always)]
pub fn unpack(p: u32) -> __m128 {
    // SAFETY: SSE2 is part of x86-64.
    unsafe {
        let z = _mm_setzero_si128();
        _mm_cvtepi32_ps(_mm_unpacklo_epi16(_mm_unpacklo_epi8(_mm_cvtsi32_si128(p as i32), z), z))
    }
}

/// The picture between its pixels, at (x, y); nothing outside.
fn smooth(px: &[u32], at: &impl Fn(usize) -> __m128, w: usize, h: usize, x: f32, y: f32) -> __m128 {
    if x < 0.0 || y < 0.0 || x >= w as f32 || y >= h as f32 {
        // SAFETY: SSE2 is part of x86-64.
        return unsafe { _mm_setzero_ps() };
    }
    let (x, y) = (x - 0.5, y - 0.5);
    let (ix, iy) = (libm::floorf(x), libm::floorf(y));
    let (fx, fy) = (x - ix, y - iy);
    let (ix, iy) = (ix as i32, iy as i32);
    let near = |v: i32, n: usize| v.clamp(0, n as i32 - 1) as usize;
    let xs = [near(ix - 1, w), near(ix, w), near(ix + 1, w), near(ix + 2, w)];
    let wx = [cubic(fx + 1.0), cubic(fx), cubic(1.0 - fx), cubic(2.0 - fx)];
    // Most of a layer is often one colour or empty.
    let first = px[near(iy, h) * w + xs[1]];
    let mut same = true;
    // SAFETY: SSE2 is part of x86-64.
    unsafe {
        let mut sum = _mm_setzero_ps();
        for j in 0..4 {
            let row = near(iy - 1 + j, h) * w;
            let mut r = _mm_setzero_ps();
            for i in 0..4 {
                same &= px[row + xs[i]] == first;
                r = _mm_add_ps(r, _mm_mul_ps(at(row + xs[i]), _mm_set1_ps(wx[i])));
            }
            sum = _mm_add_ps(sum, _mm_mul_ps(r, _mm_set1_ps(cubic(fy + 1.0 - j as f32))));
        }
        if same { at(near(iy, h) * w + xs[1]) } else { sum }
    }
}

/// For each of `n` new pixels: the first old one it is made of, and their shares.
fn weights(n: usize, old: usize, k: f64, shift: f64) -> Vec<(usize, Vec<f32>)> {
    // Made smaller, each new pixel gathers all the old ones it covers.
    let wide = (1.0 / k).max(1.0);
    (0..n)
        .map(|i| {
            let at = (i as f64 + 0.5 + shift) / k - 0.5;
            let (lo, hi) = (libm::ceil(at - 2.0 * wide) as i64, libm::floor(at + 2.0 * wide) as i64);
            let last = old as i64 - 1;
            let start = lo.clamp(0, last);
            let mut v = vec![0f32; (hi.clamp(0, last) - start + 1) as usize];
            for j in lo..=hi {
                // (Past the edge its last pixel counts again.)
                v[(j.clamp(0, last) - start) as usize] += cubic(((j as f64 - at) / wide) as f32);
            }
            let sum: f32 = v.iter().sum();
            v.iter_mut().for_each(|w| *w /= sum);
            (start as usize, v)
        })
        .collect()
}

fn resample(at: &impl Fn(usize) -> __m128, w: usize, h: usize, across: &[(usize, Vec<f32>)], down: &[(usize, Vec<f32>)]) -> Vec<__m128> {
    let nw = across.len();
    let mut out = Vec::with_capacity(nw * down.len());
    // Rows already resized across, as many as one new row needs.
    let keep = down.iter().map(|d| d.1.len()).max().unwrap_or(1);
    let mut rows: Vec<(usize, Vec<__m128>)> = (0..keep).map(|_| (usize::MAX, Vec::new())).collect();
    for (from, share) in down {
        for y in *from..(*from + share.len()).min(h) {
            let slot = &mut rows[y % keep];
            if slot.0 != y {
                slot.0 = y;
                slot.1.clear();
                slot.1.extend(across.iter().map(|(x, share)| {
                    // SAFETY: SSE2 is part of x86-64.
                    unsafe { share.iter().enumerate().fold(_mm_setzero_ps(), |s, (i, &k)| _mm_add_ps(s, _mm_mul_ps(at(y * w + x + i), _mm_set1_ps(k)))) }
                }));
            }
        }
        for x in 0..nw {
            // SAFETY: SSE2 is part of x86-64.
            out.push(unsafe { share.iter().enumerate().fold(_mm_setzero_ps(), |s, (i, &k)| _mm_add_ps(s, _mm_mul_ps(rows[(from + i) % keep].1[x], _mm_set1_ps(k)))) });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(w: usize, h: usize) -> Raster {
        Raster { x: 0, y: 0, w, h, px: (0..w * h).map(|i| 0xFF00_0000 | (i as u32).wrapping_mul(2654435761) >> 8).collect() }
    }

    #[test]
    fn turns_and_flips_come_back() {
        let was = sample(7, 4).px;
        for (a, b) in [(Shape::Right, Shape::Left), (Shape::FlipX, Shape::FlipX), (Shape::FlipY, Shape::FlipY)] {
            let r = a.apply(7, 4, sample(7, 4));
            let (w, h) = a.size(7, 4);
            assert!((r.x, r.y, r.w, r.h) == (0, 0, w, h) && r.px != was);
            let r = b.apply(w, h, r);
            assert!((r.w, r.h) == (7, 4) && r.px == was, "{a:?}");
        }
        // Clockwise: the top left goes to the top right.
        assert_eq!(Shape::Right.apply(7, 4, sample(7, 4)).px[3], was[0]);
    }

    #[test]
    fn a_piece_goes_where_the_whole_takes_it() {
        let whole = sample(40, 30);
        for s in [Shape::Right, Shape::Left, Shape::FlipX, Shape::FlipY, Shape::Crop { angle: 7.0, to: Area::new(5, 5, 35, 25) }] {
            let all = s.apply(40, 30, sample(40, 30));
            let mut part = Raster { x: 10, y: 8, w: 20, h: 12, px: Vec::new() };
            for y in 0..12 {
                part.px.extend_from_slice(&whole.px[(y + 8) * 40 + 10..][..20]);
            }
            let p = s.apply(40, 30, part);
            // (Its middle: at its edges a piece has other neighbours.)
            let (cx, cy) = (p.x + p.w as i32 / 2, p.y + p.h as i32 / 2);
            assert_eq!(p.px[(cy - p.y) as usize * p.w + (cx - p.x) as usize], all.px[(cy - all.y) as usize * all.w + (cx - all.x) as usize], "{s:?}");
        }
    }

    #[test]
    fn resizing_keeps_colours_and_edges() {
        let flat = Raster { x: 0, y: 0, w: 50, h: 40, px: vec![0xFF40_80C0; 2000] };
        for (w, h) in [(25, 20), (13, 77), (120, 96), (1, 1)] {
            let r = Shape::Resize(w, h).apply(50, 40, Raster { px: flat.px.clone(), ..flat });
            assert!((r.w, r.h) == (w, h) && r.px.iter().all(|&p| p == 0xFF40_80C0), "{w} x {h}");
        }
        // Half black, half white: still so, with a narrow border.
        let px = (0..4000).map(|i| if i % 100 < 50 { 0xFF00_0000 } else { 0xFFFF_FFFFu32 }).collect();
        let r = Shape::Resize(50, 20).apply(100, 40, Raster { x: 0, y: 0, w: 100, h: 40, px });
        assert!(r.px[..23].iter().all(|&p| p == 0xFF00_0000) && r.px[27..50].iter().all(|&p| p == 0xFFFF_FFFF));
    }

    #[test]
    fn turning_a_little_keeps_the_middle() {
        let r = Raster { x: 0, y: 0, w: 60, h: 40, px: vec![0xFF10_2030; 2400] };
        let q = Shape::Crop { angle: 10.0, to: Area::new(10, 10, 50, 30) }.apply(60, 40, r);
        for y in 0..20i32 {
            for x in 0..40i32 {
                assert_eq!(q.px[(y - q.y) as usize * q.w + (x - q.x) as usize], 0xFF10_2030);
            }
        }
        assert_eq!(q.px[0], 0);
        let (x, y) = spin(60, 40, 90.0, 30.0, 0.0);
        assert!((x - 50.0).abs() < 0.01 && (y - 20.0).abs() < 0.01);
    }
}
