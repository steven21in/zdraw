//! The picture: layers in tiles, each with a blend mode, an opacity and perhaps a
//! mask; strokes with undo; and the flattened picture with its half-size copies.
//!
//! Pixels are 0xAARRGGBB with the colours already multiplied by alpha. A tile that
//! holds nothing isn't stored; a missing mask tile hides nothing. A stroke keeps how
//! much of its paint each pixel got (`mask`) and the tiles as they were before it, so
//! overlapping dabs never go over the stroke's opacity, and undo has its tiles ready.
//!
//! A layer can be an adjustment instead: no pixels, but settings that change the colours
//! of what is below. And layers can reach past the picture's edges (after a crop): the
//! picture is a frame on them, its top left always at a tile's corner.

mod figure;
pub mod fine;
mod retouch;
mod select;
mod shift;
mod words;

pub use figure::{Figure, Form, Gradient};
pub use retouch::Ink;
pub use select::{FEATHER, Join, Patch, Selection};

use crate::adjust::{Adjust, Kind};
use crate::blend::{Mode, blend};
use crate::file::Picture;
use crate::raster::{Raster, Shape};
use crate::text::Text;
use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

pub const T: usize = 256;
/// Largest picture (pixels): what the flattened copies and a layer need stays well
/// inside a program's 3 GiB.
pub const MAX_PIXELS: usize = 64_000_000;
/// Undo keeps at most this much (bytes of tiles); the oldest steps go first.
pub const UNDO_BYTES: usize = 384 << 20;
/// Layers may hold this much together before no more is added (a program gets 3 GiB,
/// and saving and undo need their share).
pub const LAYER_BYTES: usize = 1200 << 20;
pub const MAX_LAYERS: usize = 60;

/// The bottom layer, and the empty one above it, of a new picture.
pub const BASE: usize = 0;
pub const PAINT: usize = 1;

pub type Tile = Box<[u32]>;
/// How much of the layer shows: 255 all, 0 nothing.
pub type MaskTile = Box<[u8]>;
type Dabs = Box<[u16]>;

/// A rectangle in pixels, x1 and y1 just outside.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl Area {
    pub const EMPTY: Area = Area { x0: i32::MAX, y0: i32::MAX, x1: i32::MIN, y1: i32::MIN };
    pub fn new(x0: i32, y0: i32, x1: i32, y1: i32) -> Area {
        Area { x0, y0, x1, y1 }
    }
    pub fn empty(&self) -> bool {
        self.x0 >= self.x1 || self.y0 >= self.y1
    }
    pub fn and(self, o: Area) -> Area {
        Area { x0: self.x0.max(o.x0), y0: self.y0.max(o.y0), x1: self.x1.min(o.x1), y1: self.y1.min(o.y1) }
    }
    pub fn or(self, o: Area) -> Area {
        if self.empty() {
            return o;
        }
        if o.empty() {
            return self;
        }
        Area { x0: self.x0.min(o.x0), y0: self.y0.min(o.y0), x1: self.x1.max(o.x1), y1: self.y1.max(o.y1) }
    }
}

#[derive(Clone)]
pub struct Layer {
    pub tiles: Vec<Option<Tile>>,
    /// What rounding left out of its pixels (see `fine`); empty: nothing.
    fine: Vec<Option<Tile>>,
    pub mask: Option<Vec<Option<MaskTile>>>,
    pub visible: bool,
    pub look: Look,
    /// The selection its mask was made from (`Selection::id`; 0: none).
    from: u32,
}

/// What one undo step can change about a layer besides its pixels.
#[derive(Clone, PartialEq, Debug)]
pub struct Look {
    pub name: String,
    pub mode: Mode,
    /// 0..=255
    pub opacity: u8,
    pub locked: bool,
    /// It has no pixels: it changes the colours below it.
    pub adjust: Option<Box<Adjust>>,
    /// Its pixels are this text (as long as nothing was painted over it).
    pub text: Option<Box<Text>>,
}

impl Look {
    pub fn plain(name: &str) -> Look {
        Look { name: String::from(name), mode: Mode::Normal, opacity: 255, locked: false, adjust: None, text: None }
    }
}

/// The tiles all layers have, seen from the picture's top left corner.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Field {
    /// What the layers can hold; at least the picture.
    hold: Area,
    /// Tiles across, and in all.
    tw: usize,
    n: usize,
    /// Tiles left of the picture and above it.
    left: usize,
    above: usize,
}

impl Field {
    fn new(hold: Area) -> Field {
        let t = T as i32;
        let (left, above) = ((-hold.x0 + t - 1) / t, (-hold.y0 + t - 1) / t);
        let tw = (left + (hold.x1 + t - 1) / t) as usize;
        Field { hold, tw, n: tw * (above + (hold.y1 + t - 1) / t) as usize, left: left as usize, above: above as usize }
    }

    /// Tile `k`'s top left corner in the picture.
    fn corner(&self, k: usize) -> (i32, i32) {
        (((k % self.tw) as i32 - self.left as i32) * T as i32, ((k / self.tw) as i32 - self.above as i32) * T as i32)
    }

    /// The tiles `a` touches, with the part of each in the tile's own coordinates.
    fn tiles_in(&self, a: Area) -> Vec<(usize, Area)> {
        let a = a.and(self.hold);
        let mut out = Vec::new();
        if a.empty() {
            return out;
        }
        let t = T as i32;
        for ty in a.y0.div_euclid(t)..=(a.y1 - 1).div_euclid(t) {
            for tx in a.x0.div_euclid(t)..=(a.x1 - 1).div_euclid(t) {
                let r = Area::new((a.x0 - tx * t).max(0), (a.y0 - ty * t).max(0), (a.x1 - tx * t).min(t), (a.y1 - ty * t).min(t));
                out.push(((ty + self.above as i32) as usize * self.tw + (tx + self.left as i32) as usize, r));
            }
        }
        out
    }

    /// The tile and the place in it of a picture point (inside `hold`).
    fn at(&self, x: i32, y: i32) -> (usize, usize) {
        let (x, y) = ((x + (self.left * T) as i32) as usize, (y + (self.above * T) as i32) as usize);
        (y / T * self.tw + x / T, y % T * T + x % T)
    }

    /// Cut a block of pixels into tiles; empty ones are left out.
    fn cut(&self, r: &Raster) -> Vec<Option<Tile>> {
        let mut out: Vec<Option<Tile>> = (0..self.n).map(|_| None).collect();
        for (k, a) in self.tiles_in(Area::new(r.x, r.y, r.x + r.w as i32, r.y + r.h as i32)) {
            let (tx, ty) = self.corner(k);
            let mut t = vec![0u32; T * T].into_boxed_slice();
            for y in a.y0..a.y1 {
                let from = (ty + y - r.y) as usize * r.w + (tx + a.x0 - r.x) as usize;
                let n = (a.x1 - a.x0) as usize;
                t[y as usize * T + a.x0 as usize..][..n].copy_from_slice(&r.px[from..from + n]);
            }
            if t.iter().any(|&p| p != 0) {
                out[k] = Some(t);
            }
        }
        out
    }

    /// The tiles that are there, as one block; `f(tile, place)` gives a pixel.
    fn lift(&self, there: impl Fn(usize) -> bool, f: impl Fn(usize, usize) -> u32) -> Raster {
        let mut a = Area::EMPTY;
        for k in (0..self.n).filter(|&k| there(k)) {
            let (x, y) = self.corner(k);
            a = a.or(Area::new(x, y, x + T as i32, y + T as i32).and(self.hold));
        }
        if a.empty() {
            return Raster { x: 0, y: 0, w: 0, h: 0, px: Vec::new() };
        }
        let mut r = Raster { x: a.x0, y: a.y0, w: (a.x1 - a.x0) as usize, h: (a.y1 - a.y0) as usize, px: Vec::new() };
        r.px.resize(r.w * r.h, 0);
        for (k, b) in self.tiles_in(a).into_iter().filter(|t| there(t.0)) {
            let (tx, ty) = self.corner(k);
            for y in b.y0..b.y1 {
                let to = (ty + y - r.y) as usize * r.w + (tx - r.x + b.x0) as usize;
                for (i, x) in (b.x0..b.x1).enumerate() {
                    r.px[to + i] = f(k, y as usize * T + x as usize);
                }
            }
        }
        r
    }
}

impl Layer {
    fn new(tiles: usize, name: String) -> Layer {
        Layer { tiles: (0..tiles).map(|_| None).collect(), fine: Vec::new(), mask: None, visible: true, from: 0, look: Look { name, ..Look::plain("") } }
    }

    fn bytes(&self) -> usize {
        let m = self.mask.as_ref().map_or(0, |m| m.iter().flatten().count());
        self.tiles.iter().chain(&self.fine).flatten().count() * T * T * 4 + m * T * T
    }

    /// The layer with nothing but its pixels: they show as they are.
    fn plain(&self) -> bool {
        self.look.mode == Mode::Normal && self.look.opacity == 255 && self.mask.is_none()
    }
}

/// One undo step. Doing it (`Doc::swap`) turns it into the step that takes it back.
enum Step {
    Tiles { layer: usize, tiles: Vec<(usize, Option<Tile>)> },
    /// What goes with the pixels, see `Layer::fine`.
    Fine { layer: usize, tiles: Vec<(usize, Option<Tile>)> },
    MaskTiles { layer: usize, tiles: Vec<(usize, Option<MaskTile>)> },
    Look { layer: usize, look: Look },
    /// The whole mask, there or not.
    Mask { layer: usize, mask: Option<Vec<Option<MaskTile>>> },
    /// Some: put this layer in at `at`. None: take that one out.
    Layer { at: usize, layer: Option<Layer> },
    Move { from: usize, to: usize },
    Select(Option<Box<Selection>>),
    /// The layers' tiles reach this far.
    Field(Field),
    /// Everything, after a change of the picture's shape.
    Whole { w: usize, h: usize, field: Field, layers: Vec<Layer> },
    /// One after another.
    Many(Vec<Step>),
}

impl Step {
    fn bytes(&self) -> usize {
        64 + match self {
            Step::Tiles { tiles, .. } | Step::Fine { tiles, .. } => tiles.iter().filter(|t| t.1.is_some()).count() * T * T * 4,
            Step::MaskTiles { tiles, .. } => tiles.iter().filter(|t| t.1.is_some()).count() * T * T,
            Step::Mask { mask: Some(m), .. } => m.iter().flatten().count() * T * T,
            Step::Layer { layer: Some(l), .. } => l.bytes(),
            Step::Whole { layers, .. } => layers.iter().map(Layer::bytes).sum(),
            Step::Select(Some(s)) => s.bytes(),
            Step::Many(v) => v.iter().map(Step::bytes).sum(),
            _ => 0,
        }
    }
}

struct Stroke {
    layer: usize,
    /// It paints on the layer's mask: the brush hides, the eraser shows again.
    on_mask: bool,
    color: u32,
    opacity: u32,
    erase: bool,
    ink: Ink,
    /// The brush's width.
    size: f32,
    /// The layer was made for this stroke.
    fresh: bool,
    /// The picture up to this layer as it was before, and what a retouching tool makes
    /// of it, tile by tile as needed.
    base: BTreeMap<usize, Tile>,
    made: BTreeMap<usize, Tile>,
    mask: BTreeMap<usize, Dabs>,
    /// Tiles of it that are the same all over (figures).
    even: BTreeMap<usize, u16>,
    before: BTreeMap<usize, Option<Tile>>,
    before_mask: BTreeMap<usize, Option<MaskTile>>,
    /// Changed since the layer was last worked out, per tile (tile coordinates).
    pending: BTreeMap<usize, Area>,
}

/// While a slider moves: the layers' visible part at the size it is shown, so each
/// step only mixes those pixels.
struct Preview {
    /// Which of `Doc::flat` it draws, and the part of it.
    level: usize,
    area: Area,
    /// Everything below the changing layer, mixed already.
    under: Vec<u32>,
    /// That layer and those above it: pixels with the mask, without the opacity.
    layers: Vec<(usize, Vec<u32>)>,
}

pub struct Doc {
    pub w: usize,
    pub h: usize,
    field: Field,
    /// From the bottom up; never empty.
    pub layers: Vec<Layer>,
    /// The layer in use, and whether its mask is painted on instead of its pixels.
    pub active: usize,
    pub on_mask: bool,
    /// The flattened picture, then half, quarter... size.
    pub flat: Vec<(usize, usize, Vec<u32>)>,
    undo: Vec<Step>,
    redo: Vec<Step>,
    stroke: Option<Stroke>,
    preview: Option<Preview>,
    /// The active layer's look before a slider started changing it.
    look_was: Option<Look>,
    /// The slider made that layer: which one was in use before, and `dirty`.
    look_new: Option<(usize, bool)>,
    /// What is selected; the last id given, and the edge for the next one.
    sel: Option<Box<Selection>>,
    sel_id: u32,
    feather: u8,
    /// The layer in use was chosen by hand since the selection last changed.
    pub picked: bool,
    /// How far the layer in use is being moved.
    moving: Option<(i32, i32)>,
    /// The text being typed.
    typing: Option<words::Typing>,
    /// Changed since it was opened or saved.
    pub dirty: bool,
}

/// All four channels of `p` times `k` / 255.
#[inline(always)]
pub fn scale(p: u32, k: u32) -> u32 {
    let rb = (p & 0xFF00FF) * k + 0x800080;
    let ag = (p >> 8 & 0xFF00FF) * k + 0x800080;
    let rb = (rb + (rb >> 8 & 0xFF00FF)) >> 8 & 0xFF00FF;
    let ag = (ag + (ag >> 8 & 0xFF00FF)) & 0xFF00FF00;
    rb | ag
}

/// Premultiplied `top` over `under`.
#[inline(always)]
pub fn over(top: u32, under: u32) -> u32 {
    match top >> 24 {
        0 => under,
        255 => top,
        a => top + scale(under, 255 - a),
    }
}

/// `x` / 255, rounded (x up to 65025).
#[inline(always)]
fn div(x: u32) -> u32 {
    (x + 128 + (x + 128 >> 8)) >> 8
}

/// `a` (up to 65535) times `k` / 255.
#[inline(always)]
fn part(a: u32, k: u32) -> u32 {
    (a * k + 127) / 255
}

/// What shows where nothing is (all layers hidden or empty): a grey checkerboard.
pub fn checker(x: usize, y: usize) -> u32 {
    if (x >> 4 ^ y >> 4) & 1 == 0 { 0xFFFF_FFFF } else { 0xFFD6_D9DF }
}

fn checkered(out: &mut [u32], x: usize, y: usize) {
    for (i, o) in out.iter_mut().enumerate() {
        if *o >> 24 != 255 {
            *o = over(*o, checker(x + i, y));
        }
    }
}

/// One row of a layer onto what is below it. `show`: the mask's row.
fn mix_row(out: &mut [u32], src: &[u32], show: Option<&[u8]>, look: &Look) {
    let (mode, op) = (look.mode, look.opacity as u32);
    match show {
        None if op == 255 && mode == Mode::Normal => {
            for (o, &p) in out.iter_mut().zip(src) {
                *o = over(p, *o);
            }
        }
        None => {
            for (o, &p) in out.iter_mut().zip(src) {
                if p != 0 {
                    *o = blend(mode, scale(p, op), *o);
                }
            }
        }
        Some(m) => {
            for ((o, &p), &m) in out.iter_mut().zip(src).zip(m) {
                if p != 0 && m != 0 {
                    *o = blend(mode, scale(p, div(op * m as u32)), *o);
                }
            }
        }
    }
}

/// Room for the flattened picture and its smaller copies.
fn copies(w: usize, h: usize) -> Vec<(usize, usize, Vec<u32>)> {
    let mut flat = vec![(w, h, vec![0u32; w * h])];
    let (mut lw, mut lh) = (w, h);
    while lw.max(lh) > 512 {
        (lw, lh) = (lw.div_ceil(2), lh.div_ceil(2));
        flat.push((lw, lh, vec![0u32; lw * lh]));
    }
    flat
}

/// Row `y` of tile `k`, from `x0` on: `layers` together, see-through where there is
/// nothing.
fn compose(layers: &[Layer], k: usize, y: usize, x0: usize, out: &mut [u32]) {
    if fine::wanted(layers, k) {
        let mut row = [fine::from_numbers([0.0; 4]); T];
        let row = &mut row[..out.len()];
        fine::compose_wide(layers, k, y, x0, row);
        out.iter_mut().zip(row).for_each(|(o, v)| *o = fine::narrow(*v));
        return;
    }
    let at = y * T + x0..y * T + x0 + out.len();
    let mut fresh = true;
    for l in layers.iter().filter(|l| l.visible) {
        let show = l.mask.as_ref().and_then(|m| m[k].as_ref()).map(|m| &m[at.clone()]);
        if let Some(a) = &l.look.adjust {
            if !fresh {
                adjust_row(out, a, show, &l.look);
            }
            continue;
        }
        let Some(t) = &l.tiles[k] else { continue };
        if fresh && l.plain() {
            out.copy_from_slice(&t[at.clone()]);
        } else {
            if fresh {
                out.fill(0);
            }
            mix_row(out, &t[at.clone()], show, &l.look);
        }
        fresh = false;
    }
    if fresh {
        out.fill(0);
    }
}

fn adjust_row(out: &mut [u32], a: &Adjust, show: Option<&[u8]>, look: &Look) {
    let op = look.opacity as u32;
    match show {
        None => a.row(out, look, |_| op),
        Some(m) => a.row(out, look, |i| div(op * m[i] as u32)),
    }
}

/// A layer's part of a slider's preview onto what is below (see `Doc::smaller`).
fn preview_row(out: &mut [u32], src: &[u32], look: &Look) {
    match &look.adjust {
        Some(a) => a.row(out, look, |i| div(look.opacity as u32 * (src[i] >> 24))),
        None => mix_row(out, src, None, look),
    }
}

impl Doc {
    fn empty(w: usize, h: usize) -> Doc {
        let field = Field::new(Area::new(0, 0, w as i32, h as i32));
        let layers = vec![Layer::new(field.n, String::from("Paper"))];
        let flat = copies(w, h);
        Doc { w, h, field, layers, active: 0, on_mask: false, flat, undo: Vec::new(), redo: Vec::new(), stroke: None, preview: None, look_was: None, look_new: None, sel: None, sel_id: 0, feather: 0, picked: false, moving: None, typing: None, dirty: false }
    }

    /// The empty layer to paint on, over a locked bottom layer.
    fn ready(mut self) -> Doc {
        self.layers[BASE].look.locked = true;
        self.layers.push(Layer::new(self.field.n, String::from("Paint")));
        self.active = PAINT;
        self.flatten(self.all());
        self
    }

    /// An empty sheet of one colour.
    pub fn blank(w: usize, h: usize, color: u32) -> Doc {
        let mut d = Doc::empty(w, h);
        for t in &mut d.layers[BASE].tiles {
            *t = Some(vec![color | 0xFF00_0000; T * T].into_boxed_slice());
        }
        d.ready()
    }

    /// A photo: `px` are 0xAARRGGBB, not multiplied by alpha.
    pub fn from_pixels(w: usize, h: usize, px: &[u32]) -> Doc {
        Doc::photo(w, h, px, &[])
    }

    pub fn from_picture(p: &Picture) -> Doc {
        Doc::photo(p.w, p.h, &p.px, &p.fine)
    }

    fn photo(w: usize, h: usize, px: &[u32], fine: &[u32]) -> Doc {
        let mut d = Doc::empty(w, h);
        d.layers[BASE].look.name = String::from("Photo");
        d.put(BASE, w, h, px, 0, 0);
        d.put_fine(BASE, w, h, px, fine, 0, 0);
        d.ready()
    }

    /// A picture to be filled by `load_layer`, from the bottom up, then `loaded`. Its
    /// layers may reach as far as `hold`.
    pub fn for_layers(w: usize, h: usize, hold: Area) -> Doc {
        let mut d = Doc::empty(w, h);
        d.field = Field::new(d.all().or(hold));
        d.layers.clear();
        d
    }

    /// Put a layer on top, its picture's top left at (x, y).
    pub fn load_layer(&mut self, look: Look, visible: bool, p: &Picture, x: i32, y: i32) {
        let mut l = Layer::new(self.field.n, String::new());
        (l.look, l.visible) = (look, visible);
        self.layers.push(l);
        let k = self.layers.len() - 1;
        self.put(k, p.w, p.h, &p.px, x, y);
        self.put_fine(k, p.w, p.h, &p.px, &p.fine, x, y);
        for t in &mut self.layers[k].tiles {
            if t.as_ref().is_some_and(|t| t.iter().all(|&p| p == 0)) {
                *t = None;
            }
        }
    }

    /// The top layer's mask: how much of it shows at each place.
    pub fn load_mask(&mut self, show: impl Fn(i32, i32) -> u8) {
        let mut m: Vec<Option<MaskTile>> = (0..self.field.n).map(|_| None).collect();
        for (k, r) in self.field.tiles_in(self.field.hold) {
            let (tx, ty) = self.field.corner(k);
            let mut t = vec![255u8; T * T].into_boxed_slice();
            for yy in r.y0..r.y1 {
                for xx in r.x0..r.x1 {
                    t[yy as usize * T + xx as usize] = show(tx + xx, ty + yy);
                }
            }
            if t.iter().any(|&v| v != 255) {
                m[k] = Some(t);
            }
        }
        if let Some(l) = self.layers.last_mut() {
            l.mask = Some(m);
        }
    }

    pub fn loaded(mut self, active: usize) -> Doc {
        if self.layers.is_empty() {
            self.layers.push(Layer::new(self.field.n, String::from("Layer 1")));
        }
        self.select(active, false);
        self.flatten(self.all());
        self
    }

    pub fn all(&self) -> Area {
        Area::new(0, 0, self.w as i32, self.h as i32)
    }

    /// What `put` rounded off a picture on an empty layer (`fine`: as `Picture` has it).
    fn put_fine(&mut self, l: usize, w: usize, h: usize, px: &[u32], fine: &[u32], x: i32, y: i32) {
        if fine.len() < w * h || fine.is_empty() {
            return;
        }
        self.layers[l].fine.resize_with(self.field.n, || None);
        let a = Area::new(x, y, x.saturating_add(w as i32), y.saturating_add(h as i32));
        for (k, r) in self.field.tiles_in(a) {
            let (tx, ty) = self.field.corner(k);
            let Some(t) = &mut self.layers[l].tiles[k] else { continue };
            let mut f = vec![0u32; T * T].into_boxed_slice();
            for yy in r.y0..r.y1 {
                let from = ((ty + yy - y) as usize) * w + (tx + r.x0 - x) as usize;
                for (i, x) in (yy as usize * T + r.x0 as usize..yy as usize * T + r.x1 as usize).enumerate() {
                    let (p, rest) = (px[from + i], fine[from + i]);
                    if p >> 24 == 255 {
                        f[x] = rest;
                    } else {
                        let k = (p >> 24) as f32 / 255.0;
                        let [b, g, r, _] = fine::numbers(fine::wide(p | 0xFF00_0000, rest));
                        (t[x], f[x]) = fine::parts(fine::from_numbers([b * k, g * k, r * k, (p >> 24) as f32]));
                    }
                }
            }
            self.layers[l].fine[k] = Some(f);
        }
    }

    /// Draw a picture over layer `l` with its top left at (x, y).
    fn put(&mut self, l: usize, w: usize, h: usize, px: &[u32], x: i32, y: i32) {
        let a = Area::new(x, y, x.saturating_add(w as i32), y.saturating_add(h as i32));
        for (k, r) in self.field.tiles_in(a) {
            let (tx, ty) = self.field.corner(k);
            let t = self.layers[l].tiles[k].get_or_insert_with(|| vec![0u32; T * T].into_boxed_slice());
            for yy in r.y0..r.y1 {
                let from = ((ty + yy - y) as usize) * w + (tx + r.x0 - x) as usize;
                let row = &mut t[yy as usize * T + r.x0 as usize..yy as usize * T + r.x1 as usize];
                for (o, &p) in row.iter_mut().zip(&px[from..]) {
                    let al = p >> 24;
                    *o = over(if al == 255 { p } else { scale(p | 0xFF00_0000, al) }, *o);
                }
            }
        }
    }

    /// The tiles of the picture that `a` touches (see `Field::tiles_in`).
    fn tiles_in(&self, a: Area) -> Vec<(usize, Area)> {
        self.field.tiles_in(a.and(self.all()))
    }

    // ---- strokes ----

    /// Why the layer in use can't be painted on now.
    pub fn refuses(&self) -> Option<&'static str> {
        let l = &self.layers[self.active];
        if !l.visible {
            Some("This layer is hidden. Tap its eye to show it.")
        } else if l.look.adjust.is_some() && !self.on_mask {
            Some("This layer only changes colours. Give it a mask to paint on, or pick another layer.")
        } else if l.look.locked && !self.on_mask {
            Some("This layer is locked. Tap the lock under the layers to open it.")
        } else if self.full() {
            Some("The layers use all of Draw's memory. Merge or delete one first.")
        } else {
            None
        }
    }

    /// The layers hold as much as they may.
    pub fn full(&self) -> bool {
        self.layers.iter().map(Layer::bytes).sum::<usize>() >= LAYER_BYTES
    }

    pub fn stroke_begin(&mut self, color: u32, opacity: u32, erase: bool) {
        self.settle();
        let on_mask = self.on_mask && self.layers[self.active].mask.is_some();
        self.stroke = Some(Stroke {
            layer: self.active,
            on_mask,
            color: color & 0xFF_FFFF,
            opacity: opacity.min(255),
            erase,
            ink: Ink::Paint,
            size: 0.0,
            fresh: false,
            base: BTreeMap::new(),
            made: BTreeMap::new(),
            mask: BTreeMap::new(),
            even: BTreeMap::new(),
            before: BTreeMap::new(),
            before_mask: BTreeMap::new(),
            pending: BTreeMap::new(),
        });
    }

    pub fn stroking(&self) -> bool {
        self.stroke.is_some()
    }

    /// One dab of the brush centred on (cx, cy): `tip` says how strong it is by the
    /// squared distance from the centre (see `brush::Tip`), `flow` is 0..=256.
    pub fn dab(&mut self, cx: f32, cy: f32, r: f32, tip: &crate::brush::Tip, flow: u32) {
        let reach = r + 1.0;
        let inv = crate::brush::STEPS as f32 / (reach * reach);
        self.dab_rows(cx, cy, reach, |row, x, y| {
            let (dy, ox) = (y as f32 + 0.5 - cy, x as f32 + 0.5 - cx);
            let d2y = dy * dy;
            for (i, v) in row.iter_mut().enumerate() {
                let dx = i as f32 + ox;
                let q = ((dx * dx + d2y) * inv) as usize;
                if q < crate::brush::STEPS {
                    let add = tip.0[q] as u32 * flow >> 8;
                    *v = (*v as u32 + ((65535 - *v as u32) * add >> 16)) as u16;
                }
            }
        });
    }

    /// Hands `f` each piece of a row of the stroke's strength within `reach` of (cx, cy),
    /// with the picture point it begins at.
    pub fn dab_rows(&mut self, cx: f32, cy: f32, reach: f32, mut f: impl FnMut(&mut [u16], i32, i32)) {
        let a = Area::new(libm::floorf(cx - reach) as i32, libm::floorf(cy - reach) as i32, libm::ceilf(cx + reach) as i32 + 1, libm::ceilf(cy + reach) as i32 + 1);
        for (k, r) in self.tiles_in(a) {
            let (tx, ty) = self.field.corner(k);
            let Some(m) = self.stroke_tile(k, r) else { continue };
            for y in r.y0..r.y1 {
                f(&mut m[y as usize * T + r.x0 as usize..y as usize * T + r.x1 as usize], tx + r.x0, ty + y);
            }
        }
    }

    /// Tile `k` of the stroke's strength, its part `r` about to change. None: painting
    /// there changes nothing.
    fn stroke_tile(&mut self, k: usize, r: Area) -> Option<&mut Dabs> {
        let s = self.stroke.as_mut()?;
        let layer = &self.layers[s.layer];
        // (Erasing where there is nothing to rub out keeps nothing.)
        if s.on_mask {
            let m = layer.mask.as_ref()?;
            if s.erase && m[k].is_none() && !s.before_mask.contains_key(&k) {
                return None;
            }
            s.before_mask.entry(k).or_insert_with(|| m[k].clone());
        } else {
            if s.erase && layer.tiles[k].is_none() && !s.before.contains_key(&k) {
                return None;
            }
            s.before.entry(k).or_insert_with(|| layer.tiles[k].clone());
        }
        let p = s.pending.entry(k).or_insert(Area::EMPTY);
        *p = p.or(r);
        Some(s.mask.entry(k).or_insert_with(|| vec![0u16; T * T].into_boxed_slice()))
    }

    /// Work out the layer and the flattened picture where dabs went since the last
    /// call. Returns the part of the picture that changed.
    pub fn stroke_apply(&mut self) -> Area {
        let mut changed = Area::EMPTY;
        let field = self.field;
        let mut parts = Vec::new();
        let Some(mut s) = self.stroke.take() else { return changed };
        let col = s.color;
        let pending = core::mem::take(&mut s.pending);
        for &k in pending.keys() {
            self.make(&mut s, k);
        }
        let (w, sel) = (self.w, self.sel.as_ref().map(|s| s.px()));
        let layer = &mut self.layers[s.layer];
        for (k, r) in pending {
            let mask = &s.mask[&k];
            let (n, at) = ((r.x1 - r.x0) as usize, r.x0 as usize);
            let (tx, ty) = field.corner(k);
            parts.push(Area::new(tx + r.x0, ty + r.y0, tx + r.x1, ty + r.y1));
            // How much of a pixel's paint the selection lets through, in 255ths.
            let keep = |i: usize| sel.map_or(255, |s| s[(ty as usize + i / T) * w + tx as usize + i % T] as u32);
            if s.on_mask {
                let before = s.before_mask[&k].as_deref();
                let Some(out) = layer.mask.as_mut().map(|m| m[k].get_or_insert_with(|| vec![255u8; T * T].into_boxed_slice())) else { continue };
                let want = if s.erase { 255 } else { 0 };
                for y in r.y0 as usize..r.y1 as usize {
                    for i in y * T + at..y * T + at + n {
                        let a = part(mask[i] as u32 * s.opacity * 257 / 65535, keep(i));
                        let b = before.map_or(255, |b| b[i]) as u32;
                        out[i] = ((want * a + b * (65535 - a) + 32768) >> 16) as u8;
                    }
                }
                continue;
            }
            let (before, made) = (s.before[&k].as_deref(), s.made.get(&k));
            let out = layer.tiles[k].get_or_insert_with(|| vec![0u32; T * T].into_boxed_slice());
            for y in r.y0 as usize..r.y1 as usize {
                let m = &mask[y * T + at..y * T + at + n];
                let o = &mut out[y * T + at..y * T + at + n];
                for i in 0..n {
                    let b = before.map_or(0, |b| b[y * T + at + i]);
                    if m[i] == 0 {
                        o[i] = b;
                        continue;
                    }
                    let a = part(m[i] as u32 * s.opacity * 257 / 65535, keep(y * T + at + i)); // 0..=65535
                    if let Some(p) = made {
                        // (Where it is see-through, what was there stays.)
                        let p = p[y * T + at + i];
                        let na = 65535 - part(a, p >> 24);
                        let mix = |sh: u32| ((p >> sh & 0xFF) * a + (b >> sh & 0xFF) * na + 32768 >> 16) << sh;
                        o[i] = mix(24) | mix(16) | mix(8) | mix(0);
                        continue;
                    }
                    let na = 65535 - a;
                    let mix = |sh: u32, c: u32| ((c * a + (b >> sh & 0xFF) * na + 32768) >> 16) << sh;
                    o[i] = if s.erase {
                        mix(24, 0) | mix(16, 0) | mix(8, 0) | mix(0, 0)
                    } else {
                        mix(24, 255) | mix(16, col >> 16 & 0xFF) | mix(8, col >> 8 & 0xFF) | mix(0, col & 0xFF)
                    };
                }
            }
        }
        self.stroke = Some(s);
        for a in parts {
            self.flatten(a);
            changed = changed.or(a);
        }
        changed
    }

    fn stroke_step(s: Stroke) -> Option<Step> {
        if s.on_mask {
            (!s.before_mask.is_empty()).then(|| Step::MaskTiles { layer: s.layer, tiles: s.before_mask.into_iter().collect() })
        } else {
            (!s.before.is_empty()).then(|| Step::Tiles { layer: s.layer, tiles: s.before.into_iter().collect() })
        }
    }

    /// Finish the stroke: it becomes one undo step.
    pub fn stroke_end(&mut self) -> Area {
        let a = self.stroke_apply().or(self.heal());
        let Some(s) = self.stroke.take() else { return a };
        let fresh = s.fresh;
        if let Some(step) = Doc::stroke_step(s) {
            self.push(step);
            if fresh {
                self.join();
            }
        }
        a
    }

    /// Take the stroke back (a second finger came down: it was a pinch).
    pub fn stroke_cancel(&mut self) -> Area {
        let Some(s) = self.stroke.take() else { return Area::EMPTY };
        let fresh = s.fresh;
        let a = Doc::stroke_step(s).map_or(Area::EMPTY, |mut s| self.swap(&mut s));
        if let Some(mut layer) = fresh.then(|| self.undo.pop()).flatten() {
            self.swap(&mut layer);
        }
        a
    }

    // ---- undo ----

    fn push(&mut self, s: Step) {
        self.redo.clear();
        self.undo.push(s);
        self.dirty = true;
        let mut total: usize = self.undo.iter().map(Step::bytes).sum();
        while total > UNDO_BYTES && self.undo.len() > 1 {
            total -= self.undo.remove(0).bytes();
        }
    }

    /// The last two steps become one.
    fn join(&mut self) {
        if self.undo.len() > 1 {
            let last = self.undo.pop();
            let first = self.undo.pop();
            self.undo.push(Step::Many(last.into_iter().chain(first).collect()));
        }
    }

    /// Finish what is under way: a stroke, a slider.
    fn settle(&mut self) {
        self.stroke_end();
        self.shift_end();
        self.look_end();
        self.text_end();
    }

    /// Do a step now, as one that can be undone.
    fn run(&mut self, mut s: Step) -> Area {
        self.settle();
        let a = self.swap(&mut s);
        self.push(s);
        a
    }

    /// Exchange what the step holds with the picture's.
    fn swap(&mut self, s: &mut Step) -> Area {
        let mut parts = Vec::new();
        self.exchange(s, &mut parts);
        let mut changed = Area::EMPTY;
        if parts.iter().any(|a| *a == self.all()) {
            parts = vec![self.all()];
        }
        for a in parts {
            self.flatten(a);
            changed = changed.or(a);
        }
        if self.active >= self.layers.len() {
            self.active = self.layers.len() - 1;
        }
        self.on_mask = self.layers[self.active].mask.is_some() && (self.on_mask || self.layers[self.active].look.adjust.is_some());
        changed
    }

    fn exchange(&mut self, s: &mut Step, parts: &mut Vec<Area>) {
        let (field, all) = (self.field, self.all());
        let place = |k: usize| {
            let (x, y) = field.corner(k);
            Area::new(x, y, x + T as i32, y + T as i32).and(all)
        };
        match s {
            Step::Tiles { layer, tiles } => {
                for (k, t) in tiles.iter_mut() {
                    core::mem::swap(&mut self.layers[*layer].tiles[*k], t);
                    parts.push(place(*k));
                }
                self.active = *layer;
            }
            Step::Fine { layer, tiles } => {
                let f = &mut self.layers[*layer].fine;
                f.resize_with(field.n, || None);
                for (k, t) in tiles.iter_mut() {
                    core::mem::swap(&mut f[*k], t);
                    parts.push(place(*k));
                }
            }
            Step::MaskTiles { layer, tiles } => {
                for (k, t) in tiles.iter_mut() {
                    if let Some(m) = self.layers[*layer].mask.as_mut() {
                        core::mem::swap(&mut m[*k], t);
                    }
                    parts.push(place(*k));
                }
                self.active = *layer;
            }
            Step::Look { layer, look } => {
                let l = &mut self.layers[*layer];
                if (l.look.mode, l.look.opacity, &l.look.adjust) != (look.mode, look.opacity, &look.adjust) {
                    parts.push(all);
                }
                core::mem::swap(&mut l.look, look);
                self.active = *layer;
            }
            Step::Mask { layer, mask } => {
                core::mem::swap(&mut self.layers[*layer].mask, mask);
                self.active = *layer;
                parts.push(all);
            }
            Step::Layer { at, layer } => {
                match layer.take() {
                    Some(l) => {
                        self.layers.insert(*at, l);
                        self.active = *at;
                    }
                    None => {
                        *layer = Some(self.layers.remove(*at));
                        self.active = at.saturating_sub(1);
                    }
                }
                parts.push(all);
            }
            Step::Move { from, to } => {
                let l = self.layers.remove(*from);
                self.layers.insert(*to, l);
                self.active = *to;
                core::mem::swap(from, to);
                parts.push(all);
            }
            Step::Whole { w, h, field, layers } => {
                core::mem::swap(&mut self.w, w);
                core::mem::swap(&mut self.h, h);
                core::mem::swap(&mut self.field, field);
                core::mem::swap(&mut self.layers, layers);
                self.flat.clear();
                self.flat = copies(self.w, self.h);
                parts.push(self.all());
            }
            Step::Select(s) => core::mem::swap(&mut self.sel, s),
            Step::Field(f) => *f = self.refield(*f),
            Step::Many(v) => {
                for s in v.iter_mut() {
                    self.exchange(s, parts);
                }
                v.reverse();
            }
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// False: there was nothing to undo.
    pub fn undo(&mut self) -> bool {
        self.settle();
        let Some(mut s) = self.undo.pop() else { return false };
        self.swap(&mut s);
        self.dirty |= !matches!(s, Step::Select(_));
        self.picked = false;
        self.redo.push(s);
        true
    }

    pub fn redo(&mut self) -> bool {
        self.settle();
        let Some(mut s) = self.redo.pop() else { return false };
        self.swap(&mut s);
        self.dirty |= !matches!(s, Step::Select(_));
        self.picked = false;
        self.undo.push(s);
        true
    }

    // ---- layers ----

    /// Use layer `l` (or its mask).
    pub fn select(&mut self, l: usize, mask: bool) {
        self.settle();
        self.active = l.min(self.layers.len() - 1);
        let l = &self.layers[self.active];
        self.on_mask = l.mask.is_some() && (mask || l.look.adjust.is_some());
        self.picked = true;
    }

    /// A name no layer has yet: "Layer 2"...
    fn free_name(&self) -> String {
        let mut n = self.layers.len();
        loop {
            let t = format!("Layer {n}");
            if self.layers.iter().all(|l| l.look.name != t) {
                return t;
            }
            n += 1;
        }
    }

    fn room(&self) -> Result<(), &'static str> {
        if self.layers.len() >= MAX_LAYERS {
            return Err("There are as many layers as Draw can hold.");
        }
        if self.full() {
            return Err("The layers use all of Draw's memory. Merge or delete one first.");
        }
        Ok(())
    }

    /// A new empty layer above the one in use.
    pub fn add_layer(&mut self) -> Result<(), &'static str> {
        self.room()?;
        let l = Layer::new(self.field.n, self.free_name());
        self.run(Step::Layer { at: self.active + 1, layer: Some(l) });
        Ok(())
    }

    /// A copy of the layer in use, above it.
    pub fn duplicate(&mut self) -> Result<(), &'static str> {
        self.settle();
        self.room()?;
        let mut l = self.layers[self.active].clone();
        l.look.name.push_str(" copy");
        l.look.locked = false;
        self.run(Step::Layer { at: self.active + 1, layer: Some(l) });
        Ok(())
    }

    pub fn delete_layer(&mut self) -> Result<(), &'static str> {
        if self.layers.len() == 1 {
            return Err("A picture needs at least one layer.");
        }
        if self.layers[self.active].look.locked {
            return Err("This layer is locked. Tap the lock under the layers to open it.");
        }
        self.run(Step::Layer { at: self.active, layer: None });
        Ok(())
    }

    /// Move the layer in use one place up or down. False: it is there already.
    pub fn shift_layer(&mut self, up: bool) -> bool {
        self.settle();
        let from = self.active;
        let to = if up { from + 1 } else { from.wrapping_sub(1) };
        if to >= self.layers.len() {
            return false;
        }
        self.run(Step::Move { from, to });
        true
    }

    /// Join the layer in use with the one below it. The joined layer keeps the lower
    /// one's place, name and blend mode.
    pub fn merge_down(&mut self) -> Result<(), &'static str> {
        self.settle();
        let at = self.active;
        if at == 0 {
            return Err("There is no layer below this one.");
        }
        let (low, top) = (&self.layers[at - 1], &self.layers[at]);
        if !low.visible || !top.visible {
            return Err("Show both layers first.");
        }
        if low.look.locked {
            return Err("The layer below is locked. Select it and open its lock first.");
        }
        if low.look.adjust.is_some() {
            return Err("The layer below only changes colours. Move one of them first.");
        }
        let (mut tiles, mut fines) = (Vec::new(), Vec::new());
        let as_is = low.mask.is_none() && low.look.opacity == 255;
        for k in 0..low.tiles.len() {
            let nothing = if top.look.adjust.is_some() { low.tiles[k].is_none() } else { top.tiles[k].is_none() && (as_is || low.tiles[k].is_none()) };
            if nothing {
                continue;
            }
            // (The lower one's own mode is for what lies under both.)
            let own = Look { mode: Mode::Normal, ..low.look.clone() };
            let mut t = vec![0u32; T * T].into_boxed_slice();
            if low.fine_tile(k).is_some() || top.fine_tile(k).is_some() {
                let mut f = t.clone();
                let mut row = [fine::from_numbers([0.0; 4]); T];
                for y in 0..T {
                    row.fill(fine::from_numbers([0.0; 4]));
                    fine::mix_wide(low, &own, k, y, 0, &mut row);
                    fine::mix_wide(top, &top.look, k, y, 0, &mut row);
                    for (i, v) in row.iter().enumerate() {
                        (t[y * T + i], f[y * T + i]) = fine::parts(*v);
                    }
                }
                tiles.push((k, Some(t)));
                fines.push((k, Some(f)));
                continue;
            }
            for y in 0..T {
                let row = &mut t[y * T..(y + 1) * T];
                for l in [low, top] {
                    let look = if core::ptr::eq(l, top) { &top.look } else { &own };
                    let show = l.mask.as_ref().and_then(|m| m[k].as_ref()).map(|m| &m[y * T..(y + 1) * T]);
                    if let Some(a) = &look.adjust {
                        adjust_row(row, a, show, look);
                    } else if let Some(p) = &l.tiles[k] {
                        mix_row(row, &p[y * T..(y + 1) * T], show, look);
                    }
                }
            }
            tiles.push((k, Some(t)));
        }
        let look = Look { opacity: 255, ..low.look.clone() };
        self.run(Step::Many(vec![
            Step::Layer { at, layer: None },
            Step::Tiles { layer: at - 1, tiles },
            Step::Fine { layer: at - 1, tiles: fines },
            Step::Mask { layer: at - 1, mask: None },
            Step::Look { layer: at - 1, look },
        ]));
        Ok(())
    }

    /// Change the name, mode or lock of the layer in use.
    pub fn set_look(&mut self, look: Look) {
        self.settle();
        if self.layers[self.active].look != look {
            self.run(Step::Look { layer: self.active, look });
        }
    }

    /// A mask that hides nothing yet, for the layer in use.
    pub fn add_mask(&mut self) {
        if self.layers[self.active].mask.is_none() {
            let n = self.field.n;
            self.run(Step::Mask { layer: self.active, mask: Some((0..n).map(|_| None).collect()) });
            self.on_mask = true;
        }
    }

    pub fn delete_mask(&mut self) {
        if self.layers[self.active].mask.is_some() {
            self.run(Step::Mask { layer: self.active, mask: None });
        }
    }

    /// Hide what shows and show what is hidden.
    pub fn invert_mask(&mut self) {
        self.settle();
        let Some(m) = &self.layers[self.active].mask else { return };
        let tiles = m
            .iter()
            .map(|t| match t {
                None => Some(vec![0u8; T * T].into_boxed_slice()),
                Some(t) if t.iter().all(|&v| v == 0) => None,
                Some(t) => Some(t.iter().map(|v| 255 - v).collect()),
            })
            .enumerate()
            .collect();
        self.run(Step::MaskTiles { layer: self.active, tiles });
    }

    /// Erase for good what the mask hides, and take the mask off.
    pub fn apply_mask(&mut self) -> Result<(), &'static str> {
        self.settle();
        let (at, l) = (self.active, &self.layers[self.active]);
        if l.look.locked {
            return Err("This layer is locked. Tap the lock under the layers to open it.");
        }
        if l.look.adjust.is_some() {
            return Err("This layer has no pixels to erase. It needs its mask.");
        }
        let Some(m) = &l.mask else { return Ok(()) };
        let tiles = l
            .tiles
            .iter()
            .zip(m)
            .enumerate()
            .filter_map(|(k, (t, m))| Some((k, Some(t.as_ref()?.iter().zip(m.as_ref()?.iter()).map(|(&p, &m)| scale(p, m as u32)).collect()))))
            .collect();
        self.run(Step::Many(vec![Step::Tiles { layer: at, tiles }, Step::Mask { layer: at, mask: None }]));
        Ok(())
    }

    /// Take everything off the layer in use, or show all of it again if its mask is
    /// in use (one undo step). False: there was nothing.
    pub fn clear(&mut self) -> bool {
        self.settle();
        if self.sel.is_some() {
            return self.clear_selected();
        }
        let (layer, l) = (self.active, &self.layers[self.active]);
        if let (true, Some(m)) = (self.on_mask, &l.mask) {
            let tiles: Vec<_> = m.iter().enumerate().filter(|t| t.1.is_some()).map(|(k, _)| (k, None)).collect();
            if !tiles.is_empty() {
                self.run(Step::MaskTiles { layer, tiles });
                return true;
            }
            return false;
        }
        let tiles: Vec<_> = l.tiles.iter().enumerate().filter(|t| t.1.is_some()).map(|(k, _)| (k, None)).collect();
        if !tiles.is_empty() {
            self.run(Step::Tiles { layer, tiles });
            return true;
        }
        false
    }

    /// Put a picture (0xAARRGGBB, not multiplied) on a layer of its own above the one
    /// in use, in the middle and made smaller if it doesn't fit.
    pub fn paste(&mut self, w: usize, h: usize, px: &[u32]) -> Result<(), &'static str> {
        self.settle();
        if w == 0 || h == 0 || px.len() < w * h {
            return Err("There is no picture to paste.");
        }
        self.room()?;
        let k = (self.w as f32 / w as f32).min(self.h as f32 / h as f32).min(1.0);
        let (nw, nh) = (((w as f32 * k) as usize).max(1), ((h as f32 * k) as usize).max(1));
        let small;
        let px = if (nw, nh) == (w, h) {
            px
        } else {
            small = crate::view::shrink(px, w, h, nw, nh);
            &small[..]
        };
        self.paste_at(nw, nh, px, (((self.w - nw) / 2) as i32, ((self.h - nh) / 2) as i32))
    }

    /// The same with its top left at a place.
    pub fn paste_at(&mut self, nw: usize, nh: usize, px: &[u32], (x, y): (i32, i32)) -> Result<(), &'static str> {
        self.settle();
        self.room()?;
        let at = self.active + 1;
        self.layers.insert(at, Layer::new(self.field.n, String::from("Pasted")));
        self.put(at, nw, nh, px, x, y);
        self.active = at;
        self.on_mask = false;
        self.push(Step::Layer { at, layer: None });
        self.flatten(Area::new(x, y, x + nw as i32, y + nh as i32));
        Ok(())
    }

    /// Show or hide a layer (not an undo step: it is looking, not editing).
    pub fn set_visible(&mut self, l: usize, on: bool) {
        self.settle();
        self.layers[l].visible = on;
        self.dirty = true;
        self.flatten(self.all());
    }

    // ---- the opacity slider ----

    /// The slider of the layer in use starts moving. `level` of `flat` is on the
    /// screen, and `seen` of the picture.
    pub fn look_begin(&mut self, level: usize, seen: Area) {
        self.settle();
        self.preview_begin(level, seen);
    }

    fn preview_begin(&mut self, level: usize, seen: Area) {
        self.look_was = Some(self.layers[self.active].look.clone());
        let level = level.min(self.flat.len() - 1);
        let s = seen.and(self.all());
        let up = (1i32 << level) - 1;
        let area = Area::new(s.x0 >> level, s.y0 >> level, (s.x1 + up) >> level, (s.y1 + up) >> level);
        if area.empty() {
            return;
        }
        let shown: Vec<usize> = (0..self.layers.len()).filter(|&l| self.layers[l].visible).collect();
        // Too much to keep: the picture follows when the finger lifts.
        let n = ((area.x1 - area.x0) * (area.y1 - area.y0)) as usize;
        if n * shown.len() > 48_000_000 {
            return;
        }
        let mut under = vec![0u32; n];
        let mut layers = Vec::new();
        for l in shown {
            let px = self.smaller(l, level, area);
            if l < self.active {
                preview_row(&mut under, &px, &self.layers[l].look);
            } else {
                layers.push((l, px));
            }
        }
        self.preview = Some(Preview { level, area, under, layers });
    }

    /// Part `a` of layer `l` at 1 / 2^level of its size, with its mask. (An adjustment
    /// has no pixels: the alpha says how much of it applies.)
    fn smaller(&self, l: usize, level: usize, a: Area) -> Vec<u32> {
        let layer = &self.layers[l];
        let (w, n) = ((a.x1 - a.x0) as usize, 1usize << level);
        let everywhere = layer.look.adjust.is_some();
        if everywhere && layer.mask.is_none() {
            return vec![0xFF00_0000; w * (a.y1 - a.y0) as usize];
        }
        let mut out = vec![0u32; w * (a.y1 - a.y0) as usize];
        let per = (T >> level) as i32;
        if per == 0 {
            return out; // (levels stop long before a tile is smaller than a pixel)
        }
        for y in a.y0..a.y1 {
            for tx in a.x0.div_euclid(per)..=(a.x1 - 1).div_euclid(per) {
                let k = (y.div_euclid(per) + self.field.above as i32) as usize * self.field.tw + (tx + self.field.left as i32) as usize;
                let t = &layer.tiles[k];
                if t.is_none() && !everywhere {
                    continue;
                }
                let m = layer.mask.as_ref().and_then(|m| m[k].as_ref());
                for x in a.x0.max(tx * per)..a.x1.min((tx + 1) * per) {
                    let at = y.rem_euclid(per) as usize * n * T + x.rem_euclid(per) as usize * n;
                    let (mut rb, mut ag) = (0u64, 0u64);
                    let mut add = |p: u32| {
                        let p = p as u64;
                        rb += (p & 0xFF) | (p & 0xFF_0000) << 16;
                        ag += (p >> 8 & 0xFF) | (p >> 24) << 32;
                    };
                    for i in (at..at + n * T).step_by(T) {
                        match (t, m) {
                            (Some(t), None) => t[i..i + n].iter().for_each(|&p| add(p)),
                            (Some(t), Some(m)) => t[i..i + n].iter().zip(&m[i..i + n]).for_each(|(&p, &m)| add(scale(p, m as u32))),
                            (None, Some(m)) => m[i..i + n].iter().for_each(|&m| add((m as u32) << 24)),
                            (None, None) => (0..n).for_each(|_| add(0xFF00_0000)),
                        }
                    }
                    let (s, h) = (2 * level, (1u64 << (2 * level)) >> 1);
                    let q = |v: u64| ((v & 0xFFFF_FFFF) + h >> s, (v >> 32) + h >> s);
                    let ((b, r), (g, al)) = (q(rb), q(ag));
                    out[(y - a.y0) as usize * w + (x - a.x0) as usize] = (al << 24 | r << 16 | g << 8 | b) as u32;
                }
            }
        }
        out
    }

    /// The slider moved.
    pub fn set_opacity(&mut self, v: u8) {
        self.layers[self.active].look.opacity = v;
        self.show_preview();
    }

    fn show_preview(&mut self) {
        let Some(p) = &self.preview else { return };
        let w = (p.area.x1 - p.area.x0) as usize;
        let (fw, _, flat) = &mut self.flat[p.level];
        for y in 0..(p.area.y1 - p.area.y0) as usize {
            let (px, py) = (p.area.x0 as usize, p.area.y0 as usize + y);
            let out = &mut flat[py * *fw + px..py * *fw + px + w];
            out.copy_from_slice(&p.under[y * w..(y + 1) * w]);
            for (l, src) in &p.layers {
                match self.moving.filter(|_| *l == self.active) {
                    None => preview_row(out, &src[y * w..(y + 1) * w], &self.layers[*l].look),
                    Some((dx, dy)) => {
                        // The layer being moved: from where it was.
                        let (dx, dy) = (dx >> p.level, dy >> p.level);
                        let (from, row) = (y as i32 - dy, dx.unsigned_abs() as usize);
                        if from < 0 || from as usize * w >= src.len() || row >= w {
                            continue;
                        }
                        let s = &src[from as usize * w..][..w];
                        let (to, s) = if dx < 0 { (&mut out[..w - row], &s[row..]) } else { (&mut out[row..], &s[..w - row]) };
                        preview_row(to, s, &self.layers[*l].look);
                    }
                }
            }
            for (i, o) in out.iter_mut().enumerate() {
                if *o >> 24 != 255 {
                    *o = over(*o, checker((px + i) << p.level, py << p.level));
                }
            }
        }
    }

    /// The finger left the slider: work the whole picture out, as one undo step.
    pub fn look_end(&mut self) {
        let Some(was) = self.look_was.take() else { return };
        self.preview = None;
        let new = self.look_new.take();
        if self.layers[self.active].look != was {
            self.push(Step::Look { layer: self.active, look: was });
            if new.is_some() {
                self.join(); // the layer and its first setting
            }
            self.flatten(self.all());
        } else if let Some((active, dirty)) = new {
            // Touched but not moved: no layer after all.
            self.undo.pop();
            self.layers.remove(self.active);
            self.dirty = dirty;
            self.select(active, false);
        }
    }

    // ---- adjustments ----

    /// The adjustment layer that settings of this kind belong to: the one in use, or
    /// the highest one without a mask. While something is selected: the one made for it,
    /// or one chosen by hand since.
    pub fn adjustment(&self, kind: &Kind) -> Option<usize> {
        let is = |l: &Layer| l.look.adjust.as_ref().is_some_and(|a| a.kind.same(kind));
        let now = &self.layers[self.active];
        match &self.sel {
            Some(s) if is(now) && (self.picked || now.from == s.id) => Some(self.active),
            Some(s) => self.layers.iter().rposition(|l| is(l) && l.from == s.id && l.mask.is_some()),
            None if is(now) => Some(self.active),
            None => self.layers.iter().rposition(|l| is(l) && l.mask.is_none()),
        }
    }

    /// Start changing settings of this kind (as `look_begin`), on a new layer above the
    /// one in use if there is none yet.
    pub fn adjust_begin(&mut self, kind: &Kind, level: usize, seen: Area) -> Result<(), &'static str> {
        self.settle();
        match self.adjustment(kind) {
            Some(l) if !self.layers[l].visible => return Err("This adjustment is hidden. Tap its eye in the layers to show it."),
            Some(l) if self.layers[l].look.locked => return Err("This adjustment is locked. Select its layer and open the lock."),
            Some(l) => {
                if l != self.active {
                    let picked = self.picked;
                    self.select(l, false);
                    self.picked = picked;
                }
            }
            None => {
                self.room()?;
                let mut l = Layer::new(self.field.n, String::from(kind.name()));
                l.look.adjust = Some(Box::new(Adjust::new(kind.neutral())));
                // (With something selected, it changes only that.)
                l.mask = self.sel_mask();
                l.from = self.sel.as_ref().map_or(0, |s| s.id);
                let masked = l.mask.is_some();
                self.look_new = Some((self.active, self.dirty));
                let at = self.active + 1;
                self.layers.insert(at, l);
                self.active = at;
                self.on_mask = masked;
                self.push(Step::Layer { at, layer: None });
            }
        }
        self.preview_begin(level, seen);
        Ok(())
    }

    /// New settings, between `adjust_begin` and `look_end`.
    pub fn set_adjust(&mut self, kind: Kind) {
        if self.look_was.is_some() {
            self.layers[self.active].look.adjust = Some(Box::new(Adjust::new(kind)));
            self.show_preview();
        }
    }

    /// How often each brightness, and each red, green and blue, occurs in what is
    /// below layer `under` (from every eighth row, enough for a graph).
    pub fn histogram(&self, under: usize) -> Box<[[u32; 256]; 4]> {
        let mut out = Box::new([[0u32; 256]; 4]);
        let mut row = [0u32; T];
        for (k, r) in self.tiles_in(self.all()) {
            for y in (r.y0..r.y1).step_by(8) {
                let row = &mut row[..r.x1 as usize];
                compose(&self.layers[..under.min(self.layers.len())], k, y as usize, 0, row);
                for &p in row.iter().filter(|&&p| p >> 24 == 255) {
                    let (r, g, b) = (p >> 16 & 0xFF, p >> 8 & 0xFF, p & 0xFF);
                    out[0][(77 * r + 151 * g + 28 * b + 128 >> 8) as usize] += 1;
                    out[1][r as usize] += 1;
                    out[2][g as usize] += 1;
                    out[3][b as usize] += 1;
                }
            }
        }
        out
    }

    // ---- the picture's shape ----

    /// What the layers hold: after a crop this reaches past the picture's edges.
    pub fn hold(&self) -> Area {
        self.field.hold
    }

    /// Crop, turn, mirror or resize the whole picture. What a crop leaves outside stays
    /// in the layers.
    pub fn reshape(&mut self, s: Shape) -> Result<(), &'static str> {
        self.settle();
        let (w, h) = (self.w, self.h);
        let (nw, nh) = s.size(w, h);
        if nw.saturating_mul(nh) > MAX_PIXELS {
            return Err("The picture would be too large.");
        }
        let used: usize = self.layers.iter().map(Layer::bytes).sum();
        let grow = (nw * nh) as f32 / (w * h) as f32;
        // (Before and after are both kept, for undo.)
        if used as f32 * if matches!(s, Shape::Resize(..)) { grow.max(1.0) } else { 1.0 } > (LAYER_BYTES / 2) as f32 {
            return Err("The layers need too much memory for this. Merge or delete one first.");
        }
        let frame = Area::new(0, 0, nw as i32, nh as i32);
        let hold = frame.or(s.area(w, h, self.field.hold));
        let size = |a: Area| (a.x1 - a.x0) as i64 * (a.y1 - a.y0) as i64;
        let field = Field::new(if size(hold) <= MAX_PIXELS as i64 { hold } else { frame });
        let old = &self.field;
        let layers = self
            .layers
            .iter()
            .map(|l| {
                let px = old.lift(|k| l.tiles[k].is_some(), |k, i| l.tiles[k].as_ref().map_or(0, |t| t[i]));
                let (tiles, fine) = if l.is_fine() {
                    let rest = old.lift(|k| l.tiles[k].is_some(), |k, i| l.fine_tile(k).map_or(0, |t| t[i]));
                    let (px, rest) = s.apply_fine(w, h, px, rest);
                    (field.cut(&px), field.cut(&rest))
                } else {
                    (field.cut(&s.apply(w, h, px)), Vec::new())
                };
                Layer {
                    tiles,
                    fine,
                    // (A mask as what it hides: nothing, outside its tiles.)
                    mask: l.mask.as_ref().map(|m| {
                        let r = old.lift(|k| m[k].is_some(), |k, i| m[k].as_ref().map_or(0, |t| (255 - t[i]) as u32 * 0x0101_0101));
                        field.cut(&s.apply(w, h, r)).into_iter().map(|t| t.map(|t| t.iter().map(|&p| 255 - p as u8).collect())).collect()
                    }),
                    visible: l.visible,
                    look: match (s, &l.look.text) {
                        // (Turned or resized it is a picture like any other.)
                        (Shape::Crop { angle: 0.0, to }, Some(t)) => Look { text: Some(Box::new(Text { x: t.x - to.x0 as f32, y: t.y - to.y0 as f32, ..(**t).clone() })), ..l.look.clone() },
                        _ => Look { text: None, ..l.look.clone() },
                    },
                    from: l.from,
                }
            })
            .collect();
        let whole = Step::Whole { w: nw, h: nh, field, layers };
        self.run(if self.sel.is_some() { Step::Many(vec![Step::Select(None), whole]) } else { whole });
        Ok(())
    }

    /// Everything the layers hold, together, at 1 / 2^level of its size: the picture
    /// for the crop tool. Gives its place at that size and its pixels (0 alpha: nothing).
    pub fn overview(&mut self, most: i32) -> (usize, Area, Vec<u32>) {
        self.settle();
        let a = self.field.hold;
        let mut level = 0;
        while (a.x1 - a.x0).max(a.y1 - a.y0) >> level > most && level < 8 {
            level += 1;
        }
        let up = (1i32 << level) - 1;
        let a = Area::new(a.x0 >> level, a.y0 >> level, (a.x1 + up) >> level, (a.y1 + up) >> level);
        let mut out = vec![0u32; ((a.x1 - a.x0) * (a.y1 - a.y0)) as usize];
        for l in (0..self.layers.len()).filter(|&l| self.layers[l].visible) {
            preview_row(&mut out, &self.smaller(l, level, a), &self.layers[l].look);
        }
        (level, a, out)
    }

    // ---- the flattened picture ----

    /// Flatten the layers again inside `a`, then its smaller copies.
    pub fn flatten(&mut self, a: Area) {
        let a = a.and(self.all());
        if a.empty() {
            return;
        }
        let mut flat = core::mem::take(&mut self.flat[0].2);
        for (k, r) in self.tiles_in(a) {
            let (tx, ty) = self.field.corner(k);
            let (tx, ty) = (tx as usize, ty as usize);
            let (x0, n) = (r.x0 as usize, (r.x1 - r.x0) as usize);
            for y in r.y0 as usize..r.y1 as usize {
                let at = (ty + y) * self.w + tx + x0;
                let out = &mut flat[at..at + n];
                compose(&self.layers, k, y, x0, out);
                checkered(out, tx + x0, ty + y);
            }
        }
        self.flat[0].2 = flat;
        let mut a = a;
        for l in 1..self.flat.len() {
            a = Area::new(a.x0 >> 1, a.y0 >> 1, (a.x1 + 1) >> 1, (a.y1 + 1) >> 1);
            let (big, small) = self.flat.split_at_mut(l);
            let (bw, bh, src) = &big[l - 1];
            let (sw, _, dst) = &mut small[0];
            for y in a.y0 as usize..a.y1 as usize {
                let r0 = &src[y * 2 * bw..(y * 2 + 1) * bw];
                let y1 = (y * 2 + 1).min(bh - 1);
                let r1 = &src[y1 * bw..(y1 + 1) * bw];
                let out = &mut dst[y * *sw..(y + 1) * *sw];
                for x in a.x0 as usize..a.x1 as usize {
                    let x1 = (x * 2 + 1).min(bw - 1);
                    let (p, q, r, s) = (r0[x * 2], r0[x1], r1[x * 2], r1[x1]);
                    let m = 0x00FF_00FF;
                    let rb = ((p & m) + (q & m) + (r & m) + (s & m) + 0x0002_0002) >> 2 & m;
                    let g = ((p >> 8 & m) + (q >> 8 & m) + (r >> 8 & m) + (s >> 8 & m) + 0x0002_0002) >> 2 & m;
                    out[x] = rb | g << 8;
                }
            }
        }
    }

    /// The colour shown at a picture pixel.
    pub fn color_at(&self, x: i32, y: i32) -> Option<u32> {
        (x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h).then(|| self.flat[0].2[y as usize * self.w + x as usize] & 0xFF_FFFF)
    }

    /// One row of the finished picture for saving: opaque from the flattened copy, or
    /// with real transparency (`alpha`, see `has_alpha`).
    pub fn row_for_file(&self, y: usize, alpha: bool, out: &mut Vec<u8>) {
        if !alpha {
            for &p in &self.flat[0].2[y * self.w..(y + 1) * self.w] {
                out.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8]);
            }
            return;
        }
        let mut row = [0u32; T];
        for x in (0..self.w).step_by(T) {
            let row = &mut row[..T.min(self.w - x)];
            compose(&self.layers, self.field.at(x as i32, y as i32).0, y % T, 0, row);
            row.iter().for_each(|&p| out.extend_from_slice(&loose(p)));
        }
    }

    /// Saving needs an alpha channel: something of the picture is see-through.
    pub fn has_alpha(&self) -> bool {
        let mut row = [0u32; T];
        self.tiles_in(self.all()).into_iter().any(|(k, r)| {
            (r.y0..r.y1).any(|y| {
                let row = &mut row[..r.x1 as usize];
                compose(&self.layers, k, y as usize, 0, row);
                row.iter().any(|p| p >> 24 != 255)
            })
        })
    }

    // ---- one layer ----

    /// A layer's own pixel (multiplied by alpha), without mask or opacity.
    pub fn layer_at(&self, l: usize, x: i32, y: i32) -> u32 {
        let (k, i) = self.field.at(x, y);
        self.layers[l].tiles[k].as_ref().map_or(0, |t| t[i])
    }

    /// What a layer's mask lets through at a pixel.
    pub fn mask_at(&self, l: usize, x: i32, y: i32) -> u8 {
        let (k, i) = self.field.at(x, y);
        self.layers[l].mask.as_ref().and_then(|m| m[k].as_ref()).map_or(255, |t| t[i])
    }

    /// The part where layer `l` has tiles; it may reach past the picture's edges.
    pub fn used(&self, l: usize) -> Area {
        let mut a = Area::EMPTY;
        for (k, _) in self.layers[l].tiles.iter().enumerate().filter(|t| t.1.is_some()) {
            let (x, y) = self.field.corner(k);
            a = a.or(Area::new(x, y, x + T as i32, y + T as i32).and(self.field.hold));
        }
        a
    }
}

/// A pixel as files keep it: red, green, blue, alpha, the colours not multiplied.
pub fn loose(p: u32) -> [u8; 4] {
    let a = p >> 24;
    let un = |v: u32| if a == 0 { 0 } else { (((v & 0xFF) * 255 + a / 2) / a).min(255) as u8 };
    [un(p >> 16), un(p >> 8), un(p), a as u8]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brush::{Tip, dab_all};

    #[test]
    fn over_is_exact_at_the_ends() {
        assert_eq!(over(0, 0xFF12_3456), 0xFF12_3456);
        assert_eq!(over(0xFFAA_BBCC, 0xFF12_3456), 0xFFAA_BBCC);
        for a in 0..=255u32 {
            // White over white stays white at any alpha.
            assert_eq!(over(scale(0xFFFF_FFFF, a), 0xFFFF_FFFF), 0xFFFF_FFFF, "alpha {a}");
        }
    }

    #[test]
    fn stroke_undo_redo_cancel() {
        let mut d = Doc::blank(700, 500, 0xFFFFFF);
        let clean = d.flat[0].2.clone();
        let small = d.flat[1].2.clone();
        let tip = Tip::new(20.0, 1.0);
        d.stroke_begin(0xFF0000, 255, false);
        dab_all(&mut d, &[(250.0, 250.0), (300.0, 260.0)], 20.0, &tip);
        d.stroke_end();
        assert!(d.can_undo() && d.dirty);
        assert_eq!(d.color_at(250, 250), Some(0xFF0000));
        assert_eq!(d.color_at(400, 400), Some(0xFFFFFF));
        let painted = d.flat[0].2.clone();
        d.undo();
        assert!(d.flat[0].2 == clean && d.flat[1].2 == small);
        d.redo();
        assert!(d.flat[0].2 == painted);
        d.stroke_begin(0x00FF00, 255, false);
        dab_all(&mut d, &[(100.0, 100.0), (600.0, 400.0)], 30.0, &tip);
        d.stroke_apply();
        assert!(d.flat[0].2 != painted);
        d.stroke_cancel();
        assert!(d.flat[0].2 == painted && !d.can_redo());
    }

    #[test]
    fn opacity_does_not_build_up_in_one_stroke() {
        let mut d = Doc::blank(300, 300, 0xFFFFFF);
        let tip = Tip::new(20.0, 1.0);
        d.stroke_begin(0, 128, false);
        for _ in 0..50 {
            d.dab(100.0, 100.0, 20.0, &tip, 256);
        }
        d.stroke_end();
        let v = d.color_at(100, 100).unwrap() & 0xFF;
        assert!((126..=129).contains(&v), "{v}");
    }

    #[test]
    fn eraser_takes_paint_not_the_photo() {
        let mut d = Doc::blank(300, 300, 0x336699);
        let tip = Tip::new(20.0, 1.0);
        d.stroke_begin(0xFF0000, 255, false);
        d.dab(100.0, 100.0, 20.0, &tip, 256);
        d.stroke_end();
        d.stroke_begin(0, 255, true);
        d.dab(100.0, 100.0, 40.0, &Tip::new(40.0, 1.0), 256);
        d.stroke_end();
        assert_eq!(d.color_at(100, 100), Some(0x336699));
        assert_eq!(d.color_at(110, 100), Some(0x336699));
    }

    #[test]
    fn clear_and_paste_undo() {
        let mut d = Doc::blank(300, 300, 0xFFFFFF);
        d.paste(100, 50, &vec![0xFF00_00FF; 5000]).unwrap();
        assert_eq!(d.color_at(150, 150), Some(0x0000FF));
        assert_eq!((d.layers.len(), d.active), (3, 2));
        d.clear();
        assert_eq!(d.color_at(150, 150), Some(0xFFFFFF));
        d.undo();
        assert_eq!(d.color_at(150, 150), Some(0x0000FF));
        d.undo();
        assert_eq!(d.color_at(150, 150), Some(0xFFFFFF));
        // Larger than the picture: made to fit.
        d.paste(1200, 600, &vec![0xFF11_2233; 720_000]).unwrap();
        assert_eq!(d.color_at(150, 150), Some(0x112233));
        assert_eq!(d.color_at(150, 20), Some(0xFFFFFF));
    }

    #[test]
    fn smaller_copies_match_a_full_flatten() {
        let mut d = Doc::blank(1501, 1103, 0xE0D0C0);
        let tip = Tip::new(35.0, 0.3);
        d.stroke_begin(0x2040A0, 200, false);
        dab_all(&mut d, &[(20.0, 30.0), (900.0, 700.0), (1490.0, 1099.0)], 35.0, &tip);
        d.stroke_end();
        let parts: Vec<_> = d.flat.iter().map(|f| f.2.clone()).collect();
        d.flatten(d.all());
        for (l, p) in parts.iter().enumerate() {
            assert!(*p == d.flat[l].2, "level {l}");
        }
    }

    #[test]
    fn hidden_paper_saves_with_alpha() {
        let mut d = Doc::blank(300, 200, 0xFFFFFF);
        assert!(!d.has_alpha());
        d.set_visible(BASE, false);
        assert!(d.has_alpha());
        let mut row = Vec::new();
        d.row_for_file(5, true, &mut row);
        assert_eq!(row.len(), 1200);
        assert!(row.iter().all(|&b| b == 0));
    }

    /// Two overlapping layers, one with a mask and a mode, on white.
    fn layered() -> Doc {
        let mut d = Doc::blank(700, 500, 0xFFFFFF);
        let tip = Tip::new(60.0, 0.5);
        d.stroke_begin(0x3060C0, 255, false);
        dab_all(&mut d, &[(100.0, 100.0), (600.0, 400.0)], 60.0, &tip);
        d.stroke_end();
        d.add_layer().unwrap();
        d.stroke_begin(0xE0A020, 200, false);
        dab_all(&mut d, &[(100.0, 400.0), (600.0, 100.0)], 60.0, &tip);
        d.stroke_end();
        d.set_look(Look { mode: Mode::Multiply, ..d.layers[2].look.clone() });
        d.add_mask();
        d.stroke_begin(0, 255, false);
        dab_all(&mut d, &[(350.0, 0.0), (350.0, 500.0)], 40.0, &tip);
        d.stroke_end();
        d
    }

    /// Every step taken back and done again gives the same picture each time.
    #[test]
    fn layer_steps_undo_and_redo() {
        let mut d = layered();
        d.look_begin(0, d.all());
        d.set_opacity(90);
        d.look_end();
        d.duplicate().unwrap();
        d.invert_mask();
        assert!(d.shift_layer(false));
        assert!(d.shift_layer(true) && !d.shift_layer(true));
        d.merge_down().unwrap();
        d.add_mask();
        d.clear();
        d.apply_mask().unwrap();
        d.delete_layer().unwrap();
        d.add_layer().unwrap();
        let mut seen = vec![d.flat[0].2.clone()];
        while d.undo() {
            seen.push(d.flat[0].2.clone());
        }
        assert!(d.layers.len() == 2 && seen.len() > 12);
        assert!(d.flat[0].2.iter().all(|&p| p == 0xFFFF_FFFF));
        seen.pop();
        while let Some(want) = seen.pop() {
            assert!(d.redo());
            assert!(d.flat[0].2 == want, "{} steps from the end", seen.len());
        }
        assert!(!d.redo());
    }

    #[test]
    fn mask_hides_and_shows() {
        let mut d = Doc::blank(300, 300, 0xFFFFFF);
        let tip = Tip::new(40.0, 1.0);
        d.stroke_begin(0xFF0000, 255, false);
        d.dab(100.0, 100.0, 40.0, &tip, 256);
        d.stroke_end();
        d.add_mask();
        assert!(d.on_mask);
        d.stroke_begin(0x00FF00, 255, false);
        d.dab(100.0, 100.0, 40.0, &tip, 256);
        d.stroke_end();
        assert_eq!(d.color_at(100, 100), Some(0xFFFFFF));
        assert_eq!(d.layer_at(PAINT, 100, 100), 0xFFFF_0000);
        d.stroke_begin(0, 255, true);
        d.dab(100.0, 100.0, 40.0, &tip, 256);
        d.stroke_end();
        assert_eq!(d.color_at(100, 100), Some(0xFF0000));
        d.invert_mask();
        assert_eq!(d.color_at(100, 100), Some(0xFFFFFF));
        d.apply_mask().unwrap();
        assert_eq!((d.layer_at(PAINT, 100, 100), d.on_mask), (0, false));
        assert!(d.undo() && d.undo());
        assert_eq!(d.color_at(100, 100), Some(0xFF0000));
    }

    #[test]
    fn merging_keeps_the_look() {
        let mut d = layered();
        // Onto a full-strength Normal layer nothing may change but rounding, where
        // that layer is solid; the mix with the paper below shows elsewhere.
        d.select(1, false);
        d.duplicate().unwrap();
        d.set_look(Look { opacity: 128, ..d.layers[2].look.clone() });
        let was = d.flat[0].2.clone();
        d.merge_down().unwrap();
        assert_eq!(d.layers.len(), 3);
        for (i, (a, b)) in was.iter().zip(&d.flat[0].2).enumerate() {
            assert!([0, 8, 16].iter().all(|&s| (a >> s & 0xFF).abs_diff(b >> s & 0xFF) <= 2), "{i}: {a:08x} {b:08x}");
        }
    }

    /// What the slider shows while it moves is what it leaves, but for the averaging.
    #[test]
    fn slider_preview_matches() {
        for level in [0, 1] {
            let mut d = layered();
            d.set_look(Look { mode: Mode::Normal, ..d.layers[2].look.clone() });
            d.look_begin(level, Area::new(33, 21, 611, 498));
            d.set_opacity(100);
            let (w, _, shown) = d.flat[level].clone();
            d.look_end();
            for y in 21 >> level..498 >> level {
                for x in 33 >> level..611 >> level {
                    let (a, b) = (shown[y * w + x], d.flat[level].2[y * w + x]);
                    assert!([0, 8, 16].iter().all(|&s| (a >> s & 0xFF).abs_diff(b >> s & 0xFF) <= 2 + 2 * level as u32), "level {level} at {x},{y}: {a:08x} {b:08x}");
                }
            }
        }
    }

    fn lights(i: usize, v: i8) -> Kind {
        let mut s = [0i8; 10];
        s[i] = v;
        Kind::Light(s)
    }

    /// A slider makes one layer and one undo step; what it shows is what it leaves.
    #[test]
    fn adjusting() {
        for level in [0, 1] {
            let mut d = layered();
            let was = d.flat[0].2.clone();
            let k = lights(crate::adjust::EXPOSURE, -60);
            // Touched but not moved: nothing happened.
            d.dirty = false;
            d.adjust_begin(&k, level, d.all()).unwrap();
            d.set_adjust(Kind::light());
            d.look_end();
            assert!(d.layers.len() == 3 && !d.dirty && d.active == 2 && d.flat[0].2 == was);
            d.adjust_begin(&k, level, d.all()).unwrap();
            for v in [-10, -30, -60] {
                d.set_adjust(lights(crate::adjust::EXPOSURE, v));
            }
            let (w, _, shown) = d.flat[level].clone();
            d.look_end();
            assert_eq!((d.layers.len(), d.active), (4, 3));
            for (i, (a, b)) in shown.iter().zip(&d.flat[level].2).enumerate().filter(|(i, _)| level == 0 || i % w > 1) {
                assert!([0, 8, 16].iter().all(|&s| (a >> s & 0xFF).abs_diff(b >> s & 0xFF) <= 2 + 5 * level as u32), "level {level} at {}: {a:08x} {b:08x}", i);
            }
            assert!(d.color_at(5, 250).unwrap() & 0xFF < 200);
            let dark = d.flat[0].2.clone();
            // Again, from elsewhere: the same layer, changed.
            d.select(BASE, false);
            d.adjust_begin(&k, level, d.all()).unwrap();
            d.set_adjust(lights(crate::adjust::EXPOSURE, 40));
            d.look_end();
            assert_eq!((d.layers.len(), d.active), (4, 3));
            assert!(d.undo() && d.flat[0].2 == dark);
            assert!(d.undo() && d.flat[0].2 == was && d.layers.len() == 3);
            assert!(d.redo() && d.flat[0].2 == dark);
        }
    }

    #[test]
    fn adjustment_with_a_mask_and_merged() {
        let mut d = Doc::blank(400, 300, 0x808080);
        d.adjust_begin(&Kind::levels(), 0, d.all()).unwrap();
        d.set_adjust(Kind::Levels(crate::adjust::Levels { black: 0, mid: 100, white: 255, low: 255, high: 255 }));
        d.look_end();
        assert_eq!(d.color_at(200, 150), Some(0xFFFFFF));
        assert!(d.refuses().is_some() && d.apply_mask().is_err());
        d.add_mask();
        assert!(d.refuses().is_none());
        d.stroke_begin(0, 255, false);
        d.dab(200.0, 150.0, 40.0, &Tip::new(40.0, 1.0), 256);
        d.stroke_end();
        assert_eq!((d.color_at(200, 150), d.color_at(20, 20)), (Some(0x808080), Some(0xFFFFFF)));
        // (What is below the layer, not with it.)
        let seen = d.histogram(d.active);
        assert!(seen[0][128] > 0 && seen[0][255] == 0);
        // Merged into pixels it is gone, and the picture the same.
        let was = d.flat[0].2.clone();
        d.shift_layer(false);
        assert!(d.merge_down().is_err());
        d.select(BASE, false);
        d.set_look(Look { locked: false, ..d.layers[BASE].look.clone() });
        d.select(1, false);
        assert!(d.on_mask);
        d.merge_down().unwrap();
        assert!(d.layers.len() == 2 && d.layers.iter().all(|l| l.look.adjust.is_none()) && d.flat[0].2 == was);
    }

    #[test]
    fn crop_keeps_the_rest() {
        let mut d = layered();
        let was = d.flat[0].2.clone();
        d.reshape(Shape::Crop { angle: 0.0, to: Area::new(130, 70, 430, 370) }).unwrap();
        assert_eq!((d.w, d.h, d.hold()), (300, 300, Area::new(-130, -70, 570, 430)));
        for (x, y) in [(0, 0), (299, 299), (7, 250), (140, 3)] {
            assert_eq!(d.color_at(x, y), Some(was[(y + 70) as usize * 700 + x as usize + 130] & 0xFF_FFFF));
        }
        // The slider's preview finds the right pixels too.
        let flat = d.flat[0].2.clone();
        d.look_begin(0, d.all());
        d.set_opacity(254);
        d.set_opacity(255);
        assert!(d.flat[0].2.iter().zip(&flat).all(|(a, b)| [0, 8, 16].iter().all(|&s| (a >> s & 0xFF).abs_diff(b >> s & 0xFF) <= 2)));
        d.look_end();
        // Painting stops at the new edges, and the whole can be had back.
        d.select(PAINT, false);
        d.stroke_begin(0xFF0000, 255, false);
        d.dab(0.0, 0.0, 30.0, &Tip::new(30.0, 1.0), 256);
        d.stroke_end();
        assert_eq!((d.color_at(3, 3), d.layer_at(PAINT, -5, -5) & 0xFF_FFFF == 0xFF0000), (Some(0xFF0000), false));
        d.undo();
        let (level, a, px) = d.overview(1000);
        assert!(level == 0 && a == d.hold() && px[0] == was[0]);
        d.reshape(Shape::Crop { angle: 0.0, to: d.hold() }).unwrap();
        assert!((d.w, d.h) == (700, 500) && d.flat[0].2 == was);
        d.undo();
        d.undo();
        assert!((d.w, d.h) == (700, 500) && d.flat[0].2 == was);
        d.redo();
        assert!((d.w, d.h) == (300, 300) && d.flat[0].2 == flat);
    }

    #[test]
    fn turned_and_resized_whole() {
        let mut d = layered();
        let was = d.flat[0].2.clone();
        for s in [Shape::Right, Shape::FlipX, Shape::Left, Shape::FlipY] {
            d.reshape(s).unwrap();
        }
        // (Right, mirror, left, mirror is no change at all.)
        assert!((d.w, d.h) == (700, 500) && d.flat[0].2 == was);
        d.reshape(Shape::Right).unwrap();
        assert!((d.w, d.h) == (500, 700) && d.flat[0].2[499] == was[0] && d.layers[2].mask.is_some());
        d.reshape(Shape::Left).unwrap();
        d.reshape(Shape::Resize(350, 250)).unwrap();
        assert!((d.w, d.h, d.hold()) == (350, 250, Area::new(0, 0, 350, 250)) && !d.has_alpha());
        assert!(d.reshape(Shape::Resize(100_000, 90_000)).is_err());
        d.reshape(Shape::Crop { angle: 5.0, to: Area::new(40, 40, 300, 200) }).unwrap();
        assert!((d.w, d.h) == (260, 160) && !d.has_alpha() && d.hold().x0 < -40);
        while d.undo() {}
        assert!((d.w, d.h) == (700, 500));
    }

    #[test]
    fn locked_and_last_layers_stay() {
        let mut d = Doc::blank(300, 300, 0xFFFFFF);
        assert!(d.refuses().is_none() && d.merge_down().is_err());
        d.select(BASE, false);
        assert!(d.refuses().is_some() && d.delete_layer().is_err());
        d.set_look(Look { locked: false, ..d.layers[BASE].look.clone() });
        assert!(d.refuses().is_none());
        d.delete_layer().unwrap();
        assert!(d.delete_layer().is_err() && d.has_alpha());
    }
}
