//! OpenRaster files (.ora): a zip with each layer as a PNG and `stack.xml` saying how
//! they go together. Krita, GIMP and others read them too.
//!
//! OpenRaster has no masks. A layer with one is stored as it shows, which other
//! programs use; its whole pixels and the mask are stored beside it, under names of
//! our own (`lz:whole`, `lz:mask`), so opening it here brings the mask back.
//! Adjustments are kept the same way (`lz:adjust`): other programs see an empty layer,
//! and find the finished picture in `mergedimage.png`. What a text layer says is kept
//! beside its pixels (`lz:text`).

use crate::adjust::{Adjust, Kind};
use crate::blend::Mode;
use crate::doc::{Area, Doc, Look, MAX_LAYERS, loose, scale};
use crate::file::{crc32, png_of, read as read_picture, size_ok, write_png};
use crate::text::Text;
use alloc::borrow::Cow;
use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

const KIND: &[u8] = b"image/openraster";
/// (The system's first name: drawings saved with it must still open.)
const OURS: &str = "https://github.com/steven21in/LazarusGo/ns/draw";
/// Most a packed file inside may unpack to (ours are never packed twice).
const UNPACK_MAX: usize = 300 << 20;

pub fn is_ora(d: &[u8]) -> bool {
    d.starts_with(b"PK\x03\x04")
}

// ---- writing ----

struct Zip {
    out: Vec<u8>,
    list: Vec<u8>,
    n: u16,
}

impl Zip {
    /// Add a file as it is (PNGs are packed already).
    fn add(&mut self, name: &str, data: &[u8]) {
        let at = self.out.len() as u32;
        let mut h = Vec::new();
        // Version 2.0, no flags, stored, 1 January 1980.
        for v in [20u16, 0, 0, 0, 0x21] {
            h.extend_from_slice(&v.to_le_bytes());
        }
        h.extend_from_slice(&crc32(data).to_le_bytes());
        h.extend_from_slice(&(data.len() as u32).to_le_bytes());
        h.extend_from_slice(&(data.len() as u32).to_le_bytes());
        h.extend_from_slice(&(name.len() as u16).to_le_bytes());
        h.extend_from_slice(&[0, 0]);
        self.out.extend_from_slice(b"PK\x03\x04");
        self.out.extend_from_slice(&h);
        self.out.extend_from_slice(name.as_bytes());
        self.out.extend_from_slice(data);
        self.list.extend_from_slice(b"PK\x01\x02\x14\0");
        self.list.extend_from_slice(&h);
        self.list.extend_from_slice(&[0; 10]); // comment, disk, attributes
        self.list.extend_from_slice(&at.to_le_bytes());
        self.list.extend_from_slice(name.as_bytes());
        self.n += 1;
    }

    fn done(mut self) -> Vec<u8> {
        let at = self.out.len() as u32;
        self.out.extend_from_slice(&self.list);
        self.out.extend_from_slice(b"PK\x05\x06\0\0\0\0");
        self.out.extend_from_slice(&self.n.to_le_bytes());
        self.out.extend_from_slice(&self.n.to_le_bytes());
        self.out.extend_from_slice(&(self.list.len() as u32).to_le_bytes());
        self.out.extend_from_slice(&at.to_le_bytes());
        self.out.extend_from_slice(&[0, 0]);
        self.out
    }
}

fn escape(t: &str) -> String {
    let mut s = String::new();
    for c in t.chars() {
        match c {
            '&' => s.push_str("&amp;"),
            '<' => s.push_str("&lt;"),
            '>' => s.push_str("&gt;"),
            '"' => s.push_str("&quot;"),
            c if c < ' ' => {}
            c => s.push(c),
        }
    }
    s
}

pub fn write(doc: &Doc) -> Vec<u8> {
    let mut z = Zip { out: Vec::new(), list: Vec::new(), n: 0 };
    z.add("mimetype", KIND);
    let mut xml = format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<image version=\"0.0.3\" xmlns:lz=\"{OURS}\" w=\"{}\" h=\"{}\">\n <stack>\n", doc.w, doc.h);
    // (The file lists them from the top down.)
    for (l, layer) in doc.layers.iter().enumerate().rev() {
        // An empty layer still needs a picture: one see-through pixel.
        let a = Some(doc.used(l)).filter(|a| !a.empty()).unwrap_or(Area::new(0, 0, 1, 1));
        let (w, h) = ((a.x1 - a.x0) as usize, (a.y1 - a.y0) as usize);
        let place = |x: usize, y: usize| (a.x0 + x as i32, a.y0 + y as i32);
        let pixels = |masked: bool| {
            if layer.is_fine() {
                return png_of(w, h, 8, |y, out| {
                    for x in 0..w {
                        let (px, py) = place(x, y);
                        let mut c = doc.layer_fine_at(l, px, py);
                        if masked {
                            c[3] = (c[3] as u32 * doc.mask_at(l, px, py) as u32 / 255) as u16;
                        }
                        c.iter().for_each(|v| out.extend_from_slice(&v.to_be_bytes()));
                    }
                });
            }
            png_of(w, h, 4, |y, out| {
                for x in 0..w {
                    let (px, py) = place(x, y);
                    let p = doc.layer_at(l, px, py);
                    out.extend_from_slice(&loose(if masked { scale(p, doc.mask_at(l, px, py) as u32) } else { p }));
                }
            })
        };
        let (name, look) = (format!("data/layer{l}.png"), &layer.look);
        z.add(&name, &pixels(layer.mask.is_some()));
        xml.push_str(&format!(
            "  <layer name=\"{}\" src=\"{name}\" x=\"{}\" y=\"{}\" opacity=\"{:.4}\" visibility=\"{}\" composite-op=\"{}\"",
            escape(&look.name),
            a.x0,
            a.y0,
            look.opacity as f32 / 255.0,
            if layer.visible { "visible" } else { "hidden" },
            look.mode.file_name(),
        ));
        if look.locked {
            xml.push_str(" edit-locked=\"true\"");
        }
        if l == doc.active {
            xml.push_str(" selected=\"true\"");
        }
        if layer.mask.is_some() {
            let (whole, mask) = (format!("data/whole{l}.png"), format!("data/mask{l}.png"));
            z.add(&whole, &pixels(false));
            // The whole mask: it may reach over parts not painted yet.
            let m = doc.hold();
            z.add(&mask, &png_of((m.x1 - m.x0) as usize, (m.y1 - m.y0) as usize, 1, |y, out| out.extend((m.x0..m.x1).map(|x| doc.mask_at(l, x, m.y0 + y as i32)))));
            xml.push_str(&format!(" lz:whole=\"{whole}\" lz:mask=\"{mask}\" lz:mask-x=\"{}\" lz:mask-y=\"{}\"", m.x0, m.y0));
        }
        if let Some(a) = &look.adjust {
            xml.push_str(&format!(" lz:adjust=\"{}\"", a.kind.to_text()));
        }
        if let Some(t) = &look.text {
            xml.push_str(&format!(" lz:text=\"{}\"", escape(&t.to_file())));
        }
        xml.push_str("/>\n");
    }
    xml.push_str(" </stack>\n</image>\n");
    z.add("stack.xml", xml.as_bytes());
    z.add("mergedimage.png", &write_png(doc));
    // A small picture for file lists, at most 256 pixels.
    let (sw, sh, src) = &doc.flat[doc.flat.len() - 1];
    let k = (256.0 / *sw.max(sh) as f32).min(1.0);
    let (tw, th) = (((*sw as f32 * k) as usize).max(1), ((*sh as f32 * k) as usize).max(1));
    // (The smaller copies carry no alpha: they are always solid.)
    let solid: Vec<u32> = src.iter().map(|p| p | 0xFF00_0000).collect();
    let small = crate::view::shrink(&solid, *sw, *sh, tw, th);
    z.add("Thumbnails/thumbnail.png", &png_of(tw, th, 3, |y, out| small[y * tw..(y + 1) * tw].iter().for_each(|&p| out.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8]))));
    z.done()
}

// ---- reading ----

/// File `name` inside the zip.
fn unzip<'a>(d: &'a [u8], name: &str) -> Option<Cow<'a, [u8]>> {
    let u16_at = |o: usize| d.get(o..o.checked_add(2)?).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize);
    let u32_at = |o: usize| d.get(o..o.checked_add(4)?).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    // The list of files is at the end, before a comment of up to 64 KB.
    let end = (d.len().saturating_sub(22 + 65535)..=d.len().checked_sub(22)?).rev().find(|&o| d[o..].starts_with(b"PK\x05\x06"))?;
    let mut at = u32_at(end + 16)?;
    for _ in 0..u16_at(end + 10)? {
        if d.get(at..at.checked_add(4)?)? != b"PK\x01\x02" {
            return None;
        }
        let (how, packed, size, nl) = (u16_at(at + 10)?, u32_at(at + 20)?, u32_at(at + 24)?, u16_at(at + 28)?);
        if d.get(at + 46..at + 46 + nl)? == name.as_bytes() {
            let head = u32_at(at + 42)?;
            let from = head.checked_add(30)? + u16_at(head.checked_add(26)?)? + u16_at(head + 28)?;
            let data = d.get(from..from.checked_add(packed)?)?;
            return match how {
                0 => Some(Cow::Borrowed(data)),
                8 if size <= UNPACK_MAX => miniz_oxide::inflate::decompress_to_vec_with_limit(data, size).ok().map(Cow::Owned),
                _ => None,
            };
        }
        at += 46 + nl + u16_at(at + 30)? + u16_at(at + 32)?;
    }
    None
}

/// One tag of the XML: its name (with a "/" in front if it closes) and attributes.
struct Tag {
    name: String,
    attrs: Vec<(String, String)>,
    /// It closes itself.
    alone: bool,
}

impl Tag {
    fn get(&self, k: &str) -> Option<&str> {
        self.attrs.iter().find(|a| a.0 == k).map(|a| a.1.as_str())
    }
    fn num(&self, k: &str) -> Option<f32> {
        self.get(k)?.trim().parse().ok()
    }
}

fn plain(t: &str) -> String {
    let mut s = String::new();
    let mut rest = t;
    while let Some(i) = rest.find('&') {
        s.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(e) = rest.find(';') else { break };
        let code = &rest[1..e];
        let c = match code {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => match code.strip_prefix("#x") {
                Some(h) => u32::from_str_radix(h, 16).ok(),
                None => code.strip_prefix('#').and_then(|n| n.parse().ok()),
            }
            .and_then(char::from_u32),
        };
        s.extend(c);
        rest = &rest[e + 1..];
    }
    s.push_str(rest);
    s
}

fn tags(xml: &str) -> Vec<Tag> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(i) = rest.find('<') {
        rest = &rest[i + 1..];
        if let Some(r) = rest.strip_prefix("!--") {
            rest = r.find("-->").map_or("", |e| &r[e + 3..]);
            continue;
        }
        // The tag ends at the first ">" outside quotes.
        let mut quote = None;
        let end = rest.char_indices().find(|&(_, c)| match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                }
                false
            }
            None => {
                if c == '"' || c == '\'' {
                    quote = Some(c);
                }
                c == '>'
            }
        });
        let Some((end, _)) = end else { break };
        let t = &rest[..end];
        rest = &rest[end + 1..];
        let alone = t.ends_with('/');
        let t = t.trim_end_matches('/');
        let n = t.find(char::is_whitespace).unwrap_or(t.len());
        let mut tag = Tag { name: String::from(&t[..n]), attrs: Vec::new(), alone };
        let mut a = &t[n..];
        while let Some(eq) = a.find('=') {
            let key = a[..eq].trim();
            let v = a[eq + 1..].trim_start();
            let Some(q) = v.chars().next().filter(|c| *c == '"' || *c == '\'') else { break };
            let Some(e) = v[1..].find(q) else { break };
            tag.attrs.push((String::from(key), plain(&v[1..1 + e])));
            a = &v[e + 2..];
        }
        out.push(tag);
    }
    out
}

/// The size a PNG says it has.
fn png_size(d: &[u8]) -> Option<(i32, i32)> {
    let n = |o: usize| d.get(o..o + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]])).filter(|&v| v < 100_000).map(|v| v as i32);
    d.starts_with(b"\x89PNG").then(|| Some((n(16)?, n(20)?)))?
}

/// The small picture every such file has inside.
pub fn small(d: &[u8]) -> Option<crate::file::Picture> {
    crate::file::read(&unzip(d, "Thumbnails/thumbnail.png")?).ok()
}

pub fn read(d: &[u8]) -> Result<Doc, String> {
    let bad = || String::from("This layered file is damaged.");
    if unzip(d, "mimetype").is_none_or(|m| m.trim_ascii() != KIND) {
        return Err(String::from("This is not an OpenRaster picture."));
    }
    let xml = unzip(d, "stack.xml").ok_or_else(bad)?;
    let tags = tags(core::str::from_utf8(&xml).map_err(|_| bad())?);
    let image = tags.iter().find(|t| t.name == "image").ok_or_else(bad)?;
    let size = |k| image.num(k).filter(|v| *v >= 1.0 && *v < 100_000.0).map(|v| v as usize).ok_or_else(bad);
    let (w, h) = (size("w")?, size("h")?);
    size_ok(w, h)?;
    // Groups are opened up: their layers come out one by one, moved, hidden and faded
    // as the groups around them say.
    #[derive(Clone, Copy)]
    struct Group {
        x: f32,
        y: f32,
        opacity: f32,
        shown: bool,
        locked: bool,
    }
    let mut groups = Vec::from([Group { x: 0.0, y: 0.0, opacity: 1.0, shown: true, locked: false }]);
    let mut found: Vec<(&Tag, Group)> = Vec::new();
    for t in &tags {
        let g = groups[groups.len() - 1];
        let own = Group {
            x: g.x + t.num("x").unwrap_or(0.0),
            y: g.y + t.num("y").unwrap_or(0.0),
            opacity: g.opacity * t.num("opacity").unwrap_or(1.0).clamp(0.0, 1.0),
            shown: g.shown && t.get("visibility") != Some("hidden"),
            locked: g.locked || t.get("edit-locked") == Some("true"),
        };
        match t.name.as_str() {
            "stack" if !t.alone => groups.push(own),
            "/stack" if groups.len() > 1 => {
                groups.pop();
            }
            "layer" => found.push((t, own)),
            _ => {}
        }
    }
    if found.len() > MAX_LAYERS {
        return Err(format!("This picture has {} layers. Draw can hold {MAX_LAYERS}.", found.len()));
    }
    let at = |v: f32| v.clamp(-1e6, 1e6) as i32;
    // Layers may reach past the picture's edges: what a crop left outside is kept.
    let frame = Area::new(0, 0, w as i32, h as i32);
    let hold = found.iter().fold(frame, |a, (t, g)| {
        let size = t.get("lz:whole").or(t.get("src")).and_then(|n| unzip(d, n)).and_then(|f| png_size(&f));
        size.map_or(a, |(lw, lh)| a.or(Area::new(at(g.x), at(g.y), at(g.x) + lw, at(g.y) + lh)))
    });
    let fits = size_ok((hold.x1 - hold.x0) as usize, (hold.y1 - hold.y0) as usize).is_ok();
    let mut doc = Doc::for_layers(w, h, if fits { hold } else { frame });
    let mut active = found.len().saturating_sub(1);
    for (i, (t, g)) in found.iter().rev().enumerate() {
        let part = |k: &str| t.get(k).and_then(|n| unzip(d, n)).and_then(|f| read_picture(&f).ok());
        let mask = part("lz:mask");
        let p = match &mask {
            Some(_) => part("lz:whole"),
            None => part("src"),
        };
        let look = Look {
            name: String::from(t.get("name").filter(|n| !n.is_empty()).unwrap_or("Layer")),
            mode: Mode::from_file(t.get("composite-op").unwrap_or("")),
            opacity: (g.opacity * 255.0 + 0.5) as u8,
            locked: g.locked,
            adjust: t.get("lz:adjust").and_then(Kind::from_text).map(|k| Box::new(Adjust::new(k))),
            text: t.get("lz:text").and_then(Text::from_file).map(Box::new),
        };
        let p = p.ok_or_else(|| format!("The layer \"{}\" can't be read.", look.name))?;
        if doc.full() {
            return Err(String::from("This picture has more in its layers than Draw can hold."));
        }
        doc.load_layer(look, g.shown, &p, at(g.x), at(g.y));
        if let Some(m) = mask {
            let (mx, my) = (at(t.num("lz:mask-x").unwrap_or(0.0)), at(t.num("lz:mask-y").unwrap_or(0.0)));
            // (A grey picture: any of its colours.)
            doc.load_mask(|x, y| {
                let (x, y) = ((x - mx) as usize, (y - my) as usize);
                if x < m.w && y < m.h { m.px[y * m.w + x] as u8 } else { 255 }
            });
        }
        if t.get("selected") == Some("true") {
            active = i;
        }
    }
    Ok(doc.loaded(active))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brush::{Tip, dab_all};

    fn sample() -> Doc {
        let px: Vec<u32> = (0..700 * 400u32).map(|i| 0xFF00_0000 | i.wrapping_mul(2654435761) >> 8).collect();
        let mut d = Doc::from_pixels(700, 400, &px);
        let tip = Tip::new(50.0, 0.0);
        d.stroke_begin(0x3060C0, 180, false);
        dab_all(&mut d, &[(300.0, 100.0), (600.0, 300.0)], 50.0, &tip);
        d.stroke_end();
        d.set_look(Look { name: String::from("Sky <\"&'> 2"), mode: Mode::Overlay, opacity: 77, locked: false, ..Look::plain("") });
        d.add_mask();
        d.stroke_begin(0, 200, false);
        dab_all(&mut d, &[(100.0, 200.0), (690.0, 200.0)], 50.0, &tip);
        d.stroke_end();
        d.add_layer().unwrap();
        d.set_visible(1, true);
        d.duplicate().unwrap();
        d.set_visible(3, false);
        d.select(1, false);
        d
    }

    /// Opened again, every layer is exactly what was saved.
    #[test]
    fn there_and_back() {
        let d = sample();
        let f = write(&d);
        assert!(is_ora(&f) && f[30..].starts_with(b"mimetypeimage/openraster"));
        let e = read(&f).unwrap();
        assert_eq!((e.w, e.h, e.layers.len(), e.active, e.dirty), (700, 400, 4, 1, false));
        for l in 0..4 {
            assert_eq!(d.layers[l].look, e.layers[l].look);
            assert_eq!((d.layers[l].visible, d.layers[l].mask.is_some()), (e.layers[l].visible, e.layers[l].mask.is_some()));
            for y in 0..400 {
                for x in 0..700 {
                    assert_eq!((d.layer_at(l, x, y), d.mask_at(l, x, y)), (e.layer_at(l, x, y), e.mask_at(l, x, y)), "layer {l} at {x},{y}");
                }
            }
        }
        assert!(d.flat[0].2 == e.flat[0].2);
        if let Ok(dir) = std::env::var("DRAW_SHOTS") {
            std::fs::write(std::format!("{dir}/sample.ora"), f).unwrap();
        }
    }

    /// Settings of adjustments and what a crop left outside come back too.
    #[test]
    fn adjustments_and_cropped_parts() {
        let mut d = sample();
        d.select(3, false);
        d.set_visible(3, true);
        let k = Kind::Light([10, 20, -30, 40, 0, 0, 7, 0, 0, -50]);
        d.adjust_begin(&k, 0, d.all()).unwrap();
        d.set_adjust(k);
        d.look_end();
        d.add_mask();
        d.stroke_begin(0, 255, false);
        dab_all(&mut d, &[(200.0, 200.0), (400.0, 200.0)], 30.0, &Tip::new(30.0, 0.5));
        d.stroke_end();
        d.reshape(crate::raster::Shape::Crop { angle: 0.0, to: Area::new(100, 60, 500, 360) }).unwrap();
        let e = read(&write(&d)).unwrap();
        assert_eq!((e.w, e.h, e.hold(), e.active, e.on_mask), (400, 300, d.hold(), 4, true));
        assert_eq!(e.layers[4].look, d.layers[4].look);
        assert!(d.flat[0].2 == e.flat[0].2);
        for (x, y) in [(-100, -60), (-3, 20), (590, 330), (150, 140)] {
            assert_eq!((d.layer_at(0, x, y), d.mask_at(1, x, y)), (e.layer_at(0, x, y), e.mask_at(1, x, y)));
        }
    }

    #[test]
    fn groups_and_unknown_modes() {
        let dot = png_of(1, 1, 3, |_, o| o.extend_from_slice(&[255, 0, 0]));
        let mut z = Zip { out: Vec::new(), list: Vec::new(), n: 0 };
        z.add("mimetype", KIND);
        z.add("a.png", &dot);
        z.add("stack.xml", b"<?xml version='1.0'?><!-- <layer/> --><image w='4' h='3'><stack><stack x='1' opacity='0.5'><layer src='a.png' x='1' y='2' name='a &gt; b' composite-op='krita:odd'/></stack><layer src='a.png' visibility='hidden'/></stack></image>");
        let d = read(&z.done()).unwrap();
        assert_eq!((d.layers.len(), d.active, d.layers[0].visible), (2, 1, false));
        let l = &d.layers[1].look;
        assert_eq!((l.name.as_str(), l.mode, l.opacity), ("a > b", Mode::Normal, 128));
        assert_eq!((d.layer_at(1, 2, 2), d.layer_at(1, 1, 2)), (0xFFFF_0000, 0));
    }

    /// Cut short or scribbled over, a file is refused or read, never a crash.
    #[test]
    fn damaged_files() {
        let mut d = Doc::blank(40, 30, 0x8090A0);
        d.add_mask();
        let f = write(&d);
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
}
