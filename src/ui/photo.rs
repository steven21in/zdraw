//! Photo mode's card: light and colour sliders, curves and levels. Each kind of setting
//! lives in an adjustment layer, made when a slider is first moved.

use super::*;
use crate::adjust::{self, Curve, Kind, LIGHTS, Levels, POINTS};

/// The card's tabs.
pub(super) const TABS: [&str; 4] = ["Light", "Colour", "Curves", "Levels"];
/// Its height.
pub(super) const EDIT: i32 = 438;
const LINE: i32 = 52;
/// Sliders 10 to 14 are those of the levels.
const LEVELS: [&str; 5] = ["Black point", "Middle", "White point", "Darkest", "Brightest"];
const CHANNELS: [(&str, u32); 4] = [("RGB", 0xE9EBF0), ("R", 0xFF6B60), ("G", 0x55D07A), ("B", 0x5EA8FF)];

/// The curve point a finger holds: its number, the curve with it, and how far beside
/// the point the finger is.
pub(super) struct Grab {
    point: usize,
    curve: Curve,
    dx: i32,
    dy: i32,
}

pub(super) type Seen = alloc::boxed::Box<[[u32; 256]; 4]>;

/// Which sliders a tab shows.
fn lines(tab: u8) -> core::ops::Range<u8> {
    match tab {
        0 => 0..6,
        1 => 6..10,
        2 => 0..0,
        _ => 10..15,
    }
}

impl App {
    fn kind_of_tab(&self) -> Kind {
        match self.edit {
            0 | 1 => Kind::light(),
            2 => Kind::curves(),
            _ => Kind::levels(),
        }
    }

    /// The settings the card shows.
    pub(super) fn settings(&self) -> Kind {
        let k = self.kind_of_tab();
        self.doc.adjustment(&k).and_then(|l| self.doc.layers[l].look.adjust.as_ref()).map_or(k, |a| a.kind.clone())
    }

    /// A finger comes down on one of the card's sliders or the curve.
    pub(super) fn edit_begin(&mut self, a: Act, x: i32, y: i32, now: u64) -> bool {
        let was = self.settings();
        let (level, seen) = self.on_screen();
        if let Err(e) = self.doc.adjust_begin(&was, level, seen) {
            self.say(String::from(e), now);
            return false;
        }
        if let (Act::Curve, Kind::Curves(all), Some(r)) = (a, &was, self.rect_of(Act::Curve).map(|r| r.grow(-12))) {
            let mut curve = all[self.channel as usize].clone();
            let (px, py) = to_graph(r, x, y);
            let far = |p: &(u8, u8)| {
                let (gx, gy) = on_graph(r, *p);
                (gx - x) * (gx - x) + (gy - y) * (gy - y)
            };
            let nearest = (0..curve.len()).min_by_key(|&i| far(&curve[i])).filter(|&i| far(&curve[i]) < 30 * 30);
            let beside = curve.iter().position(|p| p.0.abs_diff(px) < 5);
            self.grab = Some(match nearest {
                Some(point) => {
                    let (gx, gy) = on_graph(r, curve[point]);
                    Grab { point, curve, dx: gx - x, dy: gy - y }
                }
                None => {
                    let point = match beside {
                        Some(p) => p,
                        None if curve.len() >= POINTS => curve.iter().position(|p| p.0 > px).unwrap_or(1).min(curve.len() - 2),
                        None => {
                            let at = curve.iter().position(|p| p.0 > px).unwrap_or(curve.len());
                            curve.insert(at, (px, py));
                            at
                        }
                    };
                    Grab { point, curve, dx: 0, dy: 0 }
                }
            });
        }
        true
    }

    /// The finger moves there.
    pub(super) fn edit_drag(&mut self, a: Act, r: Rect, x: i32, y: i32) {
        let t = ((x - r.x - 18) as f32 / (r.w - 36).max(1) as f32).clamp(0.0, 1.0);
        let new = match (a, self.settings()) {
            (Act::Value(k), Kind::Light(mut v)) if k < 10 => {
                let n = libm::roundf(t * 200.0 - 100.0) as i8;
                // (The middle is easy to hit.)
                v[k as usize] = if n.abs() < 3 { 0 } else { n };
                Kind::Light(v)
            }
            (Act::Value(k), Kind::Levels(mut l)) => {
                let n = libm::roundf(t * 255.0) as u8;
                match k {
                    10 => l.black = n.min(l.white.saturating_sub(2)),
                    11 => {
                        let m = libm::roundf(100.0 * libm::powf(10.0, t * 2.0 - 1.0)) as u16;
                        l.mid = if m.abs_diff(100) < 5 { 100 } else { m.clamp(adjust::MID.0, adjust::MID.1) };
                    }
                    12 => l.white = n.max(l.black.saturating_add(2)),
                    13 => l.low = n,
                    _ => l.high = n,
                }
                Kind::Levels(l)
            }
            (Act::Curve, Kind::Curves(mut all)) => {
                let r = r.grow(-12);
                let Some(g) = &self.grab else { return };
                let mut c = g.curve.clone();
                let last = c.len() - 1;
                let (fx, fy) = (x + g.dx, y + g.dy);
                if g.point > 0 && g.point < last && !r.grow(46).has(fx, fy) {
                    c.remove(g.point); // pulled off the graph
                } else {
                    let (px, py) = to_graph(r, fx, fy);
                    let lo = if g.point == 0 { 0 } else { c[g.point - 1].0 + 1 };
                    let hi = if g.point == last { 255 } else { c[g.point + 1].0 - 1 };
                    c[g.point] = (px.clamp(lo, hi), py);
                }
                all[self.channel as usize] = c;
                Kind::Curves(all)
            }
            _ => return,
        };
        self.doc.set_adjust(new);
    }

    /// Change the settings at once, as one undo step.
    fn edit_set(&mut self, f: impl FnOnce(&App, Kind) -> Kind, now: u64) {
        let new = f(self, self.settings());
        let (level, seen) = self.on_screen();
        match self.doc.adjust_begin(&new, level, seen) {
            Ok(()) => {
                self.doc.set_adjust(new);
                self.doc.look_end();
            }
            Err(e) => self.say(String::from(e), now),
        }
        self.stale_all = true;
    }

    /// Back to no change: the sliders this tab shows, or this curve.
    pub(super) fn edit_reset(&mut self, now: u64) {
        let (tab, ch) = (self.edit, self.channel as usize);
        self.edit_set(
            |_, k| match (k, &Kind::curves()) {
                (Kind::Light(mut v), _) => {
                    lines(tab).for_each(|i| v[i as usize] = 0);
                    Kind::Light(v)
                }
                (Kind::Curves(mut c), Kind::Curves(plain)) => {
                    c[ch] = plain[ch].clone();
                    Kind::Curves(c)
                }
                (k, _) => k.neutral(),
            },
            now,
        );
    }

    /// Settings that suit the picture.
    pub(super) fn edit_auto(&mut self, now: u64) {
        self.edit_set(
            |a, k| {
                let seen = a.doc.histogram(a.below());
                match k {
                    Kind::Light(old) => {
                        let mut v = adjust::auto(&seen[0]);
                        (v[adjust::WARMTH], v[adjust::TINT], v[adjust::SATURATION]) = (old[adjust::WARMTH], old[adjust::TINT], old[adjust::SATURATION]);
                        Kind::Light(v)
                    }
                    Kind::Levels(_) => {
                        let (black, white) = adjust::ends(&seen[0]);
                        Kind::Levels(Levels { black, white, mid: 100, low: 0, high: 255 })
                    }
                    k => k,
                }
            },
            now,
        );
    }

    /// The layers below the card's adjustment.
    fn below(&self) -> usize {
        self.doc.adjustment(&self.kind_of_tab()).unwrap_or(self.doc.active + 1)
    }

    pub(super) fn draw_edit(&mut self, c: &mut Canvas, r: Rect) {
        c.round(r, 18, CARD);
        let bw = (r.w - 16) / 4;
        for (k, t) in TABS.into_iter().enumerate() {
            let q = Rect::new(r.x + 8 + k as i32 * bw, r.y + 8, bw - 2, 46);
            let on = self.edit == k as u8;
            if on || self.held(Act::EditTab(k as u8)) {
                c.round(q, 12, if on { ROW_ON } else { BTN });
            }
            c.label(q, t, 24, false, if on { TEXT } else { DIM });
            self.hits.push((q, Act::EditTab(k as u8)));
        }
        let now = self.settings();
        let mut y = r.y + 64;
        if self.edit >= 2 && self.seen.is_none() {
            self.seen = Some(self.doc.histogram(self.below()));
        }
        if let Kind::Curves(all) = &now {
            for (k, (t, col)) in CHANNELS.into_iter().enumerate() {
                let q = Rect::new(r.x + 14 + k as i32 * 74, y - 2, 68, 40);
                let on = self.channel == k as u8;
                if on {
                    c.round(q, 12, BTN);
                }
                c.label(q, t, 24, on, if on { col } else { DIM });
                self.hits.push((q, Act::Channel(k as u8)));
            }
            let g = Rect::new(r.x + 18, y + 48, r.w - 36, 254);
            self.draw_curve(c, g, &all[self.channel as usize]);
        }
        if self.edit == 3 {
            let g = Rect::new(r.x + 18, y, r.w - 36, 50);
            self.draw_seen(c, g, 0, 0x5A6172);
            y += 50;
        }
        for k in lines(self.edit) {
            let q = Rect::new(r.x, y, r.w, LINE);
            let (name, t, zero, value) = match &now {
                Kind::Light(v) => {
                    let v = v[k as usize];
                    let text = if k == 0 { format!("{}{}.{:02}", sign(v as i32), v.unsigned_abs() / 50, v.unsigned_abs() % 50 * 2) } else { format!("{}{}", sign(v as i32), v.unsigned_abs()) };
                    (LIGHTS[k as usize], (v as f32 + 100.0) / 200.0, 0.5, text)
                }
                Kind::Levels(l) => {
                    let n = [l.black, 0, l.white, l.low, l.high][k as usize - 10];
                    let mid = libm::log10f(l.mid as f32 / 100.0) / 2.0 + 0.5;
                    let zero = [0.0, 0.5, 1.0, 0.0, 1.0][k as usize - 10];
                    (LEVELS[k as usize - 10], if k == 11 { mid } else { n as f32 / 255.0 }, zero, if k == 11 { format!("{}.{:02}", l.mid / 100, l.mid % 100) } else { format!("{n}") })
                }
                Kind::Curves(_) => break,
            };
            c.text(q.x + 18, q.y + 2, name, 24, false, TEXT);
            c.text(q.x + q.w - 18 - c.text_width(&value, 24, false), q.y + 2, &value, 24, false, if t == zero { DIM } else { TEXT });
            let (x0, x1, ly) = (q.x + 18, q.x + q.w - 18, q.y + 37);
            let at = |t: f32| x0 + ((x1 - x0) as f32 * t.clamp(0.0, 1.0)) as i32;
            c.round(Rect::new(x0, ly - 3, x1 - x0, 6), 3, TRACK);
            c.fill(Rect::new(at(t).min(at(zero)), ly - 3, (at(t) - at(zero)).abs(), 6), BLUE);
            c.disc(at(t) as f32, ly as f32, 11.0, 0xFFFFFF);
            self.hits.push((q, Act::Value(k)));
            y += LINE;
        }
        // At the bottom, or beside the channels.
        let y = if self.edit == 2 { r.y + 60 } else { r.y + r.h - 54 };
        let changed = now != now.neutral();
        if self.edit != 2 && self.edit != 1 {
            self.button(c, Rect::new(r.x + 14, y, 84, 44), "Auto", Act::Auto, BTN);
        }
        if changed {
            self.button(c, Rect::new(r.x + r.w - 14 - 90, y, 90, 44), "Reset", Act::Reset, BTN);
        }
    }

    /// How often each brightness occurs, as hills.
    fn draw_seen(&self, c: &mut Canvas, g: Rect, ch: usize, col: u32) {
        let Some(seen) = &self.seen else { return };
        let seen = &seen[ch];
        // (One flat colour must not make everything else vanish.)
        let mut most: Vec<u32> = seen.to_vec();
        most.sort_unstable();
        let top = (most[250] as f32 * 1.15).max(most[255] as f32 * 0.02).max(1.0);
        for x in 0..g.w {
            let (a, b) = ((x * 256 / g.w) as usize, (((x + 1) * 256 / g.w) as usize).min(256));
            let n = seen[a..b.max(a + 1)].iter().max().map_or(0, |&n| n);
            let h = ((n as f32 / top).min(1.0) * g.h as f32) as i32;
            c.fill(Rect::new(g.x + x, g.y + g.h - h, 1, h), col);
        }
    }

    fn draw_curve(&mut self, c: &mut Canvas, g: Rect, curve: &Curve) {
        c.fill(g, 0x1A1D26);
        let ch = self.channel as usize;
        self.draw_seen(c, g, ch, 0x3B404E);
        for i in 1..4 {
            c.fill(Rect::new(g.x + g.w * i / 4, g.y, 1, g.h), 0x343946);
            c.fill(Rect::new(g.x, g.y + g.h * i / 4, g.w, 1), 0x343946);
        }
        let table = adjust::curve(curve);
        let col = CHANNELS[ch].1;
        let p = |i: usize| {
            let q = on_graph(g, (i as u8, table[i]));
            (q.0 as f32, q.1 as f32)
        };
        for i in (0..255).step_by(3) {
            c.line(p(i), p(i + 3), 3.0, col);
        }
        for &q in curve {
            let (x, y) = on_graph(g, q);
            c.disc(x as f32, y as f32, 10.0, 0xFFFFFF);
            c.disc(x as f32, y as f32, 7.0, BLUE);
        }
        self.hits.push((g.grow(12), Act::Curve));
    }
}

fn sign(v: i32) -> &'static str {
    match v {
        0 => "",
        v if v > 0 => "+",
        _ => "-",
    }
}

/// A curve point's place on graph `g`, and back.
fn on_graph(g: Rect, p: (u8, u8)) -> (i32, i32) {
    (g.x + p.0 as i32 * (g.w - 1) / 255, g.y + g.h - 1 - p.1 as i32 * (g.h - 1) / 255)
}

fn to_graph(g: Rect, x: i32, y: i32) -> (u8, u8) {
    let f = |v: i32, n: i32| (v * 255 / (n - 1)).clamp(0, 255) as u8;
    (f(x - g.x, g.w), f(g.y + g.h - 1 - y, g.h))
}
