//! Photoshop files (.psd, and the larger .psb): their layers with names, blend modes,
//! opacity, masks and groups (opened up), and curves and levels, written from Adobe's
//! published description of the format. Saved the same way, with a joined picture for
//! programs that read only that.
//!
//! What Draw can do and Photoshop files can't say (its light settings, its text) goes
//! into a plug-in resource beside the layers, with a checksum of the layer it belongs
//! to: changed elsewhere, the layer's pixels count.

use crate::adjust::{Adjust, Curve, Kind, Levels, POINTS};
use crate::blend::Mode;
use crate::doc::{Area, Doc, Look, MAX_LAYERS, loose};
use crate::file::{Picture, crc32, size_ok};
use crate::icc::{self, Space};
use crate::text::Text;
use alloc::boxed::Box;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

/// Our own resource (4000 to 4999 are for plug-ins), and how it starts.
const OURS: u16 = 4777;
const OURS_HEAD: &str = "Zarus Draw 1";
/// How it ends, whatever the system was called when the file was saved.
const OURS_KIND: &str = " Draw 1";
const PROFILE: u16 = 1039;
const THUMB: u16 = 1036;
const ACTIVE: u16 = 1024;
const VERSION: u16 = 1057;
/// Largest side of a .psd.
const SIDE: usize = 30_000;

pub fn is_psd(d: &[u8]) -> bool {
    d.starts_with(b"8BPS")
}

/// Photoshop's name for each mode. The first with a mode is what is written; the ones
/// Draw doesn't have come out as the nearest it has.
const MODES: [(&[u8; 4], Mode, bool); 27] = [
    (b"norm", Mode::Normal, true),
    (b"mul ", Mode::Multiply, true),
    (b"scrn", Mode::Screen, true),
    (b"over", Mode::Overlay, true),
    (b"sLit", Mode::SoftLight, true),
    (b"hLit", Mode::HardLight, true),
    (b"dark", Mode::Darken, true),
    (b"lite", Mode::Lighten, true),
    (b"diff", Mode::Difference, true),
    (b"div ", Mode::Dodge, true),
    (b"idiv", Mode::Burn, true),
    (b"hue ", Mode::Hue, true),
    (b"sat ", Mode::Saturation, true),
    (b"colr", Mode::Colour, true),
    (b"lum ", Mode::Luminosity, true),
    (b"pass", Mode::Normal, true),
    (b"diss", Mode::Normal, false),
    (b"lbrn", Mode::Burn, false),
    (b"dkCl", Mode::Darken, false),
    (b"lddg", Mode::Screen, false),
    (b"lgCl", Mode::Lighten, false),
    (b"vLit", Mode::HardLight, false),
    (b"lLit", Mode::HardLight, false),
    (b"pLit", Mode::HardLight, false),
    (b"hMix", Mode::HardLight, false),
    (b"smud", Mode::Difference, false),
    (b"fsub", Mode::Difference, false),
];

// ---- reading ----

/// Numbers one after another, the larger half first.
#[derive(Clone)]
struct Reader<'a> {
    d: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn new(d: &'a [u8]) -> Reader<'a> {
        Reader { d, at: 0 }
    }
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let b = self.d.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(b)
    }
    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }
    fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|b| u16::from_be_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Option<u32> {
        self.take(4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }
    /// A length: twice as long where the large kind of file (`big`) has it so.
    fn len(&mut self, big: bool) -> Option<usize> {
        let high = if big { self.u32()? as usize } else { 0 };
        Some(high.checked_mul(1 << 32)? + self.u32()? as usize)
    }
    /// A part with its length in front.
    fn part(&mut self, big: bool) -> Option<Reader<'a>> {
        let n = self.len(big)?;
        self.take(n).map(Reader::new)
    }
    fn area(&mut self) -> Option<Area> {
        let mut v = [0i32; 4];
        for v in &mut v {
            *v = (self.u32()? as i32).clamp(-1_000_000, 1_000_000);
        }
        Some(Area::new(v[1], v[0], v[3], v[2]))
    }
    fn rest(&self) -> &'a [u8] {
        &self.d[self.at..]
    }
}

struct Head {
    big: bool,
    channels: usize,
    w: usize,
    h: usize,
    /// Bytes a colour: 1 or 2.
    deep: usize,
    colors: Colors,
}

/// How the channels make a colour.
enum Colors {
    Grey,
    Rgb,
    /// Red, green and blue of 256 colours.
    List(Vec<u8>),
    Cmyk,
    Lab,
}

impl Colors {
    fn count(&self) -> usize {
        match self {
            Colors::Grey | Colors::List(_) => 1,
            Colors::Rgb | Colors::Lab => 3,
            Colors::Cmyk => 4,
        }
    }
}

struct File<'a> {
    head: Head,
    /// The picture's resources: number and contents.
    extra: Vec<(u16, &'a [u8])>,
    layers: Reader<'a>,
    joined: Reader<'a>,
}

fn open(d: &[u8]) -> Result<File<'_>, String> {
    let bad = || String::from("This Photoshop file is damaged.");
    let mut r = Reader::new(d);
    r.take(4).ok_or_else(bad)?;
    let mut next = || r.u16().ok_or_else(bad);
    let version = next()?;
    (next()?, next()?, next()?);
    let channels = next()? as usize;
    let (h, w) = (r.u32().ok_or_else(bad)? as usize, r.u32().ok_or_else(bad)? as usize);
    let (depth, mode) = (r.u16().ok_or_else(bad)?, r.u16().ok_or_else(bad)?);
    if !matches!(version, 1 | 2) || !(1..=56).contains(&channels) {
        return Err(bad());
    }
    size_ok(w, h)?;
    let list = r.part(false).ok_or_else(bad)?.d;
    let colors = match mode {
        1 | 8 => Colors::Grey,
        2 if list.len() >= 768 => Colors::List((0..256).flat_map(|i| [list[i], list[256 + i], list[512 + i]]).collect()),
        3 => Colors::Rgb,
        4 => Colors::Cmyk,
        9 => Colors::Lab,
        _ => return Err(String::from("This Photoshop file has a kind of colours Draw can't read.")),
    };
    if !matches!(depth, 8 | 16) {
        return Err(format!("This Photoshop file has {depth} bits a colour. Draw reads those with 8 or 16."));
    }
    let mut extra = Vec::new();
    let mut x = r.part(false).ok_or_else(bad)?;
    while let Some(b"8BIM" | b"MeSa" | b"AgHg" | b"PHUT" | b"DCSR") = x.take(4) {
        let Some(id) = x.u16() else { break };
        let Some(name) = x.u8() else { break };
        // (Its name takes an even number of bytes, with the one for its length.)
        if x.take(name as usize | 1).is_none() {
            break;
        }
        let Some(data) = x.part(false) else { break };
        x.take(data.d.len() & 1);
        extra.push((id, data.d));
    }
    let layers = r.part(version == 2).ok_or_else(bad)?;
    if colors.count() > channels {
        return Err(bad());
    }
    Ok(File { head: Head { big: version == 2, channels, w, h, deep: depth as usize / 8, colors }, extra, layers, joined: Reader::new(r.rest()) })
}

/// Undo PackBits: `out` is filled with one row.
fn unpack(d: &[u8], out: &mut [u8]) -> Option<()> {
    let (mut i, mut o) = (0, 0);
    while o < out.len() {
        let n = *d.get(i)? as i8;
        i += 1;
        if n >= 0 {
            let n = (n as usize + 1).min(out.len() - o);
            out[o..o + n].copy_from_slice(d.get(i..i + n)?);
            (i, o) = (i + n, o + n);
        } else if n != -128 {
            let n = (1 - n as isize) as usize;
            let n = n.min(out.len() - o);
            out[o..o + n].fill(*d.get(i)?);
            (i, o) = (i + 1, o + n);
        }
    }
    Some(())
}

/// `rows` rows of `row` bytes, packed as `how` says.
fn plane(how: u16, d: &[u8], row: usize, rows: usize, deep: usize, big: bool) -> Option<Vec<u8>> {
    let size = row * rows;
    match how {
        0 => d.get(..size).map(<[u8]>::to_vec),
        1 => {
            let mut lens = Reader::new(d);
            let mut data = Reader::new(d.get(rows * if big { 4 } else { 2 }..)?);
            let mut out = vec![0u8; size];
            for y in 0..rows {
                let n = if big { lens.u32()? as usize } else { lens.u16()? as usize };
                unpack(data.take(n)?, &mut out[y * row..(y + 1) * row])?;
            }
            Some(out)
        }
        2 | 3 => {
            let mut out = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(d, size).ok().filter(|o| o.len() == size)?;
            if how == 3 && row > 0 {
                // Each number is how far it is from the one before it.
                for r in out.chunks_exact_mut(row) {
                    if deep == 2 {
                        for i in (2..row).step_by(2) {
                            let v = u16::from_be_bytes([r[i - 2], r[i - 1]]).wrapping_add(u16::from_be_bytes([r[i], r[i + 1]]));
                            r[i..i + 2].copy_from_slice(&v.to_be_bytes());
                        }
                    } else {
                        for i in 1..row {
                            r[i] = r[i].wrapping_add(r[i - 1]);
                        }
                    }
                }
            }
            Some(out)
        }
        _ => None,
    }
}

impl Head {
    /// Colour channels (and alpha) as a picture. A channel that isn't there: 0.
    fn picture(&self, w: usize, h: usize, planes: &[Option<Vec<u8>>], alpha: Option<&[u8]>, space: Option<&Space>) -> Picture {
        let n = w * h;
        let p = |k: usize| planes.get(k).and_then(|p| p.as_deref()).unwrap_or(&[]);
        let (c0, c1, c2, c3) = (p(0), p(1), p(2), p(3));
        if self.deep == 1 {
            let at = |c: &[u8], i: usize| c.get(i).copied().unwrap_or(0);
            let mut px: Vec<u32> = (0..n)
                .map(|i| {
                    let [r, g, b] = match &self.colors {
                        Colors::Grey => [at(c0, i); 3],
                        Colors::Rgb => [at(c0, i), at(c1, i), at(c2, i)],
                        Colors::List(l) => [0, 1, 2].map(|k| l[at(c0, i) as usize * 3 + k]),
                        // (Full is no ink there.)
                        Colors::Cmyk => [at(c0, i), at(c1, i), at(c2, i)].map(|v| ((v as u32 * at(c3, i) as u32 + 127) / 255) as u8),
                        Colors::Lab => icc::from_lab([at(c0, i) as f32 / 2.55, at(c1, i) as f32 - 128.0, at(c2, i) as f32 - 128.0]).map(|v| (v * 255.0 + 0.5) as u8),
                    };
                    (alpha.map_or(255, |a| at(a, i)) as u32) << 24 | (r as u32) << 16 | (g as u32) << 8 | b as u32
                })
                .collect();
            if let Some(s) = space {
                s.convert(&mut px);
            }
            return Picture::new(w, h, px);
        }
        let at = |c: &[u8], i: usize| c.get(i * 2..i * 2 + 2).map_or(0, |b| u16::from_be_bytes([b[0], b[1]]));
        let mut c: Vec<[u16; 4]> = (0..n)
            .map(|i| {
                let [r, g, b] = match &self.colors {
                    Colors::Grey | Colors::List(_) => [at(c0, i); 3],
                    Colors::Rgb => [at(c0, i), at(c1, i), at(c2, i)],
                    Colors::Cmyk => [at(c0, i), at(c1, i), at(c2, i)].map(|v| ((v as u64 * at(c3, i) as u64 + 32767) / 65535) as u16),
                    Colors::Lab => icc::from_lab([at(c0, i) as f32 / 655.35, at(c1, i) as f32 / 257.0 - 128.0, at(c2, i) as f32 / 257.0 - 128.0]).map(|v| (v * 65535.0 + 0.5) as u16),
                };
                [r, g, b, alpha.map_or(65535, |a| at(a, i))]
            })
            .collect();
        if let Some(s) = space {
            s.convert_fine(&mut c);
        }
        Picture::fine(w, h, c)
    }
}

/// How much of a layer shows, per pixel; `outside` everywhere else.
struct Mask {
    a: Area,
    px: Vec<u8>,
    outside: u8,
}

impl Mask {
    fn at(&self, x: i32, y: i32) -> u8 {
        let a = &self.a;
        if x < a.x0 || y < a.y0 || x >= a.x1 || y >= a.y1 {
            return self.outside;
        }
        self.px[(y - a.y0) as usize * (a.x1 - a.x0) as usize + (x - a.x0) as usize]
    }
}

struct Record<'a> {
    area: Area,
    /// Their numbers (-1: alpha, -2: mask), how they are packed, and the bytes.
    parts: Vec<(i16, u16, &'a [u8])>,
    mode: [u8; 4],
    opacity: u8,
    clipped: bool,
    hidden: bool,
    name: String,
    /// Where its mask is, what is outside, and how strong it is.
    mask: Option<(Area, u8, u8)>,
    /// Photoshop blurs the mask's edge when it shows it.
    soft: bool,
    /// 0: a layer, 1 and 2: a group's top, 3: its end.
    group: u32,
    blocks: Vec<([u8; 4], &'a [u8])>,
    /// A checksum of what the layer holds.
    sum: u32,
}

impl Record<'_> {
    fn block(&self, k: &[u8; 4]) -> Option<&[u8]> {
        self.blocks.iter().find(|b| b.0 == *k).map(|b| b.1)
    }

    fn has(&self, k: &[&[u8; 4]]) -> bool {
        self.blocks.iter().any(|b| k.contains(&&b.0))
    }
}

/// Blocks with a name; `step`: their length is a multiple of it.
fn blocks<'a>(r: &mut Reader<'a>, big: bool, step: usize) -> Vec<([u8; 4], &'a [u8])> {
    let mut out = Vec::new();
    while let Some(b"8BIM" | b"8B64") = r.take(4) {
        let Some(k) = r.take(4) else { break };
        let long = big && [b"LMsk", b"Lr16", b"Lr32", b"Layr", b"Mt16", b"Mt32", b"Mtrn", b"Alph", b"FMsk", b"lnk2", b"FEid", b"FXid", b"PxSD"].iter().any(|n| *n == k);
        let Some(d) = r.part(long) else { break };
        r.take(d.d.len().next_multiple_of(step) - d.d.len());
        out.push(([k[0], k[1], k[2], k[3]], d.d));
    }
    out
}

/// The layers, from the bottom up, and whether the joined picture has an alpha channel.
fn records<'a>(f: &File<'a>) -> Option<(Vec<Record<'a>>, bool)> {
    let big = f.head.big;
    let mut section = f.layers.clone();
    if section.d.is_empty() {
        return Some((Vec::new(), false));
    }
    let mut info = section.part(big)?;
    if info.d.is_empty() {
        // Those of files with 16 bits a colour are in a block of their own.
        section.part(false)?;
        let more = blocks(&mut section, big, 4);
        match more.iter().find(|b| b.0 == *b"Lr16") {
            Some(b) => info = Reader::new(b.1),
            None => return Some((Vec::new(), more.iter().any(|b| b.0 == *b"Mt16" || b.0 == *b"Mtrn"))),
        }
    }
    let count = info.u16()? as i16;
    let mut out = Vec::new();
    let mut sizes = Vec::new();
    for _ in 0..count.unsigned_abs() {
        let area = info.area()?;
        let n = info.u16()?;
        if n > 60 {
            return None;
        }
        for _ in 0..n {
            sizes.push((out.len(), info.u16()? as i16, info.len(big)?));
        }
        info.take(4)?;
        let mode = info.take(4)?;
        let (opacity, clip, flags, _) = (info.u8()?, info.u8()?, info.u8()?, info.u8()?);
        let mut x = info.part(false)?;
        let mut m = x.part(false)?;
        // (Bit 1: it is switched off.)
        let mut soft = false;
        let mask = match m.d.len() {
            0 => None,
            _ => {
                let (a, outside, flags) = (m.area()?, m.u8()?, m.u8()?);
                let mut dense = 255;
                if flags & 16 != 0 {
                    // (A second mask of the same size may stand between.)
                    let mut p = m.clone();
                    if m.d.len() >= 36 {
                        p.take(18);
                    }
                    let which = p.u8().unwrap_or(0);
                    if which & 1 != 0 {
                        dense = p.u8().unwrap_or(255);
                    }
                    soft = which & 2 != 0 && p.take(8).is_some_and(|b| b[..2] != [0, 0]);
                }
                (flags & 2 == 0).then_some((a, outside, dense))
            }
        };
        x.part(false)?;
        let n = x.u8()? as usize;
        let short = x.take(n)?;
        x.take((n + 1).next_multiple_of(4) - n - 1);
        let blocks = blocks(&mut x, big, 2);
        let mut rec = Record {
            area,
            parts: Vec::new(),
            mode: [mode[0], mode[1], mode[2], mode[3]],
            opacity,
            clipped: clip != 0,
            hidden: flags & 2 != 0,
            name: short.iter().map(|&b| if b < 128 { b as char } else { '?' }).collect(),
            mask,
            soft,
            group: 0,
            blocks,
            sum: 0,
        };
        if let Some(b) = rec.block(b"luni") {
            let mut u = Reader::new(b);
            let n = u.u32()? as usize;
            let t: Vec<u16> = u.rest().chunks_exact(2).take(n).map(|b| u16::from_be_bytes([b[0], b[1]])).take_while(|&c| c != 0).collect();
            rec.name = String::from_utf16_lossy(&t);
        }
        if let Some(b) = rec.block(b"lsct").or(rec.block(b"lsdk")) {
            rec.group = Reader::new(b).u32()?;
        }
        if let Some(v) = rec.block(b"iOpa").and_then(|b| b.first()).copied() {
            rec.opacity = (rec.opacity as u32 * v as u32 / 255) as u8;
        }
        out.push(rec);
    }
    for (l, id, n) in sizes {
        let mut p = Reader::new(info.take(n)?);
        let how = p.u16().unwrap_or(0);
        out[l].sum = out[l].sum.rotate_left(5) ^ crc32(p.d);
        out[l].parts.push((id, how, p.rest()));
    }
    for r in &mut out {
        for k in [b"curv", b"levl"] {
            r.sum ^= r.block(k).map_or(0, crc32);
        }
    }
    Some((out, count < 0))
}

fn levels_points(l: &Levels) -> Curve {
    if *l == (Levels { black: 0, mid: 100, white: 255, low: 0, high: 255 }) {
        return Vec::from([(0, 0), (255, 255)]);
    }
    let t = crate::adjust::levels_table(l);
    let mut p: Vec<u8> = (0..=8).map(|i| l.black + ((l.white - l.black) as u32 * i / 8) as u8).chain([0, 255]).collect();
    p.sort_unstable();
    p.dedup();
    p.into_iter().map(|x| (x, t[x as usize])).collect()
}

/// A curve as Photoshop draws it through its points (a natural cubic spline). Draw's
/// never swings past its points; this may.
fn spline(p: &[(u8, u8)]) -> [u8; 256] {
    let n = p.len();
    let at = |i: usize| (p[i].0 as f32, p[i].1 as f32);
    // How bent it is at each point: none at the ends.
    let (mut c, mut d) = (vec![0f32; n], vec![0f32; n]);
    for i in 1..n.saturating_sub(1) {
        let ((x0, y0), (x1, y1), (x2, y2)) = (at(i - 1), at(i), at(i + 1));
        let (a, b) = (x1 - x0, x2 - x1);
        let k = 2.0 * (a + b) - a * c[i - 1];
        c[i] = b / k;
        d[i] = (6.0 * ((y2 - y1) / b - (y1 - y0) / a) - a * d[i - 1]) / k;
    }
    for i in (1..n.saturating_sub(1)).rev() {
        d[i] -= c[i] * d[i + 1];
    }
    core::array::from_fn(|x| {
        let x = x as f32;
        let v = if x <= at(0).0 {
            at(0).1
        } else if x >= at(n - 1).0 {
            at(n - 1).1
        } else {
            let i = (1..n).find(|&i| x <= at(i).0).unwrap_or(n - 1) - 1;
            let ((x0, y0), (x1, y1)) = (at(i), at(i + 1));
            let h = x1 - x0;
            let (a, b) = ((x1 - x) / h, (x - x0) / h);
            a * y0 + b * y1 + ((a * a * a - a) * d[i] + (b * b * b - b) * d[i + 1]) * h * h / 6.0
        };
        (v + 0.5).clamp(0.0, 255.0) as u8
    })
}

/// Add points to `p`, `most` in all, until the curve `draw` makes of them is `want`.
fn fit(want: &[u8; 256], mut p: Curve, most: usize, draw: impl Fn(&[(u8, u8)]) -> [u8; 256]) -> Curve {
    while p.len() < most {
        let t = draw(&p);
        let off = |x: usize| if p.iter().any(|p| p.0 as usize == x) { 0 } else { t[x].abs_diff(want[x]) };
        let Some(x) = (0..256).max_by_key(|&x| off(x)).filter(|&x| off(x) > 1) else { break };
        let i = p.partition_point(|p| (p.0 as usize) < x);
        p.insert(i, (x as u8, want[x]));
    }
    p
}

/// An adjustment Draw has too.
fn adjustment(r: &Record) -> Option<Kind> {
    if let Some(b) = r.block(b"levl") {
        let mut b = Reader::new(b);
        b.u16()?;
        let mut sets = [Levels { black: 0, mid: 100, white: 255, low: 0, high: 255 }; 4];
        for s in &mut sets {
            let v = [b.u16()?, b.u16()?, b.u16()?, b.u16()?, b.u16()?];
            let (black, white) = ((v[0].min(253)) as u8, v[1].min(255) as u8);
            *s = Levels { black, white: white.max(black + 2), low: v[2].min(255) as u8, high: v[3].min(255) as u8, mid: v[4].clamp(crate::adjust::MID.0, crate::adjust::MID.1) };
        }
        let plain = sets[1..].iter().all(|s| *s == Levels { black: 0, mid: 100, white: 255, low: 0, high: 255 });
        return Some(if plain { Kind::Levels(sets[0]) } else { Kind::Curves([0, 1, 2, 3].map(|i| levels_points(&sets[i]))) });
    }
    if let Some(b) = r.block(b"curv") {
        let mut b = Reader::new(b);
        let (map, version, which) = (b.u8()?, b.u16()?, b.u32()?);
        let mut c = [(); 4].map(|_| Curve::from([(0, 0), (255, 255)]));
        let ids: Vec<usize> = if version == 1 { (0..32).filter(|i| which >> i & 1 != 0).collect() } else { (0..which.min(32) as usize).collect() };
        for k in ids {
            let mut p: Curve = if map != 0 {
                let t = b.take(256)?;
                (0..POINTS).map(|i| (i * 255 / (POINTS - 1)) as u8).map(|x| (x, t[x as usize])).collect()
            } else {
                let mut p = Vec::new();
                for _ in 0..b.u16()?.min(32) {
                    let (y, x) = (b.u16()?.min(255) as u8, b.u16()?.min(255) as u8);
                    p.push((x, y));
                }
                p
            };
            p.sort_unstable();
            p.dedup_by_key(|p| p.0);
            if p.len() > 2 && map == 0 {
                let t = spline(&p);
                if p.len() > POINTS {
                    p = Vec::from([(0, t[0]), (255, t[255])]);
                }
                p = fit(&t, p, POINTS, crate::adjust::curve);
            }
            if k < 4 && p.len() >= 2 {
                c[k] = p;
            }
        }
        return Some(Kind::Curves(c));
    }
    r.block(b"nvrt").map(|_| Kind::Curves([0, 1, 2, 3].map(|i| Vec::from(if i == 0 { [(0, 255), (255, 0)] } else { [(0, 0), (255, 255)] }))))
}

/// The colour of a layer that is one colour all over ("Rd  ", "Grn " and "Bl  " in its
/// description, each a decimal number).
fn solid(d: &[u8]) -> Option<u32> {
    let v = |k: &[u8; 8]| {
        let at = d.windows(8).position(|w| w == k)? + 8;
        let b = d.get(at..at + 8)?;
        Some((f64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]) + 0.5).clamp(0.0, 255.0) as u32)
    };
    Some(0xFF00_0000 | v(b"Rd  doub")? << 16 | v(b"Grn doub")? << 8 | v(b"Bl  doub")?)
}

/// Adjustments Draw has nothing like.
const CHANGES: [&[u8; 4]; 14] = [b"brit", b"hue2", b"hue ", b"blnc", b"blwh", b"phfl", b"mixr", b"clrL", b"post", b"thrs", b"grdm", b"selc", b"vibA", b"expA"];
const DIFFERS: &str = "It looks different here than there.";
const EFFECTS: [&[u8; 4]; 3] = [b"lfx2", b"lrFX", b"lmfx"];

pub struct Opened {
    pub doc: Doc,
    /// What is not as it was in the file, for people; empty: nothing.
    pub left: String,
    /// Only the joined picture could be read.
    pub joined: bool,
}

pub fn read(d: &[u8]) -> Result<Opened, String> {
    let f = open(d)?;
    let res = |id: u16| f.extra.iter().find(|e| e.0 == id).map(|e| e.1);
    // (The numbers of inks can't be turned into colours without the printer's table.)
    let space = res(PROFILE).filter(|_| matches!(f.head.colors, Colors::Rgb | Colors::Grey)).and_then(Space::from_icc);
    let (recs, alpha) = records(&f).unwrap_or_default();
    let real = recs.iter().filter(|r| r.group == 0).count();
    // (Photoshop can leave the joined picture out, and says so.)
    let whole = res(VERSION).is_none_or(|v| v.get(4) != Some(&0));
    let why = if real == 0 {
        String::new()
    } else if real > MAX_LAYERS {
        format!("It has {real} layers, more than Draw can hold: opened as one picture.")
    } else {
        match layered(&f, &recs, space.as_ref(), res(OURS), res(ACTIVE)) {
            Ok(mut o) => {
                if whole && joined(&f, alpha, space.as_ref()).is_some_and(|j| apart(&o.doc, &j, 7) > 2.0) {
                    o.left = if o.left.is_empty() { String::from(DIFFERS) } else { format!("{} {DIFFERS}", o.left) };
                }
                return Ok(o);
            }
            Err(e) => e,
        }
    };
    if real > 0 && !whole {
        return Err(why.replace(": opened as one picture", ", and the file has no joined picture"));
    }
    let p = joined(&f, alpha, space.as_ref()).ok_or("This Photoshop file is damaged.")?;
    Ok(Opened { doc: Doc::from_picture(&p), left: why, joined: true })
}

/// How far the picture is from the file's own joined one on average (0..=255), both on
/// white, looking at every `step`th row.
fn apart(doc: &Doc, j: &Picture, step: usize) -> f32 {
    let (mut row, mut sum, mut n) = (Vec::new(), 0u64, 0u64);
    let white = |c: u32, a: u32| (c * a + 255 * (255 - a)) / 255;
    for y in (0..doc.h).step_by(step) {
        row.clear();
        doc.row_for_file(y, true, &mut row);
        for (a, b) in row.chunks_exact(4).zip(&j.px[y * doc.w..]) {
            sum += [16, 8, 0].iter().zip(a).map(|(sh, &v)| white(v as u32, a[3] as u32).abs_diff(white(b >> sh & 0xFF, b >> 24)) as u64).sum::<u64>();
        }
        n += doc.w as u64 * 3;
    }
    sum as f32 / n as f32
}

/// The picture all layers make together, as the file has it.
fn joined(f: &File, alpha: bool, space: Option<&Space>) -> Option<Picture> {
    let h = &f.head;
    let mut r = f.joined.clone();
    let how = r.u16()?;
    let n = h.colors.count();
    let alpha = alpha && h.channels > n;
    let row = h.w * h.deep;
    let all = plane(how, r.rest(), row, h.h * (n + alpha as usize), h.deep, h.big).or_else(|| {
        // The lengths of all channels' rows come first, so it takes all of them.
        (how == 1).then(|| {
            let counts = h.h * h.channels;
            let size = if h.big { 4 } else { 2 };
            let mut lens = Reader::new(r.rest());
            let mut data = Reader::new(r.rest().get(counts * size..)?);
            let mut out = vec![0u8; row * h.h * (n + alpha as usize)];
            for o in out.chunks_exact_mut(row) {
                let n = if h.big { lens.u32()? as usize } else { lens.u16()? as usize };
                unpack(data.take(n)?, o)?;
            }
            Some(out)
        })?
    })?;
    let mut planes: Vec<Option<Vec<u8>>> = all.chunks_exact(row * h.h).map(|c| Some(c.to_vec())).collect();
    drop(all);
    let a = if alpha { planes.pop()? } else { None };
    if let Some(a) = &a {
        // Its colours are on white: take that off again.
        for p in planes.iter_mut().flatten() {
            if h.deep == 1 {
                p.iter_mut().zip(a).for_each(|(v, &a)| {
                    let a = a as i32;
                    *v = if a == 0 { 0 } else { ((*v as i32 - (255 - a)) * 255 / a).clamp(0, 255) as u8 };
                });
            } else {
                p.chunks_exact_mut(2).zip(a.chunks_exact(2)).for_each(|(v, a)| {
                    let (c, a) = (u16::from_be_bytes([v[0], v[1]]) as i64, u16::from_be_bytes([a[0], a[1]]) as i64);
                    let c = if a == 0 { 0 } else { ((c - (65535 - a)) * 65535 / a).clamp(0, 65535) as u16 };
                    v.copy_from_slice(&c.to_be_bytes());
                });
            }
        }
    }
    Some(h.picture(h.w, h.h, &planes, a.as_deref(), space))
}

fn layered(f: &File, recs: &[Record], space: Option<&Space>, ours: Option<&[u8]>, active: Option<&[u8]>) -> Result<Opened, String> {
    let h = &f.head;
    let damaged = || String::from("Its layers can't be read: opened as one picture.");
    // What Draw kept beside the layers: the layer's place, its checksum, a kind and text.
    let notes: Vec<(usize, u32, &str, &str)> = ours
        .and_then(|b| core::str::from_utf8(b).ok()?.split_once('\n'))
        .filter(|t| t.0.ends_with(OURS_KIND))
        .map(|(_, t)| {
            t.lines()
                .filter_map(|l| {
                    let mut p = l.splitn(4, ' ');
                    Some((p.next()?.parse().ok()?, p.next()?.parse().ok()?, p.next()?, p.next()?))
                })
                .collect()
        })
        .unwrap_or_default();
    let channel = |r: &Record, id: i16, a: Area| -> Option<Vec<u8>> {
        let (_, how, d) = r.parts.iter().find(|p| p.0 == id)?;
        plane(*how, d, (a.x1 - a.x0) as usize * h.deep, (a.y1 - a.y0) as usize, h.deep, h.big)
    };
    let sane = |a: Area| a.empty() || size_ok((a.x1 - a.x0) as usize, (a.y1 - a.y0) as usize).is_ok();
    let mask_of = |r: &Record| -> Result<Option<Rc<Mask>>, String> {
        let Some((a, outside, dense)) = r.mask else { return Ok(None) };
        let faded = |v: u8| 255 - ((255 - v) as u32 * dense as u32 / 255) as u8;
        let outside = faded(outside);
        if a.empty() {
            return Ok((outside != 255).then(|| Rc::new(Mask { a: Area::new(0, 0, 0, 0), px: Vec::new(), outside })));
        }
        let mut px = if sane(a) { channel(r, -2, a) } else { None }.ok_or_else(damaged)?;
        if h.deep == 2 {
            px = px.chunks_exact(2).map(|b| b[0]).collect();
        }
        if dense != 255 {
            px.iter_mut().for_each(|v| *v = faded(*v));
        }
        Ok(Some(Rc::new(Mask { a, px, outside })))
    };
    // From the top down, groups give what they hold their settings.
    #[derive(Clone)]
    struct Group {
        opacity: f32,
        hidden: bool,
        masks: Vec<Rc<Mask>>,
    }
    let mut groups = vec![Group { opacity: 1.0, hidden: false, masks: Vec::new() }];
    let mut found: Vec<(usize, Group)> = Vec::new();
    let (mut n_groups, mut n_change, mut n_fill, mut n_fx, mut n_mode, mut n_pixels, mut n_soft) = (0, 0, 0, 0, 0, 0, 0);
    for (i, r) in recs.iter().enumerate().rev() {
        let g = &groups[groups.len() - 1];
        match r.group {
            3 => {
                if groups.len() > 1 {
                    groups.pop();
                }
                continue;
            }
            0 => found.push((i, g.clone())),
            _ => {
                let mut g = Group { opacity: g.opacity * r.opacity as f32 / 255.0, hidden: g.hidden || r.hidden, masks: g.masks.clone() };
                g.masks.extend(mask_of(r)?);
                groups.push(g);
                n_groups += 1;
            }
        }
        n_fx += r.has(&EFFECTS) as u32;
        n_soft += r.soft as u32;
        let own = notes.iter().any(|n| n.0 == i && n.1 == r.sum);
        n_pixels += (!own && r.has(&[b"TySh", b"SoLd", b"SoLE", b"PlLd", b"vmsk", b"vsms"])) as u32;
        n_mode += MODES.iter().find(|m| *m.0 == r.mode).is_none_or(|m| !m.2) as u32;
    }
    found.reverse();
    let frame = Area::new(0, 0, h.w as i32, h.h as i32);
    let hold = found.iter().map(|(i, _)| recs[*i].area).filter(|a| !a.empty()).fold(frame, Area::or);
    let mut doc = Doc::for_layers(h.w, h.h, if sane(hold) { hold } else { frame });
    let hold = doc.hold();
    // The layer that clipped ones above it show through.
    let mut base: Option<(usize, bool, Rc<Mask>)> = None;
    let wanted = active.and_then(|b| Reader::new(b).u16()).map(|v| v as usize);
    let mut chosen = None;
    for (n, (i, g)) in found.iter().enumerate() {
        let r = &recs[*i];
        let note = notes.iter().find(|n| n.0 == *i && n.1 == r.sum);
        let kept = note.filter(|n| n.2 == "adjust").and_then(|n| Kind::from_text(n.3));
        let words = note.filter(|n| n.2 == "text").and_then(|n| Text::from_file(&n.3));
        let adjust = kept.or_else(|| adjustment(r));
        if adjust.is_none() && r.has(&CHANGES) {
            n_change += 1;
            continue;
        }
        if r.area.empty() && r.has(&[b"GdFl", b"PtFl"]) {
            n_fill += 1;
            continue;
        }
        if doc.full() {
            return Err(String::from("Its layers hold more than Draw can: opened as one picture."));
        }
        let a = r.area;
        let p = if adjust.is_some() {
            Picture::new(0, 0, Vec::new())
        } else if a.empty() {
            match r.block(b"SoCo").and_then(solid) {
                Some(c) => Picture::new(h.w, h.h, vec![c; h.w * h.h]),
                None => Picture::new(0, 0, Vec::new()),
            }
        } else {
            if !sane(a) {
                return Err(damaged());
            }
            let planes: Vec<Option<Vec<u8>>> = (0..h.colors.count()).map(|k| channel(r, k as i16, a)).collect();
            if planes.iter().any(Option::is_none) {
                return Err(damaged());
            }
            let alpha = match r.parts.iter().any(|p| p.0 == -1) {
                true => Some(channel(r, -1, a).ok_or_else(damaged)?),
                false => None,
            };
            h.picture((a.x1 - a.x0) as usize, (a.y1 - a.y0) as usize, &planes, alpha.as_deref(), space)
        };
        let clip = if r.clipped { base.clone() } else { None };
        let look = Look {
            name: String::from(if r.name.trim().is_empty() { "Layer" } else { r.name.trim() }),
            mode: MODES.iter().find(|m| *m.0 == r.mode).map_or(Mode::Normal, |m| m.1),
            opacity: (r.opacity as f32 * g.opacity + 0.5) as u8,
            locked: r.block(b"lspf").and_then(|b| Reader::new(b).u32()).is_some_and(|v| v & 0x8000_0002 != 0),
            adjust: adjust.map(|k| Box::new(Adjust::new(k))),
            text: words.map(Box::new),
        };
        let shown = !r.hidden && !g.hidden && clip.as_ref().is_none_or(|c| c.1);
        let (x, y) = if a.empty() { (0, 0) } else { (a.x0, a.y0) };
        let changes = look.adjust.is_some();
        doc.load_layer(look, shown, &p, x, y);
        drop(p);
        let mut masks = g.masks.clone();
        masks.extend(mask_of(r)?);
        masks.extend(clip.map(|c| c.2));
        if !masks.is_empty() {
            doc.load_mask(|x, y| masks.iter().fold(255, |v, m| (v * m.at(x, y) as u32 + 127) / 255) as u8);
        }
        if !r.clipped {
            // Only worked out if the next one needs it.
            base = (recs.get(i + 1).is_some_and(|r| r.clipped && r.group == 0) && !changes).then(|| {
                let u = doc.used(doc.layers.len() - 1).and(hold);
                let l = doc.layers.len() - 1;
                let u = if u.empty() { Area::new(0, 0, 0, 0) } else { u };
                // (A setting of the layer: only its mask limits them.)
                if r.block(b"tsly").is_some_and(|b| b.first() == Some(&0)) {
                    let px = (hold.y0..hold.y1).flat_map(|y| (hold.x0..hold.x1).map(move |x| (x, y))).map(|(x, y)| doc.mask_at(l, x, y)).collect();
                    return (n, shown, Rc::new(Mask { a: hold, px, outside: 0 }));
                }
                let px = (u.y0..u.y1).flat_map(|y| (u.x0..u.x1).map(move |x| (x, y))).map(|(x, y)| ((doc.layer_at(l, x, y) >> 24) * doc.mask_at(l, x, y) as u32 / 255) as u8).collect();
                (n, shown, Rc::new(Mask { a: u, px, outside: 0 }))
            });
        }
        if wanted == Some(*i) {
            chosen = Some(doc.layers.len() - 1);
        }
    }
    let mut left = Vec::new();
    let mut say = |n: u32, one: &str, more: &str| {
        if n > 0 {
            left.push(if n == 1 { format!("1 {one}") } else { format!("{n} {more}") });
        }
    };
    say(n_change, "adjustment left out", "adjustments left out");
    say(n_fill, "fill layer left out", "fill layers left out");
    say(n_fx, "layer effect left out", "layer effects left out");
    say(n_mode, "blend mode replaced", "blend modes replaced");
    say(n_pixels, "text or shape is pixels now", "texts and shapes are pixels now");
    say(n_soft, "soft mask edge is hard now", "soft mask edges are hard now");
    say(n_groups, "group opened up", "groups opened up");
    let last = doc.layers.len().saturating_sub(1);
    let left = if left.is_empty() { String::new() } else { format!("Not all as in the Photoshop file: {}.", left.join(", ")) };
    Ok(Opened { doc: doc.loaded(chosen.unwrap_or(last)), left, joined: false })
}

/// Only the finished picture.
pub fn joined_picture(d: &[u8]) -> Result<Picture, String> {
    let f = open(d)?;
    let space = f.extra.iter().find(|e| e.0 == PROFILE).filter(|_| matches!(f.head.colors, Colors::Rgb | Colors::Grey)).and_then(|e| Space::from_icc(e.1));
    joined(&f, records(&f).is_some_and(|r| r.1), space.as_ref()).ok_or_else(|| String::from("This Photoshop file is damaged."))
}

/// The small picture most files have near their start.
pub fn small(d: &[u8]) -> Option<Picture> {
    // (Only the start of the file may be here.)
    let mut r = Reader::new(d);
    r.take(26)?;
    r.part(false)?;
    let end = r.u32()? as usize + r.at;
    while r.at < end {
        if r.take(4)? != b"8BIM" {
            return None;
        }
        let id = r.u16()?;
        let n = r.u8()? as usize;
        r.take(n | 1)?;
        let n = r.u32()? as usize;
        let data = r.take(n)?;
        r.take(n & 1)?;
        if id == THUMB {
            return crate::file::read(data.get(28..)?).ok();
        }
    }
    None
}

// ---- writing ----

/// PackBits.
fn pack(row: &[u8], out: &mut Vec<u8>) {
    let mut i = 0;
    while i < row.len() {
        let same = row[i..].iter().take(128).take_while(|&&b| b == row[i]).count();
        if same >= 3 || same == row.len() - i {
            out.extend_from_slice(&[(1 - same as i32) as i8 as u8, row[i]]);
            i += same;
            continue;
        }
        // As they are, up to where three alike start.
        let mut n = same;
        while i + n < row.len() && n < 128 && !(i + n + 2 < row.len() && row[i + n] == row[i + n + 1] && row[i + n] == row[i + n + 2]) {
            n += 1;
        }
        out.push(n as u8 - 1);
        out.extend_from_slice(&row[i..i + n]);
        i += n;
    }
}

struct Writer(Vec<u8>);

impl Writer {
    fn u16(&mut self, v: u16) {
        self.0.extend_from_slice(&v.to_be_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_be_bytes());
    }
    fn add(&mut self, b: &[u8]) {
        self.0.extend_from_slice(b);
    }
    fn area(&mut self, a: Area) {
        [a.y0, a.x0, a.y1, a.x1].iter().for_each(|&v| self.u32(v as u32));
    }
    /// What `f` writes, with its length in front, filled up to a multiple of `step`.
    fn part(&mut self, step: usize, f: impl FnOnce(&mut Writer)) {
        let at = self.0.len();
        self.u32(0);
        f(self);
        let n = self.0.len() - at - 4;
        self.0.resize(at + 4 + n.next_multiple_of(step), 0);
        let n = (self.0.len() - at - 4) as u32;
        self.0[at..at + 4].copy_from_slice(&n.to_be_bytes());
    }
    fn block(&mut self, k: &[u8; 4], f: impl FnOnce(&mut Writer)) {
        self.add(b"8BIM");
        self.add(k);
        self.part(4, f);
    }
    fn resource(&mut self, id: u16, f: impl FnOnce(&mut Writer)) {
        self.add(b"8BIM");
        self.u16(id);
        self.u16(0);
        let at = self.0.len();
        self.part(1, f);
        self.0.resize(at + (self.0.len() - at).next_multiple_of(2), 0);
    }
}

/// One channel as it goes into the file, row by row.
struct Channel {
    /// The packed rows' lengths (8 bits a colour), or the rows as differences (16).
    lens: Vec<u8>,
    data: Vec<u8>,
    deep: usize,
}

impl Channel {
    fn new(deep: usize) -> Channel {
        Channel { lens: Vec::new(), data: Vec::new(), deep }
    }

    fn row(&mut self, r: &[u8]) {
        if self.deep == 1 {
            let at = self.data.len();
            pack(r, &mut self.data);
            self.lens.extend_from_slice(&((self.data.len() - at) as u16).to_be_bytes());
            return;
        }
        let mut last = 0u16;
        for b in r.chunks_exact(2) {
            let v = u16::from_be_bytes([b[0], b[1]]);
            self.data.extend_from_slice(&v.wrapping_sub(last).to_be_bytes());
            last = v;
        }
    }

    /// With how it is packed in front.
    fn done(self) -> Vec<u8> {
        let mut o = Vec::new();
        if self.deep == 1 {
            o.extend_from_slice(&[0, 1]);
            o.extend_from_slice(&self.lens);
            o.extend_from_slice(&self.data);
        } else {
            o.extend_from_slice(&[0, 3]);
            o.extend_from_slice(&miniz_oxide::deflate::compress_to_vec_zlib(&self.data, 3));
        }
        o
    }
}

/// An adjustment as Photoshop has it. Its light settings become curves (the strength of
/// colours isn't in them).
fn write_adjust(w: &mut Writer, a: &Adjust) {
    if let Kind::Levels(l) = &a.kind {
        return w.block(b"levl", |w| {
            w.u16(2);
            for i in 0..29 {
                let l = if i == 0 { *l } else { Levels { black: 0, mid: 100, white: 255, low: 0, high: 255 } };
                [l.black as u16, l.white as u16, l.low as u16, l.high as u16, l.mid].iter().for_each(|&v| w.u16(v));
            }
        });
    }
    let c: [Curve; 4] = match &a.kind {
        Kind::Curves(c) => c.clone().map(|c| fit(&crate::adjust::curve(&c), c, 19, spline)),
        _ => {
            let t = a.tables();
            let points = |t: &[u8; 256]| fit(t, Vec::from([(0, t[0]), (255, t[255])]), 19, spline);
            [Vec::from([(0, 0), (255, 255)]), points(&t[0]), points(&t[1]), points(&t[2])]
        }
    };
    w.block(b"curv", |w| {
        let all = |w: &mut Writer, c: &Curve| {
            w.u16(c.len() as u16);
            for &(x, y) in c {
                w.u16(y as u16);
                w.u16(x as u16);
            }
        };
        w.add(&[0]);
        w.u16(1);
        w.u32(0b1111);
        c.iter().for_each(|c| all(w, c));
        w.add(b"Crv ");
        w.u16(4);
        w.u32(4);
        for (i, c) in c.iter().enumerate() {
            w.u16(i as u16);
            all(w, c);
        }
    });
}

pub fn write(doc: &Doc) -> Result<Vec<u8>, String> {
    if doc.w.max(doc.h) > SIDE {
        return Err(String::from("A Photoshop file can be at most 30,000 pixels wide or high."));
    }
    let (deep, alpha) = (if doc.is_fine() { 2 } else { 1 }, doc.has_alpha());
    let (info, notes) = write_layers(doc, deep, alpha);
    let mut w = Writer(Vec::with_capacity(info.len() + doc.w * doc.h * 2));
    w.add(b"8BPS\0\x01\0\0\0\0\0\0");
    w.u16(3 + alpha as u16);
    w.u32(doc.h as u32);
    w.u32(doc.w as u32);
    w.u16(deep as u16 * 8);
    w.u16(3);
    w.u32(0);
    w.part(1, |w| {
        if let Some((sw, sh, jpeg)) = thumbnail(doc) {
            w.resource(THUMB, |w| {
                let row = (sw * 3).next_multiple_of(4);
                [1, sw, sh, row, row * sh, jpeg.len()].iter().for_each(|&v| w.u32(v as u32));
                w.u16(24);
                w.u16(1);
                w.add(&jpeg);
            });
        }
        // 72 pixels an inch.
        w.resource(1005, |w| w.add(&[0, 72, 0, 0, 0, 1, 0, 1, 0, 72, 0, 0, 0, 1, 0, 1]));
        w.resource(PROFILE, |w| w.add(&icc::srgb()));
        w.resource(ACTIVE, |w| w.u16(doc.active as u16));
        if !notes.is_empty() {
            w.resource(OURS, |w| w.add(format!("{OURS_HEAD}\n{notes}").as_bytes()));
        }
    });
    w.part(1, |w| {
        if deep == 1 {
            w.part(4, |w| w.add(&info));
            w.u32(0);
        } else {
            w.u32(0);
            w.u32(0);
            w.block(b"Lr16", |w| w.add(&info));
        }
    });
    drop(info);
    // The joined picture: all of red, all of green...
    let n = 3 + alpha as usize;
    let mut rows: Vec<Vec<u8>> = vec![Vec::new(); n];
    let mut out: Vec<Channel> = (0..n).map(|_| Channel::new(1)).collect();
    let mut plain: Vec<Vec<u8>> = vec![Vec::new(); n];
    let mut row = Vec::new();
    for y in 0..doc.h {
        row.clear();
        if deep == 1 { doc.row_for_file(y, alpha, &mut row) } else { doc.row_fine(y, alpha, &mut row) }
        rows.iter_mut().for_each(Vec::clear);
        for p in row.chunks_exact(n * deep) {
            for (k, r) in rows.iter_mut().enumerate() {
                let c = &p[k * deep..(k + 1) * deep];
                if !alpha || k == 3 {
                    r.extend_from_slice(c);
                } else if deep == 1 {
                    // (On white, as Photoshop has it.)
                    let a = p[3] as u32;
                    r.push(((c[0] as u32 * a + 255 * (255 - a) + 127) / 255) as u8);
                } else {
                    let (c, a) = (u16::from_be_bytes([c[0], c[1]]) as u64, u16::from_be_bytes([p[6], p[7]]) as u64);
                    r.extend_from_slice(&(((c * a + 65535 * (65535 - a) + 32767) / 65535) as u16).to_be_bytes());
                }
            }
        }
        for (k, r) in rows.iter().enumerate() {
            if deep == 1 { out[k].row(r) } else { plain[k].extend_from_slice(r) }
        }
    }
    w.u16((deep == 1) as u16);
    out.iter().for_each(|c| w.add(&c.lens));
    out.into_iter().for_each(|c| w.add(&c.data));
    plain.into_iter().for_each(|c| w.add(&c));
    Ok(w.0)
}

/// All layers, and what Draw keeps beside them.
fn write_layers(doc: &Doc, deep: usize, alpha: bool) -> (Vec<u8>, String) {
    let mut w = Writer(Vec::new());
    let mut data: Vec<Vec<u8>> = Vec::new();
    let mut notes = String::new();
    // (Below 0: the joined picture has an alpha channel.)
    w.u16(if alpha { -(doc.layers.len() as i16) } else { doc.layers.len() as i16 } as u16);
    for (l, layer) in doc.layers.iter().enumerate() {
        let look = &layer.look;
        let a = Some(doc.used(l)).filter(|a| !a.empty()).unwrap_or(Area::new(0, 0, 0, 0));
        let mut c: Vec<(i16, Channel)> = [-1, 0, 1, 2].map(|id| (id, Channel::new(deep))).into();
        let mut rows = [const { Vec::new() }; 4];
        for y in a.y0..a.y1 {
            rows.iter_mut().for_each(Vec::clear);
            for x in a.x0..a.x1 {
                if deep == 1 {
                    let [r, g, b, a] = loose(doc.layer_at(l, x, y));
                    [a, r, g, b].into_iter().zip(&mut rows).for_each(|(v, o)| o.push(v));
                } else {
                    let [r, g, b, a] = doc.layer_fine_at(l, x, y);
                    [a, r, g, b].into_iter().zip(&mut rows).for_each(|(v, o)| o.extend_from_slice(&v.to_be_bytes()));
                }
            }
            c.iter_mut().zip(&rows).for_each(|(c, r)| c.1.row(r));
        }
        let m = doc.hold();
        if layer.mask.is_some() {
            let mut p = Channel::new(deep);
            let mut row = Vec::new();
            for y in m.y0..m.y1 {
                row.clear();
                for x in m.x0..m.x1 {
                    row.resize(row.len() + deep, doc.mask_at(l, x, y));
                }
                p.row(&row);
            }
            c.push((-2, p));
        }
        w.area(a);
        w.u16(c.len() as u16);
        let mut sum = 0u32;
        for (id, c) in c {
            let c = if id != -2 && a.empty() { vec![0, 0] } else { c.done() };
            w.u16(id as u16);
            w.u32(c.len() as u32);
            sum = sum.rotate_left(5) ^ crc32(&c);
            data.push(c);
        }
        w.add(b"8BIM");
        w.add(MODES.iter().find(|m| m.1 == look.mode).map_or(b"norm", |m| m.0));
        // (Bit 3: bit 4 means something. That one: its pixels are not what shows.)
        w.add(&[look.opacity, 0, if layer.visible { 8 } else { 10 } | if look.adjust.is_some() { 16 } else { 0 }, 0]);
        w.part(1, |w| {
            w.part(1, |w| {
                if layer.mask.is_some() {
                    w.area(m);
                    w.add(&[255, 0, 0, 0]);
                }
            });
            w.u32(0);
            let short: Vec<u8> = look.name.chars().take(31).map(|c| if (' '..='~').contains(&c) { c as u8 } else { b'?' }).collect();
            w.add(&[short.len() as u8]);
            w.add(&short);
            w.0.extend((short.len() + 1..(short.len() + 1).next_multiple_of(4)).map(|_| 0));
            w.block(b"luni", |w| {
                let t: Vec<u16> = look.name.encode_utf16().collect();
                w.u32(t.len() as u32);
                t.iter().for_each(|&c| w.u16(c));
            });
            if look.locked {
                w.block(b"lspf", |w| w.u32(0x8000_0000));
            }
            if let Some(a) = &look.adjust {
                let at = w.0.len();
                write_adjust(w, a);
                sum ^= crc32(&w.0[at + 12..]);
                notes.push_str(&format!("{l} {sum} adjust {}\n", a.kind.to_text()));
            }
        });
        if let Some(t) = &look.text {
            notes.push_str(&format!("{l} {sum} text {}\n", t.to_file()));
        }
    }
    data.iter().for_each(|d| w.add(d));
    (w.0, notes)
}

/// At most 160 pixels, as a JPEG.
fn thumbnail(doc: &Doc) -> Option<(usize, usize, Vec<u8>)> {
    let (sw, sh, src) = doc.flat.last()?;
    let k = (160.0 / *sw.max(sh) as f32).min(1.0);
    let (tw, th) = (((*sw as f32 * k) as usize).max(1), ((*sh as f32 * k) as usize).max(1));
    let solid: Vec<u32> = src.iter().map(|p| p | 0xFF00_0000).collect();
    let px: Vec<u8> = crate::view::shrink(&solid, *sw, *sh, tw, th).iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]).collect();
    let mut out = Vec::new();
    jpeg_encoder::Encoder::new(&mut out, 85).encode(&px, tw as u16, th as u16, jpeg_encoder::ColorType::Rgb).ok()?;
    Some((tw, th, out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brush::{Tip, dab_all};
    use crate::raster::Shape;

    fn sample(fine: bool) -> Doc {
        let c = |i: u32| i.wrapping_mul(2654435761);
        let p = if fine { Picture::fine(700, 400, (0..280_000).map(|i| [i as u16, (c(i) >> 16) as u16, 30_000 + (i / 700 * 20) as u16, 65535]).collect()) } else { Picture::new(700, 400, (0..280_000).map(|i| 0xFF00_0000 | (i / 40) << 16 | (c(i) >> 28) << 8 | i % 256).collect()) };
        let mut d = Doc::from_picture(&p);
        let tip = Tip::new(50.0, 0.0);
        d.stroke_begin(0x3060C0, 180, false);
        dab_all(&mut d, &[(300.0, 100.0), (600.0, 300.0)], 50.0, &tip);
        d.stroke_end();
        d.set_look(Look { name: String::from("Himmel ü \u{1F600}"), mode: Mode::Overlay, opacity: 77, ..Look::plain("") });
        d.add_mask();
        d.stroke_begin(0, 200, false);
        dab_all(&mut d, &[(100.0, 200.0), (690.0, 200.0)], 50.0, &tip);
        d.stroke_end();
        for k in [Kind::Levels(Levels { black: 9, mid: 130, white: 240, low: 4, high: 250 }), Kind::Light([10, 20, -30, 40, 0, 0, 7, 0, 0, -50])] {
            d.adjust_begin(&k, 0, d.all()).unwrap();
            d.set_adjust(k);
            d.look_end();
        }
        d.add_layer().unwrap();
        d.reshape(Shape::Crop { angle: 0.0, to: Area::new(100, 60, 500, 360) }).unwrap();
        d.select(1, false);
        d
    }

    fn same(d: &Doc, e: &Doc) {
        assert_eq!((e.w, e.h, e.layers.len(), e.active, e.dirty), (d.w, d.h, d.layers.len(), d.active, false));
        for l in 0..d.layers.len() {
            assert_eq!(d.layers[l].look, e.layers[l].look);
            assert_eq!((d.layers[l].visible, d.layers[l].mask.is_some(), d.layers[l].is_fine()), (e.layers[l].visible, e.layers[l].mask.is_some(), e.layers[l].is_fine()));
            for y in -60..340 {
                for x in -100..600 {
                    let (a, b) = (d.layer_fine_at(l, x, y), e.layer_fine_at(l, x, y));
                    assert!((0..4).all(|k| a[k].abs_diff(b[k]) <= 300), "layer {l} at {x},{y}: {a:?} {b:?}");
                    assert_eq!((d.layer_at(l, x, y) >> 24, d.mask_at(l, x, y)), (e.layer_at(l, x, y) >> 24, e.mask_at(l, x, y)));
                }
            }
        }
    }

    #[test]
    fn there_and_back() {
        for fine in [false, true] {
            let mut d = sample(fine);
            let f = write(&d).unwrap();
            let e = read(&f).unwrap();
            assert!(e.left.is_empty() && !e.joined, "{}", e.left);
            // (Which layers came with 16 bits isn't kept: all have them.)
            if !fine {
                same(&d, &e.doc);
                assert!(d.flat[0].2 == e.doc.flat[0].2);
            } else {
                assert!(e.doc.is_fine());
                assert!((0..400).all(|x| (0..3).all(|k| d.layer_fine_at(0, x, 50)[k].abs_diff(e.doc.layer_fine_at(0, x, 50)[k]) <= 1)));
            }
            // The joined picture is the same.
            let o = open(&f).unwrap();
            let j = joined(&o, false, None).unwrap();
            assert!(j.px.iter().zip(&d.flat[0].2).all(|(a, b)| [0, 8, 16].iter().all(|s| (a >> s & 0xFF).abs_diff(b >> s & 0xFF) <= 1)));
            assert!(small(&f[..60_000]).is_some_and(|p| p.w == 160 && p.h == 120));
            if let Ok(dir) = std::env::var("DRAW_SHOTS") {
                let n = if fine { 16 } else { 8 };
                std::fs::write(std::format!("{dir}/ours{n}.psd"), &f).unwrap();
                std::fs::write(std::format!("{dir}/ours{n}.png"), crate::file::write_png(&d)).unwrap();
                d.set_visible(0, false);
                std::fs::write(std::format!("{dir}/clear{n}.psd"), write(&d).unwrap()).unwrap();
                std::fs::write(std::format!("{dir}/clear{n}.png"), crate::file::write_png(&d)).unwrap();
            }
        }
    }

    #[test]
    fn text_comes_back_unless_changed() {
        let mut d = Doc::blank(400, 300, 0xFFFFFF);
        let t = Text { words: String::from("two\nlines"), face: 1, bold: true, align: crate::text::Align::Middle, size: 60.0, color: 0xCC2200, x: 100.0, y: 80.0 };
        d.text_begin(None, t.clone()).unwrap();
        d.text_set(t.clone());
        d.text_end();
        let mut f = write(&d).unwrap();
        let e = read(&f).unwrap().doc;
        assert_eq!(e.layers[2].look.text.as_deref(), Some(&t));
        assert!(e.flat[0].2 == d.flat[0].2);
        // The layer was changed elsewhere, so its checksum is another: now its pixels count.
        let at = f.windows(14).position(|w| w == b"Zarus Draw 1\n2").unwrap() + 15;
        f[at] = if f[at] == b'1' { b'2' } else { b'1' };
        let e = read(&f).unwrap().doc;
        assert!(e.layers[2].look.text.is_none() && e.flat[0].2 == d.flat[0].2);
    }

    #[test]
    fn packed_rows() {
        let mut r = 7u32;
        for n in 0..600 {
            let row: Vec<u8> = (0..n)
                .map(|_| {
                    r ^= r << 13;
                    r ^= r >> 17;
                    r ^= r << 5;
                    (r >> 30) as u8 * (r >> 5 & 1) as u8
                })
                .collect();
            let mut p = Vec::new();
            pack(&row, &mut p);
            let mut out = vec![0; n];
            unpack(&p, &mut out).unwrap();
            assert_eq!(out, row);
        }
    }

    /// Cut short or scribbled over, a file is refused or read, never a crash.
    #[test]
    fn damaged_files() {
        let mut d = Doc::blank(40, 30, 0x8090A0);
        d.add_mask();
        let f = write(&d).unwrap();
        for n in (0..f.len()).step_by(7) {
            let _ = read(&f[..n]);
        }
        let mut r = 7u32;
        for _ in 0..3000 {
            let mut g = f.clone();
            for _ in 0..3 {
                r ^= r << 13;
                r ^= r >> 17;
                r ^= r << 5;
                let i = r as usize % g.len();
                g[i] = (r >> 24) as u8;
            }
            let _ = read(&g);
        }
    }

    #[test]
    #[ignore = "timing, run by hand"]
    fn speed_files() {
        for fine in [false, true] {
            let (w, h) = (6000, 4000);
            // (Noise in the low bits, as photos have.)
            let c = |i: u32| (i.wrapping_mul(2654435761) >> 24) as u16;
            let p = if fine { Picture::fine(w, h, (0..(w * h) as u32).map(|i| [c(i) * 16 + (i % 6000 * 9) as u16, c(i + 7) * 16 + 9000, 30_000 + c(i), 65535]).collect()) } else { Picture::new(w, h, (0..(w * h) as u32).map(|i| 0xFF00_0000 | (c(i) as u32 / 32 + i % 6000 / 24) << 16 | (c(i + 7) as u32 / 32) << 8 | i / 6000 / 16).collect()) };
            let mut d = Doc::from_picture(&p);
            drop(p);
            d.add_layer().unwrap();
            let time = |what: &str, t: std::time::Instant| std::println!("{what}: {} ms", t.elapsed().as_millis());
            let t = std::time::Instant::now();
            let f = write(&d).unwrap();
            time("write psd", t);
            std::println!("{} MB", f.len() >> 20);
            let t = std::time::Instant::now();
            assert!(read(&f).unwrap().left.is_empty());
            time("read psd", t);
            let t = std::time::Instant::now();
            let f = crate::file::write_png(&d);
            time("write png", t);
            std::println!("{} MB", f.len() >> 20);
            let t = std::time::Instant::now();
            crate::file::read(&f).unwrap();
            time("read png", t);
        }
    }

    /// Files of other programs, from the folder PSD_FILES: what Draw shows, as PNGs.
    #[test]
    #[ignore = "pictures to look at"]
    fn others() {
        let dir = std::env::var("PSD_FILES").unwrap();
        let mut names: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "psd" || e == "psb")).collect();
        names.sort();
        for n in names {
            let d = std::fs::read(&n).unwrap();
            let name = n.file_name().unwrap().to_string_lossy().into_owned();
            match read(&d) {
                Ok(o) => {
                    let f = open(&d).unwrap();
                    let space = f.extra.iter().find(|e| e.0 == PROFILE).filter(|_| matches!(f.head.colors, Colors::Rgb | Colors::Grey)).and_then(|e| Space::from_icc(e.1));
                    let off = joined(&f, records(&f).is_some_and(|r| r.1), space.as_ref()).map_or(-1.0, |j| apart(&o.doc, &j, 1));
                    let off = if f.extra.iter().any(|e| e.0 == VERSION && e.1.get(4) == Some(&0)) { 0.0 } else { off };
                    std::println!("{name}: off {off:.2} {}x{} {} layers{} {}", o.doc.w, o.doc.h, o.doc.layers.len(), if o.joined { " JOINED" } else { "" }, o.left);
                    std::fs::write(std::format!("{dir}/out/{name}.png"), crate::file::write_png(&o.doc)).unwrap();
                }
                Err(e) => std::println!("{name}: ERROR {e}"),
            }
        }
    }
}
