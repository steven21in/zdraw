//! The crop tool: a frame over the picture, which turns under it to be straightened.
//!
//! Its points are those of `Shape::Crop`: the picture's own, after it has been turned
//! about its middle.

use super::*;
use crate::raster::{Shape, spin};

/// Width to height of the frame; `None` is any.
const SHAPES: [(&str, &str, Option<f32>); 5] = [("Free", "Free", None), ("1:1", "1:1", Some(1.0)), ("4:3", "3:4", Some(4.0 / 3.0)), ("3:2", "2:3", Some(1.5)), ("16:9", "9:16", Some(16.0 / 9.0))];
/// The slider goes this far each way (degrees).
const MOST: f32 = 20.0;
/// The bar under the picture.
const BAR: i32 = 150;

/// x0, y0, x1, y1
type Frame = [f32; 4];

pub(super) struct Crop {
    angle: f32,
    /// The frame, and as it was last set by hand: turning makes it smaller only as long
    /// as it has to be.
    frame: Frame,
    want: Frame,
    shape: usize,
    /// Upright instead of wide.
    tall: bool,
    /// The whole picture with what earlier crops left outside, at 1 / 2^level.
    level: usize,
    place: Area,
    px: Vec<u32>,
    /// The finger's: which edges it moves (left 1, top 2, right 4, bottom 8; 15 all),
    /// the frame and the point where it began.
    grip: Option<(u8, Frame, f32, f32)>,
    /// What to go back to.
    tool: Tool,
}

fn middle(f: &Frame) -> (f32, f32) {
    ((f[0] + f[2]) / 2.0, (f[1] + f[3]) / 2.0)
}

/// `f` made `k` times as large about (x, y).
fn sized(f: &Frame, x: f32, y: f32, k: f32) -> Frame {
    let (w, h) = ((f[2] - f[0]) * k / 2.0, (f[3] - f[1]) * k / 2.0);
    [x - w, y - h, x + w, y + h]
}

impl Crop {
    /// No corner of the frame is off the turned picture.
    fn inside(&self, doc: &Doc, f: &Frame) -> bool {
        let h = doc.hold();
        [(f[0], f[1]), (f[2], f[1]), (f[0], f[3]), (f[2], f[3])].into_iter().all(|(x, y)| {
            let (x, y) = if self.angle == 0.0 { (x, y) } else { spin(doc.w, doc.h, -self.angle, x, y) };
            x >= h.x0 as f32 - 0.02 && y >= h.y0 as f32 - 0.02 && x <= h.x1 as f32 + 0.02 && y <= h.y1 as f32 + 0.02
        })
    }

    /// The furthest from `from` towards `to` that is still on the picture.
    fn reach(&self, doc: &Doc, from: Frame, to: Frame) -> Frame {
        if self.inside(doc, &to) {
            return to;
        }
        let at = |t: f32| core::array::from_fn(|i| from[i] + (to[i] - from[i]) * t);
        let (mut lo, mut hi) = (0.0f32, 1.0f32);
        for _ in 0..14 {
            let t = (lo + hi) / 2.0;
            if self.inside(doc, &at(t)) { lo = t } else { hi = t }
        }
        at(lo)
    }

    /// The wanted frame, made as small as it must be to fit.
    fn fit(&mut self, doc: &Doc) {
        let (cx, cy) = middle(&self.want);
        let (mx, my) = (doc.w as f32 / 2.0, doc.h as f32 / 2.0);
        // (A frame far from the middle may turn off the picture: it moves inwards.)
        for step in 0..=8 {
            let t = step as f32 / 8.0;
            let (x, y) = (cx + (mx - cx) * t, cy + (my - cy) * t);
            let f = self.reach(doc, sized(&self.want, x, y, 0.001), sized(&self.want, x, y, 1.0));
            if self.inside(doc, &f) && (f[2] - f[0]) > 0.25 * (self.want[2] - self.want[0]) {
                self.frame = f;
                return;
            }
        }
        let h = doc.hold();
        let side = 0.6 * (h.x1 - h.x0).min(h.y1 - h.y0) as f32;
        self.frame = sized(&[0.0, 0.0, side, side], mx, my, 1.0);
    }

    fn ratio(&self) -> Option<f32> {
        SHAPES[self.shape].2.map(|r| if self.tall { 1.0 / r } else { r })
    }

    /// The frame after the finger went (dx, dy) from where it began.
    fn dragged(&self, doc: &Doc, edges: u8, from: Frame, dx: f32, dy: f32) -> Frame {
        if edges == 15 {
            let across = self.reach(doc, from, [from[0] + dx, from[1], from[2] + dx, from[3]]);
            return self.reach(doc, across, [across[0], across[1] + dy, across[2], across[3] + dy]);
        }
        let least = 16.0f32.min(doc.w as f32).min(doc.h as f32);
        let mut f = from;
        if edges & 1 != 0 {
            f[0] = (from[0] + dx).min(from[2] - least);
        }
        if edges & 4 != 0 {
            f[2] = (from[2] + dx).max(from[0] + least);
        }
        if edges & 2 != 0 {
            f[1] = (from[1] + dy).min(from[3] - least);
        }
        if edges & 8 != 0 {
            f[3] = (from[3] + dy).max(from[1] + least);
        }
        let Some(r) = self.ratio() else {
            // One way at a time, so it slides along an edge it has reached.
            let across = self.reach(doc, from, [f[0], from[1], f[2], from[3]]);
            return self.reach(doc, across, [across[0], f[1], across[2], f[3]]);
        };
        let (cx, cy) = middle(&from);
        let (w, h) = (f[2] - f[0], f[3] - f[1]);
        if edges & 5 == 0 {
            // Top or bottom alone: the width follows, both ways.
            (f[0], f[2]) = (cx - h * r / 2.0, cx + h * r / 2.0);
        } else if edges & 10 == 0 {
            (f[1], f[3]) = (cy - w / r / 2.0, cy + w / r / 2.0);
        } else {
            let w = w.max(h * r);
            if edges & 1 != 0 { f[0] = f[2] - w } else { f[2] = f[0] + w }
            if edges & 2 != 0 { f[1] = f[3] - w / r } else { f[3] = f[1] + w / r }
        }
        self.reach(doc, from, f)
    }

    #[cfg(test)]
    pub(super) fn angled(&self) -> f32 {
        self.angle
    }

    /// The part of the turned picture to keep, in whole pixels.
    pub(super) fn part(&self) -> Area {
        let f = &self.frame;
        let (x0, y0) = if self.angle == 0.0 { (libm::roundf(f[0]), libm::roundf(f[1])) } else { (libm::ceilf(f[0]), libm::ceilf(f[1])) };
        let (x1, y1) = if self.angle == 0.0 { (libm::roundf(f[2]), libm::roundf(f[3])) } else { (libm::floorf(f[2]), libm::floorf(f[3])) };
        Area::new(x0 as i32, y0 as i32, (x1 as i32).max(x0 as i32 + 1), (y1 as i32).max(y0 as i32 + 1))
    }
}

impl App {
    pub(super) fn crop_start(&mut self) {
        let tool = self.crop.take().map_or(self.tool, |c| c.tool);
        let (level, place, px) = self.doc.overview(1600);
        let whole = [0.0, 0.0, self.doc.w as f32, self.doc.h as f32];
        self.crop = Some(Crop { angle: 0.0, frame: whole, want: whole, shape: 0, tall: false, level, place, px, grip: None, tool: if tool == Tool::Crop { Tool::Brush } else { tool } });
        self.tool = Tool::Crop;
        self.crop_view();
    }

    /// The whole picture above the bar.
    pub(super) fn crop_view(&mut self) {
        let (s, h) = (self.stage(), self.doc.hold());
        let (w, high) = ((h.x1 - h.x0) as f32, (h.y1 - h.y0) as f32);
        let room = (s.h - BAR) as f32;
        let zoom = ((s.w as f32 - 90.0) / w).min((room - 70.0) / high).clamp(view::MIN_ZOOM, 1.0);
        self.view = View { zoom, x: (s.w as f32 - w * zoom) / 2.0 - h.x0 as f32 * zoom, y: (room - high * zoom) / 2.0 - h.y0 as f32 * zoom };
        self.stale_all = true;
    }

    /// Leave the crop tool; the picture stays as it is.
    pub(super) fn crop_leave(&mut self) {
        if let Some(c) = self.crop.take() {
            self.tool = c.tool;
            self.fit();
        }
    }

    pub(super) fn crop_done(&mut self, host: &mut dyn Host) {
        let Some(c) = &self.crop else { return };
        let (angle, to) = (c.angle, c.part());
        self.crop_leave();
        if angle == 0.0 && to == self.doc.all() {
            return;
        }
        self.reshape(host, Shape::Crop { angle, to });
    }

    pub(super) fn reshape(&mut self, host: &mut dyn Host, s: Shape) {
        self.busy(host, "One moment...");
        let r = self.doc.reshape(s);
        let now = host.now();
        self.said(r, now);
        self.tools_forget();
        self.fit();
        if self.crop.is_some() {
            self.crop_start(); // (turned or mirrored while cropping)
        }
    }

    pub(super) fn crop_shape(&mut self, k: usize) {
        let Some(c) = &mut self.crop else { return };
        // The same one again: from wide to tall and back.
        c.tall = k == c.shape && !c.tall && SHAPES[k].0 != SHAPES[k].1;
        c.shape = k % SHAPES.len();
        if let Some(r) = c.ratio() {
            // The largest of that shape inside the frame as it was set.
            let (w, h) = (c.want[2] - c.want[0], c.want[3] - c.want[1]);
            let ((x, y), nw) = (middle(&c.want), w.min(h * r));
            c.want = [x - nw / 2.0, y - nw / r / 2.0, x + nw / 2.0, y + nw / r / 2.0];
        } else {
            c.want = [0.0, 0.0, self.doc.w as f32, self.doc.h as f32];
        }
        c.fit(&self.doc);
        self.stale_all = true;
    }

    pub(super) fn crop_angle(&mut self, t: f32) {
        let Some(c) = &mut self.crop else { return };
        let a = libm::roundf((t * 2.0 - 1.0) * MOST * 10.0) / 10.0;
        c.angle = if libm::fabsf(a) < 0.35 { 0.0 } else { a };
        c.fit(&self.doc);
        self.stale_all = true;
    }

    /// A finger comes down on the picture at (x, y) of the window.
    pub(super) fn crop_down(&mut self, x: i32, y: i32) {
        let (s, v) = (self.stage(), self.view);
        let (px, py) = self.to_doc(x, y);
        let Some(c) = &mut self.crop else { return };
        let f = |v_: f32, o: f32, at: i32| v_ * v.zoom + o + at as f32;
        let (x0, y0, x1, y1) = (f(c.frame[0], v.x, s.x), f(c.frame[1], v.y, s.y), f(c.frame[2], v.x, s.x), f(c.frame[3], v.y, s.y));
        let (x, y) = (x as f32, y as f32);
        let near = 34.0;
        if x < x0 - near || x > x1 + near || y < y0 - near || y > y1 + near {
            return;
        }
        let close = |a: f32, b: f32| libm::fabsf(a - b) <= near;
        let mut edges = 0;
        // (In a small frame the nearer side counts.)
        if close(x, x0) && (x - x0) <= (x1 - x) {
            edges |= 1;
        } else if close(x, x1) {
            edges |= 4;
        }
        if close(y, y0) && (y - y0) <= (y1 - y) {
            edges |= 2;
        } else if close(y, y1) {
            edges |= 8;
        }
        c.grip = Some((if edges == 0 { 15 } else { edges }, c.frame, px, py));
        self.stale_stage = true;
    }

    pub(super) fn crop_move(&mut self, x: i32, y: i32) {
        let (px, py) = self.to_doc(x, y);
        let Some(c) = &mut self.crop else { return };
        if let Some((edges, from, x0, y0)) = c.grip {
            c.frame = c.dragged(&self.doc, edges, from, px - x0, py - y0);
            c.want = c.frame;
            self.stale_stage = true;
        }
    }

    pub(super) fn crop_up(&mut self) {
        if let Some(c) = &mut self.crop {
            c.grip = None;
        }
        self.stale_stage = true;
    }

    /// For the tests: the frame and the angle.
    pub(super) fn crop_report(&self) -> String {
        self.crop.as_ref().map_or(String::new(), |c| {
            let p = c.part();
            format!("crop {} {} {} {} {}\n", p.x0, p.y0, p.x1, p.y1, (c.angle * 10.0) as i32)
        })
    }

    fn crop_bar(&self) -> Rect {
        let s = self.stage();
        let w = (s.w - 28).min(900);
        Rect::new(s.x + (s.w - w) / 2, s.y + s.h - BAR + 4, w, BAR - 18)
    }

    /// The picture under the frame, inside `r` (window pixels), and the bar.
    pub(super) fn draw_crop(&mut self, c: &mut Canvas, r: Area) {
        let s = self.stage();
        let Some(crop) = &self.crop else { return };
        let v = &self.view;
        let k = 1.0 / (1u32 << crop.level) as f32;
        let (sin, cos) = (libm::sinf(-crop.angle.to_radians()), libm::cosf(-crop.angle.to_radians()));
        let (mx, my) = (self.doc.w as f32 / 2.0, self.doc.h as f32 / 2.0);
        let (pw, ph) = ((crop.place.x1 - crop.place.x0) as usize, (crop.place.y1 - crop.place.y0) as usize);
        let on = |v_: f32, o: f32, at: i32| libm::roundf(v_ * v.zoom + o) as i32 + at;
        let (fx0, fy0, fx1, fy1) = (on(crop.frame[0], v.x, s.x), on(crop.frame[1], v.y, s.y), on(crop.frame[2], v.x, s.x), on(crop.frame[3], v.y, s.y));
        let step = 65536.0 * k / v.zoom;
        for y in r.y0..r.y1 {
            let (px, py) = v.to_doc((r.x0 - s.x) as f32 + 0.5, (y - s.y) as f32 + 0.5);
            let (dx, dy) = (px - mx, py - my);
            let (sx, sy) = (mx + dx * cos - dy * sin, my + dx * sin + dy * cos);
            let row = &mut c.px[y as usize * self.w + r.x0 as usize..y as usize * self.w + r.x1 as usize];
            let start = (((sx * k - crop.place.x0 as f32) * 65536.0) as i64, ((sy * k - crop.place.y0 as f32) * 65536.0) as i64);
            view::slanted(row, &crop.px, pw, ph, start, ((step * cos) as i64, (step * sin) as i64));
            // Darker outside the frame.
            let (a, b) = if y < fy0 || y >= fy1 { (r.x1, r.x1) } else { (fx0.clamp(r.x0, r.x1), fx1.clamp(r.x0, r.x1)) };
            for p in row[..(a - r.x0) as usize].iter_mut() {
                *p = *p >> 2 & 0x3F3F3F;
            }
            for p in row[(b - r.x0) as usize..].iter_mut() {
                *p = *p >> 2 & 0x3F3F3F;
            }
        }
        c.limit = r;
        let (w, h) = (fx1 - fx0, fy1 - fy0);
        for i in 1..3 {
            for (side, col) in [(0, 0xFFFFFF), (1, 0)] {
                c.round_alpha(Rect::new(fx0 + w * i / 3 + side, fy0, 1, h), 0, col, 90);
                c.round_alpha(Rect::new(fx0, fy0 + h * i / 3 + side, w, 1), 0, col, 90);
            }
        }
        // (A dark line inside the white one shows it on a white picture.)
        for q in [Rect::new(fx0, fy0, w, 1), Rect::new(fx0, fy1 - 1, w, 1), Rect::new(fx0, fy0, 1, h), Rect::new(fx1 - 1, fy0, 1, h)] {
            c.round_alpha(q, 0, 0, 120);
        }
        frame(c, Rect::new(fx0 - 2, fy0 - 2, w + 4, h + 4), 0xFFFFFF);
        // Corners and sides to hold on to.
        let long = 34.min(w / 2).min(h / 2).max(6);
        for (x, y, dx, dy) in [(fx0, fy0, 1, 1), (fx1, fy0, -1, 1), (fx0, fy1, 1, -1), (fx1, fy1, -1, -1)] {
            let (ox, oy) = (if dx > 0 { x - 7 } else { x - long + 7 }, if dy > 0 { y - 7 } else { y });
            c.fill(Rect::new(ox, oy, long, 7), 0xFFFFFF);
            let (ox, oy) = (if dx > 0 { x - 7 } else { x }, if dy > 0 { y - 7 } else { y - long + 7 });
            c.fill(Rect::new(ox, oy, 7, long), 0xFFFFFF);
        }
        for (x, y, up) in [(fx0 - 7, (fy0 + fy1) / 2, true), (fx1, (fy0 + fy1) / 2, true), ((fx0 + fx1) / 2, fy0 - 7, false), ((fx0 + fx1) / 2, fy1, false)] {
            c.fill(if up { Rect::new(x, y - long / 2, 7, long) } else { Rect::new(x - long / 2, y, long, 7) }, 0xFFFFFF);
        }
        // The new size, while a finger changes it.
        if crop.grip.is_some() {
            let p = crop.part();
            let t = format!("{} x {}", p.x1 - p.x0, p.y1 - p.y0);
            let q = Rect::new((fx0 + fx1) / 2 - 90, (fy0 + 14).max(s.y + 10), 180, 40);
            c.round(q, 20, CARD);
            c.label(q, &t, 24, false, TEXT);
        }
        // The bar: turn, mirror, straighten, then shapes and the two ways out.
        let bar = self.crop_bar();
        c.round(bar, 20, CARD);
        let slide = self.crop_slider();
        let (x0, x1, y) = (slide.x + 16, slide.x + slide.w - 16, slide.y + slide.h / 2);
        let at = x0 + ((x1 - x0) as f32 * (crop.angle / MOST + 1.0) / 2.0) as i32;
        let zero = (x0 + x1) / 2;
        c.round(Rect::new(x0, y - 4, x1 - x0, 8), 4, TRACK);
        c.fill(Rect::new(at.min(zero), y - 4, (at - zero).abs(), 8), BLUE);
        c.disc(at as f32, y as f32, 14.0, 0xFFFFFF);
        let t = format!("{}{:.1}", if crop.angle > 0.0 { "+" } else { "" }, crop.angle);
        c.text(slide.x + slide.w + 6, y - 12, &t, 24, false, TEXT);
        c.limit = EVERYWHERE;
    }

    fn crop_slider(&self) -> Rect {
        let b = self.crop_bar();
        Rect::new(b.x + 132, b.y + 8, b.w - 132 - 76, 52)
    }

    /// The bar's buttons, drawn and made tappable.
    pub(super) fn draw_crop_bar(&mut self, c: &mut Canvas) {
        let Some((shape, tall)) = self.crop.as_ref().map(|c| (c.shape, c.tall)) else { return };
        let b = self.crop_bar();
        self.hits.push((b, Act::Nothing));
        let slide = self.crop_slider();
        self.hits.push((slide, Act::Angle));
        self.icon_button(c, Rect::new(b.x + 10, b.y + 8, 56, 52), Icon::Turn, Act::Do(Cmd::TurnRight), false, true);
        self.icon_button(c, Rect::new(b.x + 70, b.y + 8, 56, 52), Icon::Flip, Act::Do(Cmd::FlipX), false, true);
        let y = b.y + 70;
        let (done, cancel) = (Rect::new(b.x + b.w - 112, y, 100, 50), Rect::new(b.x + b.w - 232, y, 112, 50));
        let mut x = b.x + 12;
        for (k, (wide, up, _)) in SHAPES.into_iter().enumerate() {
            let t = if k == shape && tall { up } else { wide };
            let r = Rect::new(x, y, c.text_width(t, 24, false) + 32, 50);
            if r.x + r.w > cancel.x - 8 {
                break;
            }
            self.button(c, r, t, Act::Shape(k as u8), if k == shape { BLUE } else { BTN });
            x += r.w + 8;
        }
        self.button(c, cancel, "Cancel", Act::CropLeave, BTN);
        self.button(c, done, "Done", Act::CropDone, BLUE);
    }
}
