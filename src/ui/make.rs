//! The tools that make something new: shapes, gradients and text, with their bar and
//! the keyboard on the screen.

use super::tools::{Draft, LINE};
use super::*;
use crate::doc::{Figure, Form, Gradient};
use crate::field::{Clip, Edit, Field, NoClip, To};
use crate::text::{Align, FACES, LONGEST, SIZES, Text};

const FORMS: [(Icon, Form); 7] =
    [(Icon::Line, Form::Line), (Icon::Arrow, Form::Arrow), (Icon::Box, Form::Box), (Icon::Round, Form::Round), (Icon::Oval, Form::Ellipse), (Icon::Triangle, Form::Triangle), (Icon::Star, Form::Star)];
const ALIGNS: [(Icon, Align); 3] = [(Icon::AlignLeft, Align::Left), (Icon::AlignMiddle, Align::Middle), (Icon::AlignRight, Align::Right)];

/// The name of shape `k` of the bar.
pub(super) fn form_name(k: u8) -> &'static str {
    match FORMS.get(k as usize).map(|f| f.1) {
        Some(Form::Line) => "Line",
        Some(Form::Arrow) => "Arrow",
        Some(Form::Box) => "Rectangle",
        Some(Form::Round) => "Rounded rectangle",
        Some(Form::Ellipse) => "Ellipse",
        Some(Form::Triangle) => "Triangle",
        _ => "Star",
    }
}

// Keys that are no letters (`Act::Key`).
const RUB: u8 = 8;
const ENTER: u8 = 13;
const SHIFT: u8 = 1;
const PAGE: u8 = 2;
/// The keyboard's rows, letters and signs. The last row is drawn by itself.
const KEYS: [[&[u8]; 3]; 2] = [[b"qwertyuiop\x08", b"asdfghjkl\r", b"\x01zxcvbnm,.?"], [b"1234567890\x08", b"@#&*()'\"/\r", b"-+=_%:;!?~"]];
const KEY: i32 = 62;
/// From a finger down on Backspace to the second letter going, and from then on (ms).
const HOLD: u64 = 450;
const AGAIN: u64 = 60;

/// How these tools are set.
pub(super) struct Making {
    form: Form,
    fill: bool,
    equal: bool,
    /// The gradient's colours, and which one the colour wheel sets.
    ends: [u32; 2],
    end: usize,
    round: bool,
    /// It ends in nothing instead of the second colour.
    out: bool,
    face: u8,
    bold: bool,
    align: Align,
    /// The words being typed, with the caret and what is selected.
    pub(super) words: Field,
    /// The colour in use when the text got its own: a later one is for the text.
    color: u32,
    /// The keyboard on the screen: shown; capitals (2: until tapped again); signs.
    pub(super) keys: bool,
    pub(super) shift: u8,
    signs: bool,
    /// When a held Backspace rubs out the next letter.
    rub: u64,
}

impl Default for Making {
    fn default() -> Making {
        Making {
            form: Form::Line,
            fill: false,
            equal: false,
            ends: [0, 0xFFFFFF],
            end: 0,
            round: false,
            out: false,
            face: 0,
            bold: false,
            align: Align::Left,
            words: Field::new(LONGEST).lines(),
            color: 0,
            keys: true,
            shift: 0,
            signs: false,
            rub: 0,
        }
    }
}

/// Where letter `n` of `t` starts, and how many letters come before byte `at`.
fn byte(t: &str, n: usize) -> usize {
    t.char_indices().nth(n).map_or(t.len(), |c| c.0)
}
fn letters(t: &str, at: usize) -> usize {
    t[..at].chars().count()
}

impl App {
    // ---- shapes and gradients ----

    fn figure(&self, a: (f32, f32), b: (f32, f32)) -> Figure {
        let m = &self.making;
        let f = Figure { form: m.form, a, b, width: self.size[3], fill: m.fill };
        if m.equal { f.even() } else { f }
    }

    fn fade(&self, a: (f32, f32), b: (f32, f32)) -> Gradient {
        let [from, to] = self.fade_ends();
        Gradient { a, b, from: from | 0xFF00_0000, to: if self.making.out { from } else { to | 0xFF00_0000 }, round: self.making.round }
    }

    fn fade_ends(&self) -> [u32; 2] {
        let mut e = self.making.ends;
        e[self.making.end] = self.color();
        e
    }

    /// A finger comes down at a picture point. None: not now.
    pub(super) fn make_begin(&mut self, p: (f32, f32), now: u64) -> Option<Draft> {
        if self.tool == Tool::Text {
            return Some(self.words_down(p));
        }
        if let Some(why) = self.doc.refuses() {
            self.say(String::from(why), now);
            return None;
        }
        if self.tool == Tool::Gradient {
            return Some(Draft::Fade(p, p));
        }
        self.doc.stroke_begin(self.color(), (self.opacity[3] * 255.0 + 0.5) as u32, false);
        Some(Draft::Figure(p, p))
    }

    /// Show the shape where the finger is now.
    pub(super) fn make_show(&mut self, host: &mut dyn Host) {
        if let Some(Draft::Figure(a, b)) = self.tools.draft {
            let f = self.figure(a, b);
            let r = self.doc.stroke_figure(&f);
            self.show_doc(host, r);
        }
    }

    /// The finger lifted: the shape or gradient stays. `moved`: it was no tap.
    pub(super) fn make_end(&mut self, d: Draft, moved: bool, now: u64) {
        self.stale_all = true;
        match d {
            Draft::Figure(a, b) if moved => {
                let f = self.figure(a, b);
                self.doc.stroke_figure(&f);
                self.doc.stroke_end();
            }
            Draft::Figure(..) => {
                self.doc.stroke_cancel();
                self.say(String::from("Drag to draw the shape"), now);
            }
            Draft::Fade(a, b) if moved => {
                let g = self.fade(a, b);
                let r = self.doc.gradient(&g);
                self.said(r, now);
            }
            Draft::Fade(..) => self.say(String::from("Drag from where the gradient starts to where it ends"), now),
            Draft::Words(p, was) => self.words_up(p, was.is_some(), moved, now),
            _ => {}
        }
    }

    /// The gradient as it will be, over the picture inside `r` (window pixels).
    pub(super) fn draw_fade(&self, c: &mut Canvas, r: Area) {
        let Some(Draft::Fade(a, b)) = self.tools.draft else { return };
        let (s, v) = (self.stage(), self.view);
        let all = v.area(self.doc.all());
        let r = r.and(Area::new(all.x0 + s.x, all.y0 + s.y, all.x1 + s.x, all.y1 + s.y));
        let on = |p: (f32, f32)| (p.0 * v.zoom + v.x + s.x as f32, p.1 * v.zoom + v.y + s.y as f32);
        if !self.doc.on_mask && !r.empty() {
            // (Worked out in window pixels.)
            let g = Gradient { a: on(a), b: on(b), ..self.fade(a, b) }.ready();
            let xs: Vec<i32> = (r.x0..r.x1).map(|x| libm::floorf(((x - s.x) as f32 + 0.5 - v.x) / v.zoom) as i32).collect();
            let sel = self.doc.selection();
            for y in r.y0..r.y1 {
                let py = libm::floorf(((y - s.y) as f32 + 0.5 - v.y) / v.zoom) as i32;
                if py < 0 || py >= self.doc.h as i32 {
                    continue;
                }
                let row = &mut c.px[y as usize * self.w + r.x0 as usize..][..xs.len()];
                for (i, (o, &px)) in row.iter_mut().zip(&xs).enumerate() {
                    if px >= 0 && px < self.doc.w as i32 && sel.is_none_or(|s| s.has(px, py)) {
                        *o = over(g.at(r.x0 + i as i32, y), *o);
                    }
                }
            }
        }
        let (p, q) = (on(a), on(b));
        c.line(p, q, 4.0, 0x000000);
        c.line(p, q, 2.0, 0xFFFFFF);
        for (e, col) in [p, q].into_iter().zip(self.fade_ends()) {
            c.disc(e.0, e.1, 14.0, 0xFFFFFF);
            c.disc(e.0, e.1, 11.0, col);
        }
    }

    // ---- text ----

    pub(super) fn typing(&self) -> bool {
        self.doc.typing().is_some()
    }

    /// Something is being typed that isn't in the undo list yet.
    pub(super) fn typed(&self) -> bool {
        self.doc.typing().is_some_and(|t| !t.words.trim().is_empty())
    }

    /// The text is done: it stays as a layer. True if there was one with words.
    pub(super) fn words_done(&mut self) -> bool {
        let some = self.typed();
        if self.typing() {
            self.doc.text_end();
            self.stale_all = true;
        }
        some
    }

    /// On the text being typed (with some room around it)?
    fn on_words(&self, p: (f32, f32)) -> bool {
        self.doc.typing().is_some_and(|t| {
            let (b, q) = (t.laid().bounds(), 30.0 / self.view.zoom);
            p.0 >= b.0 - q && p.0 < b.2 + q && p.1 >= b.1 - q && p.1 < b.3 + q
        })
    }

    fn words_down(&mut self, p: (f32, f32)) -> Draft {
        let was = self.doc.typing().filter(|_| self.on_words(p)).map(|t| (t.x, t.y));
        Draft::Words(p, was)
    }

    /// The finger went on to `q`: it takes the text along, or the picture.
    pub(super) fn words_move(&mut self, p: (f32, f32), was: Option<(f32, f32)>, q: (f32, f32), step: (i32, i32)) {
        match was {
            Some(was) => self.retext(|t| (t.x, t.y) = (libm::roundf(was.0 + q.0 - p.0), libm::roundf(was.1 + q.1 - p.1))),
            None => {
                let s = self.stage();
                self.view.x += step.0 as f32;
                self.view.y += step.1 as f32;
                self.view.hold(&self.doc, s.w as usize, s.h as usize);
                self.stale_stage = true;
            }
        }
    }

    fn words_up(&mut self, p: (f32, f32), own: bool, moved: bool, now: u64) {
        if moved {
            return;
        }
        if !own {
            self.words_done();
            let size = self.size[4];
            let at = self.doc.text_at(p.0, p.1);
            let new = Text {
                words: String::new(),
                face: self.making.face,
                bold: self.making.bold,
                align: self.making.align,
                size,
                color: self.color(),
                x: libm::roundf(p.0),
                y: libm::roundf(p.1 - size * 0.6),
            };
            if let Err(e) = self.doc.text_begin(at, new) {
                return self.say(String::from(e), now);
            }
            self.making.shift = at.is_none() as u8;
            self.making.signs = false;
            if let Some(t) = self.doc.typing().cloned() {
                self.set_color(t.color);
                self.size[4] = t.size;
                let m = &mut self.making;
                (m.face, m.bold, m.align) = (t.face, t.bold, t.align);
                m.color = hsv(self.hue, self.sat, self.val);
                m.words.set(&t.words);
            }
        }
        if let Some(t) = self.doc.typing() {
            let at = byte(&t.words, t.laid().letter(p.0, p.1));
            self.making.words.put(at, at);
        }
        self.words_in_view();
    }

    fn retext(&mut self, f: impl FnOnce(&mut Text)) {
        let Some(mut t) = self.doc.typing().cloned() else { return };
        f(&mut t);
        self.doc.text_set(t);
        self.stale_all = true;
    }

    /// The text gets what was set beside the picture: typeface, size, colour...
    pub(super) fn words_follow(&mut self) {
        let Some(t) = self.doc.typing() else { return };
        let (color, size) = (self.color(), self.size[4].clamp(SIZES.0, SIZES.1));
        let m = &mut self.making;
        let mut n = t.clone();
        if color != m.color {
            (m.color, n.color) = (color, color);
        }
        if n.align != m.align {
            // (The words stay where they are.)
            let b = t.laid().bounds();
            n.align = m.align;
            n.x = libm::roundf(match m.align {
                Align::Left => b.0,
                Align::Middle => (b.0 + b.2) / 2.0,
                Align::Right => b.2,
            });
        }
        (n.face, n.bold, n.size) = (m.face, m.bold, size);
        if n != *t {
            self.doc.text_set(n);
            self.stale_all = true;
        }
    }

    /// A letter or key for the text.
    pub(super) fn words_key(&mut self, c: char, now: u64) {
        if self.pdf_letter(c) {
            return;
        }
        let was = self.making.words.len();
        let f = &mut self.making.words;
        match c {
            '\u{8}' => f.back(),
            '\u{7f}' => f.edit(Edit::Remove(To::Right), &mut NoClip),
            '\u{2190}' => f.edit(Edit::Go(To::Left, false), &mut NoClip),
            '\u{2192}' => f.edit(Edit::Go(To::Right, false), &mut NoClip),
            '\u{2191}' | '\u{2193}' => self.words_line(c == '\u{2191}', false),
            c if c.is_control() && c != '\n' => return,
            c => {
                let some = !f.selected().is_empty();
                f.insert(c);
                if f.len() == was && !some {
                    self.say(String::from("This text can't get any longer"), now);
                }
            }
        }
        self.words_changed();
    }

    /// A key that moves, selects, copies... in the text.
    pub(super) fn words_edit(&mut self, e: Edit, clip: &mut dyn Clip) {
        self.making.words.edit(e, clip);
        self.words_changed();
    }

    /// Up or down a line; `select`: with Shift held.
    pub(super) fn words_line(&mut self, up: bool, select: bool) {
        let Some(t) = self.doc.typing() else { return };
        let (l, f) = (t.laid(), &mut self.making.words);
        let (x, line) = l.at[letters(f, f.at()).min(l.at.len() - 1)];
        let line = if up { line.checked_sub(1) } else { Some(line + 1).filter(|&k| k < l.lines.len()) };
        let at = match line {
            Some(k) => byte(f, l.letter(x, l.lines[k].2 + l.high / 2.0)),
            None if up => 0,
            None => f.len(),
        };
        f.put(at, if select { f.from() } else { at });
        self.words_changed();
    }

    /// The picture gets what the text box holds now.
    fn words_changed(&mut self) {
        if self.doc.typing().is_some_and(|t| *t.words != *self.making.words) {
            let new = String::from(&*self.making.words);
            self.retext(|t| t.words = new);
        }
        self.stale_stage = true;
        self.words_in_view();
    }

    /// A key on the screen's keyboard goes down.
    pub(super) fn screen_key(&mut self, k: u8, now: u64) {
        self.stale_all = true;
        let m = &mut self.making;
        match k {
            SHIFT => m.shift = (m.shift + 1) % 3,
            PAGE => m.signs = !m.signs,
            RUB => {
                m.rub = now + HOLD;
                self.words_key('\u{8}', now);
            }
            ENTER => self.words_key('\n', now),
            k => {
                let c = k as char;
                let c = if m.shift > 0 { c.to_ascii_uppercase() } else { c };
                m.shift -= (m.shift == 1) as u8;
                self.words_key(c, now);
            }
        }
    }

    /// Backspace held down goes on.
    pub(super) fn keys_held(&mut self, now: u64) {
        if self.fingers.iter().any(|f| f.act == Some(Act::Key(RUB))) && now >= self.making.rub {
            self.making.rub = now + AGAIN;
            self.words_key('\u{8}', now);
        }
    }

    pub(super) fn keys_wait(&self, now: u64) -> Option<u32> {
        self.fingers.iter().any(|f| f.act == Some(Act::Key(RUB))).then(|| self.making.rub.saturating_sub(now).max(1) as u32)
    }

    /// Letters came from a real keyboard: the one on the screen isn't needed.
    pub(super) fn real_keys(&mut self) {
        self.stale_all |= core::mem::take(&mut self.making.keys);
    }

    /// Move the picture if the caret is off the screen or under the keyboard.
    fn words_in_view(&mut self) {
        let Some(c) = self.caret() else { return };
        let s = self.stage();
        let low = self.tool_bar().map_or(s.y + s.h, |b| b.y) as f32 - 16.0;
        let (left, right) = (s.x as f32 + 110.0, (s.x + s.w) as f32 - 30.0);
        let up = (c.2 - low).max(0.0).min(c.1 - s.y as f32 - 16.0);
        self.view.y -= if c.1 < s.y as f32 + 16.0 { c.1 - s.y as f32 - 16.0 } else { up };
        self.view.x -= if c.0 < left { c.0 - left } else { (c.0 - right).max(0.0) };
        self.stale_stage = true;
    }

    /// The caret in the window: x, top and bottom.
    fn caret(&self) -> Option<(f32, f32, f32)> {
        let l = self.doc.typing()?.laid();
        let f = &self.making.words;
        let (x, line) = l.at[letters(f, f.at()).min(l.at.len() - 1)];
        let top = l.lines[line].2;
        let (s, v) = (self.stage(), self.view);
        let y = |y: f32| y * v.zoom + v.y + s.y as f32;
        Some((x * v.zoom + v.x + s.x as f32, y(top), y(top + l.high)))
    }

    /// Where words are being typed, for the desktop's suggestions.
    pub(super) fn spot(&self) -> String {
        if self.sheet == Sheet::Open {
            return self.browse_spot();
        }
        match self.caret() {
            _ if self.pdf.is_some() => if self.sheet == Sheet::None { self.pdf_spot() } else { String::new() },
            Some((x, a, b)) if self.sheet == Sheet::None => self.making.words.spot((x as i32, a as i32 - 12, (b - a) as i32 + 24), self.making.keys, true),
            _ => String::new(),
        }
    }

    /// A line round the text being typed, what is selected in it, and the caret.
    pub(super) fn draw_words(&self, c: &mut Canvas) {
        let Some(t) = self.doc.typing() else { return };
        let (s, v, b) = (self.stage(), self.view, t.laid().bounds());
        let on = |x: f32, y: f32| ((x * v.zoom + v.x) as i32 + s.x, (y * v.zoom + v.y) as i32 + s.y);
        let ((x0, y0), (x1, y1)) = (on(b.0, b.1), on(b.2, b.3));
        frame(c, Rect::new(x0 - 12, y0 - 4, x1 - x0 + 24, y1 - y0 + 8), BLUE);
        let (f, l) = (&self.making.words, t.laid());
        let sel = letters(f, f.selected().start)..letters(f, f.selected().end).min(l.at.len() - 1);
        for (n, line) in l.lines.iter().enumerate().filter(|_| !sel.is_empty()) {
            let mut on_line = (sel.start..=sel.end).filter(|&k| l.at[k].1 == n);
            if let Some(a) = on_line.next() {
                // (A line whose end is selected too goes on a little.)
                let b = on_line.next_back().unwrap_or(a);
                let more = if b < sel.end { l.high / 5.0 } else { 0.0 };
                let ((xa, ya), (xb, yb)) = (on(l.at[a].0, line.2), on(l.at[b].0 + more, line.2 + l.high));
                c.round_alpha(Rect::new(xa, ya, xb - xa, yb - ya), 0, BLUE, 110);
            }
        }
        if let Some((x, a, b)) = self.caret() {
            // (Thin, so a narrow letter beside it stays readable, but longer than the line.)
            c.round(Rect::new(x as i32 - 1, a as i32 - 12, 3, (b - a) as i32 + 24), 1, BLUE);
        }
    }

    // ---- the bar and the keyboard ----

    /// What was tapped in the bar.
    pub(super) fn make_act(&mut self, a: Act) {
        self.stale_all = true;
        let ends = self.fade_ends();
        let m = &mut self.making;
        match a {
            Act::Form(k) => m.form = FORMS[k as usize % FORMS.len()].1,
            Act::Filled(on) => m.fill = on,
            Act::Equal => m.equal = !m.equal,
            Act::FadeRound(on) => m.round = on,
            Act::FadeOut => m.out = !m.out,
            Act::FadeEnd(k) => {
                (m.ends, m.end) = (ends, k as usize & 1);
                self.set_color(ends[k as usize & 1]);
            }
            Act::FadeSwap => {
                m.ends = [ends[1], ends[0]];
                let c = m.ends[m.end];
                self.set_color(c);
            }
            Act::Face(k) => m.face = k,
            Act::Bold => m.bold = !m.bold,
            Act::Align(k) => m.align = ALIGNS[k as usize % 3].1,
            Act::Keys => m.keys = !m.keys,
            Act::TextDone => {
                self.words_done();
            }
            _ => {}
        }
    }

    /// How wide this tool's bar wants to be, and its rows.
    pub(super) fn make_bar(&self, room: i32) -> Option<(i32, i32)> {
        match self.tool {
            Tool::Shape => Some((730, 1)),
            Tool::Gradient => Some((500, 1)),
            Tool::Text => Some(if room < 860 { (560, 2) } else { (860, 1) }),
            _ => None,
        }
    }

    pub(super) fn draw_make_bar(&mut self, c: &mut Canvas, b: Rect) {
        let (mut x, mut y, end) = (b.x + 8, b.y + 9, b.x + b.w - 8);
        let on = |b: bool| if b { BLUE } else { BTN };
        match self.tool {
            Tool::Shape => {
                for (k, (i, f)) in FORMS.into_iter().enumerate() {
                    self.icon_button(c, Rect::new(x, y, 50, 50), i, Act::Form(k as u8), self.making.form == f, true);
                    x += 54;
                }
                x += 8;
                let (fill, equal) = (self.making.fill, self.making.equal);
                for (t, a, sel) in [("Outline", Act::Filled(false), !fill), ("Filled", Act::Filled(true), fill), ("Equal sides", Act::Equal, equal)] {
                    x = self.bar_button(c, x, y, end, t, a, sel);
                }
            }
            Tool::Gradient => {
                let (ends, end_, out, round) = (self.fade_ends(), self.making.end, self.making.out, self.making.round);
                for (k, col) in ends.into_iter().enumerate() {
                    let q = Rect::new(x, y, 50, 50);
                    if end_ == k {
                        c.round(q.grow(-1), 13, mark());
                        c.round(q.grow(-4), 10, CARD);
                    }
                    if k == 1 && out {
                        c.round(q.grow(-7), 8, BTN);
                    } else {
                        c.round_own(q.grow(-7), 8, col);
                    }
                    self.hits.push((q, Act::FadeEnd(k as u8)));
                    x += 54;
                    if k == 0 {
                        self.icon_button(c, Rect::new(x, y, 44, 50), Icon::Swap, Act::FadeSwap, false, !out);
                        x += 48;
                    }
                }
                x += 8;
                for (t, a, sel) in [("Fade out", Act::FadeOut, out), ("Straight", Act::FadeRound(false), !round), ("Round", Act::FadeRound(true), round)] {
                    x = self.bar_button(c, x, y, end, t, a, sel);
                }
            }
            Tool::Text => {
                for (k, (t, ..)) in FACES.iter().enumerate() {
                    x = self.bar_button(c, x, y, end, t, Act::Face(k as u8), self.making.face == k as u8);
                }
                if b.h > LINE + 8 {
                    (x, y) = (b.x + 8, y + LINE);
                }
                let one = FACES[self.making.face as usize % FACES.len()].2.is_none();
                let (bold, align, keys) = (self.making.bold && !one, self.making.align, self.making.keys);
                let q = Rect::new(x + 4, y, 50, 50);
                if bold || self.held(Act::Bold) {
                    c.round(q, 14, on(bold));
                }
                c.label(q, "B", 32, true, if one { OFF } else { TEXT });
                self.hits.push((q, Act::Bold));
                x += 58;
                for (k, (i, a)) in ALIGNS.into_iter().enumerate() {
                    self.icon_button(c, Rect::new(x, y, 50, 50), i, Act::Align(k as u8), a == align, true);
                    x += 54;
                }
                if self.typing() {
                    self.icon_button(c, Rect::new(end - 142, y, 50, 50), Icon::Keyboard, Act::Keys, keys, true);
                    self.button(c, Rect::new(end - 86, y, 86, 50), "Done", Act::TextDone, BLUE);
                } else if end - x > 130 {
                    c.text_fit(x + 10, y + 13, "Tap the picture", 24, false, DIM, end - x - 10);
                }
            }
            _ => {}
        }
    }

    /// A named button of the bar if it fits before `end`; gives where the next one goes.
    fn bar_button(&mut self, c: &mut Canvas, x: i32, y: i32, end: i32, t: &str, a: Act, on: bool) -> i32 {
        let r = Rect::new(x, y, c.text_width(t, 24, false) + 26, 50);
        if r.x + r.w > end {
            return x;
        }
        if on || self.held(a) {
            c.round(r, 14, if on { BLUE } else { BTN });
        }
        c.label(r, t, 24, false, TEXT);
        self.hits.push((r, a));
        r.x + r.w + 4
    }

    /// The keyboard at the bottom of the picture, while there is something to type.
    pub(super) fn keyboard(&self) -> Option<Rect> {
        let (s, h) = (self.stage(), 4 * KEY + 12);
        (self.making.keys && self.writing() && s.h > h + 200).then(|| Rect::new(s.x, s.y + s.h - h, s.w, h))
    }

    pub(super) fn draw_keyboard(&mut self, c: &mut Canvas, clip: Area) {
        let Some(b) = self.keyboard() else { return };
        if b.area().and(clip).empty() {
            return;
        }
        c.limit = clip;
        c.fill(b, SIDE_BG);
        self.hits.push((b, Act::Nothing));
        let w = b.w.min(1300) - 12;
        let one = w / 11;
        let left = b.x + (b.w - 11 * one) / 2;
        let page = KEYS[self.making.signs as usize];
        for (r, keys) in page.into_iter().enumerate() {
            let x0 = left + (11 - keys.len() as i32) * one / 2;
            for (k, &key) in keys.iter().enumerate() {
                let last = r == 1 && key == ENTER;
                let q = Rect::new(x0 + k as i32 * one + 3, b.y + 9 + r as i32 * KEY, one - 6 + if last { one / 2 } else { 0 }, KEY - 6);
                self.draw_key(c, q, key);
            }
        }
        let y = b.y + 9 + 3 * KEY;
        for (x, wide, key) in [(0, 2, PAGE), (2, 1, b'\''), (3, 5, b' '), (8, 1, b'-'), (9, 1, b'!')] {
            self.draw_key(c, Rect::new(left + x * one + 3, y, wide * one - 6, KEY - 6), key);
        }
        let q = Rect::new(left + 10 * one + 3, y, one - 6, KEY - 6);
        c.round(q, 10, CARD);
        self.icon_button(c, q, Icon::Down, Act::Keys, false, true);
        c.limit = EVERYWHERE;
    }

    fn draw_key(&mut self, c: &mut Canvas, q: Rect, key: u8) {
        let (a, m) = (Act::Key(key), &self.making);
        let sign = matches!(key, RUB | ENTER | SHIFT | PAGE);
        let lit = key == SHIFT && m.shift > 0;
        let down = self.fingers.iter().any(|f| f.act == Some(a));
        c.round(q, 10, if lit || down { BLUE } else if sign { CARD } else { BTN });
        let (x, y) = q.mid();
        match key {
            RUB => c.icon(Icon::Rub, x, y, 34, TEXT),
            ENTER => c.icon(Icon::Enter, x, y, 34, TEXT),
            SHIFT => {
                c.icon(Icon::Shift, x, y, 34, TEXT);
                if m.shift == 2 {
                    c.round(Rect::new(x - 9, y + 17, 18, 3), 1, TEXT);
                }
            }
            PAGE => c.label(q, if m.signs { "abc" } else { "123" }, 24, false, TEXT),
            b' ' => {}
            k => {
                let k = if m.shift > 0 { k.to_ascii_uppercase() } else { k };
                c.label(q, &String::from(k as char), 32, false, TEXT);
            }
        }
        self.hits.push((q.grow(3), a));
    }
}
