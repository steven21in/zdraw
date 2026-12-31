//! Reading PNG, JPEG and BMP, writing PNG and JPEG.

use crate::doc::fine::split;
use crate::doc::{Doc, MAX_PIXELS};
use crate::icc::Space;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use zune_png::zune_core::colorspace::ColorSpace;
use zune_png::zune_core::options::DecoderOptions;
use zune_png::zune_core::result::DecodingResult;

pub struct Picture {
    pub w: usize,
    pub h: usize,
    /// 0xAARRGGBB, not multiplied by alpha.
    pub px: Vec<u32>,
    /// What rounding to 8 bits left out of each (see `doc::fine`), or empty.
    pub fine: Vec<u32>,
}

impl Picture {
    pub fn new(w: usize, h: usize, px: Vec<u32>) -> Picture {
        Picture { w, h, px, fine: Vec::new() }
    }

    /// From colours with 16 bits each: red, green, blue, alpha.
    pub fn fine(w: usize, h: usize, c: Vec<[u16; 4]>) -> Picture {
        let (mut px, mut fine) = (Vec::with_capacity(c.len()), Vec::with_capacity(c.len()));
        for c in c {
            let (p, f) = split(c);
            px.push(p);
            fine.push(f);
        }
        Picture { w, h, px, fine }
    }
}

pub fn size_ok(w: usize, h: usize) -> Result<(), String> {
    if w == 0 || h == 0 {
        return Err(String::from("The picture is empty."));
    }
    if w.saturating_mul(h) > MAX_PIXELS {
        return Err(format!("{w} x {h} is too large (up to {} megapixels).", MAX_PIXELS / 1_000_000));
    }
    Ok(())
}

pub fn read(data: &[u8]) -> Result<Picture, String> {
    if data.starts_with(b"\x89PNG") {
        png(data)
    } else if data.starts_with(&[0xFF, 0xD8]) {
        jpeg(data)
    } else if data.starts_with(b"BM") {
        bmp(data)
    } else if crate::psd::is_psd(data) {
        crate::psd::joined_picture(data)
    } else {
        Err(String::from("Only PNG, JPEG, BMP, Photoshop and OpenRaster pictures can be opened."))
    }
}

fn png(data: &[u8]) -> Result<Picture, String> {
    let bad = |_| String::from("This PNG is damaged.");
    let opt = DecoderOptions::default().set_max_width(60_000).set_max_height(60_000).png_set_strip_to_8bit(false);
    let mut d = zune_png::PngDecoder::new_with_options(data, opt);
    d.decode_headers().map_err(bad)?;
    let (w, h) = d.get_dimensions().ok_or("This PNG is damaged.")?;
    size_ok(w, h)?;
    let space = Space::of_png(data);
    let b = d.decode().map_err(bad)?;
    let n = match d.get_colorspace() {
        Some(ColorSpace::Luma) => 1,
        Some(ColorSpace::LumaA) => 2,
        Some(ColorSpace::RGB) => 3,
        Some(ColorSpace::RGBA) => 4,
        _ => return Err(String::from("This kind of PNG can't be read.")),
    };
    match b {
        DecodingResult::U8(b) if b.len() >= w * h * n => {
            let mut px = pixels(&b, n, w * h, 255, |[r, g, b, a]| (a as u32) << 24 | (r as u32) << 16 | (g as u32) << 8 | b as u32);
            if let Some(s) = space {
                s.convert(&mut px);
            }
            Ok(Picture::new(w, h, px))
        }
        DecodingResult::U16(b) if b.len() >= w * h * n => {
            let mut c = pixels(&b, n, w * h, 65535, |c| c);
            drop(b);
            if let Some(s) = space {
                s.convert_fine(&mut c);
            }
            Ok(Picture::fine(w, h, c))
        }
        _ => Err(String::from("This PNG is damaged.")),
    }
}

/// Grey (`n` 1), grey and alpha (2), colour (3) or colour and alpha (4) as red, green,
/// blue and alpha.
fn pixels<V: Copy, P>(b: &[V], n: usize, count: usize, solid: V, f: impl Fn([V; 4]) -> P) -> Vec<P> {
    b.chunks_exact(n)
        .take(count)
        .map(|c| {
            f(match n {
                1 => [c[0], c[0], c[0], solid],
                2 => [c[0], c[0], c[0], c[1]],
                3 => [c[0], c[1], c[2], solid],
                _ => [c[0], c[1], c[2], c[3]],
            })
        })
        .collect()
}

fn jpeg(data: &[u8]) -> Result<Picture, String> {
    let bad = |_| String::from("This JPEG is damaged or of a kind that can't be read.");
    let opt = zune_jpeg::zune_core::options::DecoderOptions::default().set_max_width(60_000).set_max_height(60_000).jpeg_set_out_colorspace(zune_jpeg::zune_core::colorspace::ColorSpace::RGB);
    let mut d = zune_jpeg::JpegDecoder::new_with_options(data, opt);
    d.decode_headers().map_err(bad)?;
    let (w, h) = d.dimensions().ok_or("This JPEG is damaged.")?;
    size_ok(w, h)?;
    let b = d.decode().map_err(bad)?;
    if b.len() < w * h * 3 {
        return Err(String::from("This JPEG is damaged."));
    }
    let mut px: Vec<u32> = b.chunks_exact(3).take(w * h).map(|c| 0xFF00_0000 | (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32).collect();
    if let Some(s) = d.icc_profile().and_then(|p| Space::from_icc(&p)) {
        s.convert(&mut px);
    }
    Ok(turn(Picture::new(w, h, px), d.exif().and_then(|e| orientation(e)).unwrap_or(1)))
}

/// Plain (not compressed) 24 and 32-bit bitmaps.
fn bmp(d: &[u8]) -> Result<Picture, String> {
    let n = |o: usize| d.get(o..o + 4).map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]])).ok_or("This bitmap is damaged.");
    let (at, w, h, kind) = (n(10)? as u32 as usize, n(18)?, n(22)?, n(28)?);
    let (bytes, packed) = ((kind & 0xFFFF) as usize / 8, n(30)?);
    if !matches!((bytes, packed), (3 | 4, 0) | (4, 3)) {
        return Err(String::from("This kind of bitmap can't be read."));
    }
    let down = h < 0; // rows from the top
    let (w, h) = (w.max(0) as usize, h.unsigned_abs() as usize);
    size_ok(w, h)?;
    let stride = (w * bytes).next_multiple_of(4);
    let rows = d.get(at..).filter(|r| r.len() >= stride * h).ok_or("This bitmap is damaged.")?;
    let mut px = Vec::with_capacity(w * h);
    for y in 0..h {
        let r = &rows[stride * if down { y } else { h - 1 - y }..];
        px.extend(r[..w * bytes].chunks_exact(bytes).map(|c| 0xFF00_0000 | (c[2] as u32) << 16 | (c[1] as u32) << 8 | c[0] as u32));
    }
    Ok(Picture::new(w, h, px))
}

/// The orientation (1..=8) in a JPEG's EXIF data: phones store photos sideways and
/// say so here.
fn orientation(e: &[u8]) -> Option<u32> {
    let e = e.strip_prefix(b"Exif\0\0").unwrap_or(e);
    let little = match e.get(..2)? {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let u16_at = |o: usize| e.get(o..o + 2).map(|b| if little { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) } as usize);
    let u32_at = |o: usize| e.get(o..o + 4).map(|b| if little { u32::from_le_bytes([b[0], b[1], b[2], b[3]]) } else { u32::from_be_bytes([b[0], b[1], b[2], b[3]]) } as usize);
    let dir = u32_at(4)?;
    for i in 0..u16_at(dir)?.min(200) {
        let at = dir + 2 + i * 12;
        if u16_at(at)? == 0x0112 {
            return Some(u16_at(at + 8)? as u32);
        }
    }
    None
}

/// Turn a picture upright.
fn turn(p: Picture, how: u32) -> Picture {
    let (w, h) = (p.w, p.h);
    let (nw, nh) = if how >= 5 && how <= 8 { (h, w) } else { (w, h) };
    if !(2..=8).contains(&how) {
        return p;
    }
    let mut px = Vec::with_capacity(w * h);
    for y in 0..nh {
        for x in 0..nw {
            let (sx, sy) = match how {
                2 => (w - 1 - x, y),
                3 => (w - 1 - x, h - 1 - y),
                4 => (x, h - 1 - y),
                5 => (y, x),
                6 => (y, h - 1 - x),
                7 => (w - 1 - y, h - 1 - x),
                _ => (w - 1 - y, x),
            };
            px.push(p.px[sy * w + sx]);
        }
    }
    Picture::new(nw, nh, px)
}

// ---- writing PNG ----

fn crc(table: &[u32; 256], mut c: u32, data: &[u8]) -> u32 {
    for &b in data {
        c = table[(c as u8 ^ b) as usize] ^ (c >> 8);
    }
    c
}

fn chunk(out: &mut Vec<u8>, table: &[u32; 256], kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let c = !crc(table, crc(table, !0, kind), data);
    out.extend_from_slice(&c.to_be_bytes());
}

fn crc_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    for (i, t) in table.iter_mut().enumerate() {
        let mut c = i as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ c >> 1 } else { c >> 1 };
        }
        *t = c;
    }
    table
}

/// The checksum PNG and zip files use.
pub fn crc32(data: &[u8]) -> u32 {
    !crc(&crc_table(), !0, data)
}

/// The finished picture as a PNG, with 16 bits a colour if it has them.
pub fn write_png(doc: &Doc) -> Vec<u8> {
    let alpha = doc.has_alpha();
    if doc.is_fine() {
        return png_of(doc.w, doc.h, if alpha { 8 } else { 6 }, |y, out| doc.row_fine(y, alpha, out));
    }
    png_of(doc.w, doc.h, if alpha { 4 } else { 3 }, |y, out| doc.row_for_file(y, alpha, out))
}

/// The finished picture as the JPEG encoder takes it, row by row.
struct Rows<'a> {
    doc: &'a Doc,
    alpha: bool,
}

impl jpeg_encoder::ImageBuffer for Rows<'_> {
    fn get_jpeg_color_type(&self) -> jpeg_encoder::JpegColorType {
        jpeg_encoder::JpegColorType::Ycbcr
    }
    fn width(&self) -> u16 {
        self.doc.w as u16
    }
    fn height(&self) -> u16 {
        self.doc.h as u16
    }
    fn fill_buffers(&self, y: u16, out: &mut [Vec<u8>; 4]) {
        let mut row = Vec::new();
        self.doc.row_for_file(y as usize, self.alpha, &mut row);
        for p in row.chunks_exact(if self.alpha { 4 } else { 3 }) {
            // JPEGs can't be see-through: white shows there.
            let c = |i: usize| if self.alpha { ((p[i] as u32 * p[3] as u32 + 255 * (255 - p[3] as u32) + 127) / 255) as u8 } else { p[i] };
            let (l, b, r) = jpeg_encoder::rgb_to_ycbcr(c(0), c(1), c(2));
            out[0].push(l);
            out[1].push(b);
            out[2].push(r);
        }
    }
}

/// The finished picture as a JPEG, `quality` 1..=100.
pub fn write_jpeg(doc: &Doc, quality: u8) -> Result<Vec<u8>, String> {
    if doc.w.max(doc.h) > 65_535 {
        return Err(String::from("A JPEG can be at most 65,535 pixels wide or high."));
    }
    let mut out = Vec::new();
    let mut e = jpeg_encoder::Encoder::new(&mut out, quality);
    // Fine colour detail is kept in the good ones only.
    e.set_sampling_factor(if quality >= 90 { jpeg_encoder::SamplingFactor::F_1_1 } else { jpeg_encoder::SamplingFactor::F_2_2 });
    e.encode_image(Rows { doc, alpha: doc.has_alpha() }).map_err(|_| String::from("The JPEG could not be made."))?;
    Ok(out)
}

/// A PNG of `w` x `h` pixels, `bpp` bytes each (1 grey, 3 colour, 4 with alpha, 6 and 8
/// with 16 bits a colour); `fill` adds row `y`'s bytes.
pub fn png_of(w: usize, h: usize, bpp: usize, mut fill: impl FnMut(usize, &mut Vec<u8>)) -> Vec<u8> {
    let table = crc_table();
    let n = w * bpp;
    let mut raw = Vec::with_capacity((n + 1) * h);
    let mut prev = alloc::vec![0u8; n];
    let mut row = Vec::with_capacity(n);
    let mut tries: [Vec<u8>; 3] = [alloc::vec![0; n], alloc::vec![0; n], alloc::vec![0; n]];
    for y in 0..h {
        row.clear();
        fill(y, &mut row);
        // Sub, Up or Paeth, whichever leaves the smallest numbers.
        for i in 0..n {
            let (a, c) = if i >= bpp { (row[i - bpp], prev[i - bpp]) } else { (0, 0) };
            let b = prev[i];
            tries[0][i] = row[i].wrapping_sub(a);
            tries[1][i] = row[i].wrapping_sub(b);
            let (pa, pb) = ((b as i32 - c as i32).abs(), (a as i32 - c as i32).abs());
            let pc = (a as i32 + b as i32 - 2 * c as i32).abs();
            tries[2][i] = row[i].wrapping_sub(if pa <= pb && pa <= pc { a } else if pb <= pc { b } else { c });
        }
        let cost = |t: &[u8]| t.iter().map(|&b| (b as i8).unsigned_abs() as u64).sum::<u64>();
        let costs = [cost(&tries[0]), cost(&tries[1]), cost(&tries[2])];
        let k = (0..3).min_by_key(|&k| costs[k]).unwrap_or(0);
        raw.push([1u8, 2, 4][k]);
        raw.extend_from_slice(&tries[k]);
        core::mem::swap(&mut prev, &mut row);
    }
    let z = miniz_oxide::deflate::compress_to_vec_zlib(&raw, 4);
    drop(raw);
    let mut out = Vec::with_capacity(z.len() + 128);
    out.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    let mut head = Vec::new();
    head.extend_from_slice(&(w as u32).to_be_bytes());
    head.extend_from_slice(&(h as u32).to_be_bytes());
    head.extend_from_slice(&[if bpp > 4 { 16 } else { 8 }, match bpp { 1 => 0, 3 | 6 => 2, _ => 6 }, 0, 0, 0]);
    chunk(&mut out, &table, b"IHDR", &head);
    chunk(&mut out, &table, b"sRGB", &[0]);
    chunk(&mut out, &table, b"IDAT", &z);
    chunk(&mut out, &table, b"IEND", &[]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_there_and_back() {
        let px: Vec<u32> = (0..70 * 50u32).map(|i| 0xFF00_0000 | i.wrapping_mul(2654435761) >> 8).collect();
        let p = read(&write_png(&Doc::from_pixels(70, 50, &px))).unwrap();
        assert!((p.w, p.h) == (70, 50) && p.px == px);
    }

    #[test]
    fn jpeg_there_and_back() {
        let px: Vec<u32> = (0..90 * 70u32).map(|i| 0xFF00_0000 | (i % 90 * 2) << 16 | (i / 90 * 3) << 8 | 90).collect();
        let mut d = Doc::from_pixels(90, 70, &px);
        let small = write_jpeg(&d, 60).unwrap().len();
        let f = write_jpeg(&d, 95).unwrap();
        assert!(f.len() > small);
        let p = read(&f).unwrap();
        assert_eq!((p.w, p.h), (90, 70));
        for (a, b) in p.px.iter().zip(&px) {
            assert!([0, 8, 16].iter().all(|&s| (a >> s & 0xFF).abs_diff(b >> s & 0xFF) < 8), "{a:08x} {b:08x}");
        }
        d.set_visible(0, false);
        assert!(read(&write_jpeg(&d, 80).unwrap()).unwrap().px.iter().all(|&p| p == 0xFFFF_FFFF));
    }

    /// The colour profile in a PNG or a JPEG is used.
    #[test]
    fn other_colour_spaces() {
        let want = [0xFF8A_3B15u32, 0xFF20_825D];
        let near = |a: u32, b: u32, most: u32| assert!([0, 8, 16].iter().all(|&s| (a >> s & 0xFF).abs_diff(b >> s & 0xFF) <= most), "{a:08x} {b:08x}");
        let px: Vec<u32> = (0..64 * 32).map(|i| if i % 64 < 32 { 0xFF80_4020 } else { 0xFF40_8060 }).collect();
        let icc = crate::icc::display_p3();
        let mut j = write_jpeg(&Doc::from_pixels(64, 32, &px), 98).unwrap();
        near(read(&j).unwrap().px[600], px[600], 3);
        // (In two parts, as larger profiles are.)
        for (k, part) in icc.chunks(300).enumerate().rev() {
            let mut a = alloc::vec![0xFF, 0xE2];
            a.extend_from_slice(&(part.len() as u16 + 16).to_be_bytes());
            a.extend_from_slice(b"ICC_PROFILE\0");
            a.extend_from_slice(&[k as u8 + 1, icc.len().div_ceil(300) as u8]);
            a.extend_from_slice(part);
            j.splice(2..2, a);
        }
        let p = read(&j).unwrap();
        near(p.px[600], want[0], 4);
        near(p.px[630], want[1], 4);
        for deep in [1, 2] {
            let mut f = png_of(64, 32, 3 * deep, |y, out| px[y * 64..(y + 1) * 64].iter().for_each(|p| [16, 8, 0].iter().for_each(|s| out.resize(out.len() + deep, (p >> s) as u8))));
            let mut c = b"p3\0\0".to_vec();
            c.extend_from_slice(&miniz_oxide::deflate::compress_to_vec_zlib(&icc, 6));
            let mut add = Vec::new();
            chunk(&mut add, &crc_table(), b"iCCP", &c);
            // In place of the note that it is sRGB.
            let at = f.windows(4).position(|w| w == b"sRGB").unwrap() - 4;
            f.splice(at..at + 13, add);
            let p = read(&f).unwrap();
            near(p.px[600], want[0], 1);
            near(p.px[630], want[1], 1);
            assert_eq!(p.fine.is_empty(), deep == 1);
        }
    }

    #[test]
    fn bitmap() {
        let mut b = alloc::vec![0u8; 54];
        b[..2].copy_from_slice(b"BM");
        (b[10], b[18], b[22], b[26], b[28]) = (54, 2, 2, 1, 24);
        b.extend_from_slice(&[1, 2, 3, 4, 5, 6, 0, 0, 7, 8, 9, 10, 11, 12, 0, 0]);
        let p = read(&b).unwrap();
        assert_eq!(p.px, [0xFF09_0807, 0xFF0C_0B0A, 0xFF03_0201, 0xFF06_0504]);
        assert!(read(&b[..60]).is_err());
    }

    #[test]
    fn sideways_photo() {
        let p = Picture::new(2, 1, alloc::vec![1, 2]);
        let q = turn(p, 6); // the camera's "turn right"
        assert!((q.w, q.h) == (1, 2) && q.px == [1, 2]);
        let mut e = b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0".to_vec();
        assert_eq!(orientation(&e), Some(6));
        e.truncate(12);
        assert_eq!(orientation(&e), None);
    }

    #[test]
    fn rubbish_is_refused() {
        for d in [&b""[..], b"hello", b"\x89PNG\r\n\x1a\n", b"\xff\xd8\xff\xe0", b"BM"] {
            assert!(read(d).is_err());
        }
    }
}
