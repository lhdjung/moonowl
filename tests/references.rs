//! References with no link behind them, such as "[3]" or "Figure 2",
//! followed with ⌘-click (Ctrl-click elsewhere) to the line that begins
//! with them. See `Viewer::follow_reference` and `refs.rs`.

use dioxus::html::Modifiers;
use moonowl::fixture;
use moonowl::harness::Reader;

/// ⌘ on a Mac, Ctrl elsewhere.
fn command() -> Modifiers {
    if cfg!(target_os = "macos") {
        Modifiers::META
    } else {
        Modifiers::CONTROL
    }
}

/// Click with the command key at a point in the page's own points, from
/// its top left.
fn follow(reader: &mut Reader, page: usize, x: f32, y: f32) {
    let (x, y) = reader.point_on(page, (x / 612.0, y / 792.0));
    reader.click_at_with(x, y, command());
}

#[test]
fn a_number_in_brackets_leads_to_its_entry_in_the_bibliography() {
    let mut reader = Reader::open(&fixture::references_pdf());
    // "[3]" begins its own line on page 1, which is not where it leads.
    follow(&mut reader, 1, 78.0, 188.0);
    assert!(
        reader.settled(|reader| reader.state().page == 5),
        "on page {}, told {:?}",
        reader.state().page,
        reader.state().notice
    );
}

#[test]
fn a_figure_leads_to_its_caption_and_not_to_a_sentence() {
    let mut reader = Reader::open(&fixture::references_pdf());
    follow(&mut reader, 1, 80.0, 228.0);
    assert!(reader.settled(|reader| reader.state().page == 3));
    // The caption, at 492pt down the page and not the sentence at 292pt,
    // is two thirds of the way down the window, with the figure above it.
    let (_, top) = reader.point_on(3, (0.0, 492.0 / 792.0));
    let (_, height) = reader.window();
    let down = top / height as f32;
    assert!(
        (0.6..0.75).contains(&down),
        "the caption is {down} of the way down"
    );
}

#[test]
fn a_reference_that_leads_nowhere_is_said() {
    let mut reader = Reader::open(&fixture::references_pdf());
    follow(&mut reader, 1, 100.0, 268.0);
    assert!(reader.settled(|reader| !reader.state().notice.is_empty()));
    assert_eq!(
        reader.state().notice,
        "No line in this document begins with Table 7."
    );
    assert_eq!(reader.state().page, 1);
}

#[test]
fn a_click_without_the_command_key_follows_nothing() {
    let mut reader = Reader::open(&fixture::references_pdf());
    reader.click_on_page(1, (78.0 / 612.0, 188.0 / 792.0));
    reader.later(1.0);
    assert_eq!(reader.state().page, 1);
}

/// **Looking a reference up holds up no highlight.** A long book takes a
/// while to read, and a highlight made meanwhile is written.
#[test]
fn a_highlight_is_made_while_a_reference_is_looked_up() {
    let dir = std::env::temp_dir().join(format!("moonowl-refs-mark-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory to write in");
    let path = dir.join("paper.pdf");
    std::fs::copy(fixture::long_references_pdf(), &path).expect("a copy of the fixture");
    let path = path.to_string_lossy().into_owned();
    let mut reader = Reader::open(&path);
    reader.while_answering(|reader| {
        // "Table 7", which leads nowhere, so the page stays where it is
        // whenever the answer comes.
        follow(reader, 1, 100.0, 268.0);
        reader.sweep_page(1, (0.12, 0.287), (0.4, 0.287));
        reader.click(".markup-swatch");
    });
    assert_eq!(
        moonowl::render::open(&path)
            .expect("reopens")
            .markup()
            .len(),
        1,
        "{}",
        reader.state().notice
    );
    // The look, which the highlight's reload put down, is begun again and
    // answers.
    assert!(
        reader.settled(
            |reader| reader.state().notice == "No line in this document begins with Table 7."
        ),
        "{}",
        reader.state().notice
    );
}

/// A reference looked up while a highlight is being written, which lets
/// go of the document before the new draft is back, is looked up again
/// once it is.
#[test]
fn a_reference_looked_up_during_a_highlight_is_looked_up_after_it() {
    let dir = std::env::temp_dir().join(format!("moonowl-refs-during-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory to write in");
    let path = dir.join("paper.pdf");
    std::fs::copy(fixture::long_references_pdf(), &path).expect("a copy of the fixture");
    let path = path.to_string_lossy().into_owned();
    let mut reader = Reader::open(&path);
    reader.while_writing(|reader| {
        reader.sweep_page(1, (0.12, 0.287), (0.4, 0.287));
        reader.click(".markup-swatch");
        follow(reader, 1, 100.0, 268.0);
    });
    assert!(
        reader.settled(
            |reader| reader.state().notice == "No line in this document begins with Table 7."
        ),
        "{}",
        reader.state().notice
    );
}

/// **Resting on a reference shows where it leads**, as resting on a link
/// does: a card with the line it leads to, which goes where it leads when
/// clicked. A reference that leads nowhere shows no card.
#[test]
fn resting_on_a_reference_shows_where_it_leads() {
    let mut reader = Reader::open(&fixture::references_pdf());
    let (x, y) = reader.point_on(1, (78.0 / 612.0, 188.0 / 792.0));
    reader.point_to(x, y);
    assert!(reader.harness.query(".glance").is_none(), "not at once");
    reader.later(0.5);
    assert!(reader.settled(|reader| reader.harness.query(".glance").is_some()));
    assert_eq!(reader.attribute_all(".glance", "data-shows"), ["5"]);
    assert_eq!(reader.state().page, 1, "and nothing moved");
    reader.click(".glance-strip");
    assert!(reader.harness.query(".glance").is_none());
    assert_eq!(reader.state().page, 5, "the click went where it leads");

    let mut reader = Reader::open(&fixture::references_pdf());
    let (x, y) = reader.point_on(1, (100.0 / 612.0, 268.0 / 792.0));
    reader.point_to(x, y);
    reader.later(0.5);
    reader.settle();
    assert!(
        reader.harness.query(".glance").is_none(),
        "Table 7 is nowhere"
    );
    assert!(reader.state().notice.is_empty(), "and nothing is said");
}

/// A reference hidden under the card does not take the card's place when
/// the pointer crosses it on the card.
#[test]
fn a_reference_under_the_card_does_not_replace_it() {
    let mut reader = Reader::open(&fixture::references_pdf());
    let (x, y) = reader.point_on(1, (78.0 / 612.0, 188.0 / 792.0));
    let (under_x, under_y) = reader.point_on(1, (100.0 / 612.0, 268.0 / 792.0));
    reader.point_to(x, y);
    reader.later(0.5);
    assert!(reader.settled(|reader| reader.harness.query(".glance").is_some()));
    let card = reader.harness.query(".glance").unwrap();
    let rect = reader.harness.layout_rect_of(card);
    assert!(rect.y < under_y && under_y < rect.y + rect.height);
    reader.point_to(under_x, under_y);
    reader.later(1.0);
    assert_eq!(reader.attribute_all(".glance", "data-shows"), ["5"]);
}
