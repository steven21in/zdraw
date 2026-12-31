//! DRAW.EXE: Draw as a program of its own (engine and window contents in lib.rs).
//!
//! It draws the whole inside of its window into a surface that is never shown as a
//! window; the desktop's Draw app copies the parts it presents (src/drawapp.rs) and
//! passes it fingers, keys and menu commands (src/user/draw.rs: LzDraw* calls).
//!
//! The program (not the library) has Rust's standard library, because the PDF reader needs
//! it; rt.rs has what that asks of Windows.
//!
//! Build: cargo build --release   (in this folder), then copy
//! target/x86_64-pc-windows-msvc/release/draw.exe to apps/bin/draw.exe
//! Test:  cargo test --release --target x86_64-unknown-linux-gnu   (or your PC's own)

#![no_main]

extern crate alloc;

mod heap;
mod rt;

use drawcore::doc::Area;
use drawcore::file::Picture;
use drawcore::look;
use drawcore::ui::{self, App, Cmd, Entry, Host};
use lzapp::calls::*;
use lzapp::event::*;
use lzapp::{PIECE, draw as op};

lzapp::program!();

#[link(name = "kernel32", kind = "raw-dylib")]
unsafe extern "system" {
    fn GetTickCount64() -> u64;
    fn ExitProcess(code: u32) -> !;
}

struct Lazarus {
    surface: u64,
    /// When the event being handled happened (0: none).
    t: u64,
}

fn host(op: u32, a: u64, b: u64, c: u64) -> u64 {
    // SAFETY: the kernel checks every address it is given.
    unsafe { LzDrawHost(op, a, b, c) }
}

/// The bytes the kernel has ready (`n` of them).
fn take(n: usize) -> Option<Vec<u8>> {
    let mut v = vec![0u8; n];
    for at in (0..n).step_by(PIECE) {
        let len = PIECE.min(n - at);
        if host(op::READ, v[at..].as_mut_ptr() as u64, at as u64, len as u64) == 0 {
            return None;
        }
    }
    Some(v)
}

/// Text the kernel answers with, for calls that fill a buffer.
fn text(op: u32, room: usize) -> String {
    let mut v = vec![0u8; room];
    let n = host(op, v.as_mut_ptr() as u64, room as u64, 0) as usize;
    v.truncate(n.min(room));
    String::from_utf8_lossy(&v).into_owned()
}

impl Lazarus {
    fn open(&mut self, k: u64) -> Result<Vec<u8>, String> {
        match host(op::OPEN, k, 0, 0) {
            0 => Err(text(op::ERROR, 512)),
            n => take(n as usize).ok_or_else(|| String::from("The picture could not be read.")),
        }
    }
}

impl Host for Lazarus {
    fn list(&mut self, to: &str) -> Result<Vec<Entry>, String> {
        if host(op::FOLDER, to.as_ptr() as u64, to.len() as u64, 0) == 0 {
            return Err(text(op::ERROR, 512));
        }
        Ok(text(op::LIST, 512 << 10).lines().filter_map(Entry::from_line).collect())
    }

    fn opened(&mut self, k: usize) {
        host(op::OPENED, k as u64, 0, 0);
    }

    fn read(&mut self, k: usize) -> Result<Vec<u8>, String> {
        self.open(k as u64)
    }

    fn start(&mut self, k: usize, n: usize) -> Result<Vec<u8>, String> {
        match host(op::OPEN, k as u64, 0, 0) {
            0 => Err(text(op::ERROR, 512)),
            size => take(n.min(size as usize)).ok_or_else(|| String::from("The picture could not be read.")),
        }
    }

    fn save(&mut self, name: &str, again: bool, png: &[u8]) -> Result<(String, String), String> {
        let start = host(op::SAVE_START, name.as_ptr() as u64, name.len() as u64, again as u64 | (png.len() as u64) << 1) != 0;
        // (All of it at once: the kernel writes it straight from here.)
        if !start || host(op::SAVE_DATA, png.as_ptr() as u64, png.len() as u64, 0) == 0 {
            return Err(String::from("The file is too large to save."));
        }
        let r = text(op::SAVE_END, 1024);
        match r.strip_prefix("ok\t").and_then(|r| r.split_once('\t')) {
            Some((folder, name)) => Ok((String::from(name), String::from(folder))),
            None => Err(r),
        }
    }

    fn copy(&mut self, w: usize, h: usize, px: &[u32]) -> bool {
        host(op::COPY, w as u64, h as u64, px.as_ptr() as u64) != 0
    }

    fn paste(&mut self) -> Option<Picture> {
        let r = host(op::PASTE, 0, 0, 0);
        let (w, h) = (r as u32 as usize, (r >> 32) as usize);
        if w == 0 || h == 0 {
            return None;
        }
        let b = take(w * h * 4)?;
        Some(Picture::new(w, h, b.chunks_exact(4).map(|c| 0xFF00_0000 | u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()))
    }

    fn paste_text(&mut self) -> Option<String> {
        Some(text(op::PASTE_TEXT, 16 << 10)).filter(|t| !t.is_empty())
    }

    fn copy_text(&mut self, t: &str) {
        host(op::COPY_TEXT, t.as_ptr() as u64, t.len() as u64, 0);
    }

    fn keep(&mut self, t: &str) {
        host(op::KEEP, t.as_ptr() as u64, t.len() as u64, 0);
    }

    fn kept(&mut self) -> String {
        text(op::KEPT, 4096)
    }

    fn now(&mut self) -> u64 {
        if self.t != 0 { self.t } else { self.clock() }
    }

    fn clock(&mut self) -> u64 {
        // SAFETY: no arguments.
        unsafe { GetTickCount64() }
    }

    fn present(&mut self, a: Area) {
        let (w, h) = (a.x1 - a.x0, a.y1 - a.y0);
        // SAFETY: the kernel checks the numbers against the surface.
        unsafe { LzDrawPresent(self.surface, a.x0 as u64 | (a.y0 as u64) << 32, w as u64 | (h as u64) << 32) };
    }
}

fn event(ms: u32) -> Option<Event> {
    let mut e = Event::default();
    // SAFETY: the kernel fills one event.
    (unsafe { LzDrawEvent(&mut e, ms) } != 0).then_some(e)
}

#[unsafe(no_mangle)]
pub extern "C" fn start() -> ! {
    std::panic::set_hook(Box::new(|info| {
        let t = info.to_string();
        host(op::ERROR, t.as_ptr() as u64, t.len() as u64, 1);
        // SAFETY: ends the program.
        unsafe { ExitProcess(255) }
    }));
    // SAFETY: plain system calls; the surface and the font stay mapped until we end.
    unsafe {
        look::set(LzGuiLook() as u32);
        let screen = LzGuiScreen();
        let title = [b'D' as u16, 0];
        let id = LzGuiCreate(screen as u32, (screen >> 32) as u32, title.as_ptr());
        let (px, font) = (LzGuiBuffer(id), LzGuiFont());
        if id == 0 || px.is_null() || font.is_null() {
            ExitProcess(1);
        }
        let font_len = (font as *const u64).read() as usize;
        ui::lend(px, screen as u32 as usize * (screen >> 32) as usize, font.add(8), font_len);
        run(id)
    }
}

fn run(id: u64) -> ! {
    let mut host_ = Lazarus { surface: id, t: 0 };
    let mut app: Option<App> = None;
    let mut told = String::new();
    let mut kept: Option<Event> = None;
    loop {
        host_.t = 0;
        let wait = app.as_ref().map_or(1000, |a| a.wait(host_.now()).max(1));
        let Some(e) = kept.take().or_else(|| event(wait)) else {
            if let Some(a) = app.as_mut() {
                a.tick(&mut host_);
                if a.news() {
                    report(a, &mut told);
                }
            }
            continue;
        };
        if e.kind == EV_SIZE {
            let (w, h) = (e.x.max(1) as usize, e.y.max(1) as usize);
            // SAFETY: our own surface; the kernel refuses sizes that don't fit it.
            if unsafe { LzGuiResize(id, w as u32, h as u32) } != 0 {
                match app.as_mut() {
                    Some(a) => a.resize(w, h),
                    None => app = Some(App::new(w, h)),
                }
                if let Some(a) = app.as_mut() {
                    a.tick(&mut host_);
                    report(a, &mut told);
                }
            }
            continue;
        }
        if e.kind == EV_LOOK {
            // SAFETY: system calls; a font stays where it is until we end.
            unsafe {
                look::set(LzGuiLook() as u32);
                let font = LzGuiFont();
                if !font.is_null() {
                    ui::lend_font(font.add(8), (font as *const u64).read() as usize);
                }
            }
            if let Some(a) = app.as_mut() {
                a.redraw();
                a.tick(&mut host_);
            }
            continue;
        }
        let Some(a) = app.as_mut() else { continue };
        host_.t = e.t;
        match e.kind {
            EV_DOWN => a.down(&mut host_, e.slot, e.x, e.y),
            EV_MOVE => {
                // Everything the finger did since, then show it once.
                a.moved_quiet(&mut host_, e.slot, e.x, e.y);
                for _ in 0..24 {
                    match event(0) {
                        Some(n) if n.kind == EV_MOVE => {
                            host_.t = n.t;
                            a.moved_quiet(&mut host_, n.slot, n.x, n.y);
                        }
                        other => {
                            kept = other;
                            break;
                        }
                    }
                }
                a.settle(&mut host_);
                if a.painting() {
                    continue; // (nothing the desktop shows of us changes meanwhile)
                }
            }
            EV_UP => a.up(&mut host_, e.slot),
            // (Bit 16: a key that edits text, its code in b's low byte, Ctrl and Shift above.)
            EV_KEY if e.b & 1 << 16 != 0 => a.edit_key(&mut host_, (e.b >> 8) as u8, e.b as u8),
            EV_KEY => {
                if let Some(c) = char::from_u32(e.a as u32) {
                    // (Bit 17: the desktop types a suggested word.)
                    if e.b & 1 << 17 == 0 { a.key(&mut host_, c) } else { a.given_key(&mut host_, c) }
                }
            }
            EV_WHEEL => a.wheel(&mut host_, e.x, e.y, e.a, e.b != 0),
            EV_COMMAND => {
                if let Some(&c) = Cmd::ALL.get(e.a as usize) {
                    a.command(&mut host_, c);
                }
            }
            EV_GIVEN => match host_.open(op::GIVEN_PICTURE) {
                Ok(mut d) => {
                    let n = d.iter().position(|&b| b == b'\n').unwrap_or(0);
                    let name = String::from_utf8_lossy(&d[..n]).into_owned();
                    d.drain(..(n + 1).min(d.len()));
                    a.give(&mut host_, name, d);
                }
                Err(e) => a.failed(&mut host_, e),
            },
            EV_CANCEL => a.cancel(&mut host_),
            EV_CLOSE => a.close(&mut host_),
            _ => {}
        }
        if a.quit {
            // SAFETY: ends the program.
            unsafe { ExitProcess(0) }
        }
        report(a, &mut told);
    }
}

/// Tell the desktop what can be done now and what is where, when it changed.
fn report(a: &App, told: &mut String) {
    let now = a.report();
    if now != *told {
        host(op::REPORT, now.as_ptr() as u64, now.len() as u64, 0);
        *told = now;
    }
}
