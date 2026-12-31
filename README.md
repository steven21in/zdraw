# Draw

The paint and photo editor of Zarus OS, a from-scratch operating system in Rust for the
Microsoft Surface Go (1st generation).

![Draw's window with two strokes on a white picture](docs/draw.png)

- **Paint:** brushes with their own settings, shapes, gradients, text, palettes
- **Photo:** light, colour, curves and levels, crop, healing and cloning
- **Layers** with masks and blend modes, adjustment layers, selections
- **Files:** PNG, JPEG, BMP, OpenRaster and Photoshop
- **PDF:** read, search, highlight, write and draw on pages; turn, move, delete, merge and split them

## What you can do with it

**Draw runs only on Zarus OS.** It is a Windows program file without Windows: it gets its window,
touches and files from calls that only Zarus OS has (`LzGui...`, `LzDraw...`, listed in
`shared/apps/lzapp/src/calls.rs`).
On any PC you can build it and run its tests, which cover everything but `src/main.rs`,
`src/heap.rs` and `src/rt.rs`.

    cargo build --release                                         # target/x86_64-pc-windows-msvc/release/draw.exe
    cargo test --release --lib --target x86_64-unknown-linux-gnu  # on Linux

You need [rustup](https://rustup.rs), which fetches the right Rust by itself. No Visual Studio.

## Where things are

| | |
|---|---|
| `src/lib.rs` | the list of the parts, with a line on each |
| `src/doc.rs`, `src/doc/` | the picture: layers, strokes, undo, selections |
| `src/pdf.rs`, `src/pdf/` | PDF files: drawing pages, words, marks, writing |
| `src/ui.rs`, `src/ui/` | the window: layout, touches, keys |
| `src/main.rs` | the calls to Zarus OS; `trait Host` in `src/ui.rs` is what a port to another system has to provide |
| `shared/apps/lzapp/` | what Zarus OS and its apps agree on: calls, events, numbers and their version |
| `shared/` | files of other parts of the system that Draw uses |

Paths in comments such as `src/drawapp.rs` or `apps/bin` mean the system's own repository.

## Licence

Apache License 2.0, see [LICENSE](LICENSE). Fonts and libraries have licences of their own, see
[NOTICE](NOTICE).
