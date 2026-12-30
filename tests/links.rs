//! The document's own links, the pages it numbers its own way, and the field
//! that takes a number.
//!
//! `fixture::links_pdf` is a book that numbers its front matter i, ii, iii,
//! with the links in it as well. It is written in Rust, so that `cargo test`
//! needs cargo and nothing else.
//!
//! Everything here is asked of the interface: a link is a node with an area,
//! a jump is the page the toolbar then says, and an address handed to the
//! system is one the harness wrote down rather than one a browser opened.

use moonowl::fixture;
use moonowl::harness::{Options, Reader};

/// Six pages: two links on the first, a `/GoTo` action on the second, a link
/// that points nowhere on the third, and `/PageLabels` over all of them.
fn linked() -> Reader {
    Reader::open(&fixture::links_pdf())
}

/// The links the interface is showing, as (left, top, width, height) in CSS
/// pixels relative to the window — which is what a reader would point at.
fn link_areas(reader: &Reader) -> Vec<(f32, f32, f32, f32)> {
    reader
        .harness
        .query_all(".link")
        .into_iter()
        .map(|node| {
            let rect = reader.harness.layout_rect_of(node);
            (rect.x, rect.y, rect.width, rect.height)
        })
        .collect()
}

#[test]
fn a_link_is_a_node_where_the_document_says_it_is() {
    let reader = linked();
    let areas = link_areas(&reader);
    // Two on page one, and the pages after it are in the mounting window: the
    // `/GoTo` on page two is there as well, and the one that points nowhere is
    // not, whether or not page three is mounted.
    assert!(
        areas.len() >= 2,
        "page one's two links, at least: {areas:?}"
    );

    // The first link's area, from the file: 128 × 20 points, 72 from the left,
    // 72 from the top of a page 792 points tall — its bottom on the baseline
    // of 18pt type, as Word draws one. The width is the file's; the height
    // takes in the descenders below that line (Helvetica's are 0.21 em). The
    // tint is only as tall as the letters, so it never colours the line above.
    let (left, top, width, height) = areas[0];
    let page = reader.harness.query(".page").expect("a page is mounted");
    let page_rect = reader.harness.layout_rect_of(page);
    let scale = page_rect.width / 612.0;
    assert!(
        (width / scale - 128.0).abs() < 1.5,
        "the link keeps the width the file gives it: {width}"
    );
    let bottom = (top + height - page_rect.y) / scale;
    assert!(
        bottom >= 92.0 + 0.21 * 18.0 - 0.5,
        "the link reaches down to its descenders: {bottom}"
    );
    assert!(
        (top - page_rect.y) / scale <= 72.5,
        "the link is clicked from the top the file gives it: {top}"
    );
    let tint = reader.document.links_of(0)[0].tint;
    assert!(
        tint.height <= 1.2 * 18.0 && tint.top + tint.height >= 92.0 + 0.21 * 18.0 - 0.5,
        "the tint is as tall as its type: {tint:?}"
    );
    // And it starts where the page's own left margin does, which is the same
    // 72 points the text is set at.
    assert!(
        ((left - page_rect.x) / scale - 72.0).abs() < 1.5,
        "72 points in from the page's left edge, not the window's"
    );
}

#[test]
fn a_link_that_points_nowhere_is_not_a_link() {
    let reader = linked();
    // Asked of the renderer rather than of the DOM, because this is a question
    // about the *document*: page three carries a `/Link` annotation with
    // neither an action nor a destination, and what happens to it happens
    // before anything is mounted. A rectangle that does nothing when it is
    // clicked reads as the app being broken rather than as the document being
    // odd, so it is dropped.
    assert_eq!(reader.document.links_of(0).len(), 2, "page one's two");
    assert_eq!(reader.document.links_of(1).len(), 1, "page two's `/GoTo`");
    assert!(
        reader.document.links_of(2).is_empty(),
        "page three's points nowhere"
    );
}

/// Where each mounted link says it goes, off the name it gives a screen
/// reader — which is the only thing on a bare rectangle that says so, and is
/// therefore also how a test tells two of them apart.
fn destinations(reader: &Reader) -> Vec<String> {
    reader.attribute_all(".link", "aria-label")
}

/// Click the link that goes to `where_to`, whichever page it is on.
fn follow(reader: &mut Reader, where_to: &str) {
    let at = destinations(reader)
        .iter()
        .position(|name| name == where_to)
        .unwrap_or_else(|| panic!("no link to {where_to}: {:?}", destinations(reader)));
    reader.click_nth(".link", at);
}

/// **The click that puts a menu away is spent on that.** The View menu stays
/// up on purpose, and the press that closes it must not land on a
/// cross-reference and jump.
#[test]
fn a_click_that_closes_a_menu_does_not_follow_a_link() {
    let mut reader = linked();
    reader.click(".chip.fit");
    assert_eq!(reader.state().menu.as_deref(), Some("view"));
    follow(&mut reader, "Page 5 of this document");
    assert_eq!(reader.state().menu, None, "the menu went");
    assert_eq!(reader.state().label, "i", "and nothing else happened");

    follow(&mut reader, "Page 5 of this document");
    assert_eq!(reader.state().label, "2", "the next click is a click");
}

#[test]
fn following_a_link_goes_where_the_destination_says() {
    let mut reader = linked();
    assert_eq!(
        reader.state().label,
        "i",
        "the first page, as it is printed"
    );

    // The second link on page one: `/Dest [page five /XYZ null 400 null]`.
    follow(&mut reader, "Page 5 of this document");
    assert_eq!(
        reader.state().label,
        "2",
        "page five of the file, which is printed 2"
    );

    // And it lands where the destination says rather than at the top of the
    // page. `/XYZ null 400 null` on a page 792 points tall is 392 points down,
    // which is [`fixture::LINK_OFFSET`] of the way through it — so page five's
    // box has to start that far *above* the top of the document area.
    let mounted = reader.state().mounted;
    let at = mounted
        .iter()
        .position(|&page| page == 5)
        .expect("page five is mounted after jumping to it");
    let page = reader
        .harness
        .layout_rect_of(reader.harness.query_all(".page")[at]);
    let viewer = reader
        .harness
        .layout_rect_of(reader.harness.query(".viewer").expect("the document area"));
    let landed = (viewer.y - page.y) / page.height;
    assert!(
        (landed as f64 - fixture::LINK_OFFSET).abs() < 0.02,
        "{landed} of the way down page five, against {}",
        fixture::LINK_OFFSET
    );
}

#[test]
fn a_link_written_as_an_action_goes_the_same_place() {
    let mut reader = linked();
    // Page two's link is a `/GoTo` action rather than a `/Dest`, which is the
    // other of the two routes `links_of` follows. Page two has to be on screen
    // for it to be a node at all — the link layer is the mounting window's,
    // like everything else drawn over a page.
    reader.press("l");
    follow(&mut reader, "Page 6 of this document");
    assert_eq!(
        reader.state().label,
        "3",
        "page six of the file, which is printed 3"
    );
}

#[test]
fn a_link_out_of_the_document_is_handed_to_the_system() {
    let mut reader = linked();
    let before = reader.state().scroll;
    follow(&mut reader, "https://example.com/paper");
    assert_eq!(
        reader.opened(),
        vec!["https://example.com/paper".to_string()],
        "the address, once, and nothing opened"
    );
    assert_eq!(
        reader.state().scroll,
        before,
        "and the document did not move"
    );
    assert!(
        reader.state().notice.contains("example.com"),
        "the reader is told where it went: {:?}",
        reader.state().notice
    );
}

#[test]
fn back_returns_to_where_the_jump_started_and_forward_returns_again() {
    let mut reader = linked();
    // Somewhere that is not the top of the document, so that "back" has an
    // offset to put right as well as a page — but not a whole screenful,
    // which carries page one's links off the top of the window.
    reader.wheel(150.0);
    let started = reader.state().scroll;

    follow(&mut reader, "Page 5 of this document");
    assert_eq!(reader.state().label, "2");

    reader.press_chord("mod+[");
    assert_eq!(reader.state().label, "i", "back to the page we jumped from");
    assert!(
        (reader.state().scroll - started).abs() < 2.0,
        "and to the place on it: {} against {started}",
        reader.state().scroll
    );

    reader.press_chord("mod+]");
    assert_eq!(reader.state().label, "2", "forward again");
}

/// **The way back is on screen after a link**, not only on ⌘[.
#[test]
fn a_followed_link_offers_the_way_back() {
    let mut reader = linked();
    assert!(reader.harness.query_all(".back-chip").is_empty());
    follow(&mut reader, "Page 5 of this document");
    assert_eq!(
        reader.harness.text_content(".back-go").trim(),
        "Back to page i"
    );
    reader.click(".back-go");
    assert_eq!(reader.state().label, "i", "back to the page we jumped from");
    assert!(
        reader.harness.query_all(".back-chip").is_empty(),
        "and gone"
    );

    follow(&mut reader, "Page 5 of this document");
    reader.click(".back-close");
    assert!(
        reader.harness.query_all(".back-chip").is_empty(),
        "put away"
    );
    assert_eq!(reader.state().label, "2", "without moving");
}

/// **The chip puts itself away after a few seconds**, and the timer of an
/// earlier link does not take down the chip a later link raised.
#[test]
fn the_way_back_goes_away_on_its_own() {
    use moonowl::emit::{Event, News};
    let mut reader = linked();
    let timeout = |offers| News {
        event: Event::BackTimeout(offers),
        target: None,
    };
    follow(&mut reader, "Page 5 of this document");
    reader.click(".back-close");
    reader.press_chord("mod+[");
    follow(&mut reader, "Page 5 of this document");
    assert!(!reader.harness.query_all(".back-chip").is_empty());
    reader.deliver(timeout(1));
    assert!(
        !reader.harness.query_all(".back-chip").is_empty(),
        "not the first link's to put away"
    );
    reader.deliver(timeout(2));
    assert!(
        reader.harness.query_all(".back-chip").is_empty(),
        "and the second link's timer does"
    );
}

/// **A pointer over the chip keeps it up**, and taking the pointer off it
/// starts the time again.
#[test]
fn the_way_back_stays_while_the_pointer_is_on_it() {
    use moonowl::emit::{Event, News};
    let mut reader = linked();
    let timeout = |offers| News {
        event: Event::BackTimeout(offers),
        target: None,
    };
    follow(&mut reader, "Page 5 of this document");
    let (x, y) = reader.harness.center_of(".back-chip");
    reader.point_to(x, y);
    reader.deliver(timeout(1));
    assert!(
        !reader.harness.query_all(".back-chip").is_empty(),
        "up while the pointer is on it"
    );
    reader.point_to(x - 300.0, y - 300.0);
    reader.deliver(timeout(1));
    assert!(
        !reader.harness.query_all(".back-chip").is_empty(),
        "the time starts again when the pointer leaves"
    );
    reader.deliver(timeout(2));
    assert!(
        reader.harness.query_all(".back-chip").is_empty(),
        "and then it goes"
    );
}

/// **The chip is the way back from a link and nothing else**: another jump
/// puts it away, and so does using the way back by key.
#[test]
fn the_way_back_goes_after_another_jump() {
    let mut reader = linked();
    follow(&mut reader, "Page 5 of this document");
    assert!(!reader.harness.query_all(".back-chip").is_empty());
    reader.press("End");
    assert!(
        reader.harness.query_all(".back-chip").is_empty(),
        "End is a jump of the reader's own"
    );
    reader.press_chord("mod+[");
    assert_eq!(
        reader.state().label,
        "2",
        "back from End to the link's page"
    );
    reader.press_chord("mod+[");
    assert_eq!(reader.state().label, "i", "and back from the link");
    assert!(reader.harness.query_all(".back-chip").is_empty());
}

/// **A search moves the reader, and ⌘[ brings them back** — to where they
/// were before it, not through each match.
#[test]
fn a_search_is_a_jump_back_from() {
    let mut reader = Reader::open(&moonowl::fixture::prose_pdf());
    reader.press("l");
    reader.press("l");
    reader.press("l");
    let started = reader.state().page;
    reader.press_chord("mod+f");
    reader.type_text("needle");
    reader.scan_out();
    reader.press_chord("mod+g");
    reader.press_chord("mod+g");
    assert_ne!(reader.state().page, started);
    reader.press("Escape");
    reader.press_chord("mod+[");
    assert_eq!(reader.state().page, started);
}

#[test]
fn the_end_of_the_history_says_so() {
    let mut reader = linked();
    reader.press_chord("mod+[");
    assert!(
        reader.state().notice.contains("further back"),
        "a shortcut that did nothing is indistinguishable from one that is \
         not bound: {:?}",
        reader.state().notice
    );
    reader.press_chord("mod+]");
    assert!(reader.state().notice.contains("further forward"));
}

#[test]
fn scrolling_is_not_a_jump() {
    let mut reader = linked();
    // The distinction the whole history rests on: moving *through* a document
    // leaves no trace. Four screenfuls and a page turn, and there is still
    // nowhere to go back to.
    reader.wheel_screen();
    reader.wheel_screen();
    reader.press("l");
    reader.press_chord("mod+[");
    assert!(
        reader.state().notice.contains("further back"),
        "scrolling and turning pages are not places to come back to"
    );
}

#[test]
fn a_document_numbers_its_own_pages() {
    let mut reader = linked();
    assert_eq!(reader.state().label, "i");
    assert_eq!(
        reader.state().pages,
        6,
        "six pages, whatever they are called"
    );

    // Down to the body, which starts again at 1.
    for _ in 0..3 {
        reader.press("l");
    }
    assert_eq!(reader.state().label, "1", "the fourth page is printed 1");
    assert_eq!(
        fixture::LABELS,
        ["i", "ii", "iii", "1", "2", "3"],
        "the fixture's own list, so this test names what it is asserting"
    );
}

#[test]
fn the_field_takes_a_label_first_and_a_position_second() {
    let mut reader = linked();
    // "3" is the label of page six and also the position of page three. The
    // label wins, which is what makes a number off an index find what the
    // index meant.
    reader.press("p");
    reader.type_text("3");
    reader.press("Enter");
    assert_eq!(
        reader.state().label,
        "3",
        "page six of the file, whose label is 3 — not page three, whose label \
         is iii"
    );
    assert!(reader.state().mounted.contains(&6));

    // "iii" is a label and nothing else, so there is only one answer.
    reader.press("p");
    reader.type_text("iii");
    reader.press("Enter");
    assert_eq!(reader.state().label, "iii");
    assert!(reader.state().mounted.contains(&3));
}

/// **A number past the end goes to the end, and says nothing about it.**
/// This is ⌘9 in a browser with four tabs open: it goes to the fourth. The
/// notice is kept for what cannot be clamped — text that is neither a label
/// this document uses nor a number at all.
#[test]
fn a_number_past_the_end_goes_to_the_end_and_a_word_is_said() {
    let mut reader = linked();
    reader.press("p");
    reader.type_text("99");
    reader.press("Enter");
    assert_eq!(
        reader.state().label,
        "3",
        "the sixth page of six, which this document calls 3",
    );
    assert!(reader.state().mounted.contains(&6));
    assert_eq!(reader.state().notice, "", "and nothing was said about it");

    // The other end, for the same reason: 0 is the first page, and so is -1.
    reader.press("p");
    reader.type_text("0");
    reader.press("Enter");
    assert_eq!(reader.state().label, "i");
    reader.press("p");
    reader.type_text("3");
    reader.press("Enter");
    reader.press("p");
    reader.type_text("-1");
    reader.press("Enter");
    assert_eq!(reader.state().label, "i");

    // And what cannot be clamped is still said out loud.
    reader.press("p");
    reader.type_text("xii");
    reader.press("Enter");
    assert!(
        reader.state().notice.contains("no page xii"),
        "{:?}",
        reader.state().notice
    );
    assert_eq!(
        reader.state().label,
        "i",
        "and the field goes back to naming the page the reader is on"
    );
}

#[test]
fn typing_in_the_field_does_not_drive_the_document() {
    let mut reader = linked();
    let before = reader.state().scroll;
    reader.press("p");
    // "j" is scroll down and " " is a screen down, everywhere else in this
    // reader. In the field they are two characters.
    reader.type_text("j 2");
    assert_eq!(reader.state().scroll, before, "the document stayed put");
    reader.press("Escape");
    assert_eq!(
        reader.state().label,
        "i",
        "and Escape puts the current page back in the field"
    );
    // The keyboard comes back with it.
    reader.press("j");
    assert!(
        reader.state().scroll > before,
        "the reader has its keys back"
    );
}

#[test]
fn the_field_is_a_jump() {
    let mut reader = linked();
    reader.wheel_screen();
    let started = reader.state().scroll;
    reader.press("p");
    reader.type_text("iii");
    reader.press("Enter");
    reader.press_chord("mod+[");
    assert!(
        (reader.state().scroll - started).abs() < 2.0,
        "typing a page number is a jump, so back comes back: {} against {started}",
        reader.state().scroll
    );
}

#[test]
fn the_numbers_printed_on_an_offprint_are_read_off_the_paper() {
    // No `/PageLabels`, and 407 at the foot of the first page: the label is
    // what the paper says, the count follows it, and a citation finds its
    // page.
    let mut reader = Reader::open_with(&fixture::offprint_pdf(), Options::default());
    assert_eq!(reader.state().label, "407");
    assert_eq!(reader.harness.text_content(".of").trim(), "of 425");
    reader.press("p");
    reader.type_text("412");
    reader.press("Enter");
    assert_eq!(reader.state().label, "412");
    assert!(
        reader.state().mounted.contains(&6),
        "412 is the sixth page of the file: {:?}",
        reader.state().mounted
    );

    // 1 is the first page by position, and a number between the count and
    // the first printed one is before the start, not past the end.
    reader.press("p");
    reader.type_text("1");
    reader.press("Enter");
    assert_eq!(reader.state().label, "407");
    reader.press("p");
    reader.type_text("412");
    reader.press("Enter");
    reader.press("p");
    reader.type_text("200");
    reader.press("Enter");
    assert_eq!(reader.state().label, "407", "before the start");
    reader.press("p");
    reader.type_text("999");
    reader.press("Enter");
    assert_eq!(reader.state().label, "425", "past the end");
    assert_eq!(reader.state().notice, "");
}

#[test]
fn the_count_is_a_menu_that_chooses_the_numbering() {
    let mut reader = Reader::open_with(&fixture::offprint_pdf(), Options::default());
    reader.click(".of.choice");
    let rows = reader.text_all(".menu.numbering .menu-item");
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert!(
        rows[0].contains("407 of 425") && rows[1].contains("1 of 19"),
        "{rows:?}"
    );
    reader.click_nth(".menu.numbering .menu-item", 1);
    assert_eq!(reader.state().label, "1");
    assert_eq!(reader.harness.text_content(".of").trim(), "of 19");
    // And typing a number now means a place in the file.
    reader.press("p");
    reader.type_text("6");
    reader.press("Enter");
    assert!(
        reader.state().mounted.contains(&6),
        "{:?}",
        reader.state().mounted
    );
    // A document with nothing to choose between offers no menu.
    let reader = Reader::open_with(&fixture::contents_pdf(), Options::default());
    assert!(reader.harness.query(".of.choice").is_none());
}

#[test]
fn a_document_that_numbers_its_pages_1_to_n_says_nothing() {
    // The commoner case by a long way, and the one the app drops the list
    // for: `state().page` is the position, and it is also the label.
    let reader = Reader::open_with(&fixture::contents_pdf(), Options::default());
    assert_eq!(reader.state().page, 1);
    assert_eq!(reader.state().label, "1");
    assert!(
        reader.document.labels().is_empty(),
        "a list that restates the position is not carried"
    );
}

/// **A link is ramped from the page as drawn, not as recoloured.** Page one's
/// second link is over nothing, so under a dark theme it is the theme's paper.
/// Ramped from the recoloured page, where dark paper reads as ink, every link
/// would be a solid block of the link colour.
#[test]
fn a_link_over_nothing_is_paper_under_a_dark_theme() {
    let mut reader = Reader::open_with(
        &fixture::links_pdf(),
        Options {
            settings: vec![
                ("theme".into(), serde_json::json!("gruvbox")),
                ("follow_system_theme".into(), serde_json::json!(false)),
            ],
            ..Options::default()
        },
    );
    let (x, y, width, height) = link_areas(&reader)[1];
    let shot = reader.screenshot();
    let scale = shot.width as f32 / reader.window().0 as f32;
    let pixel = shot.at(
        ((x + width / 2.0) * scale) as u32,
        ((y + height / 2.0) * scale) as u32,
    );
    assert_eq!(&pixel[..3], &[0x28, 0x28, 0x28], "Gruvbox's paper");
}

/// **A sweep can begin on a link.** The press bubbles up from the link's box,
/// and read in that box's coordinates it began the selection near the page's
/// top left instead of under the pointer.
#[test]
fn a_sweep_begun_on_a_link_selects_what_is_under_it() {
    let mut reader = linked();
    let (left, top, width, height) = link_areas(&reader)[0];
    let line = top + height * 0.6;
    reader.sweep((left + 2.0, line), (left + width * 1.6, line));
    reader.press_chord("mod+c");
    let copied = reader.copied();
    assert!(
        copied.last().is_some_and(|text| text.starts_with("Page 1")),
        "{copied:?}"
    );
}

/// **A sweep that ends on a link does not follow it.** Blitz makes a click
/// wherever the button comes up, so letting go of a selection over a link
/// left the page the reader was selecting on.
#[test]
fn a_sweep_let_go_of_on_a_link_does_not_follow_it() {
    let mut reader = linked();
    let (left, top, width, height) = link_areas(&reader)[0];
    let line = top + height * 0.6;
    let before = (reader.state().scroll, reader.opened());
    reader.sweep((left + width * 1.6, line), (left + 2.0, line));
    assert_eq!((reader.state().scroll, reader.opened()), before);
    reader.press_chord("mod+c");
    assert!(!reader.copied().is_empty(), "and the words are selected");
}

/// **A link to where the reader already is moves nothing**, so it does not
/// put the way back from an older link up again. The window is tall enough
/// that the end of the document is in it before either link is followed.
#[test]
fn a_link_that_moves_nothing_offers_no_way_back() {
    let mut reader = linked();
    reader.resize(800, 5500);
    follow(&mut reader, "Page 5 of this document");
    assert!(!reader.harness.query_all(".back-chip").is_empty());
    reader.click(".back-close");
    let at = reader.state().scroll;
    follow(&mut reader, "Page 6 of this document");
    assert_eq!(
        reader.state().scroll,
        at,
        "the end was already in the window"
    );
    assert!(
        reader.harness.query_all(".back-chip").is_empty(),
        "and the way back from the first link stays put away"
    );
}

/// The middle of the link that goes to `where_to`, in the window.
fn link_middle(reader: &Reader, where_to: &str) -> (f32, f32) {
    let at = destinations(reader)
        .iter()
        .position(|name| name == where_to)
        .unwrap_or_else(|| panic!("no link to {where_to}: {:?}", destinations(reader)));
    let (left, top, width, height) = link_areas(reader)[at];
    (left + width / 2.0, top + height / 2.0)
}

/// **Resting on a link shows where it leads**, after a moment, under the
/// link, and from the place the link names rather than from the top of the
/// page. Moving off the link takes the card away.
#[test]
fn resting_on_a_link_shows_where_it_leads() {
    let mut reader = linked();
    let (x, y) = link_middle(&reader, "Page 5 of this document");
    reader.point_to(x, y);
    assert!(reader.harness.query(".glance").is_none(), "not at once");
    reader.later(0.5);
    let card = reader.harness.query(".glance").expect("the card is up");
    assert_eq!(reader.attribute_all(".glance", "data-shows"), ["5"]);
    let from: f64 = reader.attribute_all(".glance", "data-from")[0]
        .parse()
        .unwrap();
    assert!(
        from < fixture::LINK_OFFSET && from > fixture::LINK_OFFSET - 0.2,
        "the band begins just above the place the link names: {from}"
    );
    let rect = reader.harness.layout_rect_of(card);
    assert!(rect.y > y, "under the link: {} against {y}", rect.y);
    assert_eq!(reader.state().label, "i", "and nothing moved");

    // Away from the link and not onto the card, it stays a moment for the
    // pointer to cross the gap, then goes.
    reader.point_to(x, 2.0);
    assert!(reader.harness.query(".glance").is_some(), "not at once");
    reader.later(0.4);
    assert!(
        reader.harness.query(".glance").is_none(),
        "gone with the pointer"
    );
    reader.later(0.5);
    assert!(
        reader.harness.query(".glance").is_none(),
        "and it does not come back"
    );
}

/// The middle of the card's strip, in the window.
fn card_middle(reader: &Reader) -> (f32, f32) {
    let strip = reader
        .harness
        .query(".glance-strip")
        .expect("the card is up");
    let rect = reader.harness.layout_rect_of(strip);
    (rect.x + rect.width / 2.0, rect.y + rect.height / 2.0)
}

/// **The pointer can move onto the card's strip**, which keeps the card up,
/// and leaving the strip takes it down a moment later. A press on the strip goes where the
/// link leads.
#[test]
fn the_card_stays_while_the_pointer_is_on_it() {
    let mut reader = linked();
    let (x, y) = link_middle(&reader, "Page 5 of this document");
    reader.point_to(x, y);
    reader.later(0.5);
    let (cx, cy) = card_middle(&reader);
    reader.point_to(cx, cy);
    reader.later(1.0);
    assert!(
        reader.harness.query(".glance").is_some(),
        "held by the pointer"
    );
    reader.point_to(x, 2.0);
    reader.later(0.4);
    assert!(
        reader.harness.query(".glance").is_none(),
        "and gone a moment after it leaves the card"
    );

    reader.point_to(x, y);
    reader.later(0.5);
    let (cx, cy) = card_middle(&reader);
    reader.point_to(cx, cy);
    assert_eq!(reader.text_all(".glance-label"), ["Go to page 2"]);
    reader.click(".glance-strip");
    assert!(reader.harness.query(".glance").is_none());
    assert_eq!(
        reader.state().label,
        "2",
        "the click went where the link leads"
    );
}

/// The pointer on the page the card shows keeps the card up too, not only
/// on its strip.
#[test]
fn the_card_stays_while_the_pointer_is_on_its_page() {
    let mut reader = linked();
    let (x, y) = link_middle(&reader, "Page 5 of this document");
    reader.point_to(x, y);
    reader.later(0.5);
    let card = reader.harness.query(".glance").expect("the card is up");
    let rect = reader.harness.layout_rect_of(card);
    reader.point_to(x, rect.y + rect.height * 0.75);
    reader.later(1.0);
    assert!(
        reader.harness.query(".glance").is_some(),
        "held by the pointer on its page"
    );
    reader.point_to(x, rect.y + rect.height + 40.0);
    reader.later(0.4);
    assert!(
        reader.harness.query(".glance").is_none(),
        "and gone a moment after it leaves the card"
    );
}

/// A press on the strip puts away an open menu, as a press anywhere else
/// does.
#[test]
fn a_press_on_the_strip_puts_a_menu_away() {
    let mut reader = linked();
    let (x, y) = link_middle(&reader, "Page 5 of this document");
    reader.point_to(x, y);
    reader.later(0.5);
    reader.click(".chip.title");
    assert!(reader.harness.query(".menu").is_some(), "a menu is open");
    reader.click(".glance-strip");
    assert!(reader.harness.query(".menu").is_none(), "and put away");
    assert_eq!(reader.state().label, "2");
}

/// The rest of the card lets the pointer through: a press on the text under
/// it does not go where the link leads, and the card goes.
#[test]
fn the_card_does_not_take_a_press_on_the_text_under_it() {
    let mut reader = linked();
    let (x, y) = link_middle(&reader, "Page 5 of this document");
    reader.point_to(x, y);
    reader.later(0.5);
    let card = reader.harness.query(".glance").expect("the card is up");
    let rect = reader.harness.layout_rect_of(card);
    let strip = reader.harness.query(".glance-strip").expect("a strip");
    let strip = reader.harness.layout_rect_of(strip);
    assert!(
        (strip.y - rect.y).abs() < 3.0,
        "the strip is next to the link"
    );
    let (px, py) = (x, rect.y + rect.height * 0.75);
    reader.point_to(px, py);
    reader.click_at(px, py);
    reader.later(0.5);
    assert_eq!(reader.state().label, "i", "nothing was followed");
    assert!(reader.harness.query(".glance").is_none(), "the card went");
    // The press reaches the page: two of them select the word there, which
    // offers the highlight colours.
    reader.point_to(x, y);
    reader.later(0.5);
    assert!(
        reader.harness.query(".glance").is_some(),
        "the card is up again"
    );
    reader.double_click_at(px, py);
    assert!(
        reader.harness.query(".markup-copy").is_some(),
        "a word under the card was selected"
    );
}

/// The pointer that leaves the link and comes back before the card has gone
/// keeps the card up, rather than taking it down and putting it up again.
#[test]
fn coming_back_to_the_link_keeps_the_card() {
    let mut reader = linked();
    let (x, y) = link_middle(&reader, "Page 5 of this document");
    reader.point_to(x, y);
    reader.later(0.5);
    reader.point_to(x, 2.0);
    reader.point_to(x, y);
    reader.later(0.1);
    assert!(reader.harness.query(".glance").is_some(), "not taken down");
    reader.later(1.0);
    assert!(
        reader.harness.query(".glance").is_some(),
        "and not taken down later"
    );
}

/// The pointer that leaves the link a second time is given the whole
/// moment again: the timer armed the first time does not take the card.
#[test]
fn leaving_the_link_again_gives_the_whole_moment_again() {
    let mut reader = linked();
    let (x, y) = link_middle(&reader, "Page 5 of this document");
    reader.point_to(x, y);
    reader.later(0.5);
    reader.point_to(x, 2.0);
    reader.later(0.2);
    reader.point_to(x, y);
    reader.later(0.05);
    reader.point_to(x, 2.0);
    reader.later(0.1);
    assert!(reader.harness.query(".glance").is_some(), "not taken early");
    reader.later(0.3);
    assert!(reader.harness.query(".glance").is_none(), "taken in time");
}

/// Going from the card's strip back to the link keeps the card up.
#[test]
fn going_back_from_the_card_to_the_link_keeps_the_card() {
    let mut reader = linked();
    let (x, y) = link_middle(&reader, "Page 5 of this document");
    reader.point_to(x, y);
    reader.later(0.5);
    let (cx, cy) = card_middle(&reader);
    reader.point_to(cx, cy);
    reader.point_to(x, y);
    assert!(reader.harness.query(".glance").is_some(), "not taken down");
    reader.later(1.0);
    assert!(reader.harness.query(".glance").is_some(), "nor later");
}

/// The card's own button turns the previews off, and the notice says how to
/// turn them back on.
#[test]
fn the_card_can_turn_the_previews_off() {
    let mut reader = linked();
    let (x, y) = link_middle(&reader, "Page 5 of this document");
    reader.point_to(x, y);
    reader.later(0.5);
    let (cx, cy) = card_middle(&reader);
    reader.point_to(cx, cy);
    reader.click(".glance-off");
    assert!(reader.harness.query(".glance").is_none());
    assert_eq!(
        reader.state().label,
        "i",
        "the button is not a press on the card"
    );
    assert!(reader.state().notice.contains("Settings"));
    reader.point_to(x, 2.0);
    reader.point_to(x, y);
    reader.later(0.5);
    assert!(
        reader.harness.query(".glance").is_none(),
        "the next link shows no card"
    );
}

/// A link that is followed leaves no card behind, and a scroll takes the
/// card away, since the link has moved from under the pointer.
#[test]
fn following_or_scrolling_puts_the_card_away() {
    let mut reader = linked();
    let (x, y) = link_middle(&reader, "Page 5 of this document");
    reader.point_to(x, y);
    reader.later(0.5);
    assert!(reader.harness.query(".glance").is_some());
    // Turned with the pointer on the strip, which the scroll takes away
    // from under it.
    let (cx, cy) = card_middle(&reader);
    reader.point_to(cx, cy);
    reader.harness.wheel_at(cx, cy, 0.0, -40.0);
    reader.settle();
    assert!(
        reader.harness.query(".glance").is_none(),
        "a scroll puts it away"
    );
    reader.harness.wheel_at(cx, cy, 0.0, 40.0);
    reader.settle();
    reader.later(1.0);
    assert!(
        reader.harness.query(".glance").is_none(),
        "and it does not come back with the scroll"
    );

    let mut reader = linked();
    let (x, y) = link_middle(&reader, "Page 5 of this document");
    reader.point_to(x, y);
    reader.later(0.5);
    follow(&mut reader, "Page 5 of this document");
    assert!(
        reader.harness.query(".glance").is_none(),
        "a click follows the link"
    );
}

#[test]
fn link_previews_can_be_turned_off() {
    let options = Options {
        settings: vec![("show_link_previews".into(), serde_json::json!(false))],
        ..Options::default()
    };
    let mut reader = Reader::open_with(&fixture::links_pdf(), options);
    let (x, y) = link_middle(&reader, "Page 5 of this document");
    reader.point_to(x, y);
    reader.later(0.5);
    assert!(reader.harness.query(".glance").is_none());
}

/// A recompile that leaves fewer pages takes the card away. The card was
/// showing a page of the draft that has gone, and the new draft may not have
/// that page at all.
#[test]
fn a_new_draft_puts_the_card_away() {
    let dir = std::env::temp_dir().join(format!("moonowl-glance-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("paper.pdf");
    std::fs::copy(fixture::links_pdf(), &path).unwrap();
    let mut reader = Reader::open(&path.to_string_lossy());
    let (x, y) = link_middle(&reader, "Page 5 of this document");
    reader.point_to(x, y);
    reader.later(0.5);
    assert!(reader.harness.query(".glance").is_some());

    fixture::draft(&path, 2);
    reader.document_changed(&path.to_string_lossy());
    reader.settle();
    assert_eq!(reader.state().pages, 2);
    assert!(reader.harness.query(".glance").is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

/// **The card tints the links on the page it shows**, as the page itself
/// does. Drawn as a thumbnail is drawn, with nothing painted into it, a link
/// there would show in the colour it was printed in.
#[test]
fn the_card_tints_the_links_on_the_page_it_shows() {
    // Page five gains a link over its line of type, and page one's link to
    // it leads to the page's top, so that the line is in the card.
    let dir = std::env::temp_dir().join(format!("moonowl-glance-tint-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("links.pdf");
    use lopdf::{dictionary, Object};
    let mut document = lopdf::Document::load(fixture::links_pdf()).unwrap();
    let pages = document.get_pages();
    let (first, fifth) = (pages[&1], pages[&5]);
    let out = document.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Link",
        "Rect" => vec![72.into(), 695.into(), 300.into(), 720.into()],
        "Border" => vec![0.into(), 0.into(), 0.into()],
        "A" => dictionary! { "S" => "URI", "URI" => Object::string_literal("https://example.com") },
    });
    document
        .get_dictionary_mut(fifth)
        .unwrap()
        .set("Annots", vec![out.into()]);
    let annots = document
        .get_dictionary_mut(first)
        .unwrap()
        .get(b"Annots")
        .unwrap()
        .as_array()
        .unwrap()
        .clone();
    let internal = annots[1].as_reference().unwrap();
    document.get_dictionary_mut(internal).unwrap().set(
        "Dest",
        vec![
            fifth.into(),
            "XYZ".into(),
            Object::Null,
            790.into(),
            Object::Null,
        ],
    );
    document.save(&path).unwrap();

    let mut reader = Reader::open_with(
        &path.to_string_lossy(),
        Options {
            settings: vec![
                ("theme".into(), serde_json::json!("gruvbox")),
                ("follow_system_theme".into(), serde_json::json!(false)),
            ],
            ..Options::default()
        },
    );
    let (x, y) = link_middle(&reader, "Page 5 of this document");
    reader.point_to(x, y);
    reader.later(0.5);
    reader.settle();
    let card = reader.harness.query(".glance").expect("the card is up");
    let rect = reader.harness.layout_rect_of(card);
    let shot = reader.screenshot();
    let scale = shot.width as f32 / reader.window().0 as f32;
    let area = (
        (rect.x * scale) as u32,
        (rect.y * scale) as u32,
        ((rect.x + rect.width) * scale) as u32,
        ((rect.y + rect.height) * scale) as u32,
    );
    // Gruvbox's link colour, which the type under the link is drawn in.
    let tinted = 1.0 - shot.unlike([0x8e, 0xc0, 0x7c], area);
    assert!(tinted > 0.0, "no pixel of the card is in the link colour");
}

/// **The wait before a card goes up is the reader's to set**, and it is a
/// quarter of a second unless they set it.
#[test]
fn the_wait_before_a_card_is_a_setting() {
    let mut reader = linked();
    let (x, y) = link_middle(&reader, "Page 5 of this document");
    reader.point_to(x, y);
    reader.later(0.2);
    assert!(
        reader.harness.query(".glance").is_none(),
        "not before 250ms"
    );
    reader.later(0.1);
    assert!(reader.harness.query(".glance").is_some(), "up after 250ms");

    let mut reader = Reader::open_with(
        &fixture::links_pdf(),
        Options {
            settings: vec![("link_preview_after".into(), serde_json::json!(1000.0))],
            ..Options::default()
        },
    );
    reader.point_to(x, y);
    reader.later(0.5);
    assert!(
        reader.harness.query(".glance").is_none(),
        "not before a second"
    );
    reader.later(0.6);
    assert!(
        reader.harness.query(".glance").is_some(),
        "up after a second"
    );
}

/// **A window put away lets go of a link's preview too**, as it lets go
/// of its pages, and shows it again with them.
#[test]
fn a_window_put_away_lets_go_of_the_preview() {
    use moonowl::emit::{Event, News};
    let seen = |seen: bool| News {
        event: Event::Seen(seen),
        target: Some(moonowl::windows::MAIN.into()),
    };
    let mut reader = linked();
    let (x, y) = link_middle(&reader, "Page 5 of this document");
    reader.point_to(x, y);
    reader.later(0.5);
    assert!(reader.harness.query(".glance").is_some(), "the card is up");
    reader.deliver(seen(false));
    reader.later(61.0);
    assert!(reader.harness.query(".glance").is_none(), "put away");
    reader.deliver(seen(true));
    assert!(reader.harness.query(".glance").is_some(), "shown again");
}

/// A link much taller than the words in it, such as a figure with a line of
/// text, is clicked anywhere on it.
#[test]
fn a_linked_figure_with_words_in_it_keeps_its_size() {
    use lopdf::dictionary;
    let dir = std::env::temp_dir().join(format!("moonowl-links-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("figure.pdf").to_string_lossy().into_owned();
    let mut document = lopdf::Document::load(fixture::prose_pdf()).unwrap();
    let page = *document.get_pages().get(&1).unwrap();
    let link = document.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Link",
        "Rect" => vec![40.into(), 300.into(), 560.into(), 780.into()],
        "A" => dictionary! {
            "S" => "URI", "URI" => lopdf::Object::string_literal("https://example.com"),
        },
    });
    (document.get_dictionary_mut(page).unwrap()).set("Annots", vec![link.into()]);
    document.save(&path).unwrap();
    let read = moonowl::render::open(&path).unwrap();
    assert!(!read.text_of(0).chars.is_empty());
    let rect = read.links_of(0)[0].rect;
    assert!((rect.height - 480.0).abs() < 1.0, "{rect:?}");
}

/// A link on a dash is clicked anywhere in the rectangle the file gives it,
/// and tinted only where the dash is.
#[test]
fn a_link_on_a_dash_is_as_tall_as_the_file_says() {
    use lopdf::dictionary;
    let dir = std::env::temp_dir().join(format!("moonowl-links-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("dash.pdf").to_string_lossy().into_owned();
    let mut document = lopdf::Document::load(fixture::links_pdf()).unwrap();
    let page = *document.get_pages().get(&1).unwrap();
    let drawn = b"BT /F1 10 Tf 72 700 Td (-) Tj ET".to_vec();
    let drawn = document.add_object(lopdf::Stream::new(dictionary! {}, drawn));
    let link = document.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Link",
        "Rect" => vec![71.into(), 697.into(), 77.into(), 709.into()],
        "A" => dictionary! {
            "S" => "URI", "URI" => lopdf::Object::string_literal("https://example.com"),
        },
    });
    let page = document.get_dictionary_mut(page).unwrap();
    page.set("Contents", drawn);
    page.set("Annots", vec![link.into()]);
    document.save(&path).unwrap();
    let link = moonowl::render::open(&path).unwrap().links_of(0).remove(0);
    assert!((link.rect.height - 12.0).abs() < 0.1, "{link:?}");
    assert!(link.tint.height < 4.0, "{link:?}");
}

/// The card is over the lines under the link, and a link hidden there does
/// not take the card's place when the pointer crosses it on the card.
#[test]
fn a_link_under_the_card_does_not_replace_it() {
    use lopdf::dictionary;
    let dir = std::env::temp_dir().join(format!("moonowl-links-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("under.pdf").to_string_lossy().into_owned();
    let mut document = lopdf::Document::load(fixture::links_pdf()).unwrap();
    let pages = document.get_pages();
    let under = document.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Link",
        "Rect" => vec![72.into(), 540.into(), 200.into(), 560.into()],
        "Dest" => vec![pages[&4].into(), "Fit".into()],
    });
    let page = document.get_dictionary_mut(pages[&1]).unwrap();
    let annots = page.get_mut(b"Annots").unwrap().as_array_mut().unwrap();
    annots.push(under.into());
    document.save(&path).unwrap();

    let mut reader = Reader::open(&path);
    let (x, y) = link_middle(&reader, "Page 5 of this document");
    let (under_x, under_y) = link_middle(&reader, "Page 4 of this document");
    reader.point_to(x, y);
    reader.later(0.5);
    let card = reader.harness.query(".glance").expect("the card is up");
    let rect = reader.harness.layout_rect_of(card);
    assert!(
        rect.y < under_y && under_y < rect.y + rect.height,
        "the other link is under the card: {under_y} against {rect:?}"
    );
    reader.point_to(under_x, under_y);
    reader.later(1.0);
    assert_eq!(reader.attribute_all(".glance", "data-shows"), ["5"]);
}
