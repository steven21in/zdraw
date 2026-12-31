//! The tools that select, move and retouch: what a finger does with them, the bar
//! under the picture, and the dashed line round what is selected.

use super::*;
use crate::doc::{FEATHER, Ink, Join, Patch};

/// Room the bar takes at the bottom of the picture: one row, or two.
pub(super) const LINE: i32 = 60;
const JOINS: [(&str, Join); 3] = [("New", Join::New), ("Add", Join::Add), ("Subtract", Join::Subtract)];
/// The wand's slider goes this far.
const MOST: u8 = 100;

/// What the finger draws until it lifts (picture points).
pub(super) enum Draft {
    Shape((f32, f32), (f32, f32)),
    Line(Vec<(f32, f32)>),
    /// The layer was taken hold of here.
    Move(f32, f32),
    /// A shape or a gradient, from here to there (see `make`).
    Figure((f32, f32), (f32, f32)),
    Fade((f32, f32), (f32, f32)),
    /// With the text tool: where it began, and where the text was if it took hold of it.
    Words((f32, f32), Option<(f32, f32)>),
}

/// How these tools are set.
pub(super) struct Settings {
    pub draft: Option<Draft>,
    join: Join,
    ellipse: bool,
    /// The wand: how far a colour may be off, and whether all must hang together.
    tolerance: u8,
    joined: bool,
    /// The wand's last strokes: moving its slider does them again.
    wand: Option<(Vec<(i32, i32)>, Join, u32)>,
    feather: u8,
    /// The stamp: where it copies from, how far that is from the brush, and whether the
    /// next tap picks it.
    from: Option<(f32, f32)>,
    away: Option<(i32, i32)>,
    picking: bool,
    sharpen: bool,
    /// Where the finger paints now (the mark of the stamp follows it).
    pub at: Option<(f32, f32)>,
    /// The same, not shown yet.
    pub next: Option<(f32, f32)>,
    /// What was copied last, with its place and how see-through it is.
    pub copied: Option<(usize, usize, (i32, i32), Vec<u32>)>,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            draft: None,
            join: Join::New,
            ellipse: false,
            tolerance: 24,
            joined: true,
            wand: None,
            feather: 0,
            from: None,
            away: None,
            picking: true,
            sharpen: false,
            at: None,
            next: None,
            copied: None,
        }
    }
}

impl Tool {
    /// It has a size, set beside the picture.
    pub(super) fn brushes(self) -> bool {
        matches!(self, Tool::Brush | Tool::Eraser | Tool::Shape | Tool::Text) || self.retouches()
    }

    /// What it does shows as a draft until the finger lifts.
    pub(super) fn drafts(self) -> bool {
        matches!(self, Tool::Move | Tool::Shape | Tool::Gradient | Tool::Text) || self.selects()
    }

    pub(super) fn retouches(self) -> bool {
        matches!(self, Tool::Heal | Tool::Stamp | Tool::Blur)
    }

    pub(super) fn selects(self) -> bool {
        matches!(self, Tool::Select | Tool::Lasso | Tool::Wand)
    }
}

/// A copy with nothing see-through, as the clipboard keeps it.
pub(super) fn on_white(px: &[u32]) -> Vec<u32> {
    px.iter().map(|&p| mix(0xFFFFFF, p & 0xFF_FFFF, p >> 24)).collect()
}

impl App {
    /// Another picture: places in the old one mean nothing.
    pub(super) fn tools_forget(&mut self) {
        let t = &mut self.tools;
        (t.draft, t.wand, t.from, t.away, t.picking, t.at) = (None, None, None, None, true, None);
    }

    /// The selection and move tools: a finger comes down at a picture point.
    pub(super) fn draft_begin(&mut self, x: f32, y: f32, now: u64) {
        self.tools.draft = Some(match self.tool {
            Tool::Select => Draft::Shape((x, y), (x, y)),
            Tool::Move => {
                let (level, seen) = self.on_screen();
                let layers = self.doc.layers.len();
                if let Err(e) = self.doc.shift_begin(level, seen) {
                    self.say(String::from(e), now);
                    return;
                }
                self.stale_all |= self.doc.layers.len() != layers;
                Draft::Move(x, y)
            }
            Tool::Shape | Tool::Gradient | Tool::Text => match self.make_begin((x, y), now) {
                Some(d) => d,
                None => return,
            },
            _ => Draft::Line(Vec::from([(x, y)])),
        });
        self.stale_stage |= self.tool != Tool::Shape;
    }

    pub(super) fn draft_move(&mut self, x: f32, y: f32, step: (i32, i32), moved: bool) {
        let near = 1.5 / self.view.zoom;
        match &mut self.tools.draft {
            Some(Draft::Shape(_, to)) => *to = (x, y),
            Some(Draft::Line(pts)) => {
                if pts.last().is_none_or(|p| libm::hypotf(p.0 - x, p.1 - y) >= near) {
                    pts.push((x, y));
                }
            }
            Some(Draft::Move(x0, y0)) => {
                let (dx, dy) = (libm::roundf(x - *x0) as i32, libm::roundf(y - *y0) as i32);
                self.doc.shift_to(dx, dy);
            }
            Some(Draft::Fade(_, to)) => *to = (x, y),
            Some(Draft::Figure(_, to)) => {
                // (`settle` shows it.)
                *to = (x, y);
                return;
            }
            &mut Some(Draft::Words(from, was)) => {
                if moved {
                    self.words_move(from, was, (x, y), step);
                }
                return;
            }
            None => return,
        }
        self.stale_stage = true;
    }

    /// The finger lifted; `moved`: it was no tap.
    pub(super) fn draft_end(&mut self, moved: bool, now: u64) {
        let join = self.tools.join;
        let some = match self.tools.draft.take() {
            None => return,
            Some(d @ (Draft::Figure(..) | Draft::Fade(..) | Draft::Words(..))) => return self.make_end(d, moved, now),
            Some(Draft::Move(..)) => {
                self.doc.shift_end();
                self.stale_all = true;
                return;
            }
            // (The wand works with a tap; one with the others lets go of what is selected.)
            Some(Draft::Line(pts)) if self.tool == Tool::Wand => {
                let seeds = along(&pts);
                self.wand(seeds, join)
            }
            Some(_) if !moved => {
                if join == Join::New {
                    self.doc.deselect();
                }
                true
            }
            Some(Draft::Shape(p, q)) => {
                let (w, h) = (self.doc.w as f32, self.doc.h as f32);
                let on = |p: (f32, f32)| (p.0.clamp(0.0, w), p.1.clamp(0.0, h));
                self.doc.select_shape(Patch::shape(on(p), on(q), self.tools.ellipse), join)
            }
            Some(Draft::Line(pts)) => self.doc.select_shape(Patch::lasso(&pts, self.doc.all()), join),
        };
        if !some {
            self.say(String::from("Nothing is selected"), now);
        }
        self.stale_all = true;
    }

    fn wand(&mut self, seeds: Vec<(i32, i32)>, join: Join) -> bool {
        let p = self.doc.like(&seeds, self.tools.tolerance, self.tools.joined);
        let some = self.doc.select_shape(p, join);
        self.tools.wand = self.doc.selection().map(|s| (seeds, join, s.id));
        some
    }

    /// The wand is set differently: what it selected last is worked out again.
    fn wand_again(&mut self) {
        let Some((seeds, join, id)) = self.tools.wand.take() else { return };
        if self.doc.selection().is_some_and(|s| s.id == id) {
            self.doc.undo();
            self.wand(seeds, join);
        }
    }

    /// The gesture was something else (a pinch).
    pub(super) fn draft_cancel(&mut self) {
        if self.tools.draft.take().is_some() {
            self.doc.shift_cancel();
            self.stale_all = true;
        }
    }

    /// A retouching stroke begins. False: not now (the reason is on the screen).
    pub(super) fn retouch_down(&mut self, x: f32, y: f32, now: u64) -> bool {
        let t = &mut self.tools;
        let ink = match self.tool {
            Tool::Heal => Ink::Heal,
            Tool::Blur => if t.sharpen { Ink::Sharpen } else { Ink::Blur },
            _ => {
                if t.picking || t.from.is_none() {
                    (t.from, t.away, t.picking) = (Some((x, y)), None, false);
                    self.stale_all = true;
                    return false;
                }
                let (fx, fy) = t.from.unwrap_or((x, y));
                let away = *t.away.get_or_insert((libm::roundf(fx - x) as i32, libm::roundf(fy - y) as i32));
                Ink::Clone(away.0, away.1)
            }
        };
        let layers = self.doc.layers.len();
        let k = self.which();
        if let Err(e) = self.doc.retouch_begin(ink, (self.opacity[k] * 255.0 + 0.5) as u32, self.size[k]) {
            self.say(String::from(e), now);
            return false;
        }
        self.stale_all |= self.doc.layers.len() != layers;
        self.tools.at = Some((x, y));
        true
    }

    /// The stamp's mark went from `was` to where it is now: both places show anew.
    pub(super) fn mark_moved(&mut self, host: &mut dyn Host, was: Option<(f32, f32)>) {
        if self.tool != Tool::Stamp {
            return;
        }
        for p in [was, self.mark()].into_iter().flatten() {
            let r = 24.0 / self.view.zoom + 2.0;
            self.show_doc(host, Area::new((p.0 - r) as i32 - 1, (p.1 - r) as i32 - 1, (p.0 + r) as i32 + 2, (p.1 + r) as i32 + 2));
        }
    }

    /// Where the stamp copies from now.
    pub(super) fn mark(&self) -> Option<(f32, f32)> {
        let t = &self.tools;
        match (t.at, t.away) {
            (Some(p), Some(d)) => Some((p.0 + d.0 as f32, p.1 + d.1 as f32)),
            _ => t.from,
        }
        .filter(|_| self.tool == Tool::Stamp)
    }

    /// The stamp's stroke is over: its mark waits where the next one would begin to copy.
    pub(super) fn stamp_up(&mut self) {
        self.tools.next = None;
        self.tools.from = self.mark().or(self.tools.from);
        self.tools.at = None;
    }

    /// The bar's sliders.
    pub(super) fn tools_drag(&mut self, a: Act, t: f32) {
        if a == Act::Tolerance {
            self.tools.tolerance = (t * MOST as f32 + 0.5) as u8;
        } else {
            // (Finer at the small end.)
            self.tools.feather = (t * t * FEATHER as f32 + 0.5) as u8;
        }
    }

    /// A finger left one of them.
    pub(super) fn tools_let_go(&mut self, a: Act) {
        if a == Act::Tolerance {
            self.wand_again();
        } else {
            self.doc.set_feather(self.tools.feather);
        }
    }

    pub(super) fn tools_act(&mut self, a: Act) {
        self.stale_all = true;
        match a {
            Act::Join(k) => self.tools.join = JOINS[k as usize % 3].1,
            Act::Ellipse(on) => self.tools.ellipse = on,
            Act::Joined => {
                self.tools.joined = !self.tools.joined;
                self.wand_again();
            }
            Act::StampFrom => self.tools.picking = !self.tools.picking || self.tools.from.is_none(),
            Act::Sharpen(on) => self.tools.sharpen = on,
            _ => {}
        }
    }

    /// What the menu and the bar do with the selection.
    pub(super) fn select_command(&mut self, c: Cmd, now: u64) {
        let r = match c {
            Cmd::SelectAll => {
                self.doc.select_all();
                Ok(())
            }
            Cmd::Deselect => {
                self.doc.deselect();
                Ok(())
            }
            Cmd::SelectRest => {
                self.doc.select_rest();
                Ok(())
            }
            Cmd::CopyLayer | Cmd::CutLayer => self.doc.lift_selection(c == Cmd::CutLayer),
            Cmd::MaskSelected => self.doc.mask_from_selection(),
            _ => self.doc.fill(self.color()),
        };
        self.said(r, now);
    }

    // ---- the bar ----

    /// The bar under the picture: a row for the tool, and one for what is selected.
    pub(super) fn tool_bar(&self) -> Option<Rect> {
        let mut s = self.stage();
        s.h -= self.keyboard().map_or(0, |k| k.h - 6);
        let left = if self.tool.brushes() { 100 } else { 12 };
        let room = s.w - left - 12;
        if let Some((want, rows)) = self.make_bar(room) {
            let (w, h) = (want.min(room), rows * LINE + 8);
            return Some(Rect::new((s.x + (s.w - w) / 2).max(s.x + left), s.y + s.h - h - 14, w, h));
        }
        let rows = match self.tool {
            t if t.selects() => 1 + self.doc.selection().is_some() as i32,
            t if t.retouches() => 1,
            _ => return None,
        };
        let want = match self.tool {
            Tool::Heal => 560,
            Tool::Stamp => 520,
            Tool::Blur => 250,
            Tool::Wand => 850,
            _ if rows == 2 => 850,
            Tool::Select => 440,
            _ => 330,
        };
        let w = want.min(s.w - left - 12);
        let h = rows * LINE + 8;
        Some(Rect::new((s.x + (s.w - w) / 2).max(s.x + left), s.y + s.h - h - 14, w, h))
    }

    /// Draw the bar inside `clip`, and make it tappable.
    pub(super) fn draw_tool_bar(&mut self, c: &mut Canvas, clip: Area) {
        let Some(b) = self.tool_bar() else { return };
        if b.area().and(clip).empty() {
            return;
        }
        c.limit = clip;
        c.round(b, 20, CARD);
        self.hits.push((b, Act::Nothing));
        if self.make_bar(0).is_some() {
            self.draw_make_bar(c, b);
            c.limit = EVERYWHERE;
            return;
        }
        let end = b.x + b.w - 8;
        let (mut x, y) = (b.x + 8, b.y + 9);
        // A button at `x` if it fits before `end`; gives where the next one goes.
        let put = |s: &mut App, c: &mut Canvas, x: i32, y: i32, t: &str, a: Act, on: bool| {
            let r = Rect::new(x, y, c.text_width(t, 24, false) + 28, 50);
            if r.x + r.w > end {
                return x;
            }
            if on || s.held(a) {
                c.round(r, 14, if on { BLUE } else { BTN });
            }
            c.label(r, t, 24, false, TEXT);
            s.hits.push((r, a));
            r.x + r.w + 4
        };
        match self.tool {
            Tool::Heal => {
                c.text_fit(b.x + 24, y + 13, "Paint over a spot or a line to remove it", 24, false, TEXT, b.w - 48);
            }
            Tool::Stamp => {
                let picking = self.tools.picking;
                c.round(Rect::new(x, y, c.text_width("Pick source", 24, false) + 28, 50), 14, BTN);
                x = put(self, c, x, y, "Pick source", Act::StampFrom, picking);
                c.text_fit(x + 12, y + 13, if picking { "Tap the place to copy from" } else { "Paint to copy it" }, 24, false, DIM, end - x - 20);
            }
            Tool::Blur => {
                let on = self.tools.sharpen;
                x = put(self, c, x, y, "Blur", Act::Sharpen(false), !on);
                put(self, c, x, y, "Sharpen", Act::Sharpen(true), on);
            }
            _ => {
                if self.tool == Tool::Select {
                    for (i, on) in [(Icon::Select, false), (Icon::Ellipse, true)] {
                        let now = self.tools.ellipse == on;
                        self.icon_button(c, Rect::new(x, y, 50, 50), i, Act::Ellipse(on), now, true);
                        x += 54;
                    }
                    x += 12;
                }
                for (k, (t, j)) in JOINS.into_iter().enumerate() {
                    let on = self.tools.join == j;
                    x = put(self, c, x, y, t, Act::Join(k as u8), on);
                }
                if self.tool == Tool::Wand {
                    let on = self.tools.joined;
                    let more = c.text_width("Connected", 24, false) + 28;
                    let t = self.tools.tolerance;
                    if end - x - more > 220 {
                        self.bar_slider(c, Rect::new(x + 8, y, end - more - x - 16, 50), "Tolerance", &format!("{t}"), t as f32 / MOST as f32, Act::Tolerance);
                    }
                    put(self, c, end - more, y, "Connected", Act::Joined, on);
                }
            }
        }
        if self.tool.selects() && self.doc.selection().is_some() {
            let y = y + LINE;
            c.fill(Rect::new(b.x + 14, y - 6, b.w - 28, 1), BTN);
            let held = self.fingers.iter().any(|f| f.act == Some(Act::Feather));
            let n = if held { self.tools.feather } else { self.doc.feather() };
            // The buttons from the right, the slider in what is left.
            let mut right = end - 50;
            self.icon_button(c, Rect::new(right, y, 50, 50), Icon::Close, Act::Do(Cmd::Deselect), false, true);
            for (t, cmd) in [("Make mask", Cmd::MaskSelected), ("To layer", Cmd::CopyLayer), ("Invert", Cmd::SelectRest)] {
                let w = c.text_width(t, 24, false) + 28;
                if right - w - 6 < b.x + 8 {
                    break;
                }
                right -= w + 6;
                self.button(c, Rect::new(right, y, w, 50), t, Act::Do(cmd), if cmd == Cmd::MaskSelected { BLUE } else { BTN });
            }
            let room = Rect::new(b.x + 16, y, right - b.x - 28, 50);
            if room.w > 200 {
                self.bar_slider(c, room, "Soft edge", &format!("{n}"), libm::sqrtf(n as f32 / FEATHER as f32), Act::Feather);
            }
        }
        c.limit = EVERYWHERE;
    }

    /// A name, a slider and its value in one row. (Its tappable part is the slider.)
    fn bar_slider(&mut self, c: &mut Canvas, r: Rect, name: &str, value: &str, t: f32, a: Act) {
        let nw = c.text_width(name, 24, false);
        let vw = c.text_width("100", 24, false);
        let named = r.w > nw + vw + 130;
        if named {
            c.text(r.x, r.y + 13, name, 24, false, DIM);
        }
        let x = if named { r.x + nw + 4 } else { r.x };
        let bar = Rect::new(x, r.y, r.x + r.w - vw - 4 - x, r.h);
        let (x0, x1, y) = (bar.x + 16, bar.x + bar.w - 16, r.y + 25);
        let at = x0 + ((x1 - x0) as f32 * t.clamp(0.0, 1.0)) as i32;
        c.round(Rect::new(x0, y - 4, x1 - x0, 8), 4, TRACK);
        c.round(Rect::new(x0, y - 4, at - x0, 8), 4, BLUE);
        c.disc(at as f32, y as f32, 14.0, 0xFFFFFF);
        c.text(r.x + r.w - vw, r.y + 13, value, 24, false, TEXT);
        self.hits.push((bar, a));
    }

    // ---- over the picture ----

    /// The dashed line round the selection, what the finger draws, and the stamp's mark,
    /// inside `r` (window pixels, on the stage).
    pub(super) fn draw_marks(&self, c: &mut Canvas, r: Area) {
        self.draw_edge(c, r);
        let (s, v) = (self.stage(), self.view);
        let on = |p: (f32, f32)| (p.0 * v.zoom + v.x + s.x as f32, p.1 * v.zoom + v.y + s.y as f32);
        c.limit = r;
        self.draw_fade(c, r);
        self.draw_words(c);
        let line = |c: &mut Canvas, pts: &[(f32, f32)]| {
            for (width, col) in [(4.0, 0x000000), (2.0, 0xFFFFFF)] {
                pts.windows(2).for_each(|w| c.line(on(w[0]), on(w[1]), width, col));
            }
        };
        match &self.tools.draft {
            Some(Draft::Line(pts)) => {
                line(c, pts);
                if let (Tool::Lasso, Some(&a), Some(&b)) = (self.tool, pts.first(), pts.last()) {
                    c.line(on(a), on(b), 1.5, 0xFFFFFF); // where it will be closed
                }
            }
            Some(Draft::Shape(p, q)) => {
                if self.tools.ellipse {
                    let (cx, cy, rx, ry) = ((p.0 + q.0) / 2.0, (p.1 + q.1) / 2.0, (q.0 - p.0) / 2.0, (q.1 - p.1) / 2.0);
                    let pts: Vec<_> = (0..=72).map(|i| (i as f32 * 5.0).to_radians()).map(|a| (cx + rx * libm::cosf(a), cy + ry * libm::sinf(a))).collect();
                    line(c, &pts);
                } else {
                    line(c, &[*p, (q.0, p.1), *q, (p.0, q.1), *p]);
                }
                // Its size, as it will be.
                let (w, h) = (self.doc.w as f32, self.doc.h as f32);
                let n = |a: f32, b: f32, m: f32| libm::fabsf(libm::roundf(a.clamp(0.0, m)) - libm::roundf(b.clamp(0.0, m))) as i32;
                let at = on(*q);
                let t = Rect::new((at.0 as i32 + 20).min(s.x + s.w - 190), (at.1 as i32 + 20).min(s.y + s.h - 50), 180, 40);
                c.round(t, 20, CARD);
                c.label(t, &format!("{} x {}", n(p.0, q.0, w), n(p.1, q.1, h)), 24, false, TEXT);
            }
            _ => {}
        }
        if let Some(p) = self.mark() {
            let (x, y) = on(p);
            for (width, col) in [(4.0, 0x000000), (2.0, 0xFFFFFF)] {
                c.ring(x, y, 12.0, width, col);
                c.line((x - 19.0, y), (x + 19.0, y), width, col);
                c.line((x, y - 19.0), (x, y + 19.0), width, col);
            }
        }
        c.limit = EVERYWHERE;
    }

    fn draw_edge(&self, c: &mut Canvas, r: Area) {
        let Some(sel) = self.doc.selection() else { return };
        // (A layer being moved out of it: nothing is selected any more then.)
        let (s, v) = (self.stage(), self.view);
        let b = v.area(sel.bounds);
        let r = r.and(Area::new(b.x0 + s.x, b.y0 + s.y, b.x1 + s.x, b.y1 + s.y));
        if r.empty() {
            return;
        }
        // Two pixels wide, on the inside. Each screen row as yes or no, with two more
        // points at each end; five rows are kept.
        let n = (r.x1 - r.x0) as usize;
        let xs: Vec<i32> = (r.x0 - 2..r.x1 + 2).map(|x| libm::floorf(((x - s.x) as f32 + 0.5 - v.x) / v.zoom) as i32).collect();
        let row = |y: i32| -> Vec<bool> {
            let py = libm::floorf(((y - s.y) as f32 + 0.5 - v.y) / v.zoom) as i32;
            xs.iter().map(|&x| sel.has(x, py)).collect()
        };
        let mut rows: Vec<Vec<bool>> = (-2..3).map(|i| row(r.y0 + i)).collect();
        for y in r.y0..r.y1 {
            let out = &mut c.px[y as usize * self.w + r.x0 as usize..][..n];
            for (i, o) in out.iter_mut().enumerate() {
                if rows[2][i + 2] && !(rows[0][i + 2] && rows[4][i + 2] && rows[2][i] && rows[2][i + 4]) {
                    *o = if (r.x0 + i as i32 + y) >> 3 & 1 == 0 { 0xFFFFFF } else { 0 };
                }
            }
            rows.rotate_left(1);
            rows[4] = row(y + 3);
        }
    }

    /// For the tests and menus.
    pub(super) fn tools_report(&self) -> String {
        let mut t = format!("tool {:?}\nselected {}\ntyping {}\n", self.tool, self.doc.selection().is_some() as u8, self.typing() as u8);
        if let Some(w) = self.doc.typing() {
            t.push_str(&format!("text {}\n", w.words.escape_debug()));
        }
        if let Some(s) = self.doc.selection() {
            let b = s.bounds;
            t.push_str(&format!("selection {} {} {} {}\n", b.x0, b.y0, b.x1, b.y1));
        }
        t
    }
}

/// Points along a line drawn with the wand, close enough together to meet each colour.
fn along(pts: &[(f32, f32)]) -> Vec<(i32, i32)> {
    let step = pts.len().div_ceil(60).max(1);
    pts.iter().step_by(step).chain(pts.last()).map(|p| (libm::floorf(p.0) as i32, libm::floorf(p.1) as i32)).collect()
}
