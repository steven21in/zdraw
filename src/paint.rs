//! Drawing the window: boxes, discs, lines, icons and text on a 0x00RRGGBB picture.

use crate::doc::Area;
use crate::look;

pub struct Canvas<'a> {
    pub px: &'a mut [u32],
    pub w: usize,
    pub h: usize,
    pub font: &'a [u8],
    /// Nothing is drawn outside this.
    pub limit: Area,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect { x, y, w, h }
    }
    pub fn has(&self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }
    pub fn grow(&self, n: i32) -> Rect {
        Rect::new(self.x - n, self.y - n, self.w + 2 * n, self.h + 2 * n)
    }
    pub fn area(&self) -> Area {
        Area::new(self.x, self.y, self.x + self.w, self.y + self.h)
    }
    pub fn mid(&self) -> (i32, i32) {
        (self.x + self.w / 2, self.y + self.h / 2)
    }
}

/// `over` on `under`, `a` 0..=255.
#[inline]
pub fn mix(under: u32, over: u32, a: u32) -> u32 {
    let m = |s: u32| (((over >> s & 0xFF) * a + (under >> s & 0xFF) * (255 - a) + 127) / 255) << s;
    m(16) | m(8) | m(0)
}

/// `v` brought into 0..`n` (it is less than twice that).
pub fn turn(v: f32, n: f32) -> f32 {
    if v >= n { v - n } else { v }
}

/// Colour from hue (0..360), saturation and brightness (0..1).
pub fn hsv(h: f32, s: f32, v: f32) -> u32 {
    let h = turn(h / 60.0, 6.0);
    let f = |n: f32| {
        let k = turn(n + h, 6.0);
        ((v - v * s * k.min(4.0 - k).clamp(0.0, 1.0)) * 255.0 + 0.5) as u32
    };
    f(5.0) << 16 | f(3.0) << 8 | f(1.0)
}

pub fn to_hsv(c: u32) -> (f32, f32, f32) {
    let (r, g, b) = ((c >> 16 & 0xFF) as f32 / 255.0, (c >> 8 & 0xFF) as f32 / 255.0, (c & 0xFF) as f32 / 255.0);
    let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
    let d = hi - lo;
    let h = if d == 0.0 {
        0.0
    } else if hi == r {
        60.0 * ((g - b) / d + if g < b { 6.0 } else { 0.0 })
    } else if hi == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    (h, if hi == 0.0 { 0.0 } else { d / hi }, hi)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Undo,
    Redo,
    Hand,
    Brush,
    Eraser,
    Pick,
    Eye,
    EyeOff,
    Panel,
    Fit,
    Close,
    Plus,
    Mask,
    Lock,
    LockOpen,
    Copy,
    Merge,
    Up,
    Down,
    Bin,
    Move,
    Select,
    Ellipse,
    Lasso,
    Wand,
    Heal,
    Stamp,
    Blur,
    Crop,
    Turn,
    Flip,
    Light,
    Curves,
    Levels,
    Back,
    Forward,
    Next,
    Clock,
    Folder,
    Drive,
    Picture,
    Search,
    Tiles,
    List,
    Shapes,
    Gradient,
    Text,
    Line,
    Arrow,
    Box,
    Round,
    Oval,
    Triangle,
    Star,
    Swap,
    AlignLeft,
    AlignMiddle,
    AlignRight,
    Keyboard,
    Rub,
    Enter,
    Shift,
    Page,
    Beam,
    Marker,
    Pen,
    TurnLeft,
    Split,
}

/// Icons on a 24 x 24 grid: lines through points, in tenths.
fn strokes(i: Icon) -> &'static [&'static [(i16, i16)]] {
    match i {
        Icon::Undo => &[&[(80, 60), (40, 100), (80, 140)], &[(40, 100), (140, 100), (172, 108), (190, 130), (190, 160), (175, 185), (145, 195), (110, 195)]],
        Icon::Redo => &[&[(160, 60), (200, 100), (160, 140)], &[(200, 100), (100, 100), (68, 108), (50, 130), (50, 160), (65, 185), (95, 195), (130, 195)]],
        Icon::Move => &[&[(120, 30), (120, 210)], &[(30, 120), (210, 120)], &[(92, 58), (120, 30), (148, 58)], &[(92, 182), (120, 210), (148, 182)], &[(58, 92), (30, 120), (58, 148)], &[(182, 92), (210, 120), (182, 148)]],
        Icon::Hand => &[&[(85, 125), (85, 62)], &[(113, 112), (113, 42)], &[(141, 112), (141, 48)], &[(85, 125), (85, 150), (58, 118), (44, 112), (36, 124), (52, 158), (80, 195), (105, 210), (145, 210), (168, 190), (170, 160), (170, 72)]],
        Icon::Select => &[&[(35, 70), (35, 40), (65, 40)], &[(95, 40), (145, 40)], &[(175, 40), (205, 40), (205, 70)], &[(205, 98), (205, 142)], &[(205, 170), (205, 200), (175, 200)], &[(145, 200), (95, 200)], &[(65, 200), (35, 200), (35, 170)], &[(35, 142), (35, 98)]],
        Icon::Ellipse => &[&[(205, 100), (209, 120), (205, 140)], &[(192, 165), (165, 192)], &[(140, 205), (120, 209), (100, 205)], &[(75, 192), (48, 165)], &[(35, 140), (31, 120), (35, 100)], &[(48, 75), (75, 48)], &[(100, 35), (120, 31), (140, 35)], &[(165, 48), (192, 75)]],
        Icon::Lasso => &[&[(75, 158), (45, 140), (30, 110), (45, 75), (85, 52), (135, 48), (185, 62), (210, 95), (200, 130), (165, 155), (120, 164), (95, 162)], &[(75, 158), (72, 142), (88, 138), (100, 150), (95, 165), (78, 166), (75, 158)], &[(82, 168), (86, 190), (70, 210)]],
        Icon::Wand => &[&[(35, 205), (140, 100)], &[(160, 80), (175, 65)], &[(130, 55), (130, 25)], &[(185, 110), (215, 110)], &[(95, 75), (78, 58)], &[(165, 145), (182, 162)], &[(182, 58), (195, 45)]],
        Icon::Heal => &[&[(45, 145), (145, 45), (168, 38), (190, 50), (202, 72), (195, 95), (95, 195), (72, 202), (50, 190), (38, 168), (45, 145)], &[(82, 108), (132, 158)], &[(108, 82), (158, 132)], &[(118, 120), (122, 120)]],
        Icon::Stamp => &[&[(95, 125), (105, 95), (90, 70), (95, 42), (120, 30), (145, 42), (150, 70), (135, 95), (145, 125)], &[(45, 165), (45, 135), (60, 125), (180, 125), (195, 135), (195, 165), (45, 165)], &[(45, 200), (195, 200)]],
        Icon::Blur => &[&[(120, 28), (75, 95), (58, 135), (66, 175), (92, 202), (120, 210), (148, 202), (174, 175), (182, 135), (165, 95), (120, 28)], &[(92, 145), (100, 168), (118, 178)]],
        Icon::Brush => &[&[(205, 35), (150, 65), (95, 125), (115, 145), (175, 90), (205, 35)], &[(80, 140), (60, 150), (52, 175), (32, 195), (65, 202), (95, 190), (102, 165), (80, 140)]],
        Icon::Eraser => &[&[(80, 200), (30, 150), (140, 40), (200, 100), (100, 200), (80, 200)], &[(80, 200), (210, 200)], &[(90, 90), (150, 150)]],
        Icon::Pick => &[&[(40, 200), (60, 150), (140, 70), (170, 100), (90, 180), (40, 200)], &[(125, 50), (190, 115)], &[(150, 72), (178, 36), (205, 62), (168, 92)]],
        Icon::Eye => &[&[(20, 120), (55, 78), (95, 56), (145, 56), (185, 78), (220, 120), (185, 162), (145, 184), (95, 184), (55, 162), (20, 120)], &[(120, 90), (141, 99), (150, 120), (141, 141), (120, 150), (99, 141), (90, 120), (99, 99), (120, 90)]],
        Icon::EyeOff => &[&[(20, 120), (55, 78), (95, 56), (145, 56), (185, 78), (220, 120), (185, 162), (145, 184), (95, 184), (55, 162), (20, 120)], &[(40, 40), (200, 200)]],
        Icon::Panel => &[&[(40, 50), (200, 50), (200, 190), (40, 190), (40, 50)], &[(145, 50), (145, 190)]],
        Icon::Fit => &[&[(40, 85), (40, 40), (85, 40)], &[(155, 40), (200, 40), (200, 85)], &[(200, 155), (200, 200), (155, 200)], &[(85, 200), (40, 200), (40, 155)]],
        Icon::Close => &[&[(60, 60), (180, 180)], &[(180, 60), (60, 180)]],
        Icon::Plus => &[&[(120, 45), (120, 195)], &[(45, 120), (195, 120)]],
        Icon::Mask => &[&[(30, 50), (210, 50), (210, 190), (30, 190), (30, 50)], &[(120, 78), (150, 90), (162, 120), (150, 150), (120, 162), (90, 150), (78, 120), (90, 90), (120, 78)]],
        Icon::Lock => &[&[(55, 110), (185, 110), (185, 205), (55, 205), (55, 110)], &[(80, 110), (80, 75), (95, 48), (120, 38), (145, 48), (160, 75), (160, 110)]],
        Icon::LockOpen => &[&[(55, 110), (185, 110), (185, 205), (55, 205), (55, 110)], &[(80, 110), (80, 65), (95, 38), (120, 28), (145, 38), (160, 65)]],
        Icon::Copy => &[&[(85, 85), (205, 85), (205, 205), (85, 205), (85, 85)], &[(55, 155), (35, 155), (35, 35), (155, 35), (155, 55)]],
        Icon::Merge => &[&[(120, 30), (120, 145)], &[(80, 105), (120, 145), (160, 105)], &[(35, 150), (35, 200), (205, 200), (205, 150)]],
        Icon::Up => &[&[(120, 200), (120, 45)], &[(65, 100), (120, 45), (175, 100)]],
        Icon::Down => &[&[(120, 40), (120, 195)], &[(65, 140), (120, 195), (175, 140)]],
        Icon::Crop => &[&[(70, 25), (70, 170), (215, 170)], &[(25, 70), (170, 70), (170, 215)]],
        Icon::Turn => &[&[(35, 105), (145, 105), (145, 210), (35, 210), (35, 105)], &[(95, 50), (160, 50), (195, 72), (205, 115)], &[(178, 92), (205, 118), (225, 86)]],
        Icon::Flip => &[&[(120, 25), (120, 215)], &[(90, 60), (90, 185), (25, 185), (90, 60)], &[(150, 60), (150, 185), (215, 185), (150, 60)]],
        Icon::Light => &[&[(120, 80), (148, 92), (160, 120), (148, 148), (120, 160), (92, 148), (80, 120), (92, 92), (120, 80)], &[(120, 25), (120, 45)], &[(120, 195), (120, 215)], &[(25, 120), (45, 120)], &[(195, 120), (215, 120)], &[(53, 53), (67, 67)], &[(173, 173), (187, 187)], &[(53, 187), (67, 173)], &[(173, 67), (187, 53)]],
        Icon::Curves => &[&[(40, 35), (40, 200), (205, 200)], &[(40, 200), (85, 185), (110, 150), (135, 95), (160, 55), (205, 40)]],
        Icon::Levels => &[&[(30, 200), (210, 200)], &[(60, 200), (60, 140)], &[(90, 200), (90, 95)], &[(120, 200), (120, 45)], &[(150, 200), (150, 80)], &[(180, 200), (180, 150)]],
        Icon::Back => &[&[(200, 120), (45, 120)], &[(100, 65), (45, 120), (100, 175)]],
        Icon::Forward => &[&[(40, 120), (195, 120)], &[(140, 65), (195, 120), (140, 175)]],
        Icon::Next => &[&[(90, 50), (160, 120), (90, 190)]],
        Icon::Clock => &[&[(120, 30), (165, 40), (200, 75), (210, 120), (200, 165), (165, 200), (120, 210), (75, 200), (40, 165), (30, 120), (40, 75), (75, 40), (120, 30)], &[(120, 70), (120, 125), (160, 145)]],
        Icon::Folder => &[&[(30, 190), (30, 55), (95, 55), (118, 80), (210, 80), (210, 190), (30, 190)]],
        Icon::Drive => &[&[(35, 135), (60, 50), (180, 50), (205, 135), (205, 190), (35, 190), (35, 135), (205, 135)], &[(165, 163), (172, 163)]],
        Icon::Picture => &[&[(30, 50), (210, 50), (210, 190), (30, 190), (30, 50)], &[(35, 170), (90, 110), (130, 150), (155, 125), (205, 172)], &[(155, 85), (165, 85)]],
        Icon::Search => &[&[(105, 40), (150, 58), (170, 105), (150, 150), (105, 170), (58, 150), (40, 105), (58, 58), (105, 40)], &[(152, 152), (205, 205)]],
        Icon::Tiles => &[&[(40, 40), (105, 40), (105, 105), (40, 105), (40, 40)], &[(135, 40), (200, 40), (200, 105), (135, 105), (135, 40)], &[(40, 135), (105, 135), (105, 200), (40, 200), (40, 135)], &[(135, 135), (200, 135), (200, 200), (135, 200), (135, 135)]],
        Icon::List => &[&[(85, 60), (210, 60)], &[(85, 120), (210, 120)], &[(85, 180), (210, 180)], &[(35, 60), (45, 60)], &[(35, 120), (45, 120)], &[(35, 180), (45, 180)]],
        Icon::Shapes => &[&[(35, 95), (145, 95), (145, 205), (35, 205), (35, 95)], &[(95, 70), (112, 45), (140, 34), (170, 38), (195, 58), (206, 90), (198, 122), (175, 143)]],
        Icon::Gradient => &[&[(35, 45), (205, 45), (205, 195), (35, 195), (35, 45)], &[(65, 45), (65, 195)], &[(80, 45), (80, 195)], &[(103, 45), (103, 195)], &[(140, 45), (140, 195)]],
        Icon::Text => &[&[(45, 75), (45, 42), (195, 42), (195, 75)], &[(120, 42), (120, 200)], &[(92, 200), (148, 200)]],
        Icon::Line => &[&[(45, 195), (195, 45)]],
        Icon::Arrow => &[&[(45, 195), (195, 45)], &[(115, 45), (195, 45), (195, 125)]],
        Icon::Box => &[&[(35, 55), (205, 55), (205, 185), (35, 185), (35, 55)]],
        Icon::Round => &[&[(75, 55), (165, 55), (193, 67), (205, 95), (205, 145), (193, 173), (165, 185), (75, 185), (47, 173), (35, 145), (35, 95), (47, 67), (75, 55)]],
        Icon::Oval => &[&[(120, 55), (165, 62), (197, 88), (208, 120), (197, 152), (165, 178), (120, 185), (75, 178), (43, 152), (32, 120), (43, 88), (75, 62), (120, 55)]],
        Icon::Triangle => &[&[(120, 40), (210, 195), (30, 195), (120, 40)]],
        Icon::Star => &[&[(120, 28), (143, 92), (210, 94), (157, 135), (176, 200), (120, 162), (64, 200), (83, 135), (30, 94), (97, 92), (120, 28)]],
        Icon::Swap => &[&[(40, 90), (195, 90)], &[(155, 50), (195, 90)], &[(200, 150), (45, 150)], &[(85, 190), (45, 150)]],
        Icon::AlignLeft => &[&[(40, 55), (200, 55)], &[(40, 98), (140, 98)], &[(40, 142), (200, 142)], &[(40, 185), (140, 185)]],
        Icon::AlignMiddle => &[&[(40, 55), (200, 55)], &[(70, 98), (170, 98)], &[(40, 142), (200, 142)], &[(70, 185), (170, 185)]],
        Icon::AlignRight => &[&[(40, 55), (200, 55)], &[(100, 98), (200, 98)], &[(40, 142), (200, 142)], &[(100, 185), (200, 185)]],
        Icon::Keyboard => &[&[(25, 65), (215, 65), (215, 180), (25, 180), (25, 65)], &[(60, 98), (64, 98)], &[(98, 98), (102, 98)], &[(138, 98), (142, 98)], &[(176, 98), (180, 98)], &[(75, 145), (165, 145)]],
        Icon::Rub => &[&[(85, 60), (210, 60), (210, 180), (85, 180), (30, 120), (85, 60)], &[(115, 92), (170, 148)], &[(170, 92), (115, 148)]],
        Icon::Enter => &[&[(200, 60), (200, 130), (45, 130)], &[(90, 85), (45, 130), (90, 175)]],
        Icon::Shift => &[&[(120, 35), (205, 125), (155, 125), (155, 195), (85, 195), (85, 125), (35, 125), (120, 35)]],
        Icon::Page => &[&[(50, 30), (145, 30), (190, 75), (190, 210), (50, 210), (50, 30)], &[(145, 30), (145, 75), (190, 75)], &[(80, 115), (160, 115)], &[(80, 145), (160, 145)], &[(80, 175), (130, 175)]],
        Icon::Beam => &[&[(85, 35), (110, 40), (120, 55), (130, 40), (155, 35)], &[(120, 55), (120, 185)], &[(85, 205), (110, 200), (120, 185), (130, 200), (155, 205)]],
        Icon::Marker => &[&[(80, 130), (160, 40), (200, 75), (120, 165), (80, 130)], &[(80, 130), (65, 165), (90, 180), (120, 165)], &[(65, 165), (45, 185), (70, 190), (90, 180)], &[(110, 210), (205, 210)]],
        Icon::Pen => &[&[(35, 205), (50, 150), (165, 35), (205, 75), (90, 190), (35, 205)], &[(140, 60), (180, 100)], &[(50, 150), (90, 190)]],
        Icon::TurnLeft => &[&[(95, 105), (205, 105), (205, 210), (95, 210), (95, 105)], &[(145, 50), (80, 50), (45, 72), (35, 115)], &[(62, 92), (35, 118), (15, 86)]],
        Icon::Split => &[&[(100, 80), (100, 35), (205, 35), (205, 160), (160, 160)], &[(35, 80), (140, 80), (140, 205), (35, 205), (35, 80)], &[(88, 110), (88, 175)], &[(62, 148), (88, 175), (114, 148)]],
        Icon::Bin => &[&[(35, 65), (205, 65)], &[(90, 65), (90, 35), (150, 35), (150, 65)], &[(55, 65), (65, 205), (175, 205), (185, 65)], &[(100, 100), (100, 170)], &[(140, 100), (140, 170)]],
    }
}

/// Fonts: line heights 16, 24 and 32, regular or semibold.
const HEIGHTS: [i32; 3] = [16, 24, 32];

struct Glyph<'a> {
    adv: i32,
    off: i32,
    w: usize,
    alpha: &'a [u8],
}

/// Letter `c` in the desktop font's file (tools/mkfont.py says how it is laid out).
fn glyph(font: &[u8], c: char, size: i32, bold: bool) -> Option<Glyph<'_>> {
    let want = (c as u32).checked_sub(32).filter(|&n| n < 95).unwrap_or('?' as u32 - 32);
    let mut at = 4;
    for h in HEIGHTS {
        for b in [false, true] {
            at += 1;
            for k in 0..95 {
                let head = font.get(at..at + 3)?;
                let w = head[2] as usize;
                let len = w * h as usize;
                if h == size && b == bold && k == want {
                    return Some(Glyph { adv: head[0] as i32, off: head[1] as i8 as i32, w, alpha: font.get(at + 3..at + 3 + len)? });
                }
                at += 3 + len;
            }
        }
    }
    None
}

impl Canvas<'_> {
    fn clip(&self, a: Area) -> Area {
        a.and(self.limit).and(Area::new(0, 0, self.w as i32, self.h as i32))
    }

    /// A flat box, in the colours of the look (as `round`, `text` and `icon`).
    pub fn fill(&mut self, r: Rect, c: u32) {
        self.fill_own(r, look::paper(c));
    }

    /// A flat box in exactly this colour.
    pub fn fill_own(&mut self, r: Rect, c: u32) {
        let a = self.clip(r.area());
        for y in a.y0..a.y1 {
            if a.x0 < a.x1 {
                self.px[y as usize * self.w + a.x0 as usize..y as usize * self.w + a.x1 as usize].fill(c);
            }
        }
    }

    #[inline]
    fn blend(&mut self, x: i32, y: i32, c: u32, a: u32) {
        let p = &mut self.px[y as usize * self.w + x as usize];
        *p = if a >= 255 { c } else { mix(*p, c, a) };
    }

    /// Fill where `f` (distance to the shape's edge, inside is negative) says.
    fn shape(&mut self, r: Rect, c: u32, alpha: u32, f: impl Fn(f32, f32) -> f32) {
        let a = self.clip(r.area());
        for y in a.y0..a.y1 {
            for x in a.x0..a.x1 {
                let k = (0.5 - f(x as f32 + 0.5, y as f32 + 0.5)).clamp(0.0, 1.0);
                if k > 0.0 {
                    self.blend(x, y, c, (k * alpha as f32 + 0.5) as u32);
                }
            }
        }
    }

    /// Colour `c` as strongly as `f` says (0..=1) at each pixel.
    pub fn shade(&mut self, r: Rect, c: u32, f: impl Fn(f32, f32) -> f32) {
        let a = self.clip(r.area());
        for y in a.y0..a.y1 {
            for x in a.x0..a.x1 {
                let k = (f(x as f32 + 0.5, y as f32 + 0.5) * 255.0 + 0.5) as u32;
                if k > 0 {
                    self.blend(x, y, c, k.min(255));
                }
            }
        }
    }

    /// A box with round corners.
    pub fn round(&mut self, r: Rect, rad: i32, c: u32) {
        self.round_alpha(r, rad, look::paper(c), 255);
    }

    /// `round` in exactly this colour (one of the picture's).
    pub fn round_own(&mut self, r: Rect, rad: i32, c: u32) {
        if look::is_light() && c & 0xF0F0F0 == 0xF0F0F0 {
            // White on white: a grey edge.
            self.round_alpha(r.grow(1), rad + 1, 0xC4C9D5, 255);
        }
        self.round_alpha(r, rad, c, 255);
    }

    /// What is drawn at (x, y), or as near to it as may be drawn on.
    fn under(&self, x: i32, y: i32) -> u32 {
        let a = self.clip(self.limit);
        let (x, y) = (x.min(a.x1 - 1).max(a.x0), y.min(a.y1 - 1).max(a.y0));
        self.px.get(y as usize * self.w + x as usize).copied().unwrap_or(0)
    }

    pub fn round_alpha(&mut self, r: Rect, rad: i32, c: u32, alpha: u32) {
        let rad = rad.min(r.w / 2).min(r.h / 2).max(0);
        let (cx, cy) = (r.x as f32 + r.w as f32 / 2.0, r.y as f32 + r.h as f32 / 2.0);
        let (hw, hh, q) = (r.w as f32 / 2.0 - rad as f32, r.h as f32 / 2.0 - rad as f32, rad as f32);
        if alpha == 255 {
            self.fill_own(Rect::new(r.x, r.y + rad, r.w, r.h - 2 * rad), c);
        } else {
            self.shape(Rect::new(r.x, r.y + rad, r.w, r.h - 2 * rad), c, alpha, |_, _| -1.0);
        }
        let f = |x: f32, y: f32| {
            let (dx, dy) = ((libm::fabsf(x - cx) - hw).max(0.0), (libm::fabsf(y - cy) - hh).max(0.0));
            libm::sqrtf(dx * dx + dy * dy) - q
        };
        self.shape(Rect::new(r.x, r.y, r.w, rad), c, alpha, f);
        self.shape(Rect::new(r.x, r.y + r.h - rad, r.w, rad), c, alpha, f);
    }

    pub fn disc(&mut self, x: f32, y: f32, r: f32, c: u32) {
        if c == 0xFFFFFF && look::is_light() {
            // A white knob on white: a grey edge.
            self.ring(x, y, r + 0.5, 1.5, 0xB4BAC8);
        }
        let b = Rect::new((x - r) as i32 - 2, (y - r) as i32 - 2, (2.0 * r) as i32 + 5, (2.0 * r) as i32 + 5);
        self.shape(b, c, 255, |px, py| libm::hypotf(px - x, py - y) - r);
    }

    pub fn ring(&mut self, x: f32, y: f32, r: f32, width: f32, c: u32) {
        let o = r + width;
        let b = Rect::new((x - o) as i32 - 2, (y - o) as i32 - 2, (2.0 * o) as i32 + 5, (2.0 * o) as i32 + 5);
        self.shape(b, c, 255, |px, py| libm::fabsf(libm::hypotf(px - x, py - y) - r) - width / 2.0);
    }

    /// A round-ended line.
    pub fn line(&mut self, a: (f32, f32), b: (f32, f32), width: f32, c: u32) {
        let q = width / 2.0 + 1.5;
        let (x0, y0) = (a.0.min(b.0) - q, a.1.min(b.1) - q);
        let (x1, y1) = (a.0.max(b.0) + q, a.1.max(b.1) + q);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len2 = (dx * dx + dy * dy).max(1e-6);
        self.shape(Rect::new(x0 as i32, y0 as i32, (x1 - x0) as i32 + 2, (y1 - y0) as i32 + 2), c, 255, |x, y| {
            let t = (((x - a.0) * dx + (y - a.1) * dy) / len2).clamp(0.0, 1.0);
            libm::hypotf(x - a.0 - dx * t, y - a.1 - dy * t) - width / 2.0
        });
    }

    /// An icon `s` pixels wide centred on (x, y).
    pub fn icon(&mut self, i: Icon, x: i32, y: i32, s: i32, c: u32) {
        let c = look::pen(c, self.under(x, y));
        let k = s as f32 / 240.0;
        let p = |q: (i16, i16)| (x as f32 + (q.0 as f32 - 120.0) * k, y as f32 + (q.1 as f32 - 120.0) * k);
        for l in strokes(i) {
            for w in l.windows(2) {
                self.line(p(w[0]), p(w[1]), 2.2, c);
            }
        }
    }

    pub fn text_width(&self, t: &str, size: i32, bold: bool) -> i32 {
        t.chars().filter_map(|c| glyph(self.font, c, size, bold)).map(|g| g.adv).sum()
    }

    /// Text with its line's top left at (x, y). Returns where it ends.
    pub fn text(&mut self, mut x: i32, y: i32, t: &str, size: i32, bold: bool, c: u32) -> i32 {
        let font = self.font;
        let lim = self.clip(self.limit);
        let c = look::pen(c, self.under(x, y + size / 2));
        for ch in t.chars() {
            let Some(g) = glyph(font, ch, size, bold) else { continue };
            for r in 0..size {
                let py = y + r;
                if py < lim.y0 || py >= lim.y1 {
                    continue;
                }
                for q in 0..g.w {
                    let px = x + g.off + q as i32;
                    let a = g.alpha[r as usize * g.w + q] as u32;
                    if a > 0 && px >= lim.x0 && px < lim.x1 {
                        self.blend(px, py, c, a);
                    }
                }
            }
            x += g.adv;
        }
        x
    }

    /// Text in the middle of `r`.
    pub fn label(&mut self, r: Rect, t: &str, size: i32, bold: bool, c: u32) {
        let w = self.text_width(t, size, bold);
        self.text(r.x + (r.w - w) / 2, r.y + (r.h - size) / 2, t, size, bold, c);
    }

    /// `t` cut with "..." so it isn't wider than `w`.
    pub fn text_fit(&mut self, x: i32, y: i32, t: &str, size: i32, bold: bool, c: u32, w: i32) -> i32 {
        if self.text_width(t, size, bold) <= w {
            return self.text(x, y, t, size, bold, c);
        }
        let mut n = t.chars().count();
        let dots = self.text_width("...", size, bold);
        let mut s: alloc::string::String;
        loop {
            n = n.saturating_sub(1);
            s = t.chars().take(n).collect();
            if n == 0 || self.text_width(&s, size, bold) + dots <= w {
                break;
            }
        }
        s.push_str("...");
        self.text(x, y, &s, size, bold, c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_there_and_back() {
        for c in [0xFF0000, 0x00FF00, 0x0000FF, 0xE8664A, 0x123456, 0xFFFFFF, 0, 0x808080] {
            let (h, s, v) = to_hsv(c);
            let d = hsv(h, s, v);
            for k in [0, 8, 16] {
                assert!(((c >> k & 0xFF) as i32 - (d >> k & 0xFF) as i32).abs() <= 1, "{c:06x} {d:06x}");
            }
        }
    }
}
