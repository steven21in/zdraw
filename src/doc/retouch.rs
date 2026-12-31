//! Retouching: strokes that paint with the picture itself. The stamp copies it from
//! another place, blur and sharpen paint a changed copy of it, and healing replaces what
//! the finger went over with something like its surroundings.

use super::*;

/// What a stroke puts down.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ink {
    /// One colour, or nothing (the eraser).
    Paint,
    /// The picture this far away.
    Clone(i32, i32),
    Blur,
    Sharpen,
    Heal,
}

/// Healing looks for its replacement at most this far away.
const FAR: i32 = 1200;

impl Doc {
    /// The layer a retouching tool works on: the one in use, else the next one below
    /// that can be painted on, else a new one just above what it would change.
    fn retouch_layer(&self) -> Result<(usize, bool), &'static str> {
        if !self.layers[self.active].visible {
            return Err("This layer is hidden. Tap its eye to show it.");
        }
        if self.full() {
            return Err("The layers use all of Draw's memory. Merge or delete one first.");
        }
        for l in (0..=self.active).rev() {
            let layer = &self.layers[l];
            if !layer.visible || layer.look.adjust.is_some() {
                continue;
            }
            if layer.look.locked {
                self.room()?;
                return Ok((l + 1, true));
            }
            return Ok((l, false));
        }
        Err("There is no picture below this layer to work on.")
    }

    /// Start a stroke of a retouching tool, `size` wide.
    pub fn retouch_begin(&mut self, ink: Ink, opacity: u32, size: f32) -> Result<(), &'static str> {
        self.settle();
        let (at, fresh) = self.retouch_layer()?;
        if fresh {
            let l = Layer::new(self.field.n, String::from("Retouch"));
            self.layers.insert(at, l);
            self.push(Step::Layer { at, layer: None });
        }
        (self.active, self.on_mask) = (at, false);
        // (Healing shows where the finger went, until it lifts.)
        self.stroke_begin(0xFFFFFF, if ink == Ink::Heal { 120 } else { opacity }, false);
        if let Some(s) = &mut self.stroke {
            (s.ink, s.size, s.fresh) = (ink, size, fresh);
        }
        Ok(())
    }

    /// The picture up to the stroke's layer as it was before the stroke, inside `a`
    /// (nothing where there is no layer).
    fn block(&self, s: &mut Stroke, a: Area) -> Vec<u32> {
        let w = (a.x1 - a.x0) as usize;
        let mut out = vec![0u32; w * (a.y1 - a.y0) as usize];
        for (k, r) in self.field.tiles_in(a) {
            if !s.base.contains_key(&k) {
                let mut t = vec![0u32; T * T].into_boxed_slice();
                let l = &self.layers[s.layer];
                let own = s.before.get(&k).unwrap_or(&l.tiles[k]);
                let look = Look { mode: Mode::Normal, ..l.look.clone() };
                for y in 0..T {
                    let row = &mut t[y * T..(y + 1) * T];
                    compose(&self.layers[..s.layer], k, y, 0, row);
                    if let Some(p) = own {
                        let show = l.mask.as_ref().and_then(|m| m[k].as_ref()).map(|m| &m[y * T..(y + 1) * T]);
                        mix_row(row, &p[y * T..(y + 1) * T], show, &look);
                    }
                }
                s.base.insert(k, t);
            }
            let (tx, ty) = self.field.corner(k);
            let n = (r.x1 - r.x0) as usize;
            for y in r.y0..r.y1 {
                let to = (ty + y - a.y0) as usize * w + (tx + r.x0 - a.x0) as usize;
                out[to..to + n].copy_from_slice(&s.base[&k][(y * T as i32 + r.x0) as usize..][..n]);
            }
        }
        out
    }

    /// Have tile `k` of what the stroke paints with ready.
    pub(super) fn make(&self, s: &mut Stroke, k: usize) {
        if matches!(s.ink, Ink::Paint | Ink::Heal) || s.made.contains_key(&k) {
            return;
        }
        let (x, y) = self.field.corner(k);
        let t = T as i32;
        let made = match s.ink {
            Ink::Clone(dx, dy) => self.block(s, Area::new(x + dx, y + dy, x + dx + t, y + dy + t)),
            _ => {
                let blur = s.ink == Ink::Blur;
                let r = if blur { ((s.size / 14.0) as i32).clamp(2, 24) } else { 2 };
                let a = Area::new(x - 2 * r, y - 2 * r, x + t + 2 * r, y + t + 2 * r).and(self.all());
                let (w, h) = ((a.x1 - a.x0) as usize, (a.y1 - a.y0) as usize);
                let px = self.block(s, a);
                let soft = soften(&soften(&px, w, h, r as usize), w, h, r as usize);
                let mut out = vec![0u32; T * T];
                for yy in y.max(a.y0)..(y + t).min(a.y1) {
                    for xx in x.max(a.x0)..(x + t).min(a.x1) {
                        let i = (yy - a.y0) as usize * w + (xx - a.x0) as usize;
                        out[(yy - y) as usize * T + (xx - x) as usize] = if blur { soft[i] } else { sharper(px[i], soft[i]) };
                    }
                }
                out
            }
        };
        s.made.insert(k, made.into_boxed_slice());
    }

    /// The finger lifted from a healing stroke: put in what belongs there.
    pub(super) fn heal(&mut self) -> Area {
        let Some(mut s) = self.stroke.take_if(|s| s.ink == Ink::Heal) else { return Area::EMPTY };
        let mut on = Area::EMPTY;
        for (&k, m) in &s.mask {
            let (tx, ty) = self.field.corner(k);
            for (y, row) in m.chunks_exact(T).enumerate() {
                if let Some(x0) = row.iter().position(|&v| v != 0) {
                    let x1 = row.iter().rposition(|&v| v != 0).unwrap_or(x0) as i32 + 1;
                    on = on.or(Area::new(tx + x0 as i32, ty + y as i32, tx + x1, ty + y as i32 + 1));
                }
            }
        }
        let on = on.and(self.all());
        if !on.empty() {
            let (w, h) = ((on.x1 - on.x0) as f32, (on.y1 - on.y0) as f32);
            let far = ((3.7 * s.size).max(1.7 * libm::hypotf(w, h)) as i32 + 6).min(FAR);
            let a = Area::new(on.x0 - far, on.y0 - far, on.x1 + far, on.y1 + far).and(self.all());
            let mut px = self.block(&mut s, a);
            let aw = (a.x1 - a.x0) as usize;
            let mut hole = vec![false; px.len()];
            for (&k, m) in &s.mask {
                let (tx, ty) = self.field.corner(k);
                for (_, r) in self.tiles_in(Area::new(tx, ty, tx + T as i32, ty + T as i32).and(on)) {
                    for y in r.y0..r.y1 {
                        for x in r.x0..r.x1 {
                            hole[(ty + y - a.y0) as usize * aw + (tx + x - a.x0) as usize] = m[(y * T as i32 + x) as usize] != 0;
                        }
                    }
                }
            }
            crate::heal::heal(&mut px, aw, &hole, Area::new(on.x0 - a.x0, on.y0 - a.y0, on.x1 - a.x0, on.y1 - a.y0), s.size);
            let field = self.field;
            for (&k, _) in &s.mask {
                let (tx, ty) = field.corner(k);
                let mut t = vec![0u32; T * T].into_boxed_slice();
                for y in on.y0.max(ty)..on.y1.min(ty + T as i32) {
                    let (x0, x1) = (on.x0.max(tx), on.x1.min(tx + T as i32));
                    if x0 < x1 {
                        let n = (x1 - x0) as usize;
                        t[(y - ty) as usize * T + (x0 - tx) as usize..][..n].copy_from_slice(&px[(y - a.y0) as usize * aw + (x0 - a.x0) as usize..][..n]);
                    }
                }
                s.made.insert(k, t);
            }
            for (k, r) in self.tiles_in(on) {
                if s.mask.contains_key(&k) {
                    s.pending.insert(k, r);
                }
            }
            s.opacity = 255;
        }
        self.stroke = Some(s);
        self.stroke_apply()
    }
}

/// Each pixel the average of those up to `r` away; past the edge the last one counts
/// again.
fn soften(px: &[u32], w: usize, h: usize, r: usize) -> Vec<u32> {
    let n = (2 * r + 1) as u32;
    // (Division by a multiplication: sums stay under 49 * 255.)
    let by = (1 << 20) / n + 1;
    let open = |p: u32| [p & 0xFF, p >> 8 & 0xFF, p >> 16 & 0xFF, p >> 24];
    let shut = |s: &[u32; 4]| {
        let f = |v: u32| (v + n / 2) * by >> 20;
        f(s[0]) | f(s[1]) << 8 | f(s[2]) << 16 | f(s[3]) << 24
    };
    let step = |s: &mut [u32; 4], add: u32, drop: u32| {
        let (a, d) = (open(add), open(drop));
        for i in 0..4 {
            s[i] = s[i] + a[i] - d[i];
        }
    };
    let mut mid = Vec::with_capacity(w * h);
    for row in px.chunks_exact(w) {
        let mut s = [0u32; 4];
        (0..=2 * r).for_each(|i| step(&mut s, row[i.saturating_sub(r).min(w - 1)], 0));
        for x in 0..w {
            mid.push(shut(&s));
            step(&mut s, row[(x + r + 1).min(w - 1)], row[x.saturating_sub(r)]);
        }
    }
    let row = |y: usize| &mid[y.min(h - 1) * w..][..w];
    let mut sums = vec![[0u32; 4]; w];
    for i in 0..=2 * r {
        sums.iter_mut().zip(row(i.saturating_sub(r))).for_each(|(s, &p)| step(s, p, 0));
    }
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        out.extend(sums.iter().map(shut));
        for ((s, &a), &d) in sums.iter_mut().zip(row(y + r + 1)).zip(row(y.saturating_sub(r))) {
            step(s, a, d);
        }
    }
    out
}

/// A pixel moved away from its blurred neighbourhood.
fn sharper(p: u32, soft: u32) -> u32 {
    let a = (p >> 24) as i32;
    let f = |s: u32| {
        let (v, b) = ((p >> s & 0xFF) as i32, (soft >> s & 0xFF) as i32);
        ((v + (v - b) * 5 / 4).clamp(0, a) as u32) << s
    };
    p & 0xFF00_0000 | f(16) | f(8) | f(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brush::Tip;

    fn dab(d: &mut Doc, x: f32, y: f32, r: f32) {
        d.dab(x, y, r, &Tip::new(r, 1.0), 256);
    }

    /// A photo with stripes, a slow change of colour and grain.
    fn photo(w: usize, h: usize) -> Vec<u32> {
        (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                let n = (i as u32).wrapping_mul(2654435761) >> 30;
                let v = 90 + (x * 80 / w) as u32 + n;
                0xFF00_0000 | v << 16 | (v + (y * 40 / h) as u32) << 8 | 60 + n
            })
            .collect()
    }

    fn apart(a: u32, b: u32) -> u32 {
        [16, 8, 0].into_iter().map(|s| (a >> s & 0xFF).abs_diff(b >> s & 0xFF)).max().unwrap()
    }

    #[test]
    fn a_blemish_goes() {
        let (w, h) = (900, 700);
        let clean = photo(w, h);
        let mut px = clean.clone();
        for y in 0..h {
            for x in 0..w {
                if (x as i32 - 400).pow(2) + (y as i32 - 300).pow(2) < 14 * 14 || (x as i32 - 460).pow(2) + (y as i32 - 300).pow(2) < 9 * 9 {
                    px[y * w + x] = 0xFF30_1010;
                }
            }
        }
        let mut d = Doc::from_pixels(w, h, &px);
        d.active = BASE; // (locked: it gets a layer)
        d.retouch_begin(Ink::Heal, 255, 48.0).unwrap();
        dab(&mut d, 400.0, 300.0, 24.0);
        assert!(!d.stroke_apply().empty());
        d.stroke_end();
        assert_eq!((d.layers.len(), d.active, &d.layers[1].look.name[..]), (3, 1, "Retouch"));
        let worst = (276..324).flat_map(|y| (376..424).map(move |x| (x, y))).map(|(x, y)| apart(d.color_at(x, y).unwrap(), clean[y as usize * w + x as usize])).max().unwrap();
        assert!(worst < 9, "off by {worst}");
        // One undo takes the new layer away too.
        assert!(d.undo() && d.layers.len() == 2 && !d.can_undo());
        assert!(d.color_at(400, 300) == Some(0x301010) && d.redo() && d.layers.len() == 3);
        // Taken back by a second finger: nothing stays.
        d.undo();
        d.active = BASE;
        d.retouch_begin(Ink::Heal, 255, 48.0).unwrap();
        dab(&mut d, 400.0, 300.0, 24.0);
        d.stroke_apply();
        d.stroke_cancel();
        assert!(d.layers.len() == 2 && !d.can_undo());
    }

    #[test]
    fn the_stamp_copies() {
        let px = photo(800, 600);
        let mut d = Doc::from_pixels(800, 600, &px);
        d.retouch_begin(Ink::Clone(300, -100), 255, 60.0).unwrap();
        dab(&mut d, 250.0, 250.0, 30.0);
        dab(&mut d, 262.0, 262.0, 30.0);
        d.stroke_end();
        assert_eq!(d.layers.len(), 2, "the empty layer above the photo takes it");
        for (x, y) in [(250, 250), (255, 256), (262, 280)] {
            assert_eq!(d.color_at(x, y).unwrap(), px[(y as usize - 100) * 800 + x as usize + 300] & 0xFF_FFFF);
        }
        assert_eq!(d.color_at(300, 250).unwrap(), px[250 * 800 + 300] & 0xFF_FFFF);
        // From outside the picture comes nothing.
        d.retouch_begin(Ink::Clone(-700, 0), 255, 60.0).unwrap();
        dab(&mut d, 500.0, 500.0, 30.0);
        d.stroke_end();
        assert_eq!(d.color_at(500, 500).unwrap(), px[500 * 800 + 500] & 0xFF_FFFF);
    }

    #[test]
    fn blur_and_sharpen() {
        let px: Vec<u32> = (0..600 * 400).map(|i| if i % 600 < 300 { 0xFF40_4040 } else { 0xFFC0_C0C0 }).collect();
        for (ink, r) in [(Ink::Blur, 60.0), (Ink::Sharpen, 60.0)] {
            let mut d = Doc::from_pixels(600, 400, &px);
            d.retouch_begin(ink, 255, 120.0).unwrap();
            dab(&mut d, 300.0, 200.0, r);
            d.stroke_end();
            let v = |x: i32| d.color_at(x, 200).unwrap() & 0xFF;
            if ink == Ink::Blur {
                assert!((290..310).all(|x| v(x) <= v(x + 1)) && (100..150).contains(&v(300)) && v(270) == 0x40);
            } else {
                assert!(v(299) < 0x30 && v(300) > 0xD0 && v(290) == 0x40);
            }
            assert_eq!(d.color_at(299, 100), Some(0x404040));
        }
        // At the picture's edge nothing gets darker.
        let mut d = Doc::blank(400, 300, 0x90A0B0);
        d.retouch_begin(Ink::Blur, 255, 100.0).unwrap();
        dab(&mut d, 0.0, 0.0, 50.0);
        d.stroke_end();
        assert_eq!(d.color_at(0, 0), Some(0x90A0B0));
    }
}
