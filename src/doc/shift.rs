//! Moving a layer with a finger.

use super::*;

impl Doc {
    /// Take hold of the layer in use (`level` and `seen` as in `look_begin`). What is
    /// selected goes on a layer of its own first, and that one moves.
    pub fn shift_begin(&mut self, level: usize, seen: Area) -> Result<(), &'static str> {
        self.settle();
        if self.sel.is_some() {
            // (Off a locked layer it is copied.)
            let l = &self.layers[self.active];
            self.lift_selection(!l.look.locked)?;
        }
        let l = &self.layers[self.active];
        if !l.visible {
            return Err("This layer is hidden. Tap its eye to show it.");
        }
        if l.look.locked {
            return Err("This layer is locked. Select a part to move, or open the lock under the layers.");
        }
        if l.tiles.iter().all(Option::is_none) && l.mask.is_none() {
            return Err(if l.look.adjust.is_some() { "This layer changes the whole picture: there is nothing to move." } else { "There is nothing on this layer to move." });
        }
        self.preview_begin(level, seen);
        self.look_was = None;
        self.moving = Some((0, 0));
        Ok(())
    }

    pub fn shift_to(&mut self, dx: i32, dy: i32) {
        if self.moving.is_some() {
            self.moving = Some((dx, dy));
            self.show_preview();
        }
    }

    pub fn shifting(&self) -> bool {
        self.moving.is_some()
    }

    /// Let go (one undo step).
    pub fn shift_end(&mut self) {
        let Some((dx, dy)) = self.moving.take() else { return };
        if self.preview.take().is_some() {
            self.flatten(self.all());
        }
        if (dx, dy) != (0, 0) {
            self.shift(dx, dy);
        }
    }

    /// Back to where it was.
    pub fn shift_cancel(&mut self) {
        if self.moving.is_some() {
            self.moving = Some((0, 0));
            self.shift_end();
        }
    }

    /// Move the layer in use, with its mask.
    pub fn shift(&mut self, dx: i32, dy: i32) {
        self.text_end();
        let at = self.active;
        let used = self.used(at);
        // Room for what goes past the edge, so it can come back.
        let to = Area::new(used.x0 + dx, used.y0 + dy, used.x1 + dx, used.y1 + dy);
        let hold = if used.empty() { self.field.hold } else { self.field.hold.or(to) };
        let size = |a: Area| (a.x1 - a.x0) as i64 * (a.y1 - a.y0) as i64;
        let mut steps = Vec::new();
        if hold != self.field.hold && size(hold) <= MAX_PIXELS as i64 {
            let mut f = Step::Field(Field::new(hold));
            let mut none = Vec::new();
            self.exchange(&mut f, &mut none);
            steps.push(f);
        }
        let field = self.field;
        let l = &self.layers[at];
        let moved = |mut r: Raster| {
            (r.x, r.y) = (r.x + dx, r.y + dy);
            field.cut(&r)
        };
        let new = moved(field.lift(|k| l.tiles[k].is_some(), |k, i| l.tiles[k].as_ref().map_or(0, |t| t[i])));
        let tiles = new.into_iter().enumerate().filter(|(k, t)| t.is_some() || l.tiles[*k].is_some()).collect();
        // (A mask as what it hides, see `reshape`.)
        let mask = l.mask.as_ref().map(|m| {
            let r = field.lift(|k| m[k].is_some(), |k, i| m[k].as_ref().map_or(0, |t| (255 - t[i]) as u32 * 0x0101_0101));
            moved(r).into_iter().map(|t| t.map(|t| t.iter().map(|&p| 255 - p as u8).collect())).collect()
        });
        let mut doing = vec![Step::Tiles { layer: at, tiles }];
        if l.is_fine() {
            let new = moved(field.lift(|k| l.tiles[k].is_some(), |k, i| l.fine_tile(k).map_or(0, |t| t[i])));
            doing.push(Step::Fine { layer: at, tiles: new.into_iter().enumerate().filter(|(k, t)| t.is_some() || l.fine_tile(*k).is_some()).collect() });
        }
        if let Some(mask) = mask {
            doing.push(Step::Mask { layer: at, mask: Some(mask) });
        }
        if let Some(t) = &l.look.text {
            let t = Text { x: t.x + dx as f32, y: t.y + dy as f32, ..(**t).clone() };
            doing.push(Step::Look { layer: at, look: Look { text: Some(Box::new(t)), ..l.look.clone() } });
        }
        let mut s = Step::Many(doing);
        self.swap(&mut s);
        self.push(s);
        if let Some(f) = steps.pop() {
            self.undo.insert(self.undo.len() - 1, f);
            self.join();
        }
    }

    /// Let the layers reach as far as `new`; gives back what it was. The tiles lie at the
    /// same places of the picture, so they only get other numbers.
    pub(super) fn refield(&mut self, new: Field) -> Field {
        let old = core::mem::replace(&mut self.field, new);
        let to: Vec<Option<usize>> = (0..old.n)
            .map(|k| {
                let (x, y) = old.corner(k);
                let (tx, ty) = (x / T as i32 + new.left as i32, y / T as i32 + new.above as i32);
                (tx >= 0 && ty >= 0 && (tx as usize) < new.tw && (ty as usize) < new.n / new.tw).then(|| ty as usize * new.tw + tx as usize)
            })
            .collect();
        for l in &mut self.layers {
            let mut tiles: Vec<Option<Tile>> = (0..new.n).map(|_| None).collect();
            for (k, mut t) in l.tiles.drain(..).enumerate() {
                if let (Some(t), true) = (&mut t, new.hold != old.hold) {
                    trim(t, old.corner(k), old.hold);
                }
                if let Some(n) = to[k] {
                    tiles[n] = t;
                }
            }
            l.tiles = tiles;
            if !l.fine.is_empty() {
                let mut next: Vec<Option<Tile>> = (0..new.n).map(|_| None).collect();
                for (k, t) in l.fine.drain(..).enumerate() {
                    if let Some(n) = to[k] {
                        next[n] = t;
                    }
                }
                l.fine = next;
            }
            if let Some(m) = &mut l.mask {
                let mut next: Vec<Option<MaskTile>> = (0..new.n).map(|_| None).collect();
                for (k, t) in m.drain(..).enumerate() {
                    if let Some(n) = to[k] {
                        next[n] = t;
                    }
                }
                *m = next;
            }
        }
        old
    }
}

/// Clear what a tile holds past the edge of `hold`: it never showed.
fn trim(t: &mut Tile, (x, y): (i32, i32), hold: Area) {
    let r = Area::new(hold.x0 - x, hold.y0 - y, hold.x1 - x, hold.y1 - y);
    let all = Area::new(0, 0, T as i32, T as i32);
    if r.and(all) == all {
        return;
    }
    for (i, p) in t.iter_mut().enumerate() {
        let (px, py) = ((i % T) as i32, (i / T) as i32);
        if px < r.x0 || px >= r.x1 || py < r.y0 || py >= r.y1 {
            *p = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_layer_moves_and_comes_back() {
        let mut d = Doc::blank(700, 500, 0xFFFFFF);
        d.paste(100, 80, &vec![0xFF20_40C0; 8000]).unwrap();
        let was = d.flat[0].2.clone();
        assert_eq!(d.color_at(300, 210), Some(0x2040C0));
        d.shift(-280, 33);
        assert_eq!((d.color_at(20, 243), d.color_at(19, 243), d.color_at(300, 230)), (Some(0x2040C0), Some(0xFFFFFF), Some(0xFFFFFF)));
        // Half out of the picture and back: nothing is lost.
        d.shift(-70, 0);
        assert_eq!((d.color_at(0, 250), d.color_at(49, 250), d.color_at(50, 250)), (Some(0x2040C0), Some(0x2040C0), Some(0xFFFFFF)));
        d.shift(350, -33);
        assert!(d.flat[0].2 == was);
        d.undo();
        d.undo();
        d.undo();
        assert!(d.flat[0].2 == was && d.field == Field::new(d.all()));
        d.redo();
        d.redo();
        assert_eq!(d.color_at(0, 250), Some(0x2040C0));
        // The paper isn't seen past the picture's edge.
        assert!(d.used(BASE).x1 <= 700 || d.layers[BASE].tiles.iter().flatten().any(|t| t[T - 1] == 0));
    }

    #[test]
    fn moving_shows_what_letting_go_makes() {
        let mut d = Doc::blank(2000, 1400, 0xE0E0E0);
        d.paste(400, 300, &vec![0xFFC0_4020; 120_000]).unwrap();
        d.add_mask();
        d.on_mask = false;
        d.shift_begin(1, d.all()).unwrap();
        d.shift_to(200, -300);
        let seen = d.flat[1].2.clone();
        d.shift_end();
        assert!(seen == d.flat[1].2 && !d.shifting());
        d.shift_begin(1, d.all()).unwrap();
        d.shift_to(50, 50);
        d.shift_cancel();
        assert!(seen == d.flat[1].2);
        d.undo();
        assert_eq!(d.color_at(1000, 700), Some(0xC04020));
        // Something selected comes along on a layer of its own.
        d.select_shape(Patch::shape((800.0, 550.0), (900.0, 650.0), false), Join::New);
        d.shift_begin(0, d.all()).unwrap();
        d.shift_to(-500, 0);
        d.shift_end();
        assert_eq!((d.color_at(850, 600), d.color_at(350, 600), d.layers.len()), (Some(0xE0E0E0), Some(0xC04020), 4));
        d.select(BASE, false);
        assert!(d.shift_begin(0, d.all()).is_err());
    }
}
