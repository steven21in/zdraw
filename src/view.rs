//! Showing the picture: any zoom, any place, smooth.

use crate::doc::{Area, Doc};
use alloc::vec::Vec;
use core::arch::x86_64::*;

pub const MIN_ZOOM: f32 = 0.02;
pub const MAX_ZOOM: f32 = 32.0;

/// Screen point = picture point * `zoom` + (x, y), inside the stage.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub zoom: f32,
    pub x: f32,
    pub y: f32,
}

impl View {
    /// The whole picture in a `w` x `h` stage with `pad` around it (never enlarged).
    pub fn fit(doc: &Doc, w: usize, h: usize, pad: f32) -> View {
        let (dw, dh) = (doc.w as f32, doc.h as f32);
        let z = ((w as f32 - 2.0 * pad) / dw).min((h as f32 - 2.0 * pad) / dh).clamp(MIN_ZOOM, 1.0);
        View { zoom: z, x: libm::floorf((w as f32 - dw * z) / 2.0), y: libm::floorf((h as f32 - dh * z) / 2.0) }
    }

    pub fn to_doc(&self, x: f32, y: f32) -> (f32, f32) {
        ((x - self.x) / self.zoom, (y - self.y) / self.zoom)
    }

    /// Zoom by `k` keeping the stage point (x, y) where it is.
    pub fn zoom_at(&mut self, k: f32, x: f32, y: f32) {
        let z = (self.zoom * k).clamp(MIN_ZOOM, MAX_ZOOM);
        let k = z / self.zoom;
        self.x = x - (x - self.x) * k;
        self.y = y - (y - self.y) * k;
        self.zoom = z;
    }

    /// Keep some of the picture on the stage.
    pub fn hold(&mut self, doc: &Doc, w: usize, h: usize) {
        let keep = 80.0f32;
        let (dw, dh) = (doc.w as f32 * self.zoom, doc.h as f32 * self.zoom);
        self.x = self.x.clamp(keep.min(dw) - dw, w as f32 - keep.min(dw));
        self.y = self.y.clamp(keep.min(dh) - dh, h as f32 - keep.min(dh));
    }

    /// The stage pixels a part of the picture covers (with a pixel to spare).
    pub fn area(&self, a: Area) -> Area {
        if a.empty() {
            return Area::EMPTY;
        }
        let f = |v: i32, o: f32| v as f32 * self.zoom + o;
        // Smaller copies blend neighbours: a change reaches a little further.
        let m = 2.0 + 2.0 * self.zoom.max(1.0);
        Area::new(
            libm::floorf(f(a.x0, self.x) - m) as i32,
            libm::floorf(f(a.y0, self.y) - m) as i32,
            libm::ceilf(f(a.x1, self.x) + m) as i32,
            libm::ceilf(f(a.y1, self.y) + m) as i32,
        )
    }
}

/// Around the picture.
const AROUND: u32 = 0x0B_0D12;

pub fn around() -> u32 {
    if crate::look::is_light() { 0xCC_D0DA } else { AROUND }
}

/// Which of the picture's smaller copies shows at `zoom` (the one just larger), and
/// how much that one is still scaled.
pub fn level(doc: &Doc, zoom: f32) -> (usize, f32) {
    let (mut l, mut z) = (0, zoom);
    while z <= 0.5 && l + 1 < doc.flat.len() {
        z *= 2.0;
        l += 1;
    }
    (l, z)
}

/// Draw the part `clip` of the stage into `out` (rows `stride` apart; `out[0]` is the
/// stage's top left).
pub fn render(doc: &Doc, v: &View, out: &mut [u32], stride: usize, clip: Area) {
    // The copy just larger than what's shown, then a smooth step down from it.
    let (l, z) = level(doc, v.zoom);
    let (w, h, src) = (&doc.flat[l].0, &doc.flat[l].1, &doc.flat[l].2);
    let (w, h) = (*w, *h);
    let step = (65536.0 / z) as i64;
    // Where the picture is on the stage.
    let (px0, py0) = (libm::floorf(v.x + 0.5) as i32, libm::floorf(v.y + 0.5) as i32);
    let px1 = libm::floorf(v.x + doc.w as f32 * v.zoom + 0.5) as i32;
    let py1 = libm::floorf(v.y + doc.h as f32 * v.zoom + 0.5) as i32;
    let sharp = z >= 3.0;
    let x0 = clip.x0.max(px0).min(clip.x1);
    let x1 = clip.x1.min(px1).max(x0);
    for y in clip.y0..clip.y1 {
        let row = &mut out[y as usize * stride + clip.x0 as usize..y as usize * stride + clip.x1 as usize];
        if y < py0 || y >= py1 || x0 >= x1 {
            row.fill(around());
            continue;
        }
        row[..(x0 - clip.x0) as usize].fill(around());
        row[(x1 - clip.x0) as usize..].fill(around());
        let row = &mut row[(x0 - clip.x0) as usize..(x1 - clip.x0) as usize];
        // Source position of the pixel's middle, in 1/65536: always counted from the
        // picture's corner, so a part drawn alone matches the whole.
        let at = |s: i32, o: f32| ((s as f64 + 0.5 - o as f64) / z as f64 * 65536.0) as i64;
        let mut sx = at(px0, v.x) + (x0 - px0) as i64 * step;
        let sy = at(py0, v.y) + (y - py0) as i64 * step;
        if sharp {
            let r = &src[((sy >> 16).clamp(0, h as i64 - 1)) as usize * w..][..w];
            for o in row {
                *o = r[((sx >> 16).max(0) as usize).min(w - 1)] & 0xFF_FFFF;
                sx += step;
            }
            continue;
        }
        let sy = (sy - 32768).clamp(0, ((h - 1) as i64) << 16);
        let y0 = (sy >> 16) as usize;
        let fy = (sy >> 8 & 0xFF) as i16;
        let r0 = &src[y0 * w..(y0 + 1) * w];
        let y1 = (y0 + 1).min(h - 1);
        let r1 = &src[y1 * w..(y1 + 1) * w];
        sx -= 32768;
        blend_row(row, r0, r1, sx, step, fy);
    }
}

/// One row, each pixel mixed from its four neighbours.
fn blend_row(out: &mut [u32], r0: &[u32], r1: &[u32], mut sx: i64, step: i64, fy: i16) {
    let w = r0.len();
    assert!(r1.len() == w && w > 0);
    let last = w as i64 - 2;
    // SAFETY: SSE2 is part of x86-64; the reads of two pixels at `i` are inside both
    // rows because i <= w - 2 on that path.
    unsafe {
        let zero = _mm_setzero_si128();
        let half = _mm_set1_epi16(128);
        let (ty, uy) = (_mm_set1_epi16(fy), _mm_set1_epi16(256 - fy));
        for o in out {
            let i = sx >> 16;
            if i < 0 || i > last {
                let k = i.clamp(0, w as i64 - 1) as usize;
                let m = |s: u32| ((r0[k] >> s & 0xFF) * (256 - fy as u32) + (r1[k] >> s & 0xFF) * fy as u32 + 128) >> 8 << s;
                *o = m(16) | m(8) | m(0);
                sx += step;
                continue;
            }
            let fx = (sx >> 8 & 0xFF) as i16;
            let a = _mm_unpacklo_epi8(_mm_loadl_epi64(r0.as_ptr().add(i as usize) as *const __m128i), zero);
            let b = _mm_unpacklo_epi8(_mm_loadl_epi64(r1.as_ptr().add(i as usize) as *const __m128i), zero);
            let v = _mm_srli_epi16(_mm_add_epi16(_mm_add_epi16(_mm_mullo_epi16(a, uy), _mm_mullo_epi16(b, ty)), half), 8);
            let u = _mm_set_epi16(fx, fx, fx, fx, 256 - fx, 256 - fx, 256 - fx, 256 - fx);
            let m = _mm_mullo_epi16(v, u);
            let s = _mm_srli_epi16(_mm_add_epi16(_mm_add_epi16(m, _mm_srli_si128(m, 8)), half), 8);
            *o = _mm_cvtsi128_si32(_mm_packus_epi16(s, zero)) as u32 & 0xFF_FFFF;
            sx += step;
        }
    }
}

/// A row across a picture (`w` x `h`, multiplied by alpha) that may lie slanted: from
/// `at`, `step` further with each pixel (in 1/65536). Nothing shows as `AROUND`.
pub fn slanted(out: &mut [u32], px: &[u32], w: usize, h: usize, at: (i64, i64), step: (i64, i64)) {
    let (mut x, mut y) = at;
    let (right, bottom) = ((w as i64) << 16, (h as i64) << 16);
    for o in out {
        *o = around();
        if x >= 0 && y >= 0 && x < right && y < bottom {
            let (sx, sy) = ((x - 32768).max(0), (y - 32768).max(0));
            let (ix, iy) = ((sx >> 16) as usize, (sy >> 16) as usize);
            let (jx, jy) = ((ix + 1).min(w - 1), (iy + 1).min(h - 1));
            let (fx, fy) = ((sx >> 8 & 0xFF) as u32, (sy >> 8 & 0xFF) as u32);
            let mixed = |a: u32, b: u32, f: u32| {
                let part = |s: u32| ((a >> s & 0xFF_00FF) * (256 - f) + (b >> s & 0xFF_00FF) * f + 0x80_0080) >> 8 & 0xFF_00FF;
                part(0) | part(8) << 8
            };
            let p = mixed(mixed(px[iy * w + ix], px[iy * w + jx], fx), mixed(px[jy * w + ix], px[jy * w + jx], fx), fy);
            *o = crate::doc::over(p, around() | 0xFF00_0000) & 0xFF_FFFF;
        }
        (x, y) = (x + step.0, y + step.1);
    }
}

/// `px` (`w` x `h`, any alpha) averaged down to `nw` x `nh`.
pub fn shrink(px: &[u32], w: usize, h: usize, nw: usize, nh: usize) -> Vec<u32> {
    let mut out = Vec::with_capacity(nw * nh);
    for y in 0..nh {
        let (y0, y1) = (y * h / nh, ((y + 1) * h / nh).max(y * h / nh + 1).min(h));
        for x in 0..nw {
            let (x0, x1) = (x * w / nw, ((x + 1) * w / nw).max(x * w / nw + 1).min(w));
            let (mut a, mut r, mut g, mut b) = (0u64, 0u64, 0u64, 0u64);
            for yy in y0..y1 {
                for &p in &px[yy * w + x0..yy * w + x1] {
                    let al = (p >> 24) as u64;
                    a += al;
                    r += (p >> 16 & 0xFF) as u64 * al;
                    g += (p >> 8 & 0xFF) as u64 * al;
                    b += (p & 0xFF) as u64 * al;
                }
            }
            let n = ((y1 - y0) * (x1 - x0)) as u64;
            out.push(if a == 0 { 0 } else { ((a / n) << 24 | (r / a) << 16 | (g / a) << 8 | b / a) as u32 });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_colour_stays_plain_at_every_zoom() {
        let d = Doc::blank(1000, 700, 0x4080C0);
        for z in [0.05, 0.13, 0.31, 0.5, 0.77, 1.0, 1.7, 3.2, 9.0] {
            let v = View { zoom: z, x: 0.0, y: 0.0 };
            let mut out = alloc::vec![0u32; 300 * 200];
            render(&d, &v, &mut out, 300, Area::new(0, 0, 300, 200));
            let (w, h) = ((1000.0 * z) as usize, (700.0 * z) as usize);
            for y in 0..200 {
                for x in 0..300 {
                    if x + 1 < w && y + 1 < h {
                        assert_eq!(out[y * 300 + x], 0x4080C0, "zoom {z} at {x},{y}");
                    } else if x > w + 1 || y > h + 1 {
                        assert_eq!(out[y * 300 + x], AROUND, "zoom {z} at {x},{y}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_part_drawn_alone_matches_the_whole() {
        let px: Vec<u32> = (0..900 * 600).map(|i: u32| 0xFF00_0000 | i.wrapping_mul(2654435761) >> 8).collect();
        let d = Doc::from_pixels(900, 600, &px);
        for z in [0.21, 0.6, 1.0, 1.4, 4.0] {
            let v = View { zoom: z, x: -13.4, y: 7.7 };
            let mut a = alloc::vec![0u32; 400 * 300];
            render(&d, &v, &mut a, 400, Area::new(0, 0, 400, 300));
            let mut b = alloc::vec![0u32; 400 * 300];
            for c in [Area::new(0, 0, 133, 300), Area::new(133, 0, 400, 111), Area::new(133, 111, 400, 300)] {
                render(&d, &v, &mut b, 400, c);
            }
            assert!(a == b, "zoom {z}");
        }
    }

    #[test]
    fn full_size_is_exact() {
        let px: Vec<u32> = (0..300 * 200).map(|i: u32| 0xFF00_0000 | i * 97).collect();
        let d = Doc::from_pixels(300, 200, &px);
        let v = View { zoom: 1.0, x: 0.0, y: 0.0 };
        let mut o = alloc::vec![0u32; 300 * 200];
        render(&d, &v, &mut o, 300, Area::new(0, 0, 300, 200));
        assert!(o.iter().zip(&px).all(|(a, b)| *a == b & 0xFF_FFFF));
    }
}
