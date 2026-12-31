//! Finer colours than 8 bits each. A layer of a photo with 16 bits a colour keeps, beside
//! its pixels, how far each colour is from its rounded value (`Layer::fine`, one signed
//! byte a colour, in 1/257 of a step). Everything that only knows the rounded pixels can
//! go on using them: whatever it paints, what is kept beside it is less than half a step.
//!
//! Layers are put together in decimals wherever such a layer shows, or colours are
//! changed more than once, and rounded at the end.

use super::*;
use crate::blend::blend_fine;
use core::arch::x86_64::*;

/// Blue, green, red and alpha, 0..=255, the colours multiplied by alpha.
pub type Wide = __m128;

/// A colour (0..=65535, red first, alpha last, not multiplied) as a rounded pixel and
/// what is left (of alpha nothing is).
pub fn split(c: [u16; 4]) -> (u32, u32) {
    let near = |v: u16| (v as u32 + 128) / 257;
    let rest = |v: u16| ((v as i32 - near(v) as i32 * 257).clamp(-127, 127) as u32) & 0xFF;
    let [r, g, b, a] = c;
    (near(a) << 24 | near(r) << 16 | near(g) << 8 | near(b), rest(r) << 16 | rest(g) << 8 | rest(b))
}

#[inline(always)]
pub fn wide(p: u32, f: u32) -> Wide {
    if p == 0 {
        // SAFETY: SSE2 is part of x86-64 (so also below).
        return unsafe { _mm_setzero_ps() };
    }
    let v = |p: u32, sh: u32| unsafe {
        let z = _mm_setzero_si128();
        // Each byte at the top of its 32 bits, then down again: with its sign, or not.
        let b = _mm_unpacklo_epi16(z, _mm_unpacklo_epi8(z, _mm_cvtsi32_si128(p as i32)));
        if sh == 0 { _mm_cvtepi32_ps(_mm_srli_epi32(b, 24)) } else { _mm_cvtepi32_ps(_mm_srai_epi32(b, 24)) }
    };
    unsafe { _mm_add_ps(v(p, 0), _mm_mul_ps(v(f, 1), _mm_set1_ps(1.0 / 257.0))) }
}

/// The nearest pixel, its colours not above its alpha.
#[inline(always)]
pub fn narrow(v: Wide) -> u32 {
    crate::raster::pack(v)
}

/// The nearest pixel and what is left.
#[inline(always)]
pub fn parts(v: Wide) -> (u32, u32) {
    let p = narrow(v);
    if p == 0 {
        return (0, 0);
    }
    unsafe {
        let d = _mm_mul_ps(_mm_sub_ps(v, crate::raster::unpack(p)), _mm_set1_ps(257.0));
        let d = _mm_cvtps_epi32(_mm_max_ps(_mm_min_ps(d, _mm_set1_ps(127.0)), _mm_set1_ps(-127.0)));
        let d = _mm_packs_epi32(d, d);
        (p, _mm_cvtsi128_si32(_mm_packs_epi16(d, d)) as u32 & 0xFF_FFFF)
    }
}

fn times(v: Wide, k: f32) -> Wide {
    unsafe { _mm_mul_ps(v, _mm_set1_ps(k)) }
}

pub fn numbers(v: Wide) -> [f32; 4] {
    let mut o = [0f32; 4];
    unsafe { _mm_storeu_ps(o.as_mut_ptr(), v) };
    o
}

pub fn from_numbers(v: [f32; 4]) -> Wide {
    unsafe { _mm_loadu_ps(v.as_ptr()) }
}

#[inline(always)]
fn over_wide(top: Wide, under: Wide) -> Wide {
    unsafe { _mm_add_ps(top, _mm_mul_ps(under, _mm_sub_ps(_mm_set1_ps(1.0), _mm_mul_ps(_mm_shuffle_ps(top, top, 0xFF), _mm_set1_ps(1.0 / 255.0))))) }
}

/// Are these layers put together in decimals at tile `k`?
pub(super) fn wanted(layers: &[Layer], k: usize) -> bool {
    let mut changes = 0;
    layers.iter().filter(|l| l.visible).any(|l| {
        changes += l.look.adjust.is_some() as u32;
        changes > 1 || l.fine_tile(k).is_some()
    })
}

/// One row of layer `l` onto what is below it.
pub(super) fn mix_wide(l: &Layer, look: &Look, k: usize, y: usize, x0: usize, out: &mut [Wide]) {
    let at = y * T + x0..y * T + x0 + out.len();
    let show = l.mask.as_ref().and_then(|m| m[k].as_ref()).map(|m| &m[at.clone()]);
    let op = look.opacity as f32 / 255.0;
    let part = |i: usize| show.map_or(op, |m| op * m[i] as f32 / 255.0);
    if let Some(a) = &look.adjust {
        return a.row_fine(out, look, part);
    }
    let Some(t) = &l.tiles[k] else { return };
    let (t, f) = (&t[at.clone()], l.fine_tile(k).map(|f| &f[at.clone()]));
    let solid = op == 1.0 && show.is_none();
    for (i, o) in out.iter_mut().enumerate() {
        if t[i] == 0 {
            continue;
        }
        let v = wide(t[i], f.map_or(0, |f| f[i]));
        let v = if solid { v } else { times(v, part(i)) };
        *o = if look.mode == Mode::Normal { over_wide(v, *o) } else { from_numbers(blend_fine(look.mode, numbers(v), numbers(*o))) };
    }
}

/// `compose`, in decimals.
pub(super) fn compose_wide(layers: &[Layer], k: usize, y: usize, x0: usize, out: &mut [Wide]) {
    out.fill(unsafe { _mm_setzero_ps() });
    for l in layers.iter().filter(|l| l.visible) {
        mix_wide(l, &l.look, k, y, x0, out);
    }
}

impl Layer {
    #[inline(always)]
    pub(super) fn fine_tile(&self, k: usize) -> Option<&Tile> {
        self.fine.get(k)?.as_ref()
    }

    pub fn is_fine(&self) -> bool {
        self.fine.iter().any(Option::is_some)
    }
}

impl Doc {
    /// Something of it has finer colours than 8 bits.
    pub fn is_fine(&self) -> bool {
        self.layers.iter().any(Layer::is_fine)
    }

    /// A layer's own pixel, 0..=65535, red first, not multiplied by alpha.
    pub fn layer_fine_at(&self, l: usize, x: i32, y: i32) -> [u16; 4] {
        let (k, i) = self.field.at(x, y);
        let l = &self.layers[l];
        l.tiles[k].as_ref().map_or([0; 4], |t| loose_fine(wide(t[i], l.fine_tile(k).map_or(0, |f| f[i]))))
    }

    /// `row_for_file` with 16 bits a colour (the larger half first).
    pub fn row_fine(&self, y: usize, alpha: bool, out: &mut Vec<u8>) {
        let mut row = [from_numbers([0.0; 4]); T];
        for x in (0..self.w).step_by(T) {
            let row = &mut row[..T.min(self.w - x)];
            compose_wide(&self.layers, self.field.at(x as i32, y as i32).0, y % T, 0, row);
            for &p in row.iter() {
                let c = loose_fine(p);
                c[..if alpha { 4 } else { 3 }].iter().for_each(|v| out.extend_from_slice(&v.to_be_bytes()));
            }
        }
    }
}

pub fn loose_fine(v: Wide) -> [u16; 4] {
    let [b, g, r, a] = numbers(v);
    if a <= 0.0 {
        return [0; 4];
    }
    let un = |v: f32| (v / a * 65535.0 + 0.5).clamp(0.0, 65535.0) as u16;
    [un(r), un(g), un(b), (a * 257.0 + 0.5).min(65535.0) as u16]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brush::{Tip, dab_all};
    use crate::file::{Picture, read, write_png};

    fn color(i: usize) -> [u16; 4] {
        let r = (i as u32).wrapping_mul(2654435761);
        [(r >> 16) as u16, r as u16, (i * 131) as u16, 65535]
    }

    /// A soft sky: far finer steps than 8 bits have.
    fn sky(w: usize, h: usize) -> Picture {
        Picture::fine(w, h, (0..w * h).map(|i| [20_000 + (i % w * 3) as u16, 30_000 + (i / w * 5) as u16, 50_000, 65535]).collect())
    }

    #[test]
    fn split_and_put_together() {
        for i in 0..100_000 {
            let c = color(i);
            let (p, f) = split(c);
            let back = loose_fine(wide(p, f));
            assert!((0..4).all(|k| back[k].abs_diff(c[k]) <= 1), "{c:?} {back:?}");
            assert_eq!(parts(wide(p, f)), (p, f));
            assert_eq!(narrow(wide(p, f)), p);
        }
    }

    /// 16 bits come through opening, saving, cropping and moving.
    #[test]
    fn sixteen_bits_survive() {
        let p = Picture::fine(700, 400, (0..280_000).map(color).collect());
        let mut d = Doc::from_picture(&p);
        assert!(d.is_fine());
        let f = write_png(&d);
        assert_eq!(f[24], 16);
        let same = |d: &Doc, dx: i32, dy: i32| {
            for (x, y) in [(0, 0), (3, 7), (300, 200), (255, 256), (430, 270)] {
                let (a, b) = (d.layer_fine_at(BASE, x, y), color(((y + dy) * 700 + x + dx) as usize));
                assert!((0..4).all(|k| a[k].abs_diff(b[k]) <= 1), "{a:?} {b:?}");
            }
        };
        same(&Doc::from_picture(&read(&f).unwrap()), 0, 0);
        same(&d, 0, 0);
        d.reshape(Shape::Crop { angle: 0.0, to: Area::new(13, 21, 613, 321) }).unwrap();
        same(&d, 13, 21);
        d.set_look(d.layers[PAINT].look.clone());
        d.select(BASE, false);
        d.shift(-5, 9);
        same(&d, 18, 12);
        d.undo();
        d.undo();
        same(&d, 0, 0);
        d.redo();
        same(&d, 13, 21);
        assert!(read(&f).unwrap().px.iter().zip(&d.flat[0].2).all(|(p, _)| p >> 24 == 255));
    }

    /// Resized or turned, a smooth sky stays smoother than 8 bits.
    #[test]
    fn resized_in_between() {
        for s in [Shape::Resize(350, 200), Shape::Crop { angle: 3.0, to: Area::new(100, 100, 600, 300) }] {
            let mut d = Doc::from_picture(&sky(700, 400));
            d.reshape(s).unwrap();
            let v: Vec<u16> = (50..90).map(|x| d.layer_fine_at(BASE, x, 100)[0]).collect();
            assert!(v.windows(2).all(|w| w[0] < w[1] && w[1] - w[0] < 12), "{v:?}");
        }
    }

    /// So do they on a layer of their own.
    #[test]
    fn lifted_out() {
        let mut d = Doc::from_picture(&Picture::fine(700, 400, (0..280_000).map(color).collect()));
        d.select(BASE, false);
        d.select_shape(Patch::shape((100.0, 100.0), (400.0, 300.0), false), Join::New);
        d.lift_selection(false).unwrap();
        let (a, b) = (d.layer_fine_at(d.active, 270, 200), color(200 * 700 + 270));
        assert!((0..4).all(|k| a[k].abs_diff(b[k]) <= 1), "{a:?} {b:?}");
    }

    /// Strong light changes leave no gaps in a 16 bit sky, and tear an 8 bit one.
    #[test]
    fn light_without_gaps() {
        let shades = |p: &Picture| {
            let mut d = Doc::from_picture(p);
            let k = Kind::Levels(crate::adjust::Levels { black: 76, mid: 100, white: 88, low: 0, high: 255 });
            d.adjust_begin(&k, 0, d.all()).unwrap();
            d.set_adjust(k);
            d.look_end();
            let mut seen = [false; 256];
            d.flat[0].2.iter().for_each(|p| seen[(p >> 16 & 0xFF) as usize] = true);
            seen.iter().filter(|s| **s).count()
        };
        let fine = sky(1000, 60);
        let plain = Picture { fine: Vec::new(), px: fine.px.clone(), ..fine };
        assert!(shades(&plain) <= 13 && shades(&fine) > 200, "{} {}", shades(&plain), shades(&fine));
    }

    /// In decimals or not, the picture looks the same.
    #[test]
    fn both_ways_agree() {
        let px: Vec<u32> = (0..300 * 300u32).map(|i| i.wrapping_mul(2654435761) | 0xC000_0000).collect();
        for mode in Mode::ALL {
            let mut d = Doc::from_pixels(300, 300, &px);
            dab_all_on(&mut d);
            d.set_look(Look { mode, opacity: 200, ..d.layers[PAINT].look.clone() });
            let (mut a, mut b) = ([0u32; T], [from_numbers([0.0; 4]); T]);
            let (mut most, mut sum) = (0, 0);
            for y in 0..T {
                compose(&d.layers, 0, y, 0, &mut a);
                compose_wide(&d.layers, 0, y, 0, &mut b);
                for (a, b) in a.iter().zip(&b) {
                    let b = narrow(*b);
                    for s in [0, 8, 16, 24] {
                        let d = (a >> s & 0xFF).abs_diff(b >> s & 0xFF);
                        (most, sum) = (most.max(d), sum + d);
                    }
                }
            }
            // (Some divide by small numbers: there the 8 bit way is a little off.)
            let divides = matches!(mode, Mode::Dodge | Mode::Burn | Mode::Hue | Mode::Saturation | Mode::Colour | Mode::Luminosity);
            assert!(sum < 4 * (T * T) as u32 && most <= if divides { 20 } else { 3 }, "{mode:?} {most} {sum}");
        }
    }

    fn dab_all_on(d: &mut Doc) {
        d.stroke_begin(0x3060C0, 220, false);
        dab_all(d, &[(20.0, 100.0), (240.0, 180.0)], 60.0, &Tip::new(60.0, 0.2));
        d.stroke_end();
    }

    /// Joined layers keep it; painting over it shows the paint's own colour.
    #[test]
    fn joined_and_painted() {
        let mut d = Doc::from_picture(&sky(700, 400));
        dab_all_on(&mut d);
        d.set_look(Look { locked: false, ..d.layers[BASE].look.clone() });
        d.select(BASE, false);
        d.set_look(Look { locked: false, ..d.layers[BASE].look.clone() });
        d.select(PAINT, false);
        let was = d.flat[0].2.clone();
        d.merge_down().unwrap();
        assert!(d.layers.len() == 1 && d.is_fine() && d.flat[0].2 == was);
        assert!(d.layer_fine_at(0, 401, 390)[0] - d.layer_fine_at(0, 400, 390)[0] <= 4);
        d.stroke_begin(0x3060C0, 255, false);
        dab_all(&mut d, &[(500.0, 300.0), (520.0, 300.0)], 30.0, &Tip::new(30.0, 0.9));
        d.stroke_end();
        assert_eq!(d.color_at(510, 300), Some(0x3060C0));
        d.undo();
        d.undo();
        assert!(d.flat[0].2 == was);
    }

    #[test]
    #[ignore = "timing, run by hand"]
    fn speed_fine() {
        let time = |what: &str, f: &mut dyn FnMut()| {
            let t = std::time::Instant::now();
            f();
            std::println!("{what}: {:.1} ms", t.elapsed().as_secs_f64() * 1000.0);
        };
        let p = sky(4000, 2667);
        for p in [Picture { px: p.px.clone(), ..Picture::new(p.w, p.h, Vec::new()) }, p] {
            let mut d = Doc::from_picture(&p);
            std::println!("fine: {}", d.is_fine());
            time("flatten", &mut || d.flatten(d.all()));
            time("stroke", &mut || dab_all_on(&mut d));
            for k in [Kind::light(), Kind::curves()] {
                d.adjust_begin(&k, 0, d.all()).unwrap();
                let mut k = k;
                if let Kind::Light(v) = &mut k {
                    *v = [30, 20, 10, 5, 0, 0, 10, 0, 30, 10];
                }
                d.set_adjust(k);
                time("adjusted", &mut || d.look_end());
            }
            time("resize", &mut || d.reshape(Shape::Resize(3000, 2000)).unwrap());
        }
    }
}
