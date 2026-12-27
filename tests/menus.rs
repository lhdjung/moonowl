//! The toolbar's menus, and the door they open.
//!
//! The menus and opening another document are one piece of work: the picker
//! is a menu item before it is anything else.
//!
//! What is *not* here is anything about the picker itself. `Pick` is a
//! context holding one closure for the reason `Clip` is one: the real answer
//! is a modal window belonging to the operating system, and a suite that
//! opened one would sit there until somebody clicked it. So the harness
//! answers with a path and what is tested is everything downstream of the
//! answer.

use moonowl::app::Ask;
use moonowl::fixture;
use moonowl::harness::{Options, Reader};

fn reader() -> Reader {
    // **1280, not the harness's 1100.** The Document menu hangs off the
    // document's *name*, and the name is on `.bar-left` — the side that gives
    // way. At 1100 there is no bar left to give it: it is squeezed to its
    // floor and, on a machine whose `ui-sans-serif` is wider than SF Pro,
    // outside its own group, where Blitz does not hit-test it. At 1280 there
    // is room for it on all three platforms.
    Reader::open_with(
        &fixture::contents_pdf(),
        Options {
            width: 1280,
            ..Options::default()
        },
    )
}

/// Deleting a theme from the menu asks first, in a window of its own.
#[test]
fn deleting_a_theme_from_the_menu_asks_first() {
    let dir = std::env::temp_dir().join(format!("moonowl-menu-delete-{}", std::process::id()));
    let themes = dir.join("themes");
    std::fs::create_dir_all(&themes).expect("a themes directory");
    let file = themes.join("Mine.toml");
    std::fs::write(
        &file,
        "name = \"Mine\"\ntext = \"#e8e8e8\"\nbackground = \"#101018\"\n",
    )
    .expect("write a theme");
    let mut reader = Reader::open_with(
        &fixture::contents_pdf(),
        Options {
            width: 1280,
            config: dir.clone(),
            settings: vec![("theme".into(), serde_json::json!("Mine"))],
            ..Options::default()
        },
    );
    reader.click(".chip.theme");
    reader.click("[data-item=delete-theme]");
    assert!(
        file.exists(),
        "the menu item deleted the theme without asking"
    );
    assert!(reader
        .harness
        .query("[aria-label='Delete Mine?']")
        .is_some());
    reader.press("Escape");
    assert!(
        file.exists()
            && reader
                .harness
                .query("[aria-label='Delete Mine?']")
                .is_none()
    );

    reader.click(".chip.theme");
    reader.click("[data-item=delete-theme]");
    reader.click(".ask-go");
    assert!(!file.exists(), "Delete theme deletes it");
    let _ = std::fs::remove_dir_all(&dir);
}

/// One at a time, and every way out of one.
#[test]
fn a_menu_opens_and_closes() {
    let mut reader = reader();
    assert_eq!(reader.state().menu, None, "nothing is down to start with");

    reader.click(".chip.theme");
    assert_eq!(reader.state().menu.as_deref(), Some("theme"));

    // A second menu replaces the first rather than joining it. Nothing inside
    // one menu knows the others exist, which is why the state is the
    // reader's — see `app::Menu`.
    reader.click(".chip.fit");
    assert_eq!(reader.state().menu.as_deref(), Some("view"));

    // Its own button closes it, which is the gesture that would have been
    // broken by dismissing on every press: the press would close it on the
    // way down and the click would open it straight back up.
    reader.click(".chip.fit");
    assert_eq!(reader.state().menu, None);

    reader.click(".chip.theme");
    reader.press("Escape");
    assert_eq!(reader.state().menu, None, "Escape closes the menu");

    // And a press anywhere the menu is not. The document is the ordinary
    // "anywhere" and is also the one place a press does something else, so it
    // is the one worth pressing.
    reader.click(".chip.theme");
    reader.click(".viewer");
    assert_eq!(reader.state().menu, None, "a press elsewhere closes it");
}

/// **A menu and the find bar are never both up**, so Escape has one thing to
/// close and closes it.
///
/// Every control in the bar that opens something of its own closes the
/// search on the way: two panels claiming the same corner of the screen, one
/// of them still holding the keyboard, is not a place anybody meant to be.
/// `show_menu` does this for all five menus at once. `dismiss` closes a menu
/// before the bar, but nothing can put a reader in front of both.
#[test]
fn opening_a_menu_puts_the_find_bar_away_and_escape_closes_the_menu() {
    let mut reader = reader();
    reader.press_chord("mod+f");
    assert!(reader.state().find.is_some());

    reader.click(".chip.theme");
    assert_eq!(reader.state().menu.as_deref(), Some("theme"));
    assert!(
        reader.state().find.is_none(),
        "the search stayed up behind the menu",
    );

    reader.press("Escape");
    assert_eq!(reader.state().menu, None);
}

/// A dozen-odd themes reached by pressing `t` over and over is what a menu
/// is for. The list is every theme installed, the one in use is ticked, and
/// choosing one wears it.
#[test]
fn the_theme_menu_is_the_whole_list() {
    let mut reader = reader();
    reader.click(".chip.theme");
    // The themes themselves carry a swatch; the three items under them —
    // New theme…, Make a copy…, All appearance settings… — do not, which is
    // what tells the two apart without counting from the end.
    let names = reader
        .harness
        .query_all(".menu.theme .menu-item .swatch")
        .len();
    assert_eq!(
        names,
        moonowl::theme::BUILT_IN.len(),
        "every shipped theme is in the menu"
    );
    assert_eq!(
        reader.harness.query_all(".menu.theme .menu-item.on").len(),
        1,
        "exactly one is ticked",
    );

    let professional = reader
        .text_all(".menu.theme .menu-item")
        .iter()
        .position(|row| row.contains("Professional"))
        .expect("listed");
    reader.click_nth(".menu.theme .menu-item", professional);
    assert_eq!(reader.state().theme, "Professional");
    // **And the menu stays.** A theme is something you try on, so the tick
    // moves and the list is still there. The menu goes away only for the
    // items that take you somewhere else.
    assert_eq!(reader.state().menu.as_deref(), Some("theme"));
    reader.press("Escape");
    assert_eq!(reader.state().menu, None);
}

/// **In the theme menu only the list scrolls.** In a short window the switches
/// and the actions under the list are still in view and can be pressed, the
/// reader's own themes come first, and the list opens on the theme in use.
#[test]
fn the_theme_menu_keeps_its_actions_in_view() {
    let dir = std::env::temp_dir().join(format!("moonowl-menu-short-{}", std::process::id()));
    let themes = dir.join("themes");
    std::fs::create_dir_all(&themes).expect("a themes directory");
    std::fs::write(
        themes.join("Mine.toml"),
        "name = \"Mine\"\ntext = \"#e8e8e8\"\nbackground = \"#101018\"\n",
    )
    .expect("write a theme");
    let height = 420;
    let mut reader = Reader::open_with(
        &fixture::contents_pdf(),
        Options {
            width: 1280,
            height,
            config: dir.clone(),
            settings: vec![("theme".into(), serde_json::json!("solarized-dark"))],
            ..Options::default()
        },
    );
    reader.click(".chip.theme");

    let names = reader.text_all(".theme-list .menu-label");
    assert_eq!(
        names.first().map(String::as_str),
        Some("Mine"),
        "yours come first"
    );
    assert_eq!(names.len(), moonowl::theme::BUILT_IN.len() + 1);

    // The two themes that leave the page as printed say so, beside their
    // names and inside the menu.
    assert_eq!(
        reader.text_all(".theme-list .menu-aside"),
        ["As printed", "As printed"]
    );
    let menu = reader.harness.layout_rect(".menu.theme");
    for note in reader.harness.query_all(".theme-list .menu-aside") {
        let rect = reader.harness.layout_rect_of(note);
        assert!(
            rect.x + rect.width <= menu.x + menu.width,
            "the note is cut off: {rect:?} in {menu:?}"
        );
    }

    for item in ["[data-item=new-theme]", "[data-item=appearance-settings]"] {
        let node = reader.harness.node(item);
        let rect = reader.harness.layout_rect_of(node);
        assert!(
            rect.y + rect.height <= height as f32,
            "{item} is below the window, at {}",
            rect.y + rect.height
        );
    }

    let list = reader.harness.node(".theme-list");
    let shown = reader.harness.layout_rect_of(list);
    let scrolled = reader
        .harness
        .base()
        .get_node(list)
        .unwrap()
        .scroll_offset()
        .y as f32;
    assert!(
        scrolled > 0.0,
        "the list opens scrolled to the theme in use"
    );
    let worn = reader.harness.node(".theme-list .menu-item.on");
    let row = reader.harness.layout_rect_of(worn);
    // A position here is in the list's content, before it is scrolled.
    let top = row.y - shown.y - scrolled;
    assert!(
        top >= 0.0 && top + row.height <= shown.height,
        "the theme in use is in view, at {top} in a list {} high",
        shown.height
    );

    reader.click("[data-item=appearance-settings]");
    assert_eq!(reader.state().menu, None, "the last action can be pressed");
    let _ = std::fs::remove_dir_all(&dir);
}

/// And the zoom menu is the app's: a number to type, the three fits, and the
/// presets under it. It puts nothing away — a zoom is something you try on.
#[test]
fn the_zoom_menu_offers_a_number_and_the_presets() {
    let mut reader = reader();
    reader.click(".chip.fit");
    assert!(
        reader.harness.query(".menu.view .stepper").is_some(),
        "a number to type",
    );
    // Fit width, fit page, actual size, then 50%.
    reader.click_nth(".menu.view .menu-item", 3);
    assert_eq!(reader.state().zoom, "50%");
    assert_eq!(
        reader.state().menu.as_deref(),
        Some("view"),
        "and the menu is still up",
    );
}

/// **A number typed into the zoom field is applied when it is typed out.**
/// Applied as it is typed, "150" would pass through 1 and 15, each clamped
/// to 25% and each a relayout of the document, at four times the pages.
#[test]
fn the_zoom_field_waits_for_the_whole_number() {
    let mut reader = reader();
    reader.click(".chip.fit");
    reader.type_text("1");
    assert_ne!(
        reader.state().zoom,
        "25%",
        "the 1 of 150 was applied, clamped to the smallest zoom there is"
    );
    reader.type_text("50");
    reader.press("Enter");
    assert_eq!(reader.state().zoom, "150%");
}

/// **A click on the zoom is a zoom to type.** The menu opens with the number
/// selected in its field, so what is typed next replaces it.
#[test]
fn the_zoom_menu_opens_with_its_number_ready_to_type_over() {
    let mut reader = reader();
    reader.click(".chip.fit");
    reader.type_text("150");
    reader.press("Enter");
    assert_eq!(reader.state().zoom, "150%");
}

/// **A typed number is confirmed before the next press does anything.** The
/// field's blur comes after the click, so otherwise a typed zoom followed by
/// "Fit width" would end at the typed zoom.
#[test]
fn a_typed_zoom_gives_way_to_the_press_after_it() {
    let mut reader = reader();
    reader.click(".chip.fit");
    reader.type_text("150");
    // Fit width is the first item.
    reader.click_nth(".menu.view .menu-item", 0);
    assert_eq!(reader.state().zoom, "Fit width");
}

/// **A step goes from the number typed**, not from the one it replaced.
#[test]
fn a_step_after_a_typed_zoom_starts_from_it() {
    let mut reader = reader();
    reader.click(".chip.fit");
    reader.type_text("150");
    reader.click(".menu.view .step-up");
    assert_eq!(reader.state().zoom, "175%");
}

/// **A menu item says which key asks for the same thing, and it reads that
/// off the keymap.** A hand-written chord beside a menu item cannot show a
/// rebound one. See `Viewer::chord_for`.
#[test]
fn a_menu_item_shows_the_key_that_is_actually_bound() {
    let mut reader = Reader::open_with(
        &fixture::contents_pdf(),
        Options {
            keys: [("open".to_string(), vec!["mod+shift+o".to_string()])]
                .into_iter()
                .collect(),
            ..Options::default()
        },
    );
    // Open is a menu of its own, beside the document's rather than
    // inside it — see `Menu::Open`. The first key in it is Open's, which is
    // the item that was rebound.
    reader.click(".chip.open");
    let shown = reader.harness.text_content(".menu.open .menu-key");
    assert!(
        shown.contains('O') && (shown.contains('⇧') || shown.contains("Shift")),
        "the rebound chord is what the menu shows, not the shipped one: {shown:?}",
    );
}

/// ⌘O, and the whole of what opening a document in this window means.
#[test]
fn open_puts_a_different_document_in_this_window() {
    let second = fixture::titled_pdf("The Second One");
    let mut reader = Reader::open_with(
        &fixture::contents_pdf(),
        Options {
            picks: vec![second.clone()],
            ..Options::default()
        },
    );
    let before = reader.state();
    assert_eq!(before.pages, 12);

    reader.press_chord("mod+o");
    let after = reader.state();
    assert_eq!(after.pages, 3, "the new document's pages");
    assert_eq!(after.title, "The Second One", "and its name");
    assert_eq!(after.page, 1, "opened at the front");

    // What the process has to be told, and the only route to it: the desk and
    // the watch are neither of them the window's. See `Ask::Showing`.
    assert!(
        reader.asks().iter().any(|ask| matches!(
            ask,
            Ask::Showing { path, title } if path == &second && title == "The Second One"
        )),
        "the window said what it is showing now: {:?}",
        reader.asks(),
    );
}

/// A picker the reader closed is not a document, and nothing moves.
#[test]
fn a_cancelled_picker_changes_nothing() {
    let mut reader = reader();
    let before = reader.state();
    reader.press_chord("mod+o");
    assert_eq!(reader.state().pages, before.pages);
    assert_eq!(reader.state().title, before.title);
    assert!(
        !reader
            .asks()
            .iter()
            .any(|ask| matches!(ask, Ask::Showing { .. })),
        "nothing was said about a document that was never chosen",
    );
}

/// The same picker, the other door: a window of its own, and this one left
/// exactly as it was. This is "Open document in new window…", which is a
/// menu item and not a key.
#[test]
fn open_in_a_new_window_leaves_this_one_alone() {
    let second = fixture::titled_pdf("Beside It");
    let mut reader = Reader::open_with(
        &fixture::contents_pdf(),
        Options {
            picks: vec![second.clone()],
            ..Options::default()
        },
    );
    let before = reader.state();

    reader.click(".chip.open");
    reader.click("[data-item=open-beside]");

    assert_eq!(
        reader.state().pages,
        before.pages,
        "this window is untouched"
    );
    assert_eq!(reader.state().title, before.title);
    assert_eq!(
        reader.asks().last(),
        Some(&Ask::NewWindowOn(second)),
        "and a window was asked for on the other document",
    );
}

/// …and the tab door, which goes right before it. macOS alone has tabs.
#[cfg(target_os = "macos")]
#[test]
fn open_in_a_new_tab_asks_for_a_tab() {
    let second = fixture::titled_pdf("In A Tab");
    let mut reader = Reader::open_with(
        &fixture::contents_pdf(),
        Options {
            picks: vec![second.clone()],
            ..Options::default()
        },
    );
    reader.click(".chip.open");
    reader.click_nth(".menu.open .menu-item", 1);
    assert_eq!(reader.asks().last(), Some(&Ask::NewTabOn(second)));
}

/// Opening the document that is already here is not an open at all.
#[test]
fn opening_what_is_already_open_says_so() {
    let here = fixture::contents_pdf();
    let mut reader = Reader::open_with(
        &here,
        Options {
            picks: vec![here.clone()],
            ..Options::default()
        },
    );
    reader.press_chord("mod+o");
    assert!(
        reader.state().notice.contains("already open"),
        "said so: {:?}",
        reader.state().notice,
    );
    assert!(
        !reader
            .asks()
            .iter()
            .any(|ask| matches!(ask, Ask::Showing { .. })),
        "and told nobody anything had changed",
    );
}

/// A certified document's details cannot change, so the window shows them
/// as rows and says why, with no fields and no Save.
#[test]
fn the_information_window_says_a_certified_documents_details_cannot_change() {
    let dir = std::env::temp_dir().join(format!("moonowl-menus-{}-certified", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("certified.pdf");
    std::fs::copy(moonowl::fixture::certified_pdf(3), &path).unwrap();
    let mut reader = Reader::open_with(&path.to_string_lossy(), Options::default());
    reader.click(".chip.title");
    reader.click("[data-item='information']");
    assert!(
        reader.harness.query(".details-field").is_none(),
        "no fields"
    );
    assert!(reader.harness.query(".details-save").is_none(), "no Save");
    let said = reader.harness.text_content(".details-refused");
    assert!(
        said.contains("certified it, so its details cannot be changed"),
        "{said}"
    );
}

/// Escape closes the Information window.
///
/// The note window and this one are the same kind of thing in the same place
/// — a window over the reader, read once and dismissed — and Escape closes
/// everything else that floats.
#[test]
fn escape_closes_the_information_window() {
    let mut reader = reader();
    reader.click(".chip.title");
    reader.click("[data-item='information']");
    assert!(
        reader.harness.query(".details-window").is_some(),
        "the window is up",
    );
    reader.press("Escape");
    assert!(
        reader.harness.query(".details-window").is_none(),
        "and Escape puts it away, like every other window over the reader",
    );
}

/// **The Information window fits what is in it, and its values are ranged
/// right.**
///
/// With `.window`'s fixed 600px height, a paper with four facts would come up
/// in a frame with a hand's breadth of nothing under the last of them. A
/// column of right-ranged values has an edge to read down; a column of
/// left-ranged ones does not.
#[test]
fn the_information_window_fits_its_rows_and_ranges_them_right() {
    let mut reader = reader();
    reader.click(".chip.title");
    reader.click("[data-item='information']");

    let window = reader.harness.layout_rect(".details-window");
    let rows = reader.harness.query_all(".details-row").len();
    assert!(rows >= 3, "the fixture names a few facts: {rows}");
    let last = reader.harness.layout_rect(".details-actions");
    let under = window.y + window.height - (last.y + last.height);
    assert!(
        under < 40.0,
        "{under}px under the last of {rows} rows — the window is wearing the \
         fixed frame Settings needs rather than fitting what is in it",
    );

    // The last row's value ends where its row ends, give or take the pane's own
    // padding. The label starts where the row starts.
    let row = reader.harness.layout_rect(".details-row");
    let label = reader.harness.layout_rect(".details-label");
    let value = reader.harness.layout_rect(".details-value");
    assert!(
        (label.x - row.x).abs() < 2.0,
        "the label is at the left of its row: {} against {}",
        label.x,
        row.x,
    );
    assert!(
        ((row.x + row.width) - (value.x + value.width)).abs() < 2.0,
        "the value is at the right of its row: {} against {}",
        value.x + value.width,
        row.x + row.width,
    );
}

/// **The title, author and subject can be changed**, in the Information
/// window, and they go into the document's own details. Undo puts them back.
#[test]
fn the_details_typed_in_the_information_window_go_into_the_document() {
    let dir = std::env::temp_dir().join(format!("moonowl-details-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory to write in");
    let path = dir.join("paper.pdf");
    std::fs::copy(fixture::titled_pdf("An old title"), &path).expect("a copy");
    let path = path.to_string_lossy().into_owned();
    let mut reader = Reader::open_with(&path, Options::default());
    reader.click(".chip.title");
    reader.click("[data-item='information']");
    assert_eq!(reader.field("[data-detail='0']"), "An old title");
    reader.click("[data-detail='0']");
    reader.press_chord("mod+a");
    reader.type_text("A calm paper");
    reader.click("[data-detail='1']");
    reader.type_text("A Reader");
    reader.click(".details-save");
    reader.settle();
    assert!(
        reader.harness.query(".details-window").is_none(),
        "Save closes it"
    );
    assert!(reader.state().notice.starts_with("Saved the details."));
    let document = moonowl::render::open(&path).expect("reopens");
    assert_eq!(document.title(), "A calm paper");
    assert!(document
        .details()
        .contains(&("Author".into(), "A Reader".into())));
    drop(document);

    reader.press_chord("mod+z");
    reader.settle();
    assert_eq!(
        moonowl::render::open(&path).expect("reopens").title(),
        "An old title"
    );
}

/// Details whose write is refused are still in the Information window.
#[test]
fn details_refused_are_still_in_the_information_window() {
    let dir = std::env::temp_dir().join(format!("moonowl-details-refused-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory to write in");
    let path = dir.join("paper.pdf");
    std::fs::copy(fixture::titled_pdf("An old title"), &path).expect("a copy");
    let mut reader = Reader::open_with(&path.to_string_lossy(), Options::default());
    reader.click(".chip.title");
    reader.click("[data-item='information']");
    reader.click("[data-detail='1']");
    reader.type_text("A Reader");
    // Rewritten by something else, which the reader has not heard of yet.
    std::fs::copy(fixture::titled_pdf("A title from elsewhere"), &path).expect("a copy");
    reader.click(".details-save");
    reader.settle();
    let notice = reader.state().notice;
    assert!(
        notice.contains("Your words are still in the window."),
        "{notice}"
    );
    assert_eq!(reader.field("[data-detail='1']"), "A Reader");
}

/// **Another document never takes the Information window over**, or Save
/// would write the first one's details into it. The window closes with its
/// document, and with details typed in it, its document stays.
#[test]
fn another_document_does_not_take_over_the_information_window() {
    let picked = fixture::contents_pdf();
    for typed in [false, true] {
        let options = Options {
            picks: vec![picked.clone()],
            ..Options::default()
        };
        let mut reader = Reader::open_with(&fixture::titled_pdf("An old title"), options);
        reader.while_opening(|reader| {
            reader.press_chord("mod+o");
            reader.click(".chip.title");
            reader.click("[data-item='information']");
            if typed {
                reader.click("[data-detail='1']");
                reader.type_text("Ada Lovelace");
            }
        });
        let open = reader.harness.query(".details-window").is_some();
        assert_eq!(open, typed);
        assert_eq!(reader.state().title == "An old title", typed);
        if typed {
            assert_eq!(reader.field("[data-detail='1']"), "Ada Lovelace");
            let notice = reader.state().notice;
            assert!(notice.contains("not saved yet"), "{notice}");
        }
    }
}

/// **Details typed and not saved are not thrown away** by a press beside the
/// window, and closing the reader's window asks about them.
#[test]
fn details_typed_are_asked_about_before_they_go() {
    use moonowl::app::Ask;
    let mut reader = Reader::open(&fixture::titled_pdf("An old title"));
    reader.click(".chip.title");
    reader.click("[data-item='information']");
    reader.click_at(10.0, 890.0);
    assert!(reader.harness.query(".details-window").is_none());

    reader.click(".chip.title");
    reader.click("[data-item='information']");
    reader.click("[data-detail='1']");
    reader.type_text("Ada Lovelace");
    reader.click_at(10.0, 890.0);
    assert_eq!(reader.field("[data-detail='1']"), "Ada Lovelace");

    reader.close_asked(false);
    assert!(reader.asks().is_empty(), "it asks first");
    reader.click(".ask-go");
    assert_eq!(reader.asks(), [Ask::Close]);
}

/// **Every theme, all on screen at once, where the window has room.** The
/// menu is as tall as the window less the toolbar and a margin, and the list
/// of themes is cut short only when the actions under it would otherwise not
/// fit. In a short window it scrolls: see
/// `the_theme_menu_keeps_its_actions_in_view`.
#[test]
fn the_theme_menu_shows_every_theme_without_a_scroll() {
    let mut reader = Reader::open_with(
        &fixture::contents_pdf(),
        Options {
            width: 1280,
            height: 1200,
            ..Options::default()
        },
    );
    reader.click(".chip.theme");
    let menu = reader.harness.layout_rect(".theme-list");
    // A theme's row is the one with a swatch in it.
    let swatches = reader.harness.query_all(".menu.theme .menu-item .swatch");
    let last = reader
        .harness
        .layout_rect_of(*swatches.last().expect("themes"));
    assert!(
        last.y + last.height <= menu.y + menu.height,
        "the last theme is inside the list: {last:?} in {menu:?}",
    );
    let window = reader.harness.layout_rect(".root");
    assert!(
        menu.y + menu.height <= window.y + window.height,
        "and the menu is inside the window: {menu:?} in {window:?}",
    );
}

/// **A row's note goes under its label, not beside it**, each on one line in
/// a menu wide enough for both.
#[test]
fn a_settings_row_keeps_its_label_and_its_note_each_on_one_line() {
    let mut reader = reader();
    reader.click(".chip.settings");
    // The first row's label is a short one and fits whatever the layout does,
    // so it is the height of one line to measure the rest against.
    let line = reader.harness.layout_rect(".menu.settings .menu-row-label");
    let height = line.height;
    for selector in [
        ".menu.settings .menu-row-label",
        ".menu.settings .menu-row-note",
    ] {
        for node in reader.harness.query_all(selector) {
            let rect = reader.harness.layout_rect_of(node);
            assert!(
                rect.height <= height * 1.5,
                "one line: {selector} at {rect:?} against {height}",
            );
        }
    }
}

/// **"Keep colours in pictures" reaches the pages**, not only the setting: the
/// pages paint from the shared palette, which has to be handed the new one
/// at once rather than when the theme next changes.
#[test]
fn recolouring_pictures_reaches_the_pages() {
    // Not on Moonowl Light, which leaves pages alone and so has no switch.
    let mut light = reader();
    light.press_chord("mod+,");
    light.click_nth(".nav-item", 1);
    assert!(!light
        .text_all(".field-label")
        .contains(&"Keep colours in pictures".to_string()));

    let mut reader = Reader::open_with(
        &fixture::contents_pdf(),
        Options {
            width: 1280,
            theme: Some(1),
            ..Options::default()
        },
    );
    let before = reader.chosen.get().keep_colour;
    reader.press_chord("mod+,");
    reader.click_nth(".nav-item", 1);
    let flips = reader.text_all(".field-label.flips");
    let at = flips
        .iter()
        .position(|label| label == "Keep colours in pictures")
        .expect("a switch on Appearance");
    reader.click_nth(".field-label.flips", at);
    assert_ne!(reader.chosen.get().keep_colour, before);
}

/// **A switch's words flip it**, in a menu and in Settings: the switch alone
/// would be a 34×20 target beside a sentence that does nothing.
#[test]
fn the_words_beside_a_switch_flip_it() {
    let mut reader = reader();
    reader.click(".chip.settings");
    // The fourth row, under Show menu bar, Full screen and Presenting.
    reader.click_nth(".menu.settings .menu-row-text", 3);
    moonowl::store::flush();
    assert_eq!(
        moonowl::settings::load(&reader.config).get("show_page_pill"),
        Some(&serde_json::json!(true)),
        "from the menu",
    );
    reader.press("Escape");

    reader.press_chord("mod+,");
    let flips = reader.text_all(".field-label.flips");
    let at = flips
        .iter()
        .position(|label| label == "Trim the margins")
        .expect("a switch on the first page");
    reader.click_nth(".field-label.flips", at);
    moonowl::store::flush();
    assert_eq!(
        moonowl::settings::load(&reader.config).get("trim_margins"),
        Some(&serde_json::json!(true)),
        "from Settings",
    );
    reader.press("Escape");

    // Presenting is a switch in the menu too, named as it is in Settings.
    reader.click(".chip.settings");
    assert_eq!(
        reader.text_all(".menu.settings .menu-row-label")[2],
        "Presenting"
    );
    reader.click_nth(".menu.settings .menu-row-text", 2);
    assert!(reader.harness.query(".root.presenting").is_some());
}

/// **"As printed" stands on the line of the theme's name.** Centred, the
/// smaller type sat above it. "Pro" and "As" have no descenders, so the
/// lowest row of ink under each is its baseline.
#[test]
fn as_printed_shares_the_names_baseline() {
    let mut reader = Reader::open_with(
        &fixture::contents_pdf(),
        Options {
            width: 1280,
            height: 1600,
            scale: 2.0,
            settings: vec![("theme".into(), serde_json::json!("professional"))],
            ..Options::default()
        },
    );
    reader.click(".chip.theme");
    let label = reader
        .harness
        .layout_rect(".theme-list .menu-item.on .menu-label");
    let aside = reader
        .harness
        .layout_rect(".theme-list .menu-item.on .menu-aside");
    let shot = reader.screenshot();
    let ground = shot.at(label.x as u32 * 2, label.y as u32 * 2);
    let baseline = |x: f32, y: f32, width: f32, height: f32| {
        let (x0, x1) = ((x * 2.0) as u32, ((x + width) * 2.0) as u32);
        ((y * 2.0) as u32..((y + height) * 2.0) as u32)
            .filter(|&row| {
                (x0..x1).any(|column| {
                    let pixel = shot.at(column, row);
                    (0..3).any(|c| pixel[c].abs_diff(ground[c]) > 60)
                })
            })
            .max()
            .expect("ink in the box")
    };
    let name = baseline(label.x, label.y, 24.0, label.height);
    let note = baseline(aside.x, aside.y, 12.0, aside.height);
    assert!(
        name.abs_diff(note) <= 1,
        "the name's baseline is at {name}, the note's at {note}"
    );
}

/// The list of themes scrolls under the switches, and a click on a switch is
/// not one on a theme that has been scrolled out of sight behind it.
#[test]
fn a_scrolled_list_of_themes_leaves_the_switches_their_clicks() {
    let mut reader = Reader::open_with(
        &Reader::book(),
        Options {
            width: 1300,
            height: 420,
            ..Options::default()
        },
    );
    reader.click(".chip.theme");
    let worn = reader.text_all(".theme-list .on");
    reader.wheel_over(".theme-list", 400.0);
    let (left, top, width, _) = reader.box_of(".theme-list").expect("the themes");
    // Between the switches and the list, where there is nothing to press.
    reader.click_at(left + width / 2.0, top - 4.0);
    assert_eq!(reader.text_all(".theme-list .on"), worn);
    // "Follow the system", which leaves the theme as it is here.
    reader.click_at(left + 60.0, top - 30.0);
    assert_eq!(reader.text_all(".theme-list .on"), worn);
}

/// While a document's highlights are still being read, the Information
/// window does not say that its details can never be changed.
#[test]
fn the_details_can_be_changed_once_the_document_has_been_read() {
    let mut reader = Reader::empty(Options::default());
    reader.while_reading_marks(|reader| {
        reader.hand_over(&fixture::titled_pdf("A title"));
        reader.click(".chip.title");
        reader.click("[data-item='information']");
        let says = reader.harness.text_content(".details-window");
        assert!(!says.contains("cannot be changed"), "{says}");
        assert!(says.contains("still being read"), "{says}");
    });
    assert!(reader.harness.query(".details-field").is_some());
}

/// "Trim the margins" switched on with no document open changes the setting
/// and says nothing about a document.
#[test]
fn trimming_with_no_document_says_nothing() {
    let mut reader = Reader::empty(Options::default());
    reader.press_chord("mod+,");
    let flips = reader.text_all(".field-label.flips");
    let at = (flips.iter().position(|label| label == "Trim the margins")).expect("the switch");
    reader.click_nth(".field-label.flips", at);
    assert_eq!(reader.state().notice, "");
    reader.flush();
    assert_eq!(
        moonowl::settings::load(&reader.config).get("trim_margins"),
        Some(&serde_json::json!(true))
    );
}
