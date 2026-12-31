//! Layers of text: typed on a layer of their own, and open to changes later as long as
//! nothing else was done to their pixels.

use super::*;

pub(super) struct Typing {
    at: usize,
    /// The layer before, if the text was there already.
    was: Option<Layer>,
}

impl Doc {
    /// The text layer at a picture point, the topmost first.
    pub fn text_at(&self, x: f32, y: f32) -> Option<usize> {
        (0..self.layers.len()).rev().find(|&l| {
            let layer = &self.layers[l];
            let Some(t) = layer.look.text.as_ref().filter(|_| layer.visible && !layer.look.locked) else { return false };
            let b = t.laid().bounds();
            let q = t.size * 0.2;
            x >= b.0 - q && y >= b.1 && x < b.2 + q && y < b.3 && self.still_text(l)
        })
    }

    /// The layer shows its text and nothing else.
    fn still_text(&self, l: usize) -> bool {
        let layer = &self.layers[l];
        let Some(t) = &layer.look.text else { return false };
        let new = self.field.cut(&t.draw(self.field.hold));
        let same = |a: u32, b: u32| [0, 8, 16, 24].iter().all(|k| (a >> k & 0xFF).abs_diff(b >> k & 0xFF) <= 4);
        layer.tiles.iter().zip(&new).all(|(a, b)| match (a, b) {
            (None, None) => true,
            (Some(t), None) | (None, Some(t)) => t.iter().all(|&p| same(p, 0)),
            (Some(a), Some(b)) => a.iter().zip(b.iter()).all(|(&a, &b)| same(a, b)),
        })
    }

    /// Type on layer `at` (from `text_at`), or on a new one with `t`.
    pub fn text_begin(&mut self, at: Option<usize>, t: Text) -> Result<(), &'static str> {
        self.settle();
        self.on_mask = false;
        if let Some(at) = at.filter(|&l| l < self.layers.len()) {
            self.active = at;
            self.typing = Some(Typing { at, was: Some(self.layers[at].clone()) });
            return Ok(());
        }
        self.room()?;
        let at = self.active + 1;
        self.layers.insert(at, Layer::new(self.field.n, String::from("Text")));
        self.active = at;
        self.typing = Some(Typing { at, was: None });
        self.text_set(t);
        Ok(())
    }

    /// The text being typed.
    pub fn typing(&self) -> Option<&Text> {
        self.layers[self.typing.as_ref()?.at].look.text.as_deref()
    }

    /// The text is this now. Returns what changed.
    pub fn text_set(&mut self, t: Text) -> Area {
        let Some(at) = self.typing.as_ref().map(|t| t.at) else { return Area::EMPTY };
        let new = self.field.cut(&t.draw(self.field.hold));
        let old = core::mem::replace(&mut self.layers[at].tiles, new);
        let mut changed = Area::EMPTY;
        for k in 0..self.field.n {
            let new = &self.layers[at].tiles[k];
            if *new != old[k] {
                let (x, y) = self.field.corner(k);
                let a = Area::new(x, y, x + T as i32, y + T as i32).and(self.all());
                self.flatten(a);
                changed = changed.or(a);
            }
        }
        let look = &mut self.layers[at].look;
        let name: String = t.words.lines().next().unwrap_or("").trim().chars().take(24).collect();
        look.name = if name.is_empty() { String::from("Text") } else { name };
        look.text = Some(Box::new(t));
        changed
    }

    /// Done typing: one undo step. A text with nothing in it leaves no layer.
    pub fn text_end(&mut self) {
        let Some(Typing { at, was }) = self.typing.take() else { return };
        let empty = self.layers[at].look.text.as_ref().is_none_or(|t| t.words.trim().is_empty());
        if was.as_ref().is_some_and(|w| w.look == self.layers[at].look) {
            return;
        }
        if empty {
            self.layers.remove(at);
            self.active = at.saturating_sub(1);
            self.flatten(self.all());
            if let Some(w) = was {
                self.push(Step::Layer { at, layer: Some(w) });
            }
            return;
        }
        let out = Step::Layer { at, layer: None };
        self.push(match was {
            None => out,
            w => Step::Many(vec![out, Step::Layer { at, layer: w }]),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::Align;

    fn text(words: &str) -> Text {
        Text { words: String::from(words), face: 0, bold: true, align: Align::Left, size: 90.0, color: 0xCC2200, x: 100.0, y: 100.0 }
    }

    #[test]
    fn typed_changed_and_undone() {
        let mut d = Doc::blank(900, 600, 0xFFFFFF);
        let blank = d.flat[0].2.clone();
        d.text_begin(None, text("")).unwrap();
        for w in ["H", "He", "Hey"] {
            assert!(!d.text_set(text(w)).empty());
        }
        d.text_end();
        assert_eq!((d.layers.len(), d.layers[2].look.name.as_str()), (3, "Hey"));
        let hey = d.flat[0].2.clone();
        assert!(hey != blank);
        // Tapped again: changed as a whole step.
        assert_eq!(d.text_at(130.0, 150.0), Some(2));
        assert_eq!(d.text_at(700.0, 500.0), None);
        d.text_begin(Some(2), text("")).unwrap();
        d.text_set(Text { size: 160.0, color: 0x0000FF, ..text("Hey you") });
        d.text_end();
        let you = d.flat[0].2.clone();
        d.undo();
        assert!(d.flat[0].2 == hey && d.layers[2].look.text.as_ref().unwrap().words == "Hey");
        d.undo();
        assert!(d.flat[0].2 == blank && d.layers.len() == 2);
        d.redo();
        d.redo();
        assert!(d.flat[0].2 == you && !d.can_redo());
        // Opened and left as it was: no step.
        d.text_begin(Some(2), text("")).unwrap();
        d.text_end();
        d.undo();
        assert!(d.flat[0].2 == hey);
        // Everything rubbed out: the layer goes, and comes back.
        d.text_begin(Some(2), text("")).unwrap();
        d.text_set(text("  "));
        d.text_end();
        assert!(d.layers.len() == 2 && d.flat[0].2 == blank);
        d.undo();
        assert!(d.layers.len() == 3 && d.flat[0].2 == hey);
        // Nothing typed at all leaves nothing.
        d.text_begin(None, text("")).unwrap();
        d.text_end();
        assert_eq!(d.layers.len(), 3);
    }

    #[test]
    fn moved_text_stays_text_painted_does_not() {
        let mut d = Doc::blank(900, 600, 0xFFFFFF);
        d.text_begin(None, text("Hey")).unwrap();
        d.shift(150, 40);
        assert_eq!(d.text_at(280.0, 190.0), Some(2));
        assert_eq!(d.layers[2].look.text.as_ref().unwrap().x, 250.0);
        d.undo();
        assert_eq!((d.text_at(280.0, 230.0), d.text_at(130.0, 150.0)), (None, Some(2)));
        // Saved and opened again it can still be changed.
        let e = crate::ora::read(&crate::ora::write(&d)).unwrap();
        assert_eq!((e.text_at(130.0, 150.0), &e.layers[2].look), (Some(2), &d.layers[2].look));
        d.crop_for_test(Area::new(50, 50, 600, 500));
        assert_eq!(d.text_at(80.0, 100.0), Some(2));
        d.undo();
        d.stroke_begin(0, 255, false);
        d.dab(130.0, 150.0, 10.0, &crate::brush::Tip::new(10.0, 1.0), 256);
        d.stroke_end();
        assert_eq!(d.text_at(130.0, 150.0), None);
        d.undo();
        assert_eq!(d.text_at(130.0, 150.0), Some(2));
    }

    impl Doc {
        fn crop_for_test(&mut self, to: Area) {
            self.reshape(Shape::Crop { angle: 0.0, to }).unwrap();
        }
    }
}
