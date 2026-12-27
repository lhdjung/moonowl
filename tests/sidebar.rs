//! The panel on the left, driven headlessly.
//!
//! There is no thumbnail cache: a thumbnail belongs to its row and a row
//! exists only while it is in view. So the question for the thumbnails is
//! *is the column's mounting window doing its job*, which `src/sidebar.rs`
//! asks of the geometry directly and this file asks of the DOM.
//!
//! The rest is the table of contents, the marks, and the document getting
//! narrower when the panel opens.

use moonowl::fixture;
use moonowl::harness::{Options, Reader};

/// A twelve-page document that carries its own table of contents. See
/// `src/fixture.rs`: written in Rust so that `cargo test` needs cargo and
/// nothing else.
fn with_contents() -> Reader {
    Reader::open(&fixture::contents_pdf())
}

/// Four hundred pages of plain text, and no outline at all — which is the
/// commoner document of the two.
fn book() -> Reader {
    Reader::open(&Reader::book())
}

#[test]
fn the_panel_opens_and_shuts_and_is_remembered() {
    let config;
    {
        let mut reader = with_contents();
        assert_eq!(reader.state().sidebar, None, "shut, which is the default");
        reader.press_chord("mod+b");
        assert_eq!(reader.state().sidebar.as_deref(), Some("contents"));
        reader.press_chord("mod+b");
        assert_eq!(reader.state().sidebar, None);
        reader.press_chord("mod+b");
        config = reader.config.clone();
    }
    // A setting, like every other: the next run opens on it.
    let again = Reader::open_with(
        &fixture::contents_pdf(),
        Options {
            config,
            ..Default::default()
        },
    );
    assert_eq!(again.state().sidebar.as_deref(), Some("contents"));
}

#[test]
fn a_document_that_carries_its_contents_lists_them() {
    let mut reader = with_contents();
    reader.press_chord("mod+b");
    let rows = reader.harness.query_all(".outline-item");
    let expected = fixture::expected_headings();
    assert_eq!(rows.len(), expected.len(), "one row per heading");
    // The titles, in the document's own order.
    let titles: Vec<String> = rows
        .iter()
        .map(|node| {
            reader
                .harness
                .base()
                .get_node(*node)
                .map(|node| node.text_content())
                .unwrap_or_default()
        })
        .collect();
    let wanted: Vec<String> = expected.iter().map(|(title, ..)| title.clone()).collect();
    assert_eq!(titles, wanted);
    // And a nested heading is indented further than its parent, which is the
    // whole of what `depth` is for. Measured off the pixels rather than off
    // the box: the rows are all the width of the panel and the indent is
    // padding, so their rectangles are identical and only the ink moves.
    let bands: Vec<(u32, u32, u32, u32)> = rows[..2]
        .iter()
        .map(|node| {
            let rect = reader.harness.layout_rect_of(*node);
            (
                rect.x as u32,
                rect.y as u32 + 2,
                (rect.x + rect.width) as u32,
                (rect.y + rect.height) as u32 - 2,
            )
        })
        .collect();
    let shot = reader.screenshot();
    let parent = shot
        .leftmost_ink(bands[0])
        .expect("\"Front matter\" is drawn");
    let child = shot.leftmost_ink(bands[1]).expect("\"Preface\" is drawn");
    assert!(
        child > parent,
        "a heading under another starts further in: {child} against {parent}",
    );
}

#[test]
fn a_document_with_no_contents_says_so() {
    let mut reader = book();
    reader.press_chord("mod+b");
    // It opens on the pages rather than on an empty box — and the sentence is
    // there behind the other tab rather than nowhere.
    assert_eq!(reader.state().sidebar.as_deref(), Some("pages"));
    reader.click(".tab[data-tab='contents']");
    assert_eq!(
        reader.harness.text_content(".sidebar-empty"),
        "This document has no table of contents."
    );
}

/// **An entry that leads nowhere is greyed out, and each run of them says
/// why.** An
/// extract of a journal issue keeps the whole issue's contents, and most of
/// its entries point to articles that are not in the file.
#[test]
fn an_entry_that_leads_nowhere_is_greyed_out() {
    let mut reader = Reader::open(&fixture::stray_contents_pdf());
    reader.press_chord("mod+b");
    assert_eq!(
        reader.text_all(".outline-nowhere"),
        ["Not in this file:", "Not in this file:"],
        "said above each run, so a run met halfway down explains itself",
    );
    assert_eq!(
        reader.attribute_all(".outline-item", "class"),
        [
            "outline-item nowhere",
            "outline-item nowhere",
            "outline-item",
            "outline-item",
            "outline-item nowhere"
        ],
    );
    reader.click_nth(".outline-item", 3);
    assert_eq!(reader.state().page, 2);
    reader.click_nth(".outline-item", 0);
    reader.click_nth(".outline-item", 2);
    assert_eq!(
        reader.state().page,
        2,
        "an entry with no place of its own leads to the first entry under it",
    );

    // Under the pointer, a greyed-out row says why it is grey.
    let tip = |reader: &Reader| reader.box_of(".outline-tip").map(|(_, _, width, _)| width);
    assert_eq!(tip(&reader), Some(0.0), "hidden until then");
    let (x, y, width, height) = reader.box_of(".outline-item.nowhere").expect("a row");
    reader.point_to(x + width / 2.0, y + height / 2.0);
    assert!(tip(&reader).is_some_and(|width| width > 0.0));
    assert_eq!(
        reader.harness.text_content(".outline-tip"),
        "Grey entries lead to sections missing from this file."
    );

    // A document whose every entry leads somewhere says nothing about it.
    let mut whole = with_contents();
    whole.press_chord("mod+b");
    assert!(whole.harness.query(".outline-nowhere").is_none());
}

#[test]
fn clicking_a_heading_goes_to_its_page() {
    let mut reader = with_contents();
    reader.press_chord("mod+b");
    assert_eq!(reader.state().page, 1);
    // "Chapter Two", which the fixture puts on page 8.
    let rows = reader.harness.query_all(".outline-item");
    let (title, _, page) = fixture::expected_headings()[6].clone();
    assert_eq!(title, "Chapter Two");
    let rect = reader.harness.layout_rect_of(rows[6]);
    let (x, y) = rect.center();
    reader.click_at(x, y);
    assert_eq!(reader.state().page, page);
}

#[test]
fn the_heading_the_reader_is_under_is_the_one_marked() {
    let mut reader = with_contents();
    reader.press_chord("mod+b");
    // Page 1 is under the first heading.
    assert_eq!(
        reader.harness.text_content(".outline-item.current"),
        "Front matter"
    );
    // Page 8 is "Chapter Two", and page 9 is still under it — a heading holds
    // until the next one starts.
    reader.press_chord("mod+b");
    for _ in 0..8 {
        reader.press("l");
    }
    reader.press_chord("mod+b");
    assert_eq!(reader.state().page, 9);
    assert_eq!(
        reader.harness.text_content(".outline-item.current"),
        "Chapter Two"
    );
}

/// **A thumbnail is the page, and nothing the reader has done to it.** The
/// selection and the link tint are fractions of the page *as shown* — turned,
/// trimmed — and a thumbnail is the whole page, so they would land somewhere
/// else on it, and only on the pages the document has mounted.
#[test]
fn a_selection_is_not_painted_into_the_thumbnails() {
    let mut reader = Reader::open(&fixture::prose_pdf());
    reader.press_chord("mod+b");
    reader.click(".tab[data-tab='pages']");
    let rect = reader.harness.layout_rect(".thumb-picture");
    let thumb = (
        rect.x as u32 + 4,
        rect.y as u32 + 4,
        (rect.x + rect.width) as u32 - 4,
        (rect.y + rect.height) as u32 - 4,
    );
    let before = reader.screenshot().mean(thumb);

    reader.sweep_page(1, (0.10, 0.108), (0.55, 0.108));
    assert!(!reader.state().empty, "the sweep selected something");
    let after = reader.screenshot().mean(thumb);
    assert_eq!(
        before.map(|c| c.round()),
        after.map(|c| c.round()),
        "the selection was painted into the thumbnail"
    );
}

#[test]
fn the_column_mounts_what_is_in_view_and_nothing_else() {
    let mut reader = book();
    reader.press_chord("mod+b");
    reader.click(".tab[data-tab='pages']");
    let first = reader.state().thumbs;
    assert!(!first.is_empty(), "the column is drawn");
    assert!(
        first.len() < 20,
        "four hundred pages, {} thumbnails: the column is a window, not a list",
        first.len()
    );
    assert_eq!(first[0], 1, "and it starts at the top");

    // Scrolling it moves the window rather than adding to it. There is
    // nothing to cap, because nothing accumulates.
    reader.wheel_over(".panel.thumb-column", 3_000.0);
    let later = reader.state().thumbs;
    assert!(!later.is_empty());
    assert!(
        later.len() < 20,
        "{} thumbnails after scrolling",
        later.len()
    );
    assert!(
        later[0] > first[0],
        "the column moved: {} to {}",
        first[0],
        later[0]
    );
    assert!(
        later.windows(2).all(|pair| pair[1] == pair[0] + 1),
        "and it is still a band"
    );
}

#[test]
fn the_column_follows_the_document_and_stops_there() {
    let mut reader = book();
    reader.press_chord("mod+b");
    reader.click(".tab[data-tab='pages']");
    assert!(reader.state().thumbs.contains(&1));
    // Read a long way into the book: the column comes with.
    for _ in 0..40 {
        reader.press(" ");
    }
    let page = reader.state().page;
    assert!(page > 8, "the reader has moved: page {page}");
    assert!(
        reader.state().thumbs.contains(&page),
        "the thumbnail for page {page} is in the column: {:?}",
        reader.state().thumbs
    );
}

/// **And the foot of the last one can be reached.** Scrolled against
/// `layout.viewport.height`, which is the whole height of the row the panel
/// and the document share, the end of the list would be the tab strip's
/// forty-two pixels short, and the last thumbnail's lower edge and its number
/// would be cut off on every document long enough to scroll. See
/// `sidebar::TABS`.
#[test]
fn the_last_thumbnail_is_whole_at_the_end_of_the_column() {
    let mut reader = book();
    reader.press_chord("mod+b");
    reader.click(".tab[data-tab='pages']");
    // As far as it goes: `scroll_thumbs` clamps, so one wheel is enough.
    reader.wheel_over(".panel.thumb-column", 1_000_000.0);
    let last = *reader.state().thumbs.last().expect("a thumbnail");
    assert_eq!(
        last,
        reader.state().pages,
        "the column reaches the end of the book"
    );

    let panel = reader.harness.layout_rect(".panel.thumb-column");
    let number = *reader
        .harness
        .query_all(".thumb-number")
        .last()
        .expect("a page number under the last thumbnail");
    let rect = reader.harness.layout_rect_of(number);
    assert!(
        rect.y + rect.height <= panel.y + panel.height + 0.5,
        "the last number ends at {}, the panel at {}",
        rect.y + rect.height,
        panel.y + panel.height,
    );
}

#[test]
fn a_thumbnail_is_a_picture_of_its_page() {
    let mut reader = book();
    reader.press_chord("mod+b");
    reader.click(".tab[data-tab='pages']");
    let rect = reader.harness.layout_rect(".thumb-picture");
    let shot = reader.screenshot();
    let band = (
        rect.x as u32 + 4,
        rect.y as u32 + 4,
        (rect.x + rect.width) as u32 - 4,
        (rect.y + rect.height) as u32 - 4,
    );
    // Paper, with something on it. The fixture is one line of text near the
    // top of a page, so a thumbnail of it is mostly white and not entirely.
    let mean = shot.mean(band);
    assert!(mean[0] > 200.0, "a thumbnail is paper: {mean:?}");
    let ink = shot.unlike([255, 255, 255], band);
    assert!(ink > 0.0005, "…with ink on it: {ink:.4} of the picture");
}

#[test]
fn the_document_gets_narrower_when_the_panel_opens() {
    let mut reader = book();
    let wide = reader.harness.layout_rect(".page").width;
    reader.press_chord("mod+b");
    let narrow = reader.harness.layout_rect(".page").width;
    let panel = reader.harness.layout_rect(".sidebar").width;
    assert!(panel > 100.0, "the panel has a width: {panel}");
    assert!(
        (wide - narrow - panel).abs() < 2.0,
        "the page gives up exactly what the panel takes: {wide} - {narrow} against {panel}",
    );
}

#[test]
fn the_panel_can_be_dragged_wider_and_narrower_and_the_width_survives() {
    let config;
    {
        let mut reader = book();
        reader.press_chord("mod+b");
        let start = reader.state().sidebar_width;
        // Border-box, so one pixel over the setting for the border itself.
        assert!((start - 252.0).abs() < 2.0, "the shipped default: {start}");

        reader.drag_sidebar_edge(100.0);
        let wider = reader.state().sidebar_width;
        assert!(
            (wider - (start + 100.0)).abs() < 2.0,
            "widened by exactly what the pointer moved: {start} -> {wider}",
        );

        // Past `MAX_WIDTH`, which is `sidebar::MAX_WIDTH` and not repeated
        // here so the test cannot drift from the number that actually
        // clamps. Not dragged past the harness's own 1100px window: a
        // pointer that leaves the window stops being tracked at all — real
        // windows have the same limit, and the window is wide enough that
        // `MAX_WIDTH` is reached well inside it.
        reader.drag_sidebar_edge(500.0);
        assert!(
            (reader.state().sidebar_width - moonowl::sidebar::MAX_WIDTH).abs() < 2.0,
            "clamped at the wide end: {}",
            reader.state().sidebar_width,
        );

        // And the narrow end, from the other direction: picked up at the
        // edge's *current* position, which `drag_sidebar_edge` finds itself
        // rather than assuming where the last drag left it.
        reader.drag_sidebar_edge(-400.0);
        assert!(
            (reader.state().sidebar_width - moonowl::sidebar::MIN_WIDTH).abs() < 2.0,
            "clamped at the narrow end: {}",
            reader.state().sidebar_width,
        );

        reader.drag_sidebar_edge(60.0);
        config = reader.config.clone();
    }
    let width = Reader::open_with(
        &Reader::book(),
        Options {
            config,
            ..Default::default()
        },
    )
    .state()
    .sidebar_width;
    let expected = moonowl::sidebar::MIN_WIDTH + 60.0;
    assert!(
        (width - expected).abs() < 2.0,
        "the dragged width is a setting too: {width}, wanted near {expected}",
    );
}

/// `drag_sidebar` moves the panel's own width and nothing else — see its own
/// doc comment on why. With a full relayout, every pixel of the drag would be
/// a fresh render and texture upload for every mounted page, with a blank
/// `.page` (white, whatever the theme) to show in between, and the reader
/// would see the document flicker.
#[test]
fn the_document_does_not_relayout_until_the_drag_ends() {
    let mut reader = book();
    reader.press_chord("mod+b");
    let before = reader.harness.layout_rect(".page");

    let (x, y) = reader.harness.center_of(".sidebar-resize");
    reader.harness.mouse_down_at(x, y);
    reader.carry(x + 150.0, y);
    reader.settle();
    let mid_drag = reader.harness.layout_rect(".page");
    assert_eq!(
        (mid_drag.width, mid_drag.height),
        (before.width, before.height),
        "the page does not move while the pointer is still down",
    );

    reader.harness.mouse_up_at(x + 150.0, y);
    reader.settle();
    let after = reader.harness.layout_rect(".page");
    assert!(
        after.width < before.width,
        "and relays out exactly once the pointer lets go: {} -> {}",
        before.width,
        after.width,
    );
}

/// **The thumbnails are the exception, and they follow the pointer.** The
/// document's relayout is deferred because it is a pdfium render and a
/// texture upload per mounted page; a thumbnail is a twenty-fifth of a page
/// in area, and it is the thing directly under the pointer while the edge is
/// being dragged. A column whose pictures stay the size they were while its
/// own edge moves is the one place the deferral reads as a fault.
#[test]
fn the_thumbnails_follow_the_drag() {
    let mut reader = book();
    reader.press_chord("mod+b");
    reader.click(".tab[data-tab='pages']");
    let before = reader.harness.layout_rect(".thumb-picture");

    let (x, y) = reader.harness.center_of(".sidebar-resize");
    reader.harness.mouse_down_at(x, y);
    reader.carry(x + 120.0, y);
    reader.settle();
    let mid_drag = reader.harness.layout_rect(".thumb-picture");
    assert!(
        mid_drag.width > before.width + 60.0,
        "the thumbnail is wider while the pointer is still down: {} -> {}",
        before.width,
        mid_drag.width,
    );

    reader.harness.mouse_up_at(x + 120.0, y);
    reader.settle();
    let after = reader.harness.layout_rect(".thumb-picture");
    assert_eq!(
        (after.width, after.height),
        (mid_drag.width, mid_drag.height),
        "and letting go changes nothing further",
    );
}

#[test]
fn a_mark_is_a_toggle_and_survives_being_closed() {
    let config;
    let page;
    {
        let mut reader = with_contents();
        for _ in 0..3 {
            reader.press("l");
        }
        page = reader.state().page;
        assert_eq!(page, 4);
        reader.press_chord("mod+shift+b");
        assert_eq!(reader.state().notice, "Bookmarked page 4.");
        reader.press_chord("mod+b");
        // Named for the section it falls in, which the fixture calls
        // "A section" — a mark named "Page 4" is worth a great deal less.
        assert_eq!(reader.harness.text_content(".mark-go"), "A section");
        // The same gesture, doing the same thing.
        reader.press_chord("mod+shift+b");
        assert_eq!(reader.state().notice, "Took the bookmark off page 4.");
        assert_eq!(reader.harness.query(".mark-go"), None);
        reader.press_chord("mod+shift+b");
        config = reader.config.clone();
    }
    let again = Reader::open_with(
        &fixture::contents_pdf(),
        Options {
            config,
            ..Default::default()
        },
    );
    assert_eq!(again.harness.text_content(".mark-go"), "A section");
}

/// **A write the disk refused is carried by the next one.** The baseline a
/// write is measured from moves only when a write lands, so a mark made while
/// `library.toml` was broken by hand reaches the disk once the file is mended.
#[test]
fn a_mark_made_while_the_library_was_broken_lands_once_it_is_mended() {
    let mut reader = with_contents();
    reader.press_chord("mod+shift+b");
    reader.flush();
    let library = reader.config.join("library.toml");
    let good = std::fs::read(&library).expect("the library");
    std::fs::write(&library, b"this is not a library").expect("broken");
    reader.press("l");
    reader.press_chord("mod+shift+b");
    reader.flush();
    std::fs::write(&library, &good).expect("mended");
    reader.press("l");
    reader.press_chord("mod+shift+b");
    reader.flush();
    let marked: Vec<u32> = moonowl::library::load(&reader.config)
        .files
        .iter()
        .flat_map(|entry| entry.marks.iter().map(|mark| mark.page))
        .collect();
    assert_eq!(
        marked,
        [1, 2, 3],
        "the mark made while the file was broken is lost"
    );
}

#[test]
fn a_mark_goes_back_to_where_it_was_put() {
    let mut reader = with_contents();
    for _ in 0..5 {
        reader.press("l");
    }
    assert_eq!(reader.state().page, 6);
    reader.press_chord("mod+shift+b");
    reader.press("Home");
    assert_eq!(reader.state().page, 1);
    reader.press_chord("mod+b");
    reader.click(".mark-go");
    assert_eq!(reader.state().page, 6);
}

#[test]
fn a_mark_can_be_taken_off_from_the_panel() {
    let mut reader = with_contents();
    reader.press_chord("mod+shift+b");
    reader.press_chord("mod+b");
    assert!(reader.harness.query(".mark-go").is_some());
    reader.click(".mark-drop");
    assert_eq!(reader.harness.query(".mark-go"), None);
}

/* ------------------------------------------ the strip across the top */

/// **Everything in the panel stays inside the panel, at every width it can be
/// dragged to.** This is not a matter of taste: Blitz hit-tests a box where it
/// *is*, and the document's layer is over the panel's out there — so a tab
/// drawn past the panel's edge could be seen and could not be pressed. The
/// tabs have to shrink, and so do the result rows: a row that does not loses
/// its page number off the left.
#[test]
fn nothing_in_the_panel_hangs_over_the_document() {
    let mut reader = Reader::open_with(&fixture::prose_pdf(), Options::default());
    reader.press_chord("mod+b");
    // **The narrowing comes first, and it has to.** The panel's edge is below
    // the toolbar, so picking it up is reaching past the find bar and puts the
    // search away. Search after dragging and there is still a list to look
    // at.
    reader.drag_sidebar_edge(-100.0);
    reader.press_chord("mod+f");
    reader.type_text("the");
    reader.scan_out();

    let panel = reader.harness.layout_rect(".sidebar");
    let edge = panel.x + panel.width;
    for tab in reader.harness.query_all(".tab") {
        let rect = reader.harness.layout_rect_of(tab);
        assert!(
            rect.x + rect.width <= edge,
            "a tab runs to {} past a panel ending at {edge}",
            rect.x + rect.width,
        );
        // …and it can be pressed, which is the half the geometry is for.
        let (x, y) = (rect.x + rect.width / 2.0, rect.y + rect.height / 2.0);
        assert!(
            reader.harness.hit(x, y).is_some_and(|hit| {
                let mut node = Some(hit.node_id);
                while let Some(id) = node {
                    if id == tab {
                        return true;
                    }
                    node = reader.harness.base().get_node(id).and_then(|n| n.parent);
                }
                false
            }),
            "the tab at ({x}, {y}) is not what a press there lands on",
        );
    }

    // The page a match is on is the first thing in its row and is still there.
    let row = reader.harness.query_all(".result");
    assert!(!row.is_empty(), "there are matches to list");
    for (number, row) in reader.harness.query_all(".result-page").iter().zip(&row) {
        let rect = reader.harness.layout_rect_of(*number);
        let outer = reader.harness.layout_rect_of(*row);
        assert!(
            rect.x >= outer.x && rect.x + rect.width <= edge,
            "a match's page number is outside its row: {rect:?} against {outer:?}",
        );
    }
}

/// **And a word that fits is not faded.**
///
/// The mask over a tab's last ten pixels is this reader's stand-in for the
/// `text-overflow: ellipsis` Blitz has not got. On the label itself, which is
/// `flex: 0 1 auto` so that its box *is* its word, it would fade every tab in
/// every panel at its end, even in a two-tab strip with a hundred and fifteen
/// pixels a tab. So, as with the document's name in the toolbar, `sidebar.rs`
/// says `tight` only when there are three tabs and the panel is narrower than
/// all three of them labelled.
#[test]
fn a_tab_is_only_faded_when_its_word_might_not_fit() {
    let mut reader = Reader::open_with(&fixture::prose_pdf(), Options::default());
    reader.press_chord("mod+b");
    assert!(
        reader.harness.query(".tab-label").is_some(),
        "the words are shown at the default width",
    );
    assert!(
        reader.harness.query(".tabs.tight").is_none(),
        "two tabs at 252px have room and were faded anyway",
    );

    // A third tab arrives with the find bar, and now they do not all fit.
    reader.press_chord("mod+f");
    assert!(
        reader.harness.query(".tabs.tight").is_some(),
        "three tabs at 252px are cut and were not faded",
    );
}

/// And the word gives way before the drawing does — three tabs reading "C",
/// "P", "R" are three tabs nobody can tell apart, so below the width a word
/// fits in, the strip is icons.
#[test]
fn a_narrow_panel_keeps_the_drawings_and_drops_the_words() {
    let mut reader = Reader::open_with(&fixture::contents_pdf(), Options::default());
    reader.press_chord("mod+b");
    assert!(
        reader.harness.query(".tab-label").is_some(),
        "the default width has room for the words",
    );
    // Past the minimum, which is where it stops: a pointer carried off the
    // left of the window sends no move at all.
    reader.drag_sidebar_edge(-100.0);
    assert!(
        reader.harness.query(".tab-label").is_none(),
        "and the narrowest does not",
    );
    assert!(
        reader.harness.query(".tab .icon").is_some(),
        "the drawings stay at every width",
    );
}

/// **The tab strip has to win the hit test against a scrolled column.**
/// A thumbnail is placed at `top - thumb_scroll`, so a column scrolled at all
/// puts rows at negative offsets — painted clipped by `.panel`'s
/// `overflow: hidden`, and hit-tested where their boxes say they are, which
/// is over the tabs. Without a `z-index` on `.tabs`, clicking Contents from a
/// scrolled Pages tab would land on a thumbnail nobody can see; at the top of
/// the column, which is where anyone would check it, it would work.
#[test]
fn the_tabs_can_be_clicked_over_a_scrolled_column() {
    let mut reader = with_contents();
    reader.press_chord("mod+b");
    reader.click(".tab[data-tab='pages']");
    reader.wheel_over(".panel.thumb-column", 3_000.0);
    assert!(
        reader.state().thumbs[0] > 1,
        "the column has been scrolled: {:?}",
        reader.state().thumbs
    );
    reader.click(".tab[data-tab='contents']");
    assert_eq!(reader.state().sidebar.as_deref(), Some("contents"));
}

/// **A thumbnail is a button, and the picture is most of it.** Pressing the
/// page rather than the number under it is the gesture everybody makes, and the
/// picture is a custom widget: Blitz makes no click out of a press that lands
/// on one. Scrolled first, because that is where a
/// reader is by the time they pick a page.
#[test]
fn clicking_a_thumbnail_goes_to_its_page() {
    let mut reader = book();
    reader.press_chord("mod+b");
    reader.click(".tab[data-tab='pages']");
    reader.wheel_over(".panel.thumb-column", 900.0);
    let picture = reader
        .harness
        .layout_rect(".thumb[data-thumb='4'] .thumb-picture");
    reader.click_at(
        picture.x + picture.width / 2.0,
        picture.y + picture.height / 2.0,
    );
    assert_eq!(reader.state().page, 4, "the picture is the button");
}

/// A thumbnail is numbered as the toolbar numbers its page: "iii", not 3.
#[test]
fn thumbnails_are_numbered_as_the_pages_call_themselves() {
    let mut reader = Reader::open(&fixture::links_pdf());
    reader.click(".chip.contents");
    reader.click(".tab[data-tab='pages']");
    let numbers = reader.text_all(".thumb-number");
    assert_eq!(numbers[..3], ["i", "ii", "iii"], "{numbers:?}");
}

/// **The heading being read is in view**, in a list longer than its panel:
/// the end of the document marks a heading below the fold, and the list
/// scrolls to it.
#[test]
fn the_current_heading_is_scrolled_into_view() {
    let mut reader = Reader::open_with(
        &fixture::contents_pdf(),
        Options {
            height: 260,
            ..Default::default()
        },
    );
    reader.press_chord("mod+b");
    reader.press("End");
    reader.settle();
    // Between the tabs and the foot of the panel. Not the list's own box,
    // which Blitz places by its own scroll offset as well.
    let tabs = reader.box_of(".tabs").expect("the tabs");
    let sidebar = reader.box_of(".sidebar").expect("the panel");
    let panel = (
        0.0,
        tabs.1 + tabs.3,
        0.0,
        sidebar.1 + sidebar.3 - tabs.1 - tabs.3,
    );
    let current = reader
        .box_of(".outline-item.current")
        .expect("a current heading");
    assert!(
        current.1 >= panel.1 && current.1 + current.3 <= panel.1 + panel.3,
        "{current:?} is outside {panel:?}"
    );
}

/// **And the match being stepped to is in view in the Results list.**
#[test]
fn the_current_result_is_scrolled_into_view() {
    let mut reader = Reader::open_with(
        &Reader::book(),
        Options {
            height: 400,
            settings: vec![("search_shows_sidebar".into(), serde_json::json!(true))],
            ..Default::default()
        },
    );
    reader.press_chord("mod+f");
    reader.type_text("page");
    reader.scan_out();
    for _ in 0..30 {
        reader.press_chord("mod+g");
    }
    reader.settle();
    // Between the tabs and the foot of the panel. Not the list's own box,
    // which Blitz places by its own scroll offset as well.
    let tabs = reader.box_of(".tabs").expect("the tabs");
    let sidebar = reader.box_of(".sidebar").expect("the panel");
    let panel = (
        0.0,
        tabs.1 + tabs.3,
        0.0,
        sidebar.1 + sidebar.3 - tabs.1 - tabs.3,
    );
    let current = reader.box_of(".result.current").expect("a current result");
    assert!(
        current.1 >= panel.1 && current.1 + current.3 <= panel.1 + panel.3,
        "{current:?} is outside {panel:?}"
    );
}

/// **An outline that loops opens at once.** Untitled entries count against
/// the limit too; otherwise three of them whose children lead back up their
/// own chain would be read 3^16 times while pdfium's lock is held.
#[test]
fn an_outline_that_loops_does_not_hold_up_the_open() {
    let path = fixture::cyclic_outline_pdf();
    let (sent, opened) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let document = moonowl::render::open(&path).expect("it opens");
        let _ = sent.send(document.outline().len());
    });
    let headings = opened
        .recv_timeout(std::time::Duration::from_secs(20))
        .expect("the open finishes");
    assert_eq!(headings, 0, "none of the entries has a title");
}

/// **An outline whose top level loops lists each entry once.**
#[test]
fn an_outline_whose_top_level_loops_lists_each_entry_once() {
    let document = moonowl::render::open(&fixture::looping_outline_pdf()).expect("it opens");
    let titles: Vec<String> = (document.outline().into_iter())
        .map(|heading| heading.title)
        .collect();
    assert_eq!(titles, ["One", "Two"]);
}

/// **A document with files in it opens on Contents, however it was opened**,
/// since the files are listed there. At launch and through Open alike.
#[test]
fn a_document_with_files_opens_on_contents_however_it_was_opened() {
    let mut launched = Reader::open(&fixture::attached_pdf());
    launched.press_chord("mod+b");
    assert_eq!(launched.state().sidebar.as_deref(), Some("contents"));

    let mut opened = Reader::empty(Options::default());
    opened.hand_over(&fixture::attached_pdf());
    assert!(!opened.state().empty);
    opened.press_chord("mod+b");
    assert_eq!(opened.state().sidebar.as_deref(), Some("contents"));
}

/// The tabs of a sidebar too narrow for their labels still have names for a
/// screen reader.
#[test]
fn a_narrow_sidebar_keeps_the_names_of_its_tabs() {
    let mut reader = Reader::open_with(
        &moonowl::fixture::links_pdf(),
        Options {
            settings: vec![("sidebar_width".into(), serde_json::json!(160))],
            ..Options::default()
        },
    );
    reader.press_chord("mod+b");
    assert!(reader.harness.query(".tab-label").is_none());
    assert_eq!(
        reader.attribute_all(".tab", "aria-label"),
        ["Contents", "Pages"]
    );
}

/// The button that takes a bookmark away names the page as the document
/// does, not by its place in the file.
#[test]
fn removing_a_bookmark_names_the_page_by_its_label() {
    let mut reader = Reader::open(&moonowl::fixture::links_pdf());
    reader.press_action(moonowl::keymap::Action::Mark);
    reader.press_chord("mod+b");
    reader.click("[data-tab='contents']");
    assert_eq!(
        reader.attribute_all(".marks .mark-drop", "aria-label"),
        ["Remove the bookmark on page i"]
    );
}
