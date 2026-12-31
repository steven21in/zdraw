use crate::doc::Doc;
use crate::pdf::*;
use crate::text::{Align, Text};
use alloc::string::String;
use alloc::vec::Vec;

const THREE: &[u8] = include_bytes!("../../tests/pdf/three.pdf");
const LOCKED: &[u8] = include_bytes!("../../tests/pdf/locked.pdf");

fn three() -> Book {
    Book::open(THREE.to_vec(), "").unwrap()
}

/// The colour in the middle of what lies at (x, y) points of a page drawn as it is.
fn colour(b: &Book, k: usize, turn: u8, x: f32, y: f32) -> u32 {
    let (w, h) = turned(b.size(k), turn);
    b.draw(k, turn, w as usize, h as usize)[y as usize * w as usize + x as usize]
}

fn keep(name: &str, d: &[u8]) {
    // (To look at with other readers: DRAW_KEEP=folder.)
    if let Ok(to) = std::env::var("DRAW_KEEP") {
        std::fs::write(std::format!("{to}/{name}"), d).unwrap();
    }
}

fn leaves(b: &Book) -> Vec<Leaf<'_>> {
    (0..b.pages()).map(|page| Leaf { book: b, page, turn: 0, marks: &[] }).collect()
}

fn marks() -> Vec<Mark> {
    let text = Text { words: String::from("Seen by me\nand \u{e4}"), face: 1, bold: false, align: Align::Left, size: 30.0, color: 0x0000FF, x: 60.0, y: 330.0 };
    alloc::vec![
        Mark::Ink { color: 0xFF0000, width: 4.0, lines: alloc::vec![alloc::vec![(20.0, 20.0), (120.0, 20.0), (120.0, 60.0)], alloc::vec![(200.0, 40.0)]] },
        Mark::Light { color: 0xFFFF00, boxes: alloc::vec![[50.0, 80.0, 220.0, 108.0]] },
        Mark::Words { text, turn: 0 },
    ]
}

#[test]
fn reads_and_draws() {
    let b = three();
    assert_eq!((b.pages(), b.size(0), b.size(1), b.ours), (3, (400.0, 600.0), (600.0, 400.0), false));
    assert_eq!(b.title().as_deref(), Some("Three pages"));
    assert_eq!((colour(&b, 0, 0, 200.0, 400.0), colour(&b, 0, 0, 5.0, 5.0)), (0xFF0000, 0xFFFFFF));
    // Turned: what was near the bottom is at the left now.
    assert_eq!((colour(&b, 0, 1, 200.0, 200.0), colour(&b, 0, 1, 500.0, 200.0)), (0xFF0000, 0xFFFFFF));
    let s = small(THREE, 100, 100).unwrap();
    assert_eq!((s.w, s.h), (66, 100));
}

#[test]
fn turns_go_there_and_back() {
    let size = (400.0, 600.0);
    for t in 0..4 {
        let p = unturn(size, t, turn(size, t, (30.0, 70.0)));
        assert_eq!(p, (30.0, 70.0), "{t}");
    }
    assert_eq!(turn(size, 1, (0.0, 0.0)), (600.0, 0.0));
}

#[test]
fn words_and_links() {
    let b = three();
    let w = b.words(0);
    let all = w.text(0..w.letters.len());
    assert!(all.starts_with("This is page 1\nThe quick brown fox jumps\nover the lazy dog."), "{all}");
    let f = w.find("JUMPS OVER");
    assert_eq!(f.len(), 1);
    assert_eq!(w.boxes(f[0].clone()).len(), 2);
    let quick = w.find("quick")[0].clone();
    let r = w.boxes(quick.clone())[0];
    assert!((r[0] - 73.0).abs() < 3.0 && r[1] > 125.0 && r[3] < 146.0, "{r:?}");
    assert_eq!(w.word(w.letter(r[0] + 4.0, r[1] + 5.0, 5.0).unwrap()), quick);
    // On a page that lies on its side the words run downwards.
    let r = b.words(1);
    let r = r.boxes(r.find("This")[0].clone())[0];
    assert!(r[3] - r[1] > 30.0 && r[2] - r[0] < 30.0, "{r:?}");
    assert!(matches!(b.link(0, 60.0, 270.0), Some(Link::Page(2))));
    assert!(matches!(b.link(0, 250.0, 270.0), Some(Link::Out(u)) if u == "https://example.org/"));
    assert!(b.link(0, 10.0, 10.0).is_none());
}

#[test]
fn locked_files() {
    assert_eq!(Book::open(LOCKED.to_vec(), "").err(), Some(Trouble::Locked));
    assert_eq!(Book::open(LOCKED.to_vec(), "wrong").err(), Some(Trouble::Locked));
    let b = Book::open(LOCKED.to_vec(), "secret").unwrap();
    assert!(b.locked);
    let d = write(&leaves(&b), Some(&b));
    keep("unlocked.pdf", &d);
    let c = Book::open(d, "").unwrap();
    assert_eq!(c.words(0).find("quick").len(), 1);
    assert_eq!(c.title().as_deref(), Some("Three pages"));
}

#[test]
fn damaged_files() {
    assert!(matches!(Book::open(b"%PDF-1.4 nothing".to_vec(), ""), Err(Trouble::Bad(_))));
    for cut in [10, 700, 2000, THREE.len() / 2, THREE.len() - 40] {
        if let Ok(b) = Book::open(THREE[..cut].to_vec(), "") {
            b.draw(0, 0, 40, 60);
            let _ = write(&leaves(&b), Some(&b));
        }
    }
}

#[test]
fn pages_in_a_new_order() {
    let (a, b) = (three(), three());
    let l = [
        Leaf { book: &a, page: 2, turn: 0, marks: &[] },
        Leaf { book: &b, page: 0, turn: 1, marks: &[] },
        Leaf { book: &a, page: 0, turn: 0, marks: &[] },
        Leaf { book: &a, page: 1, turn: 3, marks: &[] },
    ];
    let d = write(&l, Some(&a));
    keep("order.pdf", &d);
    let c = Book::open(d, "").unwrap();
    assert!(c.ours);
    assert_eq!((0..4).map(|k| c.size(k)).collect::<Vec<_>>(), [(400.0, 600.0), (600.0, 400.0), (400.0, 600.0), (400.0, 600.0)]);
    for (k, n) in [3, 1, 1, 2].iter().enumerate() {
        assert_eq!(c.words(k).find(&std::format!("page {n}")).len(), 1, "{k}");
    }
    assert_eq!(colour(&c, 0, 0, 200.0, 400.0), 0x0000FF);
    // The link still leads to what was page 3.
    assert!(matches!(c.link(2, 60.0, 270.0), Some(Link::Page(0))));
    // Taken out: nothing of the other pages is left.
    let one = write(&l[1..2], None);
    keep("one.pdf", &one);
    let one = Book::open(one, "").unwrap();
    assert_eq!(one.pages(), 1);
    assert_eq!((one.title(), one.link(0, 60.0, 270.0).is_none()), (None, true));
}

#[test]
fn marks_stay_and_can_be_changed_again() {
    let b = three();
    let m = marks();
    let m2 = alloc::vec![Mark::Words { text: match &m[2] { Mark::Words { text, .. } => text.clone(), _ => unreachable!() }, turn: 1 }];
    let l = [Leaf { book: &b, page: 0, turn: 0, marks: &m }, Leaf { book: &b, page: 1, turn: 1, marks: &m }, Leaf { book: &b, page: 2, turn: 1, marks: &m2 }];
    let d = write(&l, Some(&b));
    keep("marks.pdf", &d);
    // Drawn by the annotation as Draw draws the mark itself.
    let c = Book::open(d.clone(), "").unwrap();
    for (k, leaf) in l.iter().enumerate() {
        let size = c.size(k);
        let (w, h) = (size.0 as usize * 2, size.1 as usize * 2);
        let file = c.draw(k, 0, w, h);
        let mut own = b.draw(leaf.page, leaf.turn, w, h);
        let plain = own.clone();
        paint(leaf.marks, &mut own, w, b.size(leaf.page), leaf.turn);
        let far = |a: u32, b: u32| (0..3).any(|i| ((a >> (i * 8) & 255) as i32 - (b >> (i * 8) & 255) as i32).abs() > 100);
        let off = file.iter().zip(&own).filter(|p| far(*p.0, *p.1)).count();
        let drawn = own.iter().zip(&plain).filter(|p| p.0 != p.1).count();
        assert!(off < 60 && drawn > 1500, "page {k}: {off} of {drawn} differ");
    }
    let (e, back) = open(d, "").unwrap();
    assert_eq!(back[0], m);
    assert_eq!(back[2], alloc::vec![m2[0].turned((400.0, 600.0), 1)]);
    assert_eq!(e.draw(0, 0, 400, 600), b.draw(0, 0, 400, 600));
    assert_eq!(e.words(0).find("quick").len(), 1);
}

#[test]
fn marks_there_and_back_as_text() {
    for m in marks() {
        assert_eq!(Mark::from_file(&m.to_file()), Some(m));
    }
    for t in ["", "i", "i ff0000 2 1", "i zz 2 1,1", "l ff0000 1,2,3", "t 5 x", "l ffffff 1,2,nan,4", "x 1 2"] {
        assert_eq!(Mark::from_file(t), None, "{t}");
    }
}

#[test]
fn hits() {
    let (m, size) = (marks(), (400.0, 600.0));
    assert!(m[0].hit(size, (70.0, 24.0), 3.0) && !m[0].hit(size, (70.0, 40.0), 3.0));
    assert!(m[1].hit(size, (60.0, 90.0), 0.0) && !m[1].hit(size, (300.0, 90.0), 5.0));
    assert!(m[2].hit(size, (80.0, 350.0), 0.0));
}

#[test]
fn a_picture_becomes_a_page() {
    let mut px = alloc::vec![0xFF20_8040u32; 1200 * 800];
    px[..1200 * 100].fill(0xFFFF_FFFF);
    let d = picture(&Doc::from_pixels(1200, 800, &px)).unwrap();
    keep("picture.pdf", &d);
    assert!(d.len() < 20_000, "{}", d.len());
    let b = Book::open(d, "").unwrap();
    assert_eq!(b.pages(), 1);
    assert!((b.size(0).0 - 842.0).abs() < 0.01);
    assert_eq!((colour(&b, 0, 0, 400.0, 300.0), colour(&b, 0, 0, 400.0, 30.0)), (0x208040, 0xFFFFFF));
}

/// How long opening, a page and a search take: DRAW_PDF=FILE cargo test --release speed_pdf -- --ignored --nocapture
#[test]
#[ignore = "timing, run by hand"]
fn speed_pdf() {
    let d = std::fs::read(std::env::var("DRAW_PDF").unwrap()).unwrap();
    let t = std::time::Instant::now();
    let (b, _) = open(d, "").ok().unwrap();
    println!("open {:?}, {} pages", t.elapsed(), b.pages());
    for k in 0..b.pages().min(4) {
        let t = std::time::Instant::now();
        let (w, h) = fitted(b.size(k), 1300, 1840);
        b.draw(k, 0, w, h);
        let page = t.elapsed();
        let t = std::time::Instant::now();
        b.draw(k, 0, w / 8, h / 8);
        let small = t.elapsed();
        let t = std::time::Instant::now();
        println!("page {k}: {page:?}, small {small:?}, words {} {:?}", b.words(k).find("fox").len(), t.elapsed());
    }
    let t = std::time::Instant::now();
    let leaves: Vec<Leaf> = (0..b.pages()).map(|k| Leaf { book: &b, page: k, turn: 0, marks: &[] }).collect();
    println!("write {} bytes {:?}", write(&leaves, Some(&b)).len(), t.elapsed());
}
