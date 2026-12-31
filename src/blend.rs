//! Blend modes: how a layer's colours mix with what is under it (the W3C
//! compositing formulas, which OpenRaster files name too).
//!
//! Pixels are 0xAARRGGBB with the colours already multiplied by alpha.

use crate::doc::over;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Normal,
    Multiply,
    Screen,
    Overlay,
    SoftLight,
    HardLight,
    Darken,
    Lighten,
    Difference,
    Dodge,
    Burn,
    Hue,
    Saturation,
    Colour,
    Luminosity,
}

impl Mode {
    pub const ALL: [Mode; 15] = [
        Mode::Normal,
        Mode::Multiply,
        Mode::Screen,
        Mode::Overlay,
        Mode::SoftLight,
        Mode::HardLight,
        Mode::Darken,
        Mode::Lighten,
        Mode::Difference,
        Mode::Dodge,
        Mode::Burn,
        Mode::Hue,
        Mode::Saturation,
        Mode::Colour,
        Mode::Luminosity,
    ];

    /// Its name for people, and in OpenRaster files.
    fn names(self) -> (&'static str, &'static str) {
        match self {
            Mode::Normal => ("Normal", "svg:src-over"),
            Mode::Multiply => ("Multiply", "svg:multiply"),
            Mode::Screen => ("Screen", "svg:screen"),
            Mode::Overlay => ("Overlay", "svg:overlay"),
            Mode::SoftLight => ("Soft light", "svg:soft-light"),
            Mode::HardLight => ("Hard light", "svg:hard-light"),
            Mode::Darken => ("Darken", "svg:darken"),
            Mode::Lighten => ("Lighten", "svg:lighten"),
            Mode::Difference => ("Difference", "svg:difference"),
            Mode::Dodge => ("Dodge", "svg:color-dodge"),
            Mode::Burn => ("Burn", "svg:color-burn"),
            Mode::Hue => ("Hue", "svg:hue"),
            Mode::Saturation => ("Saturation", "svg:saturation"),
            Mode::Colour => ("Colour", "svg:color"),
            Mode::Luminosity => ("Luminosity", "svg:luminosity"),
        }
    }

    pub fn name(self) -> &'static str {
        self.names().0
    }

    pub fn file_name(self) -> &'static str {
        self.names().1
    }

    /// The mode a file names (one we don't know: Normal).
    pub fn from_file(t: &str) -> Mode {
        Mode::ALL.into_iter().find(|m| m.file_name() == t).unwrap_or(Mode::Normal)
    }
}

/// `x` / 255, rounded (x up to 65025).
#[inline(always)]
fn div(x: u32) -> u32 {
    (x + 128 + (x + 128 >> 8)) >> 8
}

fn multiply(b: u32, s: u32) -> u32 {
    div(b * s)
}

fn screen(b: u32, s: u32) -> u32 {
    b + s - div(b * s)
}

fn hard(b: u32, s: u32) -> u32 {
    if s < 128 { multiply(b, 2 * s) } else { screen(b, 2 * s - 255) }
}

fn soft(b: u32, s: u32) -> u32 {
    let (cb, cs) = (b as f32 / 255.0, s as f32 / 255.0);
    let v = if cs <= 0.5 {
        cb - (1.0 - 2.0 * cs) * cb * (1.0 - cb)
    } else {
        let d = if cb <= 0.25 { ((16.0 * cb - 12.0) * cb + 4.0) * cb } else { libm::sqrtf(cb) };
        cb + (2.0 * cs - 1.0) * (d - cb)
    };
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u32
}

/// One colour channel: `b` below, `s` the layer's.
#[inline(always)]
fn channel(m: Mode, b: u32, s: u32) -> u32 {
    match m {
        Mode::Multiply => multiply(b, s),
        Mode::Screen => screen(b, s),
        Mode::Overlay => hard(s, b),
        Mode::SoftLight => soft(b, s),
        Mode::HardLight => hard(b, s),
        Mode::Darken => b.min(s),
        Mode::Lighten => b.max(s),
        Mode::Difference => b.abs_diff(s),
        Mode::Dodge if b == 0 => 0,
        Mode::Dodge if s == 255 => 255,
        Mode::Dodge => (b * 255 / (255 - s)).min(255),
        Mode::Burn if b == 255 => 255,
        Mode::Burn if s == 0 => 0,
        Mode::Burn => 255 - ((255 - b) * 255 / s).min(255),
        _ => s,
    }
}

type Rgb = [i32; 3];

fn lum(c: Rgb) -> i32 {
    (77 * c[0] + 151 * c[1] + 28 * c[2] + 128) >> 8
}

fn sat(c: Rgb) -> i32 {
    c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])
}

/// `c` with brightness `l`, its colour kept as far as that fits.
fn with_lum(c: Rgb, l: i32) -> Rgb {
    let d = l - lum(c);
    let c = c.map(|v| v + d);
    let l = lum(c);
    let (lo, hi) = (c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]));
    let c = if lo < 0 && l > lo { c.map(|v| l + (v - l) * l / (l - lo)) } else { c };
    let c = if hi > 255 && hi > l { c.map(|v| l + (v - l) * (255 - l) / (hi - l)) } else { c };
    c.map(|v| v.clamp(0, 255))
}

/// `c` stretched so its strongest and weakest channel are `s` apart.
fn with_sat(c: Rgb, s: i32) -> Rgb {
    let (lo, d) = (c[0].min(c[1]).min(c[2]), sat(c));
    if d == 0 { [0; 3] } else { c.map(|v| (v - lo) * s / d) }
}

fn whole(m: Mode, b: Rgb, s: Rgb) -> Rgb {
    match m {
        Mode::Hue => with_lum(with_sat(s, sat(b)), lum(b)),
        Mode::Saturation => with_lum(with_sat(b, sat(s)), lum(b)),
        Mode::Colour => with_lum(s, lum(b)),
        _ => with_lum(b, lum(s)),
    }
}

/// The layer's pixel `top` on `under`.
#[inline]
pub fn blend(m: Mode, top: u32, under: u32) -> u32 {
    let (sa, ba) = (top >> 24, under >> 24);
    if m == Mode::Normal || sa == 0 || ba == 0 {
        return over(top, under);
    }
    let part = |p: u32, a: u32, sh: u32| {
        let v = p >> sh & 0xFF;
        if a == 255 { v } else { ((v * 255 + a / 2) / a).min(255) }
    };
    let s = [16, 8, 0].map(|sh| part(top, sa, sh));
    let b = [16, 8, 0].map(|sh| part(under, ba, sh));
    let mixed = if matches!(m, Mode::Hue | Mode::Saturation | Mode::Colour | Mode::Luminosity) {
        whole(m, b.map(|v| v as i32), s.map(|v| v as i32)).map(|v| v as u32)
    } else {
        [0, 1, 2].map(|i| channel(m, b[i], s[i]))
    };
    let a = sa + ba - div(sa * ba);
    let mut out = a << 24;
    for (i, sh) in [16, 8, 0].into_iter().enumerate() {
        let (ps, pb) = (top >> sh & 0xFF, under >> sh & 0xFF);
        let v = (ps * (255 - ba) * 255 + pb * (255 - sa) * 255 + sa * ba * mixed[i] + 32512) / 65025;
        out |= v.min(a) << sh;
    }
    out
}

// ---- the same in decimals (0..=1 here) ----

fn channel_fine(m: Mode, b: f32, s: f32) -> f32 {
    let screen = |b: f32, s: f32| b + s - b * s;
    let hard = |b: f32, s: f32| if s < 0.5 { 2.0 * b * s } else { screen(b, 2.0 * s - 1.0) };
    match m {
        Mode::Multiply => b * s,
        Mode::Screen => screen(b, s),
        Mode::Overlay => hard(s, b),
        Mode::SoftLight if s <= 0.5 => b - (1.0 - 2.0 * s) * b * (1.0 - b),
        Mode::SoftLight => {
            let d = if b <= 0.25 { ((16.0 * b - 12.0) * b + 4.0) * b } else { libm::sqrtf(b) };
            b + (2.0 * s - 1.0) * (d - b)
        }
        Mode::HardLight => hard(b, s),
        Mode::Darken => b.min(s),
        Mode::Lighten => b.max(s),
        Mode::Difference => libm::fabsf(b - s),
        Mode::Dodge if b <= 0.0 => 0.0,
        Mode::Dodge if s >= 1.0 => 1.0,
        Mode::Dodge => (b / (1.0 - s)).min(1.0),
        Mode::Burn if b >= 1.0 => 1.0,
        Mode::Burn if s <= 0.0 => 0.0,
        Mode::Burn => 1.0 - ((1.0 - b) / s).min(1.0),
        _ => s,
    }
}

/// Blue, green, red.
type Bgr = [f32; 3];

fn lum_fine(c: Bgr) -> f32 {
    (28.0 * c[0] + 151.0 * c[1] + 77.0 * c[2]) / 256.0
}

fn whole_fine(m: Mode, b: Bgr, s: Bgr) -> Bgr {
    let ends = |c: Bgr| (c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]));
    let with_lum = |c: Bgr, l: f32| {
        let d = l - lum_fine(c);
        let c = c.map(|v| v + d);
        let (lo, hi) = ends(c);
        let c = if lo < 0.0 && l > lo { c.map(|v| l + (v - l) * l / (l - lo)) } else { c };
        if hi > 1.0 && hi > l { c.map(|v| l + (v - l) * (1.0 - l) / (hi - l)) } else { c }.map(|v| v.clamp(0.0, 1.0))
    };
    let with_sat = |c: Bgr, of: Bgr| {
        let ((lo, hi), (a, b)) = (ends(c), ends(of));
        if hi <= lo { [0.0; 3] } else { c.map(|v| (v - lo) * (b - a) / (hi - lo)) }
    };
    match m {
        Mode::Hue => with_lum(with_sat(s, b), lum_fine(b)),
        Mode::Saturation => with_lum(with_sat(b, s), lum_fine(b)),
        Mode::Colour => with_lum(s, lum_fine(b)),
        _ => with_lum(b, lum_fine(s)),
    }
}

/// `blend` in decimals: blue, green, red, alpha, 0..=255, multiplied by alpha.
pub fn blend_fine(m: Mode, top: [f32; 4], under: [f32; 4]) -> [f32; 4] {
    let (sa, ba) = (top[3] / 255.0, under[3] / 255.0);
    if m == Mode::Normal || sa <= 0.0 || ba <= 0.0 {
        return [0, 1, 2, 3].map(|i| top[i] + under[i] * (1.0 - sa));
    }
    let part = |p: [f32; 4]| [0, 1, 2].map(|i| (p[i] / p[3]).min(1.0));
    let (s, b) = (part(top), part(under));
    let mixed = if matches!(m, Mode::Hue | Mode::Saturation | Mode::Colour | Mode::Luminosity) { whole_fine(m, b, s) } else { [0, 1, 2].map(|i| channel_fine(m, b[i], s[i])) };
    let c = |i: usize| top[i] * (1.0 - ba) + under[i] * (1.0 - sa) + sa * ba * mixed[i] * 255.0;
    [c(0), c(1), c(2), (sa + ba - sa * ba) * 255.0]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::scale;

    #[test]
    fn known_results() {
        let (grey, white, black, c) = (0xFF80_8080, 0xFFFF_FFFF, 0xFF00_0000, 0xFF40_80C0);
        assert_eq!(blend(Mode::Multiply, white, c), c);
        assert_eq!(blend(Mode::Multiply, black, c), black);
        assert_eq!(blend(Mode::Screen, black, c), c);
        assert_eq!(blend(Mode::Screen, white, c), white);
        assert_eq!(blend(Mode::Multiply, grey, grey), 0xFF40_4040);
        assert_eq!(blend(Mode::Difference, c, c), black);
        assert_eq!(blend(Mode::Darken, grey, c), 0xFF40_8080);
        assert_eq!(blend(Mode::Lighten, grey, c), 0xFF80_80C0);
        assert_eq!(blend(Mode::Luminosity, white, c), white);
        // A grey layer in Colour mode takes the colour out and keeps the brightness.
        let g = blend(Mode::Colour, grey, c);
        assert!(g >> 16 & 0xFF == g & 0xFF && g >> 8 & 0xFF == g & 0xFF);
    }

    /// Colours never get above alpha (they would spill into the next channel), and a
    /// see-through layer changes nothing.
    #[test]
    fn stays_in_range() {
        let mut r = 1u32;
        let mut next = || {
            r ^= r << 13;
            r ^= r >> 17;
            r ^= r << 5;
            scale(r | 0xFF00_0000, r >> 24)
        };
        for _ in 0..20_000 {
            let (s, b) = (next(), next());
            for m in Mode::ALL {
                let o = blend(m, s, b);
                let a = o >> 24;
                assert!([16, 8, 0].iter().all(|&k| o >> k & 0xFF <= a), "{m:?} {s:08x} {b:08x} {o:08x}");
                assert_eq!(blend(m, 0, b), b);
            }
        }
    }

    #[test]
    fn names_there_and_back() {
        for m in Mode::ALL {
            assert_eq!(Mode::from_file(m.file_name()), m);
        }
    }
}
