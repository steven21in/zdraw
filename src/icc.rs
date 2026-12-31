//! Colour profiles: cameras, phones and other programs may store colours in a space of
//! their own (Display P3, Adobe RGB...) and say so in the file. Draw works in sRGB, what
//! screens show, so those colours are worked out on opening.
//!
//! Read are ICC profiles that describe their colours by three primaries and a curve
//! each (all common ones for pictures), grey ones, and PNG's own simpler notes. Of
//! others the numbers are taken as they are.

use crate::adjust::{to_light, to_screen};
use alloc::vec;
use alloc::vec::Vec;

type Matrix = [[f64; 3]; 3];

/// Light in the profiles' common space (XYZ under D50 light) to sRGB's red, green, blue.
const TO_SRGB: Matrix = [[3.1338561, -1.6168667, -0.4906146], [-0.9787684, 1.9161415, 0.0334540], [0.0719453, -0.2289914, 1.4052427]];

fn times(a: &Matrix, b: &Matrix) -> Matrix {
    core::array::from_fn(|i| core::array::from_fn(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum()))
}

fn apply(m: &Matrix, v: [f64; 3]) -> [f64; 3] {
    m.map(|r| r[0] * v[0] + r[1] * v[1] + r[2] * v[2])
}

fn inverse(m: &Matrix) -> Option<Matrix> {
    let c = |i: usize, j: usize| {
        let (a, b, c, d) = ((i + 1) % 3, (i + 2) % 3, (j + 1) % 3, (j + 2) % 3);
        m[a][c] * m[b][d] - m[a][d] * m[b][c]
    };
    let det = (0..3).map(|j| m[0][j] * c(0, j)).sum::<f64>();
    (det.abs() > 1e-9).then(|| core::array::from_fn(|i| core::array::from_fn(|j| c(j, i) / det)))
}

/// How a stored number (0..=1) becomes light.
#[derive(Clone, Debug)]
enum Curve {
    Screen,
    /// Numbered as in ICC's "para": g, a, b, c, d, e, f.
    Formula([f64; 7]),
    Table(Vec<u16>),
}

impl Curve {
    fn gamma(g: f64) -> Curve {
        Curve::Formula([g, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0])
    }

    fn at(&self, x: f32) -> f32 {
        let v = match self {
            Curve::Screen => to_light(x),
            Curve::Formula([g, a, b, c, d, e, f]) => {
                let x = x as f64;
                (if x >= *d { libm::pow((a * x + b).max(0.0), *g) + e } else { c * x + f }) as f32
            }
            Curve::Table(t) => {
                let p = x * (t.len() - 1) as f32;
                let i = (p as usize).min(t.len() - 2);
                let (a, b) = (t[i] as f32, t[i + 1] as f32);
                (a + (b - a) * (p - i as f32)) / 65535.0
            }
        };
        // (Also of numbers that aren't any.)
        if v > 0.0 { v.min(1.0) } else { 0.0 }
    }

    fn read(d: &[u8]) -> Option<Curve> {
        let n = u32_at(d, 8)?;
        match d.get(..4)? {
            b"curv" => match n {
                0 => Some(Curve::gamma(1.0)),
                1 => Some(Curve::gamma(u16_at(d, 12)? as f64 / 256.0)),
                2..=65536 => Some(Curve::Table(d.get(12..12 + n as usize * 2)?.chunks_exact(2).map(|b| u16::from_be_bytes([b[0], b[1]])).collect())),
                _ => None,
            },
            b"para" => {
                let kind = u16_at(d, 8)?;
                let v = |i: usize| fixed(d, 12 + i * 4);
                Some(Curve::Formula(match kind {
                    0 => [v(0)?, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0],
                    1 | 2 => {
                        let (g, a, b) = (v(0)?, v(1)?, v(2)?);
                        let c = if kind == 2 { v(3)? } else { 0.0 };
                        [g, a, b, 0.0, if a != 0.0 { -b / a } else { 0.0 }, c, c]
                    }
                    3 => [v(0)?, v(1)?, v(2)?, v(3)?, v(4)?, 0.0, 0.0],
                    4 => [v(0)?, v(1)?, v(2)?, v(3)?, v(4)?, v(5)?, v(6)?],
                    _ => return None,
                }))
            }
            _ => None,
        }
    }
}

fn u16_at(d: &[u8], o: usize) -> Option<u16> {
    d.get(o..o.checked_add(2)?).map(|b| u16::from_be_bytes([b[0], b[1]]))
}

fn u32_at(d: &[u8], o: usize) -> Option<u32> {
    d.get(o..o.checked_add(4)?).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

fn fixed(d: &[u8], o: usize) -> Option<f64> {
    u32_at(d, o).map(|v| v as i32 as f64 / 65536.0)
}

/// A colour space other than sRGB.
#[derive(Clone, Debug)]
pub struct Space {
    curves: [Curve; 3],
    to_srgb: Matrix,
}

impl Space {
    /// The space an ICC profile describes. None: it is sRGB, or can't be read.
    pub fn from_icc(d: &[u8]) -> Option<Space> {
        if d.get(36..40)? != b"acsp" {
            return None;
        }
        let tag = |name: &[u8; 4]| {
            (0..u32_at(d, 128)?.min(200) as usize).find_map(|i| {
                let t = 132 + i * 12;
                if d.get(t..t + 4)? != name {
                    return None;
                }
                let (at, n) = (u32_at(d, t + 4)? as usize, u32_at(d, t + 8)? as usize);
                d.get(at..at.checked_add(n)?)
            })
        };
        match d.get(16..20)? {
            b"RGB " if d.get(20..24)? == b"XYZ " => {
                let xyz = |name| {
                    let t = tag(name)?;
                    Some([fixed(t, 8)?, fixed(t, 12)?, fixed(t, 16)?])
                };
                let (r, g, b) = (xyz(b"rXYZ")?, xyz(b"gXYZ")?, xyz(b"bXYZ")?);
                let m = core::array::from_fn(|i| [r[i], g[i], b[i]]);
                let curves = [Curve::read(tag(b"rTRC")?)?, Curve::read(tag(b"gTRC")?)?, Curve::read(tag(b"bTRC")?)?];
                Space { curves, to_srgb: times(&TO_SRGB, &m) }.unless_srgb()
            }
            b"GRAY" => {
                let c = Curve::read(tag(b"kTRC")?)?;
                Space { curves: [c.clone(), c.clone(), c], to_srgb: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]] }.unless_srgb()
            }
            _ => None,
        }
    }

    /// From the white and the three primaries (x and y of each).
    fn from_primaries(white: (f64, f64), rgb: [(f64, f64); 3], curve: Curve) -> Option<Space> {
        if rgb.iter().chain([&white]).any(|p| p.1 <= 0.0) {
            return None;
        }
        let xyz = |(x, y): (f64, f64)| [x / y, 1.0, (1.0 - x - y) / y];
        let p = rgb.map(xyz);
        let m: Matrix = core::array::from_fn(|i| [p[0][i], p[1][i], p[2][i]]);
        let share = apply(&inverse(&m)?, xyz(white));
        let m: Matrix = m.map(|r| [r[0] * share[0], r[1] * share[1], r[2] * share[2]]);
        // Seen under the profiles' light instead of its own (Bradford's way).
        const EYE: Matrix = [[0.8951, 0.2664, -0.1614], [-0.7502, 1.7135, 0.0367], [0.0389, -0.0685, 1.0296]];
        let (from, to) = (apply(&EYE, xyz(white)), apply(&EYE, [0.96422, 1.0, 0.82521]));
        let turn: Matrix = core::array::from_fn(|i| core::array::from_fn(|j| if i == j { to[i] / from[i] } else { 0.0 }));
        let seen = times(&inverse(&EYE)?, &times(&turn, &EYE));
        Space { curves: [curve.clone(), curve.clone(), curve], to_srgb: times(&TO_SRGB, &times(&seen, &m)) }.unless_srgb()
    }

    /// What the notes in a PNG say.
    pub fn of_png(d: &[u8]) -> Option<Space> {
        const D65: (f64, f64) = (0.3127, 0.3290);
        const SRGB: [(f64, f64); 3] = [(0.64, 0.33), (0.30, 0.60), (0.15, 0.06)];
        let (mut at, mut gamma, mut primaries) = (8, None, None);
        loop {
            let n = u32_at(d, at)? as usize;
            let c = d.get(at + 8..(at + 8).checked_add(n)?)?;
            match d.get(at + 4..at + 8)? {
                b"IDAT" => break,
                b"sRGB" => return None,
                // (The latest kind of note, for spaces that have a number.)
                b"cICP" => match c {
                    [12, 13, ..] => return Space::from_primaries(D65, [(0.680, 0.320), (0.265, 0.690), (0.150, 0.060)], Curve::Screen),
                    [9, 13, ..] => return Space::from_primaries(D65, [(0.708, 0.292), (0.170, 0.797), (0.131, 0.046)], Curve::Screen),
                    [1, 13, ..] => return None,
                    _ => {}
                },
                b"iCCP" => {
                    let name = c.iter().position(|&b| b == 0)?;
                    let z = c.get(name + 2..)?;
                    return Space::from_icc(&miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(z, 4 << 20).ok()?);
                }
                b"gAMA" => gamma = u32_at(c, 0).filter(|&g| (10_000..1_000_000).contains(&g)),
                b"cHRM" => {
                    let v = |i: usize| u32_at(c, i * 4).map(|v| v as f64 / 100_000.0);
                    let p = |i: usize| Some((v(i * 2)?, v(i * 2 + 1)?));
                    primaries = Some((p(0)?, [p(1)?, p(2)?, p(3)?]));
                }
                _ => {}
            }
            at += 12 + n;
        }
        let curve = match gamma {
            // (1 / 2.2 is how sRGB is written there.)
            None | Some(45_000..=46_000) => Curve::Screen,
            Some(g) => Curve::gamma(100_000.0 / g as f64),
        };
        let (white, rgb) = primaries.unwrap_or((D65, SRGB));
        (gamma.is_some() || primaries.is_some()).then(|| Space::from_primaries(white, rgb, curve))?
    }

    /// None if it changes no colour enough to be seen: most photos' profile is sRGB's.
    fn unless_srgb(self) -> Option<Space> {
        let t = self.tables(16);
        let far = (0..16 * 16 * 16).any(|i| {
            let c = [i >> 8, i >> 4 & 15, i & 15];
            let v = self.mix(core::array::from_fn(|k| t[k][c[k]]));
            (0..3).any(|k| (to_screen(v[k]) - c[k] as f32 / 15.0).abs() > 1.2 / 255.0)
        });
        far.then_some(self)
    }

    /// Each curve at `n` even steps.
    fn tables(&self, n: usize) -> [Vec<f32>; 3] {
        [0, 1, 2].map(|k| (0..n).map(|i| self.curves[k].at(i as f32 / (n - 1) as f32)).collect())
    }

    /// Light in this space as light in sRGB; what sRGB can't show is as near as it gets.
    #[inline(always)]
    fn mix(&self, v: [f32; 3]) -> [f32; 3] {
        self.to_srgb.map(|r| (r[0] as f32 * v[0] + r[1] as f32 * v[1] + r[2] as f32 * v[2]).clamp(0.0, 1.0))
    }

    /// Change pixels 0xAARRGGBB, not multiplied by alpha.
    pub fn convert(&self, px: &mut [u32]) {
        let (light, screen) = (self.tables(256), Screen::new());
        // (Neighbours are often the same.)
        let mut last = (0u32, 0u32);
        for (i, p) in px.iter_mut().enumerate() {
            if i == 0 || *p != last.0 {
                let v = self.mix([light[0][(*p >> 16 & 0xFF) as usize], light[1][(*p >> 8 & 0xFF) as usize], light[2][(*p & 0xFF) as usize]]);
                let [r, g, b] = v.map(|v| (screen.at(v) * 255.0 + 0.5) as u32);
                last = (*p, *p & 0xFF00_0000 | r << 16 | g << 8 | b);
            }
            *p = last.1;
        }
    }

    /// The same for one with 16 bits a colour.
    pub fn convert_fine(&self, c: &mut [[u16; 4]]) {
        let (light, screen) = (self.tables(65536), Screen::new());
        for p in c {
            let v = self.mix([light[0][p[0] as usize], light[1][p[1] as usize], light[2][p[2] as usize]]);
            let [r, g, b] = v.map(|v| (screen.at(v) * 65535.0 + 0.5) as u16);
            *p = [r, g, b, p[3]];
        }
    }
}

/// `to_screen`, worked out before.
struct Screen(Vec<f32>);

impl Screen {
    const N: usize = 8192;

    fn new() -> Screen {
        let mut t = vec![0f32; Screen::N + 2];
        for (i, t) in t.iter_mut().enumerate() {
            *t = to_screen((i as f32 / Screen::N as f32).min(1.0));
        }
        Screen(t)
    }

    /// `v` in 0..=1.
    #[inline(always)]
    fn at(&self, v: f32) -> f32 {
        let p = v * Screen::N as f32;
        let i = p as usize;
        let (a, b) = (self.0[i], self.0[i + 1]);
        a + (b - a) * (p - i as f32)
    }
}

/// A colour as brightness (0..=100), red to green and yellow to blue, in sRGB (0..=1).
pub fn from_lab([l, a, b]: [f32; 3]) -> [f32; 3] {
    let y = (l + 16.0) / 116.0;
    let light = |v: f32| if v > 6.0 / 29.0 { v * v * v } else { (v - 4.0 / 29.0) * 108.0 / 841.0 } as f64;
    let xyz = [0.96422 * light(y + a / 500.0), light(y), 0.82521 * light(y - b / 200.0)];
    apply(&TO_SRGB, xyz).map(|v| to_screen((v as f32).clamp(0.0, 1.0)))
}

/// A small sRGB profile for the files Draw writes.
pub fn srgb() -> Vec<u8> {
    profile("sRGB", [[0.43607, 0.22249, 0.01392], [0.38515, 0.71687, 0.09708], [0.14307, 0.06061, 0.71410]])
}

/// One with sRGB's curve and these primaries (as light under the profiles' common white).
fn profile(name: &str, rgb: [[f64; 3]; 3]) -> Vec<u8> {
    let mut tags: Vec<([u8; 4], Vec<u8>)> = Vec::new();
    let fix = |v: f64| ((v * 65536.0 + if v < 0.0 { -0.5 } else { 0.5 }) as i32).to_be_bytes();
    let xyz = |v: [f64; 3]| v.iter().fold(b"XYZ \0\0\0\0".to_vec(), |mut o, &v| {
        o.extend_from_slice(&fix(v));
        o
    });
    let text = |t: &str| {
        let mut o = b"mluc\0\0\0\0\0\0\0\x01\0\0\0\x0CenUS".to_vec();
        o.extend_from_slice(&(t.len() as u32 * 2).to_be_bytes());
        o.extend_from_slice(&28u32.to_be_bytes());
        t.bytes().for_each(|b| o.extend_from_slice(&[0, b]));
        o
    };
    tags.push((*b"desc", text(name)));
    tags.push((*b"cprt", text("Public domain")));
    tags.push((*b"wtpt", xyz([0.9642, 1.0, 0.8249])));
    tags.push((*b"rXYZ", xyz(rgb[0])));
    tags.push((*b"gXYZ", xyz(rgb[1])));
    tags.push((*b"bXYZ", xyz(rgb[2])));
    let mut curve = b"para\0\0\0\0\0\x03\0\0".to_vec();
    [2.4, 1.0 / 1.055, 0.055 / 1.055, 1.0 / 12.92, 0.04045].iter().for_each(|&v| curve.extend_from_slice(&fix(v)));
    [b"rTRC", b"gTRC", b"bTRC"].into_iter().for_each(|n| tags.push((*n, curve.clone())));
    let mut out = vec![0u8; 128];
    out[8..12].copy_from_slice(&[4, 0x30, 0, 0]);
    out[12..24].copy_from_slice(b"mntrRGB XYZ ");
    out[24..36].copy_from_slice(&[0x07, 0xEA, 0, 12, 0, 24, 0, 0, 0, 0, 0, 0]);
    out[36..40].copy_from_slice(b"acsp");
    out[68..80].copy_from_slice(&[0, 0, 0xF6, 0xD6, 0, 1, 0, 0, 0, 0, 0xD3, 0x2D]);
    out.extend_from_slice(&(tags.len() as u32).to_be_bytes());
    let mut at = 132 + tags.len() * 12;
    for (name, t) in &tags {
        out.extend_from_slice(name);
        out.extend_from_slice(&(at as u32).to_be_bytes());
        out.extend_from_slice(&(t.len() as u32).to_be_bytes());
        at += t.len().next_multiple_of(4);
    }
    for (_, t) in &tags {
        out.extend_from_slice(t);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    let n = out.len() as u32;
    out[..4].copy_from_slice(&n.to_be_bytes());
    out
}

/// What iPhones and others put in their photos.
#[cfg(test)]
pub fn display_p3() -> Vec<u8> {
    profile("Display P3", [[0.51512, 0.24120, -0.00105], [0.29198, 0.69225, 0.04189], [0.15710, 0.06657, 0.78407]])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p3() -> Space {
        Space::from_primaries((0.3127, 0.3290), [(0.680, 0.320), (0.265, 0.690), (0.150, 0.060)], Curve::Screen).unwrap()
    }

    #[test]
    fn known_colours() {
        // Display P3 (the numbers are LittleCMS's).
        let mut px = [0xFF80_8080u32, 0x40FF_FFFF, 0xFF00_0000, 0xFF80_4020, 0xFF40_8060, 0xFFFF_0000];
        p3().convert(&mut px);
        assert_eq!(px[..3], [0xFF80_8080, 0x40FF_FFFF, 0xFF00_0000]);
        let near = |p: u32, want: [i32; 3]| {
            let c = [p >> 16 & 0xFF, p >> 8 & 0xFF, p & 0xFF].map(|v| v as i32);
            assert!((0..3).all(|k| (c[k] - want[k]).abs() <= 1), "{p:08x} is not {want:?}");
        };
        near(px[3], [138, 59, 21]);
        near(px[4], [32, 130, 93]);
        near(px[5], [255, 0, 0]);
        // Adobe RGB, a gamma of 2.2.
        let s = Space::from_primaries((0.3127, 0.3290), [(0.64, 0.33), (0.21, 0.71), (0.15, 0.06)], Curve::gamma(563.0 / 256.0)).unwrap();
        let mut px = [0xFF80_4020, 0xFF40_8060, 0xFFC8_64DC];
        s.convert(&mut px);
        near(px[0], [146, 62, 23]);
        near(px[1], [0, 129, 94]);
        near(px[2], [227, 100, 224]);
    }

    #[test]
    fn fine_and_plain_agree() {
        let s = p3();
        let mut a: Vec<u32> = (0..4000u32).map(|i| 0xFF00_0000 | i.wrapping_mul(2654435761) >> 8).collect();
        let mut b: Vec<[u16; 4]> = a.iter().map(|p| [p >> 16, p >> 8, *p, 0].map(|v| (v & 0xFF) as u16 * 257)).collect();
        s.convert(&mut a);
        s.convert_fine(&mut b);
        for (a, b) in a.iter().zip(&b) {
            for (k, sh) in [16, 8, 0].into_iter().enumerate() {
                assert!((b[k] as f32 / 257.0 - (a >> sh & 0xFF) as f32).abs() < 0.51);
            }
        }
    }

    #[test]
    fn our_own_profile_is_srgb() {
        let d = srgb();
        assert!(Space::from_icc(&d).is_none());
        if let Ok(dir) = std::env::var("DRAW_SHOTS") {
            std::fs::write(std::format!("{dir}/srgb.icc"), &d).unwrap();
        }
        // Read, not refused: with other primaries it is a space of its own.
        let mut e = d.clone();
        let at = e.windows(4).position(|w| w == b"rXYZ").unwrap() + 4;
        let at = u32_at(&e, at).unwrap() as usize;
        e[at + 9] ^= 0x20;
        assert!(Space::from_icc(&e).is_some());
        for n in 0..d.len() {
            let _ = Space::from_icc(&d[..n]);
        }
    }
}
