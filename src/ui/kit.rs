//! The brushes card and the brush's settings, the colour palettes, and keeping both
//! from one start to the next.

use super::*;
use crate::brush::{SETS, Set};

const ROW: i32 = 52;
const HEAD: i32 = 50;
/// What the layers card needs at least.
const LAYERS: i32 = 450;

#[rustfmt::skip]
const PALETTES: [(&str, [u32; 12]); 6] = [
    ("Basics", [0x111318, 0xFFFFFF, 0x8A909C, 0x8D5A3B, 0xE8453C, 0xF28C28, 0xFFD23F, 0x3FB65F, 0x1FA8A0, 0x2F7DE1, 0x6A4FC8, 0xE76BA8]),
    ("Pastels", [0xFFF4E6, 0xFFD9C7, 0xFFC2C7, 0xF9C6E0, 0xE0C9F5, 0xC8CFFA, 0xBFE0FA, 0xBDEDE6, 0xC9F0CB, 0xE6F3B8, 0xFFEFB0, 0xD9D3CC]),
    ("Earth", [0x2B211B, 0x4A3528, 0x6E4B32, 0x96653F, 0xBE8A56, 0xDDB787, 0xF0DFC0, 0x4C5535, 0x77804A, 0xA5A66E, 0x8C3B2A, 0xC4663A]),
    ("Skin", [0x2D1A14, 0x4B2B20, 0x6B3F2B, 0x8A553A, 0xA66C49, 0xBF8560, 0xD39E7A, 0xE3B596, 0xF0CBB0, 0xF9DFCB, 0xC9655A, 0x8F3E3A]),
    ("Sea and sky", [0x07172B, 0x0E2F52, 0x17507E, 0x2676AD, 0x4C9FD4, 0x86C3E8, 0xC4E4F5, 0x0F5D5E, 0x2E9A93, 0x8ED3C2, 0xF7C59F, 0xEF8E6C]),
    ("Greys", [0x000000, 0x17181A, 0x2E3033, 0x45484D, 0x5D6067, 0x757981, 0x8E929A, 0xA7ABB2, 0xC0C3C9, 0xD8DADE, 0xECEDEF, 0xFFFFFF]),
];
const MINE: usize = PALETTES.len();
const PICTURE: usize = MINE + 1;

pub(super) struct Kit {
    pub brushes: [Brush; Brush::READY.len()],
    /// Their lines as the card shows them, and the one of the settings sheet.
    looks: Vec<(Brush, Vec<u8>)>,
    big: (Brush, Vec<u8>),
    pub scroll: i32,
    pub scroll0: i32,
    pub palette: usize,
    /// Colours kept by hand, the newest first, and those found in the picture.
    mine: Vec<u32>,
    found: Vec<u32>,
    /// The kept settings were read.
    ready: bool,
}

impl Default for Kit {
    fn default() -> Kit {
        let none = Brush([255; SETS]);
        Kit {
            brushes: Brush::READY.map(|b| b.1),
            looks: Brush::READY.map(|_| (none, Vec::new())).into(),
            big: (none, Vec::new()),
            scroll: 0,
            scroll0: 0,
            palette: 0,
            mine: Vec::new(),
            found: Vec::new(),
            ready: false,
        }
    }
}

impl Kit {
    /// A line each: "brush 3 100 100 ...", "palette 2", "mine FF0000 ...".
    fn to_file(&self) -> String {
        let mut t = String::new();
        for (k, b) in self.brushes.iter().enumerate() {
            if *b != Brush::READY[k].1 {
                t.push_str(&format!("brush {k}"));
                b.0.iter().for_each(|v| t.push_str(&format!(" {v}")));
                t.push('\n');
            }
        }
        if self.palette <= MINE {
            t.push_str(&format!("palette {}\n", self.palette));
        }
        if !self.mine.is_empty() {
            t.push_str("mine");
            self.mine.iter().for_each(|c| t.push_str(&format!(" {c:06X}")));
            t.push('\n');
        }
        t
    }

    fn read(&mut self, t: &str) {
        for l in t.lines() {
            let mut w = l.split_whitespace();
            match w.next() {
                Some("brush") => {
                    let k = w.next().and_then(|k| k.parse::<usize>().ok()).unwrap_or(usize::MAX);
                    let v: Vec<u8> = w.filter_map(|v| v.parse().ok()).filter(|&v| v <= 100).collect();
                    if let (Some(b), Ok(v)) = (self.brushes.get_mut(k), v.try_into()) {
                        *b = Brush(v);
                    }
                }
                Some("palette") => self.palette = w.next().and_then(|k| k.parse().ok()).filter(|&k| k <= MINE).unwrap_or(0),
                Some("mine") => self.mine = w.filter_map(|c| u32::from_str_radix(c, 16).ok()).filter(|&c| c <= 0xFF_FFFF).take(11).collect(),
                _ => {}
            }
        }
    }

    /// The colours to tap.
    pub fn colors(&self) -> &[u32] {
        match self.palette {
            MINE => &self.mine,
            PICTURE => &self.found,
            k => &PALETTES[k].1,
        }
    }

    fn name(k: usize) -> &'static str {
        match k {
            MINE => "My colours",
            PICTURE => "From picture",
            k => PALETTES[k].0,
        }
    }
}

/// Twelve colours that stand for the picture: common ones, but unlike each other.
fn main_colors(px: &[u32]) -> Vec<u32> {
    // How many points share the upper four bits, and their sums.
    let mut bins = alloc::vec![[0u64; 4]; 4096];
    let step = (px.len() / 200_000).max(1);
    for &p in px.iter().step_by(step) {
        let c = [p >> 16 & 0xFF, p >> 8 & 0xFF, p & 0xFF];
        let b = &mut bins[(c[0] >> 4 << 8 | c[1] >> 4 << 4 | c[2] >> 4) as usize];
        b[0] += 1;
        (0..3).for_each(|i| b[i + 1] += c[i] as u64);
    }
    let all: Vec<(f32, [f32; 3])> = bins.iter().filter(|b| b[0] > 0).map(|b| (b[0] as f32, [1, 2, 3].map(|i| b[i] as f32 / b[0] as f32))).collect();
    let far = |a: &[f32; 3], b: &[f32; 3]| (0..3).map(|i| (a[i] - b[i]) * (a[i] - b[i])).sum::<f32>();
    let mut got: Vec<[f32; 3]> = Vec::new();
    while got.len() < 12 {
        let worth = |c: &(f32, [f32; 3])| {
            let d = got.iter().map(|g| far(g, &c.1)).fold(200.0 * 200.0, f32::min);
            if d < 300.0 { 0.0 } else { libm::powf(c.0, 0.4) * d }
        };
        let Some(best) = all.iter().max_by(|a, b| worth(a).total_cmp(&worth(b))).filter(|c| worth(c) > 0.0) else { break };
        got.push(best.1);
    }
    got.sort_by(|a, b| (a[0] * 3.0 + a[1] * 6.0 + a[2]).total_cmp(&(b[0] * 3.0 + b[1] * 6.0 + b[2])));
    got.iter().map(|c| (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32).collect()
}

impl App {
    /// The first look at the host: what was set before the last end.
    pub(super) fn kit_load(&mut self, host: &mut dyn Host) {
        if !core::mem::replace(&mut self.kit.ready, true) {
            let t = host.kept();
            self.kit.read(&t);
            self.stale_all = true;
        }
    }

    fn kit_keep(&mut self, host: &mut dyn Host) {
        host.keep(&self.kit.to_file());
    }

    pub(super) fn kit_act(&mut self, host: &mut dyn Host, a: Act) {
        self.stale_all = true;
        match a {
            Act::BrushEdit => self.open_sheet(Sheet::Brush),
            Act::BrushReset => {
                self.kit.brushes[self.brush] = Brush::READY[self.brush].1;
                self.kit_keep(host);
            }
            Act::Palettes => {
                self.kit.found = main_colors(&self.doc.flat.last().map_or(&self.doc.flat[0], |f| f).2);
                self.open_sheet(Sheet::Palettes);
            }
            Act::Palette(k) => {
                self.kit.palette = (k as usize).min(PICTURE);
                self.open_sheet(Sheet::None);
                self.kit_keep(host);
            }
            Act::KeepColor => {
                let c = self.color();
                self.kit.mine.retain(|m| *m != c);
                self.kit.mine.insert(0, c);
                self.kit.mine.truncate(11);
                self.kit_keep(host);
            }
            _ => {}
        }
    }

    /// A finger on one of the brush's sliders, `t` along it.
    pub(super) fn brush_set(&mut self, k: usize, t: f32) {
        self.kit.brushes[self.brush].0[k % SETS] = (t.clamp(0.0, 1.0) * 100.0 + 0.5) as u8;
    }

    /// It let go.
    pub(super) fn brush_kept(&mut self, host: &mut dyn Host) {
        self.kit_keep(host);
    }

    /// The palette's name and colours in the colour card `r`.
    pub(super) fn draw_palette(&mut self, c: &mut Canvas, r: Rect) {
        let name = Kit::name(self.kit.palette);
        let w = c.text_width(name, 24, false) + 28;
        let b = Rect::new(r.x + r.w - w - 10, r.y + 6, w, 40);
        c.round(b, 12, if self.held(Act::Palettes) { ROW_ON } else { BTN });
        c.label(b, name, 24, false, TEXT);
        self.hits.push((b.grow(4), Act::Palettes));
        let hex = format!("{:06X}", self.color());
        if r.x + 116 + c.text_width(&hex, 24, false) < b.x {
            c.text(r.x + 108, r.y + 14, &hex, 24, false, DIM);
        }
        let cols = self.kit.colors().to_vec();
        let at = |k: usize| Rect::new(r.x + 228 + (k as i32 % 3) * 52, r.y + 54 + (k as i32 / 3) * 50, 42, 42);
        for (k, &col) in cols.iter().enumerate() {
            let b = at(k);
            if col == self.color() {
                c.round(b.grow(3), 14, mark());
                c.round(b.grow(1), 12, CARD);
            }
            c.round_own(b, 11, col);
            self.hits.push((b.grow(4), Act::Swatch(k as u8)));
        }
        if self.kit.palette == MINE {
            let b = at(cols.len());
            c.round(b, 11, if self.held(Act::KeepColor) { ROW_ON } else { BTN });
            c.icon(Icon::Plus, b.x + 21, b.y + 21, 26, TEXT);
            self.hits.push((b.grow(4), Act::KeepColor));
        }
    }

    /// The brushes card at `top`, `room` pixels to the panel's end. Gives its height.
    pub(super) fn draw_brushes(&mut self, c: &mut Canvas, top: Rect, whole: bool) -> i32 {
        let all = ROW * Brush::READY.len() as i32;
        let room = if whole { (top.h - LAYERS).max(ROW * 7 / 2 + HEAD) } else { top.h };
        let b = Rect::new(top.x, top.y, top.w, room.min(all + HEAD + 6));
        c.round(b, 18, CARD);
        c.text(b.x + 18, b.y + 14, "Brushes", 24, true, TEXT);
        let e = Rect::new(b.x + b.w - 86, b.y + 6, 76, 40);
        c.round(e, 12, if self.held(Act::BrushEdit) { ROW_ON } else { BTN });
        c.label(e, "Edit", 24, false, TEXT);
        self.hits.push((e.grow(4), Act::BrushEdit));
        let list = Rect::new(b.x + 10, b.y + HEAD, b.w - 20, b.h - HEAD - 6);
        self.kit.scroll = self.kit.scroll.clamp(0, (all - list.h).max(0));
        self.hits.push((list, Act::Brushes));
        c.limit = list.area();
        for (k, (name, _)) in Brush::READY.iter().enumerate() {
            let q = Rect::new(list.x, list.y + k as i32 * ROW - self.kit.scroll, list.w, ROW - 2);
            let on = q.area().and(list.area());
            if on.empty() {
                continue;
            }
            if k == self.brush && self.tool == Tool::Brush {
                c.round(q, 12, ROW_ON);
            } else if self.held(Act::Brush(k as u8)) {
                c.round(q, 12, BTN);
            }
            c.text(q.x + 14, q.y + 13, name, 24, false, TEXT);
            let (look, kind) = (&mut self.kit.looks[k], self.kit.brushes[k]);
            let r = Rect::new(q.x + q.w - 200, q.y + 4, 186, 42);
            if look.0 != kind {
                *look = (kind, crate::brush::sample(kind, r.h as f32 * 0.3, r.w as usize, r.h as usize));
            }
            show(c, r, &look.1);
            self.hits.push((Rect::new(on.x0, on.y0, on.x1 - on.x0, on.y1 - on.y0), Act::Brush(k as u8)));
        }
        if all > list.h {
            let bh = (list.h * list.h / all).max(30);
            c.round(Rect::new(list.x + list.w - 4, list.y + self.kit.scroll * (list.h - bh) / (all - list.h), 4, bh), 2, OFF);
        }
        c.limit = EVERYWHERE;
        b.h
    }

    /// The brush's settings.
    pub(super) fn draw_brush_sheet(&mut self, c: &mut Canvas) {
        let r = centre(self.w as i32, self.h as i32, 900, 660);
        self.sheet_head(c, r, Brush::READY[self.brush].0);
        let kind = self.kit.brushes[self.brush];
        let p = Rect::new(r.x + 24, r.y + 80, r.w - 48, (r.h - 530).clamp(40, 130));
        c.round(p, 14, SIDE_BG);
        let q = Rect::new(p.x + 20, p.y + 4, p.w - 40, p.h - 8);
        if self.kit.big.0 != kind || self.kit.big.1.len() != (q.w * q.h) as usize {
            self.kit.big = (kind, crate::brush::sample(kind, q.h as f32 * 0.34, q.w as usize, q.h as usize));
        }
        show(c, q, &self.kit.big.1);
        let w = (r.w - 72) / 2;
        for (k, (name, set)) in Set::ALL.into_iter().enumerate() {
            let q = Rect::new(r.x + 24 + (k as i32 / 5) * (w + 24), p.y + p.h + 14 + (k as i32 % 5) * 70, w, 66);
            c.text(q.x + 6, q.y, name, 24, false, TEXT);
            let v = kind.0[set as usize];
            let t = format!("{v}");
            c.text(q.x + q.w - 6 - c.text_width(&t, 24, false), q.y, &t, 24, false, DIM);
            let bar = Rect::new(q.x - 10, q.y + 24, q.w + 20, 42);
            let (x0, x1, y) = (bar.x + 16, bar.x + bar.w - 16, bar.y + 18);
            let x = x0 + (x1 - x0) * v as i32 / 100;
            c.round(Rect::new(x0, y - 4, x1 - x0, 8), 4, TRACK);
            c.round(Rect::new(x0, y - 4, x - x0, 8), 4, BLUE);
            c.disc(x as f32, y as f32, 14.0, 0xFFFFFF);
            self.hits.push((bar, Act::BrushSet(set as u8)));
        }
        let y = r.y + r.h - 74;
        let w = (r.w - 60) / 2;
        self.button(c, Rect::new(r.x + 24, y, w, 54), "Reset this brush", Act::BrushReset, BTN);
        self.button(c, Rect::new(r.x + 36 + w, y, w, 54), "Done", Act::Close, BLUE);
    }

    pub(super) fn draw_palette_sheet(&mut self, c: &mut Canvas) {
        let r = centre(self.w as i32, self.h as i32, 760, 92 + 68 * (PICTURE as i32 + 1));
        self.sheet_head(c, r, "Colour palette");
        for k in 0..=PICTURE {
            let a = Act::Palette(k as u8);
            let q = Rect::new(r.x + 16, r.y + 78 + k as i32 * 68, r.w - 32, 62);
            c.round(q, 14, if self.held(a) || self.kit.palette == k { ROW_ON } else { BTN });
            c.text(q.x + 18, q.y + 19, Kit::name(k), 24, false, TEXT);
            let cols = match k {
                MINE => &self.kit.mine[..],
                PICTURE => &self.kit.found[..],
                k => &PALETTES[k].1[..],
            };
            let x = q.x + 200;
            if cols.is_empty() {
                c.text_fit(x, q.y + 19, "Keep the colour in use with +", 24, false, DIM, q.w - 210);
            }
            let step = (q.w - 214) / 12;
            for (i, &col) in cols.iter().enumerate() {
                c.round_own(Rect::new(x + i as i32 * step, q.y + 13, step - 6, 36), 9, col);
            }
            self.hits.push((q, a));
        }
    }
}

/// A brush's line in light paint.
fn show(c: &mut Canvas, r: Rect, v: &[u8]) {
    c.shade(r, crate::look::pen(TEXT, 0xFFFFFF), |x, y| v.get((y as i32 - r.y) as usize * r.w as usize + (x as i32 - r.x) as usize).map_or(0.0, |&v| v as f32 / 255.0));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_are_kept() {
        let mut k = Kit { palette: MINE, mine: Vec::from([0xFF0000, 0x00_1234]), ..Kit::default() };
        k.brushes[3].0[1] = 7;
        let mut n = Kit::default();
        n.read(&k.to_file());
        assert_eq!((n.brushes, n.palette, n.mine), (k.brushes, MINE, k.mine));
        // Nonsense changes nothing.
        let mut n = Kit::default();
        n.read("brush 99 1 2\nbrush 1 3\nbrush 2 1 1 1 1 1 1 1 1 1 200\npalette 40\nmine zz\n\nwhat");
        assert_eq!((n.brushes, n.palette, n.mine.len()), (Kit::default().brushes, 0, 0));
    }

    #[test]
    fn the_pictures_colors() {
        let px: Vec<u32> = (0..10_000).map(|i| if i % 10 < 6 { 0xFF2060A0 } else if i % 10 < 9 { 0xFFE0E0D0 } else { 0xFFC03020 }).collect();
        assert_eq!(main_colors(&px), [0x2060A0, 0xC03020, 0xE0E0D0]);
    }
}
