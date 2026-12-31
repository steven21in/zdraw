//! Draw's engine and window contents, without anything that needs Zarus OS: the
//! same code runs in the tests on a PC.
//!
//! - `doc`: the picture: layers and masks in 256x256 tiles, strokes, undo, the flattened
//!   picture and its smaller copies for zooming out
//! - `blend`: how layers mix; `adjust`: layers that change the colours below them
//! - `heal`: filling a blemish from its surroundings
//! - `text`: letters for the picture, from typeface outlines
//! - `raster`: crop, turn, mirror, resize
//! - `view`: showing a part of it at any zoom
//! - `brush`: from finger points to dabs
//! - `file`: PNG, JPEG and BMP; `ora`: files that keep the layers
//! - `field`: text boxes and their keys (src/field.rs, shared with the desktop)
//! - `paint`: shapes, text and icons for the window
//! - `pdf`: PDF files: their pages, words and marks, and writing new ones
//! - `ui`: the window itself: layout, touches, keys
#![cfg_attr(not(test), no_std)]
extern crate alloc;

pub mod adjust;
pub mod blend;
pub mod brush;
pub mod doc;
pub mod file;
// The text box every part of Zarus OS uses.
#[path = "../shared/src/field.rs"]
pub mod field;
pub mod heal;
pub mod icc;
#[path = "../shared/apps/browser/src/look.rs"]
pub mod look;
pub mod ora;
pub mod paint;
pub mod pdf;
pub mod psd;
pub mod raster;
pub mod text;
pub mod ui;
pub mod view;
