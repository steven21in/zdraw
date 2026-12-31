//! Draw's window: a toolbar, tools on the left, the picture, and a panel with
//! colour, brushes and layers. Knows nothing of Zarus OS: what it needs from
//! outside comes through `Host`.

mod crop;
mod kit;
mod make;
mod open;
mod pdf;
mod photo;
mod tools;

use crate::adjust;
use crate::blend::Mode;
use crate::brush::{Brush, Pen};
use crate::doc::{Area, Doc, Look, checker, over};
use crate::file;
use crate::{ora, psd};
use crate::raster::Shape;
use crate::paint::{Canvas, Icon, Rect, hsv, mix, to_hsv, turn};
use crate::view::{self, View};
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

pub use open::{Entry, Is};
pub use pdf::P;

pub trait Host {
    /// What is at an address (`Entry::to`), or "places": those beside the list.
    fn list(&mut self, to: &str) -> Result<Vec<Entry>, String>;
    /// Row `k` of the last `list` was opened: it comes first in Recent.
    fn opened(&mut self, k: usize);
    /// The picture in row `k` of the last `list`.
    fn read(&mut self, k: usize) -> Result<Vec<u8>, String>;
    /// Its first `n` bytes at most.
    fn start(&mut self, k: usize, n: usize) -> Result<Vec<u8>, String>;
    /// Save as `name` (`again`: this session's own file, written over; otherwise a
    /// free name like it is used). Returns the name and folder.
    fn save(&mut self, name: &str, again: bool, data: &[u8]) -> Result<(String, String), String>;
    /// False: too large for the clipboard.
    fn copy(&mut self, w: usize, h: usize, px: &[u32]) -> bool;
    fn paste(&mut self) -> Option<file::Picture>;
    /// The clipboard's text, for typing; and text for it.
    fn paste_text(&mut self) -> Option<String>;
    fn copy_text(&mut self, t: &str);
    /// Settings to have again after the next start, and those kept last.
    fn keep(&mut self, t: &str);
    fn kept(&mut self) -> String;
    /// Milliseconds since start-up, when what is being handled happened.
    fn now(&mut self) -> u64;
    /// The same clock right now: opening or saving a big file takes seconds.
    fn clock(&mut self) -> u64;
    /// Show this part of the window on the screen now.
    fn present(&mut self, a: Area);
}

/// The desktop's clipboard, for text boxes.
struct Board<'a>(&'a mut dyn Host);

impl crate::field::Clip for Board<'_> {
    fn get(&mut self) -> Option<String> {
        self.0.paste_text()
    }
    fn set(&mut self, t: &str) {
        self.0.copy_text(t);
    }
}

/// What was touched or pressed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Act {
    Undo,
    Redo,
    New,
    Open,
    Save,
    Fit,
    Panel,
    Tool(Tool),
    Size,
    Opacity,
    Hue,
    Shade,
    Swatch(u8),
    Brush(u8),
    /// The brushes' list, and the settings of the one in use (`brush::Set`).
    Brushes,
    BrushEdit,
    BrushSet(u8),
    BrushReset,
    /// The colour palettes; the colour in use goes into one's own.
    Palettes,
    Palette(u8),
    KeepColor,
    Eye(u8),
    /// The layers panel: a layer (its picture, its mask), the list, the buttons.
    Layer(u8),
    Mask(u8),
    Layers,
    LayerOpacity,
    Do(Cmd),
    Modes,
    Mode(u8),
    Lock,
    MaskButton,
    MaskInvert,
    MaskApply,
    MaskDelete,
    /// The panel's halves in a low window.
    Tab(u8),
    /// A sheet: its rows and buttons.
    Row(u16),
    List,
    Close,
    SheetSave,
    SheetDrop,
    SaveLayers,
    SavePhotoshop,
    SavePicture,
    SaveJpeg,
    /// The Open window.
    OpenChosen,
    Recent,
    Place(u8),
    Drive(u8),
    Crumb(u8),
    Back,
    Forward,
    FolderUp,
    AsList(bool),
    Find,
    /// How good a JPEG gets.
    Quality(u8),
    /// Paint (0) or Photo (1).
    Switch(u8),
    /// The Photo card: its tabs, a slider (`adjust::LIGHTS`, then the levels), the
    /// curve and which colour it is for.
    EditTab(u8),
    Value(u8),
    Curve,
    Channel(u8),
    Auto,
    Reset,
    /// The crop tool: straighten, the frame's shape, the ways out.
    Angle,
    Shape(u8),
    CropDone,
    CropLeave,
    /// The resize sheet: its slider (percent), a longer side, and the go-ahead.
    Scale,
    Side(u16),
    ScaleDone,
    /// The bar of the selecting and retouching tools (see `tools`).
    Join(u8),
    Ellipse(bool),
    Tolerance,
    Joined,
    Feather,
    StampFrom,
    Sharpen(bool),
    /// The bar of the tools that make something (see `make`).
    Form(u8),
    Filled(bool),
    Equal,
    FadeEnd(u8),
    FadeSwap,
    FadeOut,
    FadeRound(bool),
    Face(u8),
    Bold,
    Align(u8),
    /// The keyboard on the screen: show or hide it, and its keys.
    Keys,
    Key(u8),
    TextDone,
    SavePdf,
    /// While a PDF is open (see `pdf`).
    Pdf(P),
    /// The sheet itself or the dimmed window behind it.
    Nothing,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Move,
    Select,
    Lasso,
    Wand,
    Hand,
    Brush,
    Eraser,
    Shape,
    Gradient,
    Text,
    Pick,
    Crop,
    Heal,
    Stamp,
    Blur,
}

/// A command from the menu bar or a key.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cmd {
    New,
    Open,
    Save,
    Undo,
    Redo,
    Copy,
    Paste,
    Clear,
    ZoomIn,
    ZoomOut,
    Fit,
    Actual,
    SaveAs,
    AddLayer,
    Duplicate,
    MergeDown,
    LayerUp,
    LayerDown,
    AddMask,
    DeleteLayer,
    Crop,
    Resize,
    TurnRight,
    TurnLeft,
    FlipX,
    FlipY,
    Light,
    Curves,
    Levels,
    SelectAll,
    Deselect,
    SelectRest,
    CopyLayer,
    CutLayer,
    MaskSelected,
    Fill,
    Cut,
    Find,
}

impl Cmd {
    /// By the number the desktop sends (src/drawapp.rs `command`).
    #[rustfmt::skip]
    pub const ALL: [Cmd; 38] = [
        Cmd::New, Cmd::Open, Cmd::Save, Cmd::Undo, Cmd::Redo, Cmd::Copy, Cmd::Paste, Cmd::Clear, Cmd::ZoomIn, Cmd::ZoomOut, Cmd::Fit, Cmd::Actual,
        Cmd::SaveAs, Cmd::AddLayer, Cmd::Duplicate, Cmd::MergeDown, Cmd::LayerUp, Cmd::LayerDown, Cmd::AddMask, Cmd::DeleteLayer,
        Cmd::Crop, Cmd::Resize, Cmd::TurnRight, Cmd::TurnLeft, Cmd::FlipX, Cmd::FlipY, Cmd::Light, Cmd::Curves, Cmd::Levels,
        Cmd::SelectAll, Cmd::Deselect, Cmd::SelectRest, Cmd::CopyLayer, Cmd::CutLayer, Cmd::MaskSelected, Cmd::Fill, Cmd::Cut,
        Cmd::Find,
    ];
}

#[derive(Clone, PartialEq)]
enum Sheet {
    None,
    New,
    Open,
    /// Unsaved changes: what to do after the answer.
    Unsaved(After),
    /// What kind of file to save, and what to do then.
    SaveAs(Option<After>),
    Modes,
    Mask,
    Resize,
    Brush,
    Palettes,
    /// Of a locked PDF.
    Password,
}

/// The kinds of file to save.
#[derive(Clone, Copy, PartialEq, Eq)]
enum As {
    Layers,
    Photoshop,
    Png,
    Jpeg,
    Pdf,
}

impl As {
    fn ext(self) -> &'static str {
        match self {
            As::Layers => ".ora",
            As::Photoshop => ".psd",
            As::Png => ".png",
            As::Jpeg => ".jpg",
            As::Pdf => ".pdf",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum After {
    Quit,
    New(u16),
    Open(u16),
    /// A picture handed over by Files (kept in `given`).
    Given,
    /// Pages of another file for the open PDF.
    Add(u16),
    /// A page of it as a picture.
    Picture(u16),
}

/// One finger (or the pointer).
#[derive(Clone, Copy)]
struct Finger {
    slot: u32,
    x: i32,
    y: i32,
    x0: i32,
    y0: i32,
    t0: u64,
    act: Option<Act>,
    /// On the picture area.
    stage: bool,
    moved: bool,
}

const EVERYWHERE: Area = Area { x0: 0, y0: 0, x1: i32::MAX, y1: i32::MAX };
const TOP: i32 = 72;
const RAIL: i32 = 84;
const PANEL: i32 = 430;

const BAR_BG: u32 = 0x1C2029;
const SIDE_BG: u32 = 0x171A22;
const CARD: u32 = 0x232733;
const BTN: u32 = 0x343946;
const BLUE: u32 = 0x0A84FF;
const ROW_ON: u32 = 0x0A4F99;
const TEXT: u32 = 0xE9EBF0;
const DIM: u32 = 0x9AA0AE;
const OFF: u32 = 0x565C6A;
const TRACK: u32 = 0x3A404D;

/// Below this height the panel shows colour and brushes, or the layers.
const WHOLE_PANEL: i32 = 850;
const ROW: i32 = 68;

const QUALITY: [(&str, u8); 3] = [("Small file", 75), ("Good", 92), ("Best", 100)];
/// Longer sides to resize to.
const SIDES: [u16; 4] = [1080, 1920, 2560, 3840];

/// From the top of the window's left side.
#[rustfmt::skip]
const TOOLS: [(Icon, Tool); 15] = [
    (Icon::Move, Tool::Move), (Icon::Select, Tool::Select), (Icon::Lasso, Tool::Lasso), (Icon::Wand, Tool::Wand), (Icon::Crop, Tool::Crop),
    (Icon::Brush, Tool::Brush), (Icon::Eraser, Tool::Eraser), (Icon::Shapes, Tool::Shape), (Icon::Gradient, Tool::Gradient), (Icon::Text, Tool::Text),
    (Icon::Heal, Tool::Heal), (Icon::Stamp, Tool::Stamp), (Icon::Blur, Tool::Blur),
    (Icon::Pick, Tool::Pick), (Icon::Hand, Tool::Hand),
];
/// The folder `Host::save` puts files in.
const SAVED_IN: &str = "Pictures";
/// And PDF files.
const PDFS_IN: &str = "Documents";
const SHEETS: [(&str, usize, usize); 4] = [("Screen", 1800, 1200), ("Square", 2048, 2048), ("A4 page", 1654, 2339), ("4K", 3840, 2160)];

/// `opened`: not a row of the list, but the picture the desktop gave.
pub const GIVEN: usize = usize::MAX;

/// Is the picture in a file?
#[derive(Clone, Copy, PartialEq)]
enum Filed {
    /// It is the empty one Draw starts with.
    New,
    No,
    Yes,
}

pub struct App {
    pub doc: Doc,
    view: View,
    pub w: usize,
    pub h: usize,
    /// The picture's name, and whether it is a photo (or an empty sheet).
    name: String,
    photo: bool,
    /// The file this session saved to, or the layered one it opened.
    saved: Option<String>,
    /// The picture is in a file just as it is (when nothing is unsaved).
    filed: Filed,
    pub tool: Tool,
    brush: usize,
    kit: kit::Kit,
    tools: tools::Settings,
    making: make::Making,
    /// Size and opacity of the brush, the eraser, the retouching tools, shapes and text.
    size: [f32; 5],
    opacity: [f32; 5],
    hue: f32,
    sat: f32,
    val: f32,
    panel: bool,
    sheet: Sheet,
    browse: open::Browse,
    /// Where the layers list was when a finger started dragging it.
    scroll0: i32,
    /// Where it is now (it keeps its place while sheets come and go).
    lscroll: i32,
    /// 1: the layers show in a window too low for the whole panel.
    tab: u8,
    /// Photo mode: the panel shows light, curves and levels instead of paint.
    editing: bool,
    edit: u8,
    channel: u8,
    grab: Option<photo::Grab>,
    /// How often each brightness occurs below the adjustment; worked out when shown.
    seen: Option<photo::Seen>,
    crop: Option<crop::Crop>,
    /// The resize sheet's slider, and the JPEG quality chosen.
    percent: f32,
    quality: u8,
    fingers: Vec<Finger>,
    pen: Option<(u32, Pen, u64)>,
    /// Two fingers on the picture: their last middle and distance; when it began and
    /// how far they went (a tap with two fingers is Undo).
    pinch: Option<Pinch>,
    pub hits: Vec<(Rect, Act)>,
    toast: Option<(String, u64)>,
    given: Option<(String, Vec<u8>)>,
    /// A PDF is open instead of a picture; one waits for its password.
    pdf: Option<alloc::boxed::Box<pdf::Reader>>,
    locked: Option<alloc::boxed::Box<pdf::Locked>>,
    pub quit: bool,
    /// Needs drawing: the picture area, everything around it.
    stale_stage: bool,
    stale_all: bool,
}

#[derive(Clone, Copy)]
struct Pinch {
    a: u32,
    b: u32,
    mx: f32,
    my: f32,
    d: f32,
    t0: u64,
    moved: f32,
}

impl App {
    pub fn new(w: usize, h: usize) -> App {
        let doc = Doc::blank(1800, 1200, 0xFFFFFF);
        let mut a = App {
            doc,
            view: View { zoom: 1.0, x: 0.0, y: 0.0 },
            w,
            h,
            name: String::from("Drawing"),
            photo: false,
            saved: None,
            filed: Filed::New,
            tool: Tool::Brush,
            brush: 0,
            kit: kit::Kit::default(),
            tools: tools::Settings::default(),
            making: make::Making::default(),
            size: [14.0, 60.0, 60.0, 12.0, 90.0],
            opacity: [1.0; 5],
            hue: 0.0,
            sat: 0.0,
            val: 0.0,
            panel: w >= 1100,
            sheet: Sheet::None,
            browse: open::Browse::default(),
            scroll0: 0,
            lscroll: 0,
            tab: 0,
            editing: false,
            edit: 0,
            channel: 0,
            grab: None,
            seen: None,
            crop: None,
            percent: 100.0,
            quality: 1,
            fingers: Vec::new(),
            pen: None,
            pinch: None,
            hits: Vec::new(),
            toast: None,
            given: None,
            pdf: None,
            locked: None,
            quit: false,
            stale_stage: true,
            stale_all: true,
        };
        a.set_color(0x2F7DE1);
        a.fit();
        a
    }

    fn set_color(&mut self, c: u32) {
        let (h, s, v) = to_hsv(c);
        // Greys have no hue: keep the ring where it is.
        if s > 0.0 && v > 0.0 {
            self.hue = h;
        }
        (self.sat, self.val) = (s, v);
        self.stale_all = true;
    }

    fn color(&self) -> u32 {
        hsv(self.hue, self.sat, self.val)
    }

    /// Where the picture shows.
    pub fn stage(&self) -> Rect {
        if self.pdf.is_some() {
            return self.pdf_stage();
        }
        let p = if self.panel { PANEL.min(self.w as i32 - RAIL) } else { 0 };
        Rect::new(RAIL, TOP, (self.w as i32 - RAIL - p).max(0), (self.h as i32 - TOP).max(0))
    }

    fn fit(&mut self) {
        let s = self.stage();
        self.view = View::fit(&self.doc, s.w.max(100) as usize, s.h.max(100) as usize, 40.0);
        self.stale_all = true;
    }

    /// Another look: draw everything again.
    pub fn redraw(&mut self) {
        self.stale_all = true;
    }

    /// The window changed size.
    pub fn resize(&mut self, w: usize, h: usize) {
        if (w, h) == (self.w, self.h) {
            return;
        }
        if self.pdf.is_some() {
            (self.w, self.h) = (w, h);
            return self.pdf_resized();
        }
        let (was, narrow) = (self.stage(), self.w < 1100);
        let fitted = self.view == View::fit(&self.doc, was.w.max(100) as usize, was.h.max(100) as usize, 40.0);
        (self.w, self.h) = (w, h);
        if (w < 1100) != narrow {
            self.panel = w >= 1100;
        }
        let s = self.stage();
        if self.crop.is_some() {
            self.crop_view();
        } else if fitted {
            self.fit();
        } else {
            self.view.x += (s.w - was.w) as f32 / 2.0;
            self.view.y += (s.h - was.h) as f32 / 2.0;
            self.view.hold(&self.doc, s.w.max(1) as usize, s.h.max(1) as usize);
        }
        self.stale_all = true;
    }

    fn which(&self) -> usize {
        match self.tool {
            Tool::Eraser => 1,
            t if t.retouches() => 2,
            Tool::Shape => 3,
            Tool::Text => 4,
            _ => 0,
        }
    }

    /// The least and the most of the size slider.
    fn sizes(&self) -> (f32, f32) {
        if self.tool == Tool::Text { (10.0, 1000.0) } else { (1.0, 500.0) }
    }

    fn say(&mut self, t: String, now: u64) {
        // (Long ones take longer to read.)
        let time = 3500.max(t.chars().count() as u64 * 70);
        self.toast = Some((t, now + time));
        self.stale_stage = true;
    }

    // ---- fingers ----

    pub fn down(&mut self, host: &mut dyn Host, slot: u32, x: i32, y: i32) {
        if self.pdf.is_some() && self.sheet == Sheet::None {
            return self.pdf_down(host, slot, x, y);
        }
        self.fingers.retain(|f| f.slot != slot);
        let now = host.now();
        let act = self.hits.iter().rev().find(|(r, _)| r.has(x, y)).map(|h| h.1);
        let stage = act.is_none() && self.stage().has(x, y);
        self.fingers.push(Finger { slot, x, y, x0: x, y0: y, t0: now, act, stage, moved: false });
        match act {
            Some(Act::List | Act::Row(_)) => self.browse.scroll0 = self.browse_scrolled(),
            Some(Act::Layers | Act::Layer(_) | Act::Mask(_)) => self.scroll0 = self.lscroll,
            Some(Act::Brushes | Act::Brush(_)) => self.kit.scroll0 = self.kit.scroll,
            Some(Act::Key(k)) => self.screen_key(k, now),
            Some(Act::LayerOpacity) => {
                let (level, seen) = self.on_screen();
                self.doc.look_begin(level, seen);
            }
            Some(a @ (Act::Value(_) | Act::Curve)) => {
                if !self.edit_begin(a, x, y, now) {
                    self.fingers.pop();
                    return self.draw_changes(host);
                }
            }
            _ => {}
        }
        if let Some(a) = act {
            self.drag(a, x, y);
            self.draw_changes(host);
            return;
        }
        if !stage {
            return;
        }
        let on: Vec<Finger> = self.fingers.iter().filter(|f| f.stage).copied().collect();
        if on.len() == 2 && self.pinch.is_none() {
            // A second finger soon after the first, or before it went anywhere: they
            // move the picture. Later than that it's a resting hand: ignored.
            let first = on[0];
            if self.pen.is_none() || now - first.t0 < 250 || !first.moved {
                self.pen = None;
                let a = self.doc.stroke_cancel();
                self.show_doc(host, a);
                self.stale_all |= self.tool.retouches(); // (a new layer went again)
                self.tools.at = None;
                self.draft_cancel();
                self.crop_up();
                let (ax, ay, bx, by) = (first.x as f32, first.y as f32, x as f32, y as f32);
                self.pinch = Some(Pinch { a: first.slot, b: slot, mx: (ax + bx) / 2.0, my: (ay + by) / 2.0, d: libm::hypotf(ax - bx, ay - by).max(1.0), t0: now, moved: 0.0 });
            }
            return;
        }
        if on.len() != 1 {
            return;
        }
        let (px, py) = self.to_doc(x, y);
        match self.tool {
            Tool::Hand => {}
            Tool::Crop => self.crop_down(x, y),
            Tool::Pick => self.pick(px, py),
            t if t.drafts() => self.draft_begin(px, py, now),
            Tool::Heal | Tool::Stamp | Tool::Blur => {
                if self.retouch_down(px, py, now) {
                    // (The stamp and the healing brush have firm middles.)
                    let kind = if self.tool == Tool::Blur { Brush::SOFT } else { Brush::FIRM };
                    self.pen = Some((slot, Pen::down(&mut self.doc, kind, self.size[2], px, py), now));
                    let a = self.doc.stroke_apply();
                    self.show_doc(host, a);
                }
            }
            _ => {
                let k = self.which();
                let (erase, kind) = (k == 1, if k == 1 { Brush::ROUND } else { self.kit.brushes[self.brush] });
                if let Some(why) = self.doc.refuses() {
                    self.say(String::from(why), now);
                    self.draw_changes(host);
                    return;
                }
                self.doc.stroke_begin(self.color(), (self.opacity[k] * 255.0 + 0.5) as u32, erase);
                let pen = Pen::down(&mut self.doc, kind, self.size[k], px, py);
                self.pen = Some((slot, pen, now));
                let a = self.doc.stroke_apply();
                self.show_doc(host, a);
            }
        }
        self.draw_changes(host);
    }

    pub fn moved(&mut self, host: &mut dyn Host, slot: u32, x: i32, y: i32) {
        self.moved_quiet(host, slot, x, y);
        self.settle(host);
    }

    /// Take a move without showing it yet (several often wait in line: `settle`
    /// shows them together).
    pub fn moved_quiet(&mut self, host: &mut dyn Host, slot: u32, x: i32, y: i32) {
        if self.pdf.is_some() && self.sheet == Sheet::None {
            return self.pdf_moved(host, slot, x, y);
        }
        let now = host.now();
        let jump = self.h as i32 / 3;
        let Some(f) = self.fingers.iter_mut().find(|f| f.slot == slot) else { return };
        let (lx, ly) = (f.x, f.y);
        if f.stage && self.pen.as_ref().is_some_and(|p| p.0 == slot && now - p.2 < 30) && (x - lx).abs().max((y - ly).abs()) > jump {
            return; // a glitch of the panel, not a finger
        }
        (f.x, f.y) = (x, y);
        if (x - f.x0).abs() + (y - f.y0).abs() > 14 {
            f.moved = true;
        }
        let f = *f;
        if let Some(a) = f.act {
            if matches!(a, Act::List | Act::Row(_)) && f.moved {
                self.browse_scroll(self.browse.scroll0 - (y - f.y0), now);
            } else if matches!(a, Act::Layers | Act::Layer(_) | Act::Mask(_)) && f.moved {
                self.lscroll = self.scroll0 - (y - f.y0);
                self.stale_all = true;
            } else if matches!(a, Act::Brushes | Act::Brush(_)) && f.moved {
                self.kit.scroll = self.kit.scroll0 - (y - f.y0);
                self.stale_all = true;
            } else {
                self.drag(a, x, y);
            }
            return;
        }
        if let Some(mut p) = self.pinch {
            let at = |s: u32| self.fingers.iter().find(|f| f.slot == s).map(|f| (f.x as f32, f.y as f32));
            if let (Some(a), Some(b)) = (at(p.a), at(p.b)) {
                let (mx, my) = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
                let d = libm::hypotf(a.0 - b.0, a.1 - b.1).max(1.0);
                p.moved += libm::hypotf(mx - p.mx, my - p.my) + libm::fabsf(d - p.d);
                // A tap wobbles a little: nothing moves until they really do.
                if p.moved > 16.0 {
                    let s = self.stage();
                    self.view.x += mx - p.mx;
                    self.view.y += my - p.my;
                    self.view.zoom_at(d / p.d, mx - s.x as f32, my - s.y as f32);
                    self.view.hold(&self.doc, s.w as usize, s.h as usize);
                    self.stale_stage = true;
                }
                (p.mx, p.my, p.d) = (mx, my, d);
                self.pinch = Some(p);
            }
            return;
        }
        if !f.stage {
            return;
        }
        let (px, py) = self.to_doc(x, y);
        match self.tool {
            Tool::Hand => {
                let s = self.stage();
                self.view.x += (x - lx) as f32;
                self.view.y += (y - ly) as f32;
                self.view.hold(&self.doc, s.w as usize, s.h as usize);
                self.stale_stage = true;
            }
            Tool::Crop => self.crop_move(x, y),
            Tool::Pick => self.pick(px, py),
            t if t.drafts() => self.draft_move(px, py, (x - lx, y - ly), f.moved),
            _ => {
                if let Some((s, pen, t)) = self.pen.as_mut() {
                    if *s == slot {
                        pen.to(&mut self.doc, px, py, (now - *t) as f32);
                        *t = now;
                        if self.tool == Tool::Stamp {
                            self.tools.next = Some((px, py));
                        }
                    }
                }
            }
        }
    }

    /// A brush stroke or a shape is being drawn.
    pub fn painting(&self) -> bool {
        self.pen.is_some() || matches!(self.tools.draft, Some(tools::Draft::Figure(..)))
    }

    /// Show what moves did.
    pub fn settle(&mut self, host: &mut dyn Host) {
        self.make_show(host);
        if self.pen.is_some() {
            let a = self.doc.stroke_apply();
            self.show_doc(host, a);
            if let Some(p) = self.tools.next.take() {
                let was = self.mark();
                self.tools.at = Some(p);
                self.mark_moved(host, was);
            }
        }
        self.draw_changes(host);
    }

    pub fn up(&mut self, host: &mut dyn Host, slot: u32) {
        if self.pdf.is_some() && self.sheet == Sheet::None {
            return self.pdf_up(host, slot);
        }
        let now = host.now();
        let Some(i) = self.fingers.iter().position(|f| f.slot == slot) else { return };
        let f = self.fingers.remove(i);
        if self.pen.as_ref().is_some_and(|p| p.0 == slot) {
            if let Some((_, mut pen, _)) = self.pen.take() {
                let (px, py) = self.to_doc(f.x, f.y);
                pen.up(&mut self.doc, px, py);
                let a = self.doc.stroke_end();
                self.show_doc(host, a);
                self.stamp_up();
                self.stale_all = true; // (Undo lights up)
            }
        }
        if let Some(p) = self.pinch.filter(|p| p.a == slot || p.b == slot) {
            if p.moved <= 16.0 && now - p.t0 < 350 {
                self.act(host, Act::Undo);
            }
            self.pinch = None;
            // The finger still down does nothing more.
            for g in &mut self.fingers {
                g.stage = false;
            }
        }
        if f.stage && self.crop.is_some() {
            self.crop_up();
        }
        if f.stage {
            self.draft_end(f.moved, now);
        }
        if let Some(a) = f.act {
            let still = self.hits.iter().rev().find(|(r, _)| r.has(f.x, f.y)).map(|h| h.1) == Some(a);
            let list = matches!(a, Act::Row(_) | Act::Layer(_) | Act::Mask(_) | Act::Brush(_)) && f.moved;
            if matches!(a, Act::LayerOpacity | Act::Value(_) | Act::Curve) {
                self.doc.look_end();
                self.grab = None;
            } else if matches!(a, Act::Tolerance | Act::Feather) {
                self.tools_let_go(a);
            } else if matches!(a, Act::BrushSet(_)) {
                self.brush_kept(host);
            } else if still && !list {
                self.act(host, a);
            }
            self.stale_all = true;
        }
        self.seen = None; // (what is below may have changed)
        self.draw_changes(host);
    }

    /// The desktop took the fingers for one of its own gestures.
    pub fn cancel(&mut self, host: &mut dyn Host) {
        if self.pdf.is_some() && self.sheet == Sheet::None {
            return self.pdf_cancel(host);
        }
        self.fingers.clear();
        self.pinch = None;
        self.pen = None;
        let a = self.doc.stroke_cancel();
        self.show_doc(host, a);
        self.doc.look_end();
        self.grab = None;
        self.crop_up();
        self.draft_cancel();
        self.tools.at = None;
        self.stale_all = true;
        self.draw_changes(host);
    }

    /// A wheel or two fingers on a touchpad: `steps` up (positive) or down.
    pub fn wheel(&mut self, host: &mut dyn Host, x: i32, y: i32, steps: i32, zoom: bool) {
        if self.pdf.is_some() && self.sheet == Sheet::None {
            return self.pdf_wheel(host, x, y, steps, zoom);
        }
        if self.sheet == Sheet::Open {
            let now = host.now();
            self.browse_scroll(self.browse_scrolled() - steps * 60, now);
        } else if self.sheet == Sheet::None && self.pen.is_none() {
            let s = self.stage();
            if self.rect_of(Act::Brushes).is_some_and(|r| r.has(x, y)) {
                self.kit.scroll -= steps * 52;
                self.stale_all = true;
                return self.draw_changes(host);
            }
            if x >= s.x + s.w {
                self.lscroll -= steps * 60;
                self.stale_all = true;
                return self.draw_changes(host);
            }
            if zoom {
                self.view.zoom_at(libm::powf(1.15, steps as f32), (x - s.x) as f32, (y - s.y) as f32);
            } else {
                self.view.y += steps as f32 * 60.0;
            }
            self.view.hold(&self.doc, s.w as usize, s.h as usize);
            self.stale_stage = true;
        }
        self.draw_changes(host);
    }

    fn to_doc(&self, x: i32, y: i32) -> (f32, f32) {
        let s = self.stage();
        self.view.to_doc((x - s.x) as f32 + 0.5, (y - s.y) as f32 + 0.5)
    }

    /// The size the picture shows at (see `view::level`) and the part in view.
    fn on_screen(&self) -> (usize, Area) {
        let s = self.stage();
        let (a, b) = (self.view.to_doc(0.0, 0.0), self.view.to_doc(s.w as f32, s.h as f32));
        (view::level(&self.doc, self.view.zoom).0, Area::new(a.0 as i32 - 2, a.1 as i32 - 2, b.0 as i32 + 3, b.1 as i32 + 3))
    }

    fn rect_of(&self, a: Act) -> Option<Rect> {
        self.hits.iter().find(|h| h.1 == a).map(|h| h.0)
    }

    fn pick(&mut self, x: f32, y: f32) {
        if let Some(c) = self.doc.color_at(libm::floorf(x) as i32, libm::floorf(y) as i32) {
            self.set_color(c);
        }
    }

    /// A finger on a slider or the colour ring.
    fn drag(&mut self, a: Act, x: i32, y: i32) {
        let Some(r) = self.rect_of(a) else { return };
        let k = self.which();
        match a {
            Act::Size => {
                // Finer at the small end.
                let (lo, hi) = self.sizes();
                let t = 1.0 - ((y - r.y - 20) as f32 / (r.h - 40).max(1) as f32).clamp(0.0, 1.0);
                self.size[k] = libm::roundf(lo * libm::powf(hi / lo, t));
            }
            Act::Opacity => {
                let t = 1.0 - ((y - r.y - 20) as f32 / (r.h - 40).max(1) as f32).clamp(0.0, 1.0);
                self.opacity[k] = (libm::roundf(t * 100.0) / 100.0).max(0.01);
            }
            Act::LayerOpacity => {
                let t = ((x - r.x - 16) as f32 / (r.w - 32).max(1) as f32).clamp(0.0, 1.0);
                self.doc.set_opacity((libm::roundf(t * 100.0) * 2.55 + 0.5) as u8);
            }
            Act::Value(_) | Act::Curve => self.edit_drag(a, r, x, y),
            Act::Angle => self.crop_angle((x - r.x - 16) as f32 / (r.w - 32).max(1) as f32),
            Act::Tolerance | Act::Feather => self.tools_drag(a, ((x - r.x - 16) as f32 / (r.w - 32).max(1) as f32).clamp(0.0, 1.0)),
            Act::BrushSet(k) => self.brush_set(k as usize, (x - r.x - 16) as f32 / (r.w - 32).max(1) as f32),
            Act::Scale => {
                let t = ((x - r.x - 16) as f32 / (r.w - 32).max(1) as f32).clamp(0.0, 1.0);
                self.percent = libm::roundf(10.0 + t * 190.0);
            }
            Act::Hue => {
                let (cx, cy) = r.mid();
                let d = libm::atan2f((x - cx) as f32, -(y - cy) as f32).to_degrees();
                self.hue = turn(d + 360.0, 360.0);
            }
            Act::Shade => {
                self.sat = ((x - r.x) as f32 / (r.w - 1) as f32).clamp(0.0, 1.0);
                self.val = 1.0 - ((y - r.y) as f32 / (r.h - 1) as f32).clamp(0.0, 1.0);
            }
            _ => {}
        }
        self.words_follow();
        self.stale_all = true;
    }

    // ---- doing things ----

    fn act(&mut self, host: &mut dyn Host, a: Act) {
        if self.pdf_takes(host, a) {
            return;
        }
        let now = host.now();
        let size = (self.doc.w, self.doc.h);
        // Anything that isn't the crop tool's own ends it.
        if self.crop.is_some() && !matches!(a, Act::Angle | Act::Shape(_) | Act::CropDone | Act::CropLeave | Act::Panel | Act::Fit | Act::Nothing | Act::Tool(Tool::Crop) | Act::Do(Cmd::TurnRight | Cmd::FlipX)) {
            self.crop_leave();
        }
        // Text is done when something else begins.
        #[rustfmt::skip]
        let words = matches!(a, Act::Size | Act::Hue | Act::Shade | Act::Swatch(_) | Act::Palettes | Act::Palette(_) | Act::KeepColor | Act::Close | Act::Tab(_) | Act::Panel | Act::Fit
            | Act::Tool(Tool::Text) | Act::Face(_) | Act::Bold | Act::Align(_) | Act::Keys | Act::Key(_) | Act::TextDone | Act::Layers | Act::Brushes | Act::Nothing);
        if self.typing() && !words {
            let layers = self.doc.layers.len();
            let some = self.words_done();
            // (With nothing typed, Undo only takes that back; and layers have moved up.)
            if (a == Act::Undo && !some) || (layers != self.doc.layers.len() && matches!(a, Act::Layer(_) | Act::Mask(_) | Act::Eye(_))) {
                return;
            }
        }
        match a {
            Act::Undo | Act::Redo => {
                if self.painting() {
                    return;
                }
                if !(if a == Act::Undo { self.doc.undo() } else { self.doc.redo() }) {
                    self.say(String::from(if a == Act::Undo { "Nothing to undo" } else { "Nothing to redo" }), now);
                }
                if (self.doc.w, self.doc.h) != size {
                    self.fit();
                }
                self.stale_all = true;
            }
            Act::New => self.open_sheet(Sheet::New),
            Act::Open => {
                self.open_window(host);
            }
            Act::Save => self.save_or_ask(host, None),
            Act::Fit if self.crop.is_some() => self.crop_view(),
            Act::Fit => self.fit(),
            Act::Panel => {
                let was = self.stage();
                self.panel = !self.panel;
                let s = self.stage();
                self.view.x += (s.w - was.w) as f32 / 2.0;
                if self.crop.is_some() {
                    self.crop_view();
                }
                self.stale_all = true;
            }
            Act::Tool(Tool::Crop) => {
                if self.crop.is_none() {
                    self.crop_start();
                }
            }
            Act::Tool(t) => {
                self.tool = t;
                self.stale_all = true;
            }
            Act::Swatch(k) => {
                if let Some(&c) = self.kit.colors().get(k as usize) {
                    self.set_color(c);
                }
                if !matches!(self.tool, Tool::Brush | Tool::Shape | Tool::Gradient | Tool::Text) {
                    self.tool = Tool::Brush;
                }
            }
            Act::Brush(k) => {
                self.brush = k as usize % Brush::READY.len();
                self.tool = Tool::Brush;
                self.stale_all = true;
            }
            Act::Eye(l) => {
                let on = self.doc.layers[l as usize].visible;
                self.doc.set_visible(l as usize, !on);
                self.stale_all = true;
            }
            Act::Layer(l) => {
                self.doc.select(l as usize, false);
                // An adjustment: its settings come up.
                if let Some(a) = &self.doc.layers[self.doc.active].look.adjust {
                    self.edit = match a.kind {
                        adjust::Kind::Light(_) => self.edit.min(1),
                        adjust::Kind::Curves(_) => 2,
                        adjust::Kind::Levels(_) => 3,
                    };
                    self.editing = true;
                }
                self.stale_all = true;
            }
            Act::Mask(l) => {
                self.doc.select(l as usize, true);
                self.say(String::from("On the mask: the brush hides the layer, the eraser shows it"), now);
                self.stale_all = true;
            }
            Act::Do(c) => self.command(host, c),
            Act::Pdf(p) => self.pdf_act(host, p),
            Act::Modes => self.open_sheet(Sheet::Modes),
            Act::Mode(k) => {
                let look = self.doc.layers[self.doc.active].look.clone();
                self.doc.set_look(Look { mode: Mode::ALL[k as usize % Mode::ALL.len()], ..look });
                self.open_sheet(Sheet::None);
            }
            Act::Lock => {
                let look = self.doc.layers[self.doc.active].look.clone();
                self.doc.set_look(Look { locked: !look.locked, ..look });
                self.stale_all = true;
            }
            Act::MaskButton => match self.doc.layers[self.doc.active].mask {
                None => self.command(host, Cmd::AddMask),
                Some(_) => self.open_sheet(Sheet::Mask),
            },
            Act::MaskInvert | Act::MaskDelete | Act::MaskApply => {
                self.open_sheet(Sheet::None);
                match a {
                    Act::MaskInvert => self.doc.invert_mask(),
                    Act::MaskDelete => self.doc.delete_mask(),
                    _ => {
                        let r = self.doc.apply_mask();
                        self.said(r, now);
                    }
                }
            }
            Act::Tab(k) => {
                self.tab = k;
                self.stale_all = true;
            }
            Act::SaveLayers | Act::SavePhotoshop | Act::SavePicture | Act::SaveJpeg | Act::SavePdf => {
                if let Sheet::SaveAs(after) = self.sheet.clone() {
                    self.sheet = Sheet::None;
                    let how = match a {
                        Act::SaveLayers => As::Layers,
                        Act::SavePhotoshop => As::Photoshop,
                        Act::SaveJpeg => As::Jpeg,
                        Act::SavePdf => As::Pdf,
                        _ => As::Png,
                    };
                    if self.save(host, how) {
                        if let Some(after) = after {
                            self.go(host, after);
                        }
                    }
                }
            }
            Act::Row(k) if self.sheet == Sheet::New => self.go_or_ask(host, After::New(k)),
            Act::Row(_) | Act::OpenChosen | Act::Recent | Act::Place(_) | Act::Drive(_) | Act::Crumb(_) | Act::Back | Act::Forward | Act::FolderUp | Act::AsList(_) | Act::Find => self.browse_act(host, a),
            Act::Close => self.open_sheet(Sheet::None),
            Act::SheetSave => {
                if let Sheet::Unsaved(after) = self.sheet.clone() {
                    self.sheet = Sheet::None;
                    self.save_or_ask(host, Some(after));
                }
            }
            Act::SheetDrop => {
                if let Sheet::Unsaved(after) = self.sheet.clone() {
                    self.sheet = Sheet::None;
                    self.go(host, after);
                }
            }
            Act::Quality(k) => {
                self.quality = k;
                self.stale_all = true;
            }
            Act::Switch(k) => {
                self.editing = k == 1;
                self.stale_all = true;
            }
            Act::EditTab(k) => {
                self.edit = k;
                self.stale_all = true;
            }
            Act::Channel(k) => {
                self.channel = k;
                self.stale_all = true;
            }
            Act::Auto => self.edit_auto(now),
            Act::Reset => self.edit_reset(now),
            Act::Shape(k) => self.crop_shape(k as usize),
            Act::CropDone => self.crop_done(host),
            Act::CropLeave => self.crop_leave(),
            Act::Side(n) => {
                self.percent = n as f32 * 100.0 / self.doc.w.max(self.doc.h) as f32;
                self.stale_all = true;
            }
            Act::ScaleDone => {
                let (w, h) = self.scaled();
                self.open_sheet(Sheet::None);
                if (w, h) != size {
                    self.reshape(host, Shape::Resize(w, h));
                }
            }
            Act::Join(_) | Act::Ellipse(_) | Act::Joined | Act::StampFrom | Act::Sharpen(_) => self.tools_act(a),
            Act::BrushEdit | Act::BrushReset | Act::Palettes | Act::Palette(_) | Act::KeepColor => self.kit_act(host, a),
            Act::Form(_) | Act::Filled(_) | Act::Equal | Act::FadeEnd(_) | Act::FadeSwap | Act::FadeOut | Act::FadeRound(_) => self.make_act(a),
            Act::Face(_) | Act::Bold | Act::Align(_) | Act::Keys | Act::TextDone => self.make_act(a),
            Act::Key(_) | Act::Brushes | Act::BrushSet(_) => {}
            Act::Value(_) | Act::Curve | Act::Angle | Act::Scale | Act::Tolerance | Act::Feather => {}
            Act::Size | Act::Opacity | Act::Hue | Act::Shade | Act::List | Act::Layers | Act::LayerOpacity | Act::Nothing => {}
        }
        self.words_follow();
    }

    /// Say why something couldn't be done.
    fn said(&mut self, r: Result<(), &str>, now: u64) {
        if let Err(e) = r {
            self.say(String::from(e), now);
        }
        self.stale_all = true;
    }

    pub fn command(&mut self, host: &mut dyn Host, c: Cmd) {
        if self.sheet != Sheet::None || self.painting() {
            return;
        }
        if self.pdf.is_some() {
            return self.pdf_command(host, c);
        }
        if self.typing() && !matches!(c, Cmd::ZoomIn | Cmd::ZoomOut | Cmd::Fit | Cmd::Actual | Cmd::Undo) {
            self.words_done();
        }
        // (Zooming, and what the crop bar has too, go on with it.)
        if self.crop.is_some() && !matches!(c, Cmd::ZoomIn | Cmd::ZoomOut | Cmd::Fit | Cmd::Actual | Cmd::TurnRight | Cmd::TurnLeft | Cmd::FlipX | Cmd::FlipY | Cmd::Crop) {
            self.crop_leave();
        }
        self.seen = None;
        let now = host.now();
        let s = self.stage();
        match c {
            Cmd::New => self.act(host, Act::New),
            Cmd::Open => self.act(host, Act::Open),
            Cmd::Save => self.act(host, Act::Save),
            Cmd::Undo => self.act(host, Act::Undo),
            Cmd::Redo => self.act(host, Act::Redo),
            Cmd::Copy | Cmd::Cut if self.doc.selection().is_some() => {
                let Some(p) = self.doc.copy_selected() else { return };
                let ok = host.copy(p.0, p.1, &tools::on_white(&p.3));
                self.tools.copied = ok.then_some(p);
                let r = match self.doc.refuses() {
                    _ if !ok => Err("The selected part is too large to copy"),
                    Some(why) if c == Cmd::Cut => Err(why),
                    None if c == Cmd::Cut && !self.doc.clear() => Err("Copied. This layer has nothing there to cut."),
                    _ => Ok(()),
                };
                if r.is_ok() {
                    self.say(String::from(if c == Cmd::Cut { "Cut" } else { "Copied the selected part" }), now);
                }
                self.said(r, now);
            }
            Cmd::Cut => self.say(String::from("Select something to cut first"), now),
            Cmd::Copy => {
                let ok = host.copy(self.doc.w, self.doc.h, &self.doc.flat[0].2);
                self.say(String::from(if ok { "Copied the picture" } else { "The picture is too large to copy" }), now);
            }
            Cmd::Paste => match host.paste() {
                Some(p) => {
                    // What was copied here comes back see-through where it was, and in its
                    // place (the clipboard only keeps colours).
                    let own = self.tools.copied.as_ref().filter(|c| (c.0, c.1) == (p.w, p.h) && tools::on_white(&c.3).iter().zip(&p.px).all(|(a, b)| (a ^ b) & 0xFF_FFFF == 0));
                    let r = match own {
                        Some(c) => self.doc.paste_at(c.0, c.1, &c.3, c.2),
                        None => self.doc.paste(p.w, p.h, &p.px),
                    };
                    self.said(r, now);
                }
                None => self.say(String::from("There is no picture to paste"), now),
            },
            Cmd::Clear => {
                let r = match self.doc.refuses() {
                    Some(why) => Err(why),
                    None if self.doc.clear() => Ok(()),
                    None => Err("There is nothing on this layer"),
                };
                self.said(r, now);
            }
            Cmd::SelectAll | Cmd::Deselect | Cmd::SelectRest | Cmd::CopyLayer | Cmd::CutLayer | Cmd::MaskSelected | Cmd::Fill => self.select_command(c, now),
            Cmd::SaveAs => self.open_sheet(Sheet::SaveAs(None)),
            Cmd::AddLayer => {
                let r = self.doc.add_layer();
                self.said(r, now);
            }
            Cmd::Duplicate => {
                let r = self.doc.duplicate();
                self.said(r, now);
            }
            Cmd::MergeDown => {
                let r = self.doc.merge_down();
                self.said(r, now);
            }
            Cmd::DeleteLayer => {
                let r = self.doc.delete_layer();
                self.said(r, now);
            }
            Cmd::LayerUp | Cmd::LayerDown => {
                let up = c == Cmd::LayerUp;
                let r = if self.doc.shift_layer(up) { Ok(()) } else { Err(if up { "This layer is at the top" } else { "This layer is at the bottom" }) };
                self.said(r, now);
            }
            Cmd::AddMask => {
                self.doc.add_mask();
                self.doc.select(self.doc.active, true);
                self.say(String::from("On the mask: the brush hides the layer, the eraser shows it"), now);
                self.stale_all = true;
            }
            Cmd::Crop => self.act(host, Act::Tool(Tool::Crop)),
            Cmd::Resize => {
                self.percent = 100.0;
                self.open_sheet(Sheet::Resize);
            }
            Cmd::TurnRight => self.reshape(host, Shape::Right),
            Cmd::TurnLeft => self.reshape(host, Shape::Left),
            Cmd::FlipX => self.reshape(host, Shape::FlipX),
            Cmd::FlipY => self.reshape(host, Shape::FlipY),
            Cmd::Light | Cmd::Curves | Cmd::Levels => {
                (self.editing, self.tab) = (true, 0);
                self.edit = match c {
                    Cmd::Light => 0,
                    Cmd::Curves => 2,
                    _ => 3,
                };
                if !self.panel {
                    self.act(host, Act::Panel);
                }
                self.stale_all = true;
            }
            Cmd::ZoomIn | Cmd::ZoomOut => {
                self.view.zoom_at(if c == Cmd::ZoomIn { 1.25 } else { 0.8 }, s.w as f32 / 2.0, s.h as f32 / 2.0);
                self.view.hold(&self.doc, s.w as usize, s.h as usize);
                self.stale_stage = true;
            }
            Cmd::Find => self.say(String::from("Only PDF files have words to find"), now),
            Cmd::Fit => self.act(host, Act::Fit),
            Cmd::Actual => {
                self.view.zoom_at(1.0 / self.view.zoom, s.w as f32 / 2.0, s.h as f32 / 2.0);
                self.stale_stage = true;
            }
        }
        self.draw_changes(host);
    }

    /// A key that moves, selects, copies... in text (its USB code), with Ctrl or Shift held
    /// (bits 0 and 1).
    pub fn edit_key(&mut self, host: &mut dyn Host, mods: u8, code: u8) {
        use crate::field::{Edit, SHIFT, edit};
        if self.pdf_edit_key(host, mods, code) {
            return self.draw_changes(host);
        }
        let e = edit(mods, code);
        if self.sheet == Sheet::Open {
            if let Some(e) = e {
                self.browse_edit(host, e);
            }
        } else if self.sheet == Sheet::None && self.typing() {
            self.real_keys();
            match e {
                // A copied picture goes in as a picture.
                Some(Edit::Paste) if host.paste_text().is_none() => return self.command(host, Cmd::Paste),
                Some(e) => {
                    let was = self.typed_words();
                    self.words_edit(e, &mut Board(host));
                    // Nothing typed is left to undo: the text itself goes.
                    if e == Edit::Undo && was == self.typed_words() {
                        self.act(host, Act::Undo);
                    }
                }
                None if matches!(code, 0x51 | 0x52) => self.words_line(code == 0x52, mods & SHIFT != 0),
                None => {}
            }
        }
        self.draw_changes(host);
    }

    fn typed_words(&self) -> String {
        self.doc.typing().map_or(String::new(), |t| t.words.clone())
    }

    /// A plain key of a real keyboard.
    pub fn key(&mut self, host: &mut dyn Host, c: char) {
        if self.sheet == Sheet::Password || (self.sheet == Sheet::None && self.crop.is_none() && self.writing()) {
            self.real_keys();
        }
        self.given_key(host, c);
    }

    /// A key, whoever pressed it.
    pub fn given_key(&mut self, host: &mut dyn Host, c: char) {
        if self.sheet == Sheet::Open {
            self.browse_key(host, c);
            return self.draw_changes(host);
        }
        if self.sheet == Sheet::Password || (self.pdf.is_some() && self.sheet == Sheet::None) {
            return self.pdf_key(host, c);
        }
        if self.sheet != Sheet::None {
            match c {
                '\u{1b}' => self.act(host, Act::Close),
                '\r' if matches!(self.sheet, Sheet::Unsaved(_)) => self.act(host, Act::SheetSave),
                _ => {}
            }
            self.stale_all = true;
            return self.draw_changes(host);
        }
        if self.crop.is_some() && matches!(c, '\r' | '\u{1b}') {
            self.act(host, if c == '\r' { Act::CropDone } else { Act::CropLeave });
            return self.draw_changes(host);
        }
        if self.typing() {
            let now = host.now();
            match c {
                '\u{1b}' => self.act(host, Act::TextDone),
                '\r' => self.words_key('\n', now),
                c => self.words_key(c, now),
            }
            return self.draw_changes(host);
        }
        let k = self.which();
        let selected = self.doc.selection().is_some();
        match c.to_ascii_lowercase() {
            '\u{7f}' if selected => return self.command(host, Cmd::Clear),
            '\u{1b}' if selected => return self.command(host, Cmd::Deselect),
            'v' => self.act(host, Act::Tool(Tool::Move)),
            'm' => self.act(host, Act::Tool(Tool::Select)),
            'l' => self.act(host, Act::Tool(Tool::Lasso)),
            'w' => self.act(host, Act::Tool(Tool::Wand)),
            'j' => self.act(host, Act::Tool(Tool::Heal)),
            's' => self.act(host, Act::Tool(Tool::Stamp)),
            'r' => self.act(host, Act::Tool(Tool::Blur)),
            'c' => self.act(host, Act::Tool(Tool::Crop)),
            'b' => self.act(host, Act::Tool(Tool::Brush)),
            'e' => self.act(host, Act::Tool(Tool::Eraser)),
            'u' => self.act(host, Act::Tool(Tool::Shape)),
            'g' => self.act(host, Act::Tool(Tool::Gradient)),
            't' => self.act(host, Act::Tool(Tool::Text)),
            'h' => self.act(host, Act::Tool(Tool::Hand)),
            'i' => self.act(host, Act::Tool(Tool::Pick)),
            '[' => self.size[k] = libm::floorf(self.size[k] / 1.2).max(1.0),
            ']' => self.size[k] = libm::ceilf(self.size[k] * 1.2).min(500.0),
            '+' | '=' => return self.command(host, Cmd::ZoomIn),
            '-' => return self.command(host, Cmd::ZoomOut),
            '0' => self.act(host, Act::Fit),
            '1' => return self.command(host, Cmd::Actual),
            _ => return,
        }
        self.stale_all = true;
        self.draw_changes(host);
    }

    fn open_sheet(&mut self, s: Sheet) {
        if s == Sheet::None {
            (self.given, self.locked) = (None, None);
        }
        self.sheet = s;
        self.stale_all = true;
    }

    /// The window is closing. Sets `quit`, or asks about unsaved changes first.
    pub fn close(&mut self, host: &mut dyn Host) {
        self.go_or_ask(host, After::Quit);
        self.draw_changes(host);
    }

    /// Something didn't work before it got here.
    pub fn failed(&mut self, host: &mut dyn Host, why: String) {
        let now = host.clock();
        self.say(why, now);
        self.draw_changes(host);
    }

    /// Files' "Edit in Draw".
    pub fn give(&mut self, host: &mut dyn Host, name: String, data: Vec<u8>) {
        self.given = Some((name, data));
        self.go_or_ask(host, After::Given);
        self.draw_changes(host);
    }

    fn go_or_ask(&mut self, host: &mut dyn Host, after: After) {
        self.crop_leave();
        self.words_done();
        if self.pdf.as_ref().map_or(self.doc.dirty, |p| p.dirty()) {
            self.sheet = Sheet::Unsaved(after);
            self.stale_all = true;
        } else {
            self.sheet = Sheet::None;
            self.go(host, after);
        }
    }

    fn go(&mut self, host: &mut dyn Host, after: After) {
        self.stale_all = true;
        match after {
            After::Quit => self.quit = true,
            After::New(k) => {
                let (_, w, h) = SHEETS[k as usize % SHEETS.len()];
                self.set_doc(Doc::blank(w, h, 0xFFFFFF), String::from("Drawing"), false);
                self.saved = None;
                self.filed = Filed::No;
            }
            After::Open(k) => {
                let Some((name, ours)) = self.browse_file(k as usize) else { return };
                self.busy(host, &format!("Opening {name}..."));
                match host.read(k as usize) {
                    Ok(d) if crate::pdf::is_pdf(&d) => {
                        self.pdf_load(host, name, d, ours, k as usize, "");
                    }
                    Ok(d) => {
                        if self.load(host, name, &d, ours) {
                            host.opened(k as usize);
                        }
                    }
                    Err(e) => {
                        let now = host.clock();
                        self.say(e, now);
                    }
                }
            }
            After::Add(k) => {
                let Some((name, _)) = self.browse_file(k as usize) else { return };
                self.busy(host, &format!("Adding {name}..."));
                match host.read(k as usize) {
                    Ok(d) => self.pdf_add(host, name, d, ""),
                    Err(e) => {
                        let now = host.clock();
                        self.say(e, now);
                    }
                }
            }
            After::Picture(k) => self.pdf_picture(host, k as usize),
            After::Given => {
                if let Some((name, d)) = self.given.take() {
                    // (Open before the desktop ended this program: "file ..." of `report`.)
                    let (name, back) = name.split_once('\t').map_or((name.clone(), None), |(n, b)| (n.into(), Some(String::from(b))));
                    self.busy(host, &format!("Opening {name}..."));
                    // A photo sent here to be edited: with the tools for that.
                    let how = back.as_deref().unwrap_or("0 1");
                    if crate::pdf::is_pdf(&d) {
                        self.pdf_load(host, name, d, how.starts_with('1'), GIVEN, "");
                        // (At the page that was read, when Draw was away to make room.)
                        if let Some(k) = back.as_deref().and_then(|b| b.split(' ').nth(1)?.parse::<usize>().ok()) {
                            self.pdf_go(k.saturating_sub(1));
                        }
                        return;
                    }
                    if self.load(host, name, &d, how.starts_with('1')) {
                        self.editing = self.photo && how.ends_with('1');
                        host.opened(GIVEN);
                    }
                }
            }
        }
    }

    /// `ours`: it is in the folder Draw saves to, so a layered file can be saved over.
    fn load(&mut self, host: &mut dyn Host, name: String, data: &[u8], ours: bool) -> bool {
        // The picture, whether it came with its layers, and what isn't as it was.
        let r = if ora::is_ora(data) {
            ora::read(data).map(|d| (d, true, String::new()))
        } else if psd::is_psd(data) {
            psd::read(data).map(|o| (o.doc, !o.joined, o.left))
        } else {
            file::read(data).map(|p| (Doc::from_picture(&p), false, String::new()))
        };
        match r {
            Ok((d, layered, left)) => {
                // (One that lost something is never written over.)
                self.saved = (layered && ours && left.is_empty() && !name.to_ascii_lowercase().ends_with(".psb")).then(|| name.clone());
                self.set_doc(d, name, !layered);
                self.filed = Filed::Yes;
                if !left.is_empty() {
                    let now = host.clock();
                    self.say(left, now);
                }
                true
            }
            Err(e) => {
                let now = host.clock();
                self.say(e, now);
                false
            }
        }
    }

    fn set_doc(&mut self, d: Doc, name: String, photo: bool) {
        self.pdf = None;
        self.doc = d;
        // Text to go with the picture's size.
        self.size[4] = libm::roundf(self.doc.w.min(self.doc.h) as f32 * 0.075).clamp(24.0, 400.0);
        self.name = name;
        self.photo = photo;
        self.lscroll = 0;
        self.seen = None;
        self.tools_forget();
        self.fit();
    }

    /// Show a message at once, before something that takes a while.
    fn busy(&mut self, host: &mut dyn Host, t: &str) {
        self.toast = Some((String::from(t), u64::MAX));
        self.stale_all = true;
        self.draw_changes(host);
        self.toast = None;
    }

    /// Save the way this picture was saved before, or ask how.
    fn save_or_ask(&mut self, host: &mut dyn Host, after: Option<After>) {
        if self.pdf.is_some() {
            if self.pdf_save(host, false) {
                if let Some(after) = after {
                    self.go(host, after);
                }
            }
            return;
        }
        let Some(n) = &self.saved else { return self.open_sheet(Sheet::SaveAs(after)) };
        let how = [As::Layers, As::Photoshop, As::Jpeg, As::Pdf].into_iter().find(|h| n.to_ascii_lowercase().ends_with(h.ext())).unwrap_or(As::Png);
        if self.save(host, how) {
            if let Some(after) = after {
                self.go(host, after);
            }
        }
    }

    /// Save with all layers, or the finished picture.
    fn save(&mut self, host: &mut dyn Host, how: As) -> bool {
        self.busy(host, "Saving...");
        self.doc.stroke_end();
        self.doc.look_end();
        let data = match how {
            As::Layers => Ok(ora::write(&self.doc)),
            As::Photoshop => psd::write(&self.doc),
            As::Png => Ok(file::write_png(&self.doc)),
            As::Jpeg => file::write_jpeg(&self.doc, QUALITY[self.quality as usize % QUALITY.len()].1),
            As::Pdf => crate::pdf::picture(&self.doc),
        };
        let data = match data {
            Ok(d) => d,
            Err(e) => {
                let now = host.clock();
                self.say(e, now);
                return false;
            }
        };
        // The photo that was opened is never written over: the edit gets its own name.
        let stem = self.name.rsplit_once('.').map_or(self.name.as_str(), |n| n.0);
        let ext = how.ext();
        let (name, again) = match &self.saved {
            Some(n) if n.to_ascii_lowercase().ends_with(ext) => (n.clone(), true),
            _ if self.photo && matches!(how, As::Png | As::Jpeg) => (format!("{stem} edited{ext}"), false),
            _ => (format!("{stem}{ext}"), false),
        };
        let r = host.save(&name, again, &data);
        let now = host.clock();
        self.stale_all = true;
        match r {
            Ok((n, folder)) => {
                self.doc.dirty = false;
                // (Other files don't hold all of it.)
                self.filed = if how == As::Layers { Filed::Yes } else { Filed::No };
                self.say(format!("Saved as {n} in {folder}"), now);
                self.saved = Some(n);
                true
            }
            Err(e) => {
                self.say(format!("Not saved: {e}"), now);
                false
            }
        }
    }

    /// Time passes: messages go away.
    pub fn tick(&mut self, host: &mut dyn Host) {
        let now = host.now();
        if self.toast.as_ref().is_some_and(|t| t.1 <= now) {
            self.toast = None;
            self.stale_stage = true;
        }
        self.browse_idle(host);
        self.pdf_idle(host);
        self.kit_load(host);
        self.keys_held(now);
        self.draw_changes(host);
    }

    /// How long until `tick` is needed (ms).
    pub fn wait(&self, now: u64) -> u32 {
        let note = self.toast.as_ref().map_or(u32::MAX, |t| t.1.saturating_sub(now).min(5000) as u32);
        self.browse_wait(now).or(self.pdf_wait()).unwrap_or(u32::MAX).min(self.keys_wait(now).unwrap_or(u32::MAX)).min(note)
    }

    fn sheet_name(&self) -> &'static str {
        match self.sheet {
            Sheet::None => "none",
            Sheet::New => "new",
            Sheet::Open => "open",
            Sheet::Unsaved(_) => "unsaved",
            Sheet::SaveAs(_) => "save",
            Sheet::Modes => "modes",
            Sheet::Mask => "mask",
            Sheet::Resize => "resize",
            Sheet::Brush => "brush",
            Sheet::Palettes => "palettes",
            Sheet::Password => "password",
        }
    }

    /// The size the resize sheet's slider stands for.
    fn scaled(&self) -> (usize, usize) {
        let f = |v: usize| (libm::roundf(v as f32 * self.percent / 100.0) as usize).max(1);
        (f(self.doc.w), f(self.doc.h))
    }

    fn doc_report(&self) -> String {
        let mut s = format!(
            "undo {}\nredo {}\ndirty {}\nsheet {}\ndoc {} {}\nzoom {}\nlayers {}\nlayer {}\nmask {}\nmode {:?}\nopacity {}\n",
            self.doc.can_undo() as u8,
            self.doc.can_redo() as u8,
            (self.doc.dirty || self.typed()) as u8,
            self.sheet_name(),
            self.doc.w,
            self.doc.h,
            (self.view.zoom * 100.0 + 0.5) as u32,
            self.doc.layers.len(),
            self.doc.active,
            self.doc.on_mask as u8,
            self.doc.layers[self.doc.active].look.mode,
            percent(self.doc.layers[self.doc.active].look.opacity),
        );
        // Can the desktop end this program and open the picture again later (src/memkeep.rs)?
        s.push_str(&match self.filed {
            Filed::New if self.doc.can_undo() || self.doc.can_redo() => String::from("file none\n"),
            Filed::New => String::from("file new\n"),
            Filed::No => String::from("file none\n"),
            Filed::Yes => format!("file {} {}\n", self.saved.is_some() as u8, self.editing as u8),
        });
        s.push_str(&format!("photo {}\npalette {}\n", self.editing as u8, self.kit.palette));
        if let Some(a) = &self.doc.layers[self.doc.active].look.adjust {
            s.push_str(&format!("adjust {}\n", a.kind.to_text()));
        }
        s.push_str(&self.crop_report());
        s.push_str(&self.tools_report());
        s
    }

    /// For the menus and tests: a line per fact, then the tappable areas.
    pub fn report(&self) -> String {
        let mut s = if self.pdf.is_some() { self.pdf_report() } else { self.doc_report() };
        if self.writing() && !self.typing() {
            s.push_str("typing 1\n");
        }
        s.push_str(&self.spot());
        if self.sheet == Sheet::Open {
            s.push_str(&self.browse_report());
        }
        for (r, a) in &self.hits {
            if *a != Act::Nothing {
                s.push_str(&format!("hit {} {} {} {} {a:?}\n", r.x, r.y, r.w, r.h));
            }
        }
        s.push_str(&self.tips());
        s
    }

    /// The icons' names, for the pointer resting on one ("tip x y w h name"; a ">" before
    /// the name puts it at the icon's right). Only what a tap there would reach.
    fn tips(&self) -> String {
        let mut s = String::new();
        for (r, a) in &self.hits {
            let Some(t) = self.tip(*a) else { continue };
            let (x, y) = r.mid();
            if self.hits.iter().rev().find(|(r, _)| r.has(x, y)).is_some_and(|h| h.1 == *a) {
                let side = if matches!(a, Act::Tool(_) | Act::Pdf(P::Tool(_))) { ">" } else { "" };
                s.push_str(&format!("tip {} {} {} {} {side}{t}\n", r.x, r.y, r.w, r.h));
            }
        }
        s
    }

    /// What an icon is for; None for what says so itself.
    fn tip(&self, a: Act) -> Option<&'static str> {
        Some(match a {
            Act::Undo => "Undo",
            Act::Redo => "Redo",
            Act::Pdf(p) => return self.pdf_tip(p),
            Act::Fit if self.pdf.is_some() => "Fit the width or a page",
            Act::Fit => "Fit to window",
            Act::Panel if self.pdf.is_some() => "Small pages",
            Act::Panel if self.panel => "Hide the panel",
            Act::Panel => "Show the panel",
            Act::Tool(t) => match t {
                Tool::Move => "Move",
                Tool::Select => "Select an area",
                Tool::Lasso => "Lasso",
                Tool::Wand => "Magic wand",
                Tool::Hand => "Move the view",
                Tool::Brush => "Brush",
                Tool::Eraser => "Eraser",
                Tool::Shape => "Shapes",
                Tool::Gradient => "Gradient",
                Tool::Text => "Text",
                Tool::Pick => "Pick a colour",
                Tool::Crop => "Crop",
                Tool::Heal => "Remove spots",
                Tool::Stamp => "Copy from a place",
                Tool::Blur => "Blur or sharpen",
            },
            Act::Ellipse(false) => "Rectangle",
            Act::Ellipse(true) => "Ellipse",
            Act::Form(k) => make::form_name(k),
            Act::FadeSwap => "Swap the colours",
            Act::Bold => "Bold",
            Act::Align(0) => "Align left",
            Act::Align(1) => "Centre",
            Act::Align(_) => "Align right",
            Act::Keys if self.writing() => "Keyboard",
            Act::KeepColor => "Keep this colour",
            Act::Eye(k) if self.doc.layers.get(k as usize).is_some_and(|l| l.visible) => "Hide this layer",
            Act::Eye(_) => "Show this layer",
            Act::Lock if self.doc.layers[self.doc.active].look.locked => "Unlock the layer",
            Act::Lock => "Lock the layer",
            Act::MaskButton => "Layer mask",
            Act::Do(c) => match c {
                Cmd::AddLayer => "New layer",
                Cmd::Duplicate => "Duplicate the layer",
                Cmd::MergeDown => "Merge with the one below",
                Cmd::LayerUp => "Move the layer up",
                Cmd::LayerDown => "Move the layer down",
                Cmd::DeleteLayer => "Delete the layer",
                Cmd::TurnRight => "Turn right",
                Cmd::FlipX => "Mirror",
                Cmd::Deselect => "Deselect",
                _ => return None,
            },
            Act::Back => "Back",
            Act::Forward => "Forward",
            Act::FolderUp => "Up one folder",
            Act::AsList(false) => "Show as pictures",
            Act::AsList(true) => "Show as a list",
            _ => return None,
        })
    }

    // ---- drawing ----

    /// `draw_changes` needs the window's pixels: the caller lends them here.
    fn draw_changes(&mut self, host: &mut dyn Host) {
        let (Some(px), Some(font)) = (pixels(self.w * self.h), font()) else { return };
        let mut c = Canvas { px, w: self.w, h: self.h, font, limit: EVERYWHERE };
        // (A sheet dims the whole window: under one, no part is drawn by itself.)
        if core::mem::take(&mut self.stale_all) || (self.stale_stage && self.sheet != Sheet::None) {
            self.stale_stage = false;
            self.draw_all(&mut c);
            host.present(Area::new(0, 0, self.w as i32, self.h as i32));
        } else if core::mem::take(&mut self.stale_stage) {
            let s = self.stage();
            if self.pdf.is_some() {
                // (Everything over the pages is drawn anew with them.)
                let hits = core::mem::take(&mut self.hits);
                self.draw_pdf_stage(&mut c);
                self.hits = hits;
                host.present(s.area());
                if self.w >= 1100 {
                    self.draw_pdf_where(&mut c);
                    host.present(self.pdf_where().area());
                }
                return;
            }
            self.draw_stage(&mut c, s.area());
            self.draw_zoom(&mut c);
            if self.crop.is_some() {
                // (Its buttons are drawn over the picture: the hits stay as they were.)
                let hits = core::mem::take(&mut self.hits);
                self.draw_crop_bar(&mut c);
                self.hits = hits;
            }
            host.present(s.area());
            host.present(self.zoom_rect().area());
        }
    }

    /// Show a changed part of the picture (while painting: only that part).
    fn show_doc(&mut self, host: &mut dyn Host, a: Area) {
        if a.empty() || self.stale_all || self.stale_stage || self.pdf.is_some() {
            return;
        }
        let (Some(px), Some(font)) = (pixels(self.w * self.h), font()) else { return };
        let mut c = Canvas { px, w: self.w, h: self.h, font, limit: EVERYWHERE };
        let s = self.stage();
        let v = self.view.area(a);
        let r = Area::new(v.x0 + s.x, v.y0 + s.y, v.x1 + s.x, v.y1 + s.y).and(s.area());
        if !r.empty() {
            self.draw_stage(&mut c, r);
            host.present(r);
        }
    }

    /// The picture inside `r` (window pixels), with what floats over it.
    fn draw_stage(&mut self, c: &mut Canvas, r: Area) {
        let s = self.stage();
        let r = r.and(s.area());
        if r.empty() {
            return;
        }
        let at = s.y as usize * self.w + s.x as usize;
        if self.crop.is_some() {
            self.draw_crop(c, r);
        } else {
            view::render(&self.doc, &self.view, &mut c.px[at..], self.w, Area::new(r.x0 - s.x, r.y0 - s.y, r.x1 - s.x, r.y1 - s.y));
        }
        if self.crop.is_none() {
            self.draw_marks(c, r);
        }
        c.limit = r;
        self.draw_float(c, r);
        c.limit = EVERYWHERE;
        // (Its buttons stay as tappable as they were.)
        let hits = core::mem::take(&mut self.hits);
        self.draw_tool_bar(c, r);
        self.draw_keyboard(c, r);
        self.hits = hits;
        // The brush's outline while its size changes.
        if self.fingers.iter().any(|f| f.act == Some(Act::Size)) {
            let (mx, my) = s.mid();
            let q = self.size[self.which()] * self.view.zoom / 2.0;
            c.ring(mx as f32, my as f32, q.max(1.0), 3.0, 0x000000);
            c.ring(mx as f32, my as f32, q.max(1.0), 1.5, 0xFFFFFF);
        }
        let low = self.tool_bar().map_or(s.y + s.h - 104, |b| b.y - 12).min(s.y + s.h - 104);
        self.draw_toast(c, s, low);
    }

    /// The message, its lower edge at `low`.
    fn draw_toast(&self, c: &mut Canvas, s: Rect, low: i32) {
        if let Some((t, _)) = &self.toast {
            // As many lines as it takes.
            let room = (s.w - 96).max(200);
            let mut lines = vec![String::new()];
            for word in t.split(' ') {
                let last = lines.len() - 1;
                let longer = if lines[last].is_empty() { String::from(word) } else { format!("{} {word}", lines[last]) };
                if lines[last].is_empty() || c.text_width(&longer, 24, false) <= room {
                    lines[last] = longer;
                } else {
                    lines.push(String::from(word));
                }
            }
            let w = lines.iter().map(|l| c.text_width(l, 24, false)).max().unwrap_or(0).min(room);
            let h = 24 + lines.len() as i32 * 32;
            let b = Rect::new(s.x + (s.w - w) / 2 - 28, low - h, w + 56, h);
            c.round(b, 28, BTN);
            for (i, l) in lines.iter().enumerate() {
                c.text_fit(b.x + 28, b.y + 16 + i as i32 * 32, l, 24, false, TEXT, w);
            }
        }
    }

    /// Size and opacity at the left of the picture.
    fn float_rects(&self) -> (Rect, Rect, Rect) {
        let mut s = self.stage();
        s.h -= self.keyboard().map_or(0, |k| k.h);
        let h = (s.h - 60).clamp(300, 520);
        let b = Rect::new(s.x + 14, s.y + (s.h - h) / 2, 72, h);
        let half = (h - 24) / 2;
        if matches!(self.tool, Tool::Heal | Tool::Text) {
            // (They have no opacity.)
            let b = Rect::new(b.x, b.y + half / 2, b.w, half + 12);
            return (b, Rect::new(b.x, b.y + 40, b.w, half - 40), Rect::new(b.x, b.y, 0, 0));
        }
        (b, Rect::new(b.x, b.y + 40, b.w, half - 40), Rect::new(b.x, b.y + half + 52, b.w, half - 40))
    }

    fn draw_float(&self, c: &mut Canvas, r: Area) {
        if !self.tool.brushes() {
            return;
        }
        let (b, size, op) = self.float_rects();
        if b.area().and(r).empty() {
            return;
        }
        let k = self.which();
        c.round(b, 20, CARD);
        let (lo, hi) = self.sizes();
        let t = libm::logf(self.size[k] / lo) / libm::logf(hi / lo);
        c.label(Rect::new(b.x, size.y - 32, b.w, 24), &format!("{}", self.size[k] as u32), 24, false, TEXT);
        slider(c, size, t);
        if op.w == 0 {
            return;
        }
        c.label(Rect::new(b.x, op.y - 32, b.w, 24), &format!("{}%", (self.opacity[k] * 100.0 + 0.5) as u32), 24, false, TEXT);
        slider(c, op, self.opacity[k]);
    }

    fn zoom_rect(&self) -> Rect {
        Rect::new(self.w as i32 - 376 - 84, 0, 84, TOP)
    }

    fn draw_zoom(&self, c: &mut Canvas) {
        let r = self.zoom_rect();
        c.fill(r, BAR_BG);
        c.label(r, &format!("{}%", (self.view.zoom * 100.0 + 0.5) as u32), 24, false, DIM);
    }

    fn draw_all(&mut self, c: &mut Canvas) {
        self.hits.clear();
        if self.pdf.is_some() {
            self.draw_pdf(c);
            if self.sheet != Sheet::None {
                self.draw_sheet(c);
            }
            return;
        }
        let (w, h) = (self.w as i32, self.h as i32);
        let s = self.stage();
        self.draw_stage(c, s.area());
        if self.tool.brushes() {
            let (b, size, op) = self.float_rects();
            self.hits.push((b, Act::Nothing));
            self.hits.push((size.grow(6), Act::Size));
            if op.w > 0 {
                self.hits.push((op.grow(6), Act::Opacity));
            }
        }
        self.draw_tool_bar(c, s.area());
        self.draw_keyboard(c, s.area());
        self.draw_crop_bar(c);
        // The toolbar.
        c.fill(Rect::new(0, 0, w, TOP), BAR_BG);
        let mut x = 14;
        for (i, a, on) in [(Icon::Undo, Act::Undo, self.doc.can_undo()), (Icon::Redo, Act::Redo, self.doc.can_redo())] {
            let r = Rect::new(x, 8, 56, 56);
            self.icon_button(c, r, i, a, false, on);
            x += 62;
        }
        for (t, a) in [("New", Act::New), ("Open", Act::Open)] {
            let r = Rect::new(x + 6, 11, c.text_width(t, 24, false) + 36, 50);
            self.button(c, r, t, a, BTN);
            x = r.x + r.w + 4;
        }
        let dot = if self.doc.dirty { "  (not saved)" } else { "" };
        let end = if self.wide() { self.zoom_rect().x - 236 } else { self.zoom_rect().x };
        let room = end - x - 40;
        if room > 80 {
            let to = c.text_fit(x + 22, 24, &self.name, 24, false, TEXT, room);
            let size = format!("  {} x {}{}", self.doc.w, self.doc.h, if self.doc.is_fine() { ", 16 bit" } else { "" });
            for more in [format!("{size}{dot}"), size] {
                if to + c.text_width(&more, 24, false) < end {
                    c.text(to, 24, &more, 24, false, DIM);
                    break;
                }
            }
        }
        if self.wide() {
            self.draw_switch(c, Rect::new(end, 11, 226, 50));
        }
        self.draw_zoom(c);
        self.icon_button(c, Rect::new(w - 368, 8, 56, 56), Icon::Fit, Act::Fit, false, true);
        self.icon_button(c, Rect::new(w - 306, 8, 56, 56), Icon::Panel, Act::Panel, self.panel, true);
        // The colour in use, for windows without the panel.
        c.disc((w - 210) as f32, 36.0, 19.0, 0xFFFFFF);
        c.disc((w - 210) as f32, 36.0, 17.0, self.color());
        self.hits.push((Rect::new(w - 240, 8, 60, 56), Act::Panel));
        self.button(c, Rect::new(w - 134, 11, 116, 50), "Save", Act::Save, BLUE);
        // Tools.
        c.fill(Rect::new(0, TOP, RAIL, h - TOP), SIDE_BG);
        // (Closer together in a low window, side by side in a very low one.)
        let n = TOOLS.len() as i32;
        let gap = (h - TOP - 14) / n;
        let (gap, two) = if gap < 44 { (((h - TOP - 14) / ((n + 1) / 2)).clamp(44, 66), true) } else { (gap.min(66), false) };
        for (k, (i, t)) in TOOLS.into_iter().enumerate() {
            let k = k as i32;
            let tall = (gap - 4).min(56);
            let r = if two { Rect::new(2 + k % 2 * 40, TOP + 10 + k / 2 * gap, 40, tall) } else { Rect::new(14, TOP + 10 + k * gap, 56, tall) };
            self.icon_button(c, r, i, Act::Tool(t), self.tool == t, true);
        }
        if self.panel {
            self.draw_panel(c);
        }
        if self.sheet != Sheet::None {
            self.draw_sheet(c);
        }
    }

    /// The toolbar has room for the Paint and Photo switch (or the panel shows it).
    fn wide(&self) -> bool {
        self.w >= 1200
    }

    fn draw_switch(&mut self, c: &mut Canvas, r: Rect) {
        c.round(r, 14, BTN);
        for (k, t) in ["Paint", "Photo"].into_iter().enumerate() {
            let q = Rect::new(r.x + k as i32 * r.w / 2, r.y, r.w / 2, r.h);
            let on = self.editing == (k == 1);
            if on {
                c.round(q.grow(-4), 11, 0x5B6173);
            }
            c.label(q, t, 24, on, if on { TEXT } else { DIM });
            self.hits.push((q, Act::Switch(k as u8)));
        }
    }

    fn held(&self, a: Act) -> bool {
        self.fingers.iter().any(|f| f.act == Some(a) && !f.moved)
    }

    fn icon_button(&mut self, c: &mut Canvas, r: Rect, i: Icon, a: Act, on: bool, usable: bool) {
        if on || self.held(a) {
            c.round(r, 14, if on { BLUE } else { BTN });
        }
        let (x, y) = r.mid();
        c.icon(i, x, y, 32, if on { 0xFFFFFF } else if usable { 0xD5D9E2 } else { OFF });
        self.hits.push((r, a));
    }

    fn button(&mut self, c: &mut Canvas, r: Rect, t: &str, a: Act, bg: u32) {
        let bg = if self.held(a) { mix(bg, 0xFFFFFF, 40) } else { bg };
        c.round(r, 14, bg);
        c.label(r, t, 24, bg != BTN && !self.held(a), TEXT);
        self.hits.push((r, a));
    }

    fn draw_panel(&mut self, c: &mut Canvas) {
        let s = self.stage();
        let p = Rect::new(s.x + s.w, TOP, self.w as i32 - s.x - s.w, self.h as i32 - TOP);
        c.fill(p, SIDE_BG);
        self.hits.push((p, Act::Nothing));
        let (x, w) = (p.x + 14, p.w - 28);
        let mut top = p.y + 14;
        if !self.wide() {
            self.draw_switch(c, Rect::new(x, top, w, 50));
            top += 60;
        }
        if p.h < WHOLE_PANEL {
            for (k, t) in [if self.editing { "Adjust" } else { "Paint" }, "Layers"].into_iter().enumerate() {
                let q = Rect::new(x + k as i32 * (w / 2 + 4), top, w / 2 - 4, 50);
                self.button(c, q, t, Act::Tab(k as u8), if self.tab == k as u8 { BLUE } else { BTN });
            }
            top += 64;
            if self.tab == 1 {
                return self.draw_layers(c, Rect::new(x, top, w, p.y + p.h - 14 - top));
            }
        }
        if self.editing {
            self.draw_edit(c, Rect::new(x, top, w, photo::EDIT.min(p.y + p.h - 6 - top)));
            if p.h >= WHOLE_PANEL {
                let y = top + photo::EDIT + 14;
                self.draw_layers(c, Rect::new(x, y, w, p.y + p.h - 14 - y));
            }
            return;
        }
        // Colour: the hue ring with shades inside, and swatches.
        let r = Rect::new(x, top, w, 264);
        c.round(r, 18, CARD);
        c.text(r.x + 18, r.y + 14, "Colour", 24, true, TEXT);
        let ring = Rect::new(r.x + 16, r.y + 52, 196, 196);
        self.hits.push((ring, Act::Hue));
        let (cx, cy) = (ring.x as f32 + 98.0, ring.y as f32 + 98.0);
        for y in ring.y..ring.y + ring.h {
            for xx in ring.x..ring.x + ring.w {
                let (dx, dy) = (xx as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
                let d = libm::hypotf(dx, dy);
                let a = ((97.5 - d).min(d - 75.5)).clamp(0.0, 1.0);
                if a > 0.0 && xx >= 0 && y >= 0 && (xx as usize) < c.w && (y as usize) < c.h {
                    let col = hsv(turn(libm::atan2f(dx, -dy).to_degrees() + 360.0, 360.0), 1.0, 1.0);
                    let q = &mut c.px[y as usize * c.w + xx as usize];
                    *q = mix(*q, col, (a * 255.0) as u32);
                }
            }
        }
        let a = self.hue.to_radians();
        let (hx, hy) = (cx + libm::sinf(a) * 86.5, cy - libm::cosf(a) * 86.5);
        c.disc(hx, hy, 13.0, 0xFFFFFF);
        c.disc(hx, hy, 9.0, hsv(self.hue, 1.0, 1.0));
        let q = Rect::new(cx as i32 - 50, cy as i32 - 50, 100, 100);
        for y in 0..q.h {
            for xx in 0..q.w {
                let (px, py) = (q.x + xx, q.y + y);
                if px >= 0 && py >= 0 && (px as usize) < c.w && (py as usize) < c.h {
                    c.px[py as usize * c.w + px as usize] = hsv(self.hue, xx as f32 / 99.0, 1.0 - y as f32 / 99.0);
                }
            }
        }
        self.hits.push((q, Act::Shade));
        let (sx, sy) = (q.x as f32 + self.sat * 99.0, q.y as f32 + (1.0 - self.val) * 99.0);
        c.disc(sx, sy, 12.0, 0xFFFFFF);
        c.disc(sx, sy, 9.0, self.color());
        self.draw_palette(c, r);
        let y = r.y + r.h + 14;
        let b = Rect::new(x, y, w, p.y + p.h - 14 - y);
        let b = Rect { h: self.draw_brushes(c, b, p.h >= WHOLE_PANEL), ..b };
        if p.h >= WHOLE_PANEL {
            let y = b.y + b.h + 14;
            self.draw_layers(c, Rect::new(x, y, w, p.y + p.h - 14 - y));
        }
    }

    /// The layers card: the list, then what can be done with the layer in use.
    fn draw_layers(&mut self, c: &mut Canvas, l: Rect) {
        c.round(l, 18, CARD);
        c.text(l.x + 18, l.y + 14, "Layers", 24, true, TEXT);
        self.icon_button(c, Rect::new(l.x + l.w - 62, l.y + 2, 54, 48), Icon::Plus, Act::Do(Cmd::AddLayer), false, true);
        let list = Rect::new(l.x + 10, l.y + 52, l.w - 20, l.h - 52 - 122);
        let n = self.doc.layers.len() as i32;
        self.lscroll = self.lscroll.clamp(0, (n * ROW - list.h).max(0));
        self.hits.push((list, Act::Layers));
        c.limit = list.area();
        for k in 0..self.doc.layers.len() {
            // (The top layer comes first.)
            let q = Rect::new(list.x, list.y + (n - 1 - k as i32) * ROW - self.lscroll, list.w, ROW - 2);
            if q.y + q.h <= list.y || q.y >= list.y + list.h {
                continue;
            }
            let (layer, on) = (&self.doc.layers[k], k == self.doc.active);
            if on {
                c.round(q, 12, ROW_ON);
            } else if self.held(Act::Layer(k as u8)) {
                c.round(q, 12, BTN);
            }
            let mut boxes = Vec::from([(q, Act::Layer(k as u8))]);
            let t = Rect::new(q.x + 10, q.y + 10, 66, 46);
            let mut tx = t.x + t.w + 12;
            if let Some(a) = &layer.look.adjust {
                c.round(t, 8, if on { 0x2A66A8 } else { BTN });
                let i = match a.kind {
                    adjust::Kind::Light(_) => Icon::Light,
                    adjust::Kind::Curves(_) => Icon::Curves,
                    adjust::Kind::Levels(_) => Icon::Levels,
                };
                c.icon(i, t.x + t.w / 2, t.y + t.h / 2, 30, TEXT);
            } else {
                self.thumb(c, t, |d, x, y| over(d.layer_at(k, x as i32, y as i32), checker(x * 40 / d.w.max(d.h) * 16, y * 40 / d.w.max(d.h) * 16)));
            }
            if layer.mask.is_some() {
                let m = Rect::new(tx - 4, t.y, 66, 46);
                self.thumb(c, m, |d, x, y| d.mask_at(k, x as i32, y as i32) as u32 * 0x01_0101);
                boxes.push((m.grow(8), Act::Mask(k as u8)));
                tx += 74;
                // Which of the two the brush works on.
                if on {
                    frame(c, if self.doc.on_mask { m } else { t }.grow(3), mark());
                }
            }
            let mut right = q.x + q.w - 60;
            let (ex, col) = (right + 30, if layer.visible { 0xD5D9E2 } else { DIM });
            c.icon(if layer.visible { Icon::Eye } else { Icon::EyeOff }, ex, q.y + q.h / 2, 30, col);
            boxes.push((Rect::new(right, q.y, 58, q.h), Act::Eye(k as u8)));
            if layer.look.locked {
                c.icon(Icon::Lock, right - 12, q.y + q.h / 2, 26, DIM);
                right -= 28;
            }
            c.text_fit(tx, q.y + 7, &layer.look.name, 24, false, if layer.visible { TEXT } else { DIM }, right - tx - 4);
            let how = format!("{}, {}%", layer.look.mode.name(), percent(layer.look.opacity));
            c.text_fit(tx, q.y + 35, &how, 24, false, if on { 0xC3D6EE } else { DIM }, right - tx - 4);
            for (r, a) in boxes {
                let a_ = r.area().and(list.area());
                if !a_.empty() {
                    self.hits.push((Rect::new(a_.x0, a_.y0, a_.x1 - a_.x0, a_.y1 - a_.y0), a));
                }
            }
        }
        if n * ROW > list.h && list.h > 0 {
            let bh = (list.h * list.h / (n * ROW)).max(30);
            c.round(Rect::new(list.x + list.w - 4, list.y + self.lscroll * (list.h - bh) / (n * ROW - list.h), 4, bh), 2, OFF);
        }
        c.limit = EVERYWHERE;
        // The layer in use: mode, opacity, and a row of buttons.
        let look = self.doc.layers[self.doc.active].look.clone();
        let y = l.y + l.h - 116;
        self.button(c, Rect::new(l.x + 12, y, 134, 48), look.mode.name(), Act::Modes, BTN);
        let bar = Rect::new(l.x + 152, y, l.w - 152 - 72, 48);
        let (x0, x1) = (bar.x + 16, bar.x + bar.w - 16);
        let x = x0 + (x1 - x0) * look.opacity as i32 / 255;
        c.round(Rect::new(x0, y + 20, x1 - x0, 8), 4, TRACK);
        c.round(Rect::new(x0, y + 20, x - x0, 8), 4, BLUE);
        c.disc(x as f32, y as f32 + 24.0, 14.0, 0xFFFFFF);
        self.hits.push((bar, Act::LayerOpacity));
        let t = format!("{}%", percent(look.opacity));
        c.text(l.x + l.w - 14 - c.text_width(&t, 24, false), y + 12, &t, 24, false, TEXT);
        let (at, count) = (self.doc.active, self.doc.layers.len());
        let has_mask = self.doc.layers[at].mask.is_some();
        let open = !look.locked;
        let bw = (l.w - 16) / 7;
        for (k, (i, a, usable)) in [
            (Icon::Mask, Act::MaskButton, true),
            (if look.locked { Icon::Lock } else { Icon::LockOpen }, Act::Lock, true),
            (Icon::Copy, Act::Do(Cmd::Duplicate), true),
            (Icon::Merge, Act::Do(Cmd::MergeDown), at > 0 && !self.doc.layers[at - 1].look.locked && self.doc.layers[at - 1].look.adjust.is_none()),
            (Icon::Up, Act::Do(Cmd::LayerUp), at + 1 < count),
            (Icon::Down, Act::Do(Cmd::LayerDown), at > 0),
            (Icon::Bin, Act::Do(Cmd::DeleteLayer), open && count > 1),
        ]
        .into_iter()
        .enumerate()
        {
            let r = Rect::new(l.x + 8 + k as i32 * bw, y + 54, bw, 54);
            if self.held(a) {
                c.round(r, 14, BTN);
            }
            let (mx, my) = r.mid();
            c.icon(i, mx, my, 30, if i == Icon::Mask && has_mask { BLUE } else if usable { 0xD5D9E2 } else { OFF });
            self.hits.push((r, a));
        }
    }

    /// A small copy of the picture in `r`: `at` gives the colour at a picture pixel.
    fn thumb(&self, c: &mut Canvas, r: Rect, at: impl Fn(&Doc, usize, usize) -> u32) {
        let d = &self.doc;
        let k = (r.w as f32 / d.w as f32).min(r.h as f32 / d.h as f32);
        let (w, h) = (((d.w as f32 * k) as i32).max(2), ((d.h as f32 * k) as i32).max(2));
        let (x0, y0) = (r.x + (r.w - w) / 2, r.y + (r.h - h) / 2);
        let a = Area::new(x0, y0, x0 + w, y0 + h).and(c.limit).and(Area::new(0, 0, c.w as i32, c.h as i32));
        // Each pixel from nine points of the picture.
        let (nw, nh) = (w as usize * 3, h as usize * 3);
        for y in a.y0..a.y1 {
            for x in a.x0..a.x1 {
                let (mut rb, mut g) = (0u32, 0u32);
                for i in 0..9 {
                    let sx = ((x - x0) as usize * 3 + i % 3) * d.w / nw;
                    let sy = ((y - y0) as usize * 3 + i / 3) * d.h / nh;
                    let p = at(d, sx, sy);
                    rb += p & 0xFF_00FF;
                    g += p >> 8 & 0xFF;
                }
                c.px[y as usize * c.w + x as usize] = (rb >> 16) / 9 << 16 | g / 9 << 8 | (rb & 0xFFFF) / 9;
            }
        }
    }

    fn draw_sheet(&mut self, c: &mut Canvas) {
        let (w, h) = (self.w as i32, self.h as i32);
        for p in c.px.iter_mut() {
            *p = *p >> 1 & 0x7F7F7F;
        }
        self.hits.clear();
        self.hits.push((Rect::new(0, 0, w, h), Act::Nothing));
        match self.sheet.clone() {
            Sheet::New => {
                let r = centre(w, h, 560, 96 + 74 * SHEETS.len() as i32);
                self.sheet_head(c, r, "New drawing");
                for (k, (t, sw, sh)) in SHEETS.iter().enumerate() {
                    let q = Rect::new(r.x + 16, r.y + 80 + k as i32 * 74, r.w - 32, 66);
                    c.round(q, 14, if self.held(Act::Row(k as u16)) { ROW_ON } else { BTN });
                    c.text(q.x + 20, q.y + 21, t, 24, false, TEXT);
                    let d = format!("{sw} x {sh}");
                    let dw = c.text_width(&d, 24, false);
                    c.text(q.x + q.w - 20 - dw, q.y + 21, &d, 24, false, DIM);
                    self.hits.push((q, Act::Row(k as u16)));
                }
            }
            Sheet::Open => self.draw_open(c),
            Sheet::Unsaved(_) => {
                let r = centre(w, h, 640, 300);
                c.round(r, 24, CARD);
                c.label(Rect::new(r.x, r.y + 36, r.w, 32), "Save your changes?", 32, true, TEXT);
                c.label(Rect::new(r.x, r.y + 90, r.w, 24), "They are lost if you don't.", 24, false, DIM);
                self.button(c, Rect::new(r.x + 24, r.y + 146, r.w - 48, 60), "Save", Act::SheetSave, BLUE);
                self.button(c, Rect::new(r.x + 24, r.y + 218, (r.w - 60) / 2, 60), "Don't save", Act::SheetDrop, BTN);
                self.button(c, Rect::new(r.x + 36 + (r.w - 60) / 2, r.y + 218, (r.w - 60) / 2, 60), "Cancel", Act::Close, BTN);
            }
            Sheet::SaveAs(_) => {
                let r = centre(w, h, 680, 578);
                self.sheet_head(c, r, "Save as");
                let kinds = [
                    ("Layered file (ORA)", "Keeps every layer, to go on editing later", Act::SaveLayers),
                    ("Photoshop file (PSD)", "Keeps the layers, for other programs too", Act::SavePhotoshop),
                    ("Picture (PNG)", if self.doc.is_fine() { "One finished picture, with its 16 bit colours" } else { "One finished picture, every detail kept" }, Act::SavePicture),
                    ("Photo (JPEG)", "One finished picture, a much smaller file", Act::SaveJpeg),
                    ("Document (PDF)", "One page with the finished picture", Act::SavePdf),
                ];
                for (k, (t, more, a)) in kinds.into_iter().enumerate() {
                    let q = Rect::new(r.x + 16, r.y + 84 + k as i32 * 84, r.w - 32, 78);
                    c.round(q, 14, if self.held(a) { ROW_ON } else { BTN });
                    c.text(q.x + 20, q.y + 11, t, 24, true, TEXT);
                    c.text_fit(q.x + 20, q.y + 42, more, 24, false, DIM, q.w - 40);
                    self.hits.push((q, a));
                }
                c.text(r.x + 36, r.y + 522, "JPEG quality", 24, false, DIM);
                for (k, (t, _)) in QUALITY.into_iter().enumerate() {
                    let q = Rect::new(r.x + 216 + k as i32 * 150, r.y + 510, 142, 48);
                    self.button(c, q, t, Act::Quality(k as u8), if self.quality == k as u8 { BLUE } else { BTN });
                }
            }
            Sheet::Resize => {
                let r = centre(w, h, 640, 380);
                self.sheet_head(c, r, "Resize the picture");
                let (nw, nh) = self.scaled();
                c.label(Rect::new(r.x, r.y + 90, r.w, 32), &format!("{nw} x {nh}"), 32, true, TEXT);
                c.label(Rect::new(r.x, r.y + 128, r.w, 24), &format!("{}% of {} x {}", libm::roundf(self.percent) as u32, self.doc.w, self.doc.h), 24, false, DIM);
                let bar = Rect::new(r.x + 16, r.y + 162, r.w - 32, 54);
                let (x0, x1, y) = (bar.x + 16, bar.x + bar.w - 16, bar.y + 27);
                let x = x0 + ((x1 - x0) as f32 * ((self.percent - 10.0) / 190.0).clamp(0.0, 1.0)) as i32;
                c.round(Rect::new(x0, y - 4, x1 - x0, 8), 4, TRACK);
                c.round(Rect::new(x0, y - 4, x - x0, 8), 4, BLUE);
                c.disc(x as f32, y as f32, 14.0, 0xFFFFFF);
                self.hits.push((bar, Act::Scale));
                c.text(r.x + 32, r.y + 238, "Longer side", 24, false, DIM);
                for (k, n) in SIDES.into_iter().enumerate() {
                    let q = Rect::new(r.x + 186 + k as i32 * 108, r.y + 226, 100, 48);
                    self.button(c, q, &format!("{n}"), Act::Side(n), if nw.max(nh) == n as usize { BLUE } else { BTN });
                }
                self.button(c, Rect::new(r.x + 24, r.y + 300, (r.w - 60) / 2, 56), "Cancel", Act::Close, BTN);
                self.button(c, Rect::new(r.x + 36 + (r.w - 60) / 2, r.y + 300, (r.w - 60) / 2, 56), "Resize", Act::ScaleDone, BLUE);
            }
            Sheet::Modes => {
                let r = centre(w, h, 660, 440);
                self.sheet_head(c, r, "Blend mode");
                let now = self.doc.layers[self.doc.active].look.mode;
                let bw = (r.w - 32 - 20) / 3;
                for (k, m) in Mode::ALL.into_iter().enumerate() {
                    let q = Rect::new(r.x + 16 + (k as i32 % 3) * (bw + 10), r.y + 84 + (k as i32 / 3) * 68, bw, 60);
                    self.button(c, q, m.name(), Act::Mode(k as u8), if m == now { BLUE } else { BTN });
                }
            }
            Sheet::Mask => {
                let r = centre(w, h, 640, 400);
                self.sheet_head(c, r, "Layer mask");
                for (k, (t, more, a)) in [
                    ("Invert", "Show what is hidden, hide what shows", Act::MaskInvert),
                    ("Apply", "Erase the hidden parts and remove the mask", Act::MaskApply),
                    ("Delete", "Remove the mask and show the whole layer", Act::MaskDelete),
                ]
                .into_iter()
                .enumerate()
                {
                    let q = Rect::new(r.x + 16, r.y + 84 + k as i32 * 100, r.w - 32, 90);
                    c.round(q, 14, if self.held(a) { ROW_ON } else { BTN });
                    c.text(q.x + 20, q.y + 16, t, 24, true, TEXT);
                    c.text_fit(q.x + 20, q.y + 48, more, 24, false, DIM, q.w - 40);
                    self.hits.push((q, a));
                }
            }
            Sheet::Brush => self.draw_brush_sheet(c),
            Sheet::Palettes => self.draw_palette_sheet(c),
            Sheet::Password => self.draw_password(c),
            Sheet::None => {}
        }
    }

    fn sheet_head(&mut self, c: &mut Canvas, r: Rect, t: &str) {
        c.round(r, 24, CARD);
        c.text(r.x + 26, r.y + 24, t, 32, true, TEXT);
        let b = Rect::new(r.x + r.w - 70, r.y + 12, 56, 56);
        self.icon_button(c, b, Icon::Close, Act::Close, false, true);
    }
}

fn centre(w: i32, h: i32, rw: i32, rh: i32) -> Rect {
    let (rw, rh) = (rw.min(w - 40), rh.min(h - 40));
    Rect::new((w - rw) / 2, (h - rh) / 2, rw, rh)
}

/// Opacity as people read it.
fn percent(o: u8) -> u32 {
    (o as u32 * 100 + 127) / 255
}

/// A thin square outline.
fn frame(c: &mut Canvas, r: Rect, col: u32) {
    c.fill(Rect::new(r.x, r.y, r.w, 2), col);
    c.fill(Rect::new(r.x, r.y + r.h - 2, r.w, 2), col);
    c.fill(Rect::new(r.x, r.y, 2, r.h), col);
    c.fill(Rect::new(r.x + r.w - 2, r.y, 2, r.h), col);
}

/// An upright slider, `t` from 0 (bottom) to 1.
fn slider(c: &mut Canvas, r: Rect, t: f32) {
    let x = r.x + r.w / 2;
    let (y0, y1) = (r.y + 20, r.y + r.h - 20);
    let y = y1 - ((y1 - y0) as f32 * t.clamp(0.0, 1.0)) as i32;
    c.round(Rect::new(x - 4, y0, 8, y1 - y0), 4, TRACK);
    c.round(Rect::new(x - 4, y, 8, y1 - y), 4, BLUE);
    c.disc(x as f32, y as f32, 14.0, 0xFFFFFF);
}

/// The window's pixels and the font, lent by the program (one thread, one window).
static mut PIXELS: (*mut u32, usize) = (core::ptr::null_mut(), 0);
static mut FONT: (*const u8, usize) = (core::ptr::null(), 0);

/// Give the window its pixels (`len` of them) and the desktop font.
///
/// # Safety
/// Both must stay valid and unused by anything else until the program ends; only one
/// thread may use this module.
pub unsafe fn lend(px: *mut u32, len: usize, font: *const u8, font_len: usize) {
    unsafe {
        PIXELS = (px, len);
        FONT = (font, font_len);
    }
}

/// Another font (the theme changed).
///
/// # Safety
/// As for `lend`.
pub unsafe fn lend_font(font: *const u8, len: usize) {
    unsafe { FONT = (font, len) };
}

/// The frame around what is chosen: it has to show on dark cards and on white ones.
fn mark() -> u32 {
    if crate::look::is_light() { BLUE } else { 0xFFFFFF }
}

fn pixels(n: usize) -> Option<&'static mut [u32]> {
    // SAFETY: see `lend`; each drawing call takes them once and lets go.
    unsafe {
        let (p, len) = PIXELS;
        (!p.is_null() && n <= len).then(|| core::slice::from_raw_parts_mut(p, n))
    }
}

fn font() -> Option<&'static [u8]> {
    // SAFETY: see `lend`.
    unsafe {
        let (p, len) = FONT;
        (!p.is_null()).then(|| core::slice::from_raw_parts(p, len))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adjust::Kind;
    use alloc::boxed::Box;

    pub(super) struct Fake {
        pub(super) t: u64,
        /// How long the last file took (ms).
        late: u64,
        shown: Vec<Area>,
        pub(super) saved: Vec<(String, bool, usize)>,
        pub(super) photo: Vec<u8>,
        pub(super) last: Vec<u8>,
        opened: Vec<usize>,
        copied: Option<(usize, usize, Vec<u32>)>,
        clip: Option<file::Picture>,
        pub(super) text: String,
        kept: String,
    }

    impl Host for Fake {
        fn list(&mut self, to: &str) -> Result<Vec<Entry>, String> {
            let row = |is, name: &str, to: &str| Entry { is, name: String::from(name), size: 1_300_000, when: String::from("22 Dec 2026, 14:05"), to: String::from(to) };
            Ok(match to {
                "places" => vec![row(Is::Folder, "Pictures", "0|Pictures"), row(Is::Folder, "Downloads", "0|Downloads"), row(Is::Drive, "Zarus OS", "0|"), row(Is::Drive, "USB disk", "1|")],
                "" => (0..18).map(|i| row(if i < 3 { Is::Recent } else { Is::Picture }, &format!("IMG_{:04}.JPG", 200 - i), "0|Pictures")).collect(),
                "0|" => vec![row(Is::Folder, "Downloads", "0|Downloads"), row(Is::Folder, "Pictures", "0|Pictures"), row(Is::Picture, "SHOT0001.PNG", "0|")],
                "0|Pictures" => vec![row(Is::Folder, "Holiday in the mountains", "0|Pictures/Holiday in the mountains"), row(Is::Picture, "Boat.ora", "0|Pictures"), row(Is::Picture, "Castle.png", "0|Pictures")],
                "1|" => return Err(String::from("The drive can't be read.")),
                _ => Vec::new(),
            })
        }
        fn opened(&mut self, k: usize) {
            self.opened.push(k);
        }
        fn read(&mut self, _: usize) -> Result<Vec<u8>, String> {
            Ok(self.photo.clone())
        }
        fn start(&mut self, _: usize, n: usize) -> Result<Vec<u8>, String> {
            Ok(self.photo[..n.min(self.photo.len())].to_vec())
        }
        fn save(&mut self, name: &str, again: bool, data: &[u8]) -> Result<(String, String), String> {
            if name.ends_with(".pdf") { crate::pdf::Book::open(data.to_vec(), "").map(|_| ()).map_err(|e| format!("{e:?}"))? } else if name.ends_with(".psd") { psd::read(data).map(|_| ())? } else if name.ends_with(".ora") { ora::read(data).map(|_| ())? } else { file::read(data).map(|_| ())? };
            self.saved.push((String::from(name), again, data.len()));
            self.late = 9000;
            self.last = data.to_vec();
            Ok((String::from(name), String::from("Pictures")))
        }
        fn copy(&mut self, w: usize, h: usize, px: &[u32]) -> bool {
            self.copied = Some((w, h, px.to_vec()));
            true
        }
        fn paste(&mut self) -> Option<file::Picture> {
            self.clip.take()
        }
        fn paste_text(&mut self) -> Option<String> {
            Some(self.text.clone()).filter(|t| !t.is_empty())
        }
        fn copy_text(&mut self, t: &str) {
            self.text = String::from(t);
        }
        fn keep(&mut self, t: &str) {
            self.kept = String::from(t);
        }
        fn kept(&mut self) -> String {
            self.kept.clone()
        }
        fn now(&mut self) -> u64 {
            self.t
        }
        fn clock(&mut self) -> u64 {
            self.t + self.late
        }
        fn present(&mut self, a: Area) {
            self.shown.push(a);
        }
    }

    // The window's pixels are one static: the tests take turns.
    static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

    pub(super) fn start(w: usize, h: usize) -> (App, Fake, std::sync::MutexGuard<'static, ()>) {
        let g = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let px = Box::leak(vec![0u32; w * h].into_boxed_slice());
        let font: &'static [u8] = include_bytes!("../shared/fonts/inter/inter.bin");
        unsafe { lend(px.as_mut_ptr(), px.len(), font.as_ptr(), font.len()) };
        let mut photo = Doc::blank(1200, 800, 0x6090B0);
        let _ = photo.paste(600, 500, &(0..300_000u32).map(|i| 0xFF00_0000 | (i / 600 * 255 / 500) << 8 | (i % 600) * 255 / 600).collect::<Vec<_>>());
        let photo = file::write_png(&photo);
        let mut f = Fake { t: 1000, late: 0, shown: Vec::new(), saved: Vec::new(), photo, last: Vec::new(), opened: Vec::new(), copied: None, clip: None, text: String::new(), kept: String::new() };
        let mut a = App::new(w, h);
        a.tick(&mut f);
        (a, f, g)
    }

    pub(super) fn at(a: &App, act: Act) -> (i32, i32) {
        a.hits.iter().find(|h| h.1 == act).unwrap_or_else(|| panic!("no {act:?}")).0.mid()
    }

    pub(super) fn tap(a: &mut App, f: &mut Fake, act: Act) {
        let (x, y) = at(a, act);
        a.down(f, 0, x, y);
        f.t += 60;
        a.up(f, 0);
        f.t += 200;
    }

    pub(super) fn stroke(a: &mut App, f: &mut Fake, pts: &[(i32, i32)]) {
        a.down(f, 0, pts[0].0, pts[0].1);
        for w in pts.windows(2) {
            for i in 1..=10 {
                f.t += 8;
                a.moved(f, 0, w[0].0 + (w[1].0 - w[0].0) * i / 10, w[0].1 + (w[1].1 - w[0].1) * i / 10);
            }
        }
        a.up(f, 0);
        f.t += 300;
    }

    /// With DRAW_SHOTS=folder, keep a picture of the window to look at.
    pub(super) fn shot(a: &App, name: &str) {
        if let Ok(dir) = std::env::var("DRAW_SHOTS") {
            let px: Vec<u32> = pixels(a.w * a.h).unwrap().iter().map(|p| p | 0xFF00_0000).collect();
            std::fs::write(std::format!("{dir}/{name}.png"), file::write_png(&Doc::from_pixels(a.w, a.h, &px))).unwrap();
        }
    }

    #[test]
    fn open_paint_undo_save() {
        let (mut a, mut f, _g) = start(1700, 1040);
        shot(&a, "1-start");
        tap(&mut a, &mut f, Act::Open);
        assert_eq!(a.sheet_name(), "open");
        shot(&a, "2-open");
        tap(&mut a, &mut f, Act::Row(0));
        tap(&mut a, &mut f, Act::OpenChosen);
        assert_eq!((a.sheet_name(), a.doc.w, a.doc.h), ("none", 1200, 800));
        assert!(!a.doc.dirty);
        let s = a.stage();
        let y = s.y + s.h / 2;
        tap(&mut a, &mut f, Act::Swatch(4));
        stroke(&mut a, &mut f, &[(s.x + 200, y), (s.x + 500, y - 200), (s.x + 800, y)]);
        tap(&mut a, &mut f, Act::Brush(1));
        stroke(&mut a, &mut f, &[(s.x + 200, y + 60), (s.x + 500, y - 140), (s.x + 800, y + 60)]);
        a.size[0] = 90.0;
        tap(&mut a, &mut f, Act::Brush(2));
        stroke(&mut a, &mut f, &[(s.x + 200, y + 200), (s.x + 800, y + 200)]);
        assert!(a.doc.dirty && a.doc.can_undo());
        shot(&a, "3-painted");
        let with = a.doc.flat[0].2.clone();
        tap(&mut a, &mut f, Act::Undo);
        assert!(a.doc.flat[0].2 != with);
        tap(&mut a, &mut f, Act::Redo);
        assert!(a.doc.flat[0].2 == with);
        a.close(&mut f);
        assert!(!a.quit && a.sheet_name() == "unsaved");
        shot(&a, "4-unsaved");
        tap(&mut a, &mut f, Act::Close);
        tap(&mut a, &mut f, Act::Save);
        assert_eq!(a.sheet_name(), "save");
        shot(&a, "4-save-as");
        tap(&mut a, &mut f, Act::SavePicture);
        assert_eq!(f.saved.last().map(|s| (s.0.as_str(), s.1)), Some(("IMG_0200 edited.png", false)));
        tap(&mut a, &mut f, Act::Save);
        assert!(f.saved.last().unwrap().1);
        shot(&a, "5-saved");
        a.close(&mut f);
        assert!(a.quit);
    }

    #[test]
    fn part_updates_match_a_full_draw() {
        let (mut a, mut f, _g) = start(1300, 900);
        let s = a.stage();
        stroke(&mut a, &mut f, &[(s.x + 150, s.y + 100), (s.x + 500, s.y + 500)]);
        // Mid-stroke, the screen holds what a full redraw would show.
        a.down(&mut f, 0, s.x + 200, s.y + 400);
        for i in 1..20 {
            f.t += 8;
            a.moved(&mut f, 0, s.x + 200 + i * 15, s.y + 400 - i * 10);
        }
        let now = pixels(1300 * 900).unwrap().to_vec();
        a.stale_all = true;
        a.tick(&mut f);
        assert!(now == *pixels(1300 * 900).unwrap());
    }

    /// The "Saved" note going away must not draw the picture over a sheet.
    #[test]
    fn note_fades_under_a_sheet() {
        let (mut a, mut f, _g) = start(1300, 900);
        a.say(String::from("Saved"), f.t);
        a.act(&mut f, Act::New);
        f.t += 6000;
        a.tick(&mut f);
        let now = pixels(1300 * 900).unwrap().to_vec();
        a.stale_all = true;
        a.tick(&mut f);
        assert!(now == *pixels(1300 * 900).unwrap());
    }

    #[test]
    fn second_finger_zooms_and_leaves_no_paint() {
        let (mut a, mut f, _g) = start(1300, 900);
        let s = a.stage();
        let z = a.view.zoom;
        a.down(&mut f, 0, s.x + 300, s.y + 400);
        f.t += 40;
        a.moved(&mut f, 0, s.x + 305, s.y + 400);
        f.t += 40;
        a.down(&mut f, 1, s.x + 500, s.y + 400);
        for i in 1..=10 {
            f.t += 8;
            a.moved(&mut f, 1, s.x + 500 + i * 20, s.y + 400);
        }
        a.up(&mut f, 1);
        a.up(&mut f, 0);
        assert!(a.view.zoom > z * 1.7, "{} {z}", a.view.zoom);
        assert!(!a.doc.can_undo() && !a.doc.dirty);
        // A quick tap with two fingers undoes.
        stroke(&mut a, &mut f, &[(s.x + 300, s.y + 400), (s.x + 500, s.y + 400)]);
        assert!(a.doc.can_undo());
        a.down(&mut f, 0, s.x + 300, s.y + 400);
        a.down(&mut f, 1, s.x + 500, s.y + 400);
        f.t += 90;
        a.up(&mut f, 0);
        a.up(&mut f, 1);
        assert!(!a.doc.can_undo() && a.doc.can_redo());
    }

    #[test]
    fn small_window() {
        let (mut a, mut f, _g) = start(900, 640);
        assert!(!a.panel);
        shot(&a, "6-small");
        tap(&mut a, &mut f, Act::Panel);
        shot(&a, "7-small-panel");
        tap(&mut a, &mut f, Act::Tab(1));
        shot(&a, "8-small-layers");
    }

    #[test]
    fn layers_panel() {
        let (mut a, mut f, _g) = start(1700, 1040);
        tap(&mut a, &mut f, Act::Open);
        tap(&mut a, &mut f, Act::Row(0));
        tap(&mut a, &mut f, Act::OpenChosen);
        let s = a.stage();
        let y = s.y + s.h / 2;
        a.size[0] = 120.0;
        stroke(&mut a, &mut f, &[(s.x + 200, y), (s.x + 800, y - 100)]);
        tap(&mut a, &mut f, Act::Do(Cmd::AddLayer));
        assert_eq!((a.doc.layers.len(), a.doc.active), (3, 2));
        tap(&mut a, &mut f, Act::Swatch(5));
        stroke(&mut a, &mut f, &[(s.x + 300, y - 200), (s.x + 700, y + 200)]);
        tap(&mut a, &mut f, Act::Modes);
        shot(&a, "9-modes");
        tap(&mut a, &mut f, Act::Mode(1));
        assert_eq!(a.doc.layers[2].look.mode, Mode::Multiply);
        // The opacity slider: what it shows while it moves, then one undo step.
        let (x, ly) = at(&a, Act::LayerOpacity);
        a.down(&mut f, 0, x + 40, ly);
        a.moved(&mut f, 0, x + 10, ly);
        a.moved(&mut f, 0, x, ly);
        a.up(&mut f, 0);
        assert_eq!(percent(a.doc.layers[2].look.opacity), 50);
        tap(&mut a, &mut f, Act::Undo);
        assert_eq!(a.doc.layers[2].look.opacity, 255);
        tap(&mut a, &mut f, Act::Redo);
        tap(&mut a, &mut f, Act::MaskButton);
        assert!(a.doc.on_mask);
        stroke(&mut a, &mut f, &[(s.x + 500, y - 100), (s.x + 520, y + 100)]);
        f.t += 5000;
        a.tick(&mut f);
        shot(&a, "10-layers");
        tap(&mut a, &mut f, Act::MaskButton);
        shot(&a, "11-mask");
        tap(&mut a, &mut f, Act::Close);
        // The photo is locked until its lock is opened.
        tap(&mut a, &mut f, Act::Layer(0));
        let was = a.doc.flat[0].2.clone();
        stroke(&mut a, &mut f, &[(s.x + 300, y), (s.x + 700, y)]);
        assert!(a.doc.flat[0].2 == was && a.toast.is_some());
        shot(&a, "12-locked");
        // Saved with its layers and opened again, then saved over the same file.
        tap(&mut a, &mut f, Act::Save);
        tap(&mut a, &mut f, Act::SaveLayers);
        assert_eq!(f.saved.last().map(|s| (s.0.as_str(), s.1)), Some(("IMG_0200.ora", false)));
        assert!(!a.doc.dirty);
        f.photo = f.last.clone();
        tap(&mut a, &mut f, Act::Open);
        tap(&mut a, &mut f, Act::Place(0));
        // (A second tap on the same one opens it.)
        tap(&mut a, &mut f, Act::Row(1));
        tap(&mut a, &mut f, Act::Row(1));
        assert_eq!((a.doc.layers.len(), a.doc.layers[2].mask.is_some()), (3, true));
        assert!(a.doc.flat[0].2 == was);
        tap(&mut a, &mut f, Act::Save);
        assert_eq!(f.saved.last().map(|s| (s.0.as_str(), s.1)), Some(("Boat.ora", true)));
        // The same as a Photoshop file, saved over after that.
        a.saved = None;
        tap(&mut a, &mut f, Act::Save);
        shot(&a, "12-save");
        tap(&mut a, &mut f, Act::SavePhotoshop);
        assert_eq!(f.saved.last().map(|s| (s.0.as_str(), s.1)), Some(("Boat.psd", false)));
        // (It took longer than a message stays: the message counts from when it was done.)
        a.tick(&mut f);
        assert!(a.toast.as_ref().is_some_and(|t| t.0.starts_with("Saved as Boat.psd") && t.1 > f.t + f.late + 2000));
        let psd = f.last.clone();
        assert!(a.load(&mut f, String::from("Boat.psd"), &psd, true) && a.doc.flat[0].2 == was && !a.photo);
        assert_eq!((a.doc.layers.len(), a.doc.layers[2].mask.is_some(), a.saved.as_deref()), (3, true, Some("Boat.psd")));
        tap(&mut a, &mut f, Act::Save);
        assert_eq!(f.saved.last().map(|s| (s.0.as_str(), s.1)), Some(("Boat.psd", true)));
        // From another folder it isn't written over.
        assert!(a.load(&mut f, String::from("Boat.psd"), &psd, false) && a.saved.is_none());
        // Many layers: the list scrolls.
        for _ in 0..6 {
            tap(&mut a, &mut f, Act::Do(Cmd::AddLayer));
        }
        let (lx, ly) = at(&a, Act::Layers);
        a.wheel(&mut f, lx, ly, -20, false);
        assert!(a.lscroll > 0);
        tap(&mut a, &mut f, Act::Layer(0));
        assert_eq!(a.doc.active, 0);
        shot(&a, "13-many");
    }

    /// From `t` of the way along a control to `to` (0 to 1 each way).
    fn slide(a: &mut App, f: &mut Fake, act: Act, from: (f32, f32), to: (f32, f32)) {
        let r = a.rect_of(act).unwrap_or_else(|| panic!("no {act:?}"));
        let p = |q: (f32, f32)| (r.x + (r.w as f32 * q.0) as i32, r.y + (r.h as f32 * q.1) as i32);
        stroke(a, f, &[p(from), p(to)]);
    }

    #[test]
    fn open_window() {
        let (mut a, mut f, _g) = start(1700, 1040);
        tap(&mut a, &mut f, Act::Open);
        assert!(a.report().contains("folder Recent\n"));
        // Small pictures come one by one while nothing else happens.
        assert_eq!(a.wait(f.t), 0);
        for _ in 0..9 {
            f.t += 300;
            a.tick(&mut f);
        }
        shot(&a, "50-open-recent");
        tap(&mut a, &mut f, Act::Place(0));
        tap(&mut a, &mut f, Act::Row(0));
        assert!(a.report().contains("folder Zarus OS/Pictures/Holiday in the mountains\n") && a.report().contains("files 0\n"));
        shot(&a, "51-open-empty");
        tap(&mut a, &mut f, Act::Crumb(1));
        tap(&mut a, &mut f, Act::FolderUp);
        assert!(a.report().contains("folder Zarus OS\n"));
        tap(&mut a, &mut f, Act::Back);
        assert!(a.report().contains("folder Zarus OS/Pictures\n"));
        tap(&mut a, &mut f, Act::AsList(true));
        for _ in 0..3 {
            f.t += 300;
            a.tick(&mut f);
        }
        tap(&mut a, &mut f, Act::Row(2));
        shot(&a, "52-open-list");
        tap(&mut a, &mut f, Act::Drive(1));
        shot(&a, "53-open-problem");
        // Typing searches, Return opens the only one found.
        tap(&mut a, &mut f, Act::Recent);
        "0188".chars().for_each(|c| a.key(&mut f, c));
        assert!(a.report().contains("files 1\n"));
        shot(&a, "54-open-search");
        a.key(&mut f, '\r');
        assert_eq!((a.sheet_name(), a.name.as_str(), f.opened.as_slice()), ("none", "IMG_0188.JPG", &[12usize][..]));
    }

    #[test]
    fn the_desktop_can_end_it_and_open_the_picture_later() {
        let (mut a, mut f, _g) = start(1700, 1040);
        let file = |a: &App| a.report().lines().find_map(|l| l.strip_prefix("file ").map(String::from)).unwrap();
        assert_eq!(file(&a), "new");
        // From Files, for editing: a photo, not saved by Draw.
        let photo = f.photo.clone();
        a.give(&mut f, String::from("Boat.png"), photo.clone());
        assert_eq!((file(&a).as_str(), a.editing, f.opened.as_slice()), ("0 1", true, &[GIVEN][..]));
        // Its layers saved: the file has everything, and is saved over from now on.
        assert!(a.save(&mut f, As::Layers));
        assert_eq!(file(&a), "1 1");
        let layers = f.last.clone();
        a.give(&mut f, String::from("Boat.ora\t1 0"), layers);
        assert_eq!((a.name.as_str(), a.saved.as_deref(), a.editing, file(&a).as_str()), ("Boat.ora", Some("Boat.ora"), false, "1 0"));
        // A finished picture doesn't have the layers, nor is a new one in any file.
        assert!(a.save(&mut f, As::Png));
        assert_eq!(file(&a), "none");
        a.give(&mut f, String::from("Boat.png\t0 0"), photo);
        assert_eq!((file(&a).as_str(), a.editing), ("0 0", false));
        a.go(&mut f, After::New(1));
        assert_eq!(file(&a), "none");
    }

    #[test]
    fn photo_mode() {
        let (mut a, mut f, _g) = start(1700, 1040);
        tap(&mut a, &mut f, Act::Open);
        tap(&mut a, &mut f, Act::Row(0));
        tap(&mut a, &mut f, Act::OpenChosen);
        let was = a.doc.flat[0].2.clone();
        tap(&mut a, &mut f, Act::Switch(1));
        assert!(a.editing && a.doc.layers.len() == 2 && !a.doc.dirty);
        shot(&a, "20-photo");
        // A slider makes the adjustment layer; one undo takes both back.
        slide(&mut a, &mut f, Act::Value(0), (0.5, 0.7), (0.75, 0.7));
        assert_eq!(a.doc.layers.len(), 3);
        assert!(a.doc.flat[0].2 != was);
        let Kind::Light(v) = a.settings() else { panic!() };
        assert!((45..60).contains(&v[0]), "{v:?}");
        shot(&a, "21-exposure");
        tap(&mut a, &mut f, Act::Undo);
        assert!(a.doc.layers.len() == 2 && a.doc.flat[0].2 == was);
        tap(&mut a, &mut f, Act::Redo);
        // Colour is in the same layer.
        tap(&mut a, &mut f, Act::EditTab(1));
        slide(&mut a, &mut f, Act::Value(6), (0.5, 0.7), (0.7, 0.7));
        assert_eq!(a.doc.layers.len(), 3);
        shot(&a, "22-colour");
        // A tap on the curve adds a point, a drag moves it, pulling it off removes it.
        tap(&mut a, &mut f, Act::EditTab(2));
        slide(&mut a, &mut f, Act::Curve, (0.25, 0.75), (0.25, 0.85));
        slide(&mut a, &mut f, Act::Curve, (0.75, 0.25), (0.75, 0.15));
        let points = |a: &App| match a.settings() {
            Kind::Curves(c) => c[0].clone(),
            _ => panic!(),
        };
        assert_eq!((points(&a).len(), a.doc.layers.len()), (4, 4));
        assert!(points(&a)[1].1 < points(&a)[1].0 && points(&a)[2].1 > points(&a)[2].0);
        shot(&a, "23-curves");
        slide(&mut a, &mut f, Act::Curve, (0.25, 0.85), (0.25, 1.5));
        assert_eq!(points(&a).len(), 3);
        tap(&mut a, &mut f, Act::Channel(3));
        slide(&mut a, &mut f, Act::Curve, (0.5, 0.5), (0.5, 0.3));
        shot(&a, "24-blue");
        tap(&mut a, &mut f, Act::Reset);
        assert_eq!(points(&a).len(), 3); // (only blue went back)
        tap(&mut a, &mut f, Act::EditTab(3));
        tap(&mut a, &mut f, Act::Auto);
        slide(&mut a, &mut f, Act::Value(11), (0.5, 0.7), (0.6, 0.7));
        assert!(matches!(a.settings(), Kind::Levels(l) if l.mid > 120));
        assert_eq!(a.doc.layers.len(), 5);
        shot(&a, "25-levels");
        // A tap on an adjustment in the list brings its settings back, to change again.
        tap(&mut a, &mut f, Act::Switch(0));
        tap(&mut a, &mut f, Act::Layer(2));
        assert!(a.editing && a.edit == 1);
        tap(&mut a, &mut f, Act::EditTab(0));
        tap(&mut a, &mut f, Act::Auto);
        shot(&a, "26-auto");
        // The photo below never changed.
        let top = a.doc.layers.len() - 1;
        for l in 2..=top {
            tap(&mut a, &mut f, Act::Eye(l as u8));
        }
        assert!(a.doc.flat[0].2 == was);
        // As a JPEG, beside the photo.
        tap(&mut a, &mut f, Act::Save);
        tap(&mut a, &mut f, Act::Quality(0));
        shot(&a, "27-save-as");
        tap(&mut a, &mut f, Act::SaveJpeg);
        assert_eq!(f.saved.last().map(|s| (s.0.as_str(), s.1)), Some(("IMG_0200 edited.jpg", false)));
        tap(&mut a, &mut f, Act::Save);
        assert_eq!(f.saved.last().map(|s| (s.0.as_str(), s.1)), Some(("IMG_0200 edited.jpg", true)));
    }

    #[test]
    fn crop_and_straighten() {
        let (mut a, mut f, _g) = start(1700, 1040);
        tap(&mut a, &mut f, Act::Open);
        tap(&mut a, &mut f, Act::Row(0));
        tap(&mut a, &mut f, Act::OpenChosen);
        let was = a.doc.flat[0].2.clone();
        tap(&mut a, &mut f, Act::Tool(Tool::Crop));
        shot(&a, "30-crop");
        // Straighten: the frame gets smaller, never off the picture, and grows back.
        slide(&mut a, &mut f, Act::Angle, (0.5, 0.5), (0.7, 0.5));
        let c = a.crop.as_ref().unwrap();
        assert!(c.angled() > 5.0 && c.part().x0 > 0, "{} {:?}", c.angled(), c.part());
        shot(&a, "31-turned");
        slide(&mut a, &mut f, Act::Angle, (0.7, 0.5), (0.5, 0.5));
        assert_eq!(a.crop.as_ref().unwrap().part(), a.doc.all());
        slide(&mut a, &mut f, Act::Angle, (0.5, 0.5), (0.6, 0.5));
        tap(&mut a, &mut f, Act::Shape(4));
        let p = a.crop.as_ref().unwrap().part();
        assert!((((p.x1 - p.x0) as f32 / (p.y1 - p.y0) as f32) - 16.0 / 9.0).abs() < 0.02, "{p:?}");
        tap(&mut a, &mut f, Act::Shape(4));
        let p = a.crop.as_ref().unwrap().part();
        assert!(p.x1 - p.x0 < p.y1 - p.y0);
        tap(&mut a, &mut f, Act::Shape(0));
        // Pull the top left corner in.
        let p = a.crop.as_ref().unwrap().part();
        let on = |a: &App, x: i32, y: i32| (a.stage().x + (a.view.x + x as f32 * a.view.zoom) as i32, a.stage().y + (a.view.y + y as f32 * a.view.zoom) as i32);
        let corner = on(&a, p.x0, p.y0);
        a.down(&mut f, 0, corner.0, corner.1);
        a.moved(&mut f, 0, corner.0 + 80, corner.1 + 60);
        a.moved(&mut f, 0, corner.0 + 160, corner.1 + 90);
        shot(&a, "32-corner");
        a.up(&mut f, 0);
        let q = a.crop.as_ref().unwrap().part();
        assert!(q.x0 > p.x0 + 100 && q.y0 > p.y0 + 50 && (q.x1, q.y1) == (p.x1, p.y1), "{p:?} {q:?}");
        tap(&mut a, &mut f, Act::CropDone);
        assert!(a.crop.is_none() && a.tool == Tool::Brush);
        assert_eq!((a.doc.w as i32, a.doc.h as i32), (q.x1 - q.x0, q.y1 - q.y0));
        shot(&a, "33-cropped");
        // Nothing is lost: the crop tool still shows all of it, and undo brings it back.
        tap(&mut a, &mut f, Act::Undo);
        assert!((a.doc.w, a.doc.h) == (1200, 800) && a.doc.flat[0].2 == was);
        tap(&mut a, &mut f, Act::Redo);
        a.key(&mut f, 'c');
        shot(&a, "34-again");
        a.key(&mut f, '\u{1b}');
        assert!(a.crop.is_none());
        // Turned while cropping, and the sheet to resize.
        let (w, h) = (a.doc.w, a.doc.h);
        tap(&mut a, &mut f, Act::Tool(Tool::Crop));
        tap(&mut a, &mut f, Act::Do(Cmd::TurnRight));
        assert!(a.crop.is_some() && (a.doc.w, a.doc.h) == (h, w));
        shot(&a, "35-right");
        a.command(&mut f, Cmd::Resize);
        assert!(a.crop.is_none());
        slide(&mut a, &mut f, Act::Scale, (0.5, 0.5), (0.25, 0.5));
        shot(&a, "36-resize");
        tap(&mut a, &mut f, Act::Side(1080));
        tap(&mut a, &mut f, Act::ScaleDone);
        assert_eq!(a.doc.w.max(a.doc.h), 1080);
        shot(&a, "37-resized");
    }

    /// The window's point over a picture point.
    fn over_doc(a: &App, x: f32, y: f32) -> (i32, i32) {
        (a.stage().x + (a.view.x + x * a.view.zoom) as i32, a.stage().y + (a.view.y + y * a.view.zoom) as i32)
    }

    /// The picture on the screen is what a full redraw would show. (The panel's small
    /// ones follow when the finger lifts.)
    fn all_shown(a: &mut App, f: &mut Fake) {
        let s = a.stage();
        let seen = |a: &App| -> Vec<u32> {
            let px = pixels(a.w * a.h).unwrap();
            (s.y..s.y + s.h).flat_map(|y| px[y as usize * a.w + s.x as usize..][..s.w as usize].to_vec()).collect()
        };
        let now = seen(a);
        a.stale_all = true;
        a.tick(f);
        let odd = now.iter().zip(&seen(a)).enumerate().filter(|p| p.1.0 != p.1.1).map(|p| (p.0 as i32 % s.w, p.0 as i32 / s.w)).collect::<Vec<_>>();
        assert!(odd.is_empty(), "{} points, from {:?} to {:?}", odd.len(), odd.first(), odd.last());
    }

    #[test]
    fn selecting() {
        let (mut a, mut f, _g) = start(1700, 1040);
        tap(&mut a, &mut f, Act::Open);
        tap(&mut a, &mut f, Act::Row(0));
        tap(&mut a, &mut f, Act::OpenChosen);
        tap(&mut a, &mut f, Act::Tool(Tool::Select));
        shot(&a, "60-select");
        let p = |a: &App, x: f32, y: f32| over_doc(a, x, y);
        let (q, r) = (p(&a, 200.0, 100.0), p(&a, 600.0, 400.0));
        a.down(&mut f, 0, q.0, q.1);
        a.moved(&mut f, 0, r.0 - 50, r.1);
        a.moved(&mut f, 0, r.0, r.1);
        shot(&a, "61-dragging");
        a.up(&mut f, 0);
        let b = a.doc.selection().unwrap().bounds;
        assert!(b.x0.abs_diff(200) < 3 && b.y1.abs_diff(400) < 3 && !a.doc.dirty, "{b:?}");
        assert!(a.report().contains("selected 1\n"));
        tap(&mut a, &mut f, Act::Join(1));
        tap(&mut a, &mut f, Act::Ellipse(true));
        let (q, r) = (p(&a, 500.0, 300.0), p(&a, 800.0, 600.0));
        stroke(&mut a, &mut f, &[q, r]);
        assert!(a.doc.selection().unwrap().has(650, 450) && a.doc.selection().unwrap().has(210, 110));
        slide(&mut a, &mut f, Act::Feather, (0.1, 0.5), (0.45, 0.5));
        assert!((8..40).contains(&a.doc.feather()), "{}", a.doc.feather());
        shot(&a, "62-added");
        slide(&mut a, &mut f, Act::Feather, (0.45, 0.5), (0.0, 0.5));
        assert_eq!(a.doc.feather(), 0);
        // Subtract with the lasso, then paint: only inside.
        tap(&mut a, &mut f, Act::Tool(Tool::Lasso));
        tap(&mut a, &mut f, Act::Join(2));
        let pts: Vec<_> = [(300.0, 200.0), (420.0, 180.0), (450.0, 300.0), (320.0, 320.0)].iter().map(|q| p(&a, q.0, q.1)).collect();
        a.down(&mut f, 0, pts[0].0, pts[0].1);
        pts[1..].iter().for_each(|q| a.moved(&mut f, 0, q.0, q.1));
        shot(&a, "63-lasso");
        a.up(&mut f, 0);
        assert!(!a.doc.selection().unwrap().has(380, 250));
        tap(&mut a, &mut f, Act::Tool(Tool::Brush));
        a.size[0] = 90.0;
        a.stale_all = true;
        let (q, r) = (p(&a, 100.0, 150.0), p(&a, 900.0, 450.0));
        a.down(&mut f, 0, q.0, q.1);
        for i in 1..=20 {
            f.t += 8;
            a.moved(&mut f, 0, q.0 + (r.0 - q.0) * i / 20, q.1 + (r.1 - q.1) * i / 20);
        }
        all_shown(&mut a, &mut f);
        a.up(&mut f, 0);
        shot(&a, "64-painted-inside");
        assert!(a.doc.layer_at(1, 150, 170) == 0 && a.doc.layer_at(1, 250, 200) != 0 && a.doc.layer_at(1, 380, 250) == 0);
        a.key(&mut f, '\u{7f}');
        assert!(a.doc.layer_at(1, 250, 200) == 0);
        // Copied and put back: in its place, on a layer of its own; then moved.
        a.command(&mut f, Cmd::Copy);
        f.clip = f.copied.take().map(|(w, h, px)| file::Picture::new(w, h, px));
        a.key(&mut f, '\u{1b}');
        assert!(a.doc.selection().is_none());
        a.command(&mut f, Cmd::Paste);
        assert_eq!((a.doc.layers.len(), a.doc.active), (3, 2));
        assert!(a.doc.layer_at(2, 250, 200) >> 24 == 255 && a.doc.layer_at(2, 380, 250) == 0);
        a.key(&mut f, 'v');
        let (q, r) = (p(&a, 250.0, 200.0), p(&a, 650.0, 300.0));
        a.down(&mut f, 0, q.0, q.1);
        a.moved(&mut f, 0, r.0, r.1);
        shot(&a, "65-moving");
        a.up(&mut f, 0);
        assert!(a.doc.layer_at(2, 250, 200) == 0 && a.doc.layer_at(2, 650, 300) != 0);
        tap(&mut a, &mut f, Act::Undo);
        assert!(a.doc.layer_at(2, 250, 200) != 0);
        // The wand; its slider does the last tap again.
        tap(&mut a, &mut f, Act::Layer(1));
        a.key(&mut f, 'w');
        tap(&mut a, &mut f, Act::Join(0));
        let q = p(&a, 100.0, 700.0);
        a.down(&mut f, 0, q.0, q.1);
        f.t += 50;
        a.up(&mut f, 0);
        let n = a.doc.selection().unwrap().px().iter().filter(|&&v| v > 0).count();
        slide(&mut a, &mut f, Act::Tolerance, (0.3, 0.5), (1.0, 0.5));
        assert!(a.doc.selection().unwrap().px().iter().filter(|&&v| v > 0).count() > n);
        shot(&a, "66-wand");
        tap(&mut a, &mut f, Act::Do(Cmd::SelectRest));
        tap(&mut a, &mut f, Act::Do(Cmd::MaskSelected));
        assert!(a.doc.layers[1].mask.is_some() && a.doc.selection().is_none());
        // A second finger: a pinch, nothing gets selected.
        a.key(&mut f, 'm');
        let steps = a.doc.can_redo();
        a.down(&mut f, 0, q.0, q.1);
        a.moved(&mut f, 0, q.0 + 8, q.1);
        a.down(&mut f, 1, q.0 + 200, q.1);
        a.moved(&mut f, 1, q.0 + 300, q.1);
        a.up(&mut f, 1);
        a.up(&mut f, 0);
        assert!(a.doc.selection().is_none() && a.doc.can_redo() == steps);
    }

    #[test]
    fn retouching() {
        let (mut a, mut f, _g) = start(1700, 1040);
        tap(&mut a, &mut f, Act::Open);
        tap(&mut a, &mut f, Act::Row(0));
        tap(&mut a, &mut f, Act::OpenChosen);
        let spot = a.doc.color_at(150, 150).unwrap();
        // A spot on the photo, healed on the layer above it.
        a.doc.active = 0;
        a.doc.layers[0].look.locked = false;
        a.set_color(0x301010);
        let q = over_doc(&a, 150.0, 150.0);
        a.size[0] = 20.0;
        stroke(&mut a, &mut f, &[q, (q.0 + 8, q.1 + 8)]);
        a.doc.select(1, false);
        assert!(a.doc.color_at(152, 152) != Some(spot));
        tap(&mut a, &mut f, Act::Tool(Tool::Heal));
        a.size[2] = 60.0;
        a.down(&mut f, 0, q.0, q.1);
        a.moved(&mut f, 0, q.0 + 8, q.1 + 8);
        a.moved(&mut f, 0, q.0 + 12, q.1 + 12);
        all_shown(&mut a, &mut f);
        shot(&a, "70-healing");
        a.up(&mut f, 0);
        shot(&a, "71-healed");
        assert_eq!(a.doc.color_at(152, 152), Some(spot));
        // The stamp: the first tap picks the place, then it copies.
        tap(&mut a, &mut f, Act::Tool(Tool::Stamp));
        shot(&a, "72-stamp");
        let (from, to) = (over_doc(&a, 600.0, 400.0), over_doc(&a, 150.0, 600.0));
        stroke(&mut a, &mut f, &[from]);
        assert!(a.doc.layer_at(1, 600, 400) == 0, "picking paints nothing");
        a.down(&mut f, 0, to.0, to.1);
        for i in 1..12 {
            f.t += 8;
            a.moved(&mut f, 0, to.0 + i * 6, to.1 + i * 2);
        }
        all_shown(&mut a, &mut f);
        shot(&a, "73-stamping");
        a.up(&mut f, 0);
        let near = |p: u32, q: u32| (0..3).all(|i| (p >> (8 * i) & 0xFF).abs_diff(q >> (8 * i) & 0xFF) < 4);
        assert!(near(a.doc.color_at(152, 602).unwrap(), a.doc.color_at(602, 402).unwrap()));
        tap(&mut a, &mut f, Act::Tool(Tool::Blur));
        let q = over_doc(&a, 300.0, 400.0);
        stroke(&mut a, &mut f, &[q, (q.0, q.1 + 100)]);
        tap(&mut a, &mut f, Act::Sharpen(true));
        stroke(&mut a, &mut f, &[(q.0 + 200, q.1), (q.0 + 200, q.1 + 100)]);
        shot(&a, "74-sharpen");
        assert_eq!(a.doc.layers.len(), 2);
    }

    #[test]
    fn selecting_in_a_small_window() {
        let (mut a, mut f, _g) = start(900, 640);
        tap(&mut a, &mut f, Act::Tool(Tool::Wand));
        let q = over_doc(&a, 900.0, 600.0);
        stroke(&mut a, &mut f, &[q]);
        assert!(a.doc.selection().is_some());
        shot(&a, "75-small-wand");
        tap(&mut a, &mut f, Act::Panel);
        shot(&a, "76-small-panel");
        tap(&mut a, &mut f, Act::Panel);
        tap(&mut a, &mut f, Act::Tool(Tool::Stamp));
        shot(&a, "77-small-stamp");
    }

    #[test]
    fn photo_mode_in_a_small_window() {
        let (mut a, mut f, _g) = start(900, 640);
        a.command(&mut f, Cmd::Curves);
        a.tick(&mut f);
        assert!(a.panel && a.editing);
        shot(&a, "40-small-curves");
        tap(&mut a, &mut f, Act::EditTab(0));
        shot(&a, "41-small-light");
        tap(&mut a, &mut f, Act::Panel);
        tap(&mut a, &mut f, Act::Tool(Tool::Crop));
        shot(&a, "42-small-crop");
        tap(&mut a, &mut f, Act::CropLeave);
        a.command(&mut f, Cmd::Resize);
        a.tick(&mut f);
        shot(&a, "43-small-resize");
        tap(&mut a, &mut f, Act::Close);
        tap(&mut a, &mut f, Act::Open);
        shot(&a, "44-small-open");
    }

    #[test]
    #[ignore = "timing, run by hand"]
    fn speed() {
        let (mut a, mut f, _g) = start(1800, 1100);
        a.set_doc(Doc::blank(4000, 2667, 0xC0B0A0), String::from("big"), true);
        a.tick(&mut f);
        let s = a.stage();
        for size in [14.0, 100.0, 400.0] {
            a.size[0] = size;
            a.down(&mut f, 0, s.x + 200, s.y + 300);
            let t = std::time::Instant::now();
            let mut worst = 0;
            for i in 1..100 {
                f.t += 8;
                let q = std::time::Instant::now();
                a.moved(&mut f, 0, s.x + 200 + i * 9, s.y + 300 + i * 3);
                worst = worst.max(q.elapsed().as_micros());
            }
            std::println!("size {size}: {} us a move, worst {worst}", t.elapsed().as_micros() / 99);
            a.up(&mut f, 0);
        }
        let t = std::time::Instant::now();
        for _ in 0..20 {
            a.view.zoom_at(1.03, 600.0, 400.0);
            a.stale_stage = true;
            a.tick(&mut f);
        }
        std::println!("zoom: {} us a frame", t.elapsed().as_micros() / 20);
        let t = std::time::Instant::now();
        a.stale_all = true;
        a.tick(&mut f);
        std::println!("whole window: {} us", t.elapsed().as_micros());
        let t = std::time::Instant::now();
        a.save(&mut f, As::Png);
        std::println!("save: {} ms", t.elapsed().as_millis());
        for _ in 0..3 {
            a.doc.duplicate().unwrap();
        }
        a.doc.set_look(Look { mode: Mode::Overlay, ..a.doc.layers[a.doc.active].look.clone() });
        let t = std::time::Instant::now();
        a.doc.flatten(a.doc.all());
        std::println!("flatten 5 layers: {} ms", t.elapsed().as_millis());
        a.fit();
        a.tick(&mut f);
        let (x, y) = at(&a, Act::LayerOpacity);
        let t = std::time::Instant::now();
        a.down(&mut f, 0, x, y);
        std::println!("opacity slider: {} ms to start", t.elapsed().as_millis());
        let t = std::time::Instant::now();
        for i in 0..20 {
            a.moved(&mut f, 0, x - i, y);
        }
        std::println!("opacity slider: {} us a move", t.elapsed().as_micros() / 20);
        a.up(&mut f, 0);
        for (tab, act) in [(0, Act::Value(0)), (2, Act::Curve)] {
            a.act(&mut f, Act::Switch(1));
            let t = std::time::Instant::now();
            a.act(&mut f, Act::EditTab(tab));
            a.tick(&mut f);
            std::println!("photo tab {tab}: {} ms to show", t.elapsed().as_millis());
            let (x, y) = at(&a, act);
            let t = std::time::Instant::now();
            a.down(&mut f, 0, x, y);
            std::println!("  {} ms to start", t.elapsed().as_millis());
            let t = std::time::Instant::now();
            for i in 0..20 {
                a.moved(&mut f, 0, x - i, y);
            }
            std::println!("  {} us a move", t.elapsed().as_micros() / 20);
            let t = std::time::Instant::now();
            a.up(&mut f, 0);
            std::println!("  {} ms to end", t.elapsed().as_millis());
        }
        let t = std::time::Instant::now();
        a.act(&mut f, Act::Tool(Tool::Crop));
        std::println!("crop: {} ms to start", t.elapsed().as_millis());
        a.tick(&mut f);
        let (x, y) = at(&a, Act::Angle);
        a.down(&mut f, 0, x, y);
        let t = std::time::Instant::now();
        for i in 0..20 {
            a.moved(&mut f, 0, x + i * 3, y);
        }
        std::println!("  {} us a move", t.elapsed().as_micros() / 20);
        a.up(&mut f, 0);
        let t = std::time::Instant::now();
        a.act(&mut f, Act::CropDone);
        std::println!("  {} ms to finish", t.elapsed().as_millis());
        let t = std::time::Instant::now();
        a.save(&mut f, As::Layers);
        std::println!("save layers: {} ms", t.elapsed().as_millis());
    }

    #[test]
    #[ignore = "timing, run by hand"]
    fn speed_selecting() {
        let (mut a, mut f, _g) = start(1800, 1100);
        let px: Vec<u32> = (0..4000 * 2667u32).map(|i| 0xFF00_0000 | (i / 4000 / 16) << 16 | 0x8000 | (i.wrapping_mul(2654435761) >> 29) + 100).collect();
        a.set_doc(Doc::from_pixels(4000, 2667, &px), String::from("big"), true);
        let ms = |t: std::time::Instant| t.elapsed().as_millis();
        let line = |a: &mut App, f: &mut Fake, tool: Tool, name: &str| {
            a.act(f, Act::Tool(tool));
            a.tick(f);
            let (x, y) = over_doc(a, 1000.0, 900.0);
            let t = std::time::Instant::now();
            a.down(f, 0, x, y);
            let first = ms(t);
            let (t, mut worst) = (std::time::Instant::now(), 0);
            for i in 1..60 {
                f.t += 8;
                let q = std::time::Instant::now();
                a.moved(f, 0, x + i * 8, y + i * 3);
                worst = worst.max(q.elapsed().as_micros());
            }
            let each = t.elapsed().as_micros() / 59;
            let t = std::time::Instant::now();
            a.up(f, 0);
            std::println!("{name}: {first} ms to start, {each} us a move (worst {worst}), {} ms to end", ms(t));
        };
        line(&mut a, &mut f, Tool::Select, "rectangle");
        line(&mut a, &mut f, Tool::Lasso, "lasso");
        line(&mut a, &mut f, Tool::Wand, "wand");
        let t = std::time::Instant::now();
        a.doc.set_feather(40);
        std::println!("soft edge: {} ms", ms(t));
        line(&mut a, &mut f, Tool::Brush, "brush, selected");
        a.doc.deselect();
        a.size[2] = 120.0;
        a.act(&mut f, Act::Tool(Tool::Stamp));
        a.retouch_down(2500.0, 700.0, 0);
        line(&mut a, &mut f, Tool::Stamp, "stamp");
        line(&mut a, &mut f, Tool::Blur, "blur");
        line(&mut a, &mut f, Tool::Heal, "heal");
        a.size[2] = 500.0;
        line(&mut a, &mut f, Tool::Heal, "heal, wide");
        line(&mut a, &mut f, Tool::Move, "move");
    }

    #[test]
    #[ignore = "timing, run by hand"]
    fn speed_making() {
        let (mut a, mut f, _g) = start(1800, 1100);
        let px: Vec<u32> = (0..4000 * 2667u32).map(|i| 0xFF00_0000 | (i / 4000 / 16) << 16 | 0x8000 | (i.wrapping_mul(2654435761) >> 29) + 100).collect();
        a.set_doc(Doc::from_pixels(4000, 2667, &px), String::from("big"), true);
        let line = |a: &mut App, f: &mut Fake, name: &str| {
            a.tick(f);
            let (x, y) = over_doc(a, 600.0, 500.0);
            let t = std::time::Instant::now();
            a.down(f, 0, x, y);
            let first = t.elapsed().as_millis();
            let (t, mut worst) = (std::time::Instant::now(), 0);
            for i in 1..60 {
                f.t += 8;
                let q = std::time::Instant::now();
                a.moved(f, 0, x + i * 14, y + i * 8);
                worst = worst.max(q.elapsed().as_micros());
            }
            let each = t.elapsed().as_micros() / 59;
            let t = std::time::Instant::now();
            a.up(f, 0);
            std::println!("{name}: {first} ms to start, {each} us a move (worst {worst}), {} ms to end", t.elapsed().as_millis());
        };
        a.size[0] = 120.0;
        for k in 0..Brush::READY.len() {
            a.act(&mut f, Act::Brush(k as u8));
            line(&mut a, &mut f, Brush::READY[k].0);
        }
        a.act(&mut f, Act::Tool(Tool::Shape));
        for (k, fill, name) in [(1, false, "arrow"), (4, false, "ellipse"), (4, true, "ellipse, filled"), (6, true, "star, filled")] {
            a.act(&mut f, Act::Form(k));
            a.act(&mut f, Act::Filled(fill));
            line(&mut a, &mut f, name);
        }
        a.act(&mut f, Act::Tool(Tool::Gradient));
        line(&mut a, &mut f, "gradient");
        a.act(&mut f, Act::FadeRound(true));
        line(&mut a, &mut f, "round gradient");
        a.act(&mut f, Act::Tool(Tool::Text));
        a.size[4] = 300.0;
        let (x, y) = over_doc(&a, 800.0, 800.0);
        a.down(&mut f, 0, x, y);
        a.up(&mut f, 0);
        let (t, mut worst) = (std::time::Instant::now(), 0);
        for c in "The quick brown fox\rjumps over the lazy\rdog, twice a day".chars() {
            let q = std::time::Instant::now();
            a.key(&mut f, c);
            worst = worst.max(q.elapsed().as_millis());
        }
        std::println!("a letter: {} ms (worst {worst})", t.elapsed().as_millis() / 57);
        let (x, y) = over_doc(&a, 1200.0, 900.0);
        a.down(&mut f, 0, x, y);
        let t = std::time::Instant::now();
        for i in 1..20 {
            a.moved(&mut f, 0, x + i * 9, y);
        }
        std::println!("moving text: {} ms", t.elapsed().as_millis() / 19);
        a.up(&mut f, 0);
        shot(&a, "70-speed");
    }

    #[test]
    #[ignore]
    fn ridge() {
        let (mut a, mut f, _g) = start(1800, 1100);
        let d = std::fs::read("/tmp/ridge.jpg").unwrap();
        a.give(&mut f, String::from("Ridge.jpg"), d);
        let (w, h) = (a.doc.w as f32, a.doc.h as f32);
        a.act(&mut f, Act::Tool(Tool::Wand));
        let p: Vec<_> = [(0.2, 0.03), (0.3, 0.12), (0.4, 0.2), (0.55, 0.3), (0.6, 0.35)].iter().map(|q| over_doc(&a, w * q.0, h * q.1)).collect();
        stroke(&mut a, &mut f, &p);
        shot(&a, "80-sky");
        a.act(&mut f, Act::EditTab(1));
        a.tick(&mut f);
        slide(&mut a, &mut f, Act::Value(6), (0.5, 0.7), (0.9, 0.7));
        shot(&a, "81-warm-sky");
        a.command(&mut f, Cmd::Deselect);
        a.act(&mut f, Act::Tool(Tool::Heal));
        a.size[2] = 90.0;
        a.tick(&mut f);
        shot(&a, "82-before");
        let p: Vec<_> = [(0.5, 0.5), (0.53, 0.52)].iter().map(|q| over_doc(&a, w * q.0, h * q.1)).collect();
        stroke(&mut a, &mut f, &p);
        shot(&a, "83-after");
    }

    #[test]
    fn shapes_and_gradients() {
        let (mut a, mut f, _g) = start(1700, 1040);
        tap(&mut a, &mut f, Act::Tool(Tool::Gradient));
        shot(&a, "50-gradient-bar");
        let s = a.stage();
        let white = a.doc.flat[0].2.clone();
        // A tap lays none.
        stroke(&mut a, &mut f, &[(s.x + 500, s.y + 300), (s.x + 501, s.y + 300)]);
        assert!(a.doc.flat[0].2 == white && a.toast.is_some());
        // The second colour is set by tapping it, then a swatch.
        tap(&mut a, &mut f, Act::FadeEnd(1));
        tap(&mut a, &mut f, Act::Swatch(6));
        assert_eq!((a.tool, a.color()), (Tool::Gradient, 0xFFD23F));
        a.down(&mut f, 0, s.x + 300, s.y + 200);
        a.moved(&mut f, 0, s.x + 900, s.y + 800);
        shot(&a, "51-gradient-drag");
        a.up(&mut f, 0);
        shot(&a, "52-gradient");
        let c = |a: &App, x, y| a.doc.color_at(x, y).unwrap();
        assert!(c(&a, 2, 2) & 0xFF > 0xD0 && c(&a, 1790, 1190) & 0xFF < 0x50, "{:X} {:X}", c(&a, 2, 2), c(&a, 1790, 1190));
        // Shapes: they keep the colour, and are one step each.
        tap(&mut a, &mut f, Act::Tool(Tool::Shape));
        let before = a.doc.flat[0].2.clone();
        for (k, fill) in [(0, false), (1, false), (2, true), (3, false), (4, true), (5, false), (6, true)] {
            tap(&mut a, &mut f, Act::Form(k));
            tap(&mut a, &mut f, Act::Filled(fill));
            tap(&mut a, &mut f, Act::Swatch(k + 2));
            let (x, y) = (s.x + 160 + k as i32 % 4 * 260, s.y + 150 + k as i32 / 4 * 300);
            stroke(&mut a, &mut f, &[(x, y), (x + 200, y + 180)]);
        }
        shot(&a, "53-shapes");
        // Equal sides; a second finger takes it back.
        tap(&mut a, &mut f, Act::Equal);
        tap(&mut a, &mut f, Act::Form(2));
        let seven = a.doc.flat[0].2.clone();
        a.down(&mut f, 0, s.x + 200, s.y + 200);
        a.moved(&mut f, 0, s.x + 600, s.y + 300);
        assert!(a.doc.flat[0].2 != seven);
        a.command(&mut f, Cmd::Undo); // (not in the middle of it)
        a.down(&mut f, 1, s.x + 700, s.y + 400);
        assert!(a.doc.flat[0].2 == seven);
        f.t += 500; // (sooner it would be the tap with two fingers: Undo)
        a.up(&mut f, 1);
        a.up(&mut f, 0);
        f.t += 500;
        for _ in 0..7 {
            tap(&mut a, &mut f, Act::Undo);
        }
        assert!(a.doc.flat[0].2 == before);
        tap(&mut a, &mut f, Act::Undo);
        assert!(a.doc.flat[0].2 == white && !a.doc.can_undo());
    }

    fn keys(a: &mut App, f: &mut Fake, t: &str) {
        for c in t.bytes() {
            tap(a, f, Act::Key(c));
        }
    }

    fn words(a: &App) -> &str {
        a.doc.typing().map_or("(none)", |t| &t.words)
    }

    #[test]
    fn keys_that_edit_text() {
        use crate::field::{CTRL, SHIFT};
        let (mut a, mut f, _g) = start(1700, 1040);
        tap(&mut a, &mut f, Act::Tool(Tool::Text));
        let s = a.stage();
        a.down(&mut f, 0, s.x + 250, s.y + 200);
        f.t += 60;
        a.up(&mut f, 0);
        "red green\rblue".chars().for_each(|c| a.key(&mut f, c));
        assert_eq!(words(&a), "red green\nblue");
        let mut press = |keys: &[(u8, u8)]| {
            keys.iter().for_each(|k| a.edit_key(&mut f, k.0, k.1));
            shot(&a, "56-selected");
            (String::from(words(&a)), String::from(&a.making.words[a.making.words.selected()]), f.text.clone())
        };
        // Ctrl+Shift+Left twice, then Shift+Up to the line above.
        assert_eq!(press(&[(CTRL | SHIFT, 0x50)]).1, "blue");
        assert_eq!(press(&[(CTRL | SHIFT, 0x50)]).1, "green\nblue");
        assert_eq!(press(&[(CTRL, 0x4D), (0, 0x4A), (SHIFT, 0x52)]).1, "red green\n");
        assert_eq!(press(&[(CTRL, 0x1B)]), (String::from("blue"), String::new(), String::from("red green\n")));
        assert_eq!(press(&[(0, 0x4D), (CTRL, 0x19)]).0, "bluered green\n");
        assert_eq!(press(&[(CTRL, 0x1D), (CTRL, 0x1D)]).0, "red green\nblue");
        assert_eq!(press(&[(CTRL, 0x1C), (CTRL, 0x04), (0, 0x2A)]).0, "");
        // A picture on the clipboard isn't text: it becomes a layer.
        f.text.clear();
        a.edit_key(&mut f, CTRL, 0x04);
        f.clip = Some(file::Picture::new(2, 2, vec![0xFF112233; 4]));
        a.edit_key(&mut f, CTRL, 0x19);
        assert!(!a.typing() && f.clip.is_none());
        // Undoing all of it takes the text away too, and then the keys do nothing.
        a.edit_key(&mut f, CTRL, 0x1D);
        assert!(!a.typing());

        // The Open window's search box.
        a.act(&mut f, Act::Open);
        "cas x".chars().for_each(|c| a.key(&mut f, c));
        a.edit_key(&mut f, CTRL, 0x2A);
        assert_eq!(a.browse.find(), "cas ");
        a.edit_key(&mut f, CTRL, 0x04);
        shot(&a, "57-find");
        a.edit_key(&mut f, CTRL, 0x1B);
        assert_eq!((a.browse.find(), f.text.as_str()), ("", "cas "));
    }

    #[test]
    fn typing_on_the_picture() {
        let (mut a, mut f, _g) = start(1700, 1040);
        tap(&mut a, &mut f, Act::Tool(Tool::Text));
        let s = a.stage();
        let touch = |a: &mut App, f: &mut Fake, x: i32, y: i32| {
            f.t += 500;
            a.down(f, 0, x, y);
            f.t += 60;
            a.up(f, 0);
        };
        touch(&mut a, &mut f, s.x + 250, s.y + 200);
        assert!(a.typing() && a.report().contains("dirty 0"));
        keys(&mut a, &mut f, "hello\x01sam\rsee you");
        assert_eq!(words(&a), "HelloSam\nsee you");
        assert!(a.report().contains("dirty 1"));
        tap(&mut a, &mut f, Act::Face(3));
        tap(&mut a, &mut f, Act::Bold);
        tap(&mut a, &mut f, Act::Swatch(4));
        shot(&a, "55-typing");
        assert_eq!((a.doc.typing().unwrap().color, a.doc.typing().unwrap().face, a.doc.layers.len()), (0xE8453C, 3, 3));
        // Holding Backspace.
        let (x, y) = at(&a, Act::Key(8));
        a.down(&mut f, 0, x, y);
        assert!(a.wait(f.t) <= 500);
        for _ in 0..3 {
            f.t += 460;
            a.tick(&mut f);
        }
        a.up(&mut f, 0);
        assert_eq!(words(&a), "HelloSam\nsee");
        // Real keys: the keyboard goes; the letters that pick tools are text now.
        for c in ['b', '\u{2191}', '\u{2190}', '\u{2190}', '-', '\u{7f}'] {
            a.key(&mut f, c);
        }
        assert!(a.keyboard().is_none());
        assert_eq!(words(&a), "He-loSam\nseeb");
        // Centring leaves the words where they are; dragging takes them along.
        let b = a.doc.typing().unwrap().laid().bounds();
        tap(&mut a, &mut f, Act::Align(1));
        let c = a.doc.typing().unwrap().laid().bounds();
        assert!((b.0 - c.0).abs() < 2.0 && (b.2 - c.2).abs() < 2.0, "{b:?} {c:?}");
        f.t += 500;
        let z = a.view.zoom;
        stroke(&mut a, &mut f, &[(s.x + 300, s.y + 200), (s.x + 300 + (300.0 * z) as i32, s.y + 200)]);
        let c = a.doc.typing().unwrap().laid().bounds();
        assert!((c.0 - b.0 - 300.0).abs() < 4.0, "{b:?} {c:?}");
        // The size slider works on it.
        let size = a.doc.typing().unwrap().size;
        let r = a.rect_of(Act::Size).unwrap();
        stroke(&mut a, &mut f, &[(r.mid().0, r.mid().1), (r.mid().0, r.y + r.h * 2 / 5)]);
        assert!(a.doc.typing().unwrap().size > size * 1.5);
        shot(&a, "56-large");
        tap(&mut a, &mut f, Act::TextDone);
        assert!(!a.typing() && a.doc.layers.len() == 3 && a.doc.layers[2].look.name == "He-loSam");
        // Tapped again it opens again; another tool ends it, with no step for nothing.
        let undo = |a: &App| a.doc.flat[0].2.clone();
        let done = undo(&a);
        let l = a.doc.layers[2].look.text.clone().unwrap().laid().bounds();
        let (x, y) = (((l.0 + l.2) / 2.0 * a.view.zoom + a.view.x) as i32 + s.x, ((l.1 + l.3) / 2.0 * a.view.zoom + a.view.y) as i32 + s.y);
        touch(&mut a, &mut f, x, y);
        assert_eq!(words(&a), "He-loSam\nseeb");
        a.key(&mut f, '\u{1b}');
        // A tap elsewhere with nothing typed, then Undo: only that goes.
        touch(&mut a, &mut f, s.x + 150, s.y + 700);
        assert!(a.doc.layers.len() == 4);
        tap(&mut a, &mut f, Act::Undo);
        assert!(a.doc.layers.len() == 3 && undo(&a) == done);
        tap(&mut a, &mut f, Act::Undo);
        assert!(a.doc.layers.len() == 2 && !a.doc.can_undo());
        // Typing far down: the picture moves up, over the keyboard.
        a.act(&mut f, Act::Keys);
        touch(&mut a, &mut f, s.x + 300, s.y + s.h - 130);
        keys(&mut a, &mut f, "low");
        shot(&a, "57-low");
        assert!(a.view.y < 0.0);
        // Closing asks: there is something unsaved.
        a.close(&mut f);
        assert!(a.sheet_name() == "unsaved" && !a.typing());
    }

    #[test]
    fn brush_settings_and_palettes() {
        let (mut a, mut f, _g) = start(1700, 1040);
        shot(&a, "60-panel");
        // The list scrolls, and a drag picks nothing.
        let (x, y) = at(&a, Act::Brush(2));
        stroke(&mut a, &mut f, &[(x, y), (x, y - 300)]);
        assert!(a.brush == 0 && a.kit.scroll > 0);
        tap(&mut a, &mut f, Act::Brush(7));
        tap(&mut a, &mut f, Act::BrushEdit);
        shot(&a, "61-brush-sheet");
        let r = a.rect_of(Act::BrushSet(0)).unwrap();
        stroke(&mut a, &mut f, &[(r.x + 100, r.y + 20), (r.x + 16, r.y + 20)]);
        assert_eq!(a.kit.brushes[7].0[0], 0);
        assert!(f.kept.starts_with("brush 7 0 "));
        tap(&mut a, &mut f, Act::BrushReset);
        assert_eq!(a.kit.brushes[7], Brush::READY[7].1);
        tap(&mut a, &mut f, Act::Close);
        // My own colours.
        tap(&mut a, &mut f, Act::Palettes);
        shot(&a, "62-palettes");
        tap(&mut a, &mut f, Act::Palette(6));
        a.set_color(0x123456);
        tap(&mut a, &mut f, Act::KeepColor);
        a.set_color(0xABCDEF);
        tap(&mut a, &mut f, Act::KeepColor);
        let mine: Vec<u32> = a.kit.colors().to_vec();
        assert_eq!(mine.len(), 2);
        shot(&a, "63-mine");
        tap(&mut a, &mut f, Act::Swatch(1));
        assert_eq!(a.color(), mine[1]);
        // They are there after the next start.
        let kept = f.kept.clone();
        let mut b = App::new(1700, 1040);
        f.kept = kept;
        b.tick(&mut f);
        assert_eq!(b.kit.colors(), mine);
        // A low window: tools in two columns, all of them on it.
        let mut b = App::new(1000, 640);
        b.tick(&mut f);
        shot(&b, "64-low");
        for (_, t) in TOOLS {
            let r = b.rect_of(Act::Tool(t)).unwrap();
            assert!(r.y + r.h <= 640 && r.x + r.w <= RAIL);
        }
    }
}
