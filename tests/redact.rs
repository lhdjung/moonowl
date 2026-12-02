//! Redaction: an area blacked out is gone from the file, not only covered,
//! and the page's other words can still be found.

use moonowl::render::{self, Rect};

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("moonowl-redact-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory to write in");
    dir
}

/// The box of the first `word` on page `page` (one-based) of `path`, in
/// the page's own points.
fn box_of(path: &str, page: usize, word: &str) -> Rect {
    let text = render::open(path).expect("opens").text_of(page - 1);
    let said: String = text.chars.iter().collect();
    let from = said.find(word).expect("the word is on the page");
    let from = said[..from].chars().count();
    let glyphs: Vec<Rect> = (from..from + word.chars().count())
        .map(|at| text.glyph(at))
        .collect();
    let left = glyphs.iter().map(|g| g.left).fold(f64::MAX, f64::min);
    let top = glyphs.iter().map(|g| g.top).fold(f64::MAX, f64::min);
    let right = glyphs
        .iter()
        .map(|g| g.left + g.width)
        .fold(f64::MIN, f64::max);
    let bottom = glyphs
        .iter()
        .map(|g| g.top + g.height)
        .fold(f64::MIN, f64::max);
    Rect {
        left,
        top,
        width: right - left,
        height: bottom - top,
    }
}

/// Every byte of the file with its streams decompressed, in lower case.
fn every_byte(path: &str) -> String {
    let mut document = lopdf::Document::load(path).expect("lopdf reads it");
    document.decompress();
    let mut bytes = Vec::new();
    document.save_to(&mut bytes).expect("written");
    String::from_utf8_lossy(&bytes).to_lowercase()
}

/// `word` anywhere in `bytes`: as it is, as hex, or as UTF-16 hex.
fn holds(bytes: &str, word: &str) -> bool {
    let hex: String = word.bytes().map(|b| format!("{b:02x}")).collect();
    let wide: String = word.bytes().map(|b| format!("00{b:02x}")).collect();
    bytes.contains(word) || bytes.contains(&hex) || bytes.contains(&wide)
}

#[test]
fn a_redacted_word_is_gone_from_the_file_and_the_rest_stays() {
    let dir = scratch("word");
    let from = dir.join("prose.pdf");
    std::fs::copy(moonowl::fixture::prose_pdf(), &from).expect("a copy");
    let from = from.to_str().unwrap().to_string();
    let area = box_of(&from, 2, "look");
    // A note in the area, whose words are in the file and not on the page.
    moonowl::markup::add_pinned(&from, 2, (area.left, area.top), "closer", "Reader")
        .expect("a note");
    assert!(holds(&every_byte(&from), "look") && holds(&every_byte(&from), "closer"));

    let to = dir.join("redacted.pdf");
    let to = to.to_str().unwrap();
    let redacted = moonowl::redact::copy(&from, &[(2, area)], to).expect("redacted");
    assert_eq!(redacted, 1);

    let bytes = every_byte(to);
    assert!(!holds(&bytes, "look"), "the word is nowhere in the file");
    assert!(!holds(&bytes, "closer"), "nor the note that was over it");

    let copy = render::open(to).expect("the copy opens");
    let page: String = copy.text_of(1).chars.iter().collect();
    assert!(
        page.contains("Nothing") && page.contains("for") && !page.contains("look"),
        "the other words are still there: {page:?}"
    );
    assert!(copy.notes_of(1).is_empty());
    let other: String = copy.text_of(2).chars.iter().collect();
    assert!(
        other.contains("needle"),
        "a page with nothing to black out is left as it was"
    );

    // The area is black, and the paper beside it is not.
    let size = copy.size_of(1);
    let (wide, high) = (size.width as u32, size.height as u32);
    let drawn = copy
        .render_owned(1, wide, high, moonowl::layout::View::WHOLE)
        .expect("drawn");
    let pixel = |x: f64, y: f64| {
        let at = (y as usize * wide as usize + x as usize) * 4;
        drawn.bgra[at..at + 3].to_vec()
    };
    let middle = (area.left + area.width / 2.0, area.top + area.height / 2.0);
    assert_eq!(pixel(middle.0, middle.1), [0, 0, 0]);
    assert_eq!(
        pixel(middle.0, area.top + area.height + 40.0),
        [255, 255, 255]
    );
}

#[test]
fn a_copy_is_never_written_over_a_file() {
    let dir = scratch("over");
    let to = dir.join("there.pdf");
    std::fs::write(&to, b"keep me").unwrap();
    let from = moonowl::fixture::prose_pdf();
    let area = box_of(&from, 2, "look");
    assert!(moonowl::redact::copy(&from, &[(2, area)], to.to_str().unwrap()).is_err());
    assert_eq!(std::fs::read(&to).unwrap(), b"keep me");
}

use moonowl::harness::{Options, Reader};

/// "Redact…" boxes areas with a drag, and "Save redacted copy…" writes the
/// copy and leaves the document as it was. Escape puts the boxes away.
#[test]
fn redact_boxes_areas_and_saves_a_copy() {
    let dir = scratch("window");
    let from = dir.join("prose.pdf");
    std::fs::copy(moonowl::fixture::prose_pdf(), &from).expect("a copy");
    let from = from.to_str().unwrap().to_string();
    let before = std::fs::read(&from).unwrap();
    let to = dir.join("prose redacted.pdf");
    let to = to.to_str().unwrap().to_string();
    let mut reader = Reader::open_with(
        &from,
        Options {
            chooses: vec![vec![to.clone()]],
            ..Options::default()
        },
    );
    reader.right_click_on_page(1, (0.5, 0.5));
    reader.click(".menu.context [data-item='redact']");
    assert!(
        reader.harness.query(".draw-redact").is_none(),
        "nothing to save yet"
    );
    reader.sweep_page(1, (0.05, 0.09), (0.6, 0.13));
    assert!(
        reader.harness.query(".ink .redaction").is_some(),
        "the box is shown"
    );
    reader.click(".draw-redact");
    reader.settle();

    assert_eq!(
        reader.dialogs().pop().map(|(_, suggested)| suggested),
        Some(Some(
            dir.join("prose-redacted.pdf").to_str().unwrap().to_string()
        ))
    );
    assert!(
        reader.harness.query(".draw-bar").is_none(),
        "{}",
        reader.state().notice
    );
    assert_eq!(
        reader.state().notice,
        "Saved a copy with 1 page redacted as prose redacted.pdf.Open"
    );
    assert_eq!(
        std::fs::read(&from).unwrap(),
        before,
        "the document is untouched"
    );
    let page: String = render::open(&to)
        .expect("opens")
        .text_of(0)
        .chars
        .iter()
        .collect();
    assert!(!page.contains("needle"), "{page:?}");

    reader.right_click_on_page(1, (0.5, 0.5));
    reader.click(".menu.context [data-item='redact']");
    reader.sweep_page(1, (0.05, 0.09), (0.6, 0.13));
    reader.press("Escape");
    assert!(reader.harness.query(".draw-bar").is_none());
    assert!(reader.harness.query(".ink").is_none());
}
