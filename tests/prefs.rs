//! The Settings window: five pages, and the switches in them doing what they
//! say.
//!
//! It is a window in the flow rather than one of the system's — see
//! `src/prefs.rs` — which is why it can be tested here at all: a second winit
//! window would be a second `Viewer` over a second `Store`, and the harness
//! has no windows.

use blitz_dom::Document as _;
use moonowl::harness::{Options, Reader};
use moonowl::keymap::Action;
use moonowl::theme;

fn book() -> Reader {
    Reader::open(&Reader::book())
}

/// Whether the window is up.
fn open(reader: &Reader) -> bool {
    reader.harness.query(".window").is_some()
}

/// Which page the nav column has in force.
fn page(reader: &Reader) -> String {
    reader.harness.text_content(".nav-item.on")
}

#[test]
fn the_settings_window_opens_on_its_key_and_leaves_on_escape() {
    let mut reader = book();
    assert!(!open(&reader));
    reader.press_chord("mod+,");
    assert!(open(&reader), "⌘, is the app's own key for it");
    assert_eq!(page(&reader), "Reading");

    reader.press("Escape");
    assert!(!open(&reader));

    // And it comes back to the page it was left on, which is what a window
    // with a nav column is expected to do.
    reader.press_chord("mod+,");
    reader.click_nth(".nav-item", 3);
    assert_eq!(page(&reader), "Keyboard");
    reader.press("Escape");
    reader.press_chord("mod+,");
    assert_eq!(page(&reader), "Keyboard");
}

#[test]
fn the_cog_opens_a_menu_and_the_menu_opens_the_window() {
    // ⌘, is not discoverable, and the app has a Settings button at the end of
    // its bar. **What the button opens is a menu**, not the window: the
    // switches somebody reaches for while reading are one press, and "All
    // settings…" at the foot of it is the way to the rest. Going straight to
    // the window would put a window over the document for a switch.
    let mut reader = book();
    reader.click(".chip.settings");
    assert!(!open(&reader), "the window is not up");
    assert_eq!(reader.state().menu.as_deref(), Some("settings"));

    // "All settings…", which is the door to the window.
    reader.click(".menu.settings [data-item=settings]");
    assert!(open(&reader), "and now it is");
}

#[test]
fn a_press_beside_the_window_closes_it_and_a_press_inside_does_not() {
    let mut reader = book();
    reader.press_chord("mod+,");

    // Inside: the frame stops the press before the scrim sees it.
    let (x, y) = reader.harness.center_of(".window-pane");
    reader.click_at(x, y);
    assert!(open(&reader), "a press inside stays inside");

    // Beside it: the scrim's own press.
    reader.click_at(20.0, 500.0);
    assert!(!open(&reader));
}

#[test]
fn a_switch_changes_the_reader_and_is_written_down() {
    let mut reader = book();
    reader.press_chord("mod+,");
    let before = reader.harness.layout_rect(".page");

    // "Trim the margins" is the fourth field on the Reading page and the
    // first switch on it. **What is asserted is the page**, because that is
    // where a reader would see it. The toolbar has no Trim chip: trimming is a
    // setting somebody turns on for a scanned book and leaves on, not a thing
    // pressed twice in an hour.
    // Off, the knob is at the start of its track, not in the middle of it.
    let track = reader.box_of(".switch").unwrap();
    let knob = reader.box_of(".switch-knob").unwrap();
    assert!(
        knob.0 - track.0 < 5.0,
        "an off knob sits left: {track:?} {knob:?}"
    );
    reader.click(".switch");
    assert_eq!(
        reader.harness.attr(".switch", "aria-checked").as_deref(),
        Some("true"),
        "the switch says so, which is what a screen reader is told",
    );
    let knob = reader.box_of(".switch-knob").unwrap();
    assert!(
        knob.0 - track.0 > 14.0,
        "an on knob sits right: {track:?} {knob:?}"
    );
    let after = reader.harness.layout_rect(".page");
    assert!(
        (after.height - before.height).abs() > 1.0,
        "a page with its margins taken off is a different shape: \
         {before:?} against {after:?}",
    );

    // Written down rather than only done: a second reader on the same config
    // directory opens trimming.
    let config = reader.config.clone();
    let mut beside = Reader::open_with(
        &Reader::book(),
        Options {
            config,
            ..Options::default()
        },
    );
    beside.press_chord("mod+,");
    assert_eq!(
        beside.harness.attr(".switch", "aria-checked").as_deref(),
        Some("true"),
    );
}

#[test]
fn a_row_of_choices_changes_what_is_in_force() {
    let mut reader = book();
    reader.press_chord("mod+,");
    assert_eq!(
        reader
            .harness
            .text_content(".segmented .segment.on .segment-default"),
        "Default",
        "the choice in force is the default, and says so",
    );
    // Page progression is the first segmented control, and paged is its
    // second option. Nothing else in this app can reach it: there is
    // deliberately no shortcut for it, which is the brief's own rule.
    reader.click_nth(".segmented .segment", 1);
    // Paged mode lays out one row and nothing else — see `Layout::relayout`,
    // where that is the whole of the difference between the two modes — so
    // the pages in the DOM are what says it happened.
    assert_eq!(reader.state().mounted, vec![1]);
    assert_eq!(
        reader
            .harness
            .attr(".segmented .segment", "aria-pressed")
            .as_deref(),
        Some("false"),
        "and the one that was in force stands down",
    );
}

#[test]
fn a_number_can_be_stepped_and_typed() {
    let mut reader = book();
    // Fit page first, so that there is more than one page in the window to
    // measure between: at fit width a page of this fixture is taller than the
    // window and only one is mounted.
    reader.press_action(Action::FitPage);
    reader.press_chord("mod+,");
    // Measured off the pages rather than off the setting: the gap is a
    // distance on the screen, and the screen is where it has to appear.
    let gap = |reader: &Reader| {
        let pages = reader.harness.query_all(".page");
        let first = reader.harness.layout_rect_of(pages[0]);
        let second = reader.harness.layout_rect_of(pages[1]);
        (second.y - (first.y + first.height)).round()
    };
    assert_eq!(gap(&reader), 16.0, "the default");

    // The first stepper on the Reading page is the space between pages.
    reader.click(".stepper .step-up");
    assert_eq!(gap(&reader), 20.0, "one press is one step");

    // And a typed value is clamped to the range but never snapped to the
    // step: the step is how far one press moves, not a list of the answers
    // allowed.
    //
    // A click into the field selects what is in it, so typing replaces it.
    reader.click(".step-field");
    reader.type_text("28");
    assert_eq!(gap(&reader), 28.0, "typed over");

    // A second click, into the field that already has the keyboard, puts the
    // caret where it landed: just inside the right edge is after the number,
    // so Backspace takes its last digit.
    let field = reader.harness.layout_rect(".step-field");
    reader.click_at(field.x + field.width - 3.0, field.y + field.height / 2.0);
    reader.press("Backspace");
    reader.type_text("4");
    assert_eq!(gap(&reader), 24.0, "edited in place");

    // A fraction is kept, in pixels as anywhere else.
    reader.click(".pane-title");
    reader.click(".step-field");
    reader.type_text("10.5");
    reader.click(".pane-title");
    assert_eq!(reader.attribute_all(".step-field", "value")[0], "10.5");
}

/// **Every field on the page can be typed into, and a press elsewhere leaves
/// it.** A stepper does not ask for the keyboard: the innermost asker wins
/// every event, so the last one on the page ("Wait before hiding it") would
/// have the focus the moment the window opened and take it back from any
/// other field clicked into.
#[test]
fn any_stepper_takes_the_keyboard_and_a_press_elsewhere_gives_it_back() {
    let mut reader = Reader::open_with(
        &Reader::book(),
        Options {
            settings: vec![("hide_cursor".into(), serde_json::json!(true))],
            ..Options::default()
        },
    );
    reader.press_chord("mod+,");
    let focused = |reader: &Reader| reader.harness.doc.inner().get_focussed_node_id();
    let fields = reader.harness.query_all(".step-field");
    assert!(fields.len() > 1, "more than one stepper on the page");
    assert!(
        !fields.iter().any(|&id| focused(&reader) == Some(id)),
        "none has it on opening"
    );

    reader.click(".step-field");
    assert_eq!(focused(&reader), Some(fields[0]), "the one clicked has it");

    reader.click(".pane-title");
    assert!(
        !fields.iter().any(|&id| focused(&reader) == Some(id)),
        "and gave it up"
    );

    // Enter confirms the way the press elsewhere did, and shows the clamped
    // number rather than what was typed: the gap's maximum is 64.
    reader.click(".step-field");
    reader.type_text("900");
    reader.press("Enter");
    assert!(
        !fields.iter().any(|&id| focused(&reader) == Some(id)),
        "Enter gives it up too"
    );
    assert_eq!(reader.attribute_all(".step-field", "value")[0], "64");
}

/// The pointer's wait takes a fraction, written either way round, and zero.
#[test]
fn the_pointers_wait_takes_decimals_and_zero() {
    let mut reader = Reader::open_with(
        &Reader::book(),
        Options {
            settings: vec![("hide_cursor".into(), serde_json::json!(true))],
            ..Options::default()
        },
    );
    reader.press_chord("mod+,");
    let wait = |reader: &mut Reader, typed: &str| {
        // Reached by Tab, because it is below the fold of the page.
        let field = reader.harness.query_all(".step-field").last().copied();
        for _ in 0..80 {
            if reader.harness.doc.inner().get_focussed_node_id() == field {
                break;
            }
            reader.press("Tab");
        }
        for _ in 0..4 {
            reader.press("Backspace");
        }
        reader.type_text(typed);
        reader.click(".pane-title");
        reader.attribute_all(".step-field", "value").pop().unwrap()
    };
    assert_eq!(wait(&mut reader, "1,5"), "1.5");
    assert_eq!(wait(&mut reader, "0.65"), "0.65");
    assert_eq!(
        wait(&mut reader, "0.256"),
        "0.26",
        "two places after the point"
    );
    assert_eq!(wait(&mut reader, "0"), "0");
}

/// Tab is the other way into a field, and it puts the caret after the number.
#[test]
fn a_field_reached_by_tab_has_its_caret_at_the_end() {
    let mut reader = book();
    reader.press_action(Action::FitPage);
    reader.press_chord("mod+,");
    // Tab walks every button before it, the toolbar's included.
    let field = reader.harness.query(".step-field");
    for _ in 0..40 {
        if reader.harness.doc.inner().get_focussed_node_id() == field {
            break;
        }
        reader.press("Tab");
    }
    assert_eq!(
        reader.harness.doc.inner().get_focussed_node_id(),
        field,
        "Tab reached it"
    );
    reader.press("Backspace");
    reader.type_text("8");
    let pages = reader.harness.query_all(".page");
    let first = reader.harness.layout_rect_of(pages[0]);
    let second = reader.harness.layout_rect_of(pages[1]);
    assert_eq!(
        (second.y - (first.y + first.height)).round(),
        18.0,
        "16 became 1, then 18"
    );
}

#[test]
fn the_keyboard_page_is_drawn_from_the_keymap() {
    // A hand-written table of shortcuts drifts the moment a key moves, so
    // every row is an action out of the
    // keymap with whatever `keys.toml` gave it.
    let mut reader = Reader::open_with(
        &Reader::book(),
        Options {
            keys: [("next-page".to_string(), vec!["n".to_string()])]
                .into_iter()
                .collect(),
            ..Options::default()
        },
    );
    reader.press_chord("mod+,");
    reader.click_nth(".nav-item", 3);

    let listed: String = reader
        .harness
        .query_all(".keys")
        .iter()
        .map(|&node| reader.harness.layout_rect_of(node))
        .map(|_| String::new())
        .collect::<String>()
        + &reader.harness.text_content(".window-pane");
    assert!(
        // Lower case, as typed: a capital is ⇧ and the letter, which is how
        // `G` (last page) is told apart from `g g` (first).
        listed.contains("Go to the next pagen"),
        "a rebound key is the key it was rebound to: {listed}",
    );
    assert!(
        listed.contains("Search this document"),
        "and the rest of the keymap is still listed",
    );
}

#[test]
fn a_theme_is_chosen_from_its_own_swatch() {
    let mut reader = book();
    reader.press_chord("mod+,");
    reader.click_nth(".nav-item", 1);

    let cards = reader.harness.query_all(".theme-card").len();
    assert_eq!(
        cards,
        theme::BUILT_IN.len(),
        "every shipped theme is listed"
    );

    let card = reader
        .text_all(".theme-card")
        .iter()
        .position(|row| row.contains("Moonowl Dark"))
        .expect("listed");
    reader.click_nth(".theme-card", card);
    assert_eq!(reader.state().theme, "Moonowl Dark");
}

/* --------------------------------------------------- dark mode, and the machine */

/// Which of the Appearance page's switches is on, by its label.
fn switched(reader: &Reader, label: &str) -> bool {
    let labels = reader.text_all(".field-label");
    let index = labels
        .iter()
        .position(|found| found == label)
        .unwrap_or_else(|| panic!("no field called {label}: {labels:?}"));
    reader.attribute_all("[role='switch']", "aria-checked")[index] == "true"
}

/// The Appearance page, with the switches on it.
fn appearance(reader: &mut Reader) {
    reader.press_chord("mod+,");
    reader.click_nth(".nav-item", 1);
    assert_eq!(page(reader), "Appearance");
}

/// A theme that leaves the page alone has no use for a link colour, so the
/// editor offers one only while the document is recoloured.
#[test]
fn the_link_colour_is_offered_only_while_recolouring() {
    let mut reader = book();
    appearance(&mut reader);
    reader.wheel_over(".window-pane", 600.0);
    // "New theme…", from Moonowl Light, which does not recolour.
    reader.click(".pane-actions button");
    let has_links = |reader: &Reader| reader.text_all(".field-label").iter().any(|l| l == "Links");
    assert!(!has_links(&reader), "{:?}", reader.text_all(".field-label"));
    // The editor's own switch is the last on the page.
    let last = reader
        .attribute_all("[role='switch']", "aria-checked")
        .len()
        - 1;
    reader.click_nth("[role='switch']", last);
    assert!(has_links(&reader), "{:?}", reader.text_all(".field-label"));
}

/// Five buttons under the theme grid for a theme of your own. The row wraps,
/// so the last of them, Delete, is not cut off at the right.
#[test]
fn every_theme_button_fits_inside_the_page() {
    let temp = std::fs::canonicalize(std::env::temp_dir()).expect("a temp directory");
    let dir = temp.join(format!("moonowl-prefs-{}-buttons", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("themes")).expect("a themes directory");
    std::fs::write(
        dir.join("themes/fake-horse.toml"),
        "name = \"Fake Horse\"\ntext = \"#222222\"\nbackground = \"#eeeeee\"\n",
    )
    .expect("a theme");
    let mut reader = Reader::open_with(
        &Reader::book(),
        Options {
            config: dir,
            settings: vec![("theme".into(), serde_json::json!("fake-horse"))],
            ..Options::default()
        },
    );
    appearance(&mut reader);
    // The reader's own theme is marked in the grid, and no shipped one is.
    assert_eq!(reader.text_all(".theme-mine"), ["Yours"]);
    let (row_x, _, row_width, _) = reader.box_of(".pane-actions").expect("the row");
    let (x, _, width, _) = reader.box_of(".pane-actions .danger").expect("Delete");
    assert!(
        x + width <= row_x + row_width + 0.5,
        "Delete ends at {} and the row at {}",
        x + width,
        row_x + row_width
    );
}

/// Import and export in the theme editor are greyed out exactly while the
/// draft is unsaved — and only then. `disabled="false"` would still disable
/// them.
#[test]
fn the_editor_greys_out_import_and_export_only_while_unsaved() {
    let temp = std::fs::canonicalize(std::env::temp_dir()).expect("a temp directory");
    let dir = temp.join(format!("moonowl-prefs-{}-greyed", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("themes")).expect("a themes directory");
    std::fs::write(
        dir.join("themes/fake-horse.toml"),
        "name = \"Fake Horse\"\ntext = \"#222222\"\nbackground = \"#eeeeee\"\n",
    )
    .expect("a theme");
    let mut reader = Reader::open_with(
        &Reader::book(),
        Options {
            config: dir,
            settings: vec![("theme".into(), serde_json::json!("fake-horse"))],
            ..Options::default()
        },
    );
    appearance(&mut reader);
    let greyed = |reader: &Reader| -> Vec<String> {
        let names = reader.text_all(".pane-actions button");
        let off = reader.attribute_all(".pane-actions button", "disabled");
        names
            .into_iter()
            .zip(off)
            .filter(|(name, off)| {
                name.ends_with("theme…") && !name.starts_with("New") && !off.is_empty()
            })
            .map(|(name, _)| name)
            .collect()
    };
    assert!(greyed(&reader).is_empty(), "the Themes view greys nothing");

    // "Edit Fake Horse…", a theme on disk with nothing changed yet.
    reader.wheel_over(".window-pane", 600.0);
    reader.click_nth(".pane-actions button", 1);
    assert_eq!(
        reader.text_all(".pane-group").last().map(String::as_str),
        Some("Edit theme")
    );
    assert!(greyed(&reader).is_empty(), "saved: {:?}", greyed(&reader));

    // The editor's own switch, "Recolour the document", is the last one.
    let last = reader
        .attribute_all("[role='switch']", "aria-checked")
        .len()
        - 1;
    reader.click_nth("[role='switch']", last);
    assert_eq!(greyed(&reader), ["Import theme…", "Export theme…"]);
}

#[test]
fn dark_mode_is_a_key_and_a_switch_and_they_are_the_same_thing() {
    let mut reader = Reader::open(&Reader::book());
    assert_eq!(reader.state().theme, "Moonowl Light");

    // ⌘D.
    reader.press_chord("mod+d");
    assert_eq!(reader.state().theme, "Moonowl Dark");
    reader.press_chord("mod+d");
    assert_eq!(reader.state().theme, "Moonowl Light");

    // And the switch on the Appearance page, which is the same call.
    appearance(&mut reader);
    assert!(!switched(&reader, "Dark mode"));
    // Second on the page: the app puts "Follow the system" above it.
    reader.click_nth("[role='switch']", 1);
    assert!(switched(&reader, "Dark mode"));
    reader.press("Escape");
    assert_eq!(reader.state().theme, "Moonowl Dark");
}

#[test]
fn dark_mode_returns_to_the_pair_the_reader_chose() {
    // Sepia by day and Tokyo Night by night, which is the whole reason there
    // are two remembered slots rather than one remembered theme.
    let mut reader = Reader::open_with(
        &Reader::book(),
        Options {
            settings: vec![
                ("theme".into(), "sepia".into()),
                ("light_theme".into(), "sepia".into()),
                ("dark_theme".into(), "tokyo-night".into()),
            ],
            ..Options::default()
        },
    );
    assert_eq!(reader.state().theme, "Sepia");
    reader.press_chord("mod+d");
    assert_eq!(reader.state().theme, "Tokyo Night");
    reader.press_chord("mod+d");
    assert_eq!(reader.state().theme, "Sepia", "not Moonowl Light");
}

#[test]
fn a_dark_machine_is_read_in_the_dark_from_the_first_frame() {
    // Not "the theme changes shortly after launch": the reader asks the
    // window before it lays anything out, so a dark machine never sees a
    // white page on the way in. There is no frame here in which it is light.
    let reader = Reader::open_with(
        &Reader::book(),
        Options {
            appearance: Some(true),
            ..Options::default()
        },
    );
    assert_eq!(reader.state().theme, "Moonowl Dark");
}

#[test]
fn the_machine_changing_its_mind_is_followed_around_a_choice_against_it() {
    let mut reader = Reader::open_with(
        &Reader::book(),
        Options {
            appearance: Some(false),
            ..Options::default()
        },
    );
    assert_eq!(reader.state().theme, "Moonowl Light");

    // Evening.
    reader.set_appearance(Some(true));
    assert_eq!(reader.state().theme, "Moonowl Dark");
    reader.set_appearance(Some(false));
    assert_eq!(reader.state().theme, "Moonowl Light");

    // Now the reader overrules it, by pressing ⌘D at noon. The choice holds
    // until the machine next switches, the reader is told so, and the switch
    // is left alone: no setting moves another.
    reader.press_chord("mod+d");
    assert_eq!(reader.state().theme, "Moonowl Dark");
    assert!(
        reader
            .state()
            .notice
            .contains("Until the system next switches"),
        "{}",
        reader.state().notice
    );
    appearance(&mut reader);
    assert!(switched(&reader, "Follow the system"));
    reader.press("Escape");

    // The machine saying light again is not a switch, and leaves them there…
    reader.set_appearance(Some(false));
    assert_eq!(reader.state().theme, "Moonowl Dark");
    // …and its next real switch is followed as before.
    reader.set_appearance(Some(true));
    reader.set_appearance(Some(false));
    assert_eq!(reader.state().theme, "Moonowl Light");
}

#[test]
fn following_can_be_switched_back_on_and_takes_effect_at_once() {
    // A switch that says "follow the system" and leaves a light theme up on a
    // dark machine has not been believed by anybody.
    let mut reader = Reader::open_with(
        &Reader::book(),
        Options {
            appearance: Some(true),
            settings: vec![("follow_system_theme".into(), false.into())],
            ..Options::default()
        },
    );
    assert_eq!(
        reader.state().theme,
        "Moonowl Light",
        "not following, so not moved"
    );

    appearance(&mut reader);
    assert!(!switched(&reader, "Follow the system"));
    reader.click_nth("[role='switch']", 0);
    assert!(switched(&reader, "Follow the system"));
    reader.press("Escape");
    assert_eq!(reader.state().theme, "Moonowl Dark");
}

#[test]
fn a_machine_that_will_not_say_leaves_the_reader_alone() {
    // winit answers `Option<Theme>` and the `None` is real. Read as "light"
    // it would move every reader on such a platform to the light theme at
    // every launch, and turn following off the first time they chose a dark
    // one — which is why `Store::outside` is an `Option` all the way down.
    let mut reader = Reader::open_with(
        &Reader::book(),
        Options {
            settings: vec![
                ("theme".into(), theme::DEFAULT_DARK.into()),
                ("dark_theme".into(), theme::DEFAULT_DARK.into()),
            ],
            ..Options::default()
        },
    );
    assert_eq!(reader.state().theme, "Moonowl Dark");
    reader.set_appearance(None);
    assert_eq!(reader.state().theme, "Moonowl Dark");

    appearance(&mut reader);
    // The switch still reads the setting rather than what the setting can do
    // today — a control that reads back other than what is in the file is the
    // picker lying about the page. The sentence under it is where the
    // machine's silence is said.
    assert!(switched(&reader, "Follow the system"));
    let notes = reader.text_all(".field-note");
    assert!(
        notes
            .iter()
            .any(|note| note.contains("does not report an appearance")),
        "{notes:?}"
    );
}

/// **A page of settings starts at the top of its box.**
///
/// The pane scrolls — Reading is taller than the window — and the offset
/// belongs to the node rather than to what is in it. If leaving a scrolled
/// Reading for About kept the scroll, About, which is four short paragraphs,
/// would sit entirely above the top of the box, and the reader would see a
/// blank page.
#[test]
fn a_page_opened_after_a_scrolled_one_starts_at_the_top() {
    let mut reader = book();
    reader.press_chord("mod+,");
    let fresh = reader.harness.layout_rect(".pane-title").y;

    reader.wheel_over(".window-pane", 400.0);
    assert!(
        reader.harness.layout_rect(".pane-title").y < fresh,
        "Reading scrolls",
    );

    // About is the last of the five and the shortest.
    reader.click_nth(".nav-item", 4);
    assert_eq!(page(&reader), "About");
    assert_eq!(
        reader.harness.layout_rect(".pane-title").y,
        fresh,
        "and About is where a page starts",
    );
    assert!(
        reader
            .harness
            .text_content(".window-pane")
            .contains("A calm place to read"),
        "with what is on it on screen",
    );
}

/// About is one press from the Settings menu, says who made the reader and
/// where its source is, and the link opens.
#[test]
fn about_names_the_maker_and_links_the_source() {
    let mut reader = book();
    reader.click(".chip.settings");
    reader.click(".menu.settings [data-item=about]");
    assert_eq!(page(&reader), "About");
    assert!(reader
        .harness
        .text_content(".window-pane")
        .contains("Lukas Jung using Claude"));
    reader.click(".chip.github");
    assert_eq!(reader.opened(), ["https://github.com/lhdjung/moonowl"]);
}

/// **A theme card shows a page, not a palette.**
///
/// The card says what reading under a theme looks like — a word of body text
/// and a link, each in the ink it would really be drawn in. The link matters:
/// nothing else in this window shows a theme's link colour, which is a colour a
/// reader picks a theme for and cannot otherwise see until they meet a link.
#[test]
fn every_theme_card_shows_its_own_link_colour() {
    let mut reader = book();
    reader.press_chord("mod+,");
    reader.click_nth(".nav-item", 1);

    let cards = reader.harness.query_all(".theme-card").len();
    assert!(cards > 1, "the shipped themes are listed: {cards}");
    assert_eq!(
        reader.harness.query_all(".swatch-link").len(),
        cards,
        "one link on every card",
    );
    assert!(
        reader.harness.text_content(".theme-card").contains("Link"),
        "and it says so",
    );
}

/// **Naming a theme is not making one per letter.** The draft is shown by
/// standing it in the theme list, and a theme with no file has no id to be
/// found by. If every keystroke appended another copy, a reader typing
/// "Brownie" would see B, Br, Bro and four more pile up in the Theme menu.
#[test]
fn naming_a_new_theme_leaves_one_theme_in_the_list() {
    let mut reader = book();
    reader.press_chord("mod+,");
    reader.click_nth(".nav-item", 1);
    reader.wheel_over(".window-pane", 600.0);
    // "New theme…", the first of the buttons under the cards.
    reader.click(".pane-actions button");
    reader.click(".text-field");
    reader.type_text("Brownie");
    // Out of the window, which saves the draft: the Theme menu in the bar is
    // where a pile would show, so what is left is the shipped list and one
    // theme beside it. Escape twice, because it leaves the field before it
    // leaves the window — see
    // `escape_leaves_the_field_then_the_picker_then_the_window`.
    reader.press("Escape");
    reader.press("Escape");
    reader.click(".chip.theme");
    assert_eq!(
        reader.harness.query_all(".menu.theme .swatch").len(),
        theme::BUILT_IN.len() + 1,
        "the shipped themes, and Brownie once",
    );
}

/// Into the theme editor, with a new theme in it.
fn editing(reader: &mut Reader) {
    reader.press_chord("mod+,");
    reader.click_nth(".nav-item", 1);
    // Far enough down to reach "New theme…". The editor opens at its own
    // top, whatever the list was scrolled to.
    reader.wheel_over(".window-pane", 346.0);
    reader.click(".pane-actions button");
}

#[test]
fn the_editor_opens_at_its_top() {
    let mut reader = book();
    editing(&mut reader);
    let pane = reader.box_of(".window-pane").expect("the pane");
    let heading = reader
        .box_of(".window-pane h3")
        .expect("the editor's heading");
    assert!(heading.1 >= pane.1, "{heading:?} is above {pane:?}");
}

/// **The picker stays inside the window**, and its square is as wide as the
/// swatches under it.
#[test]
fn the_picker_fits_the_window_and_lines_up() {
    let mut reader = book();
    editing(&mut reader);
    reader.click_nth(".color-swatch", 0);
    let window = reader.box_of(".window").expect("the window");
    let picker = reader.box_of(".color-picker").expect("the picker");
    assert!(
        picker.0 + picker.2 <= window.0 + window.2,
        "{picker:?} runs past {window:?}"
    );
    let square = reader.box_of(".color-square").expect("the square");
    let grid = reader.box_of(".color-grid").expect("the swatches");
    assert_eq!(square.2, grid.2);
}

/// **A drag in the picker that ends on a button does not press it.** Letting
/// go over the window's Close would otherwise close it.
#[test]
fn a_drag_out_of_the_picker_presses_nothing() {
    let mut reader = book();
    editing(&mut reader);
    reader.click_nth(".color-swatch", 0);
    let (x, y) = reader.harness.center_of(".color-square");
    let close = reader.harness.center_of(".window-close");
    reader.harness.mouse_down_at(x, y);
    reader.harness.mouse_up_at(close.0, close.1);
    reader.settle();
    assert!(reader.harness.query(".color-square").is_some());
}

/// **A hex field holds what is typed, and complains rather than correcting.**
/// If it showed the theme's colour and passed on only what parsed, every
/// keystroke that was not yet a colour would be rewritten under the caret: a
/// Backspace would take a character out and the field would put it straight
/// back, which makes editing six digits a fight.
#[test]
fn a_colour_can_be_typed_wrong_on_the_way_to_being_right() {
    let mut reader = book();
    editing(&mut reader);
    let was = reader.attribute_all(".color-swatch", "style");
    let full = reader.field(".color-hex");
    assert_eq!(full.len(), 7, "six digits and a hash: {full}");

    // A digit taken out is a colour no longer, and the box says so and keeps
    // what is in it.
    reader.click_nth(".color-hex", 0);
    reader.press("End");
    reader.press("Backspace");
    let short = reader.field(".color-hex");
    assert_eq!(short, full[..full.len() - 1], "the digit went: {short}");
    assert!(
        reader.harness.query(".color-hex.unreadable").is_some(),
        "and five digits is not a colour",
    );
    assert_eq!(
        reader.attribute_all(".color-swatch", "style"),
        was,
        "so nothing has changed colour",
    );

    // Typed back to six, and the theme wears it as it is typed.
    reader.type_text("0");
    assert_eq!(reader.field(".color-hex").len(), 7);
    assert_ne!(
        reader.attribute_all(".color-swatch", "style"),
        was,
        "a colour that reads is worn as soon as it does",
    );
}

/// **A colour pasted without its `#` is still a colour.**
#[test]
fn a_colour_without_its_hash_is_read() {
    let mut reader = book();
    editing(&mut reader);
    reader.click_nth(".color-hex", 0);
    reader.press_chord("mod+a");
    reader.type_text("2f3237");
    assert!(reader.harness.query(".color-hex.unreadable").is_none());
    assert!(
        reader.attribute_all(".color-swatch", "style")[0].contains("#2f3237"),
        "{:?}",
        reader.attribute_all(".color-swatch", "style")
    );
}

/// And what is left unreadable goes back to the colour the theme has, on the
/// way out of the field.
#[test]
fn an_unreadable_colour_reverts_when_the_field_is_left() {
    let mut reader = book();
    editing(&mut reader);
    let good = reader.field(".color-hex");

    reader.click_nth(".color-hex", 0);
    reader.type_text("nonsense");
    assert!(
        reader.harness.query(".color-hex.unreadable").is_some(),
        "the field says it cannot read that",
    );
    assert_eq!(reader.harness.text_content(".color-hint"), "Like #2f3237");
    // Away to the next field, which is what leaving one means.
    reader.click_nth(".color-hex", 1);
    assert_eq!(reader.field(".color-hex"), good, "the colour comes back");
    assert!(reader.harness.query(".color-hex.unreadable").is_none());
}

/// **A grid of colours to point at**, because six hexadecimal digits is a
/// question most readers cannot answer — and Blitz has no
/// `<input type="color">` to ask the system's own picker with.
#[test]
fn a_colour_can_be_chosen_from_the_swatches() {
    let mut reader = book();
    editing(&mut reader);
    assert!(
        reader.harness.query(".color-picker").is_none(),
        "shut to start with"
    );

    reader.click_nth(".color-swatch", 0);
    assert!(
        reader.harness.query(".color-picker").is_some(),
        "the grid is down"
    );
    let choices = reader.harness.query_all(".color-choice").len();
    assert!(choices > 20, "a grid worth pointing at: {choices}");

    reader.click_nth(".color-choice", 2);
    assert_eq!(
        reader.field(".color-hex"),
        "#d9dce1",
        "the third swatch, which is what the field now says",
    );
    assert!(
        reader.harness.query(".color-picker").is_none(),
        "and the grid is away"
    );
}

/// **Enter only takes what was typed and leaves the field**: the editor stays
/// up with the draft in it, and nothing is saved until Save.
#[test]
fn enter_in_the_editor_saves_nothing() {
    let mut reader = book();
    editing(&mut reader);
    reader.click(".text-field");
    let field = reader.focused();
    reader.type_text("!");
    reader.press("Enter");
    assert!(open(&reader), "the window is still up");
    assert_ne!(reader.focused(), field, "Enter leaves the name field");
    reader.click(".color-hex");
    let hex = reader.focused();
    reader.press("Enter");
    assert_ne!(reader.focused(), hex, "and a colour field");
    assert!(
        !reader.state().notice.starts_with("Saved"),
        "and nothing was saved: {}",
        reader.state().notice,
    );
    assert!(
        reader.field(".text-field").ends_with('!'),
        "the name is as typed"
    );
}

/// A press at a fraction of the way across a box, which is how the square and
/// the strip are asked for a colour.
fn click_in(reader: &mut Reader, selector: &str, at: (f32, f32)) {
    let (x, y, width, height) = reader.box_of(selector).expect("it is on screen");
    reader.click_at(x + width * at.0, y + height * at.1);
}

/// **The square is how every other colour is reached.** The forty swatches are
/// a shortcut; without a spectrum behind them, any colour outside the grid
/// would be a question of six hexadecimal digits — and Blitz has no
/// `<input type="color">` to ask it with.
///
/// The corners are what this checks, because they are the only points whose
/// answer does not depend on where the strip is: saturation runs out down the
/// left-hand edge and value runs out along the foot, so the near corner is
/// black and the one above it is white whatever hue is in use. The far corner
/// is the hue at full strength, which is where the strip comes in.
#[test]
fn the_square_reaches_the_colours_the_swatches_do_not() {
    fn channels(hex: &str) -> (u8, u8, u8) {
        let at = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).expect("six digits: {hex}");
        (at(1), at(3), at(5))
    }
    let mut reader = book();
    editing(&mut reader);
    reader.click_nth(".color-swatch", 0);
    assert!(
        reader.harness.query(".color-square").is_some(),
        "the square is down with the picker",
    );

    click_in(&mut reader, ".color-square", (0.01, 0.99));
    let (r, g, b) = channels(&reader.field(".color-hex"));
    assert!(r < 10 && g < 10 && b < 10, "the foot is black: {r} {g} {b}");

    click_in(&mut reader, ".color-square", (0.01, 0.01));
    let (r, g, b) = channels(&reader.field(".color-hex"));
    assert!(
        r > 245 && g > 245 && b > 245,
        "and straight up from it is white: {r} {g} {b}",
    );

    // Half way along the strip is cyan, and the far corner of the square is
    // whatever the strip says at full strength.
    click_in(&mut reader, ".color-strip", (0.5, 0.5));
    click_in(&mut reader, ".color-square", (0.99, 0.01));
    let (r, g, b) = channels(&reader.field(".color-hex"));
    assert!(
        r < 10 && g > 240 && b > 240,
        "the hue the strip was pointed at, at full strength: {r} {g} {b}",
    );
}

/// **Escape is a ladder, and the window is its last rung.** A field is nearer
/// than the picker under it and the picker is nearer than the window around
/// them, so thinking better of six hexadecimal digits leaves the field and
/// not the whole theme editor.
#[test]
fn escape_leaves_the_field_then_the_picker_then_the_window() {
    let mut reader = book();
    editing(&mut reader);

    // From inside a field: the caret is the innermost thing there is.
    reader.click_nth(".color-hex", 0);
    reader.press("Escape");
    assert!(
        reader.harness.query(".window-pane").is_some(),
        "the editor is still up",
    );

    // Then the picker, which Escape reaches once no field holds the keyboard.
    reader.click_nth(".color-swatch", 0);
    assert!(
        reader.harness.query(".color-picker").is_some(),
        "the picker is down"
    );
    reader.press("Escape");
    assert!(
        reader.harness.query(".color-picker").is_none(),
        "and Escape puts it away",
    );
    assert!(
        reader.harness.query(".window-pane").is_some(),
        "without taking the window with it",
    );

    // And then the window.
    reader.press("Escape");
    assert!(
        reader.harness.query(".window-pane").is_none(),
        "which is what Escape means with nothing nearer to leave",
    );
}

/// **Each colour field's picker is pointed at its own colour.** The square and
/// the strip remember a hue, because the round trip through HSV cannot — a
/// grey has no hue to read back — and a picker that carried the last field's
/// hue into the next one would put the marker somewhere the colour is not.
/// Which bites exactly where a picker is nicest to have: nudging a colour a
/// little is impossible when the square starts in the wrong place.
///
/// Here the fields are separate components, and a hue that is remembered is
/// dropped the moment it stops producing the colour the field holds. The
/// far corner of the square is the hue at full strength, so it is the one
/// point that says which hue the picker is on.
#[test]
fn a_second_field_does_not_inherit_the_first_ones_hue() {
    let mut reader = book();
    editing(&mut reader);

    // The first field is dragged to cyan and put away.
    reader.click_nth(".color-swatch", 0);
    click_in(&mut reader, ".color-strip", (0.5, 0.5));
    reader.click_nth(".color-swatch", 0);

    // The second is given a blue off the grid — index 30, `#2f7fc4` — which
    // closes the picker, and then asked for that hue at full strength.
    reader.click_nth(".color-swatch", 1);
    reader.click_nth(".color-choice", 30);
    reader.click_nth(".color-swatch", 1);
    click_in(&mut reader, ".color-square", (0.99, 0.01));

    let hex = reader.attribute_all(".color-hex", "value")[1].clone();
    let at = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).expect("six digits");
    let (r, g, b) = (at(1), at(3), at(5));
    assert!(
        r < 10 && (110..170).contains(&g) && b > 245,
        "the blue this field holds, not the cyan the last one was left on: {hex}",
    );
}

/// **An action button wears the theme that is on, not the one it was drawn
/// under.** Otherwise "New theme…" would keep Moonowl Light's dark ink after
/// a dark theme is chosen, which on a dark surface is no label at all.
#[test]
fn an_action_button_takes_a_new_themes_ink() {
    let mut reader = Reader::open_with(
        &Reader::book(),
        Options {
            width: 1100,
            height: 800,
            ..Options::default()
        },
    );
    reader.press_chord("mod+,");
    reader.click_nth(".nav-item", 1);
    reader.wheel_over(".window-pane", 3000.0);
    let high_contrast = reader
        .text_all(".theme-name")
        .iter()
        .position(|name| name == "High Contrast")
        .unwrap();
    reader.click_nth(".theme-card", high_contrast);
    let (x, y, w, h) = reader.box_of(".chip.action").unwrap();
    let shot = reader.screenshot();
    let scale = shot.width as f32 / 1100.0;
    let lit = (0..(w * scale) as u32).any(|dx| {
        (0..(h * scale) as u32)
            .any(|dy| shot.at((x * scale) as u32 + dx, (y * scale) as u32 + dy)[0] > 200)
    });
    assert!(lit, "white ink on a black theme");
}

/// **A label that cannot be selected does not offer to be.** Blitz shows the
/// text cursor over any text whose `user-select` is not `none`, and a bare
/// label in a flex button sits in an anonymous box that `.root *` never
/// reaches, which would put an I-beam over "Reading" in the nav column. A
/// field keeps its own.
#[test]
fn the_nav_column_shows_the_arrow_and_a_field_the_caret() {
    let mut reader = book();
    reader.press_chord("mod+,");
    let (left, top, _, height) = reader.box_of(".nav-item").expect("a nav item");
    // Over the word, past the icon.
    reader.point_to(left + 50.0, top + height / 2.0);
    let cursor = || format!("{:?}", reader.harness.doc.inner().get_cursor());
    assert_eq!(cursor(), "Some(Default)");

    reader.press("Escape");
    reader.press_chord("mod+f");
    let (x, y) = reader.harness.center_of(".find-field");
    reader.point_to(x, y);
    assert_eq!(
        format!("{:?}", reader.harness.doc.inner().get_cursor()),
        "Some(Text)"
    );
}

/// The Settings window up, and the first letters of its page's title
/// selected by a drag. Answers where the drag ended.
fn select_the_title(reader: &mut Reader) -> (f32, f32) {
    reader.press_chord("mod+,");
    // From the title's first letter, rightwards: its middle is past the end
    // of a short word.
    let (left, top, _, height) = reader.box_of(".pane-title").expect("a title");
    let (x, y) = (left + 2.0, top + height / 2.0);
    reader.harness.mouse_down_at(x, y);
    for step in 1..=4 {
        reader
            .harness
            .dispatch(blitz_traits::events::UiEvent::PointerMove(
                blitz_test_harness::pointer_event(
                    blitz_traits::events::BlitzPointerId::Mouse,
                    x + 10.0 * step as f32,
                    y,
                    blitz_traits::events::MouseEventButton::Main,
                    blitz_traits::events::MouseEventButtons::Primary,
                    Default::default(),
                ),
            ));
    }
    reader.harness.mouse_up_at(x + 40.0, y);
    (x + 40.0, y)
}

/// **What a window says can be selected**, as its controls cannot.
#[test]
fn a_windows_text_can_be_selected() {
    let mut reader = book();
    select_the_title(&mut reader);
    let selected = reader.harness.doc.inner().get_selected_text();
    assert!(
        selected
            .as_deref()
            .is_some_and(|text| !text.trim().is_empty()),
        "{selected:?}"
    );
}

/// **Two presses on a window's words select the word, three the paragraph**,
/// as they do in a field — and what is selected takes the theme's selection
/// colours, since a fixed light blue would be unreadable under Moonowl Dark's grey.
#[test]
fn a_windows_words_select_by_the_word_and_by_the_paragraph() {
    let mut reader = book();
    reader.press_chord("mod+,");
    reader.click_nth(".nav-item", 1);
    let dark = reader
        .text_all(".theme-name")
        .iter()
        .position(|name| name == "Moonowl Dark")
        .expect("Moonowl Dark");
    reader.click_nth(".theme-card", dark);
    reader.wheel_over(".window-pane", -3000.0);
    let note = reader.harness.text_content(".field-note");
    let (left, top, _, _) = reader.box_of(".field-note").expect("a note");
    let (x, y) = (left + 60.0, top + 8.0);

    reader.double_click_at(x, y);
    let word = reader
        .harness
        .doc
        .inner()
        .get_selected_text()
        .unwrap_or_default();
    assert!(
        !word.is_empty() && !word.contains(' ') && note.contains(&word),
        "{word:?}"
    );

    // The area is the theme's, not Blitz's blue.
    let style = reader.harness.attr(".root", "style").unwrap_or_default();
    let area = style
        .split("--selection-background: #")
        .nth(1)
        .map(|rest| &rest[..6])
        .expect("a selection colour");
    let byte = |i: usize| u8::from_str_radix(&area[i..i + 2], 16).expect("hex");
    let shot = reader.screenshot();
    let scale = shot.width as f32 / reader.width_of(".root").expect("a root") as f32;
    let painted = (0..20).any(|dx| {
        let pixel = shot.at(((x + dx as f32 - 10.0) * scale) as u32, (y * scale) as u32);
        pixel[..3] == [byte(0), byte(2), byte(4)]
    });
    assert!(painted, "no pixel near ({x}, {y}) is #{area}");

    reader.click(".pane-title");
    reader.harness.click_at(x, y);
    reader.harness.click_at(x, y);
    reader.harness.click_at(x, y);
    let paragraph = reader
        .harness
        .doc
        .inner()
        .get_selected_text()
        .unwrap_or_default();
    assert_eq!(paragraph.trim(), note.trim());
}

/// **A right-click on words selected in a window offers to copy them**, and
/// keeps them selected while it does.
#[test]
fn a_right_click_on_a_windows_selection_copies_it() {
    let mut reader = book();
    let (x, y) = select_the_title(&mut reader);
    let selected = reader
        .harness
        .doc
        .inner()
        .get_selected_text()
        .expect("selected");
    reader.right_click_at(x - 10.0, y);
    assert!(reader.harness.query(".copy-menu").is_some(), "a menu");
    assert_eq!(
        reader.harness.doc.inner().get_selected_text().as_deref(),
        Some(selected.as_str()),
        "and the words still selected",
    );
    reader.click(".copy-menu .menu-item");
    assert!(reader.harness.query(".copy-menu").is_none());
    assert_eq!(reader.copied(), vec![selected]);
    assert!(open(&reader), "Settings stays up");

    // With nothing selected, a right-click offers nothing.
    reader.click(".pane-title");
    reader.right_click_at(x - 10.0, y);
    assert!(reader.harness.query(".copy-menu").is_none());
}

/// **Keys about the document stay out of Settings.** Space and `j` do not
/// scroll the document behind the window, and `t` does not change its theme.
#[test]
fn keys_behind_settings_do_not_reach_the_document() {
    let mut reader = book();
    reader.press_chord("mod+,");
    let before = reader.state();
    reader.press("j");
    reader.press(" ");
    reader.press("t");
    let after = reader.state();
    assert_eq!(after.scroll, before.scroll);
    assert_eq!(after.theme, before.theme);
    reader.press("Escape");
    reader.press("j");
    assert!(
        reader.state().scroll > before.scroll,
        "and reach it again after"
    );
}

/// **A theme file that does not read is named, not silently left out**: the
/// brief invites writing themes by hand, and a typo otherwise looks like the
/// app ignoring the file.
#[test]
fn a_theme_file_that_does_not_read_is_named() {
    let dir = std::env::temp_dir().join(format!("moonowl-prefs-broken-{}", std::process::id()));
    let themes = dir.join("themes");
    std::fs::create_dir_all(&themes).expect("a themes directory");
    std::fs::write(themes.join("Typo.toml"), "name = \"Typo\ntext = ").expect("write");
    let mut reader = Reader::open_with(
        &Reader::book(),
        Options {
            config: dir.clone(),
            ..Options::default()
        },
    );
    reader.press_chord("mod+,");
    reader.click_nth(".nav-item", 1);
    let pane = reader.harness.text_content(".window-pane");
    assert!(pane.contains("Typo.toml"), "{pane}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// **Closing Settings saves the theme being edited**, however unfinished:
/// a stray click beside the window does not lose the work. The draft is not
/// worn again at the next ⌘, over whatever theme has been chosen since.
#[test]
fn closing_settings_saves_the_draft() {
    let mut reader = book();
    editing(&mut reader);
    reader.click(".text-field");
    reader.type_text("Draft");
    let draft = reader.state().theme;
    assert_eq!(draft, "Draft");

    reader.press("Escape");
    reader.press("Escape");
    assert!(!open(&reader));
    assert_eq!(reader.state().theme, draft, "saved and worn");
    assert_eq!(reader.state().notice, format!("Saved {draft}."));

    reader.click(".chip.theme");
    // Not the first row: the reader's own themes, the draft among them, are
    // listed first.
    let rows = reader.text_all(".menu.theme .menu-item");
    let other = rows
        .iter()
        .position(|row| row.contains("Professional"))
        .expect("listed");
    reader.click_nth(".menu.theme .menu-item", other);
    let chosen = reader.state().theme;
    assert_ne!(chosen, draft);
    reader.press_chord("mod+,");
    assert_eq!(reader.state().theme, chosen, "no draft comes back over it");
}

/// **An editor opened and left makes no theme.**
#[test]
fn closing_an_untouched_draft_saves_nothing() {
    let mut reader = book();
    let worn = reader.state().theme;
    editing(&mut reader);
    reader.press("Escape");
    reader.press("Escape");
    assert!(!open(&reader));
    assert_eq!(reader.state().theme, worn);
    reader.click(".chip.theme");
    assert_eq!(
        reader.harness.query_all(".menu.theme .swatch").len(),
        theme::BUILT_IN.len(),
    );
}

/// **The system switching light and dark leaves the draft on screen.** It
/// does not wear the other half of the pair over the editor, which would go
/// on showing a theme the page is no longer in.
#[test]
fn the_system_switching_leaves_the_draft_being_edited() {
    let mut reader = Reader::open_with(
        &Reader::book(),
        Options {
            appearance: Some(false),
            ..Options::default()
        },
    );
    editing(&mut reader);
    reader.type_text(" draft");
    let draft = reader.state().theme;

    reader.set_appearance(Some(true));
    assert_eq!(reader.state().theme, draft);
}

/// **A colour typed into the editor leaves every sentence wrapped at its own
/// width.** It restyles the whole window, and a sentence measured at a
/// narrower width on the way must not be painted in those lines, over a box
/// the height of its real ones, or each note runs into the setting below it.
#[test]
fn editing_a_colour_keeps_the_notes_in_their_boxes() {
    let mut reader = book();
    editing(&mut reader);
    reader.click_nth(".color-hex", 3);
    reader.press_chord("mod+a");
    reader.type_text("#aa3355");
    reader.press("Escape");
    reader.settle();

    let doc = reader.harness.base();
    let notes = reader.harness.query_all(".field-note");
    assert!(!notes.is_empty());
    for node in notes {
        let lines = doc
            .get_node(node)
            .and_then(|node| node.element_data())
            .and_then(|data| data.inline_layout_data.as_ref())
            .map(|text| text.layout.height())
            .expect("a note is text");
        let rect = reader.harness.layout_rect_of(node);
        assert!(
            (lines - rect.height).abs() < 1.0,
            "a note's lines are {lines}px tall in a box of {}px",
            rect.height
        );
    }
}

/// **A selection colour emptied follows the accent again**, and a new theme
/// starts out following it rather than copying the worn theme's own.
#[test]
fn an_emptied_selection_colour_follows_the_accent() {
    let mut reader = book();
    editing(&mut reader);
    // Text, background, around the page, bars, accent, then the two
    // selection colours. There is no links field, because Moonowl Light does
    // not recolour.
    let (accent, area) = (4, 5);
    let swatch = |reader: &Reader| reader.attribute_all(".color-swatch", "style")[area].clone();

    reader.click_nth(".color-hex", area);
    reader.press_chord("mod+a");
    reader.type_text("#00ff00");
    reader.press_chord("mod+a");
    reader.press("Backspace");
    assert!(
        reader.harness.query(".color-hint").is_none(),
        "an empty field is not an unreadable one",
    );
    reader.press("Escape");
    assert!(reader.harness.query(".color-hint").is_none());

    let before = swatch(&reader);
    reader.click_nth(".color-hex", accent);
    reader.press_chord("mod+a");
    reader.type_text("#ff0000");
    assert_ne!(
        swatch(&reader),
        before,
        "the selection moved with the accent"
    );
}

/// **A name on two lines does not lift its card's picture** out of the row.
#[test]
fn the_theme_cards_line_up() {
    let mut reader = book();
    reader.press_chord("mod+,");
    reader.click_nth(".nav-item", 1);
    let tops: Vec<f32> = reader
        .harness
        .query_all(".theme-swatch")
        .iter()
        .map(|node| reader.harness.layout_rect_of(*node).y)
        .collect();
    let row = &tops[..4];
    assert!(row.iter().all(|top| *top == row[0]), "{tops:?}");
}

/// **Opening Settings leaves the theme alone.** A theme of the reader's own,
/// worn and then left for another, does not come back at the next ⌘,.
#[test]
fn opening_settings_keeps_the_theme_chosen_last() {
    let dir = std::env::temp_dir().join(format!("moonowl-prefs-own-{}", std::process::id()));
    let themes = dir.join("themes");
    std::fs::create_dir_all(&themes).expect("a themes directory");
    std::fs::write(
        themes.join("purple.toml"),
        "name = \"Purple\"\ntext = \"#7d34b5\"\nbackground = \"#ca81cb\"\naccent = \"#a549b1\"\nrecolor = true\n",
    )
    .expect("write");
    let mut reader = Reader::open_with(
        &Reader::book(),
        Options {
            config: dir.clone(),
            ..Options::default()
        },
    );
    reader.click(".chip.theme");
    let rows = reader.text_all(".menu.theme .menu-item");
    let own = rows
        .iter()
        .position(|row| row.contains("Purple"))
        .expect("listed");
    reader.click_nth(".menu.theme .menu-item", own);
    assert_eq!(reader.state().theme, "Purple");
    if reader.harness.query(".menu.theme").is_none() {
        reader.click(".chip.theme");
    }
    let rows = reader.text_all(".menu.theme .menu-item");
    let other = rows
        .iter()
        .position(|row| row.contains("Professional"))
        .expect("listed");
    reader.click_nth(".menu.theme .menu-item", other);
    let chosen = reader.state().theme;
    assert_ne!(chosen, "Purple");
    reader.press_chord("mod+,");
    assert_eq!(reader.state().theme, chosen);
    let _ = std::fs::remove_dir_all(&dir);
}

/// **Highlight colours are in Settings too.** Appearance names the palette in
/// use and opens the window over Settings — on top, where a press chooses a
/// palette rather than landing on the page behind — and Escape takes the
/// window down before Settings.
#[test]
fn appearance_opens_the_highlight_colours() {
    let mut reader = book();
    appearance(&mut reader);
    assert_eq!(reader.text_all(".palette-current .palette-name"), ["Soft"]);
    let at = reader
        .text_all(".pane-actions .chip.action")
        .iter()
        .position(|label| label == "Edit highlight colours…")
        .expect("a way to the window");
    reader.click_nth(".pane-actions .chip.action", at);
    assert!(reader.harness.query(".colours-window").is_some());
    reader.click_nth(".palette-choice", 1);
    assert_eq!(reader.text_all(".palette-current .palette-name"), ["Vivid"]);
    reader.press("Escape");
    assert!(reader.harness.query(".colours-window").is_none());
    assert!(open(&reader), "and Settings is still up");
}

/// How many of `what` the reader can see: the search hides what does not match
/// with the stylesheet, so a count of nodes is not a count of what is shown.
fn seen(reader: &Reader, what: &str) -> usize {
    reader
        .harness
        .query_all(what)
        .into_iter()
        .filter(|id| reader.harness.layout_rect_of(*id).height > 0.0)
        .count()
}

#[test]
fn the_search_shows_what_matches_on_every_page() {
    let mut reader = book();
    reader.press_chord("mod+,");
    assert_eq!(page(&reader), "Reading");
    let fields = seen(&reader, ".field");
    let rows = {
        reader.click_nth(".nav-item", 3);
        seen(&reader, ".key-what")
    };
    reader.click_nth(".nav-item", 0);

    // Each word has to appear in the label or the sentence under it, in any
    // case. The sidebar is on the Window and Keyboard pages, and both are
    // searched from Reading.
    reader.click(".window-search");
    reader.type_text("SIDEBAR show");
    let shown = seen(&reader, ".key-what");
    assert!(shown >= 1 && shown < rows, "{shown} of {rows} shortcuts");
    assert!(seen(&reader, ".field") >= 1, "the sidebar settings");
    let pages = reader
        .harness
        .query_all(".searching:not([data-hide])")
        .len();
    assert!((2..5).contains(&pages), "{pages} pages with matches");

    // The open page's matches come first, and choosing another page in the
    // list puts its matches first instead.
    let first = |reader: &Reader| {
        reader
            .harness
            .text_content(".searching:not([data-hide]) .pane-title")
    };
    assert_eq!(first(&reader), "Window", "Reading has no matches");
    reader.click_nth(".nav-item", 3);
    assert_eq!(first(&reader), "Keyboard");

    // A window opened again starts with an empty field.
    reader.click(".window-close");
    assert!(!open(&reader));
    reader.press_chord("mod+,");
    reader.click_nth(".nav-item", 0);
    assert_eq!(seen(&reader, ".field"), fields);
}

#[test]
fn the_search_says_when_nothing_matches_and_escape_empties_it() {
    let mut reader = book();
    reader.press_chord("mod+,");
    let said = |reader: &Reader| seen(reader, ".no-match") > 0;
    // ⌘F over Settings puts the keyboard in its search field.
    reader.press_chord("mod+f");
    assert!(
        reader.harness.query(".find-bar").is_none(),
        "the document's find bar stays down"
    );
    reader.type_text("sidebar");
    assert!(!said(&reader), "the Window page is about the sidebar");

    // When nothing matches, the line saying so is at the top of the pane.
    reader.type_text("qqxz");
    assert!(said(&reader));
    assert!(reader
        .harness
        .query(".searching:not([data-hide])")
        .is_none());
    let pane = reader.harness.layout_rect(".window-pane");
    let note = reader.harness.layout_rect(".no-match");
    assert!(note.y - pane.y < 40.0, "{pane:?} {note:?}");

    // The first Escape empties the field and the second leaves it, so the
    // window is still up.
    reader.press("Escape");
    assert!(reader.harness.query(".no-match").is_none());
    reader.press("Escape");
    assert!(open(&reader));

    // The third closes the window. Opened again, it does not put the
    // keyboard in the field, so one Escape closes it.
    reader.press("Escape");
    assert!(!open(&reader));
    reader.press_chord("mod+,");
    reader.press("Escape");
    assert!(!open(&reader));
}

#[test]
fn the_search_leaves_the_theme_editor_whole() {
    let mut reader = book();
    editing(&mut reader);
    let fields = reader.harness.query_all(".field").len();
    reader.press_chord("mod+f");
    reader.type_text("sidebar");
    assert_eq!(reader.harness.query_all(".field").len(), fields);
    assert!(reader.harness.query(".no-match").is_none());
    let actions = reader
        .harness
        .query(".pane-actions")
        .expect("Save and Cancel");
    assert!(reader.harness.layout_rect_of(actions).height > 0.0);
}

#[test]
fn a_narrower_search_starts_at_the_top_of_the_pane() {
    let mut reader = book();
    reader.press_chord("mod+,");
    reader.click(".window-search");
    reader.type_text("go");
    reader.wheel_over(".window-pane", 2000.0);
    let offset = |reader: &Reader| {
        let pane = reader.harness.node(".window-pane");
        reader
            .harness
            .base()
            .get_node(pane)
            .unwrap()
            .scroll_offset()
            .y
    };
    assert!(
        offset(&reader) > 0.0,
        "the matches for one word fill the pane"
    );

    // Fewer matches would otherwise sit above the top of the box, and the
    // reader would see an empty pane.
    reader.type_text(" back");
    assert_eq!(offset(&reader), 0.0);
}

#[test]
fn the_first_letter_of_a_search_shows_its_matches_in_the_first_frame() {
    let mut reader = book();
    reader.press_chord("mod+,");
    reader.click(".window-search");
    // One event and one pump, which is one frame in the window, and then
    // what the shell does before it paints.
    reader.harness.type_text("g");
    {
        let mut doc = reader.harness.doc.inner_mut();
        moonowl::prefs::hide_empty(&mut doc);
        doc.resolve(0.0);
    }
    let shown = |reader: &Reader| {
        reader
            .harness
            .query_all(".searching")
            .into_iter()
            .filter(|id| reader.harness.layout_rect_of(*id).height > 0.0)
            .count()
    };
    let first = (shown(&reader), seen(&reader, ".no-match"));
    reader.settle();
    assert_eq!(first, (shown(&reader), 0));
}

/// **A window that goes saves the theme being edited**, as closing Settings
/// does: ⌘W, ⌘Q and the window's close button never reach Settings.
#[test]
fn a_window_closed_over_the_editor_saves_the_draft() {
    let config = std::env::temp_dir().join(format!("moonowl-prefs-gone-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&config);
    let mut reader = Reader::open_with(
        &Reader::book(),
        Options {
            config: config.clone(),
            ..Options::default()
        },
    );
    editing(&mut reader);
    reader.click(".text-field");
    reader.type_text("Left open");
    drop(reader);
    moonowl::store::flush();
    let saved = std::fs::read_dir(config.join("themes"))
        .expect("the themes directory")
        .filter_map(|entry| std::fs::read_to_string(entry.ok()?.path()).ok())
        .any(|text| text.contains("name = \"Left open\""));
    assert!(saved, "the draft is a theme file");
    let _ = std::fs::remove_dir_all(&config);
}

/// **A theme renamed takes its setting with it, even when the window goes
/// while the save is under way.** No window is left to hear the save land,
/// and saving the draft a second time is refused, since the theme already
/// has that name.
#[test]
fn a_window_closed_during_a_rename_keeps_the_theme_worn() {
    let config = std::env::temp_dir().join(format!("moonowl-prefs-renamed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&config);
    let mut reader = Reader::open_with(
        &Reader::book(),
        Options {
            config: config.clone(),
            ..Options::default()
        },
    );
    editing(&mut reader);
    reader.click(".text-field");
    reader.press_chord("mod+a");
    reader.type_text("First");
    reader.click_nth(".pane-actions button", 1);
    assert_eq!(reader.state().notice, "Saved First.");

    reader.wheel_over(".window-pane", 600.0);
    reader.click_nth(".pane-actions button", 1);
    reader.click(".text-field");
    reader.press_chord("mod+a");
    reader.type_text("Second");
    reader.press("Escape");
    reader.hold_writes();
    reader.press("Escape");
    drop(reader);
    moonowl::store::flush();
    let settings = std::fs::read_to_string(config.join("settings.toml")).unwrap_or_default();
    assert!(settings.contains("theme = \"second\""), "{settings}");
    let _ = std::fs::remove_dir_all(&config);
}

/// While a theme leaves the document as printed, the Text and Background
/// fields say that they do not change the page.
#[test]
fn the_editor_says_when_text_and_background_leave_the_page_alone() {
    let temp = std::fs::canonicalize(std::env::temp_dir()).expect("a temp directory");
    let dir = temp.join(format!("moonowl-prefs-{}-printed", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("themes")).expect("a themes directory");
    std::fs::write(
        dir.join("themes/fake-horse.toml"),
        "name = \"Fake Horse\"\ntext = \"#222222\"\nbackground = \"#eeeeee\"\n",
    )
    .expect("a theme");
    let mut reader = Reader::open_with(
        &Reader::book(),
        Options {
            config: dir,
            settings: vec![("theme".into(), serde_json::json!("fake-horse"))],
            ..Options::default()
        },
    );
    appearance(&mut reader);
    reader.wheel_over(".window-pane", 600.0);
    reader.click_nth(".pane-actions button", 1);
    let printed = |reader: &Reader| {
        reader
            .text_all(".field-note")
            .iter()
            .filter(|note| note.contains("printed in"))
            .count()
    };
    assert_eq!(printed(&reader), 0, "a recoloured theme says nothing");

    let last = reader
        .attribute_all("[role='switch']", "aria-checked")
        .len()
        - 1;
    reader.click_nth("[role='switch']", last);
    assert_eq!(
        printed(&reader),
        2,
        "one note under Text, one under Background"
    );
}

/// Choosing the fixed zoom in Settings brings back the reader's own zoom. It
/// does not reset the zoom to 100%, and it does not write the zoom.
#[test]
fn choosing_the_fixed_zoom_in_settings_keeps_the_readers_zoom() {
    let mut reader = Reader::open_with(
        &Reader::book(),
        Options {
            settings: vec![
                ("fit_mode".into(), "width".into()),
                ("zoom".into(), 1.5.into()),
            ],
            ..Options::default()
        },
    );
    assert_eq!(reader.state().zoom, "Fit width");
    reader.press_chord("mod+,");
    // Page progression has two choices and pages side by side three, so the
    // zoom's Fit width, Fit page and Fixed come after them.
    reader.click_nth(".segmented .segment", 7);
    assert_eq!(reader.state().zoom, "150%");
    reader.flush();
    let settings = moonowl::settings::load(&reader.config);
    assert_eq!(settings.get("fit_mode"), Some(&serde_json::json!("actual")));
    assert_eq!(settings.get("zoom"), Some(&serde_json::json!(1.5)));
}

/// A colour a theme file names but Moonowl cannot read is shown as it is
/// written. A save the window's closing cannot make keeps the window up with
/// the reason, and closing it again discards the changes.
#[test]
fn an_unreadable_colour_is_shown_and_a_refused_save_does_not_keep_the_window() {
    let temp = std::fs::canonicalize(std::env::temp_dir()).expect("a temp directory");
    let dir = temp.join(format!("moonowl-prefs-{}-steelblue", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("themes")).expect("a themes directory");
    let file = "name = \"Fake Horse\"\ntext = \"#222222\"\nbackground = \"#eeeeee\"\naccent = \"steelblue\"\n";
    std::fs::write(dir.join("themes/fake-horse.toml"), file).expect("a theme");
    let mut reader = Reader::open_with(
        &Reader::book(),
        Options {
            config: dir.clone(),
            settings: vec![("theme".into(), serde_json::json!("fake-horse"))],
            ..Options::default()
        },
    );
    assert_eq!(
        reader.state().notice,
        "The accent colour of the theme Fake Horse cannot be read. Write colours like #1a2b3c."
    );
    appearance(&mut reader);
    reader.wheel_over(".window-pane", 600.0);
    reader.click_nth(".pane-actions button", 1);
    assert!(
        reader.fields(".color-hex.unreadable") == ["steelblue"],
        "{:?}",
        reader.fields(".color-hex")
    );

    reader.click(".text-field");
    reader.type_text(" Two");
    reader.press("Escape");
    reader.press("Escape");
    assert!(open(&reader), "the refused save keeps the window up once");
    assert!(
        reader.state().notice.contains("accent"),
        "{}",
        reader.state().notice
    );
    reader.press("Escape");
    assert!(!open(&reader), "and closing it again discards the changes");
    assert_eq!(
        std::fs::read_to_string(dir.join("themes/fake-horse.toml")).unwrap(),
        file
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The sidebar's width changes when the typed number is finished, not at
/// every keystroke: typing 300 does not first set it to 3 and then to 30.
#[test]
fn the_sidebar_width_waits_for_the_whole_number() {
    let mut reader = book();
    reader.press_chord("mod+b");
    let before = reader.state().sidebar_width;
    reader.press_chord("mod+,");
    reader.click_nth(".nav-item", 2);
    assert_eq!(page(&reader), "Window");
    // Interface size, then the sidebar's width.
    reader.click_nth(".step-field", 1);
    reader.type_text("30");
    assert_eq!(reader.state().sidebar_width, before, "not while typing");
    reader.type_text("0");
    reader.press("Enter");
    // Border-box, so one pixel over the setting for the border itself.
    let after = reader.state().sidebar_width;
    assert!((after - 300.0).abs() < 2.0, "{after}");
}

/// The note about jumps from an editor names the app by its whole path,
/// since `Moonowl` alone also finds the command-line tool on macOS and
/// Windows. However long the path is, the note stays inside the window.
#[test]
fn the_editor_note_names_the_app_by_its_path() {
    let mut reader = book();
    reader.press_chord("mod+,");
    let notes = reader.harness.query_all(".field-note");
    let said = reader.text_all(".field-note");
    let at = (said
        .iter()
        .position(|note| note.contains("--synctex-forward")))
    .expect("the note");
    let program = std::env::current_exe().unwrap().display().to_string();
    assert!(said[at].contains(&program), "{}", said[at]);
    let note = reader.harness.layout_rect_of(notes[at]);
    let pane = reader.harness.layout_rect(".window-pane");
    assert!(note.x + note.width <= pane.x + pane.width, "{note:?}");
}

/// **The search in Settings shows what it is.** An empty field alone says
/// nothing, since Blitz draws no placeholder.
#[test]
fn the_search_in_settings_has_a_symbol() {
    let mut reader = book();
    reader.press_chord("mod+,");
    assert!(reader.harness.query(".window-find svg").is_some());
    assert!(reader
        .harness
        .query(".window-find .window-search")
        .is_some());
}
