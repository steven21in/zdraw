//! The Open window: places on the left, a path with Back, Forward and Up, the pictures
//! as tiles or as a list, and what is chosen at the bottom, much like Windows' own.

use super::*;
use crate::field::{Edit, Field, To};
use alloc::vec;

/// A row of a list from the desktop (src/drawopen.rs).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Is {
    Folder,
    Drive,
    Picture,
    /// A picture Draw opened or saved lately.
    Recent,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Entry {
    pub is: Is,
    pub name: String,
    pub size: u64,
    /// "22 Dec 2026, 14:05", or what kind of drive.
    pub when: String,
    /// Address: a folder's own, or the folder a picture is in. "" is Recent, else
    /// "2|Pictures/Holiday" (drive 2).
    pub to: String,
}

impl Entry {
    /// From the desktop's line: kind, size, date, name, address, tabs between.
    pub fn from_line(l: &str) -> Option<Entry> {
        let mut p = l.splitn(5, '\t');
        let is = match p.next()? {
            "folder" => Is::Folder,
            "drive" => Is::Drive,
            "recent" => Is::Recent,
            _ => Is::Picture,
        };
        let size = p.next()?.parse().ok()?;
        Some(Entry { is, size, when: String::from(p.next()?), name: String::from(p.next()?), to: String::from(p.next()?) })
    }

    fn opens(&self) -> bool {
        matches!(self.is, Is::Folder | Is::Drive)
    }

    fn size_text(&self) -> String {
        if self.size >= 1 << 20 { format!("{}.{} MB", self.size >> 20, (self.size >> 10 & 1023) * 10 / 1024) } else { format!("{} KB", self.size.div_ceil(1024)) }
    }

    /// The name of the folder it is in.
    fn folder(&self) -> &str {
        match self.to.split_once('|') {
            Some((_, p)) if !p.is_empty() => p.rsplit('/').next().unwrap_or(p),
            _ => "Top folder",
        }
    }
}

/// A small picture of a file, fitted into a tile; empty if it can't be read.
struct Thumb {
    of: Entry,
    w: usize,
    h: usize,
    px: Vec<u32>,
}

/// Largest file a small picture is made of, and how many are kept.
const THUMB_FILE: u64 = 40 << 20;
const THUMBS: usize = 240;
const TILE_W: i32 = 196;
const PIC_H: i32 = 128;
const TILE_H: i32 = PIC_H + 50;
const ROW_H: i32 = 68;
/// The bars above and below the pictures, and the places' width.
const HEAD: i32 = 140;
const FOOT: i32 = 80;
const PLACES: i32 = 236;
/// Behind the path and other text.
const WELL: u32 = 0x14161E;

#[derive(Default)]
pub(super) struct Browse {
    places: Vec<Entry>,
    at: String,
    rows: Vec<Entry>,
    back: Vec<String>,
    forward: Vec<String>,
    chosen: Option<usize>,
    /// What was typed to search for.
    find: Field,
    /// Its caret on the screen: x, top, height.
    caret: (i32, i32, i32),
    as_list: bool,
    scroll: i32,
    pub(super) scroll0: i32,
    problem: Option<String>,
    thumbs: Vec<Thumb>,
    /// The next picture on screen that has no small picture yet.
    next: Option<usize>,
    /// When a finger or key was last there: small pictures wait for a quiet moment.
    busy: u64,
}

#[cfg(test)]
impl Browse {
    pub(super) fn find(&self) -> &str {
        &self.find
    }
}

impl App {
    pub(super) fn open_window(&mut self, host: &mut dyn Host) {
        self.browse.places = host.list("places").unwrap_or_default();
        (self.browse.back, self.browse.forward) = (Vec::new(), Vec::new());
        self.browse_to(host, String::new());
        self.open_sheet(Sheet::Open);
    }

    fn browse_to(&mut self, host: &mut dyn Host, to: String) {
        let r = host.list(&to);
        let b = &mut self.browse;
        (b.rows, b.problem) = match r {
            Ok(rows) => (rows, None),
            Err(e) => (Vec::new(), Some(e)),
        };
        (b.at, b.chosen, b.scroll, b.next) = (to, None, 0, None);
        b.find.clear();
        self.stale_all = true;
    }

    /// Go there, and Back leads here again.
    fn browse_go(&mut self, host: &mut dyn Host, to: String) {
        if to != self.browse.at {
            let here = self.browse.at.clone();
            self.browse.back.push(here);
            self.browse.forward.clear();
        }
        self.browse_to(host, to);
    }

    /// The path in pieces, each with its address: the drive, then its folders.
    fn crumbs(&self) -> Vec<(String, String)> {
        let b = &self.browse;
        let Some((drive, path)) = b.at.split_once('|') else { return vec![(String::from("Recent"), String::new())] };
        let top = format!("{drive}|");
        let name = b.places.iter().find(|p| p.is == Is::Drive && p.to == top).map_or("Drive", |p| &p.name);
        let mut out = vec![(String::from(name), top.clone())];
        for part in path.split('/').filter(|p| !p.is_empty()) {
            let before = &out[out.len() - 1].1;
            let to = if *before == top { format!("{top}{part}") } else { format!("{before}/{part}") };
            out.push((String::from(part), to));
        }
        out
    }

    pub(super) fn browse_act(&mut self, host: &mut dyn Host, a: Act) {
        match a {
            Act::Row(k) => {
                let Some(e) = self.browse.rows.get(k as usize) else { return };
                if e.opens() {
                    let to = e.to.clone();
                    self.browse_go(host, to);
                } else if self.browse.chosen == Some(k as usize) {
                    self.open_row(host, k);
                } else {
                    self.browse.chosen = Some(k as usize);
                }
            }
            Act::OpenChosen => {
                if let Some(k) = self.browse.chosen {
                    self.open_row(host, k as u16);
                }
            }
            Act::Recent => self.browse_go(host, String::new()),
            Act::Place(k) | Act::Drive(k) => {
                let drive = matches!(a, Act::Drive(_));
                if let Some(to) = self.browse.places.iter().filter(|p| (p.is == Is::Drive) == drive).nth(k as usize).map(|p| p.to.clone()) {
                    self.browse_go(host, to);
                }
            }
            Act::Crumb(k) => {
                if let Some((_, to)) = self.crumbs().get(k as usize).cloned() {
                    self.browse_go(host, to);
                }
            }
            Act::Back => {
                if let Some(to) = self.browse.back.pop() {
                    let here = self.browse.at.clone();
                    self.browse.forward.push(here);
                    self.browse_to(host, to);
                }
            }
            Act::Forward => {
                if let Some(to) = self.browse.forward.pop() {
                    let here = self.browse.at.clone();
                    self.browse.back.push(here);
                    self.browse_to(host, to);
                }
            }
            Act::FolderUp => {
                let c = self.crumbs();
                if c.len() > 1 {
                    let to = c[c.len() - 2].1.clone();
                    self.browse_go(host, to);
                }
            }
            Act::AsList(on) => {
                self.browse.as_list = on;
                self.browse.scroll = 0;
            }
            Act::Find => self.browse.find.clear(),
            _ => {}
        }
        self.browse.busy = host.now();
        self.stale_all = true;
    }

    /// Open the file in row `k`, or add its pages to the open PDF.
    fn open_row(&mut self, host: &mut dyn Host, k: u16) {
        if self.pdf.as_ref().is_some_and(|p| p.adding) {
            self.sheet = Sheet::None;
            self.go(host, After::Add(k));
        } else {
            self.go_or_ask(host, After::Open(k));
        }
    }

    /// Typing searches; Return opens what is chosen, or the only one found.
    pub(super) fn browse_key(&mut self, host: &mut dyn Host, c: char) {
        let b = &mut self.browse;
        b.busy = host.now();
        match c {
            '\r' => {
                if b.chosen.is_none() {
                    let mut found = (0..b.rows.len()).filter(|&k| found(&b.rows[k], &b.find));
                    b.chosen = found.next().filter(|_| found.next().is_none());
                }
                if let Some(k) = b.chosen {
                    let folder = b.rows[k].opens();
                    self.browse_act(host, if folder { Act::Row(k as u16) } else { Act::OpenChosen });
                }
                return;
            }
            '\u{1b}' if b.find.is_empty() => return self.act(host, Act::Close),
            '\u{1b}' => b.find.clear(),
            '\u{8}' | '\u{7f}' => {
                b.find.back();
            }
            '\u{2190}' => return self.browse_edit(host, Edit::Go(To::Left, false)),
            '\u{2192}' => return self.browse_edit(host, Edit::Go(To::Right, false)),
            c if c >= ' ' && !('\u{2190}'..='\u{2193}').contains(&c) => b.find.insert(c),
            _ => return,
        }
        (b.scroll, b.chosen) = (0, None);
        self.stale_all = true;
    }

    pub(super) fn browse_spot(&self) -> String {
        self.browse.find.spot(self.browse.caret, false, false)
    }

    /// A key that moves, selects, copies... in the search box.
    pub(super) fn browse_edit(&mut self, host: &mut dyn Host, e: Edit) {
        let b = &mut self.browse;
        b.busy = host.now();
        let was = String::from(&*b.find);
        b.find.edit(e, &mut Board(host));
        if *b.find != *was {
            (b.scroll, b.chosen) = (0, None);
        }
        self.stale_all = true;
    }

    pub(super) fn browse_scroll(&mut self, to: i32, now: u64) {
        (self.browse.scroll, self.browse.busy) = (to, now);
        self.stale_all = true;
    }

    pub(super) fn browse_scrolled(&self) -> i32 {
        self.browse.scroll
    }

    /// Picture `k`: its name, and whether it is in the folder Draw saves in.
    pub(super) fn browse_file(&self, k: usize) -> Option<(String, bool)> {
        let e = self.browse.rows.get(k).filter(|e| !e.opens())?;
        let folder = if pdf_name(&e.name) { PDFS_IN } else { SAVED_IN };
        let ours = self.browse.places.iter().any(|p| p.is == Is::Folder && p.name == folder && p.to == e.to);
        Some((e.name.clone(), ours))
    }

    /// How long until the next small picture may be made.
    pub(super) fn browse_wait(&self, now: u64) -> Option<u32> {
        (self.sheet == Sheet::Open && self.browse.next.is_some() && self.fingers.is_empty()).then(|| (self.browse.busy + 250).saturating_sub(now) as u32)
    }

    /// Nothing else to do: make a small picture.
    pub(super) fn browse_idle(&mut self, host: &mut dyn Host) {
        if self.browse_wait(host.now()) != Some(0) {
            return;
        }
        let Some(k) = self.browse.next.take() else { return };
        let Some(e) = self.browse.rows.get(k).cloned() else { return };
        let small = |d: Vec<u8>| -> Option<(usize, usize, Vec<u32>)> {
            let p = crate::pdf::small(&d, TILE_W as usize - 16, PIC_H as usize).or_else(|| psd::small(&d)).or_else(|| ora::small(&d)).or_else(|| file::read(&d).ok())?;
            let f = ((TILE_W - 16) as f32 / p.w as f32).min(PIC_H as f32 / p.h as f32).min(1.0);
            let (w, h) = (((p.w as f32 * f) as usize).max(1), ((p.h as f32 * f) as usize).max(1));
            Some((w, h, view::shrink(&p.px, p.w, p.h, w, h)))
        };
        // (Photoshop's keep theirs near the start.)
        let n = e.name.to_ascii_lowercase();
        let data = if n.ends_with(".psd") || n.ends_with(".psb") {
            host.start(k, 1 << 20).ok()
        } else if e.size <= THUMB_FILE {
            host.read(k).ok()
        } else {
            None
        };
        let (w, h, px) = data.and_then(small).unwrap_or_default();
        if self.browse.thumbs.len() >= THUMBS {
            self.browse.thumbs.remove(0);
        }
        self.browse.thumbs.push(Thumb { of: thumb_key(&e), w, h, px });
        self.stale_all = true;
    }

    pub(super) fn browse_report(&self) -> String {
        let b = &self.browse;
        let name = b.chosen.and_then(|k| b.rows.get(k)).map_or("-", |e| &e.name);
        format!("folder {}\nchosen {name}\nfiles {}\n", self.crumbs().iter().map(|c| c.0.as_str()).collect::<Vec<_>>().join("/"), b.rows.iter().filter(|e| found(e, &b.find)).count())
    }

    pub(super) fn draw_open(&mut self, c: &mut Canvas) {
        let r = centre(self.w as i32, self.h as i32, 1240, 900);
        let adding = self.pdf.as_ref().is_some_and(|p| p.adding);
        self.sheet_head(c, r, if adding { "Add pages from a file or picture" } else { "Open a picture or PDF" });
        let side = if r.w >= 800 { PLACES } else { 180 };
        self.draw_path(c, Rect::new(r.x + 16, r.y + 76, r.w - 32, 50));
        c.fill(Rect::new(r.x, r.y + HEAD - 1, r.w, 1), BTN);
        c.fill(Rect::new(r.x + side, r.y + HEAD, 1, r.h - HEAD - FOOT), BTN);
        c.fill(Rect::new(r.x, r.y + r.h - FOOT, r.w, 1), BTN);
        self.draw_places(c, Rect::new(r.x + 10, r.y + HEAD + 10, side - 20, r.h - HEAD - FOOT - 20));
        self.draw_rows(c, Rect::new(r.x + side + 12, r.y + HEAD + 4, r.w - side - 20, r.h - HEAD - FOOT - 8));
        // What is chosen, and the two ways out.
        let y = r.y + r.h - FOOT + 14;
        let b = &self.browse;
        let chosen = b.chosen.and_then(|k| b.rows.get(k)).cloned();
        let room = Rect::new(r.x + 16, y, r.w - 32 - 280, 52);
        c.round(room, 12, WELL);
        let (t, col) = match &chosen {
            Some(e) => (format!("{}   {}   {}", e.name, e.size_text(), e.when), TEXT),
            None => (String::from("Choose a file"), DIM),
        };
        c.text_fit(room.x + 18, room.y + 14, &t, 24, false, col, room.w - 36);
        self.button(c, Rect::new(r.x + r.w - 280, y, 126, 52), if adding { "Add" } else { "Open" }, Act::OpenChosen, if chosen.is_some() { BLUE } else { BTN });
        self.button(c, Rect::new(r.x + r.w - 142, y, 126, 52), "Cancel", Act::Close, BTN);
    }

    fn draw_path(&mut self, c: &mut Canvas, r: Rect) {
        let crumbs = self.crumbs();
        let usable = [!self.browse.back.is_empty(), !self.browse.forward.is_empty(), crumbs.len() > 1];
        for (k, (i, a)) in [(Icon::Back, Act::Back), (Icon::Forward, Act::Forward), (Icon::Up, Act::FolderUp)].into_iter().enumerate() {
            self.icon_button(c, Rect::new(r.x + k as i32 * 54, r.y, 50, 50), i, a, false, usable[k]);
        }
        let list = self.browse.as_list;
        self.icon_button(c, Rect::new(r.x + r.w - 106, r.y, 50, 50), Icon::Tiles, Act::AsList(false), !list, true);
        self.icon_button(c, Rect::new(r.x + r.w - 52, r.y, 50, 50), Icon::List, Act::AsList(true), list, true);
        let find = Rect::new(r.x + r.w - 116 - if r.w > 1000 { 270 } else { 220 }, r.y, if r.w > 1000 { 260 } else { 210 }, 50);
        c.round(find, 12, WELL);
        c.icon(Icon::Search, find.x + 26, find.y + 25, 26, DIM);
        let typed = self.browse.find.clone();
        let (x, y) = (find.x + 48, find.y + 13);
        self.browse.caret = (x, y - 4, 32);
        if typed.is_empty() {
            c.text_fit(x, y, "Type to search", 24, false, DIM, find.w - 60);
        } else {
            let part = typed.window((find.w - 60) as usize, |t| c.text_width(t, 24, false) as usize);
            let to = |c: &Canvas, k: usize| x + c.text_width(&typed[part.start..k.clamp(part.start, part.end)], 24, false);
            let (a, b, at) = (to(c, typed.selected().start), to(c, typed.selected().end), to(c, typed.at()));
            c.fill(Rect::new(a, y - 4, b - a, 32), 0x2A5CB8);
            c.text(x, y, &typed[part], 24, false, TEXT);
            c.fill(Rect::new(at, y - 4, 2, 32), BLUE);
            self.browse.caret.0 = at;
        }
        self.hits.push((find, Act::Find));
        // The path; its first pieces give way when it is long.
        let path = Rect::new(r.x + 170, r.y, find.x - r.x - 180, 50);
        c.round(path, 12, WELL);
        let wide = |c: &Canvas, t: &str| c.text_width(t, 24, false) + 34;
        let mut from = 0;
        while from + 1 < crumbs.len() && crumbs[from..].iter().map(|p| wide(c, &p.0)).sum::<i32>() > path.w - 16 {
            from += 1;
        }
        let mut x = path.x + 14;
        for (k, (name, _)) in crumbs.iter().enumerate().skip(from) {
            if k > from {
                c.icon(Icon::Next, x - 12, path.y + 25, 20, DIM);
            }
            let w = wide(c, name).min(path.x + path.w - x);
            let q = Rect::new(x - 4, path.y + 5, w - 14, 40);
            if self.held(Act::Crumb(k as u8)) {
                c.round(q, 10, BTN);
            }
            c.text_fit(x + 4, path.y + 13, name, 24, false, if k + 1 == crumbs.len() { TEXT } else { DIM }, w - 24);
            self.hits.push((q, Act::Crumb(k as u8)));
            x += w;
        }
    }

    fn draw_places(&mut self, c: &mut Canvas, r: Rect) {
        let mut rows = vec![(Icon::Clock, String::from("Recent"), String::new(), Act::Recent)];
        for (k, p) in self.browse.places.iter().enumerate() {
            let i = match (p.is, p.name.as_str()) {
                (Is::Drive, _) => Icon::Drive,
                (_, SAVED_IN) => Icon::Picture,
                _ => Icon::Folder,
            };
            let folders = self.browse.places.iter().filter(|p| p.is != Is::Drive).count();
            rows.push((i, p.name.clone(), p.to.clone(), if p.is == Is::Drive { Act::Drive((k - folders) as u8) } else { Act::Place(k as u8) }));
        }
        let mut y = r.y;
        let mut drives = false;
        for (i, name, to, a) in rows {
            if !drives && matches!(i, Icon::Drive) {
                drives = true;
                c.fill(Rect::new(r.x + 8, y + 7, r.w - 16, 1), BTN);
                y += 15;
            }
            if y + 52 > r.y + r.h {
                break;
            }
            let q = Rect::new(r.x, y, r.w, 50);
            let on = self.browse.at == to;
            if on || self.held(a) {
                c.round(q, 12, if on { ROW_ON } else { BTN });
            }
            c.icon(i, q.x + 28, q.y + 25, 28, if on { TEXT } else { 0x9CC4F5 });
            c.text_fit(q.x + 52, q.y + 13, &name, 24, false, TEXT, q.w - 60);
            self.hits.push((q, a));
            y += 54;
        }
    }

    fn draw_rows(&mut self, c: &mut Canvas, r: Rect) {
        let b = &self.browse;
        let show: Vec<usize> = (0..b.rows.len()).filter(|&k| found(&b.rows[k], &b.find)).collect();
        if show.is_empty() {
            let t = match &b.problem {
                Some(e) => e.as_str(),
                None if !b.find.is_empty() => "Nothing here has that name.",
                None if b.at.is_empty() => "Files you open or save show up here.",
                None => "There are no pictures or PDFs in this folder.",
            };
            c.label(Rect::new(r.x, r.y + r.h / 2 - 30, r.w, 30), t, 24, false, DIM);
            self.browse.next = None;
            return;
        }
        // Where everything goes, headings first: from the top of the list, unscrolled.
        let cols = if b.as_list { 1 } else { ((r.w - 12) / TILE_W).max(1) };
        let (cw, ch) = ((r.w - 14) / cols, if b.as_list { ROW_H } else { TILE_H });
        let mut heads: Vec<(i32, &str)> = Vec::new();
        let mut spots: Vec<(usize, Rect)> = Vec::new();
        let (mut y, mut col, mut last) = (4, 0, None);
        for &k in &show {
            let recent = b.rows[k].is == Is::Recent;
            if b.at.is_empty() && last != Some(recent) {
                if col > 0 {
                    (y, col) = (y + ch, 0);
                }
                heads.push((y, if recent { "Opened lately" } else { "Newest" }));
                y += 44;
                last = Some(recent);
            }
            spots.push((k, Rect::new(col * cw, y, cw, ch)));
            col += 1;
            if col == cols {
                (y, col) = (y + ch, 0);
            }
        }
        let all = y + if col > 0 { ch } else { 0 } + 4;
        self.browse.scroll = self.browse.scroll.clamp(0, (all - r.h).max(0));
        let scroll = self.browse.scroll;
        self.hits.push((r, Act::List));
        c.limit = r.area();
        for (y, t) in heads {
            c.text(r.x + 8, r.y + y + 12 - scroll, t, 24, true, DIM);
        }
        let mut next = None;
        for (k, s) in spots {
            let q = Rect::new(r.x + s.x, r.y + s.y - scroll, s.w - 6, s.h - 6);
            if q.y + q.h <= r.y || q.y >= r.y + r.h {
                continue;
            }
            let e = &self.browse.rows[k];
            let held = self.fingers.iter().any(|f| f.act == Some(Act::Row(k as u16)) && !f.moved);
            if self.browse.chosen == Some(k) || held {
                c.round(q, 12, if held { BTN } else { ROW_ON });
            }
            let pic = if self.browse.as_list { Rect::new(q.x + 8, q.y + 5, 76, q.h - 10) } else { Rect::new(q.x + 5, q.y + 5, q.w - 10, PIC_H) };
            if e.opens() {
                c.icon(Icon::Folder, pic.x + pic.w / 2, pic.y + pic.h / 2, if self.browse.as_list { 40 } else { 88 }, 0xF2C14E);
            } else {
                match self.browse.thumbs.iter().find(|t| t.of == thumb_key(e)) {
                    Some(t) if t.w > 0 => small_picture(c, pic, t),
                    t => {
                        if t.is_none() && next.is_none() {
                            next = Some(k);
                        }
                        c.icon(if pdf_name(&e.name) { Icon::Page } else { Icon::Picture }, pic.x + pic.w / 2, pic.y + pic.h / 2, if self.browse.as_list { 34 } else { 56 }, OFF);
                    }
                }
            }
            if self.browse.as_list {
                let x = q.x + 98;
                let size = if e.opens() { String::new() } else { e.size_text() };
                let end = q.x + q.w - 16 - c.text_width(&size, 24, false);
                c.text(end, q.y + 19, &size, 24, false, DIM);
                let under = if e.opens() || !self.browse.at.is_empty() { e.when.clone() } else { format!("{}   {}", e.folder(), e.when) };
                c.text_fit(x, q.y + 5, &e.name, 24, false, TEXT, end - x - 20);
                c.text_fit(x, q.y + 32, &under, 24, false, DIM, end - x - 20);
            } else {
                let w = c.text_width(&e.name, 24, false).min(q.w - 12);
                c.text_fit(q.x + (q.w - w) / 2, q.y + PIC_H + 12, &e.name, 24, false, TEXT, w + 2);
            }
            // Only the part inside the list can be touched.
            let a = q.area().and(r.area());
            self.hits.push((Rect::new(a.x0, a.y0, a.x1 - a.x0, a.y1 - a.y0), Act::Row(k as u16)));
        }
        if all > r.h {
            let bh = (r.h * r.h / all).max(40);
            c.round(Rect::new(r.x + r.w - 6, r.y + scroll * (r.h - bh) / (all - r.h), 6, bh), 3, OFF);
        }
        c.limit = EVERYWHERE;
        self.browse.next = next;
    }
}

fn pdf_name(n: &str) -> bool {
    n.to_ascii_lowercase().ends_with(".pdf")
}

fn found(e: &Entry, find: &str) -> bool {
    find.is_empty() || e.name.to_lowercase().contains(&find.trim().to_lowercase())
}

/// The same file wherever it is listed.
fn thumb_key(e: &Entry) -> Entry {
    Entry { is: Is::Picture, ..e.clone() }
}

fn small_picture(c: &mut Canvas, r: Rect, t: &Thumb) {
    // (In a list it is shown at half its size or so.)
    let f = (r.w as f32 / t.w as f32).min(r.h as f32 / t.h as f32).min(1.0);
    let (w, h) = (((t.w as f32 * f) as i32).max(1), ((t.h as f32 * f) as i32).max(1));
    let (x0, y0) = (r.x + (r.w - w) / 2, r.y + (r.h - h) / 2);
    let shown = if w as usize == t.w { None } else { Some(view::shrink(&t.px, t.w, t.h, w as usize, h as usize)) };
    let px = shown.as_ref().unwrap_or(&t.px);
    let a = Rect::new(x0, y0, w, h).area().and(c.limit).and(Area::new(0, 0, c.w as i32, (c.px.len() / c.w) as i32));
    for y in a.y0..a.y1 {
        for x in a.x0..a.x1 {
            let p = px[((y - y0) * w + x - x0) as usize];
            c.px[y as usize * c.w + x as usize] = mix(0xFFFFFF, p & 0xFF_FFFF, p >> 24);
        }
    }
}
