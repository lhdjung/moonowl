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
    let redacted =
        moonowl::redact::copy(&from, render::stamp_of(&from), &[(2, area)], to).expect("redacted");
    assert_eq!((redacted.pages, redacted.hidden), (1, false));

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

/// A note in an area is taken out of the file even where an action names
/// it, as one that hides it when the document opens does.
#[test]
fn a_note_an_action_names_goes_with_its_area() {
    let dir = scratch("named-note");
    let from = dir.join("prose.pdf");
    std::fs::copy(moonowl::fixture::prose_pdf(), &from).expect("a copy");
    let from = from.to_str().unwrap().to_string();
    let area = box_of(&from, 2, "look");
    moonowl::markup::add_pinned(&from, 2, (area.left, area.top), "closer", "Reader")
        .expect("a note");
    let mut document = lopdf::Document::load(&from).expect("reads");
    let second = document.get_pages()[&2];
    let note = (document.get_dictionary(second).unwrap())
        .get(b"Annots")
        .and_then(|listed| document.dereference(listed))
        .and_then(|(_, listed)| listed.as_array())
        .unwrap()[0]
        .as_reference()
        .unwrap();
    let hide = lopdf::dictionary! { "S" => "Hide", "T" => note };
    document.catalog_mut().unwrap().set("OpenAction", hide);
    document.save(&from).expect("written");

    let to = dir.join("redacted.pdf");
    let to = to.to_str().unwrap();
    moonowl::redact::copy(&from, render::stamp_of(&from), &[(2, area)], to).expect("redacted");
    assert!(!holds(&every_byte(to), "closer"));
}

/// A page that shares its content stream with a redacted page keeps its
/// words: only the redacted page's content is written anew.
#[test]
fn a_page_sharing_the_content_of_a_redacted_page_keeps_it() {
    let dir = scratch("shared-content");
    let mut document = lopdf::Document::load(moonowl::fixture::prose_pdf()).expect("reads");
    let pages = document.get_pages();
    let (second, third) = (pages[&2], pages[&3]);
    let content = document
        .get_dictionary(second)
        .unwrap()
        .get(b"Contents")
        .unwrap()
        .clone();
    let resources = document
        .get_dictionary(second)
        .unwrap()
        .get(b"Resources")
        .ok()
        .cloned();
    let page = document.get_dictionary_mut(third).unwrap();
    page.set("Contents", content);
    if let Some(resources) = resources {
        page.set("Resources", resources);
    }
    let from = dir.join("shared.pdf");
    document.save(&from).expect("written");
    let from = from.to_str().unwrap().to_string();
    let area = box_of(&from, 2, "look");
    let to = dir.join("redacted.pdf");
    let to = to.to_str().unwrap();
    moonowl::redact::copy(&from, render::stamp_of(&from), &[(2, area)], to).expect("redacted");
    let copy = render::open(to).expect("the copy opens");
    let third: String = copy.text_of(2).chars.iter().collect();
    assert!(
        third.contains("look") && third.contains("Nothing"),
        "the page that was not redacted is as it was: {third:?}"
    );
    let second: String = copy.text_of(1).chars.iter().collect();
    assert!(!second.contains("look"), "{second:?}");
}

/// A content stream pdfium makes nothing of is not rewritten, and would
/// stay on the redacted page as it was: the copy is refused if it draws.
#[test]
fn a_page_with_content_pdfium_does_not_draw_refuses_the_copy() {
    let dir = scratch("undrawn");
    let mut document = lopdf::Document::load(moonowl::fixture::prose_pdf()).expect("reads");
    let second = document.get_pages()[&2];
    let content = (document.get_dictionary(second).unwrap())
        .get(b"Contents")
        .unwrap()
        .clone();
    // A picture the page has no resource for, which pdfium leaves out.
    let undrawn = document.add_object(lopdf::Stream::new(
        lopdf::Dictionary::new(),
        b"q 100 0 0 100 72 72 cm /Gone Do Q".to_vec(),
    ));
    (document.get_dictionary_mut(second).unwrap())
        .set("Contents", vec![content, lopdf::Object::Reference(undrawn)]);
    let from = dir.join("undrawn.pdf");
    document.save(&from).expect("written");
    let from = from.to_str().unwrap().to_string();
    let area = box_of(&from, 2, "look");
    let to = dir.join("redacted.pdf");
    let to = to.to_str().unwrap();
    let refused = moonowl::redact::copy(&from, render::stamp_of(&from), &[(2, area)], to)
        .expect_err("refused");
    assert!(
        refused.contains("Page 2 could not be redacted safely"),
        "{refused}"
    );
    assert!(!std::path::Path::new(to).exists());
    // Content that only sets the state of the drawing is no reason to refuse.
    (document
        .get_object_mut(undrawn)
        .unwrap()
        .as_stream_mut()
        .unwrap())
    .set_plain_content(b"q 1 0 0 1 0 0 cm Q".to_vec());
    document.save(&from).expect("written");
    moonowl::redact::copy(&from, render::stamp_of(&from), &[(2, area)], to).expect("redacted");
}

/// A copy that is refused leaves the file it would have replaced.
#[test]
fn a_refused_copy_leaves_the_file_that_is_there() {
    let dir = scratch("over");
    let to = dir.join("there.pdf");
    std::fs::write(&to, b"keep me").unwrap();
    let from = moonowl::fixture::prose_pdf();
    let area = box_of(&from, 2, "look");
    let another = render::stamp_of(&moonowl::fixture::notes_pdf());
    let refused = moonowl::redact::copy(&from, another, &[(2, area)], to.to_str().unwrap());
    assert!(refused.is_err());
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

/// **A redacted copy replaces a file the save dialog asked about**, as every
/// other copy does. The copy that was there is gone.
#[test]
fn a_redacted_copy_replaces_a_file() {
    let dir = scratch("replaces");
    let from = dir.join("prose.pdf");
    std::fs::copy(moonowl::fixture::prose_pdf(), &from).expect("a copy");
    let to = dir.join("prose-redacted.pdf");
    std::fs::write(&to, b"an earlier copy").expect("written");
    let to = to.to_str().unwrap().to_string();
    let mut reader = Reader::open_with(
        from.to_str().unwrap(),
        Options {
            chooses: vec![vec![to.clone()]],
            ..Options::default()
        },
    );
    reader.right_click_on_page(1, (0.5, 0.5));
    reader.click(".menu.context [data-item='redact']");
    reader.sweep_page(1, (0.05, 0.09), (0.6, 0.13));
    reader.while_answering(|reader| {
        reader.click(".draw-redact");
        assert_eq!(reader.state().notice, "Saving prose-redacted.pdf…");
    });
    assert!(
        reader.state().notice.starts_with("Saved a copy"),
        "{}",
        reader.state().notice
    );
    assert!(render::open(&to).is_ok(), "the copy is there");
}

/// A box drawn while the copy is being written was not in it, so it stays
/// on the page, to be saved, while the boxes that were go.
#[test]
fn a_box_drawn_during_the_save_stays() {
    let dir = scratch("late-box");
    let from = dir.join("prose.pdf");
    std::fs::copy(moonowl::fixture::prose_pdf(), &from).expect("a copy");
    let to = dir.join("redacted.pdf").to_str().unwrap().to_string();
    let mut reader = Reader::open_with(
        from.to_str().unwrap(),
        Options {
            chooses: vec![vec![to.clone()]],
            ..Options::default()
        },
    );
    reader.right_click_on_page(1, (0.5, 0.5));
    reader.click(".menu.context [data-item='redact']");
    reader.sweep_page(1, (0.05, 0.09), (0.6, 0.13));
    reader.while_answering(|reader| {
        reader.click(".draw-redact");
        reader.settle();
        reader.sweep_page(1, (0.05, 0.3), (0.6, 0.35));
    });
    assert!(
        std::path::Path::new(&to).exists(),
        "{}",
        reader.state().notice
    );
    assert!(
        reader.harness.query(".draw-bar").is_some(),
        "the late box is still to be saved"
    );
}

/// **An area boxed on a page the reader has turned and trimmed** blacks
/// out what was under it as it was seen, and nothing beside it.
#[test]
fn an_area_boxed_on_a_turned_and_trimmed_view_is_redacted_where_it_was_seen() {
    let dir = scratch("turned-view");
    let from = dir.join("prose.pdf");
    std::fs::copy(moonowl::fixture::prose_pdf(), &from).expect("a copy");
    let from = from.to_str().unwrap().to_string();
    let to = dir.join("redacted.pdf").to_str().unwrap().to_string();
    let document = render::open(&from).expect("opens");
    let size = document.size_of(0);
    let crop = moonowl::crop::measure(&document).expect("margins to trim");
    let mut reader = Reader::open_with(
        &from,
        Options {
            chooses: vec![vec![to.clone()]],
            ..Options::default()
        },
    );
    reader.press_chord("mod+,");
    reader.click(".switch");
    reader.press("Escape");
    reader.press_action(moonowl::keymap::Action::RotateRight);
    reader.settle();

    // "needle" as a fraction of the page upright, then turned a quarter to
    // the right, as the crop is, and then within the crop.
    let word = box_of(&from, 1, "needle");
    let (x, y, w, h) = (
        word.left / size.width,
        word.top / size.height,
        word.width / size.width,
        word.height / size.height,
    );
    let (x, y, w, h) = (1.0 - y - h, x, h, w);
    let (cx, cy, cw, ch) = (1.0 - crop.y - crop.height, crop.x, crop.height, crop.width);
    let seen = |fx: f64, fy: f64| (((fx - cx) / cw) as f32, ((fy - cy) / ch) as f32);
    let pad = 0.002;
    reader.right_click_on_page(1, seen(0.5, 0.5));
    reader.click(".menu.context [data-item='redact']");
    reader.sweep_page(1, seen(x - pad, y - pad), seen(x + w + pad, y + h + pad));
    reader.click(".draw-redact");
    reader.settle();
    let page: String = render::open(&to)
        .unwrap_or_else(|_| panic!("{}", reader.state().notice))
        .text_of(0)
        .chars
        .iter()
        .collect();
    assert!(!page.contains("needle"), "{page:?}");
    assert!(page.contains("first page"), "{page:?}");
}

/// Areas boxed and not saved do not keep the window: closing it puts them
/// away, as Escape does.
#[test]
fn boxed_areas_do_not_keep_the_window() {
    use moonowl::app::Ask;
    let dir = scratch("closing");
    let from = dir.join("prose.pdf");
    std::fs::copy(moonowl::fixture::prose_pdf(), &from).expect("a copy");
    let mut reader = Reader::open(from.to_str().unwrap());
    reader.right_click_on_page(1, (0.5, 0.5));
    reader.click(".menu.context [data-item='redact']");
    reader.sweep_page(1, (0.05, 0.09), (0.6, 0.13));
    reader.press_chord("mod+w");
    reader.settle();
    assert_eq!(reader.asks(), [Ask::Close], "{}", reader.state().notice);
    assert!(
        reader.state().notice.is_empty(),
        "{}",
        reader.state().notice
    );
}

/// Choosing Draw while areas are boxed keeps the areas, and says why
/// nothing is drawn.
#[test]
fn draw_keeps_the_areas_boxed() {
    let dir = scratch("draw");
    let from = dir.join("prose.pdf");
    std::fs::copy(moonowl::fixture::prose_pdf(), &from).expect("a copy");
    let mut reader = Reader::open(from.to_str().unwrap());
    reader.right_click_on_page(1, (0.5, 0.5));
    reader.click(".menu.context [data-item='redact']");
    reader.sweep_page(1, (0.05, 0.09), (0.6, 0.13));
    reader.right_click_on_page(1, (0.5, 0.5));
    reader.click(".menu.context [data-item='draw']");
    assert!(
        reader.harness.query(".ink .redaction").is_some(),
        "the areas stay"
    );
    assert!(reader.harness.query(".draw-redact").is_some());
    let notice = reader.state().notice;
    assert!(notice.contains("redacted copy"), "{notice}");
}

/// Choosing Redact again keeps them as well.
#[test]
fn redact_chosen_again_keeps_the_areas_boxed() {
    let mut reader = Reader::open(&moonowl::fixture::prose_pdf());
    reader.right_click_on_page(1, (0.5, 0.5));
    reader.click(".menu.context [data-item='redact']");
    reader.sweep_page(1, (0.05, 0.09), (0.6, 0.13));
    reader.right_click_on_page(1, (0.5, 0.5));
    reader.click(".menu.context [data-item='redact']");
    assert_eq!(reader.harness.query_all(".ink .redaction").len(), 1);
    reader.sweep_page(1, (0.05, 0.29), (0.6, 0.33));
    assert_eq!(reader.harness.query_all(".ink .redaction").len(), 2);
}

/// The picture in `shared_pdf`, as its stream holds it.
fn shared_picture() -> Vec<u8> {
    let document = lopdf::Document::load(moonowl::fixture::shared_pdf()).expect("lopdf reads it");
    let picture = document.objects.values().find_map(|object| {
        let stream = object.as_stream().ok()?;
        let image = stream.dict.get(b"Subtype").and_then(|s| s.as_name()).ok()? == b"Image";
        image.then(|| stream.content.clone())
    });
    picture.expect("the fixture has a picture")
}

/// Whether some stream of the file at `path` holds `bytes`.
fn keeps(path: &str, bytes: &[u8]) -> bool {
    let document = lopdf::Document::load(path).expect("lopdf reads it");
    let part = &bytes[..512];
    document.objects.values().any(|object| {
        object.as_stream().is_ok_and(|stream| {
            let content = stream
                .decompressed_content()
                .unwrap_or_else(|_| stream.content.clone());
            content.windows(part.len()).any(|window| window == part)
        })
    })
}

/// `shared_pdf` changed by `change` and written into `dir`.
fn shared_changed(dir: &std::path::Path, change: impl FnOnce(&mut lopdf::Document)) -> String {
    let mut document = lopdf::Document::load(moonowl::fixture::shared_pdf()).expect("reads");
    change(&mut document);
    let path = dir.join("shared.pdf");
    document.save(&path).expect("written");
    path.to_str().unwrap().to_string()
}

/// A corner of page 2, away from its picture.
const CORNER: Rect = Rect {
    left: 400.0,
    top: 40.0,
    width: 100.0,
    height: 40.0,
};

/// A redacted page's picture goes from the file, even when the page shares
/// its resource dictionary with pages that do not draw it.
#[test]
fn a_shared_dictionary_keeps_no_redacted_picture() {
    let dir = scratch("shared");
    let from = moonowl::fixture::shared_pdf();
    let picture = shared_picture();
    assert!(keeps(&from, &picture));
    let to = dir.join("redacted.pdf");
    let to = to.to_str().unwrap();
    moonowl::redact::copy(&from, render::stamp_of(&from), &[(2, CORNER)], to).expect("redacted");
    assert!(!keeps(to, &picture), "the picture is gone");
    let copy = render::open(to).expect("opens");
    let first: String = copy.text_of(0).chars.iter().collect();
    assert!(first.contains("Page 1."), "{first:?}");
}

/// The same when the pages take the dictionary from the page tree.
#[test]
fn a_handed_down_dictionary_keeps_no_redacted_picture() {
    let dir = scratch("handed");
    let from = shared_changed(&dir, |document| {
        let pages: Vec<_> = document.get_pages().into_values().collect();
        let resources = document
            .get_dictionary(pages[0])
            .unwrap()
            .get(b"Resources")
            .unwrap()
            .clone();
        for page in &pages {
            document
                .get_dictionary_mut(*page)
                .unwrap()
                .remove(b"Resources");
        }
        document
            .catalog()
            .and_then(|catalog| catalog.get(b"Pages"))
            .and_then(|tree| tree.as_reference())
            .map(|tree| (document.get_dictionary_mut(tree).unwrap()).set("Resources", resources))
            .expect("a page tree");
    });
    let picture = shared_picture();
    assert!(keeps(&from, &picture));
    let to = dir.join("redacted.pdf");
    let to = to.to_str().unwrap();
    moonowl::redact::copy(&from, render::stamp_of(&from), &[(2, CORNER)], to).expect("redacted");
    assert!(!keeps(to, &picture), "the picture is gone");
    let copy = render::open(to).expect("opens");
    let third: String = copy.text_of(2).chars.iter().collect();
    assert!(third.contains("Page 3."), "{third:?}");
}

/// A page whose resources cannot be slimmed, which still names the
/// redacted page's picture, refuses the copy.
#[test]
fn a_page_that_cannot_be_read_refuses_the_copy() {
    let dir = scratch("unread");
    use lopdf::dictionary;
    let from = shared_changed(&dir, |document| {
        // A form with no resources of its own takes the page's names.
        let drawn = b"BT /F1 12 Tf 72 500 Td (Form) Tj ET".to_vec();
        let form = document.add_object(lopdf::Stream::new(
            dictionary! {
                "Type" => "XObject", "Subtype" => "Form",
                "BBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            },
            drawn,
        ));
        let pages: Vec<_> = document.get_pages().into_values().collect();
        let shared = (document.get_dictionary(pages[0]).unwrap())
            .get(b"Resources")
            .and_then(|r| r.as_reference())
            .unwrap();
        let resources = document.get_dictionary_mut(shared).unwrap();
        let pictures = resources
            .get_mut(b"XObject")
            .unwrap()
            .as_dict_mut()
            .unwrap();
        pictures.set("Fm1", form);
        let content = document.add_object(lopdf::Stream::new(dictionary! {}, b"/Fm1 Do".to_vec()));
        (document.get_dictionary_mut(pages[2]).unwrap()).set("Contents", content);
    });
    let to = dir.join("redacted.pdf");
    let refused = moonowl::redact::copy(
        &from,
        render::stamp_of(&from),
        &[(2, CORNER)],
        to.to_str().unwrap(),
    )
    .expect_err("refused");
    assert!(refused.contains("still names a picture"), "{refused}");
    assert!(!to.exists());
}

/// A page whose resources cannot be slimmed, which names the marked
/// content of the redacted page, refuses the copy: its alternate text can
/// hold the words blacked out.
#[test]
fn a_page_that_cannot_be_read_naming_marked_content_refuses_the_copy() {
    let dir = scratch("marked");
    use lopdf::dictionary;
    let from = shared_changed(&dir, |document| {
        let marked = document.add_object(dictionary! {
            "ActualText" => lopdf::Object::string_literal("markedsecret"),
        });
        let pages: Vec<_> = document.get_pages().into_values().collect();
        let shared = (document.get_dictionary(pages[1]).unwrap())
            .get(b"Resources")
            .and_then(|r| r.as_reference())
            .unwrap();
        let fonts = (document.get_dictionary(shared).unwrap())
            .get(b"Font")
            .unwrap()
            .clone();
        (document.get_dictionary_mut(shared).unwrap())
            .set("Properties", dictionary! { "MC0" => marked });
        // A form with no resources of its own, on a page of its own
        // resources, which name the same marked content.
        let form = document.add_object(lopdf::Stream::new(
            dictionary! {
                "Type" => "XObject", "Subtype" => "Form",
                "BBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            },
            b"BT /F1 12 Tf 72 500 Td (Form) Tj ET".to_vec(),
        ));
        let content = document.add_object(lopdf::Stream::new(dictionary! {}, b"/Fm1 Do".to_vec()));
        let page = document.get_dictionary_mut(pages[2]).unwrap();
        page.set("Contents", content);
        page.set(
            "Resources",
            dictionary! {
                "Font" => fonts,
                "XObject" => dictionary! { "Fm1" => form },
                "Properties" => dictionary! { "MC0" => marked },
            },
        );
    });
    let to = dir.join("redacted.pdf");
    let refused = moonowl::redact::copy(
        &from,
        render::stamp_of(&from),
        &[(2, CORNER)],
        to.to_str().unwrap(),
    )
    .expect_err("refused");
    assert!(refused.contains("marked content"), "{refused}");
    assert!(!to.exists());
}

/// A file that changed on disk after the areas were drawn is not copied:
/// the areas would fall on other words.
#[test]
fn a_document_changed_on_disk_is_not_copied() {
    let dir = scratch("changed");
    let from = dir.join("prose.pdf");
    std::fs::copy(moonowl::fixture::prose_pdf(), &from).expect("a copy");
    let from = from.to_str().unwrap().to_string();
    let shown = render::stamp_of(&from);
    let area = box_of(&from, 2, "look");
    std::fs::write(
        &from,
        std::fs::read(moonowl::fixture::shared_pdf()).unwrap(),
    )
    .unwrap();
    let to = dir.join("redacted.pdf");
    let refused = moonowl::redact::copy(&from, shown, &[(2, area)], to.to_str().unwrap())
        .expect_err("refused");
    assert!(refused.contains("changed on disk"), "{refused}");
    assert!(!to.exists());
}

/// Only words that are drawn, on the page, and wholly outside the areas
/// are written back: not a scan's recognised text, which may be offset
/// from the picture, not what the crop box hides, and not a word with a
/// character of no size in an area.
#[test]
fn only_words_drawn_outside_the_areas_are_written_back() {
    let dir = scratch("hidden");
    let from = moonowl::fixture::hidden_text_pdf();
    // Over the end of "ShownTiny", whose "Tiny" has no height.
    let area = Rect {
        left: 140.0,
        top: 390.0,
        width: 30.0,
        height: 20.0,
    };
    let to = dir.join("redacted.pdf");
    let to = to.to_str().unwrap();
    let redacted =
        moonowl::redact::copy(&from, render::stamp_of(&from), &[(1, area)], to).expect("redacted");
    assert_eq!(
        (redacted.pages, redacted.hidden),
        (1, true),
        "the text that was not drawn is said"
    );
    let page: String = render::open(to)
        .expect("opens")
        .text_of(0)
        .chars
        .iter()
        .collect();
    assert!(page.contains("Seen words here."), "{page:?}");
    for gone in ["Hidden", "layer", "Cropped", "away", "Tiny"] {
        assert!(!page.contains(gone), "{gone} is not written back: {page:?}");
        assert!(!holds(&every_byte(to), &gone.to_lowercase()), "{gone}");
    }
}

/// **On a turned page out of a box that does not begin at 0,0**, the
/// area, the picture and the annotations taken out are all where the
/// reader drew the area, whichever way the file turns the page.
#[test]
fn a_turned_and_cropped_page_is_redacted_where_it_was_boxed() {
    for turn in [90, 180, 270] {
        let dir = scratch(&format!("turned-{turn}"));
        let from = dir.join("turned.pdf");
        std::fs::copy(moonowl::fixture::turned_pdf(turn), &from).expect("a copy");
        let from = from.to_str().unwrap().to_string();
        let area = box_of(&from, 1, "Turned");
        moonowl::markup::add_pinned(&from, 1, (area.left, area.top), "beside it", "Reader")
            .expect("a note");
        assert_eq!(render::open(&from).unwrap().notes_of(0).len(), 1);
        let to = dir.join("redacted.pdf");
        let to = to.to_str().unwrap();
        moonowl::redact::copy(&from, render::stamp_of(&from), &[(1, area)], to).expect("redacted");
        let copy = render::open(to).expect("opens");
        assert!(
            copy.notes_of(0).is_empty(),
            "the note in the area went at {turn}"
        );
        assert!(!holds(&every_byte(to), "turned"), "at {turn}");
        let size = copy.size_of(0);
        let (wide, high) = (size.width as u32, size.height as u32);
        let drawn = copy
            .render_owned(0, wide, high, moonowl::layout::View::WHOLE)
            .expect("drawn");
        let pixel = |x: f64, y: f64| {
            let at = (y as usize * wide as usize + x as usize) * 4;
            drawn.bgra[at..at + 3].to_vec()
        };
        let middle = (area.left + area.width / 2.0, area.top + area.height / 2.0);
        assert_eq!(
            pixel(middle.0, middle.1),
            [0, 0, 0],
            "{area:?} in {size:?} at {turn}"
        );
        // Beside the area, on whichever side of it the page has room.
        let below = area.top + area.height + 40.0;
        let beside = match below < size.height {
            true => (middle.0, below),
            false => (middle.0, area.top - 40.0),
        };
        assert_eq!(pixel(beside.0, beside.1), [255, 255, 255], "at {turn}");
    }
}

/// **Text that cannot be seen is not written back**, even drawn in the
/// ordinary way: text a picture covers, as many scanners write the words
/// they recognise, which may be offset from the picture; text under a box
/// drawn over it; and text the colour of the page. Text drawn over a
/// picture is written back.
#[test]
fn text_that_cannot_be_seen_is_not_written_back() {
    let dir = scratch("covered");
    let from = moonowl::fixture::covered_text_pdf();
    let to = dir.join("redacted.pdf");
    let to = to.to_str().unwrap();
    let redacted = moonowl::redact::copy(&from, render::stamp_of(&from), &[(1, CORNER)], to)
        .expect("redacted");
    assert!(redacted.hidden, "the text left out is said");
    let page: String = render::open(to)
        .expect("opens")
        .text_of(0)
        .chars
        .iter()
        .collect();
    assert!(page.contains("Over nothing"), "{page:?}");
    assert!(page.contains("Over the picture"), "{page:?}");
    for gone in ["scan", "box", "White"] {
        assert!(!page.contains(gone), "{gone} is not written back: {page:?}");
    }

    // Text that cannot be seen inside the areas was meant to go, and is not
    // said to be left out.
    let areas: Vec<(usize, Rect)> = ["Under the scan", "Under a box", "White on white"]
        .iter()
        .map(|word| (1, box_of(&from, 1, word)))
        .collect();
    let to = dir.join("inside.pdf");
    let redacted =
        moonowl::redact::copy(&from, render::stamp_of(&from), &areas, to.to_str().unwrap())
            .expect("redacted");
    assert!(!redacted.hidden, "{redacted:?}");
}

/// **The copy says what it keeps outside its pages**, any of which can
/// repeat what was blacked out: here headings, and comments.
#[test]
fn a_redacted_copy_says_what_it_keeps() {
    let dir = scratch("kept");
    let contents = moonowl::fixture::contents_pdf();
    let to = dir.join("headings.pdf");
    let to = to.to_str().unwrap();
    let redacted =
        moonowl::redact::copy(&contents, render::stamp_of(&contents), &[(1, CORNER)], to)
            .expect("redacted");
    assert!(
        redacted.kept.contains(&"its headings".to_string()),
        "{redacted:?}"
    );

    let notes = moonowl::fixture::notes_pdf();
    let to = dir.join("notes.pdf");
    let to = to.to_str().unwrap();
    let redacted = moonowl::redact::copy(&notes, render::stamp_of(&notes), &[(1, CORNER)], to)
        .expect("redacted");
    assert!(
        redacted.kept.iter().any(|kept| kept.contains("comment")),
        "{redacted:?}"
    );
    assert!(
        !redacted.kept.contains(&"its headings".to_string()),
        "{redacted:?}"
    );

    // What only lopdf can see: a custom detail, a form with no widgets
    // left, a script, layers, named places and page labels.
    use lopdf::dictionary;
    let from = shared_changed(&dir, |document| {
        let info = document.add_object(dictionary! {
            "Company" => lopdf::Object::string_literal("Secret Ltd"),
        });
        document.trailer.set("Info", info);
        let field = document.add_object(dictionary! {
            "FT" => "Tx", "T" => lopdf::Object::string_literal("name"),
            "V" => lopdf::Object::string_literal("value"),
        });
        let script = document.add_object(dictionary! {
            "S" => "JavaScript", "JS" => lopdf::Object::string_literal("app.alert(1)"),
        });
        let catalog = document.catalog_mut().unwrap();
        catalog.set("AcroForm", dictionary! { "Fields" => vec![field.into()] });
        catalog.set("OpenAction", script);
        catalog.set(
            "OCProperties",
            dictionary! { "OCGs" => Vec::<lopdf::Object>::new() },
        );
        catalog.set(
            "PageLabels",
            dictionary! { "Nums" => vec![0.into(), dictionary! { "S" => "r" }.into()] },
        );
    });
    let to = dir.join("details.pdf");
    let to = to.to_str().unwrap();
    let redacted = moonowl::redact::copy(&from, render::stamp_of(&from), &[(2, CORNER)], to)
        .expect("redacted");
    for said in [
        "its details, such as its title",
        "its form fields",
        "its scripts",
        "the names of its layers",
        "its page labels",
    ] {
        assert!(
            redacted.kept.contains(&said.to_string()),
            "{said}: {redacted:?}"
        );
    }
}

/// The address of a link and the name on a mark are not on the page, so they
/// are said too. A form field's name is not one of a mark.
#[test]
fn a_redacted_copy_says_it_keeps_addresses_and_names() {
    use lopdf::{dictionary, Object};
    let dir = scratch("kept-links");
    let said = |name: &str, entries: lopdf::Dictionary| {
        let from = shared_changed(&dir, |document| {
            let mut mark = entries;
            mark.set("Type", "Annot");
            mark.set("Rect", vec![72.into(), 72.into(), 172.into(), 92.into()]);
            let mark = document.add_object(mark);
            let page = document.get_pages()[&1];
            let page = document.get_dictionary_mut(page).unwrap();
            page.set("Annots", vec![mark.into()]);
        });
        let to = dir.join(name);
        let to = to.to_str().unwrap();
        moonowl::redact::copy(&from, render::stamp_of(&from), &[(2, CORNER)], to)
            .expect("redacted")
            .kept
    };
    let action = dictionary! {
        "S" => "URI", "URI" => Object::string_literal("mailto:jane@example.com"),
    };
    let link = said(
        "link.pdf",
        dictionary! { "Subtype" => "Link", "A" => action },
    );
    assert_eq!(link, ["the addresses of its links"]);
    let name = Object::string_literal("Jane Doe");
    let marked = dictionary! {
        "Subtype" => "Square", "T" => name.clone(), "C" => vec![1.into(), 0.into(), 0.into()],
    };
    assert_eq!(said("name.pdf", marked), ["the names on its marks"]);
    let field = dictionary! { "Subtype" => "Widget", "FT" => "Tx", "T" => name };
    assert!(said("field.pdf", field).is_empty());
}

/// So it does where they are written straight into the dictionary that
/// names them, with no object of their own, and for the places few files
/// use: pages kept as templates, and articles.
#[test]
fn a_redacted_copy_says_what_it_keeps_inline() {
    use lopdf::{dictionary, Object};
    let dir = scratch("kept-inline");
    let from = shared_changed(&dir, |document| {
        let file = document.add_object(lopdf::Stream::new(dictionary! {}, b"words".to_vec()));
        let attached = dictionary! {
            "Type" => "Filespec", "F" => Object::string_literal("a.txt"),
            "EF" => dictionary! { "F" => file },
        };
        let catalog = document.catalog_mut().unwrap();
        catalog.set(
            "Names",
            dictionary! {
                "EmbeddedFiles" => dictionary! {
                    "Names" => vec![Object::string_literal("a.txt"), attached.into()],
                },
                "Templates" => dictionary! { "Names" => Vec::<Object>::new() },
            },
        );
        catalog.set(
            "OpenAction",
            dictionary! { "S" => "JavaScript", "JS" => Object::string_literal("app.alert(1)") },
        );
        let titled = dictionary! { "Title" => Object::string_literal("An article") };
        catalog.set("Threads", vec![dictionary! { "I" => titled }.into()]);
    });
    let to = dir.join("inline.pdf");
    let to = to.to_str().unwrap();
    let redacted = moonowl::redact::copy(&from, render::stamp_of(&from), &[(2, CORNER)], to)
        .expect("redacted");
    for said in [
        "1 attached file",
        "its scripts",
        "its hidden pages",
        "the titles of its articles",
    ] {
        assert!(
            redacted.kept.contains(&said.to_string()),
            "{said}: {redacted:?}"
        );
    }
}

/// A redacted page loses its associated files and actions, and the
/// document its XMP, which can hold a picture of the first page.
#[test]
fn what_tells_of_a_redacted_page_goes() {
    use lopdf::dictionary;
    let dir = scratch("tells");
    let from = shared_changed(&dir, |document| {
        let xmp = document.add_object(lopdf::Stream::new(
            dictionary! { "Type" => "Metadata", "Subtype" => "XML" },
            b"<x:xmpmeta><xmp:Thumbnails>thumbnailsecret</xmp:Thumbnails></x:xmpmeta>".to_vec(),
        ));
        document.catalog_mut().unwrap().set("Metadata", xmp);
        // The page's own thumbnail, metadata and private data.
        let thumb = document.add_object(lopdf::Stream::new(
            dictionary! { "Width" => 4, "Height" => 1, "ColorSpace" => "DeviceGray", "BitsPerComponent" => 8 },
            b"tsec".to_vec(),
        ));
        let own = document.add_object(lopdf::Stream::new(
            dictionary! { "Type" => "Metadata", "Subtype" => "XML" },
            b"<x:xmpmeta>pagemetasecret</x:xmpmeta>".to_vec(),
        ));
        // Private data on the document and on a page left as it was can
        // hold the redacted page too.
        document.catalog_mut().unwrap().set(
            "PieceInfo",
            dictionary! { "App" => dictionary! { "Private" => lopdf::Object::string_literal("catalogpiece") } },
        );
        let pages: Vec<_> = document.get_pages().into_values().collect();
        (document.get_dictionary_mut(pages[0]).unwrap()).set(
            "PieceInfo",
            dictionary! { "App" => dictionary! { "Private" => lopdf::Object::string_literal("otherpiece") } },
        );
        let page = document.get_dictionary_mut(pages[1]).unwrap();
        page.set("Thumb", thumb);
        page.set("Metadata", own);
        page.set(
            "PieceInfo",
            dictionary! { "App" => dictionary! { "Private" => lopdf::Object::string_literal("piecesecret") } },
        );
        page.set(
            "AF",
            vec![dictionary! { "Type" => "Filespec", "F" => lopdf::Object::string_literal("afsecret.txt") }.into()],
        );
        page.set(
            "AA",
            dictionary! { "O" => dictionary! { "S" => "JavaScript", "JS" => lopdf::Object::string_literal("aasecret") } },
        );
    });
    let bytes = every_byte(&from);
    assert!([
        "thumbnailsecret",
        "afsecret",
        "aasecret",
        "tsec",
        "pagemetasecret",
        "piecesecret",
        "catalogpiece",
        "otherpiece"
    ]
    .iter()
    .all(|told| bytes.contains(told)));
    let to = dir.join("redacted.pdf");
    let to = to.to_str().unwrap();
    moonowl::redact::copy(&from, render::stamp_of(&from), &[(2, CORNER)], to).expect("redacted");
    let bytes = every_byte(to);
    for gone in [
        "thumbnailsecret",
        "afsecret",
        "aasecret",
        "tsec",
        "pagemetasecret",
        "piecesecret",
        "catalogpiece",
        "otherpiece",
    ] {
        assert!(!bytes.contains(gone), "{gone}");
    }
}

/// The structure tree goes even where a bookmark or an action leads into
/// it, since its alternate text can repeat the words blacked out.
#[test]
fn a_structure_tree_a_bookmark_leads_into_goes() {
    use lopdf::dictionary;
    let dir = scratch("structure");
    let from = shared_changed(&dir, |document| {
        let pages: Vec<_> = document.get_pages().into_values().collect();
        let root = document.new_object_id();
        let element = document.add_object(dictionary! {
            "Type" => "StructElem", "S" => "P", "P" => root, "Pg" => pages[1],
            "ActualText" => lopdf::Object::string_literal("structsecret"),
        });
        document.objects.insert(
            root,
            dictionary! { "Type" => "StructTreeRoot", "K" => element }.into(),
        );
        let outlines = document.new_object_id();
        let item = document.add_object(dictionary! {
            "Title" => lopdf::Object::string_literal("Section"), "Parent" => outlines,
            "SE" => element,
            "A" => dictionary! {
                "S" => "GoTo", "SD" => vec![element.into()],
                "D" => vec![pages[1].into(), "Fit".into()],
            },
        });
        document.objects.insert(
            outlines,
            dictionary! { "Type" => "Outlines", "First" => item, "Last" => item, "Count" => 1 }
                .into(),
        );
        let catalog = document.catalog_mut().unwrap();
        catalog.set("StructTreeRoot", root);
        catalog.set("MarkInfo", dictionary! { "Marked" => true });
        catalog.set("Outlines", outlines);
    });
    assert!(every_byte(&from).contains("structsecret"));
    let to = dir.join("redacted.pdf");
    let to = to.to_str().unwrap();
    moonowl::redact::copy(&from, render::stamp_of(&from), &[(2, CORNER)], to).expect("redacted");
    let bytes = every_byte(to);
    assert!(!bytes.contains("structsecret"));
    assert!(bytes.contains("section"), "the bookmark stays");
}

/// A page whose `/Type` is wrong is a page to pdfium and not to lopdf,
/// which would then take one page for another, and pdfium cannot write on
/// the pages of a document that has one: the copy is refused.
#[test]
fn a_document_with_a_mistyped_page_is_refused() {
    let dir = scratch("mistyped");
    let from = moonowl::fixture::mistyped_pdf();
    assert_eq!(render::open(&from).expect("opens").pages(), 3);
    let to = dir.join("redacted.pdf");
    let refused = moonowl::redact::copy(
        &from,
        render::stamp_of(&from),
        &[(2, CORNER)],
        to.to_str().unwrap(),
    )
    .expect_err("refused");
    assert!(
        refused.starts_with("Page 1 is not marked as a page in the file"),
        "{refused}"
    );
    assert!(!to.exists());
}

/// A page the page tree counts but the file does not have is a page to
/// pdfium and not to lopdf, which would then take one page for another:
/// the copy is refused.
#[test]
fn a_document_lopdf_counts_differently_is_refused() {
    let dir = scratch("miscounted");
    let from = shared_changed(&dir, |document| {
        let tree = (document.catalog().unwrap().get(b"Pages"))
            .and_then(lopdf::Object::as_reference)
            .unwrap();
        (document.get_dictionary_mut(tree).unwrap()).set("Count", 4);
    });
    assert_eq!(render::open(&from).expect("opens").pages(), 4);
    let to = dir.join("redacted.pdf");
    let refused = moonowl::redact::copy(
        &from,
        render::stamp_of(&from),
        &[(2, CORNER)],
        to.to_str().unwrap(),
    )
    .expect_err("refused");
    assert!(
        refused.starts_with("The redacted copy could not be made safely."),
        "{refused}"
    );
    assert!(!to.exists());
}

/// More pages than are redacted before the copy is saved and read again.
#[test]
fn many_pages_are_redacted_in_rounds() {
    let dir = scratch("rounds");
    let from = moonowl::fixture::offprint_pdf();
    let band = Rect {
        left: 0.0,
        top: 0.0,
        width: 612.0,
        height: 100.0,
    };
    let areas: Vec<(usize, Rect)> = (1..=10).map(|page| (page, band)).collect();
    let to = dir.join("redacted.pdf");
    let to = to.to_str().unwrap();
    let redacted =
        moonowl::redact::copy(&from, render::stamp_of(&from), &areas, to).expect("redacted");
    assert_eq!(redacted.pages, 10);
    let (was, copy) = (render::open(&from).unwrap(), render::open(to).unwrap());
    assert_eq!(copy.pages(), 19);
    assert_eq!(copy.text_of(11).chars, was.text_of(11).chars);
    // A page from the first round, read again with the rest.
    let first: String = copy.text_of(0).chars.iter().collect();
    assert!(
        !first.is_empty() && first.len() < was.text_of(0).chars.len(),
        "{first:?}"
    );
    let tenth: String = copy.text_of(9).chars.iter().collect();
    assert!(
        !tenth.is_empty() && tenth.len() < was.text_of(9).chars.len(),
        "{tenth:?}"
    );
    // And what is left of each page is only what was outside the band.
    for page in [0, 9] {
        let text = copy.text_of(page);
        for at in 0..text.chars.len() {
            let glyph = text.glyph(at);
            if glyph.width > 0.0 && glyph.height > 0.0 {
                let middle = glyph.top + glyph.height / 2.0;
                assert!(middle > band.height, "{:?} on page {page}", text.chars[at]);
            }
        }
    }
}

/// `shared_pdf` with a form whose resources are the dictionary the pages
/// share, drawn by the third page. The form draws `drawn`, and is named
/// `Fm1` in the shared dictionary, with `more` beside it.
fn shared_form(dir: &std::path::Path, drawn: &[u8], more: Vec<(&str, lopdf::Stream)>) -> String {
    use lopdf::dictionary;
    shared_changed(dir, |document| {
        let pages: Vec<_> = document.get_pages().into_values().collect();
        let shared = (document.get_dictionary(pages[0]).unwrap())
            .get(b"Resources")
            .and_then(|r| r.as_reference())
            .unwrap();
        let form = document.add_object(lopdf::Stream::new(
            dictionary! {
                "Type" => "XObject", "Subtype" => "Form",
                "BBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
                "Resources" => shared,
            },
            drawn.to_vec(),
        ));
        let more: Vec<_> = (more.into_iter())
            .map(|(name, stream)| (name, document.add_object(stream)))
            .collect();
        let pictures = (document.get_dictionary_mut(shared).unwrap())
            .get_mut(b"XObject")
            .unwrap()
            .as_dict_mut()
            .unwrap();
        pictures.set("Fm1", form);
        for (name, id) in more {
            pictures.set(name, id);
        }
        let content = document.add_object(lopdf::Stream::new(dictionary! {}, b"/Fm1 Do".to_vec()));
        (document.get_dictionary_mut(pages[2]).unwrap()).set("Contents", content);
    })
}

/// A form another page draws, whose resources are the dictionary the pages
/// share, keeps no picture of a redacted page.
#[test]
fn a_form_with_the_shared_dictionary_keeps_no_redacted_picture() {
    let dir = scratch("form-shared");
    let from = shared_form(&dir, b"BT /F1 12 Tf 72 500 Td (Form) Tj ET", Vec::new());
    let picture = shared_picture();
    assert!(keeps(&from, &picture));
    let to = dir.join("redacted.pdf");
    let to = to.to_str().unwrap();
    moonowl::redact::copy(&from, render::stamp_of(&from), &[(2, CORNER)], to).expect("redacted");
    assert!(!keeps(to, &picture), "the picture is gone");
    let copy = render::open(to).expect("opens");
    let third: String = copy.text_of(2).chars.iter().collect();
    assert!(third.contains("Form"), "{third:?}");
}

/// A form inside that form, with the shared dictionary for its resources
/// and content that cannot be read, refuses the copy, since the picture
/// can still be reached.
#[test]
fn a_form_inside_that_cannot_be_read_refuses_the_copy() {
    use lopdf::dictionary;
    let dir = scratch("form-unread");
    let from = shared_changed(&dir, |_| {});
    let shared = {
        let document = lopdf::Document::load(&from).unwrap();
        let pages: Vec<_> = document.get_pages().into_values().collect();
        (document.get_dictionary(pages[0]).unwrap())
            .get(b"Resources")
            .and_then(|r| r.as_reference())
            .unwrap()
    };
    // Its content does not read to its end, so the names it uses from the
    // shared dictionary cannot be known.
    let unread = lopdf::Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Form",
            "BBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            "Resources" => shared,
        },
        b"q ) /Im1 Do Q".to_vec(),
    );
    let from = shared_form(&dir, b"/Fm2 Do", vec![("Fm2", unread)]);
    let to = dir.join("redacted.pdf");
    let refused = moonowl::redact::copy(
        &from,
        render::stamp_of(&from),
        &[(2, CORNER)],
        to.to_str().unwrap(),
    )
    .expect_err("refused");
    assert!(refused.contains("still names a picture"), "{refused}");
    assert!(!to.exists());
}

/// An annotation pdfium cannot load does not hide those after it: a note
/// drawn over the area, after a reference to nothing in the page's
/// `/Annots`, is listed, and taken out of the copy.
#[test]
fn a_note_after_an_annotation_that_cannot_be_loaded_is_taken_out() {
    let dir = scratch("dangling");
    let from = dir.join("turned.pdf");
    std::fs::copy(moonowl::fixture::turned_pdf(90), &from).expect("a copy");
    let from = from.to_str().unwrap().to_string();
    let area = box_of(&from, 1, "Turned");
    moonowl::markup::add_pinned(&from, 1, (area.left, area.top), "beside it", "Reader")
        .expect("a note");
    let mut document = lopdf::Document::load(&from).expect("lopdf reads it");
    let page = *document.get_pages().get(&1).unwrap();
    let annotations = (document.get_dictionary_mut(page).unwrap())
        .get_mut(b"Annots")
        .unwrap();
    match annotations {
        lopdf::Object::Array(items) => items.insert(0, lopdf::Object::Reference((9999, 0))),
        other => panic!("{other:?}"),
    }
    document.save(&from).expect("written");
    assert_eq!(render::open(&from).unwrap().notes_of(0).len(), 1);
    let to = dir.join("redacted.pdf");
    let to = to.to_str().unwrap();
    moonowl::redact::copy(&from, render::stamp_of(&from), &[(1, area)], to).expect("redacted");
    assert!(render::open(to).unwrap().notes_of(0).is_empty());
    assert!(!holds(&every_byte(to), "beside"));
}

/// A signed document is refused, since the copy is written whole and the
/// signature would not hold in it.
#[test]
fn a_signed_document_is_refused() {
    let dir = scratch("signed");
    let from = moonowl::fixture::signed_pdf();
    let to = dir.join("redacted.pdf");
    let refused = moonowl::redact::copy(
        &from,
        render::stamp_of(&from),
        &[(1, CORNER)],
        to.to_str().unwrap(),
    )
    .expect_err("refused");
    assert!(refused.contains("signed"), "{refused}");
    assert!(!to.exists());
}

/// A document of two pages, whose first page has `streams` as its content,
/// in that order. Its second page names its font `/SD`.
fn written_in(dir: &std::path::Path, streams: &[&str]) -> String {
    use lopdf::{dictionary, Object, Stream};
    let mut document = lopdf::Document::with_version("1.7");
    let tree = document.new_object_id();
    let font = document.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
    });
    let mut page = |streams: &[&str], font_name: &str| -> Object {
        let contents: Vec<Object> = (streams.iter())
            .map(|content| {
                let stream = Stream::new(dictionary! {}, content.as_bytes().to_vec());
                document.add_object(stream).into()
            })
            .collect();
        let page = dictionary! {
            "Type" => "Page", "Parent" => tree, "Contents" => contents,
            "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            "Resources" => dictionary! { "Font" => dictionary! { font_name => font } },
        };
        document.add_object(page).into()
    };
    let pages = vec![
        page(streams, "F1"),
        page(&["BT /SD 14 Tf 72 700 Td (Second page) Tj ET"], "SD"),
    ];
    document.objects.insert(
        tree,
        dictionary! { "Type" => "Pages", "Kids" => pages, "Count" => 2 }.into(),
    );
    let catalog = document.add_object(dictionary! { "Type" => "Catalog", "Pages" => tree });
    document.trailer.set("Root", catalog);
    let path = dir.join("written.pdf");
    document.save(&path).expect("written");
    path.to_str().unwrap().to_string()
}

/// **A content stream that names the words without drawing them is not left
/// on the page.** pdfium rewrites only the streams it took something out of,
/// and a page's content can be split between any two tokens: a word can sit
/// in one stream and the operator that shows it in the next.
#[test]
fn words_in_a_stream_that_draws_nothing_go_too() {
    let dir = scratch("split");
    let rest = "BT /F1 12 Tf 72 600 Td (Visible) Tj ET";
    let whole = format!("BT /F1 12 Tf 72 700 Td (secretword) Tj ET {rest}");
    let shown_next = format!("Tj ET {rest}");
    for (name, streams) in [
        ("whole", vec![whole.as_str()]),
        (
            "shown by the next stream",
            vec!["BT /F1 12 Tf 72 700 Td (secretword)", &shown_next],
        ),
        (
            "alternate text",
            vec![
                "/Span << /ActualText (secretword) >> BDC",
                "BT /F1 12 Tf 72 700 Td (secretword) Tj ET EMC",
                rest,
            ],
        ),
        ("a comment", vec!["% secretword\nq", &whole, "Q"]),
    ] {
        let from = written_in(&dir, &streams);
        let area = box_of(&from, 1, "secretword");
        let was = box_of(&from, 1, "Visible");
        let to = dir.join(format!("{name}.pdf"));
        let to = to.to_str().unwrap();
        moonowl::redact::copy(&from, render::stamp_of(&from), &[(1, area)], to).expect(name);
        assert!(!holds(&every_byte(to), "secretword"), "{name}");
        let now = box_of(to, 1, "Visible");
        assert!((now.left - was.left).abs() < 1.0, "{name}: {was:?} {now:?}");
    }
}

/// The page's picture is placed by the operators a stream of the original
/// leaves behind, so those stay, and the picture is where the page was.
#[test]
fn a_page_scaled_by_a_stream_of_its_own_keeps_its_place() {
    let dir = scratch("scaled");
    let words = "BT /F1 40 Tf 144 1400 Td (secretword) Tj 0 -400 Td (Visible) Tj ET Q";
    let from = written_in(&dir, &["q 0.5 0 0 0.5 0 0 cm (secretword)", words]);
    let area = box_of(&from, 1, "secretword");
    let to = dir.join("redacted.pdf");
    let to = to.to_str().unwrap();
    moonowl::redact::copy(&from, render::stamp_of(&from), &[(1, area)], to).expect("redacted");
    assert!(!holds(&every_byte(to), "secretword"));
    // The black box is where the word was, and nothing else is black.
    let copy = render::open(to).expect("opens");
    let drawn = copy
        .render_owned(0, 612, 792, moonowl::layout::View::WHOLE)
        .expect("drawn");
    let at = |x: f64, y: f64| drawn.bgra[(y as usize * 612 + x as usize) * 4];
    let (x, y) = (area.left + area.width / 2.0, area.top + area.height / 2.0);
    assert!(at(x, y) < 40, "the area is black");
    assert!(at(x, y + 60.0) > 200, "and what is under it is not");
}

/// The same stream, numbered with a generation other than 0, which pdfium
/// does not keep when it saves.
#[test]
fn a_stream_of_a_later_generation_is_not_left_either() {
    let dir = scratch("generation");
    let from = written_in(
        &dir,
        &[
            "/Span << /ActualText (secretword) >> BDC",
            "BT /F1 12 Tf 72 700 Td (secretword) Tj ET",
            "EMC",
        ],
    );
    let mut document = lopdf::Document::load(&from).unwrap();
    let page = document.get_pages()[&1];
    let first = document.get_page_contents(page)[0];
    let stream = document.objects.remove(&first).unwrap();
    let later = (first.0, 1);
    document.objects.insert(later, stream);
    let contents = document.get_dictionary_mut(page).unwrap();
    let contents = contents.get_mut(b"Contents").unwrap().as_array_mut();
    contents.unwrap()[0] = later.into();
    document.save(&from).expect("written");
    let area = box_of(&from, 1, "secretword");
    let to = dir.join("redacted.pdf");
    let to = to.to_str().unwrap();
    moonowl::redact::copy(&from, render::stamp_of(&from), &[(1, area)], to).expect("redacted");
    assert!(!holds(&every_byte(to), "secretword"));
}

/// A font called `/SD` on a page left as it was is kept. An action has an
/// `/SD` too, which leads into the structure tree, and that one goes.
#[test]
fn a_font_named_as_a_structure_key_stays() {
    let dir = scratch("named");
    let from = written_in(&dir, &["BT /F1 12 Tf 72 700 Td (secretword) Tj ET"]);
    let area = box_of(&from, 1, "secretword");
    let to = dir.join("redacted.pdf");
    let to = to.to_str().unwrap();
    moonowl::redact::copy(&from, render::stamp_of(&from), &[(1, area)], to).expect("redacted");
    let copy = lopdf::Document::load(to).unwrap();
    let page = copy.get_dictionary(copy.get_pages()[&2]).unwrap();
    let resources = page.get(b"Resources").unwrap().as_dict().unwrap();
    let fonts = resources.get(b"Font").unwrap().as_dict().unwrap();
    assert!(fonts.has(b"SD"), "{fonts:?}");
}

/// **A document that does not open puts nothing away.** The areas boxed on
/// this one stay when the other needs a password or cannot be read, whether
/// they were boxed before it was opened or while it was opening.
#[test]
fn a_document_that_does_not_open_leaves_the_areas_boxed() {
    let dir = scratch("other-refused");
    let from = dir.join("prose.pdf");
    std::fs::copy(moonowl::fixture::prose_pdf(), &from).expect("a copy");
    let broken = dir.join("broken.pdf");
    std::fs::write(&broken, "not a document").unwrap();
    let broken = broken.to_str().unwrap().to_string();
    for (other, asks) in [(moonowl::fixture::locked_pdf(), true), (broken, false)] {
        let mut reader = Reader::open(from.to_str().unwrap());
        reader.right_click_on_page(1, (0.5, 0.5));
        reader.click(".menu.context [data-item='redact']");
        reader.sweep_page(1, (0.05, 0.09), (0.6, 0.13));
        reader.while_opening(|reader| {
            reader.hand_over(&other);
            reader.sweep_page(1, (0.05, 0.3), (0.6, 0.35));
        });
        assert_eq!(reader.harness.query(".ask-window").is_some(), asks);
        assert_eq!(
            reader.harness.query_all(".ink .redaction").len(),
            2,
            "{}",
            reader.state().notice
        );
    }
}
