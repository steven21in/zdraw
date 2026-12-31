//! Shapes and gradients: drawn from one point to another.
//!
//! A shape is a stroke whose strength is worked out from the distance to its edge, anew
//! for every move of the finger, so it shows on its layer exactly as it will be.

use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Form {
    Line,
    Arrow,
    Box,
    Round,
    Ellipse,
    Triangle,
    Star,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Figure {
    pub form: Form,
    /// The corners it is drawn between (a line: its ends).
    pub a: (f32, f32),
    pub b: (f32, f32),
    /// How wide the line is, and whether the inside is filled instead.
    pub width: f32,
    pub fill: bool,
}

/// The shape worked out: how far a point is from the painted part (inside is negative).
struct Edges {
    fig: Figure,
    /// Middle and half the size.
    mid: (f32, f32),
    half: (f32, f32),
    corner: f32,
    points: Vec<(f32, f32)>,
}

fn to_line(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy).max(1e-6)).clamp(0.0, 1.0);
    libm::hypotf(p.0 - a.0 - dx * t, p.1 - a.1 - dy * t)
}

impl Figure {
    /// The far corner moved so that both sides are as long (a line: so that it is level,
    /// upright or at 45 degrees).
    pub fn even(mut self) -> Figure {
        let (dx, dy) = (self.b.0 - self.a.0, self.b.1 - self.a.1);
        if matches!(self.form, Form::Line | Form::Arrow) {
            let l = libm::hypotf(dx, dy);
            let turn = libm::roundf(libm::atan2f(dy, dx) / core::f32::consts::FRAC_PI_4) * core::f32::consts::FRAC_PI_4;
            self.b = (self.a.0 + libm::cosf(turn) * l, self.a.1 + libm::sinf(turn) * l);
        } else {
            let l = libm::fabsf(dx).max(libm::fabsf(dy));
            self.b = (self.a.0 + libm::copysignf(l, dx), self.a.1 + libm::copysignf(l, dy));
        }
        self
    }

    fn open(&self) -> bool {
        matches!(self.form, Form::Line | Form::Arrow)
    }

    fn edges(mut self) -> Edges {
        self.fill &= !self.open();
        if matches!(self.form, Form::Box | Form::Round | Form::Ellipse) {
            // Level edges lie on whole pixels, so they are crisp.
            let odd = if !self.fill && libm::roundf(self.width) as i32 % 2 == 1 { 0.5 } else { 0.0 };
            let on = |v: f32| libm::roundf(v - odd) + odd;
            (self.a, self.b) = ((on(self.a.0), on(self.a.1)), (on(self.b.0), on(self.b.1)));
        }
        let (x0, y0) = (self.a.0.min(self.b.0), self.a.1.min(self.b.1));
        let half = (libm::fabsf(self.b.0 - self.a.0) / 2.0, libm::fabsf(self.b.1 - self.a.1) / 2.0);
        let mid = (x0 + half.0, y0 + half.1);
        let mut points = Vec::new();
        match self.form {
            Form::Triangle => {
                // (Drawn upwards, it stands on its head.)
                let (top, foot) = (self.a.1, self.b.1);
                points.extend([(mid.0, top), (self.b.0, foot), (self.a.0, foot)]);
            }
            Form::Star => {
                for i in 0..10 {
                    let a = i as f32 * core::f32::consts::PI / 5.0;
                    let r = if i % 2 == 0 { 1.0 } else { 0.42 };
                    points.push((mid.0 + libm::sinf(a) * r * half.0 / 0.951, y0 + (1.0 - libm::cosf(a) * r) * half.1 * 2.0 / 1.809));
                }
            }
            _ => {}
        }
        Edges { fig: self, mid, half, corner: (half.0.min(half.1) * 0.4).min(self.width.max(12.0) * 4.0), points }
    }

    /// The pixels it can touch.
    pub fn area(&self) -> Area {
        // (An arrow's head is wider than its line.)
        let q = if self.form == Form::Arrow { self.width * 2.6 + 12.0 } else if self.fill && !self.open() { 0.0 } else { self.width * if self.form == Form::Star { 1.0 } else { 0.5 } } + 2.0;
        let (a, b) = (self.a, self.b);
        Area::new(
            libm::floorf(a.0.min(b.0) - q) as i32,
            libm::floorf(a.1.min(b.1) - q) as i32,
            libm::ceilf(a.0.max(b.0) + q) as i32,
            libm::ceilf(a.1.max(b.1) + q) as i32,
        )
    }
}

impl Edges {
    /// Along the outline of the points: how far, and whether inside.
    fn outline(&self, p: (f32, f32)) -> f32 {
        let (mut d, mut inside) = (f32::MAX, false);
        let n = self.points.len();
        for i in 0..n {
            let (a, b) = (self.points[i], self.points[(i + 1) % n]);
            d = d.min(to_line(p, a, b));
            if (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0 {
                inside = !inside;
            }
        }
        if inside { -d } else { d }
    }

    fn at(&self, x: f32, y: f32) -> f32 {
        let f = &self.fig;
        let (px, py) = (libm::fabsf(x - self.mid.0), libm::fabsf(y - self.mid.1));
        let d = match f.form {
            Form::Line => return to_line((x, y), f.a, f.b) - f.width / 2.0,
            Form::Arrow => {
                let (dx, dy) = (f.b.0 - f.a.0, f.b.1 - f.a.1);
                let l = libm::hypotf(dx, dy).max(0.001);
                let (ux, uy) = (dx / l, dy / l);
                // Along the arrow from its point back, and beside it.
                let (back, side) = ((f.b.0 - x) * ux + (f.b.1 - y) * uy, libm::fabsf((y - f.b.1) * ux - (x - f.b.0) * uy));
                let head = (f.width * 3.6 + 10.0).min(l);
                let wide = head * 0.62;
                let slope = libm::hypotf(head, wide);
                // The head: a triangle; the shaft ends inside it.
                let h = ((side * head - back * wide) / slope).max(back - head);
                let neck = (f.b.0 - ux * head * 0.8, f.b.1 - uy * head * 0.8);
                return h.min(to_line((x, y), f.a, neck) - f.width / 2.0);
            }
            Form::Box | Form::Round => {
                let r = if f.form == Form::Round { self.corner } else { 0.0 };
                let (qx, qy) = (px - self.half.0 + r, py - self.half.1 + r);
                libm::hypotf(qx.max(0.0), qy.max(0.0)) + qx.max(qy).min(0.0) - r
            }
            Form::Ellipse => {
                let (rx, ry) = (self.half.0.max(0.5), self.half.1.max(0.5));
                let k = libm::hypotf(px / rx, py / ry);
                let g = libm::hypotf(px / (rx * rx), py / (ry * ry));
                if g < 1e-6 { -rx.min(ry) } else { k * (k - 1.0) / g }
            }
            _ => self.outline((x, y)),
        };
        if f.fill { d } else { libm::fabsf(d) - f.width / 2.0 }
    }

    /// The same strength all over the square of this middle and size?
    fn whole(&self, x: f32, y: f32, size: f32) -> Option<u16> {
        let q = size / 2.0;
        if self.fig.form == Form::Ellipse {
            // (Its distance is only right near the edge, but at least this much beyond a
            // larger or smaller ellipse.)
            let (rx, ry) = (self.half.0.max(0.5), self.half.1.max(0.5));
            let (dx, dy) = (libm::fabsf(x - self.mid.0), libm::fabsf(y - self.mid.1));
            let at = |x: f32, y: f32| libm::hypotf(x / rx, y / ry);
            let edge = (1.0 + if self.fig.fill { 0.0 } else { self.fig.width / 2.0 }) / rx.min(ry);
            if at((dx - q).max(0.0), (dy - q).max(0.0)) > 1.0 + edge {
                return Some(0);
            }
            return (at(dx + q, dy + q) < 1.0 - edge).then_some(if self.fig.fill { u16::MAX } else { 0 });
        }
        let (d, far) = (self.at(x, y), q * 1.4143 + 1.0);
        if d > far { Some(0) } else if d < -far { Some(u16::MAX) } else { None }
    }
}

impl Doc {
    /// The stroke under way is this figure now (and no longer what it was).
    pub fn stroke_figure(&mut self, f: &Figure) -> Area {
        let e = f.edges();
        let Some(s) = self.stroke.as_ref() else { return Area::EMPTY };
        let size = T as i32;
        let mut tiles: Vec<usize> = self.tiles_in(f.area()).into_iter().map(|t| t.0).chain(s.mask.keys().copied()).collect();
        tiles.sort_unstable();
        tiles.dedup();
        for k in tiles {
            let (tx, ty) = self.field.corner(k);
            let whole = e.whole(tx as f32 + size as f32 / 2.0, ty as f32 + size as f32 / 2.0, size as f32);
            let had = self.stroke.as_ref().and_then(|s| s.mask.contains_key(&k).then(|| s.even.get(&k).copied()));
            // Nothing there and nothing to come, or solid as before.
            if whole.is_some() && (had == Some(whole) || (had.is_none() && whole == Some(0))) {
                continue;
            }
            let r = Area::new(tx, ty, tx + size, ty + size).and(self.all());
            let Some(m) = self.stroke_tile(k, Area::new(r.x0 - tx, r.y0 - ty, r.x1 - tx, r.y1 - ty)) else { continue };
            match whole {
                Some(v) => m.fill(v),
                None => {
                    // (Only small squares on its edge are worked out point by point.)
                    const Q: i32 = 16;
                    for (by, bx) in (r.y0..r.y1).step_by(Q as usize).flat_map(|y| (r.x0..r.x1).step_by(Q as usize).map(move |x| (y, x))) {
                        let even = e.whole((bx + Q / 2) as f32, (by + Q / 2) as f32, Q as f32);
                        for y in by..(by + Q).min(r.y1) {
                            let at = (y - ty) as usize * T + (bx - tx) as usize;
                            let row = &mut m[at..at + (r.x1 - bx).min(Q) as usize];
                            match even {
                                Some(v) => row.fill(v),
                                None => row.iter_mut().enumerate().for_each(|(i, m)| {
                                    let k = (0.5 - e.at((bx + i as i32) as f32 + 0.5, y as f32 + 0.5)).clamp(0.0, 1.0);
                                    *m = (k * 65535.0) as u16;
                                }),
                            }
                        }
                    }
                }
            }
            if let Some(s) = self.stroke.as_mut() {
                match whole {
                    Some(v) => s.even.insert(k, v),
                    None => s.even.remove(&k),
                };
            }
        }
        self.stroke_apply()
    }

    /// Colour the selection (or the whole layer) from one colour to another.
    pub fn gradient(&mut self, g: &Gradient) -> Result<(), &'static str> {
        self.settle();
        if let Some(why) = self.refuses() {
            return Err(why);
        }
        let g = g.ready();
        self.fill_with(|x, y| g.at(x, y));
        Ok(())
    }
}

/// From `a` to `b`; round ones start in the middle. The colours are 0xAARRGGBB, not
/// multiplied.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Gradient {
    pub a: (f32, f32),
    pub b: (f32, f32),
    pub from: u32,
    pub to: u32,
    pub round: bool,
}

pub struct Ready {
    g: Gradient,
    /// The colours multiplied by alpha: alpha, red, green, blue.
    from: [f32; 4],
    to: [f32; 4],
    len2: f32,
}

impl Gradient {
    pub fn ready(&self) -> Ready {
        let part = |c: u32| {
            let a = (c >> 24) as f32;
            [a, (c >> 16 & 0xFF) as f32 * a / 255.0, (c >> 8 & 0xFF) as f32 * a / 255.0, (c & 0xFF) as f32 * a / 255.0]
        };
        let (dx, dy) = (self.b.0 - self.a.0, self.b.1 - self.a.1);
        Ready { g: *self, from: part(self.from), to: part(self.to), len2: (dx * dx + dy * dy).max(1.0) }
    }
}

impl Ready {
    /// The colour at a pixel, multiplied by its alpha.
    pub fn at(&self, x: i32, y: i32) -> u32 {
        let g = &self.g;
        let (px, py) = (x as f32 + 0.5 - g.a.0, y as f32 + 0.5 - g.a.1);
        let t = if g.round { libm::sqrtf((px * px + py * py) / self.len2) } else { (px * (g.b.0 - g.a.0) + py * (g.b.1 - g.a.1)) / self.len2 };
        let t = t.clamp(0.0, 1.0);
        // A little unevenness, so that long gradients show no bands.
        let h = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77);
        let h = (h ^ h >> 13).wrapping_mul(0x2C1B_3C6D);
        let d = if t == 0.0 || t == 1.0 { 0.5 } else { (h >> 8 & 0xFFFF) as f32 / 65536.0 };
        let c = |i: usize| (self.from[i] + (self.to[i] - self.from[i]) * t + d) as u32;
        let a = c(0).min(255);
        a << 24 | c(1).min(a) << 16 | c(2).min(a) << 8 | c(3).min(a)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fig(form: Form, a: (f32, f32), b: (f32, f32), width: f32, fill: bool) -> Figure {
        Figure { form, a, b, width, fill }
    }

    fn dark(d: &Doc, x: i32, y: i32) -> bool {
        d.color_at(x, y).unwrap() & 0xFF < 128
    }

    #[test]
    fn figures_follow_the_finger_and_undo() {
        let mut d = Doc::blank(1000, 800, 0xFFFFFF);
        let was = d.flat[0].2.clone();
        d.stroke_begin(0, 255, false);
        d.stroke_figure(&fig(Form::Box, (50.0, 50.0), (900.0, 700.0), 10.0, true));
        assert!(dark(&d, 500, 400) && dark(&d, 50, 50) && !dark(&d, 49, 50) && !dark(&d, 900, 700) && dark(&d, 899, 699));
        // Smaller again: nothing of the larger one stays.
        d.stroke_figure(&fig(Form::Box, (50.0, 50.0), (200.0, 150.0), 10.0, true));
        d.stroke_end();
        let n = d.flat[0].2.iter().filter(|p| *p & 0xFF < 128).count();
        assert_eq!(n, 150 * 100);
        assert!(d.undo());
        assert_eq!(d.flat[0].2, was);
        assert!(!d.can_undo());
        // In steps or at once, it comes out the same.
        for form in [Form::Line, Form::Arrow, Form::Box, Form::Round, Form::Ellipse, Form::Triangle, Form::Star] {
            for fill in [true, false] {
                let last = fig(form, (120.0, 90.0), (870.0, 610.0), 14.0, fill);
                d.stroke_begin(0x3366CC, 200, false);
                for i in 1..8 {
                    d.stroke_figure(&Figure { b: (120.0 + i as f32 * 130.0, 700.0 - i as f32 * 60.0), ..last });
                }
                d.stroke_figure(&last);
                d.stroke_end();
                let steps = d.flat[0].2.clone();
                d.undo();
                assert_eq!(d.flat[0].2, was, "{form:?}");
                d.stroke_begin(0x3366CC, 200, false);
                d.stroke_figure(&last);
                d.stroke_end();
                assert!(steps == d.flat[0].2, "{form:?} {fill}");
                // And nothing sticks out of what it says it touches.
                let a = last.area();
                assert!(d.flat[0].2.iter().enumerate().all(|(i, p)| p & 0xFF_FFFF == 0xFF_FFFF || {
                    let (x, y) = ((i % 1000) as i32, (i / 1000) as i32);
                    x >= a.x0 && x < a.x1 && y >= a.y0 && y < a.y1
                }), "{form:?} {fill}");
                d.undo();
            }
        }
    }

    #[test]
    fn outlines_and_even_sides() {
        let mut d = Doc::blank(600, 600, 0xFFFFFF);
        d.stroke_begin(0, 255, false);
        d.stroke_figure(&fig(Form::Ellipse, (100.0, 100.0), (400.0, 260.0), 6.0, false).even());
        d.stroke_end();
        // A circle 300 wide: its line at the four ends, nothing in the middle.
        for (x, y) in [(100, 250), (399, 250), (250, 100), (250, 399)] {
            assert!(dark(&d, x, y), "{x} {y}");
        }
        assert!(!dark(&d, 250, 250) && !dark(&d, 95, 250) && !dark(&d, 110, 250));
        let l = fig(Form::Line, (0.0, 0.0), (100.0, 8.0), 2.0, false).even();
        assert!(l.b.1.abs() < 0.01 && l.b.0 > 100.0);
    }

    #[test]
    fn gradients() {
        let mut d = Doc::blank(600, 300, 0xFFFFFF);
        let g = Gradient { a: (100.0, 0.0), b: (500.0, 0.0), from: 0xFF00_0000, to: 0xFFFF_FFFF, round: false };
        d.gradient(&g).unwrap();
        let at = |d: &Doc, x: i32, y: i32| (d.color_at(x, y).unwrap() & 0xFF) as i32;
        assert_eq!((at(&d, 50, 10), at(&d, 550, 10)), (0, 255));
        assert!((at(&d, 300, 100) - 128).abs() < 3);
        d.undo();
        assert_eq!(at(&d, 50, 10), 255);
        // Fading out, round, only in the selection.
        d.select_shape(Patch::shape((200.0, 100.0), (400.0, 200.0), false), Join::New);
        d.gradient(&Gradient { a: (300.0, 150.0), b: (350.0, 150.0), from: 0xFF00_0000, to: 0, round: true }).unwrap();
        assert!(at(&d, 300, 150) < 8 && (at(&d, 325, 150) - 128).abs() < 6 && at(&d, 360, 150) == 255 && at(&d, 300, 50) == 255);
        assert_eq!(at(&d, 100, 150), 255);
    }
}
