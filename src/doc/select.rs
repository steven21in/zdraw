//! Selecting: a part of the picture that painting, erasing, new layers and adjustments
//! keep to. How much of each pixel is selected is one byte, for the whole picture.

use super::*;

/// How a new shape joins what is selected.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Join {
    New,
    Add,
    Subtract,
}

/// Softest edge (pixels).
pub const FEATHER: u8 = 100;

/// How much of each pixel in an area a shape covers.
pub struct Patch {
    a: Area,
    px: Vec<u8>,
}

#[derive(Clone)]
pub struct Selection {
    /// Which one it is: layers remember the selection their mask was made from.
    pub id: u32,
    w: usize,
    /// As it was drawn, and with its soft edge.
    hard: Vec<u8>,
    soft: Option<Vec<u8>>,
    pub feather: u8,
    /// Nothing outside is selected.
    pub bounds: Area,
}

impl Selection {
    /// How much each pixel is selected, row by row.
    pub fn px(&self) -> &[u8] {
        self.soft.as_ref().unwrap_or(&self.hard)
    }

    /// Selected at least half (nothing is outside the picture).
    pub fn has(&self, x: i32, y: i32) -> bool {
        x >= self.bounds.x0 && x < self.bounds.x1 && y >= self.bounds.y0 && y < self.bounds.y1 && self.px()[y as usize * self.w + x as usize] >= 128
    }

    pub(super) fn bytes(&self) -> usize {
        self.hard.len() + self.soft.as_ref().map_or(0, Vec::len)
    }

    /// The edge as soft as `feather` says. False: nothing is selected.
    fn finish(&mut self) -> bool {
        let (w, h) = (self.w, self.hard.len() / self.w);
        self.soft = None;
        self.bounds = within(&self.hard, w);
        if self.bounds.empty() {
            return false;
        }
        if self.feather > 0 {
            let r = self.feather as i32;
            let b = self.bounds;
            let a = Area::new(b.x0 - 3 * r, b.y0 - 3 * r, b.x1 + 3 * r, b.y1 + 3 * r).and(Area::new(0, 0, w as i32, h as i32));
            let (aw, ah) = ((a.x1 - a.x0) as usize, (a.y1 - a.y0) as usize);
            let mut part = Vec::with_capacity(aw * ah);
            for y in a.y0 as usize..a.y1 as usize {
                part.extend_from_slice(&self.hard[y * w + a.x0 as usize..][..aw]);
            }
            for _ in 0..3 {
                part = smear(&part, aw, ah, r as usize);
            }
            let mut soft = vec![0u8; w * h];
            for (y, row) in part.chunks_exact(aw).enumerate() {
                soft[(a.y0 as usize + y) * w + a.x0 as usize..][..aw].copy_from_slice(row);
            }
            self.bounds = a;
            self.soft = Some(soft);
        }
        true
    }
}

/// The box around everything that isn't 0.
fn within(px: &[u8], w: usize) -> Area {
    let mut a = Area::EMPTY;
    for (y, row) in px.chunks_exact(w).enumerate() {
        if let Some(x0) = row.iter().position(|&v| v != 0) {
            let x1 = row.iter().rposition(|&v| v != 0).unwrap_or(x0) + 1;
            a = a.or(Area::new(x0 as i32, y as i32, x1 as i32, y as i32 + 1));
        }
    }
    a
}

/// Each value the average of those up to `r` away, across and down; past the edge the
/// last one counts again.
fn smear(px: &[u8], w: usize, h: usize, r: usize) -> Vec<u8> {
    let n = (2 * r + 1) as u32;
    let mut mid = vec![0u8; w * h];
    for (row, out) in px.chunks_exact(w).zip(mid.chunks_exact_mut(w)) {
        let mut sum: u32 = (0..=2 * r).map(|i| row[i.saturating_sub(r).min(w - 1)] as u32).sum();
        for x in 0..w {
            out[x] = ((sum + n / 2) / n) as u8;
            sum = sum + row[(x + r + 1).min(w - 1)] as u32 - row[x.saturating_sub(r)] as u32;
        }
    }
    let row = |y: usize| &mid[y.min(h - 1) * w..][..w];
    let mut sums = vec![0u32; w];
    for i in 0..=2 * r {
        sums.iter_mut().zip(row(i.saturating_sub(r))).for_each(|(s, &v)| *s += v as u32);
    }
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        out.extend(sums.iter().map(|&s| ((s + n / 2) / n) as u8));
        for ((s, &a), &b) in sums.iter_mut().zip(row(y + r + 1)).zip(row(y.saturating_sub(r))) {
            *s = *s + a as u32 - b as u32;
        }
    }
    out
}

impl Patch {
    /// The box between two points, in whole pixels, or the ellipse in it.
    pub fn shape(p: (f32, f32), q: (f32, f32), ellipse: bool) -> Patch {
        let f = |v: f32| libm::roundf(v) as i32;
        let a = Area::new(f(p.0.min(q.0)), f(p.1.min(q.1)), f(p.0.max(q.0)), f(p.1.max(q.1)));
        if a.empty() {
            return Patch { a, px: Vec::new() };
        }
        let (w, h) = ((a.x1 - a.x0) as usize, (a.y1 - a.y0) as usize);
        if !ellipse {
            return Patch { a, px: vec![255; w * h] };
        }
        let (rx, ry) = (w as f32 / 2.0, h as f32 / 2.0);
        let mut px = Vec::with_capacity(w * h);
        for y in 0..h {
            // Four lines per row, each with its exact ends.
            let mut row = vec![0f32; w];
            for i in 0..4 {
                let dy = (y as f32 + (i as f32 + 0.5) / 4.0 - ry) / ry;
                let half = rx * libm::sqrtf((1.0 - dy * dy).max(0.0));
                span(&mut row, rx - half, rx + half);
            }
            px.extend(row.iter().map(|&v| (v * 63.75 + 0.5) as u8));
        }
        Patch { a, px }
    }

    /// What a line drawn round something encloses (its ends are joined).
    pub fn lasso(pts: &[(f32, f32)], all: Area) -> Patch {
        let ends = pts.iter().fold((f32::MAX, f32::MAX, f32::MIN, f32::MIN), |e, p| (e.0.min(p.0), e.1.min(p.1), e.2.max(p.0), e.3.max(p.1)));
        let a = Area::new(libm::floorf(ends.0) as i32, libm::floorf(ends.1) as i32, libm::ceilf(ends.2) as i32, libm::ceilf(ends.3) as i32).and(all);
        if pts.len() < 3 || a.empty() {
            return Patch { a: Area::EMPTY, px: Vec::new() };
        }
        let (w, h) = ((a.x1 - a.x0) as usize, (a.y1 - a.y0) as usize);
        let mut px = Vec::with_capacity(w * h);
        let mut row = vec![0f32; w];
        let mut cross: Vec<(f32, i32)> = Vec::new();
        for y in 0..h {
            row.fill(0.0);
            for i in 0..4 {
                let at = a.y0 as f32 + y as f32 + (i as f32 + 0.5) / 4.0;
                cross.clear();
                for (k, p) in pts.iter().enumerate() {
                    let q = pts[(k + 1) % pts.len()];
                    if (p.1 <= at) != (q.1 <= at) {
                        cross.push((p.0 + (q.0 - p.0) * (at - p.1) / (q.1 - p.1), if q.1 > p.1 { 1 } else { -1 }));
                    }
                }
                cross.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
                // (Where the line crosses itself it still counts as inside.)
                let mut turns = 0;
                for c in cross.windows(2) {
                    turns += c[0].1;
                    if turns != 0 {
                        span(&mut row, c[0].0 - a.x0 as f32, c[1].0 - a.x0 as f32);
                    }
                }
            }
            px.extend(row.iter().map(|&v| (v * 63.75 + 0.5).min(255.0) as u8));
        }
        Patch { a, px }
    }

    /// The whole picture.
    fn all(a: Area) -> Patch {
        Patch { a, px: vec![255; (a.x1 as usize) * a.y1 as usize] }
    }
}

/// Add a line from `x0` to `x1` to how much of each pixel of a row is covered.
fn span(row: &mut [f32], x0: f32, x1: f32) {
    let (x0, x1) = (x0.clamp(0.0, row.len() as f32), x1.clamp(0.0, row.len() as f32));
    if x1 <= x0 {
        return;
    }
    let (i, j) = (x0 as usize, (x1 as usize).min(row.len() - 1));
    if i >= j {
        row[i.min(j)] += x1 - x0;
        return;
    }
    row[i] += (i + 1) as f32 - x0;
    row[i + 1..j].iter_mut().for_each(|v| *v += 1.0);
    row[j] += x1 - j as f32;
}

/// Colours like those touched.
struct Like {
    seeds: Vec<u32>,
    most: u32,
    /// With many: yes or no for each colour, to 6 bits per channel.
    table: Vec<bool>,
}

impl Like {
    fn new(mut seeds: Vec<u32>, most: u8) -> Like {
        seeds.sort_unstable();
        seeds.dedup();
        let mut l = Like { seeds, most: most as u32, table: Vec::new() };
        if l.seeds.len() > 1 {
            l.table = (0..1u32 << 18).map(|i| l.near((i >> 12) << 18 | (i >> 6 & 63) << 10 | (i & 63) << 2 | 0x02_0202)).collect();
        }
        l
    }

    fn near(&self, p: u32) -> bool {
        self.seeds.iter().any(|&s| [16, 8, 0].into_iter().all(|k| (p >> k & 0xFF).abs_diff(s >> k & 0xFF) <= self.most))
    }

    #[inline(always)]
    fn is(&self, p: u32) -> bool {
        if self.table.is_empty() { self.near(p) } else { self.table[((p >> 18 & 63) << 12 | (p >> 10 & 63) << 6 | p >> 2 & 63) as usize] }
    }
}

impl Doc {
    /// What is selected, if anything.
    pub fn selection(&self) -> Option<&Selection> {
        self.sel.as_deref()
    }

    /// Change the selection as one undo step (which isn't a change of the picture).
    fn reselect(&mut self, s: Option<Selection>) {
        self.settle();
        if s.is_none() && self.sel.is_none() {
            return;
        }
        let was = self.dirty;
        self.run(Step::Select(s.map(Box::new)));
        self.dirty = was;
        self.picked = false;
    }

    fn fresh_id(&mut self) -> u32 {
        self.sel_id += 1;
        self.sel_id
    }

    /// Select a shape, or add it to the selection or take it away. False: nothing is
    /// selected now.
    pub fn select_shape(&mut self, p: Patch, how: Join) -> bool {
        self.settle();
        let feather = self.sel.as_ref().map_or(self.feather, |s| s.feather);
        let mut hard = match (&self.sel, how) {
            (Some(s), Join::Add | Join::Subtract) => s.hard.clone(),
            _ => vec![0u8; self.w * self.h],
        };
        if how != Join::Subtract || self.sel.is_some() {
            let a = p.a.and(self.all());
            for y in a.y0..a.y1 {
                let from = (y - p.a.y0) as usize * (p.a.x1 - p.a.x0) as usize + (a.x0 - p.a.x0) as usize;
                let to = &mut hard[y as usize * self.w + a.x0 as usize..y as usize * self.w + a.x1.max(a.x0) as usize];
                for (o, &v) in to.iter_mut().zip(&p.px[from..]) {
                    *o = if how == Join::Subtract { (*o).min(255 - v) } else { (*o).max(v) };
                }
            }
        }
        let mut s = Selection { id: self.fresh_id(), w: self.w, hard, soft: None, feather, bounds: Area::EMPTY };
        let some = s.finish();
        self.reselect(some.then_some(s));
        some
    }

    /// The parts coloured like the picture at `seeds` (each channel up to `most` away):
    /// those joined to them, or all of them.
    pub fn like(&self, seeds: &[(i32, i32)], most: u8, joined: bool) -> Patch {
        let (w, h) = (self.w, self.h);
        let px = &self.flat[0].2;
        let seeds: Vec<usize> = seeds.iter().filter(|p| p.0 >= 0 && p.1 >= 0 && (p.0 as usize) < w && (p.1 as usize) < h).map(|p| p.1 as usize * w + p.0 as usize).collect();
        let like = Like::new(seeds.iter().map(|&i| px[i] & 0xFF_FFFF).collect(), most);
        let mut on = vec![0u8; w * h];
        // Dragged over many colours, hardly anything is unlike all of them: there it also
        // stops where the picture changes at once (a sky's colours are in the hills too).
        let step = (most as u32 / 2).max(6);
        let edges = joined && like.seeds.len() > 1;
        let apart = |a: usize, b: usize| [16, 8, 0].into_iter().any(|k| (px[a] >> k & 0xFF).abs_diff(px[b] >> k & 0xFF) > step);
        let edge = |i: usize| {
            let (x, y) = (i % w, i / w);
            apart(y * w + x.saturating_sub(2), y * w + (x + 2).min(w - 1)) || apart(y.saturating_sub(2) * w + x, (y + 2).min(h - 1) * w + x)
        };
        let goes = |i: usize| like.is(px[i]) && !(edges && edge(i));
        if joined {
            // Runs across, then what they touch above and below.
            let mut todo = seeds;
            while let Some(i) = todo.pop() {
                if on[i] != 0 {
                    continue;
                }
                let (y, row) = (i / w, i / w * w);
                let (mut x0, mut x1) = (i - row, i - row + 1);
                while x0 > 0 && on[row + x0 - 1] == 0 && goes(row + x0 - 1) {
                    x0 -= 1;
                }
                while x1 < w && on[row + x1] == 0 && goes(row + x1) {
                    x1 += 1;
                }
                on[row + x0..row + x1].fill(1);
                for next in [y.checked_sub(1), (y + 1 < h).then_some(y + 1)].into_iter().flatten() {
                    let mut inside = false;
                    for j in next * w + x0..next * w + x1 {
                        let yes = on[j] == 0 && goes(j);
                        if yes && !inside {
                            todo.push(j);
                        }
                        inside = yes;
                    }
                }
            }
            // Then up to the edge itself.
            for _ in 0..if edges { 2 } else { 0 } {
                let was = on.clone();
                for i in (0..w * h).filter(|&i| was[i] == 0) {
                    let x = i % w;
                    let beside = (x > 0 && was[i - 1] != 0) || (x + 1 < w && was[i + 1] != 0) || (i >= w && was[i - w] != 0) || (i + w < w * h && was[i + w] != 0);
                    on[i] = (beside && like.is(px[i])) as u8;
                }
            }
        } else {
            on.iter_mut().zip(px).for_each(|(o, &p)| *o = like.is(p) as u8);
        }
        // Specks of noise inside come along, and the edge gets a little smooth.
        let around = |on: &[u8], y: usize| -> Vec<u8> {
            let r = |y: usize| &on[y * w..][..w];
            let (a, b, c) = (r(y.saturating_sub(1)), r(y), r((y + 1).min(h - 1)));
            let col: Vec<u8> = (0..w).map(|x| a[x] + b[x] + c[x]).collect();
            (0..w).map(|x| col[x.saturating_sub(1)] + col[x] + col[(x + 1).min(w - 1)]).collect()
        };
        for _ in 0..2 {
            let mut next = Vec::with_capacity(w * h);
            for y in 0..h {
                next.extend(around(&on, y).into_iter().zip(&on[y * w..]).map(|(n, &o)| (o != 0 || n >= 5) as u8));
            }
            on = next;
        }
        let mut out = Vec::with_capacity(w * h);
        for y in 0..h {
            out.extend(around(&on, y).into_iter().map(|n| (n as u32 * 255 / 9) as u8));
        }
        Patch { a: self.all(), px: out }
    }

    pub fn select_all(&mut self) {
        self.select_shape(Patch::all(self.all()), Join::New);
    }

    pub fn deselect(&mut self) {
        self.reselect(None);
    }

    pub fn select_rest(&mut self) {
        let Some(s) = &self.sel else { return self.select_all() };
        let mut s = (**s).clone();
        s.hard.iter_mut().for_each(|v| *v = 255 - *v);
        s.id = self.fresh_id();
        let some = s.finish();
        self.reselect(some.then_some(s));
    }

    /// How soft the edge is, now and for the next selections.
    pub fn set_feather(&mut self, n: u8) {
        self.feather = n.min(FEATHER);
        let Some(s) = self.sel.as_ref().filter(|s| s.feather != self.feather) else { return };
        let mut s = (**s).clone();
        s.feather = self.feather;
        s.id = self.fresh_id();
        s.finish();
        self.reselect(Some(s));
    }

    pub fn feather(&self) -> u8 {
        self.sel.as_ref().map_or(self.feather, |s| s.feather)
    }

    /// The selection as a layer's mask: only what is selected shows.
    pub(super) fn sel_mask(&self) -> Option<Vec<Option<MaskTile>>> {
        let s = self.sel.as_ref()?;
        let px = s.px();
        let mut m: Vec<Option<MaskTile>> = (0..self.field.n).map(|_| Some(vec![0u8; T * T].into_boxed_slice())).collect();
        for (k, r) in self.tiles_in(self.all()) {
            let (tx, ty) = self.field.corner(k);
            let Some(t) = &mut m[k] else { continue };
            let n = r.x1 as usize;
            for y in 0..r.y1 as usize {
                t[y * T..][..n].copy_from_slice(&px[(ty as usize + y) * self.w + tx as usize..][..n]);
            }
            // (Whole tiles count as whole, also where the picture ends inside them.)
            if (0..r.y1 as usize).all(|y| t[y * T..][..n].iter().all(|&v| v == 255)) {
                m[k] = None;
            }
        }
        Some(m)
    }

    /// The layer in use shows only what is selected.
    pub fn mask_from_selection(&mut self) -> Result<(), &'static str> {
        self.settle();
        let mask = self.sel_mask().ok_or("Select something first.")?;
        self.layers[self.active].from = self.sel.as_ref().map_or(0, |s| s.id);
        self.run(Step::Many(vec![Step::Mask { layer: self.active, mask: Some(mask) }, Step::Select(None)]));
        self.on_mask = true;
        Ok(())
    }

    /// The pixels `f` makes of those of layer `l` where something is selected.
    fn selected_tiles(&self, l: usize, f: impl Fn(u32, u32) -> u32) -> Vec<(usize, Option<Tile>)> {
        let Some(s) = &self.sel else { return Vec::new() };
        let px = s.px();
        let mut out = Vec::new();
        for (k, r) in self.tiles_in(s.bounds) {
            let Some(t) = &self.layers[l].tiles[k] else { continue };
            let (tx, ty) = self.field.corner(k);
            let mut n = t.clone();
            for y in r.y0..r.y1 {
                let from = (ty + y) as usize * self.w + (tx + r.x0) as usize;
                let row = &mut n[(y * T as i32 + r.x0) as usize..(y * T as i32 + r.x1) as usize];
                row.iter_mut().zip(&px[from..]).for_each(|(p, &v)| *p = f(*p, v as u32));
            }
            if n != *t {
                out.push((k, n.iter().any(|&p| p != 0).then_some(n)));
            }
        }
        out
    }

    /// Erase what is selected from the layer in use, or show it again if its mask is in
    /// use. False: there was nothing.
    pub(super) fn clear_selected(&mut self) -> bool {
        let layer = self.active;
        if self.on_mask && self.layers[layer].mask.is_some() {
            let (Some(s), Some(m)) = (&self.sel, &self.layers[layer].mask) else { return false };
            let px = s.px();
            let mut tiles = Vec::new();
            for (k, r) in self.tiles_in(s.bounds) {
                let Some(t) = &m[k] else { continue };
                let (tx, ty) = self.field.corner(k);
                let mut n = t.clone();
                for y in r.y0..r.y1 {
                    for x in r.x0..r.x1 {
                        let (i, v) = ((y * T as i32 + x) as usize, px[(ty + y) as usize * self.w + (tx + x) as usize] as u32);
                        n[i] = n[i].max(v as u8);
                    }
                }
                if n != *t {
                    tiles.push((k, Some(n)));
                }
            }
            let some = !tiles.is_empty();
            if some {
                self.run(Step::MaskTiles { layer, tiles });
            }
            return some;
        }
        let tiles = self.selected_tiles(layer, |p, v| scale(p, 255 - v));
        let some = !tiles.is_empty();
        if some {
            self.run(Step::Tiles { layer, tiles });
        }
        some
    }

    /// Paint the selection (or the whole layer) in one colour.
    pub fn fill(&mut self, color: u32) -> Result<(), &'static str> {
        self.settle();
        if let Some(why) = self.refuses() {
            return Err(why);
        }
        let c = color | 0xFF00_0000;
        // (On a mask, paint hides.)
        self.fill_with(|_, _| c);
        Ok(())
    }

    /// Paint the selection (or the whole layer) with `f`'s colours (multiplied by alpha).
    pub(super) fn fill_with(&mut self, f: impl Fn(i32, i32) -> u32) {
        let layer = self.active;
        let a = self.sel.as_ref().map_or(self.all(), |s| s.bounds);
        let l = &self.layers[layer];
        let on_mask = self.on_mask && l.mask.is_some();
        let (mut tiles, mut masks) = (Vec::new(), Vec::new());
        for (k, r) in self.tiles_in(a) {
            let (tx, ty) = self.field.corner(k);
            let mut t = l.tiles[k].clone().filter(|_| !on_mask).unwrap_or_else(|| vec![0u32; if on_mask { 0 } else { T * T }].into_boxed_slice());
            let mut m = l.mask.as_ref().filter(|_| on_mask).map(|m| m[k].clone().unwrap_or_else(|| vec![255u8; T * T].into_boxed_slice()));
            for y in r.y0..r.y1 {
                for x in r.x0..r.x1 {
                    let v = self.sel.as_ref().map_or(255, |s| s.px()[(ty + y) as usize * self.w + (tx + x) as usize]);
                    let i = (y * T as i32 + x) as usize;
                    match &mut m {
                        Some(m) => m[i] = m[i].min(255 - ((f(tx + x, ty + y) >> 24) * v as u32 / 255) as u8),
                        None if v > 0 => t[i] = over(scale(f(tx + x, ty + y), v as u32), t[i]),
                        None => {}
                    }
                }
            }
            match m {
                Some(m) => masks.push((k, Some(m))),
                None => tiles.push((k, Some(t))),
            }
        }
        self.run(if on_mask { Step::MaskTiles { layer, tiles: masks } } else { Step::Tiles { layer, tiles } });
    }

    /// Put what is selected on a layer of its own, above the one in use: from that
    /// layer, or from all that shows if it has nothing there. `cut`: take it off its
    /// layer too.
    pub fn lift_selection(&mut self, cut: bool) -> Result<(), &'static str> {
        self.settle();
        let Some(s) = &self.sel else { return Err("Select something first.") };
        self.room()?;
        let at = self.active;
        let look = &self.layers[at].look;
        let own = look.adjust.is_none() && self.layers[at].visible;
        let mut l = Layer::new(self.field.n, String::from("Selection"));
        let part = |own: bool| -> Vec<(usize, Tile)> {
            let mut out = Vec::new();
            for (k, r) in self.tiles_in(s.bounds) {
                let (tx, ty) = self.field.corner(k);
                let mut t = vec![0u32; T * T].into_boxed_slice();
                for y in r.y0 as usize..r.y1 as usize {
                    let row = &mut t[y * T + r.x0 as usize..y * T + r.x1 as usize];
                    if own {
                        let Some(p) = &self.layers[at].tiles[k] else { break };
                        let show = self.layers[at].mask.as_ref().and_then(|m| m[k].as_ref());
                        for (i, o) in row.iter_mut().enumerate() {
                            let i = y * T + r.x0 as usize + i;
                            *o = show.map_or(p[i], |m| scale(p[i], m[i] as u32));
                        }
                    } else {
                        compose(&self.layers, k, y, r.x0 as usize, row);
                    }
                    let px = &s.px()[(ty as usize + y) * self.w + (tx + r.x0) as usize..];
                    row.iter_mut().zip(px).for_each(|(p, &v)| *p = scale(*p, v as u32));
                }
                if t.iter().any(|&p| p != 0) {
                    out.push((k, t));
                }
            }
            out
        };
        let mut found = if own { part(true) } else { Vec::new() };
        let from_layer = !found.is_empty();
        if !from_layer {
            found = part(false);
        }
        if found.is_empty() {
            return Err("There is nothing in the selected part.");
        }
        if from_layer {
            (l.look.mode, l.look.opacity) = (look.mode, look.opacity);
        }
        if cut && from_layer && look.locked {
            return Err("This layer is locked. Tap the lock under the layers to open it.");
        }
        if from_layer && self.layers[at].is_fine() {
            // (Where only part of a pixel is taken it is off by less than half a step.)
            l.fine.resize_with(self.field.n, || None);
            found.iter().for_each(|(k, _)| l.fine[*k] = self.layers[at].fine_tile(*k).cloned());
        }
        found.into_iter().for_each(|(k, t)| l.tiles[k] = Some(t));
        let mut steps = Vec::new();
        if cut && from_layer {
            steps.push(Step::Tiles { layer: at, tiles: self.selected_tiles(at, |p, v| scale(p, 255 - v)) });
        }
        steps.push(Step::Layer { at: at + 1, layer: Some(l) });
        steps.push(Step::Select(None));
        self.run(Step::Many(steps));
        self.on_mask = false;
        Ok(())
    }

    /// What shows in the selected part: its size, place and pixels (not multiplied by
    /// alpha).
    pub fn copy_selected(&mut self) -> Option<(usize, usize, (i32, i32), Vec<u32>)> {
        self.settle();
        let s = self.sel.as_ref()?;
        let b = within(s.px(), self.w);
        let (w, h) = ((b.x1 - b.x0) as usize, (b.y1 - b.y0) as usize);
        let mut out = vec![0u32; w * h];
        for (k, r) in self.tiles_in(b) {
            let (tx, ty) = self.field.corner(k);
            for y in r.y0..r.y1 {
                let to = &mut out[(ty + y - b.y0) as usize * w + (tx + r.x0 - b.x0) as usize..][..(r.x1 - r.x0) as usize];
                compose(&self.layers, k, y as usize, r.x0 as usize, to);
                let px = &s.px()[(ty + y) as usize * self.w + (tx + r.x0) as usize..];
                for (o, &v) in to.iter_mut().zip(px) {
                    let [r, g, b, a] = loose(scale(*o, v as u32));
                    *o = u32::from_be_bytes([a, r, g, b]);
                }
            }
        }
        Some((w, h, (b.x0, b.y0), out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brush::Tip;

    fn dab(d: &mut Doc, c: u32, x: f32, y: f32, r: f32) {
        d.stroke_begin(c, 255, false);
        d.dab(x, y, r, &Tip::new(r, 1.0), 256);
        d.stroke_end();
    }

    #[test]
    fn painting_keeps_to_the_selection() {
        let mut d = Doc::blank(600, 400, 0xFFFFFF);
        d.dirty = false;
        assert!(d.select_shape(Patch::shape((100.0, 100.0), (300.0, 200.0), false), Join::New));
        assert!(!d.dirty && d.can_undo(), "selecting is a step but no change");
        dab(&mut d, 0xFF0000, 300.0, 150.0, 80.0);
        assert_eq!((d.color_at(299, 150), d.color_at(300, 150), d.color_at(299, 99)), (Some(0xFF0000), Some(0xFFFFFF), Some(0xFFFFFF)));
        d.select_rest();
        dab(&mut d, 0x0000FF, 300.0, 150.0, 80.0);
        assert_eq!((d.color_at(299, 150), d.color_at(300, 150)), (Some(0xFF0000), Some(0x0000FF)));
        d.select_rest();
        assert!(d.clear());
        assert_eq!((d.color_at(299, 150), d.color_at(300, 150)), (Some(0xFFFFFF), Some(0x0000FF)));
        d.deselect();
        assert!(d.selection().is_none());
        for _ in 0..7 {
            assert!(d.undo());
        }
        assert!(!d.can_undo() && d.selection().is_none());
        assert!(d.redo() && d.selection().unwrap().has(100, 100));
    }

    #[test]
    fn shapes_join_and_soften() {
        let mut d = Doc::blank(500, 400, 0xFFFFFF);
        d.select_shape(Patch::shape((50.0, 50.0), (250.0, 250.0), true), Join::New);
        let s = d.selection().unwrap();
        assert!(s.has(150, 150) && s.has(52, 150) && !s.has(60, 60));
        let n: u64 = s.px().iter().map(|&v| v as u64).sum::<u64>() / 255;
        assert!((31300..31530).contains(&n), "{n} of a circle's 31416");
        d.select_shape(Patch::lasso(&[(200.0, 200.0), (400.0, 200.0), (400.0, 300.0)], d.all()), Join::Add);
        assert!(d.selection().unwrap().has(390, 210) && !d.selection().unwrap().has(250, 290));
        d.select_shape(Patch::shape((100.0, 100.0), (200.0, 200.0), false), Join::Subtract);
        assert!(!d.selection().unwrap().has(150, 150) && d.selection().unwrap().has(150, 240));
        d.select_shape(Patch::shape((0.0, 0.0), (250.0, 400.0), false), Join::New);
        d.set_feather(20);
        let row = &d.selection().unwrap().px()[200 * 500..201 * 500];
        // Soft on the inside edge, whole along the picture's.
        assert!(row[0] == 255 && (120..136).contains(&row[250]) && row.windows(2).all(|w| w[0] >= w[1]) && row[320] == 0);
        d.set_feather(0);
        assert_eq!(d.selection().unwrap().px()[200 * 500 + 249], 255);
        assert!(!d.select_shape(Patch::shape((0.0, 0.0), (500.0, 400.0), false), Join::Subtract));
        assert!(d.selection().is_none());
    }

    #[test]
    fn a_colour_and_what_joins_it() {
        // Two blue squares on a slowly changing ground with noise.
        let px: Vec<u32> = (0..400 * 300u32)
            .map(|i| {
                let (x, y) = (i % 400, i / 400);
                let blue = (50..120).contains(&y) && ((40..140).contains(&x) || (240..340).contains(&x));
                let n = i.wrapping_mul(2654435761) >> 29;
                0xFF00_0000 | if blue { 0x2040C0 + n } else { (160 + y / 4) << 16 | 0x9000 | n }
            })
            .collect();
        let mut d = Doc::from_pixels(400, 300, &px);
        d.select_shape(d.like(&[(90, 80)], 12, true), Join::New);
        let s = d.selection().unwrap();
        assert!(s.has(41, 51) && s.has(138, 118) && !s.has(142, 80) && !s.has(290, 80));
        d.select_shape(d.like(&[(90, 80)], 12, false), Join::New);
        assert!(d.selection().unwrap().has(290, 80));
        // Dragged over the ground: all of it, though its top and bottom differ much.
        let path: Vec<_> = (0..30).map(|i| (200, i * 10)).collect();
        d.select_shape(d.like(&path, 14, true), Join::New);
        let s = d.selection().unwrap();
        assert!(s.has(0, 0) && s.has(399, 299) && !s.has(90, 80));
    }

    #[test]
    fn a_layer_from_the_selection() {
        let mut d = Doc::from_pixels(500, 400, &vec![0xFF33_6699; 200_000]);
        d.select_shape(Patch::shape((100.0, 100.0), (200.0, 200.0), false), Join::New);
        // The layer in use is empty: what shows is taken.
        d.lift_selection(true).unwrap();
        assert!(d.layers.len() == 3 && d.active == 2 && d.selection().is_none());
        assert_eq!((d.layer_at(2, 150, 150), d.layer_at(2, 99, 150)), (0xFF33_6699, 0));
        d.select_shape(Patch::shape((0.0, 0.0), (150.0, 400.0), false), Join::New);
        d.lift_selection(true).unwrap();
        assert_eq!((d.layer_at(2, 120, 150), d.layer_at(3, 120, 150), d.layer_at(2, 160, 150)), (0, 0xFF33_6699, 0xFF33_6699));
        d.undo();
        assert!(d.layers.len() == 3 && d.layer_at(2, 120, 150) != 0 && d.selection().is_some());
        d.mask_from_selection().unwrap();
        assert_eq!((d.mask_at(2, 100, 100), d.mask_at(2, 160, 100)), (255, 0));
        d.undo();
        assert!(d.layers[2].mask.is_none() && d.selection().is_some());
        d.fill(0x112233).unwrap();
        assert_eq!((d.color_at(10, 10), d.color_at(160, 150)), (Some(0x112233), Some(0x336699)));
        let (w, h, at, px) = d.copy_selected().unwrap();
        assert!((w, h, at) == (150, 400, (0, 0)) && px[0] == 0xFF11_2233);
    }

    #[test]
    fn an_adjustment_keeps_to_the_selection() {
        let mut d = Doc::from_pixels(500, 400, &vec![0xFF80_8080; 200_000]);
        let light = Kind::light();
        let up = Kind::Light(core::array::from_fn(|i| if i == 0 { 50 } else { 0 }));
        let set = |d: &mut Doc| {
            d.adjust_begin(&light, 0, d.all()).unwrap();
            d.set_adjust(up.clone());
            d.look_end();
        };
        set(&mut d);
        let all = d.color_at(10, 10).unwrap();
        assert!(all != 0x808080 && d.layers.len() == 3);
        // The same kind for a selected part gets a layer of its own, once.
        d.select_shape(Patch::shape((0.0, 0.0), (250.0, 400.0), false), Join::New);
        assert!(d.adjustment(&light).is_none());
        set(&mut d);
        set(&mut d);
        assert_eq!(d.layers.len(), 4);
        assert!(d.color_at(10, 10).unwrap() != all && d.color_at(300, 10) == Some(all));
        // Without a selection the one for the whole picture is meant.
        d.select(1, false);
        d.deselect();
        assert_eq!(d.adjustment(&light), Some(2));
    }
}
