//! What a screen reader is told of the window, and what it can do there.

use blitz_dom::accesskit::{Action as Asked, Live, Node, Role, Toggled};
use moonowl::harness::{Options, Reader};
use moonowl::keymap::Action;

/// Everything a screen reader can stop at.
fn stops(reader: &Reader) -> Vec<Node> {
    (reader.told().nodes.into_iter())
        .map(|(_, node)| node)
        .filter(|node| !node.is_hidden() && node.role() != Role::GenericContainer)
        .collect()
}

fn find(reader: &Reader, name: &str) -> Option<Node> {
    (stops(reader).into_iter())
        .find(|node| node.label() == Some(name) || node.value() == Some(name))
}

/// The words on the pages, which are what is inside the page's own boxes.
fn read(reader: &Reader) -> Vec<String> {
    reader.attribute_all(".says", "aria-label")
}

/// Everything that can be pressed or typed into has a name and a place.
fn complete(reader: &Reader, screen: &str) {
    let mut wrong = Vec::new();
    let mut pressed = 0;
    for node in stops(reader) {
        if !node.supports_action(Asked::Click) && !node.is_disabled() {
            continue;
        }
        pressed += 1;
        let name = node.label().unwrap_or_default();
        if !name.chars().any(char::is_alphanumeric) || node.bounds().is_none() {
            wrong.push(format!("{:?} {name:?} at {:?}", node.role(), node.bounds()));
        }
    }
    assert!(pressed > 0, "nothing to press on {screen}");
    assert!(wrong.is_empty(), "on {screen}: {wrong:#?}");
}

#[test]
fn every_control_has_a_name_and_a_place() {
    complete(&Reader::empty(Options::default()), "the start screen");

    let mut reader = Reader::open(&moonowl::fixture::notes_pdf());
    complete(&reader, "a document");
    for menu in ["Open", "notes.pdf", "Fit width", "Theme", "Settings"] {
        let name = (stops(&reader).iter())
            .filter_map(|node| node.label())
            .find(|name| *name == menu || (menu == "notes.pdf" && name.ends_with(".pdf")))
            .unwrap_or_else(|| panic!("no button called {menu}"))
            .to_string();
        assert!(reader.screen_reader_asks(&name, Asked::Click), "{menu}");
        assert!(
            !reader.text_all(".menu").is_empty(),
            "{menu} opened nothing"
        );
        complete(&reader, menu);
        reader.press("Escape");
    }

    reader.press_action(Action::Settings);
    for pane in ["Reading", "Appearance", "Window", "Keyboard", "About"] {
        assert!(reader.screen_reader_asks(pane, Asked::Click), "{pane}");
        complete(&reader, pane);
    }
    assert!(reader.screen_reader_asks("Close", Asked::Click));

    assert!(reader.screen_reader_asks("Sidebar", Asked::Click));
    complete(&reader, "the sidebar");
    for tab in ["contents", "pages"] {
        reader.click(&format!("[data-tab='{tab}']"));
        complete(&reader, tab);
    }
    reader.press_action(Action::Find);
    reader.type_text("the");
    complete(&reader, "the find bar");
    reader.press("Escape");

    reader.right_click_on_page(1, (0.5, 0.5));
    complete(&reader, "a page's menu");
    // Each of the windows and cards that hang off the menus.
    for item in [
        "sign",
        "add-text",
        "add-note",
        "draw",
        "redact",
        "information",
        "save-protected",
    ] {
        let shown = format!("[data-item={item}]");
        if reader.box_of(&shown).is_none() {
            reader.press("Escape");
            reader.click(".chip.title");
        }
        reader.click(&shown);
        complete(&reader, item);
        reader.press("Escape");
        reader.press("Escape");
        reader.right_click_on_page(1, (0.5, 0.5));
    }
    reader.press("Escape");
    reader.sweep_page(1, (0.1, 0.05), (0.8, 0.1));
    complete(&reader, "the highlight colours");
    reader.press("Escape");

    reader.click(".chip.title");
    reader.click("[data-item=arrange]");
    assert!(!reader.text_all(".sheet-label").is_empty());
    complete(&reader, "the page organiser");
    for menu in ["Split", "Select", "Layout"] {
        assert!(reader.screen_reader_asks(menu, Asked::Click), "{menu}");
        complete(&reader, menu);
        reader.press("Escape");
    }
}

#[test]
fn a_page_says_its_words_once_a_screen_reader_asks() {
    let mut reader = Reader::open(&moonowl::fixture::long_prose_pdf());
    assert!(read(&reader).is_empty());

    reader.read_out();
    let words = read(&reader);
    assert_eq!(words[0], "Page 1");
    assert!(words.len() > 2, "{words:#?}");
    assert!(
        words.iter().any(|said| said.contains("Line 9 of page 1 ")),
        "{words:#?}"
    );
    let heading = find(&reader, "Page 1").unwrap();
    assert_eq!(heading.role(), Role::Heading);

    // Each paragraph is inside the page, and the next one is further down.
    let (left, top, width, height) = reader.box_of(".page").unwrap();
    let mut last = 0.0;
    for said in words.iter().skip(1).take_while(|said| *said != "Page 2") {
        let node = find(&reader, said).unwrap();
        let heading = said.as_str() == "Page 1 of the fixture.";
        let role = if heading { Role::Heading } else { Role::Label };
        assert_eq!(node.role(), role);
        let at = node.bounds().unwrap();
        assert!(at.x0 >= left as f64 && at.x1 <= (left + width) as f64 + 1.0);
        assert!(
            at.y0 >= top as f64 && at.y1 <= (top + height) as f64 + 1.0,
            "{said:?} at {at:?}, on a page at {top} with {height}"
        );
        assert!(at.y0 > last, "{said:?} at {at:?}");
        assert!(at.height() > 5.0);
        last = at.y0;
    }
}

#[test]
fn a_page_with_no_text_says_so() {
    let mut reader = Reader::open(&moonowl::fixture::scanned_pdf());
    reader.read_out();
    let words = read(&reader);
    assert!(words[1].starts_with("This page has no text"), "{words:?}");
}

/// The words are boxes over the page, and a press still reaches the page.
#[test]
fn the_words_do_not_take_the_presses() {
    let word = |read_out: bool| {
        let mut reader = Reader::open(&moonowl::fixture::prose_pdf());
        if read_out {
            reader.read_out();
        }
        reader.double_click_on(1, (0.3, 0.3));
        reader.press_action(Action::Copy);
        reader.copied()
    };
    let copied = word(false);
    assert!(!copied.is_empty());
    assert_eq!(word(true), copied);
}

/// The next page is reached by reading on, so what is read is brought into
/// sight, and the page after it is there to be read next.
#[test]
fn reading_on_scrolls_the_pages() {
    let mut reader = Reader::open(&Reader::book());
    reader.read_out();
    for page in 1..=6 {
        let name = format!("Page {page}");
        assert!(find(&reader, &name).is_some(), "{name} cannot be reached");
        assert!(reader.screen_reader_asks(&name, Asked::ScrollIntoView));
        reader.later(1.0);
        let at = find(&reader, &name).unwrap().bounds().unwrap();
        assert!((0.0..900.0).contains(&at.y0), "{name} is at {at:?}");
    }
}

#[test]
fn a_switch_and_a_choice_say_how_they_stand() {
    let mut reader = Reader::open(&Reader::book());
    reader.screen_reader_asks("Theme", Asked::Click);
    let dark = |reader: &Reader| find(reader, "Dark mode").and_then(|node| node.toggled());
    assert_eq!(dark(&reader), Some(Toggled::False));
    assert!(find(&reader, "Chosen Moonowl Light As printed").is_some());
    assert!(reader.screen_reader_asks("Dark mode", Asked::Click));
    assert_eq!(dark(&reader), Some(Toggled::True));
}

#[test]
fn a_notice_is_said_as_it_appears() {
    let mut reader = Reader::open(&Reader::book());
    reader.press_action(Action::Toolbar);
    let status = (stops(&reader).into_iter()).find(|node| node.role() == Role::Status);
    assert_eq!(status.and_then(|node| node.live()), Some(Live::Polite));
}

/// It asks once for each window, and the window can show another document
/// afterwards.
#[test]
fn a_document_opened_later_says_its_words_too() {
    let mut reader = Reader::empty(Options::default());
    reader.read_out();
    assert!(read(&reader).is_empty());
    reader.hand_over(&moonowl::fixture::prose_pdf());
    assert_eq!(read(&reader)[0], "Page 1");
}

#[test]
fn a_window_that_opens_over_the_document_is_announced() {
    let mut reader = Reader::open(&Reader::book());
    reader.press_action(Action::Settings);
    let tree = reader.told();
    let focus = (tree.nodes.iter()).find(|(id, _)| *id == tree.focus);
    assert_eq!(focus.and_then(|(_, node)| node.label()), Some("Settings"));
}

/// A page whose text was let go of while the reader was far away says its
/// words again when they come back.
#[test]
fn a_page_come_back_to_says_its_words_again() {
    let mut reader = Reader::open(&Reader::book());
    reader.read_out();
    let words = read(&reader);
    assert!(words.contains(&"Page 1".to_string()), "{words:?}");
    for _ in 0..90 {
        reader.press(" ");
    }
    let far: usize = reader.state().label.parse().unwrap();
    assert!(far > moonowl::app::TEXT_CACHE, "only on page {far}");
    reader.press("Home");
    reader.settle();
    assert_eq!(read(&reader), words);
}
