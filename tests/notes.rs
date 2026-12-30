//! The notes a document already carries, made readable.
//!
//! pdfium paints an annotation's own appearance into the page, so a sticky
//! note arrives as the little icon it was drawn as and a comment arrives
//! highlighted. The words behind either of them live in the annotation, and
//! the reader reads them from there. The icon looks like a button, and it
//! is one.

use moonowl::fixture;
use moonowl::harness::{Options, Reader};

/// Fit page, which leaves room beside the page: at fit width there is none,
/// and every comment is underlined.
fn fit_page(path: &str) -> Reader {
    Reader::open_with(
        path,
        Options {
            settings: vec![("fit_mode".into(), "page".into())],
            ..Options::default()
        },
    )
}

fn annotated() -> Reader {
    fit_page(&fixture::notes_pdf())
}

/// Too narrow for a card beside the page.
fn narrow() -> Reader {
    Reader::open_with(
        &fixture::notes_pdf(),
        Options {
            width: 600,
            ..Options::default()
        },
    )
}

/// What counts as a note: anything with words in it, whatever its subtype —
/// and not a link, whose text is where it goes, nor an annotation with
/// nothing to read.
#[test]
fn a_note_is_any_annotation_with_words_in_it() {
    let reader = narrow();
    let spots = reader.harness.query_all(".note-spot").len();
    let lines = reader.harness.query_all(".note-line").len();
    assert_eq!(spots, 1, "the sticky note, which is a marker");
    assert_eq!(
        lines, 1,
        "and the comment over a passage, which is underlined"
    );
    // Two, and only two: the `/Square` with no `/Contents` has nothing to
    // read, and the link — which carries `/Contents` in this fixture on
    // purpose — is a link, whose text is where it goes. Either of them
    // counting would show up as a third spot here.
}

/// **Pressing one opens it on the page**, under the marker rather than in a
/// window over the reader, and what it says is what the document says.
#[test]
fn pressing_a_note_opens_what_it_says() {
    let mut reader = narrow();
    assert!(reader.harness.query(".note-card").is_none());

    reader.click(".note-spot");
    let card = reader.harness.text_content(".note-card.read");
    assert!(
        card.contains("Check this against the second edition."),
        "the note's own words: {card:?}",
    );
    assert!(card.contains("A Reader"), "and who left it: {card:?}");
    let (spot, card) = (
        reader.harness.layout_rect(".note-spot"),
        reader.harness.layout_rect(".note-card.read"),
    );
    assert!(card.y > spot.y + spot.height, "under it: {card:?} {spot:?}");
    assert!(reader.harness.query(".window-scrim").is_none(), "no window");

    reader.press("Escape");
    assert!(
        reader.harness.query(".note-card").is_none(),
        "Escape puts it away"
    );
    reader.click(".note-spot");
    reader.click_at(4.0, 300.0);
    assert!(
        reader.harness.query(".note-card").is_none(),
        "and so does a press anywhere else"
    );
}

/// **A comment is read where it is**: beside the page, where the window has
/// room — who, when, and what — and a passage whose comment is there in
/// words is not underlined.
#[test]
fn the_comments_are_beside_the_page_in_words() {
    let reader = annotated();
    let card = reader.harness.layout_rect(".note-card");
    let page = reader.harness.layout_rect(".page");
    assert!(
        card.x > page.x + page.width,
        "beside the page: {card:?} {page:?}"
    );
    let cards = reader.text_all(".note-card-text");
    assert!(
        cards
            .iter()
            .any(|card| card.contains("This is the sentence the whole argument turns on.")),
        "{cards:?}"
    );
    let said = reader.text_all(".note-card-by");
    assert!(
        said.iter().any(|said| said == "28 Sep 2026, 21:09"),
        "who, where nobody is named, and when: {said:?}"
    );
    assert!(
        reader.harness.query(".note-line").is_none(),
        "no line where the words are"
    );
}

/// **A window too narrow for a card underlines the passage**, under its
/// own words rather than off at an edge, and pressing the line opens the
/// comment where a click on a mark opens it: to read, and to edit in place.
#[test]
fn a_narrow_window_underlines_the_passage() {
    let mut reader = narrow();
    assert!(reader.harness.query(".note-card").is_none());
    let line = reader.harness.layout_rect(".note-line");
    let page = reader.harness.layout_rect(".page");
    assert!(line.height < 10.0, "a line, not a cover: {line:?}");
    assert!(
        line.x > page.x && line.x + line.width < page.x + page.width,
        "under the passage: {line:?} on {page:?}"
    );
    reader.click(".note-line");
    assert!(reader.harness.query(".note-window").is_none(), "no window");
    // At the top of the menu, as its card beside the page would say it.
    assert_eq!(
        reader.harness.text_content(".mark-note .note-card-text"),
        "This is the sentence the whole argument turns on."
    );
    assert_eq!(
        reader.harness.text_content(".mark-note .note-card-by"),
        "28 Sep 2026, 21:09"
    );
    // A click on the card writes in it, where it was.
    let card = reader.harness.layout_rect(".mark-note");
    reader.click(".mark-note .note-card-text");
    assert!(reader.harness.query(".mark-popover").is_none());
    let editing = reader.harness.layout_rect(".note-card.editing");
    assert!(
        (editing.x - card.x).abs() < 1.0 && (editing.y - card.y).abs() < 1.0,
        "over the card it was read in: {editing:?} {card:?}"
    );
    assert_eq!(
        reader.field(".note-card-field"),
        "This is the sentence the whole argument turns on."
    );
}

/// **Zoomed past the window, the comment is underlined**: the page is never
/// narrowed to make room for it.
#[test]
fn a_page_zoomed_past_the_window_underlines_the_passage() {
    let mut reader = annotated();
    for _ in 0..8 {
        reader.press_action(moonowl::keymap::Action::ZoomIn);
    }
    assert!(reader.harness.query(".note-card").is_none());
    assert!(reader.harness.query(".note-line").is_some());
}

/// **A card rings its passage**, so it is never read against the lines
/// another column puts level with it; the passage lights its card but is not
/// boxed in itself. The ring is the highlight's colour, as the card's border
/// is.
#[test]
fn a_card_and_its_passage_light_up_together() {
    let mut reader = annotated();
    assert!(reader.harness.query(".note-passage").is_none());
    // The comment's card, not the sticky note's beside it.
    let card = reader
        .harness
        .query_all(".note-card")
        .into_iter()
        .map(|node| reader.harness.layout_rect_of(node))
        .max_by(|a, b| a.y.total_cmp(&b.y))
        .unwrap();
    reader.point_to(card.x + card.width / 2.0, card.y + 10.0);
    let ring = reader.harness.layout_rect(".note-passage");
    let page = reader.harness.layout_rect(".page");
    assert!(
        ring.x < page.x + page.width && ring.width > 100.0,
        "the passage: {ring:?}"
    );
    assert!(!reader.harness.query_all(".note-card.hot").is_empty());

    // Away, and back by the passage itself.
    reader.point_to(4.0, card.y + card.height + 200.0);
    assert!(reader.harness.query(".note-passage").is_none());
    reader.point_to(ring.x + ring.width / 2.0, ring.y + ring.height / 2.0);
    assert!(!reader.harness.query_all(".note-card.hot").is_empty());
    assert!(
        reader.harness.query(".note-passage").is_none(),
        "no ring from the passage"
    );
}

/// **On a two-column page, a comment on the left column is left of the
/// page**, beside its own lines rather than past the other column's, and one
/// on the right column is right of it.
#[test]
fn a_comment_on_the_left_column_is_left_of_the_page() {
    let reader = fit_page(&fixture::columns_pdf());
    let page = reader.harness.layout_rect(".page");
    let cards: Vec<_> = reader
        .harness
        .query_all(".note-card")
        .into_iter()
        .map(|node| reader.harness.layout_rect_of(node))
        .collect();
    assert_eq!(cards.len(), 2, "{cards:?}");
    assert!(
        cards.iter().any(|card| card.x + card.width <= page.x),
        "one left of the page: {cards:?} {page:?}"
    );
    assert!(
        cards.iter().any(|card| card.x >= page.x + page.width),
        "and one right of it: {cards:?} {page:?}"
    );
    let text = reader.text_all(".note-card-text");
    let left = cards.iter().position(|card| card.x < page.x).unwrap();
    assert_eq!(text[left], "On the left column.");
}

/// **Two pages side by side**: the left page has the other at its right, so
/// its comments are left of it — as cards, not badges — and they go back
/// right when the spread goes.
#[test]
fn the_left_page_of_a_spread_has_its_comments_at_the_left() {
    let mut reader = Reader::open_with(
        &fixture::notes_pdf(),
        Options {
            settings: vec![
                ("spread_mode".into(), "two".into()),
                ("fit_mode".into(), "page".into()),
            ],
            // Room beside two pages.
            width: 2000,
            keys: [("spread".to_string(), vec!["shift+b".to_string()])].into(),
            ..Options::default()
        },
    );
    let cards = |reader: &Reader| {
        let page = reader.harness.layout_rect(".page");
        let cards: Vec<_> = reader
            .harness
            .query_all(".note-card")
            .into_iter()
            .map(|node| reader.harness.layout_rect_of(node))
            .collect();
        assert!(!cards.is_empty());
        (cards, page)
    };
    let (left, page) = cards(&reader);
    assert!(
        left.iter().all(|card| card.x + card.width <= page.x),
        "{left:?} {page:?}"
    );
    reader.press_chord("shift+b");
    let (right, page) = cards(&reader);
    assert!(
        right.iter().all(|card| card.x >= page.x + page.width),
        "{right:?} {page:?}"
    );
    reader.press_chord("shift+b");
    let (left, page) = cards(&reader);
    assert!(
        left.iter().all(|card| card.x + card.width <= page.x),
        "{left:?} {page:?}"
    );
}

/// The notes of the first page of the document at `path`, as a fresh read
/// of the file finds them: their words, and whether each is a sticky note.
fn notes_in(path: &str) -> Vec<(String, bool)> {
    let document = moonowl::render::open(path).expect("the document opens");
    (document.notes_of(0).into_iter())
        .map(|note| (note.text, note.pinned))
        .collect()
}

/// **A note is pinned where the right-click was**, written into the file
/// as a sticky note, edited and removed from its card, and ⌘Z puts it back.
#[test]
fn a_note_is_pinned_from_a_right_click() {
    let dir = std::env::temp_dir().join(format!("moonowl-pinned-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("prose.pdf");
    std::fs::copy(fixture::prose_pdf(), &path).unwrap();
    let path = path.to_string_lossy().into_owned();
    let mut reader = Reader::open_with(&path, Options::default());

    // Done on an empty card writes nothing.
    reader.right_click_on_page(1, (0.5, 0.5));
    reader.click("[data-item=add-note]");
    reader.click(".note-card-done");
    reader.settle();
    assert!(notes_in(&path).is_empty());

    reader.right_click_on_page(1, (0.5, 0.5));
    reader.click("[data-item=add-note]");
    reader.type_text("Look at the figure.");
    reader.click(".note-card-done");
    reader.settle();
    assert_eq!(notes_in(&path), [("Look at the figure.".to_string(), true)]);
    let spot = reader.harness.layout_rect(".note-spot");
    let (x, y) = reader.point_on(1, (0.5, 0.5));
    assert!(
        (spot.x - x).abs() < 2.0 && (spot.y - y).abs() < 2.0,
        "where the click was"
    );

    reader.click(".note-spot");
    reader.click(".note-card-edit");
    reader.type_text(" Then the table.");
    reader.click(".note-card-done");
    reader.settle();
    assert_eq!(
        notes_in(&path),
        [("Look at the figure. Then the table.".to_string(), true)]
    );

    reader.click(".note-spot");
    reader.click(".note-card-remove");
    reader.settle();
    assert!(notes_in(&path).is_empty());
    assert!(reader.harness.query(".note-spot").is_none());

    reader.press_chord("mod+z");
    reader.settle();
    assert_eq!(notes_in(&path).len(), 1, "undo puts it back");
}

/// **⌘⇧H keeps the words of a note being written.** The colour popover
/// takes the card's place, and the note is written first.
#[test]
fn a_note_being_written_is_kept_when_the_popover_comes_up() {
    let dir = std::env::temp_dir().join(format!("moonowl-pinned-{}-popover", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("prose.pdf");
    std::fs::copy(fixture::prose_pdf(), &path).unwrap();
    let path = path.to_string_lossy().into_owned();
    let mut reader = Reader::open_with(&path, Options::default());
    reader.press_chord("mod+a");
    reader.right_click_on_page(1, (0.5, 0.9));
    reader.click("[data-item=add-note]");
    reader.type_text("Not to be lost.");
    reader.press_chord("mod+shift+h");
    reader.settle();
    assert_eq!(notes_in(&path), [("Not to be lost.".to_string(), true)]);
}

/// **A card open over a note changes that note**, even when the notes
/// before it have gone and its place among the page's annotations has
/// moved.
#[test]
fn a_note_that_has_moved_is_still_the_one_changed() {
    let dir = std::env::temp_dir().join(format!("moonowl-pinned-{}-moved", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("prose.pdf");
    std::fs::copy(fixture::prose_pdf(), &path).unwrap();
    let path = path.to_string_lossy().into_owned();
    for (at, words) in [
        ((100.0, 100.0), "A"),
        ((200.0, 200.0), "B"),
        ((300.0, 300.0), "C"),
    ] {
        moonowl::markup::add_pinned(&path, 1, at, words, "").unwrap();
    }
    let notes = moonowl::render::open(&path).unwrap().notes_of(0);
    let (a, b) = (&notes[0], &notes[1]);
    moonowl::markup::set_pinned(&path, 1, a, "", "").unwrap();
    // B's place is now C's, and B is the one taken out.
    moonowl::markup::set_pinned(&path, 1, b, "", "").unwrap();
    assert_eq!(notes_in(&path), [("C".to_string(), true)]);
    assert_eq!(
        moonowl::markup::set_pinned(&path, 1, b, "", ""),
        Err("That note is no longer there.".to_string())
    );
}

/// **A note is told from another in the same place by its words**, as a
/// reply usually has the rectangle of the note it answers. Once the note
/// has gone, the other is not taken for it.
#[test]
fn a_note_is_told_from_its_neighbour_by_its_words() {
    let dir = std::env::temp_dir().join(format!("moonowl-pinned-{}-neighbour", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("prose.pdf");
    std::fs::copy(fixture::prose_pdf(), &path).unwrap();
    let path = path.to_string_lossy().into_owned();
    moonowl::markup::add_pinned(&path, 1, (100.0, 100.0), "Other", "").unwrap();
    moonowl::markup::add_pinned(&path, 1, (100.0, 100.0), "Note", "").unwrap();
    let notes = moonowl::render::open(&path).unwrap().notes_of(0);
    let note = notes.iter().find(|note| note.text == "Note").unwrap();
    assert_eq!(notes[0].rect, note.rect, "both in one place");
    moonowl::markup::set_pinned(&path, 1, note, "Changed", "").unwrap();
    let mut said: Vec<String> = notes_in(&path).into_iter().map(|(text, _)| text).collect();
    said.sort();
    assert_eq!(said, ["Changed", "Other"]);

    let notes = moonowl::render::open(&path).unwrap().notes_of(0);
    let note = notes.iter().find(|note| note.text == "Changed").unwrap();
    moonowl::markup::set_pinned(&path, 1, note, "", "").unwrap();
    assert_eq!(
        moonowl::markup::set_pinned(&path, 1, note, "Again", ""),
        Err("That note is no longer there.".to_string())
    );
    assert_eq!(notes_in(&path), [("Other".to_string(), true)]);
}

/// **A note's words are kept when Done is pressed during another write**:
/// they are written once that write has landed.
#[test]
fn a_note_edited_during_another_write_is_saved() {
    let dir = std::env::temp_dir().join(format!("moonowl-pinned-{}-owed", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("prose.pdf");
    std::fs::copy(fixture::prose_pdf(), &path).unwrap();
    let path = path.to_string_lossy().into_owned();
    moonowl::markup::add_pinned(&path, 1, (300.0, 300.0), "Kept.", "").unwrap();
    let mut reader = Reader::open_with(&path, Options::default());
    reader.while_writing(|reader| {
        reader.right_click_on_page(1, (0.2, 0.2));
        reader.click("[data-item=add-note]");
        reader.type_text("New.");
        reader.click(".note-card-done");
        reader.click(".note-spot");
        reader.click(".note-card-edit");
        reader.type_text(" Changed.");
        reader.click(".note-card-done");
    });
    reader.settle();
    let mut said: Vec<String> = notes_in(&path).into_iter().map(|(text, _)| text).collect();
    said.sort();
    assert_eq!(
        said,
        ["Kept. Changed.", "New."],
        "{}",
        reader.state().notice
    );
}

/// **A note edited again during its own write keeps the second words.**
/// The second edit began from the words the card showed, before the first
/// landed, and is written over them rather than refused as a note gone.
#[test]
fn a_note_edited_twice_during_its_write_keeps_the_second_words() {
    let dir = std::env::temp_dir().join(format!("moonowl-pinned-{}-twice", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("prose.pdf");
    std::fs::copy(fixture::prose_pdf(), &path).unwrap();
    let path = path.to_string_lossy().into_owned();
    moonowl::markup::add_pinned(&path, 1, (300.0, 300.0), "Kept.", "").unwrap();
    let mut reader = Reader::open_with(&path, Options::default());
    reader.click(".note-spot");
    reader.click(".note-card-edit");
    reader.type_text(" First.");
    reader.while_writing(|reader| {
        reader.click(".note-card-done");
        reader.click(".note-spot");
        reader.click(".note-card-edit");
        reader.type_text(" Second.");
        reader.click(".note-card-done");
    });
    reader.settle();
    let said: Vec<String> = notes_in(&path).into_iter().map(|(text, _)| text).collect();
    assert_eq!(said, ["Kept. Second."], "{}", reader.state().notice);
}

/// **A click on a note's own icon while its words are being edited** saves
/// them, and the card goes on showing the note with the words that landed.
#[test]
fn a_click_on_the_note_being_edited_shows_the_words_saved() {
    let dir = std::env::temp_dir().join(format!("moonowl-pinned-{}-own-icon", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("prose.pdf");
    std::fs::copy(fixture::prose_pdf(), &path).unwrap();
    let path = path.to_string_lossy().into_owned();
    moonowl::markup::add_pinned(&path, 1, (300.0, 300.0), "Kept.", "").unwrap();
    let mut reader = Reader::open_with(&path, Options::default());
    reader.click(".note-spot");
    reader.click(".note-card-edit");
    reader.type_text(" First.");
    reader.click(".note-spot");
    reader.settle();
    let said: Vec<String> = notes_in(&path).into_iter().map(|(text, _)| text).collect();
    assert_eq!(said, ["Kept. First."], "{}", reader.state().notice);
    assert_eq!(
        reader.text_all(".note-card-text"),
        ["Kept. First."],
        "{}",
        reader.state().notice
    );
}

/// **A note opened again during its own write, and left as it was, keeps
/// the first edit.** Its field opened with the words from before that
/// write, and is not written back over the words that landed.
#[test]
fn a_note_reopened_during_its_write_and_left_keeps_the_edit() {
    let dir = std::env::temp_dir().join(format!("moonowl-pinned-{}-reopened", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("prose.pdf");
    std::fs::copy(fixture::prose_pdf(), &path).unwrap();
    let path = path.to_string_lossy().into_owned();
    moonowl::markup::add_pinned(&path, 1, (300.0, 300.0), "Kept.", "").unwrap();
    let mut reader = Reader::open_with(&path, Options::default());
    reader.click(".note-spot");
    reader.click(".note-card-edit");
    reader.type_text(" First.");
    reader.while_writing(|reader| {
        reader.click(".note-card-done");
        reader.click(".note-spot");
        reader.click(".note-card-edit");
    });
    assert_eq!(reader.field(".note-card-field"), "Kept. First.");
    reader.click(".note-card-done");
    reader.settle();
    let said: Vec<String> = notes_in(&path).into_iter().map(|(text, _)| text).collect();
    assert_eq!(said, ["Kept. First."], "{}", reader.state().notice);
}

/// **Words refused while another card is open are said**, since the field
/// they were typed in has gone and the other card keeps its place.
#[test]
fn a_note_refused_with_another_card_open_says_its_words() {
    let dir = std::env::temp_dir().join(format!("moonowl-pinned-{}-unsaid", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("notes.pdf");
    std::fs::copy(fixture::notes_pdf(), &path).unwrap();
    let path = path.to_string_lossy().into_owned();
    let mut reader = fit_page(&path);
    // Another program writes the file before the watch has said so, and
    // a new note is begun while the write is under way.
    let refused = |reader: &mut Reader, typed: &str| {
        reader.type_text(typed);
        moonowl::markup::add_pinned(&path, 1, (400.0, 100.0), "Theirs.", "").unwrap();
        reader.while_writing(|reader| {
            reader.press_chord("mod+enter");
            reader.right_click_on_page(1, (0.2, 0.8));
            reader.click("[data-item=add-note]");
        });
        let notice = reader.state().notice;
        assert!(notice.contains("changed on disk"), "{notice}");
        assert!(
            notice.contains("Your words were not written: “")
                && notice.contains(&format!("{typed}”")),
            "{notice}"
        );
        reader.press("Escape");
        reader.document_changed(&path);
    };
    // A sticky note.
    reader.click(".note-spot");
    reader.click(".note-card-edit");
    refused(&mut reader, " Changed.");
    // A highlight's comment, in the second card beside the page.
    reader.click_nth(".note-card-edit", 1);
    refused(&mut reader, " Also.");
}

/// **A click on another comment keeps the words still owed.** A note
/// edited during another write waits for it, and a click on a comment's
/// card in the meantime does not put the words away.
#[test]
fn a_note_owed_survives_a_click_on_another_comment() {
    let dir = std::env::temp_dir().join(format!("moonowl-pinned-{}-other", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("notes.pdf");
    std::fs::copy(fixture::notes_pdf(), &path).unwrap();
    let path = path.to_string_lossy().into_owned();
    let mut reader = fit_page(&path);
    reader.while_writing(|reader| {
        reader.right_click_on_page(1, (0.2, 0.8));
        reader.click("[data-item=add-note]");
        reader.type_text("New.");
        reader.click(".note-card-done");
        reader.click(".note-spot");
        reader.click(".note-card-edit");
        reader.type_text(" Changed.");
        // The second card is the highlight's comment.
        reader.click_nth(".note-card-text", 1);
    });
    reader.settle();
    let pinned: Vec<String> = (notes_in(&path).into_iter())
        .filter(|(_, pinned)| *pinned)
        .map(|(text, _)| text)
        .collect();
    assert!(
        pinned.contains(&"Check this against the second edition. Changed.".to_string()),
        "{pinned:?} {}",
        reader.state().notice
    );
}

/// **A note taken out takes its replies with it**, which would otherwise
/// answer nothing.
#[test]
fn a_note_removed_takes_its_replies() {
    use lopdf::{dictionary, Object};
    let dir = std::env::temp_dir().join(format!("moonowl-pinned-{}-replies", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("prose.pdf");
    std::fs::copy(fixture::prose_pdf(), &path).unwrap();
    let path = path.to_string_lossy().into_owned();
    moonowl::markup::add_pinned(&path, 1, (100.0, 100.0), "A question.", "").unwrap();
    moonowl::markup::add_pinned(&path, 1, (300.0, 300.0), "Another.", "").unwrap();
    let mut file = lopdf::Document::load(&path).unwrap();
    let page = *file.get_pages().get(&1).unwrap();
    let annots = |file: &lopdf::Document| -> Vec<Object> {
        let page = file.get_dictionary(page).unwrap();
        let list = file.dereference(page.get(b"Annots").unwrap()).unwrap().1;
        list.as_array().unwrap().clone()
    };
    let question = annots(&file)[0].as_reference().unwrap();
    let reply = file.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Text", "Rect" => vec![120.into(), 650.into(), 140.into(), 670.into()],
        "Contents" => Object::string_literal("An answer."), "IRT" => question,
    });
    let mut list = annots(&file);
    list.push(reply.into());
    let page = file.get_object_mut(page).unwrap().as_dict_mut().unwrap();
    page.set("Annots", list);
    file.save(&path).unwrap();
    assert_eq!(notes_in(&path).len(), 3);
    let notes = moonowl::render::open(&path).unwrap().notes_of(0);
    assert_eq!(
        moonowl::markup::set_pinned(&path, 1, &notes[0], "", ""),
        Ok(1),
        "and says how many replies went"
    );
    assert_eq!(notes_in(&path), [("Another.".to_string(), true)]);
}

/// **A note being written goes when its page does**: after a recompile
/// that leaves fewer pages, Done has nowhere to pin it, so it is not
/// written on another page.
#[test]
fn a_note_whose_page_went_is_not_written() {
    let dir = std::env::temp_dir().join(format!("moonowl-pinned-{}-gone", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("draft.pdf");
    fixture::draft(&path, 2);
    let path = path.to_string_lossy().into_owned();
    // Two across, so that the second page is on screen.
    let options = Options {
        settings: vec![
            ("fit_mode".into(), serde_json::json!("page")),
            ("spread_mode".into(), serde_json::json!("two")),
        ],
        ..Options::default()
    };
    let mut reader = Reader::open_with(&path, options);
    reader.right_click_on_page(2, (0.2, 0.2));
    reader.click("[data-item=add-note]");
    reader.type_text("Lost.");
    fixture::draft(std::path::Path::new(&path), 1);
    reader.document_changed(&path);
    reader.settle();
    assert!(reader.harness.query(".note-card").is_none());
    assert!(
        reader.state().notice.contains("not saved"),
        "{}",
        reader.state().notice
    );
    assert!(notes_in(&path).is_empty());
}

/// **Taking out every highlight takes their replies too.**
#[test]
fn highlights_removed_together_take_their_replies() {
    let path = highlight_with_reply("all");
    moonowl::markup::remove_all(&path, &[1]).unwrap();
    let said: Vec<String> = notes_in(&path).into_iter().map(|(text, _)| text).collect();
    assert_eq!(said, ["Check this against the second edition."]);
}

/// **A highlight's comment taken off takes the replies to it**, which
/// would otherwise answer nothing. The highlight stays.
#[test]
fn a_comment_removed_takes_its_replies() {
    let path = highlight_with_reply("uncomment");
    assert_eq!(
        moonowl::markup::set_note(&path, 1, 1, "", ""),
        Ok(1),
        "and says how many replies went"
    );
    let said: Vec<String> = notes_in(&path).into_iter().map(|(text, _)| text).collect();
    assert_eq!(said, ["Check this against the second edition."]);
    assert_eq!(moonowl::render::open(&path).unwrap().markup().len(), 1);
}

/// A copy of the notes fixture, with a sticky note that replies to its
/// highlight.
fn highlight_with_reply(name: &str) -> String {
    use lopdf::{dictionary, Object};
    let dir = std::env::temp_dir().join(format!("moonowl-{name}-{}-replies", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("notes.pdf");
    std::fs::copy(fixture::notes_pdf(), &path).unwrap();
    let path = path.to_string_lossy().into_owned();
    let mut file = lopdf::Document::load(&path).unwrap();
    let page = *file.get_pages().get(&1).unwrap();
    let list = |file: &lopdf::Document| -> Vec<Object> {
        let page = file.get_dictionary(page).unwrap();
        let list = file.dereference(page.get(b"Annots").unwrap()).unwrap().1;
        list.as_array().unwrap().clone()
    };
    // The fixture's highlight is second in the list.
    let highlight = list(&file)[1].as_reference().unwrap();
    let reply = file.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Text", "Rect" => vec![72.into(), 690.into(), 92.into(), 710.into()],
        "Contents" => Object::string_literal("An answer."), "IRT" => highlight,
    });
    let mut annots = list(&file);
    annots.push(reply.into());
    let page = file.get_object_mut(page).unwrap().as_dict_mut().unwrap();
    page.set("Annots", annots);
    file.save(&path).unwrap();
    path
}

/// **A note typed after its document was moved away is not lost.** The write
/// is refused, since there is no file to write into, and the words come back
/// in their card, where they can be copied.
#[cfg(unix)]
#[test]
fn a_note_on_a_document_moved_away_stays_in_its_card() {
    for close in [false, true] {
        let dir = std::env::temp_dir().join(format!(
            "moonowl-pinned-{}-moved-{close}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("prose.pdf");
        std::fs::copy(fixture::prose_pdf(), &path).unwrap();
        let path = path.to_string_lossy().into_owned();
        let mut reader = Reader::open(&path);
        std::fs::rename(&path, format!("{path}.moved")).expect("moved");
        reader.right_click_on_page(1, (0.5, 0.5));
        reader.click("[data-item=add-note]");
        reader.type_text("Look at the figure.");
        match close {
            true => reader.press_chord("mod+w"),
            false => reader.click_on_page(1, (0.8, 0.9)),
        }
        reader.settle();
        let notice = reader.state().notice;
        assert!(notice.contains("no longer where"), "{notice}");
        assert!(reader.harness.query(".note-card-field").is_some());
        assert!(reader.asks().is_empty(), "the window stays");
        // Refused once, they do not keep the window a second time.
        reader.press_chord("mod+w");
        reader.settle();
        assert_eq!(reader.asks(), [moonowl::app::Ask::Close]);
    }
}

/// **A note refused for good does not keep the window from closing.** Its
/// words stay in the card, and written again they would be refused again.
#[cfg(unix)]
#[test]
fn a_note_refused_for_good_lets_the_window_close() {
    use moonowl::app::Ask;
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("moonowl-pinned-{}-refused", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("prose.pdf");
    std::fs::copy(fixture::prose_pdf(), &path).unwrap();
    let path = path.to_string_lossy().into_owned();
    let mut reader = Reader::open_with(&path, Options::default());
    reader.right_click_on_page(1, (0.5, 0.5));
    reader.click("[data-item=add-note]");
    reader.type_text("Look at the figure.");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).expect("locked");
    reader.click(".note-card-done");
    reader.settle();
    let notice = reader.state().notice;
    reader.press_chord("mod+w");
    reader.settle();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).expect("unlocked");
    assert!(
        notice.ends_with("Your words are still in the field."),
        "{notice}"
    );
    assert_eq!(reader.asks(), [Ask::Close], "{}", reader.state().notice);
}

/// **A note's rich text is changed with its words**, so that Acrobat,
/// which shows `/RC` where there is one, shows the new words too.
#[test]
fn a_note_edited_changes_its_rich_text() {
    let dir = std::env::temp_dir().join(format!("moonowl-pinned-{}-rich", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("prose.pdf");
    std::fs::copy(fixture::prose_pdf(), &path).unwrap();
    let path = path.to_string_lossy().into_owned();
    moonowl::markup::add_pinned(&path, 1, (100.0, 100.0), "Old words", "").unwrap();
    let rich = |set: Option<&str>| {
        let mut document = lopdf::Document::load(&path).unwrap();
        let mut found = None;
        for object in document.objects.values_mut() {
            let Ok(dict) = object.as_dict_mut() else {
                continue;
            };
            if dict.get(b"Subtype").and_then(|s| s.as_name()).ok() == Some(b"Text") {
                if let Some(set) = set {
                    dict.set("RC", lopdf::Object::string_literal(set));
                }
                found = dict
                    .get(b"RC")
                    .and_then(|rc| rc.as_str())
                    .ok()
                    .map(<[u8]>::to_vec);
            }
        }
        if set.is_some() {
            document.save(&path).unwrap();
        }
        String::from_utf8_lossy(&found.unwrap_or_default()).into_owned()
    };
    rich(Some("<body><p>Old words</p></body>"));
    let note = moonowl::render::open(&path).unwrap().notes_of(0).remove(0);
    // A form feed, as text copied out of a PDF can carry, is not allowed
    // in XML.
    moonowl::markup::set_pinned(&path, 1, &note, "New &\u{c} better", "").unwrap();
    let now = rich(None);
    assert!(
        now.contains("New &amp; better") && !now.contains("Old"),
        "{now}"
    );
    assert!(!now.contains('\u{c}'), "{now:?}");
}

/// **A note refused for good can be put away.** Done shows its words again
/// with the reason; Escape then puts the card away rather than writing
/// the same words again, to be refused again.
#[cfg(unix)]
#[test]
fn a_note_refused_for_good_can_be_put_away() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("moonowl-pinned-{}-put-away", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("prose.pdf");
    std::fs::copy(fixture::prose_pdf(), &path).unwrap();
    let path = path.to_string_lossy().into_owned();
    let mut reader = Reader::open_with(&path, Options::default());
    reader.right_click_on_page(1, (0.5, 0.5));
    reader.click("[data-item=add-note]");
    reader.type_text("Look at the figure.");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).expect("locked");
    reader.click(".note-card-done");
    reader.settle();
    let shown = reader.harness.query(".note-card").is_some();
    reader.press("Escape");
    reader.settle();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).expect("unlocked");
    assert!(shown, "the words are shown again");
    assert!(
        reader.harness.query(".note-card").is_none(),
        "{}",
        reader.state().notice
    );
}

/// **Words refused for good belong to their card alone.** When the card
/// goes because its page did, the same words typed into a new note are
/// written.
#[cfg(unix)]
#[test]
fn words_refused_for_good_do_not_outlive_their_card() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("moonowl-pinned-{}-outlived", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("draft.pdf");
    fixture::draft(&path, 3);
    let path = path.to_string_lossy().into_owned();
    // Two pages side by side, so that the second is on screen.
    let options = Options {
        settings: vec![
            ("fit_mode".into(), serde_json::json!("page")),
            ("spread_mode".into(), serde_json::json!("two")),
        ],
        ..Options::default()
    };
    let mut reader = Reader::open_with(&path, options);
    reader.right_click_on_page(2, (0.5, 0.5));
    reader.click("[data-item=add-note]");
    reader.type_text("Look at the figure.");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).expect("locked");
    reader.click(".note-card-done");
    reader.settle();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).expect("unlocked");
    assert!(reader.harness.query(".note-card").is_some(), "refused");
    // A recompile leaves one page, so the card has nowhere to stand.
    fixture::draft(std::path::Path::new(&path), 1);
    reader.document_changed(&path);
    reader.settle();
    assert!(reader.harness.query(".note-card").is_none());
    reader.right_click_on_page(1, (0.5, 0.5));
    reader.click("[data-item=add-note]");
    reader.type_text("Look at the figure.");
    reader.click(".note-card-done");
    reader.settle();
    assert_eq!(
        notes_in(&path),
        [("Look at the figure.".to_string(), true)],
        "{}",
        reader.state().notice
    );
}

/// **The card of a note being read follows its page** when undo moves the
/// pages, rather than staying over whichever page took the number.
#[test]
fn a_note_card_follows_its_page() {
    let dir = std::env::temp_dir().join(format!("moonowl-pinned-{}-follows", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("draft.pdf");
    fixture::draft(&path, 3);
    let path = path.to_string_lossy().into_owned();
    moonowl::markup::add_pinned(&path, 3, (100.0, 100.0), "On the third page.", "").unwrap();
    let options = Options {
        settings: vec![
            ("fit_mode".into(), serde_json::json!("page")),
            ("spread_mode".into(), serde_json::json!("two")),
        ],
        ..Options::default()
    };
    let mut reader = Reader::open_with(&path, options);
    // The first page out, so that the note is on the second.
    reader.click(".chip.title");
    reader.click("[data-item=arrange]");
    reader.settle();
    reader.click("[data-item=remove-pages]");
    reader.click("[data-item=save-into]");
    reader.settle();
    reader.click(".page[data-page='2'] .note-spot");
    assert!(reader
        .harness
        .query(".page[data-page='2'] .note-card.read")
        .is_some());
    reader.press_chord("mod+z");
    reader.settle();
    assert!(
        reader
            .harness
            .query(".page[data-page='2'] .note-card")
            .is_none(),
        "the card is not over the page that took the number"
    );
    assert!(
        reader
            .harness
            .query(".page[data-page='3'] .note-card.read")
            .is_some(),
        "the card is over its note, back on the third page"
    );
}

/// **The card of a note goes with the note.** Undo takes a note just
/// pinned out of the file, and its card does not stay open over nothing.
#[test]
fn a_note_card_goes_with_its_note() {
    let dir = std::env::temp_dir().join(format!("moonowl-pinned-gone-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("prose.pdf");
    std::fs::copy(fixture::prose_pdf(), &path).unwrap();
    let path = path.to_string_lossy().into_owned();
    let mut reader = Reader::open_with(&path, Options::default());
    reader.right_click_on_page(1, (0.5, 0.5));
    reader.click("[data-item=add-note]");
    reader.type_text("Soon gone.");
    reader.click(".note-card-done");
    reader.settle();
    reader.click(".note-spot");
    assert!(reader.harness.query(".note-card.read").is_some());
    reader.press_chord("mod+z");
    reader.settle();
    assert!(notes_in(&path).is_empty());
    assert!(reader.harness.query(".note-card").is_none());
    // Escape is not spent on the card nobody can see: the first one puts
    // the selection away.
    reader.press_chord("mod+a");
    assert!(reader.harness.query(".selected").is_some());
    reader.press("Escape");
    assert!(reader.harness.query(".selected").is_none());
}

/// **A highlight taken out says how many replies went with it**, so that
/// the reader can be told.
#[test]
fn a_highlight_removed_counts_its_replies() {
    let path = highlight_with_reply("count");
    assert_eq!(moonowl::markup::remove(&path, 1, 1), Ok(1));
}

/// **A note pinned to a turned page is drawn where it was asked for**,
/// upright, and is found there: a note that does not turn with its page is
/// drawn from its top left corner.
#[test]
fn a_note_on_a_turned_page_is_where_it_was_pinned() {
    for turn in [90, 180, 270] {
        let dir = std::env::temp_dir().join(format!(
            "moonowl-pinned-{}-turned-{turn}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("turned.pdf");
        std::fs::copy(fixture::turned_pdf(turn), &path).unwrap();
        let path = path.to_string_lossy().into_owned();
        moonowl::markup::add_pinned(&path, 1, (100.0, 100.0), "Here.", "").unwrap();
        let document = moonowl::render::open(&path).unwrap();
        let rect = document.notes_of(0)[0].rect;
        assert_eq!((rect.left, rect.top), (100.0, 100.0), "{turn}");
        let size = document.size_of(0);
        let (width, height) = (size.width.round() as u32, size.height.round() as u32);
        let view = moonowl::layout::View {
            rotation: 0,
            crop: None,
        };
        let drawn = document.render_owned(0, width, height, view).unwrap();
        // The icon is yellow; where it is drawn, as a box of pixels.
        let yellow: Vec<(u32, u32)> = (0..width * height)
            .map(|at| (at % width, at / width))
            .filter(|&(x, y)| {
                let pixel = &drawn.bgra[((y * width + x) * 4) as usize..][..3];
                pixel[2] > 200 && pixel[1] > 150 && pixel[0] < 100
            })
            .collect();
        let left = yellow.iter().map(|(x, _)| *x).min().unwrap();
        let top = yellow.iter().map(|(_, y)| *y).min().unwrap();
        assert!(
            left.abs_diff(100) <= 2 && top.abs_diff(100) <= 2,
            "{turn}: {left}, {top}"
        );
    }
}

/// **A sticky note on a small page is an icon**, so its card opens over it
/// and can edit and remove it. A slide is small enough that the note's 20
/// points are more than 6% of its height.
#[test]
fn a_note_on_a_small_page_is_an_icon() {
    let dir = std::env::temp_dir().join(format!("moonowl-pinned-small-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("small.pdf");
    // Its third page is 400 by 300 points.
    std::fs::copy(fixture::inherited_pdf(), &path).unwrap();
    let path = path.to_string_lossy().into_owned();
    moonowl::markup::add_pinned(&path, 3, (50.0, 50.0), "Here.", "").unwrap();
    let document = moonowl::render::open(&path).unwrap();
    let notes = document.notes_of(2);
    assert_eq!(notes.len(), 1);
    assert!(notes[0].icon);
}

/// **A recoloured highlight keeps its replies**: it is changed in place,
/// so the replies still answer it, and taking it out takes them too.
#[test]
fn a_recoloured_highlight_keeps_its_replies() {
    let path = highlight_with_reply("recolour");
    moonowl::markup::recolour(&path, 1, 1, "#7bed9f").unwrap();
    let marks = moonowl::render::open(&path).unwrap().markup();
    assert_eq!(marks.len(), 1);
    assert_eq!(marks[0].index, 1, "the mark stays where it was");
    assert!(
        marks[0].color.eq_ignore_ascii_case("#7bed9f"),
        "{}",
        marks[0].color
    );
    assert_eq!(moonowl::markup::remove(&path, 1, 1), Ok(1));
    let said: Vec<String> = notes_in(&path).into_iter().map(|(text, _)| text).collect();
    assert_eq!(said, ["Check this against the second edition."]);
}

/// **A highlight with replies is not made another kind of mark**, since
/// it would be made again and the replies would answer nothing.
#[test]
fn a_highlight_with_replies_keeps_its_kind() {
    let path = highlight_with_reply("restyle");
    let refused =
        moonowl::markup::restyle(&path, 1, 1, moonowl::markup::Style::Underline).unwrap_err();
    assert!(refused.contains("replies"), "{refused}");
}

/// **A clean copy leaves out a reply without `/Type`**, with the
/// highlight it answers. The specification makes `/Type` optional on an
/// annotation, and pdfium follows no link to a dictionary that lacks it, so
/// lopdf finds the reply instead.
#[test]
fn a_clean_copy_leaves_out_a_reply_without_a_type() {
    let path = highlight_with_reply("untyped");
    let mut file = lopdf::Document::load(&path).unwrap();
    let page = *file.get_pages().get(&1).unwrap();
    let annots = (file.get_dictionary(page).unwrap())
        .get(b"Annots")
        .and_then(|annots| file.dereference(annots))
        .unwrap()
        .1
        .as_array()
        .unwrap()
        .clone();
    for annot in annots {
        let annot = annot.as_reference().unwrap();
        let entries = file.get_object_mut(annot).unwrap().as_dict_mut().unwrap();
        entries.remove(b"Type");
    }
    file.save(&path).unwrap();
    let copy = path.replace("notes.pdf", "clean.pdf");
    let highlights = moonowl::markup::Leaving {
        highlights: true,
        notes: false,
    };
    assert_eq!(
        moonowl::markup::copy_without(&path, &copy, highlights, true, None),
        Ok(2),
        "the highlight and the reply to it"
    );
    let said: Vec<String> = notes_in(&copy).into_iter().map(|(text, _)| text).collect();
    assert_eq!(said, ["Check this against the second edition."]);
    let copy = lopdf::Document::load(&copy).unwrap();
    let kept = (copy.objects.values()).any(|object| {
        object.as_dict().is_ok_and(|entries| {
            entries.get(b"Contents").and_then(|said| said.as_str()).ok() == Some(b"An answer.")
        })
    });
    assert!(!kept, "the reply is still in the file");
}

/// **A new note's icon has its top left where the click was**, with the
/// pages turned on screen too, where it is drawn as well as where it is
/// clicked. pdfium turns the icon's picture with the view, but not its
/// place.
#[test]
fn a_new_note_sits_at_the_click_whatever_the_turn_on_screen() {
    for turns in 0..4 {
        let dir = std::env::temp_dir().join(format!(
            "moonowl-pinned-{}-view-{turns}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("prose.pdf");
        std::fs::copy(fixture::prose_pdf(), &path).unwrap();
        let mut reader = fit_page(&path.to_string_lossy());
        for _ in 0..turns {
            reader.click(".chip.rotate-right");
        }
        reader.settle();
        let click = reader.point_on(1, (0.3, 0.3));
        reader.right_click_on_page(1, (0.3, 0.3));
        reader.click("[data-item=add-note]");
        reader.type_text("Here.");
        reader.click(".note-card-done");
        reader.settle();
        let (x, y, _, _) = reader.box_of(".note-spot").expect("the note's icon");
        assert!(
            (x - click.0).abs() < 1.5 && (y - click.1).abs() < 1.5,
            "{turns}: {x}, {y} against {click:?}"
        );
        // And the icon is drawn there: the page drawn turned as on screen
        // has the yellow icon's top left corner where the click was.
        let document = moonowl::render::open(&path.to_string_lossy()).unwrap();
        let size = document.size_of(0);
        let (mut width, mut height) = (size.width.round() as u32, size.height.round() as u32);
        if turns % 2 == 1 {
            std::mem::swap(&mut width, &mut height);
        }
        let view = moonowl::layout::View {
            rotation: turns * 90,
            crop: None,
        };
        let drawn = document.render_owned(0, width, height, view).unwrap();
        let yellow: Vec<(u32, u32)> = (0..width * height)
            .map(|at| (at % width, at / width))
            .filter(|&(x, y)| {
                let pixel = &drawn.bgra[((y * width + x) * 4) as usize..][..3];
                pixel[2] > 200 && pixel[1] > 150 && pixel[0] < 100
            })
            .collect();
        let left = yellow.iter().map(|(x, _)| *x).min().expect("a yellow icon");
        let top = yellow.iter().map(|(_, y)| *y).min().unwrap();
        let (want_left, want_top) = ((width as f32 * 0.3) as u32, (height as f32 * 0.3) as u32);
        // The yellow begins inside the icon's outline.
        assert!(
            left.abs_diff(want_left) <= 3 && top.abs_diff(want_top) <= 3,
            "{turns}: drawn at {left}, {top} against {want_left}, {want_top}"
        );
    }
}

/// **A note whose words are all taken out is removed, and the reader is
/// told so**, with the chord that puts it back.
#[test]
fn a_note_emptied_is_removed_and_said() {
    let dir = std::env::temp_dir().join(format!("moonowl-pinned-{}-emptied", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("prose.pdf");
    std::fs::copy(fixture::prose_pdf(), &path).unwrap();
    let path = path.to_string_lossy().into_owned();
    moonowl::markup::add_pinned(&path, 1, (300.0, 300.0), "Kept.", "").unwrap();
    let mut reader = Reader::open_with(&path, Options::default());
    reader.click(".note-spot");
    reader.click(".note-card-edit");
    reader.press_chord("mod+a");
    reader.press("Backspace");
    assert_eq!(reader.field(".note-card-field"), "");
    reader.click(".note-card-done");
    reader.settle();
    assert!(notes_in(&path).is_empty());
    let notice = reader.state().notice;
    assert!(
        notice.starts_with("With its words taken out, the note was removed.\nPress "),
        "{notice}"
    );
}

/// **A highlight's popup goes with it** when only the popup names the
/// other as its parent, and stays when it belongs to another annotation.
#[test]
fn a_popup_goes_with_its_parent_alone() {
    use lopdf::Object;
    let dir = std::env::temp_dir().join(format!("moonowl-popups-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // The fixture's highlight names its popup, and the popup names it.
    let kinds = |path: &str| -> Vec<Vec<u8>> {
        let file = lopdf::Document::load(path).unwrap();
        let page = *file.get_pages().get(&1).unwrap();
        let annots = file.get_dictionary(page).unwrap().get(b"Annots").unwrap();
        let annots = file
            .dereference(annots)
            .unwrap()
            .1
            .as_array()
            .unwrap()
            .clone();
        (annots.iter())
            .map(|annot| {
                let annot = file.dereference(annot).unwrap().1.as_dict().unwrap();
                annot.get(b"Subtype").unwrap().as_name().unwrap().to_vec()
            })
            .collect()
    };
    // The highlight is removed, or with `restyled` made an underline.
    let changed = |name: &str, restyled: bool, change: &dyn Fn(&mut lopdf::Document)| {
        let path = dir.join(name).to_string_lossy().into_owned();
        let mut file = lopdf::Document::load(fixture::notes_pdf()).unwrap();
        change(&mut file);
        file.save(&path).unwrap();
        let at = kinds(&path)
            .iter()
            .position(|kind| kind == b"Highlight")
            .unwrap();
        match restyled {
            true => moonowl::markup::restyle(&path, 1, at, moonowl::markup::Style::Underline),
            false => moonowl::markup::remove(&path, 1, at).map(drop),
        }
        .unwrap();
        kinds(&path).iter().any(|kind| kind == b"Popup")
    };
    let subtype = |file: &lopdf::Document, kind: &[u8]| {
        (file.objects.iter())
            .find(|(_, object)| {
                object.as_dict().is_ok_and(|dict| {
                    dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(kind)
                })
            })
            .map(|(id, _)| *id)
            .unwrap()
    };
    let parent_only = |file: &mut lopdf::Document| {
        let highlight = subtype(file, b"Highlight");
        let dict = file
            .get_object_mut(highlight)
            .unwrap()
            .as_dict_mut()
            .unwrap();
        dict.remove(b"Popup");
    };
    let popup_left = changed("parent-only.pdf", false, &parent_only);
    assert!(!popup_left, "a popup that names the highlight goes with it");
    // Made another kind of mark, the highlight is not taken for one with
    // replies, and its popup goes.
    let popup_left = changed("parent-only-restyled.pdf", true, &parent_only);
    assert!(
        !popup_left,
        "a popup that names the restyled highlight goes"
    );
    let popup_left = changed("theirs.pdf", false, &|file| {
        let (sticky, popup) = (subtype(file, b"Text"), subtype(file, b"Popup"));
        let dict = file.get_object_mut(popup).unwrap().as_dict_mut().unwrap();
        dict.set("Parent", sticky);
    });
    assert!(popup_left, "a popup that names another annotation stays");
}

/// **Only a sticky note, a text box or a shape with words is a note**: a
/// file attached to the page says what it is, and a clean copy keeps it,
/// with the words it carries; a line with a comment is a note, and goes.
#[test]
fn an_attached_file_is_not_a_note() {
    use lopdf::{dictionary, Object};
    let dir = std::env::temp_dir().join(format!("moonowl-attached-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("attached.pdf");
    let mut file = lopdf::Document::load(fixture::prose_pdf()).unwrap();
    let rect = || vec![100.into(), 100.into(), 120.into(), 120.into()];
    let attached = file.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "FileAttachment", "Rect" => rect(),
        "Contents" => Object::string_literal("The data behind table 2"),
        "FS" => dictionary! { "Type" => "Filespec", "F" => Object::string_literal("data.csv") },
    });
    let line = file.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Line", "Rect" => rect(),
        "L" => vec![100.into(), 100.into(), 120.into(), 120.into()],
        "Contents" => Object::string_literal("Too long"),
    });
    let page = *file.get_pages().get(&1).unwrap();
    (file.get_dictionary_mut(page).unwrap()).set(
        "Annots",
        vec![Object::Reference(attached), Object::Reference(line)],
    );
    file.save(&path).unwrap();
    let path = path.to_string_lossy().into_owned();
    let said: Vec<String> = notes_in(&path).into_iter().map(|(text, _)| text).collect();
    assert_eq!(said, ["Too long"]);
    let copy = dir.join("clean.pdf").to_string_lossy().into_owned();
    assert_eq!(
        moonowl::markup::copy_without(&path, &copy, moonowl::markup::Leaving::ALL, true, None),
        Ok(1),
        "only the line"
    );
    let copy = lopdf::Document::load(&copy).unwrap();
    let kept = (copy.objects.values()).any(|object| {
        object.as_dict().is_ok_and(|entries| {
            entries.get(b"Subtype").and_then(|kind| kind.as_name()).ok() == Some(b"FileAttachment")
        })
    });
    assert!(kept, "the attached file stays");
}

/// **Words put back into the card while the button is still down stay
/// there**: the press writes them, the write is refused before the
/// release, and the release does not close the card they went back to,
/// since the write landing ended the press's sweep.
#[cfg(unix)]
#[test]
fn words_refused_during_a_click_stay_in_the_card() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("moonowl-pinned-{}-click", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("prose.pdf");
    std::fs::copy(fixture::prose_pdf(), &path).unwrap();
    let path = path.to_string_lossy().into_owned();
    let mut reader = Reader::open_with(&path, Options::default());
    reader.right_click_on_page(1, (0.5, 0.5));
    reader.click("[data-item=add-note]");
    reader.type_text("Look at the figure.");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).expect("locked");
    let (x, y) = reader.point_on(1, (0.2, 0.8));
    reader.harness.mouse_down_at(x, y);
    reader.settle();
    reader.harness.mouse_up_at(x, y);
    reader.settle();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).expect("unlocked");
    let notice = reader.state().notice;
    assert!(
        notice.ends_with("Your words are still in the field."),
        "{notice}"
    );
    assert!(
        reader.harness.query(".note-card.editing").is_some(),
        "{notice}"
    );
}

/// **A sticky note whose rectangle has no size is edited and removed like
/// any other.** It is listed at its corner, as large as a note's icon, and
/// is found there again.
#[test]
fn a_note_with_no_size_is_edited_and_removed() {
    let dir = std::env::temp_dir().join(format!("moonowl-pinned-{}-no-size", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("prose.pdf").to_string_lossy().into_owned();
    let mut document = lopdf::Document::load(fixture::prose_pdf()).unwrap();
    let note = document.add_object(lopdf::Dictionary::from_iter([
        ("Type", "Annot".into()),
        ("Subtype", "Text".into()),
        (
            "Rect",
            vec![100.into(), 600.into(), 100.into(), 600.into()].into(),
        ),
        ("Contents", lopdf::text_string("Look here")),
    ]));
    let page = document.get_pages()[&1];
    (document
        .get_object_mut(page)
        .unwrap()
        .as_dict_mut()
        .unwrap())
    .set("Annots", vec![note.into()]);
    document.save(&path).unwrap();
    let listed = || moonowl::render::open(&path).unwrap().notes_of(0);
    moonowl::markup::set_pinned(&path, 1, &listed()[0], "Changed", "").unwrap();
    assert_eq!(listed()[0].text, "Changed");
    moonowl::markup::set_pinned(&path, 1, &listed()[0], "", "").unwrap();
    assert!(listed().is_empty());
}
