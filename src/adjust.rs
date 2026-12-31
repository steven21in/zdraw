//! Adjustments: layers without pixels of their own that change the colours of what is
//! below them (light and colour, curves, levels). Only their settings are kept, so they
//! can be changed or taken off at any time.

use crate::blend::{blend, blend_fine};
use crate::doc::fine::{Wide, from_numbers, numbers};
use crate::doc::{Look, loose, scale};
use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

/// What a light adjustment can set, each -100..=100.
pub const EXPOSURE: usize = 0;
pub const CONTRAST: usize = 1;
pub const HIGHLIGHTS: usize = 2;
pub const SHADOWS: usize = 3;
pub const WHITES: usize = 4;
pub const BLACKS: usize = 5;
pub const WARMTH: usize = 6;
pub const TINT: usize = 7;
pub const VIBRANCE: usize = 8;
pub const SATURATION: usize = 9;
pub const LIGHTS: [&str; 10] = ["Exposure", "Contrast", "Highlights", "Shadows", "Whites", "Blacks", "Warmth", "Tint", "Vibrance", "Saturation"];

/// Most points on one curve.
pub const POINTS: usize = 12;

/// The points of a curve, from left to right: brightness before and after.
pub type Curve = Vec<(u8, u8)>;

#[derive(Clone, PartialEq, Debug)]
pub enum Kind {
    Light([i8; 10]),
    /// All colours together, then red, green and blue.
    Curves([Curve; 4]),
    Levels(Levels),
}

/// Brightness `black` becomes `low` and `white` becomes `high`; `mid` (in hundredths,
/// 100 changes nothing) lightens or darkens what is between.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Levels {
    pub black: u8,
    pub mid: u16,
    pub white: u8,
    pub low: u8,
    pub high: u8,
}

pub const MID: (u16, u16) = (10, 999);

impl Kind {
    pub fn name(&self) -> &'static str {
        match self {
            Kind::Light(_) => "Light",
            Kind::Curves(_) => "Curves",
            Kind::Levels(_) => "Levels",
        }
    }

    /// The same kind, changing nothing.
    pub fn neutral(&self) -> Kind {
        match self {
            Kind::Light(_) => Kind::light(),
            Kind::Curves(_) => Kind::curves(),
            Kind::Levels(_) => Kind::levels(),
        }
    }

    pub fn light() -> Kind {
        Kind::Light([0; 10])
    }

    pub fn curves() -> Kind {
        Kind::Curves([(); 4].map(|_| Vec::from([(0, 0), (255, 255)])))
    }

    pub fn levels() -> Kind {
        Kind::Levels(Levels { black: 0, mid: 100, white: 255, low: 0, high: 255 })
    }

    pub fn same(&self, o: &Kind) -> bool {
        self.name() == o.name()
    }

    /// As text for a file, and back.
    pub fn to_text(&self) -> String {
        let mut s = String::from(match self {
            Kind::Light(_) => "light",
            Kind::Curves(_) => "curves",
            Kind::Levels(_) => "levels",
        });
        match self {
            Kind::Light(v) => v.iter().for_each(|v| s.push_str(&format!(" {v}"))),
            Kind::Curves(c) => {
                for c in c {
                    s.push(' ');
                    for (i, (x, y)) in c.iter().enumerate() {
                        s.push_str(&format!("{}{x}:{y}", if i > 0 { "," } else { "" }));
                    }
                }
            }
            Kind::Levels(l) => s.push_str(&format!(" {} {} {} {} {}", l.black, l.mid, l.white, l.low, l.high)),
        }
        s
    }

    pub fn from_text(t: &str) -> Option<Kind> {
        let mut p = t.split_whitespace();
        let kind = match p.next()? {
            "light" => {
                let mut v = [0i8; 10];
                for v in &mut v {
                    *v = p.next()?.parse::<i8>().ok()?.clamp(-100, 100);
                }
                Kind::Light(v)
            }
            "curves" => {
                let mut c = [(); 4].map(|_| Curve::new());
                for c in &mut c {
                    for q in p.next()?.split(',') {
                        let (x, y) = q.split_once(':')?;
                        c.push((x.parse().ok()?, y.parse().ok()?));
                    }
                    if !(2..=POINTS).contains(&c.len()) || c.windows(2).any(|w| w[0].0 >= w[1].0) {
                        return None;
                    }
                }
                Kind::Curves(c)
            }
            "levels" => {
                let mut n = || p.next()?.parse::<u16>().ok();
                let (black, mid, white, low, high) = (n()?, n()?, n()?, n()?, n()?);
                if black >= white || white > 255 || low > 255 || high > 255 {
                    return None;
                }
                Kind::Levels(Levels { black: black as u8, mid: mid.clamp(MID.0, MID.1), white: white as u8, low: low as u8, high: high as u8 })
            }
            _ => return None,
        };
        Some(kind)
    }
}

/// An adjustment with its tables worked out.
#[derive(Clone, Debug)]
pub struct Adjust {
    pub kind: Kind,
    /// The new value of each red, green and blue.
    table: [[u8; 256]; 3],
    /// The same, not rounded.
    fine: Box<[Table; 3]>,
    /// Colour strength afterwards: for all colours, and for pale ones (in 1/256).
    sat: i32,
    vib: i32,
}

impl PartialEq for Adjust {
    fn eq(&self, o: &Adjust) -> bool {
        self.kind == o.kind
    }
}

/// New values, 0..=255, not rounded.
type Table = [f32; 256];

/// 0..=1 as a table has it.
fn full(v: f32) -> f32 {
    v.clamp(0.0, 1.0) * 255.0
}

fn rounded(t: &Table) -> [u8; 256] {
    t.map(|v| (v + 0.5) as u8)
}

/// Between the values of a table (`v` in 0..=255).
#[inline(always)]
fn between(t: &Table, v: f32) -> f32 {
    let i = (v as usize).min(254);
    t[i] + (t[i + 1] - t[i]) * (v - i as f32)
}

/// Lift the dark part of 0..=1 by `k` (-1..=1); both ends stay.
fn lift(v: f32, k: f32) -> f32 {
    let n = 1.0 - v;
    // (Going down it must not go so far that brighter becomes darker.)
    v + k * if k > 0.0 { 1.9 } else { 0.95 } * v * n * n * n
}

fn light(s: &[i8; 10], ch: usize) -> Table {
    let k = |i: usize| s[i] as f32 / 100.0;
    // 100 is two stops of the camera: four times the light.
    let gain = libm::powf(2.0, k(EXPOSURE) * 2.0);
    let (warm, tint) = (k(WARMTH) * 0.18, k(TINT) * 0.14);
    let cast = [1.0 + warm + tint * 0.3, 1.0 - tint, 1.0 - warm + tint * 0.3][ch];
    core::array::from_fn(|i| {
        let mut v = i as f32 / 255.0;
        if s[EXPOSURE] != 0 {
            v = to_screen((to_light(v) * gain).min(1.0));
        }
        v = (v * cast).min(1.0);
        v = lift(v, k(SHADOWS));
        v = 1.0 - lift(1.0 - v, -k(HIGHLIGHTS));
        let w = k(WHITES) * 0.25;
        v = (if w > 0.0 { v / (1.0 - w) } else { v * (1.0 + w) }).min(1.0);
        let b = k(BLACKS) * 0.25;
        v = (if b > 0.0 { v * (1.0 - b) + b } else { (v + b) / (1.0 + b) }).max(0.0);
        let c = k(CONTRAST);
        v = if c > 0.0 { v + (v * v * (3.0 - 2.0 * v) - v) * c } else { 0.5 + (v - 0.5) * (1.0 + 0.5 * c) };
        full(v)
    })
}

/// sRGB brightness to amount of light, and back.
pub fn to_light(v: f32) -> f32 {
    if v <= 0.04045 { v / 12.92 } else { libm::powf((v + 0.055) / 1.055, 2.4) }
}

pub fn to_screen(v: f32) -> f32 {
    if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * libm::powf(v, 1.0 / 2.4) - 0.055 }
}

/// A smooth curve through the points that never swings past them (Fritsch-Carlson).
pub fn curve(p: &[(u8, u8)]) -> [u8; 256] {
    rounded(&curve_fine(p))
}

fn curve_fine(p: &[(u8, u8)]) -> Table {
    let mut out = [0f32; 256];
    let n = p.len();
    if n < 2 {
        return core::array::from_fn(|i| p.first().map_or(i as f32, |p| p.1 as f32));
    }
    let f = |i: usize| (p[i].0 as f32, p[i].1 as f32);
    let slope: Vec<f32> = (0..n - 1).map(|i| (f(i + 1).1 - f(i).1) / (f(i + 1).0 - f(i).0).max(1.0)).collect();
    let tangent: Vec<f32> = (0..n)
        .map(|i| {
            if i == 0 {
                slope[0]
            } else if i == n - 1 {
                slope[n - 2]
            } else if slope[i - 1] * slope[i] <= 0.0 {
                0.0
            } else {
                // (The harmonic mean keeps it between the points.)
                2.0 * slope[i - 1] * slope[i] / (slope[i - 1] + slope[i])
            }
        })
        .collect();
    let mut k = 0;
    for (i, o) in out.iter_mut().enumerate() {
        let x = i as f32;
        *o = if i <= p[0].0 as usize {
            p[0].1 as f32
        } else if i >= p[n - 1].0 as usize {
            p[n - 1].1 as f32
        } else {
            while x > f(k + 1).0 {
                k += 1;
            }
            let (a, b) = (f(k), f(k + 1));
            let d = b.0 - a.0;
            let t = (x - a.0) / d;
            let (t2, t3) = (t * t, t * t * t);
            let v = (2.0 * t3 - 3.0 * t2 + 1.0) * a.1 + (t3 - 2.0 * t2 + t) * d * tangent[k] + (3.0 * t2 - 2.0 * t3) * b.1 + (t3 - t2) * d * tangent[k + 1];
            full(v / 255.0)
        };
    }
    out
}

pub fn levels_table(l: &Levels) -> [u8; 256] {
    rounded(&levels(l))
}

fn levels(l: &Levels) -> Table {
    let (black, span) = (l.black as f32, (l.white as f32 - l.black as f32).max(1.0));
    let (low, high) = (l.low as f32 / 255.0, l.high as f32 / 255.0);
    core::array::from_fn(|i| {
        let v = ((i as f32 - black) / span).clamp(0.0, 1.0);
        let v = if l.mid == 100 { v } else { libm::powf(v, 100.0 / l.mid as f32) };
        full(low + (high - low) * v)
    })
}

impl Adjust {
    pub fn new(kind: Kind) -> Adjust {
        let (mut sat, mut vib) = (0, 0);
        let fine = match &kind {
            Kind::Light(s) => {
                (sat, vib) = (s[SATURATION] as i32 * 256 / 100, s[VIBRANCE] as i32 * 256 / 100);
                [0, 1, 2].map(|ch| light(s, ch))
            }
            Kind::Curves(c) => {
                let all = curve_fine(&c[0]);
                [1, 2, 3].map(|ch| curve_fine(&c[ch]).map(|v| between(&all, v)))
            }
            Kind::Levels(l) => [levels(l); 3],
        };
        Adjust { kind, table: [0, 1, 2].map(|ch| rounded(&fine[ch])), fine: Box::new(fine), sat, vib }
    }

    pub fn tables(&self) -> &[[u8; 256]; 3] {
        &self.table
    }

    /// A solid colour, changed.
    #[inline(always)]
    pub fn apply(&self, p: u32) -> u32 {
        let (r, g, b) = (self.table[0][(p >> 16 & 0xFF) as usize] as i32, self.table[1][(p >> 8 & 0xFF) as usize] as i32, self.table[2][(p & 0xFF) as usize] as i32);
        if self.sat | self.vib == 0 {
            return 0xFF00_0000 | (r << 16 | g << 8 | b) as u32;
        }
        let pale = 255 - (r.max(g).max(b) - r.min(g).min(b));
        let k = ((256 + self.sat) * (256 + self.vib * pale / 255)) >> 8;
        let y = (77 * r + 151 * g + 28 * b + 128) >> 8;
        let q = |v: i32| (y + ((v - y) * k + 128 >> 8)).clamp(0, 255) as u32;
        0xFF00_0000 | q(r) << 16 | q(g) << 8 | q(b)
    }

    /// Change a row of what is below. `show(i)`: how much of it applies there, 0..=255.
    #[inline(always)]
    pub fn row(&self, out: &mut [u32], look: &Look, show: impl Fn(usize) -> u32) {
        for (i, o) in out.iter_mut().enumerate() {
            let (a, k) = (*o >> 24, show(i));
            if a == 0 || k == 0 {
                continue;
            }
            // (What is see-through stays as see-through as it was.)
            let below = if a == 255 {
                *o
            } else {
                let [r, g, b, _] = loose(*o);
                0xFF00_0000 | (r as u32) << 16 | (g as u32) << 8 | b as u32
            };
            let new = blend(look.mode, scale(self.apply(below), k), below);
            *o = if a == 255 { new } else { scale(new, a) };
        }
    }
}

impl Adjust {
    /// `apply` in decimals: blue, green, red, 0..=255.
    #[inline(always)]
    fn apply_fine(&self, [b, g, r]: [f32; 3]) -> [f32; 3] {
        let (r, g, b) = (between(&self.fine[0], r), between(&self.fine[1], g), between(&self.fine[2], b));
        if self.sat | self.vib == 0 {
            return [b, g, r];
        }
        let pale = 255.0 - (r.max(g).max(b) - r.min(g).min(b));
        let k = (1.0 + self.sat as f32 / 256.0) * (1.0 + self.vib as f32 / 256.0 * pale / 255.0);
        let y = (77.0 * r + 151.0 * g + 28.0 * b) / 256.0;
        [b, g, r].map(|v| (y + (v - y) * k).clamp(0.0, 255.0))
    }

    /// `row` in decimals; `show` gives 0..=1.
    pub fn row_fine(&self, out: &mut [Wide], look: &Look, show: impl Fn(usize) -> f32) {
        for (i, o) in out.iter_mut().enumerate() {
            let ([b, g, r, a], k) = (numbers(*o), show(i));
            if a <= 0.0 || k == 0.0 {
                continue;
            }
            let below = if a == 255.0 { [b, g, r] } else { [b, g, r].map(|v| (v * 255.0 / a).min(255.0)) };
            let [nb, ng, nr] = self.apply_fine(below);
            let [b, g, r, _] = if k == 1.0 && look.mode == crate::blend::Mode::Normal { [nb, ng, nr, 255.0] } else { blend_fine(look.mode, [nb * k, ng * k, nr * k, 255.0 * k], [below[0], below[1], below[2], 255.0]) };
            let s = a / 255.0;
            *o = from_numbers([b * s, g * s, r * s, a]);
        }
    }
}

/// The brightness that `part` of a picture is darker than, from how often each occurs.
fn darker(seen: &[u32; 256], part: f32) -> u8 {
    let total: u64 = seen.iter().map(|&n| n as u64).sum();
    let want = (total as f32 * part) as u64;
    let mut n = 0;
    let at = seen.iter().position(|&v| {
        n += v as u64;
        n > want
    });
    at.unwrap_or(255) as u8
}

/// The black and white point that suit a picture.
pub fn ends(seen: &[u32; 256]) -> (u8, u8) {
    let (dark, bright) = (darker(seen, 0.005), darker(seen, 0.995));
    if bright < dark.saturating_add(5) { (0, 255) } else { (dark, bright) }
}

/// Light settings that suit a picture.
pub fn auto(seen: &[u32; 256]) -> [i8; 10] {
    let mut s = [0i8; 10];
    if ends(seen) == (0, 255) {
        return s; // one flat colour, or all there is already
    }
    let (dark, middle, bright) = (darker(seen, 0.005) as f32 / 255.0, darker(seen, 0.5) as f32 / 255.0, darker(seen, 0.995) as f32 / 255.0);
    let set = |v: f32, most: f32| (v * 100.0).clamp(-most, most) as i8;
    // The darkest and brightest parts go to the ends, the middle halfway to grey.
    s[WHITES] = set((1.0 - bright) / 0.25, 100.0);
    s[BLACKS] = set(-dark / 0.25, 100.0);
    let m = ((middle - dark) / (bright - dark)).clamp(0.02, 0.98);
    let want = m + (0.46 - m) * 0.5;
    s[EXPOSURE] = set(libm::log2f(to_light(want) / to_light(m)) / 2.0, 50.0);
    s[VIBRANCE] = 12;
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look() -> Look {
        Look::plain("")
    }

    #[test]
    fn neutral_changes_nothing() {
        for k in [Kind::light(), Kind::curves(), Kind::levels()] {
            let a = Adjust::new(k);
            for p in [0xFF00_0000u32, 0xFF12_80F3, 0xFFFF_FFFF, 0xFF7F_7F01] {
                assert_eq!(a.apply(p), p, "{:?}", a.kind);
            }
        }
    }

    /// Whatever the sliders say, brighter never becomes darker.
    #[test]
    fn light_keeps_the_order() {
        for i in 0..8 {
            for v in [-100i8, -40, 30, 100] {
                for w in [-100i8, 0, 100] {
                    let mut s = [0i8; 10];
                    (s[i], s[(i + 3) % 8]) = (v, w);
                    for ch in 0..3 {
                        let t = rounded(&light(&s, ch));
                        assert!(t.windows(2).all(|w| w[0] <= w[1]), "{s:?}");
                    }
                }
            }
        }
        let t = |i: usize, v: i8| {
            let mut s = [0i8; 10];
            s[i] = v;
            rounded(&light(&s, 1))
        };
        assert!(t(EXPOSURE, 50)[100] > 130 && t(EXPOSURE, -50)[100] < 80);
        assert!(t(SHADOWS, 60)[50] > 65 && t(SHADOWS, 60)[230].abs_diff(230) <= 1);
        assert!(t(HIGHLIGHTS, -60)[205] < 190 && t(HIGHLIGHTS, -60)[25].abs_diff(25) <= 1);
        assert!(t(CONTRAST, 50)[60] < 60 && t(CONTRAST, 50)[200] > 200);
    }

    #[test]
    fn curves_go_through_their_points() {
        let p = [(0, 10), (60, 30), (128, 170), (200, 180), (255, 240)];
        let t = curve(&p);
        assert!(p.iter().all(|&(x, y)| t[x as usize].abs_diff(y) <= 1), "{t:?}");
        assert!(t.windows(2).all(|w| w[0] <= w[1]));
        // Flat outside its ends, and falling where the points fall.
        let t = curve(&[(50, 200), (100, 20)]);
        assert!(t[0] == 200 && t[255] == 20 && t[75].abs_diff(110) <= 1);
    }

    #[test]
    fn saturation_and_levels() {
        let mut s = [0i8; 10];
        s[SATURATION] = -100;
        let p = Adjust::new(Kind::Light(s)).apply(0xFF20_80E0);
        assert!(p >> 16 & 0xFF == p >> 8 & 0xFF && p >> 8 & 0xFF == p & 0xFF, "{p:08x}");
        let t = rounded(&levels(&Levels { black: 40, mid: 100, white: 200, low: 0, high: 255 }));
        assert_eq!((t[40], t[120], t[200], t[255]), (0, 128, 255, 255));
        assert!(levels(&Levels { black: 0, mid: 200, white: 255, low: 0, high: 255 })[64] > 120.0);
    }

    #[test]
    fn text_there_and_back() {
        let mut c = [(); 4].map(|_| Vec::from([(0, 0), (255, 255)]));
        c[2] = Vec::from([(3, 9), (70, 200), (250, 100)]);
        for k in [Kind::Light([1, -100, 100, 0, 5, 6, -7, 8, 9, 10]), Kind::Curves(c), Kind::Levels(Levels { black: 9, mid: 130, white: 200, low: 4, high: 250 })] {
            assert_eq!(Kind::from_text(&k.to_text()), Some(k));
        }
        for t in ["", "light 1 2", "light 1 2 3 4 5 6 7 8 9 900", "curves 0:0 0:0 0:0 0:0", "curves 9:0,3:0 0:0,1:1 0:0,1:1 0:0,1:1", "levels 200 100 100 0 255", "sepia"] {
            assert_eq!(Kind::from_text(t), None, "{t}");
        }
    }

    #[test]
    fn see_through_stays_see_through() {
        let mut s = [0i8; 10];
        s[EXPOSURE] = 80;
        let a = Adjust::new(Kind::Light(s));
        let mut row = [0u32, scale(0xFF40_8020, 100), 0xFF40_8020, 0xFF40_8020];
        let was = row;
        a.row(&mut row, &look(), |i| if i == 3 { 0 } else { 255 });
        assert!(row[0] == 0 && row[1] >> 24 == 100 && row[2] == a.apply(was[2]) && row[3] == was[3]);
        assert!(row[1] >> 8 & 0xFF > was[1] >> 8 & 0xFF);
    }

    #[test]
    fn auto_brightens_a_dark_photo() {
        let mut seen = [0u32; 256];
        (20..140).for_each(|i| seen[i] = 1000 - (i as u32) * 6);
        let s = auto(&seen);
        assert!(s[WHITES] > 50 && s[BLACKS] < 0 && s[EXPOSURE] > 0, "{s:?}");
        seen = [0; 256];
        seen[77] = 5;
        assert_eq!(auto(&seen), [0; 10]);
    }
}
