use super::super::tests::*;
use super::*;

const THREE: &[u8] = include_bytes!("../../tests/pdf/three.pdf");
const LOCKED: &[u8] = include_bytes!("../../tests/pdf/locked.pdf");

fn p(a: P) -> Act {
    Act::Pdf(a)
}

/// Let it draw, search and roll on until there is nothing left to do.
fn rest(a: &mut App, f: &mut Fake) {
    for _ in 0..400 {
        if a.pdf_wait().is_none() {
            return;
        }
        f.t += 8;
        a.tick(f);
    }
    panic!("never rests");
}

fn line(a: &App, what: &str) -> String {
    a.report().lines().find_map(|l| l.strip_prefix(what)).unwrap_or("-").into()
}

fn opened(w: usize, h: usize) -> (App, Fake, std::sync::MutexGuard<'static, ()>) {
    let (mut a, mut f, g) = start(w, h);
    a.give(&mut f, "Report.pdf".into(), THREE.to_vec());
    rest(&mut a, &mut f);
    (a, f, g)
}

/// The window's place of (x, y) points on page `k`.
fn on(a: &App, k: usize, x: f32, y: f32) -> (i32, i32) {
    let r = a.pdf.as_ref().unwrap();
    let q = r.rects(a.stage())[k];
    (q.x + (x * r.zoom) as i32, q.y + (y * r.zoom) as i32)
}

fn touch(a: &mut App, f: &mut Fake, (x, y): (i32, i32)) {
    a.down(f, 0, x, y);
    f.t += 60;
    a.up(f, 0);
    f.t += 500;
}

#[test]
fn reading() {
    let (mut a, mut f, _g) = opened(1700, 1040);
    assert_eq!((line(&a, "pages "), line(&a, "page "), line(&a, "file ")), ("3".into(), "1".into(), "0 1".into()));
    shot(&a, "pdf-1-read");
    // A finger moves the pages, and they roll on.
    let s = a.stage();
    let (x, y) = (s.x + 400, s.y + 800);
    a.down(&mut f, 0, x, y);
    for i in 1..=10 {
        f.t += 8;
        a.moved(&mut f, 0, x, y - i * 30);
    }
    let y0 = a.pdf.as_ref().unwrap().y;
    a.up(&mut f, 0);
    rest(&mut a, &mut f);
    let y1 = a.pdf.as_ref().unwrap().y;
    assert!(y0 > 250.0 && y1 > y0 + 200.0, "{y0} {y1}");
    // To page 3 by its small picture, back to 1 by keys.
    tap(&mut a, &mut f, p(P::Thumb(2)));
    assert_eq!(line(&a, "page "), "3");
    a.key(&mut f, '\u{2190}');
    a.key(&mut f, '\u{2190}');
    a.key(&mut f, '\u{2190}');
    assert_eq!(line(&a, "page "), "1");
    // A link.
    let at = on(&a, 0, 60.0, 270.0);
    touch(&mut a, &mut f, at);
    assert_eq!(line(&a, "page "), "3");
    a.key(&mut f, '\u{2190}');
    a.key(&mut f, '\u{2190}');
    let at = on(&a, 0, 250.0, 270.0);
    touch(&mut a, &mut f, at);
    assert_eq!(f.text, "https://example.org/");
    // Two fingers zoom in at their place.
    let z = a.pdf.as_ref().unwrap().zoom;
    a.down(&mut f, 0, s.x + 400, s.y + 400);
    a.down(&mut f, 1, s.x + 600, s.y + 400);
    for i in 1..=20 {
        f.t += 8;
        a.moved(&mut f, 1, s.x + 600 + i * 10, s.y + 400);
    }
    a.up(&mut f, 0);
    a.up(&mut f, 1);
    assert!((a.pdf.as_ref().unwrap().zoom / z - 2.0).abs() < 0.1);
    a.close(&mut f);
    assert!(a.quit);
}

#[test]
fn finding_and_copying() {
    let (mut a, mut f, _g) = opened(1700, 1040);
    a.command(&mut f, Cmd::Find);
    for c in "page 3".chars() {
        a.key(&mut f, c);
    }
    rest(&mut a, &mut f);
    // ("To page 3" on page 1, and page 3 itself.)
    assert_eq!(line(&a, "find "), "1 of 2");
    shot(&a, "pdf-2-find");
    a.key(&mut f, '\r');
    assert_eq!((line(&a, "find "), line(&a, "page ")), ("2 of 2".into(), "3".into()));
    a.key(&mut f, '\u{1b}');
    assert_eq!(line(&a, "find "), "-");
    a.key(&mut f, 's');
    a.command(&mut f, Cmd::Fit);
    let (u, v) = (on(&a, 2, 52.0, 135.0), on(&a, 2, 130.0, 151.0));
    stroke(&mut a, &mut f, &[u, v]);
    rest(&mut a, &mut f);
    shot(&a, "pdf-3-select");
    a.command(&mut f, Cmd::Copy);
    assert_eq!(f.text, "The quick brown fox jumps\nover the lazy dog");
    tap(&mut a, &mut f, p(P::Light));
    assert_eq!((line(&a, "marks "), line(&a, "dirty ")), ("1".into(), "1".into()));
}

#[test]
fn marking_saving_and_opening_again() {
    let (mut a, mut f, _g) = opened(1700, 1040);
    tap(&mut a, &mut f, p(P::Tool(T::Pen)));
    let (u, v, w) = (on(&a, 0, 250.0, 150.0), on(&a, 0, 350.0, 200.0), on(&a, 0, 300.0, 100.0));
    stroke(&mut a, &mut f, &[u, v, w]);
    tap(&mut a, &mut f, p(P::Tool(T::Light)));
    let (u, v) = (on(&a, 0, 52.0, 90.0), on(&a, 0, 200.0, 95.0));
    stroke(&mut a, &mut f, &[u, v]);
    tap(&mut a, &mut f, p(P::Tool(T::Text)));
    let at = on(&a, 0, 230.0, 60.0);
    touch(&mut a, &mut f, at);
    assert_eq!(line(&a, "typing "), "1");
    shot(&a, "pdf-4-type");
    for c in ['h', 'e', 'y'] {
        a.key(&mut f, c);
    }
    rest(&mut a, &mut f);
    tap(&mut a, &mut f, p(P::TypeDone));
    rest(&mut a, &mut f);
    shot(&a, "pdf-5-marked");
    assert_eq!(line(&a, "marks "), "3");
    // What is painted on the pictures right away is what drawing anew gives.
    let r = a.pdf.as_mut().unwrap();
    let old: Vec<u32> = r.shots.iter().filter(|s| s.of.page == 0).flat_map(|s| s.px.clone()).collect();
    let sizes: Vec<_> = r.shots.iter().filter(|s| s.of.page == 0).map(|s| (s.w, s.h)).collect();
    sizes.iter().for_each(|&(w, h)| r.render(0, w, h));
    assert!(old == r.shots.iter().filter(|s| s.of.page == 0).flat_map(|s| s.px.clone()).collect::<Vec<_>>());
    // Undo and redo, one mark at a time.
    tap(&mut a, &mut f, Act::Undo);
    assert_eq!(line(&a, "marks "), "2");
    tap(&mut a, &mut f, Act::Redo);
    tap(&mut a, &mut f, Act::Save);
    assert_eq!(f.saved.last().map(|s| (s.0.as_str(), s.1)), Some(("Report edited.pdf", false)));
    assert_eq!(line(&a, "dirty "), "0");
    tap(&mut a, &mut f, Act::Save);
    assert_eq!(f.saved.last().map(|s| (s.0.as_str(), s.1)), Some(("Report edited.pdf", true)));
    let d = f.last.clone();
    a.give(&mut f, "Report edited.pdf".into(), d);
    rest(&mut a, &mut f);
    assert_eq!(line(&a, "marks "), "3");
    // Words can be changed again, moved, and rubbed out.
    tap(&mut a, &mut f, p(P::Tool(T::Text)));
    let at = on(&a, 0, 235.0, 62.0);
    touch(&mut a, &mut f, at);
    a.key(&mut f, '!');
    a.key(&mut f, '\u{1b}');
    let words = |a: &App| a.pdf.as_ref().unwrap().items[0].marks.iter().find_map(|m| if let Mark::Words { text, .. } = m { Some((text.words.clone(), text.x)) } else { None }).unwrap();
    let was = words(&a);
    assert!(was.0.contains('!') && was.0.to_lowercase().contains("hey") || was.0.len() == 4, "{was:?}");
    let to = on(&a, 0, 135.0, 162.0);
    stroke(&mut a, &mut f, &[at, to]);
    assert!((words(&a).1 - was.1 + 100.0).abs() < 2.0);
    tap(&mut a, &mut f, p(P::Tool(T::Rub)));
    let (u, v) = (on(&a, 0, 330.0, 220.0), on(&a, 0, 330.0, 100.0));
    stroke(&mut a, &mut f, &[u, v]);
    assert_eq!(line(&a, "marks "), "2");
    tap(&mut a, &mut f, Act::Undo);
    assert_eq!(line(&a, "marks "), "3");
}

#[test]
fn pages() {
    let (mut a, mut f, _g) = opened(1700, 1040);
    tap(&mut a, &mut f, p(P::Pages(true)));
    rest(&mut a, &mut f);
    tap(&mut a, &mut f, p(P::Cell(0)));
    shot(&a, "pdf-6-pages");
    tap(&mut a, &mut f, p(P::Turn(true)));
    // Dragging the chosen one behind the last.
    let (u, v) = (at(&a, p(P::Cell(0))), at(&a, p(P::Cell(2))));
    a.down(&mut f, 0, u.0, u.1);
    for i in 1..=10 {
        f.t += 8;
        a.moved(&mut f, 0, u.0 + (v.0 + 60 - u.0) * i / 10, u.1);
    }
    shot(&a, "pdf-7-drag");
    a.up(&mut f, 0);
    let order = |a: &App| a.pdf.as_ref().unwrap().items.iter().map(|i| (i.page, i.turn)).collect::<Vec<_>>();
    assert_eq!(order(&a), [(1, 0), (2, 0), (0, 1)]);
    tap(&mut a, &mut f, p(P::Shift(false)));
    assert_eq!(order(&a), [(1, 0), (0, 1), (2, 0)]);
    tap(&mut a, &mut f, p(P::Shift(true)));
    assert_eq!(order(&a), [(1, 0), (2, 0), (0, 1)]);
    // One page as a file of its own.
    tap(&mut a, &mut f, p(P::Extract));
    assert_eq!(f.saved.last().unwrap().0, "Report page 3.pdf");
    assert_eq!(Book::open(f.last.clone(), "").unwrap().size(0), (600.0, 400.0));
    tap(&mut a, &mut f, p(P::Delete));
    assert_eq!(order(&a), [(1, 0), (2, 0)]);
    // A picture after the first page.
    tap(&mut a, &mut f, p(P::Cell(0)));
    tap(&mut a, &mut f, p(P::Add));
    assert_eq!(a.sheet_name(), "open");
    shot(&a, "pdf-8-add");
    tap(&mut a, &mut f, Act::Row(3));
    tap(&mut a, &mut f, Act::OpenChosen);
    rest(&mut a, &mut f);
    assert_eq!(line(&a, "pages "), "3");
    // And another PDF after that one.
    f.photo = THREE.to_vec();
    tap(&mut a, &mut f, p(P::Add));
    tap(&mut a, &mut f, Act::Row(3));
    tap(&mut a, &mut f, Act::OpenChosen);
    rest(&mut a, &mut f);
    assert_eq!((line(&a, "pages "), line(&a, "chosen ")), ("6".into(), "3".into()));
    f.t += 9000;
    a.tick(&mut f);
    shot(&a, "pdf-9-added");
    // Unsaved: asked, saved, and all of it is there.
    a.close(&mut f);
    assert_eq!(a.sheet_name(), "unsaved");
    tap(&mut a, &mut f, Act::SheetSave);
    assert!(a.quit);
    let b = Book::open(f.last.clone(), "").unwrap();
    assert_eq!(b.pages(), 6);
    assert!([0, 2, 3, 4, 5].iter().zip([2, 1, 2, 3, 3]).all(|(&k, n)| !b.words(k).find(&format!("page {n}")).is_empty()));
}

#[test]
fn all_pages_stay_or_one() {
    let (mut a, mut f, _g) = opened(1300, 900);
    tap(&mut a, &mut f, p(P::Pages(true)));
    tap(&mut a, &mut f, p(P::Turn(true)));
    assert!(a.toast.is_some() && line(&a, "dirty ") == "0");
    tap(&mut a, &mut f, p(P::All));
    tap(&mut a, &mut f, p(P::Delete));
    assert_eq!(line(&a, "pages "), "3");
    // A page to paint on.
    tap(&mut a, &mut f, p(P::All));
    tap(&mut a, &mut f, p(P::Cell(1)));
    tap(&mut a, &mut f, p(P::ToPicture));
    assert!(a.pdf.is_none() && a.doc.w > a.doc.h && a.name == "Report page 2");
    shot(&a, "pdf-10-picture");
    // And a drawing as a PDF, opened and saved over.
    tap(&mut a, &mut f, Act::Save);
    shot(&a, "pdf-11-save-as");
    tap(&mut a, &mut f, Act::SavePdf);
    assert_eq!(f.saved.last().unwrap().0, "Report page 2.pdf");
    let d = f.last.clone();
    a.give(&mut f, "Report page 2.pdf".into(), d);
    assert_eq!(line(&a, "pages "), "1");
}

#[test]
fn passwords() {
    let (mut a, mut f, _g) = start(1300, 900);
    a.give(&mut f, "Secret.pdf".into(), LOCKED.to_vec());
    assert_eq!(a.sheet_name(), "password");
    shot(&a, "pdf-12-locked");
    // On the window's own keys: a wrong one, then the right one.
    tap(&mut a, &mut f, Act::Key(b'x'));
    tap(&mut a, &mut f, p(P::Unlock));
    assert_eq!(a.sheet_name(), "password");
    shot(&a, "pdf-13-wrong");
    for c in "secret".chars() {
        a.key(&mut f, c);
    }
    a.key(&mut f, '\r');
    rest(&mut a, &mut f);
    assert_eq!((a.sheet_name(), line(&a, "pages ").as_str()), ("none", "3"));
    // Leaving it.
    a.give(&mut f, "Secret.pdf".into(), LOCKED.to_vec());
    a.key(&mut f, '\u{1b}');
    assert_eq!((a.sheet_name(), a.locked.is_none()), ("none", true));
}

#[test]
fn small_windows() {
    for (w, h) in [(900, 640), (640, 500), (420, 700)] {
        let (mut a, mut f, _g) = opened(w, h);
        shot(&a, &format!("pdf-small-{w}"));
        for t in [T::Select, T::Pen, T::Text] {
            tap(&mut a, &mut f, p(P::Tool(t)));
        }
        shot(&a, &format!("pdf-small-{w}-text"));
        a.act(&mut f, p(P::Pages(true)));
        rest(&mut a, &mut f);
        shot(&a, &format!("pdf-small-{w}-pages"));
        a.resize(1700, 1000.min(w * h / 1700).max(1));
    }
}
