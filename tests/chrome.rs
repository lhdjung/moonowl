//! What the window looks like when it is not being asked anything: where the
//! page sits in it, what colour it is before it has been drawn, and what
//! colour the toolbar's own labels are.
//!
//! Each is the sort of thing a test suite that asks "does it work" will never
//! raise: a correct answer badly placed, badly coloured, unreachable, or
//! computed against a window that has stopped being the window.

use blitz_dom::Document as _;
use moonowl::fixture;
use moonowl::harness::{Options, Reader};
use moonowl::keymap::Action;
use moonowl::theme;

fn book() -> Reader {
    Reader::open(&Reader::book())
}

/// A shipped theme, by the id it is named by rather than by where it happens
/// to sit in the list.
fn shipped(id: &str) -> usize {
    theme::BUILT_IN
        .iter()
        .position(|(name, _)| *name == id)
        .unwrap_or_else(|| panic!("{id} ships"))
}

/// A reader wearing one, with the fixture open.
fn wearing(id: &str) -> Reader {
    Reader::open_with(
        &Reader::book(),
        Options {
            theme: Some(shipped(id)),
            ..Options::default()
        },
    )
}

/// How much surround there is either side of the page — the two numbers that
/// have to agree for a page to be centred.
fn margins(reader: &Reader) -> (f32, f32) {
    let page = reader.harness.layout_rect(".page");
    let viewer = reader.harness.layout_rect(".viewer");
    (
        page.x - viewer.x,
        (viewer.x + viewer.width) - (page.x + page.width),
    )
}

#[test]
fn a_page_narrower_than_the_window_stands_in_the_middle_of_it() {
    let mut reader = book();
    reader.press_action(Action::FitPage);
    let (left, right) = margins(&reader);
    assert!(left > 10.0, "there is surround either side of it: {left}");
    assert!((left - right).abs() <= 1.0, "{left} against {right}");
}

#[test]
fn a_page_wider_than_the_window_is_centred_and_can_be_reached() {
    let mut reader = book();
    reader.press_action(Action::ActualSize);
    // Five steps of the zoom ladder, `ZOOMS`: 110, 125, 150, 175, 200.
    for _ in 0..5 {
        reader.press_chord("mod+=");
    }
    assert_eq!(reader.state().zoom, "200%");

    // Wider than the window, and hanging out of it by the same amount at
    // both ends, not out of the right alone, pinned twenty pixels from the
    // left with the rest of it off the screen and no way to scroll there.
    let (left, right) = margins(&reader);
    assert!(left < -40.0, "the page is wider than the window: {left}");
    assert!((left - right).abs() <= 1.0, "{left} against {right}");

    // And the far edge can be brought into view.
    reader.wheel_across(200.0);
    let (panned_left, panned_right) = margins(&reader);
    assert!(panned_left < left - 100.0, "{left} -> {panned_left}");
    assert!(panned_right > right + 100.0, "{right} -> {panned_right}");

    // And by key: Shift with the arrows moves across, where the arrows alone
    // turn pages.
    reader.press_chord("shift+left");
    reader.press_chord("shift+left");
    let (keyed_left, _) = margins(&reader);
    assert!(keyed_left > panned_left, "{panned_left} -> {keyed_left}");

    // Zooming back out to something that fits puts it back in the middle
    // rather than leaving it where the pan left it.
    reader.press_action(Action::FitPage);
    let (left, right) = margins(&reader);
    assert!((left - right).abs() <= 1.0, "{left} against {right}");
}

#[test]
fn a_window_that_changes_size_lays_the_document_out_again() {
    // Blitz answers `SurfaceResized` by moving its own viewport and asking
    // for a redraw, and tells nobody. Unless the reader is told as well, the
    // chrome follows the window and `Viewer::layout` keeps the viewport it was
    // handed when the window was mounted: a window opened at 1100 and dragged
    // to 1600 would lay its pages out for 1100 inside a `.viewer` that is now
    // 1600. The page would be centred in a `.pages` box narrower than the
    // window, against the left of the screen, and Fit width would fit a width
    // the window no longer has.
    //
    // See `Shell::on_resized` and `Event::WindowResized` in `app/listen.rs`, which
    // are the two halves of the wire this drives.
    let mut reader = book();
    reader.press_chord("mod+0");
    let (left, right) = margins(&reader);
    assert!((left - right).abs() <= 1.0, "{left} against {right}");

    reader.resize(1600, 1000);
    let viewer = reader.harness.layout_rect(".viewer");
    assert!(
        viewer.width > 1500.0,
        "the window is wider: {}",
        viewer.width
    );
    let page = reader.harness.layout_rect(".page");
    assert!(
        (page.width - viewer.width).abs() <= 1.0,
        "fit width fits the width it has now: page {} in {}",
        page.width,
        viewer.width,
    );

    // And a mode with something to centre is centred in the window it has.
    reader.press_action(Action::FitPage);
    let (left, right) = margins(&reader);
    assert!(left > 10.0, "there is surround either side of it: {left}");
    assert!((left - right).abs() <= 1.0, "{left} against {right}");
}

#[test]
fn the_document_is_centred_beside_an_open_panel() {
    // One pixel, and the resize above in miniature: the panel's hairline is a
    // border, and a content box would put it outside the width the panel is
    // given, so the document would be laid out for a viewport a pixel wider
    // than the box it is drawn into. Every page would come out flush against
    // the panel with its far edge a pixel over the window.
    let mut reader = book();
    reader.press_chord("mod+b");
    reader.press_action(Action::FitPage);
    let (left, right) = margins(&reader);
    assert!((left - right).abs() <= 1.0, "{left} against {right}");

    let panel = reader.harness.layout_rect(".sidebar");
    let viewer = reader.harness.layout_rect(".viewer");
    assert!(
        (panel.x + panel.width - viewer.x).abs() <= 0.5,
        "the panel ends where the document starts: {} against {}",
        panel.x + panel.width,
        viewer.x,
    );
}

#[test]
fn a_menu_comes_down_under_the_button_that_opened_it() {
    // Each menu is in an anchor of its own, not in one layer pinned to the
    // ends of the bar; see `.anchor` in `styles.rs`.
    let mut reader = book();
    reader.click(".chip.fit");
    let menu = reader.harness.layout_rect(".menu.view");
    let chip = reader.harness.layout_rect(".chip.fit");
    // By its right edge, since at 1100 there is no room for it to the right.
    let (ends, chip_ends) = (menu.x + menu.width, chip.x + chip.width);
    assert!(
        (ends - chip_ends).abs() <= 1.0,
        "the View menu is under its own button: {ends} against {chip_ends}",
    );
    assert!(menu.y > chip.y, "and below it");

    // 1280 rather than the harness's 1100, for the reason `tests/menus.rs`
    // gives: this menu hangs off the document's name, and at 1100 there is no
    // bar left to give the name — it is squeezed to its floor and, where
    // `ui-sans-serif` is wider than SF Pro, out of its own group, which is
    // where Blitz stops hit-testing it.
    let mut reader = Reader::open_with(
        &Reader::book(),
        Options {
            width: 1280,
            ..Options::default()
        },
    );
    reader.click(".chip.title");
    // Said this way round rather than letting `layout_rect` panic on a missing
    // selector: a menu that did not open is a click that landed somewhere else,
    // and where everything was is the whole of what tells you why — a runner
    // whose `ui-sans-serif` is wider lays the bar out differently.
    assert!(
        reader.box_of(".menu.document").is_some(),
        "the document menu did not open: title {:?}, middle {:?}, left {:?}, right {:?}",
        reader.box_of(".chip.title"),
        reader.box_of(".bar-center"),
        reader.box_of(".bar-left"),
        reader.box_of(".bar-right"),
    );
    let menu = reader.harness.layout_rect(".menu.document");
    let chip = reader.harness.layout_rect(".chip.title");
    assert!(
        (menu.x - chip.x).abs() <= 1.0,
        "{} against {}",
        menu.x,
        chip.x
    );

    // The theme menu is the one aligned by its right edge, because it is wider
    // than its button and near the end of the bar.
    let mut reader = book();
    reader.click(".chip.theme");
    let menu = reader.harness.layout_rect(".menu.theme");
    let chip = reader.harness.layout_rect(".chip.theme");
    let (menu_end, chip_end) = (menu.x + menu.width, chip.x + chip.width);
    assert!(
        (menu_end - chip_end).abs() <= 1.0,
        "the Theme menu ends where its button does: {menu_end} against {chip_end}",
    );
}

#[test]
fn an_undrawn_page_is_the_theme_s_paper_and_not_white() {
    // Moonowl Dark: a recolouring theme, so a page under it is drawn on the
    // theme's own paper and a page that has not been drawn yet must be too.
    // A white rectangle on a dark theme is the flash a reader sees on every
    // zoom step and every jump — a re-keyed page is a new node with no
    // texture, and until pdfium answers, this is what is on screen.
    let reader = wearing("moonowl-dark");
    let style = reader.harness.attr(".root", "style").unwrap_or_default();
    let paper = paper_of(&style);
    let page = value_of(&style, "--page");
    assert_eq!(page, paper, "the page is the theme's paper: {style}");
    assert_ne!(page, "#ffffff");
}

#[test]
fn a_page_no_theme_is_recolouring_is_white() {
    // Moonowl Light does not recolour, so the paper on screen is the paper the
    // printer used, whatever the chrome around it is.
    let reader = wearing(theme::DEFAULT_LIGHT);
    let style = reader.harness.attr(".root", "style").unwrap_or_default();
    assert_eq!(value_of(&style, "--page"), "#ffffff");
}

#[test]
fn the_toolbar_wears_the_theme_rather_than_a_grey() {
    // Mark, Trim, the zoom and the two steppers are all `--muted`. Mixed
    // halfway between the paper and the ink, it would be a mid-grey whatever
    // the two ends are, so all fourteen themes would put very nearly the same
    // colour in the bar. What is asserted is the distance from the theme's
    // own ink: near it, and much nearer than the halfway shade would be.
    for id in [
        "moonowl-light",
        "moonowl-dark",
        "bay-brown",
        "sepia",
        "nord",
    ] {
        let reader = wearing(id);
        let style = reader.harness.attr(".root", "style").unwrap_or_default();
        let ink = rgb(&value_of(&style, "--text"));
        let paper = rgb(&value_of(&style, "--paper"));
        let muted = rgb(&value_of(&style, "--muted"));
        let span = distance(ink, paper);
        let off = distance(ink, muted);
        assert!(
            off < span * 0.35,
            "{id}: the bar is the theme's ink and not a grey — {off} of {span}",
        );
    }
}

#[test]
fn the_toolbar_carries_the_app_s_icons_in_the_theme_s_shades() {
    // Every button in the bar has an icon. The colour is asserted because it
    // is the part that has no cascade behind it: an inline `<svg>` reaches usvg as its own document — see `Icon` — so a
    // `currentColor` icon comes out black on every theme, which on Moonowl Dark
    // is invisible.
    let mut reader = wearing("moonowl-dark");
    let style = reader.harness.attr(".root", "style").unwrap_or_default();
    let muted = value_of(&style, "--muted");
    let accent = value_of(&style, "--accent");

    assert_eq!(
        reader
            .harness
            .attr(".chip.contents .icon", "stroke")
            .as_deref(),
        Some(muted.as_str()),
        "an idle chip's icon is the quiet shade",
    );

    // And a chip whose thing is in force takes the accent, icon and all.
    // Contents is such a chip: an icon, a word, and an on state.
    reader.press_chord("mod+b");
    assert_eq!(
        reader
            .harness
            .attr(".chip.contents .icon", "stroke")
            .as_deref(),
        Some(accent.as_str()),
    );

    // The panel's tabs too, which are the other place a label stands alone,
    // and the one showing has its icon in the colour of its word.
    assert!(
        reader.harness.query(".tab .icon").is_some(),
        "the tabs carry them"
    );
    assert_eq!(
        reader.harness.attr(".tab.on .icon", "stroke").as_deref(),
        Some(value_of(&style, "--accent-ink").as_str()),
        "the tab showing",
    );

    // The document's name, while its menu is down.
    reader.click(".chip.title");
    assert_eq!(
        reader
            .harness
            .attr(".chip.title .title-icon", "stroke")
            .as_deref(),
        Some(accent.as_str()),
        "the document's icon while its menu is down",
    );
}

/* ----------------------------------------------------------- reading it */

fn value_of(style: &str, name: &str) -> String {
    style
        .split(';')
        .find_map(|piece| {
            let (key, value) = piece.split_once(':')?;
            (key.trim() == name).then(|| value.trim().to_string())
        })
        .unwrap_or_else(|| panic!("no {name} in {style}"))
}

fn paper_of(style: &str) -> String {
    value_of(style, "--paper")
}

fn rgb(hex: &str) -> [f64; 3] {
    let hex = hex.trim_start_matches('#');
    [0, 2, 4].map(|at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap() as f64)
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/* ------------------------------------------------------- the page field */

/// Whether the field is up rather than the readout it replaces.
fn typing(reader: &Reader) -> bool {
    reader.harness.query(".page-field").is_some()
}

#[test]
fn the_page_field_opens_holding_the_page_it_is_on() {
    let mut reader = book();
    reader.press("p");
    reader.type_text("37");
    reader.press("Enter");
    assert_eq!(reader.state().page, 37);

    // **And it opens holding it**, rather than empty, and selected, so the
    // first thing typed replaces all of it.
    reader.press("p");
    assert!(typing(&reader));
    assert_eq!(reader.state().label, "37");

    reader.press("9");
    assert_eq!(reader.state().label, "9");
    // And the second digit lands *after* the first. Writing the character in
    // through the value attribute would replace the editor's string and leave
    // the caret at the front, so "50" would be typed as "05" — which parses
    // to page 5 and passes every test written in one digit.
    reader.press("2");
    assert_eq!(reader.state().label, "92");
    reader.press("Enter");
    assert_eq!(reader.state().page, 92);
}

/// **A caret moved is a caret placed**: an arrow key ends the selection, and
/// what is typed next goes where the caret is.
#[test]
fn an_arrow_in_the_page_field_ends_the_select_all() {
    let mut reader = book();
    reader.press("p");
    reader.type_text("37");
    reader.press("Enter");
    reader.press("p");
    assert_eq!(reader.state().label, "37");
    reader.press("End");
    reader.press("5");
    assert_eq!(reader.state().label, "375");
}

/// The selection is a real one, in the theme's selection colours — not the
/// whole box tinted in another colour.
#[test]
fn the_page_field_shows_that_all_of_it_is_selected() {
    let mut reader = book();
    let parsed: theme::Theme =
        toml::from_str(theme::BUILT_IN[shipped(theme::DEFAULT_LIGHT)].1).unwrap();
    let area = moonowl::palette::resolve(&parsed, true).selection_area;
    reader.press("p");
    let field = reader.harness.layout_rect(".page-field");
    let rect = (
        field.x as u32,
        field.y as u32,
        (field.x + field.width) as u32,
        (field.y + field.height) as u32,
    );
    let selected = 1.0 - reader.screenshot().unlike(area, rect);
    assert!(selected > 0.05, "opened selected: {selected:.3}");

    reader.press("9");
    let typed = 1.0 - reader.screenshot().unlike(area, rect);
    assert!(typed < selected, "typed into: {selected:.3} → {typed:.3}");
}

#[test]
fn the_page_box_is_the_app_s_width_until_the_number_outgrows_it() {
    // Blitz gives parley no alignment for a text input's own text and calls
    // `set_width(None)`, so `text-align: center` on one does nothing at all,
    // and a box wide enough for four digits would leave the page number
    // pinned against its left wall. A box that fits is most of the answer, and the
    // padding under it is the rest — see the test below. See the comment on
    // `.pill` in `app.rs`.
    //
    // **The floor is 44px**, not the smallest box a digit will sit in: a
    // floor of twenty-eight would make page 1 of any document a slot half the
    // size of the count beside it. So one, two and three digits are all 44px
    // wide, and only the fourth grows.
    let mut reader = book();
    let one = reader.harness.layout_rect(".page-now").width;
    assert!((one - 44.0).abs() <= 1.0, "page 1 is the app's box: {one}");
    reader.press("p");
    reader.type_text("250");
    let three = reader.harness.layout_rect(".page-field").width;
    assert!(
        (three - one).abs() <= 1.0,
        "and so is page 250: {three} against {one}"
    );
    reader.press("Escape");

    // Four does not fit in it, and grows rather than being cut off.
    reader.press("p");
    reader.type_text("1250");
    let four = reader.harness.layout_rect(".page-field").width;
    assert!(
        four > one + 4.0,
        "four digits is wider: {four} against {one}"
    );
    reader.press("Escape");
    reader.press("p");
    reader.type_text("250");
    let three = reader.harness.layout_rect(".page-field").width;

    // And the readout the field replaces is the same width, so opening it
    // moves nothing else in the bar.
    reader.press("Enter");
    let now = reader.harness.layout_rect(".page-now").width;
    assert!((now - three).abs() <= 1.0, "{now} against {three}");
}

#[test]
fn a_chip_in_force_stands_on_the_accent_rather_than_wearing_it() {
    // Every theme in this app names a near-monochrome text colour, so a bar
    // written in a shade of it is grey whatever theme is on, and the accent
    // alone would arrive as one bright word among the grey with nothing under
    // it. The tint is what carries the
    // theme. `--accent-soft` is a fifth of the way from the paper to the
    // accent: plainly the accent, and still somewhere a word can be read.
    for id in ["moonowl-light", "bay-brown", "dracula"] {
        let reader = wearing(id);
        let style = reader.harness.attr(".root", "style").unwrap_or_default();
        // Measured against the *surface*, which is what the accent is mixed
        // with. The paper is a different colour on a light theme (the surface
        // is pulled more than halfway to white) and a very different one on a
        // dark.
        let surface = rgb(&value_of(&style, "--surface"));
        let accent = rgb(&value_of(&style, "--accent"));
        let soft = rgb(&value_of(&style, "--accent-soft"));
        let span = distance(surface, accent);
        assert!(
            distance(surface, soft) > span * 0.05 && distance(accent, soft) > span * 0.5,
            "{id}: a tint of the accent, not the accent — {soft:?}",
        );
    }
}

#[test]
fn backspace_on_a_field_nobody_has_typed_into_empties_it() {
    let mut reader = book();
    reader.press("p");
    assert_eq!(reader.state().label, "1");
    reader.press("Backspace");
    assert_eq!(reader.state().label, "");
}

#[test]
fn enter_on_a_field_nobody_has_typed_into_is_never_mind() {
    let mut reader = book();
    reader.press("p");
    reader.type_text("40");
    reader.press("Enter");
    assert_eq!(reader.state().page, 40);

    // Opening the field and pressing Enter goes nowhere — and, in
    // particular, does not put an entry in the history for a jump that never
    // happened, which stepping back proves.
    reader.press("p");
    reader.press("Enter");
    assert!(!typing(&reader));
    assert_eq!(reader.state().page, 40);
    reader.press_chord("mod+[");
    assert_eq!(reader.state().page, 1);
}

#[test]
fn a_press_anywhere_else_puts_the_page_field_away() {
    let mut reader = book();
    reader.press("p");
    reader.type_text("250");
    assert!(typing(&reader));

    // Clicking the document abandons it and puts the current page back.
    // Otherwise the field would hold the keyboard until Escape or Enter, and
    // a reader who had clicked away from it would be typing into a field
    // they were no longer looking at.
    let (x, y) = reader.point_on(1, (0.5, 0.5));
    reader.click_at(x, y);
    assert!(!typing(&reader));
    assert_eq!(reader.state().label, "1");
    assert_eq!(reader.state().page, 1);
}

/// And the page field, for the same reason: Backspace is a command rather
/// than a key on a Mac. See `a_query_can_be_corrected_as_well_as_typed` in
/// `tests/search.rs`, which is the same fault in the other field.
#[test]
fn a_typed_page_can_be_corrected() {
    let mut reader = Reader::open(&Reader::book());
    reader.press_chord("mod+alt+g");
    reader.type_text("123");
    assert_eq!(
        reader.harness.attr(".page-field", "value").as_deref(),
        Some("123"),
    );
    reader.press("Backspace");
    assert_eq!(
        reader.harness.attr(".page-field", "value").as_deref(),
        Some("12"),
        "a digit typed by mistake can be taken back",
    );
}

/* ------------------------------------------------- the way back to the bar */

/// **With the toolbar away, the top edge stands in for it.** Reaching for the
/// edge drops a handle in, and pressing it puts the bar back, so the way back
/// is not only the key the notice names, which is a sentence that has to be
/// read in four seconds and remembered.
#[test]
fn reaching_for_the_top_edge_gives_the_toolbar_back() {
    let mut reader = book();
    reader.press_action(Action::Toolbar);
    assert!(!reader.state().toolbar, "the toolbar is away");
    assert!(
        reader.harness.query(".toolbar-peek").is_none(),
        "and nothing is on screen until somebody reaches for it",
    );

    // Half way down the window is not reaching for anything.
    reader.point_to(400.0, 300.0);
    assert!(reader.harness.query(".toolbar-peek").is_none());

    reader.point_to(400.0, 3.0);
    assert!(
        reader.harness.query(".toolbar-peek").is_some(),
        "the handle is down",
    );

    reader.click(".toolbar-peek");
    assert!(reader.state().toolbar, "and the bar is back");
}

/// **The zoom is said once.** With the bar up its zoom chip shows the new
/// size, so the notice would only repeat it; with the bar away the notice is
/// all there is, in the top right corner where the chip would be.
#[test]
fn the_zoom_notice_speaks_only_with_the_bar_away() {
    let mut reader = book();
    let height = reader.window().1 as f32;

    reader.press_action(Action::ZoomIn);
    assert!(
        reader.box_of(".notice").is_none(),
        "the chip already says it"
    );

    reader.press_action(Action::Toolbar);
    reader.press_action(Action::ZoomIn);
    let (_, top, _, _) = reader.box_of(".notice").expect("the zoom said so");
    assert!(top < height / 2.0, "in the upper half of the window: {top}");
}

/// And a setting to be left alone by it, bar or no bar.
#[test]
fn the_zoom_notice_can_be_turned_off() {
    let mut reader = Reader::open_with(
        &Reader::book(),
        Options {
            settings: vec![("show_zoom_notice".into(), serde_json::json!(false))],
            ..Default::default()
        },
    );
    reader.press_action(Action::Toolbar);
    reader.press_action(Action::ZoomIn);
    let notice = reader.state().notice;
    assert!(!notice.ends_with('%'), "asked to stay quiet: {notice:?}");
}

/// **And the handle's own place is inside the reach.** The handle sits below
/// the strip macOS slides its title bar over, so with a band of only the top
/// eight pixels the pointer would have to be put where the handle is not in
/// order to see it — and moving to it would be moving out of the band that
/// offered it.
#[test]
fn the_handle_appears_where_the_handle_is() {
    let mut reader = book();
    reader.press_action(Action::Toolbar);
    reader.point_to(400.0, 3.0);
    let (_, top, _, height) = reader
        .box_of(".toolbar-peek")
        .expect("the handle is on screen");

    // Away, and then straight to where it was: the middle of the handle's own
    // box is where a reader who has seen it once puts the pointer.
    reader.point_to(400.0, 400.0);
    assert!(reader.harness.query(".toolbar-peek").is_none(), "and away");
    reader.point_to(400.0, top + height / 2.0);
    assert!(
        reader.harness.query(".toolbar-peek").is_some(),
        "pointing at the handle brings the handle down",
    );
}

/// It stays while it is being reached for — the hand has to travel to it —
/// and goes when the pointer is plainly somewhere else.
#[test]
fn the_handle_stays_until_the_pointer_is_well_away() {
    let mut reader = book();
    reader.press_action(Action::Toolbar);
    reader.point_to(400.0, 3.0);
    reader.point_to(400.0, 60.0);
    assert!(
        reader.harness.query(".toolbar-peek").is_some(),
        "still there while the pointer is on its way to it",
    );
    reader.point_to(400.0, 300.0);
    assert!(reader.harness.query(".toolbar-peek").is_none());
}

/// **A middle-click scroll steers; it does not reach.** Started near the top
/// and steered upwards, the pointer crosses the band that brings the handle
/// down, and a handle dropping in then is in the way of the gesture.
#[test]
fn the_handle_stays_away_during_a_middle_click_scroll() {
    let mut reader = book();
    reader.press_action(Action::Toolbar);
    reader.point_to(400.0, 100.0);
    assert!(
        reader.harness.query(".toolbar-peek").is_some(),
        "reached for"
    );

    reader.middle_click_at(400.0, 100.0);
    assert!(reader.box_of(".still-anchor").is_some(), "the gesture runs");
    assert!(
        reader.harness.query(".toolbar-peek").is_none(),
        "the press puts the handle away",
    );
    reader.point_to(400.0, 20.0);
    assert!(
        reader.harness.query(".toolbar-peek").is_none(),
        "and steering upwards does not bring it back",
    );
}

/// **And where you are, while you scroll without a bar to say so.**
/// The pill shows only with the toolbar away, because with it up the same
/// number is already on screen, and only if the reader wants it, since the
/// setting is off by default. See the two tests below this one.
#[test]
fn the_page_pill_says_where_you_are_when_the_toolbar_is_away() {
    let mut reader = Reader::open_with(
        &Reader::book(),
        Options {
            settings: vec![("show_page_pill".into(), serde_json::json!(true))],
            ..Options::default()
        },
    );
    reader.wheel(1_200.0);
    assert!(
        reader.harness.query(".page-pill").is_none(),
        "the toolbar is up and already says it",
    );

    reader.press_action(Action::Toolbar);
    reader.wheel(1_200.0);
    // Read off the pill rather than off `state().page`, which is the number in
    // the toolbar — and the toolbar is the thing that is not there.
    let said = reader.harness.text_content(".page-pill");
    let (page, rest) = said.split_once(" of ").unwrap_or_default();
    assert_eq!(rest, "400", "how many there are: {said:?}");
    assert!(
        page.parse::<usize>().is_ok_and(|page| page > 1),
        "and which one we have scrolled to: {said:?}",
    );
}

/// **A zoom moves the scroll and is not a scroll**: the pill answers the
/// reader scrolling, not the document being laid out again under them.
#[test]
fn the_pill_stays_down_through_a_zoom() {
    let mut reader = Reader::open_with(
        &Reader::book(),
        Options {
            settings: vec![("show_page_pill".into(), serde_json::json!(true))],
            ..Options::default()
        },
    );
    reader.press_action(Action::Toolbar);
    reader.wheel(5_000.0);
    // Past the pill's second, so what is on screen is the zoom's doing.
    reader.later(3.0);
    reader.press_action(Action::ZoomIn);
    assert!(
        reader.harness.query(".page-pill").is_none(),
        "a zoom, not a scroll"
    );
    // …and a pinch, which begins with two fingers landing: a wheel of nothing.
    reader.wheel(0.0);
    reader.pinch(0.2);
    reader.pinch_ended();
    assert!(
        reader.harness.query(".page-pill").is_none(),
        "a pinch, not a scroll"
    );
    reader.wheel(600.0);
    assert!(
        reader.harness.query(".page-pill").is_some(),
        "and a scroll after it still says so"
    );
}

/// …and not at all otherwise, which is the default: a count that appears
/// of its own accord over the middle of the page covers the thing it is
/// describing, and the scrollbar says the same without saying anything.
#[test]
fn the_pill_is_quiet_until_it_is_asked_for() {
    let mut reader = book();
    reader.press_action(Action::Toolbar);
    reader.wheel(1_200.0);
    assert!(reader.harness.query(".page-pill").is_none());
}

/// **The scrollbar, which this reader draws because it does not inherit one.**
/// A thumb as tall as the window's share of the document, with a floor under
/// it — the honest height for one page of four hundred is two pixels — and
/// hard against the right-hand edge, because a pointer thrown at the side of
/// the screen stops at the edge.
#[test]
fn the_scrollbar_says_how_far_into_the_book_you_are() {
    let mut reader = book();
    let bar = reader.harness.layout_rect(".scrollbar");
    let viewer = reader.harness.layout_rect(".viewer");
    assert!(
        ((bar.x + bar.width) - (viewer.x + viewer.width)).abs() < 0.5,
        "flush with the edge: bar ends at {}, window at {}",
        bar.x + bar.width,
        viewer.x + viewer.width,
    );
    assert!(
        (10.0..=16.0).contains(&bar.width),
        "neither a hairline nor a column: {}",
        bar.width,
    );

    let top = reader.harness.layout_rect(".bar-thumb");
    assert!(
        top.height >= 30.0,
        "catchable in a long book: {}",
        top.height
    );
    assert!(
        top.y - bar.y < 1.0,
        "at the top of an unread book: {}",
        top.y
    );

    reader.wheel(4_000.0);
    let moved = reader.harness.layout_rect(".bar-thumb");
    assert!(
        moved.y > top.y,
        "and it follows the reader down: {} against {}",
        moved.y,
        top.y,
    );
}

/// A press on the track is a jump, and the count comes up beside it for as
/// long as the hand is on it — whatever the setting above says, because this
/// is the one gesture with nothing else on screen saying where it arrived.
#[test]
fn the_bar_can_be_dragged_and_says_where_it_has_got_to() {
    let mut reader = book();
    let before = reader.state().scroll;
    let bar = reader.harness.layout_rect(".scrollbar");
    let x = bar.x + bar.width / 2.0;
    let low = bar.y + bar.height * 0.75;

    reader.harness.mouse_down_at(x, low);
    reader.settle();
    assert!(
        reader.state().scroll > before,
        "the press alone carried the document: {} against {before}",
        reader.state().scroll,
    );
    let jumped = reader.state().scroll;
    assert!(
        reader.harness.query(".page-pill").is_some(),
        "and the count is up while the hand is on the bar",
    );
    // **And it rides the thumb.** Over the foot of the page it would cover
    // the thing it describes; beside the bar it is where the eye already is.
    let pill = reader.harness.layout_rect(".page-pill");
    let thumb = reader.harness.layout_rect(".bar-thumb");
    assert!(
        pill.x + pill.width <= bar.x,
        "to the left of the bar: pill ends at {}, bar starts at {}",
        pill.x + pill.width,
        bar.x,
    );
    assert!(
        ((pill.y + pill.height / 2.0) - (thumb.y + thumb.height / 2.0)).abs() < 6.0,
        "level with the thumb: pill at {}, thumb at {}",
        pill.y + pill.height / 2.0,
        thumb.y + thumb.height / 2.0,
    );

    reader.carry(x, bar.y + 4.0);
    reader.settle();
    assert!(
        reader.state().scroll < jumped,
        "dragging back up goes back up: {} against {jumped}",
        reader.state().scroll,
    );

    reader.harness.mouse_up_at(x, bar.y + 4.0);
    reader.settle();
    assert!(
        reader.harness.query(".page-pill").is_none(),
        "and it goes when the hand does",
    );
}

/// **And it is not there for long.** The bar comes up with the document's
/// movement and goes a few seconds after it stops — so a page being read has
/// nothing down its edge. It is drawn away rather than drawn transparent
/// because the track is twelve live pixels hard against the edge of the
/// window: an invisible thing that jumps the document when it is pressed is
/// worse than no thing at all.
#[test]
fn the_scrollbar_goes_away_once_the_reader_has_stopped() {
    let mut reader = book();
    reader.wheel(1_200.0);
    assert!(
        reader.harness.query(".scrollbar").is_some(),
        "up while the document is moving",
    );
    reader.later(3.0);
    assert!(
        reader.harness.query(".scrollbar").is_none(),
        "and away again once it has stopped",
    );
    // …and back on the next wheel, which is the half that makes it a bar
    // rather than a thing that was there once.
    reader.wheel(600.0);
    assert!(reader.harness.query(".scrollbar").is_some());
}

/// A document short enough to fit has no bar, which is the point of asking
/// `bar_thumb` rather than always drawing one: a track with a thumb the whole
/// length of it says nothing and is one more thing on the page.
#[test]
fn a_document_that_fits_has_no_scrollbar() {
    let path = std::env::temp_dir().join("moonowl-chrome-fits.pdf");
    fixture::draft(&path, 1);
    let mut reader = Reader::open(path.to_str().expect("a path"));
    reader.press_action(Action::FitPage);
    assert!(reader.harness.query(".scrollbar").is_none());
}

/// **The name of what is open is readable.**
///
/// `.chip.title` is `flex: 0 1 auto`: it asks for the name and gives way
/// under pressure, which is what its `min-width` and the fade are for. A basis
/// of nothing, `flex: 1 1 0`, would ask for whatever the bar has left over,
/// which in a bar carrying fourteen controls is nothing at all.
#[test]
fn the_name_of_the_document_is_wide_enough_to_read() {
    // **In a bar with room in it**, which the harness's default 1100 is not.
    // What this is about is the basis, not the width of the window:
    // `flex: 1 1 0` would ask for nothing and be given nothing at *every*
    // size.
    let reader = Reader::open_with(
        &Reader::book(),
        Options {
            width: 1280,
            ..Default::default()
        },
    );
    let title = reader.harness.layout_rect(".chip.title");
    assert!(
        title.width > 50.0,
        "there is room for a file name in it: {title:?}",
    );
    // And it still gives way rather than pushing the bar over: the fixture's
    // name is far shorter than its `max-width`.
    assert!(title.width < 200.0, "{title:?}");
    assert_eq!(reader.state().title, "book.pdf");

    // …and it is the side that gives way, which is the other half of the
    // rule: squeeze the bar and the name goes rather than the bar
    // overflowing or the page controls being pushed off the middle.
    //
    // Just above the last of the bar's `@media` steps, which is the only
    // place left where it has to: the chips lose their words at 1200px, and
    // the room that makes is the name's at every width down to here.
    let narrow = Reader::open_with(
        &Reader::book(),
        Options {
            width: 602,
            ..Default::default()
        },
    );
    let squeezed = narrow.harness.layout_rect(".chip.title");
    assert!(
        squeezed.width < title.width,
        "{squeezed:?} against {title:?}"
    );
    let bar = narrow.harness.layout_rect(".toolbar");
    let last = narrow.harness.layout_rect(".chip.settings");
    assert!(
        last.x + last.width <= bar.x + bar.width + 1.0,
        "the bar overflowed instead: {last:?} against {bar:?}",
    );
}

/// **And it is only faded when there is something to fade.**
///
/// Blitz has no `text-overflow: ellipsis`, so the name's box fades over its
/// last sixteen pixels, which are padding: a name that fits ends before them,
/// and a name the bar squeezes runs on into them. Deciding it by the length
/// of the name would miss every name a narrow bar cuts short.
#[test]
fn a_name_that_fits_is_not_faded_and_one_that_does_not_is() {
    let natural = Reader::open_with(
        &Reader::book(),
        Options {
            width: 2000,
            ..Default::default()
        },
    )
    .box_of(".title-name")
    .unwrap()
    .2;
    let short = Reader::open_with(
        &Reader::book(),
        Options {
            width: 1300,
            ..Default::default()
        },
    );
    assert_eq!(
        short.box_of(".title-name").unwrap().2,
        natural,
        "a name that fits keeps its whole box, so the fade is all padding",
    );

    // Cut short by the bar: the name's last pixels fade into the bar.
    let mut long = Reader::open_with(
        &fixture::titled_pdf("A rather long document title that will not fit in the bar"),
        Options {
            width: 1300,
            ..Default::default()
        },
    );
    let (x, y, width, height) = long.box_of(".title-name").unwrap();
    let shot = long.screenshot();
    // Past the chevron that follows the name.
    let ground = shot.at((x + width + 16.0) as u32, (y + height / 2.0) as u32);
    let ground = [ground[0], ground[1], ground[2]];
    let band = |from: f32, to: f32| (from as u32, y as u32, to as u32, (y + height) as u32);
    let middle = shot.unlike(ground, band(x + width / 2.0 - 20.0, x + width / 2.0));
    let edge = shot.unlike(ground, band(x + width - 3.0, x + width));
    assert!(
        middle > 0.05,
        "there is ink in the middle of the name: {middle}"
    );
    assert!(
        edge < middle / 3.0,
        "and it fades at the edge: {edge} against {middle}"
    );
}

/// The page count reads `of 400`, not `/ 400`.
#[test]
fn the_page_count_is_said_the_way_the_app_says_it() {
    let reader = book();
    assert_eq!(reader.harness.text_content(".of").trim(), "of 400");
}

/// **The name of the document does not overhang the two buttons to its left,
/// or take their presses.** The anchor around it is positioned, and a
/// positioned element is hit-tested ahead of its in-flow siblings. A chip
/// squeezed to twenty pixels, with its label laid out from a negative offset,
/// would cover Close and Open with the text node's box: hovering Open would
/// highlight the document's name, and pressing Close would open its menu.
#[test]
fn each_button_in_the_bar_answers_for_itself() {
    let reader = book();
    let chip = reader.harness.layout_rect(".chip.title");
    for label in [".chip.contents", ".chip.open", ".chip.close-doc"] {
        let rect = reader.harness.layout_rect(label);
        assert!(
            rect.x + rect.width <= chip.x + 0.5,
            "{label} is clear of the name: {rect:?} against {chip:?}",
        );
        let hit = reader
            .harness
            .hit(rect.x + rect.width / 2.0, rect.y + rect.height / 2.0)
            .map(|hit| hit.node_id);
        // Up from whatever was hit — usually the label's own text node — to
        // see whether the button is above it.
        let chip_node = reader.harness.query(label);
        let mut walk = hit;
        let mut landed = false;
        while let Some(node) = walk {
            if Some(node) == chip_node {
                landed = true;
                break;
            }
            walk = reader.harness.base().get_node(node).and_then(|n| n.parent);
        }
        assert!(landed, "a press in the middle of {label} lands on {label}");
    }
}

/// A press that slides a little is still a press. Blitz turns a two-pixel
/// movement with the button down into a text selection and then declines to
/// dispatch the click, which would make a button answer about one press in
/// three. See `plans/blitz-button-select.md`.
#[test]
fn a_press_that_slides_a_little_is_still_a_press() {
    let mut reader = book();
    reader.press_and_drag(".chip.close-doc", 6.0);
    assert!(reader.state().empty, "the document was closed");
}

/// **A drag that ends on a button does not press it.** The button comes up
/// over "Close file", and the document was closed under a selection, a boxed
/// area and a drag of the scrollbar alike.
#[test]
fn a_drag_let_go_of_on_a_button_does_not_press_it() {
    let mut reader = book();
    let (x, y, width, height) = reader.box_of(".chip.close-doc").expect("Close file");
    let button = (x + width / 2.0, y + height / 2.0);
    let on_page = reader.point_on(1, (0.5, 0.1));
    reader.sweep(on_page, button);
    assert!(!reader.state().empty, "a selection closed the document");

    let (x, y, width, height) = reader.box_of(".bar-thumb").expect("the scrollbar");
    reader.sweep((x + width / 2.0, y + height / 2.0), button);
    assert!(!reader.state().empty, "the scrollbar closed the document");

    reader.click(".chip.close-doc");
    assert!(reader.state().empty, "and a click still closes it");
}

/// **The cross on Close reddens under the pointer, and nothing else does.**
///
/// Hovering gives the cross `--negative` and leaves the label the bar's own
/// hover colour, so the warning sits on the one glyph that means *close* rather than on the whole button.
/// An icon's `stroke` is an attribute and never the cascade, so both crosses
/// are drawn and `:hover` shows one — read here off which of them has a width.
#[test]
fn the_cross_on_close_reddens_under_the_pointer() {
    let mut reader = book();
    let shown = |reader: &Reader, button: &str| {
        let width = |which: &str| reader.width_of(&format!("{button} .icon.{which}"));
        match (width("rest"), width("hot")) {
            (Some(rest), Some(hot)) if rest > 0.0 && hot == 0.0 => "rest",
            (Some(rest), Some(hot)) if hot > 0.0 && rest == 0.0 => "hot",
            other => panic!("{button}: not one cross of the two, {other:?}"),
        }
    };
    assert_eq!(shown(&reader, ".close-doc"), "rest");

    let (x, y) = reader.harness.center_of(".close-doc");
    reader.point_to(x, y);
    assert_eq!(
        shown(&reader, ".close-doc"),
        "hot",
        "the cross did not change under the pointer"
    );

    // The theme's own negative, as Moonowl Light resolves it, since the reader
    // opens on Moonowl Light unless it is told otherwise.
    let parsed: theme::Theme = toml::from_str(theme::BUILT_IN[shipped(theme::DEFAULT_LIGHT)].1)
        .expect("Moonowl Light parses");
    let red = moonowl::palette::resolve(&parsed, false).negative();
    assert_eq!(
        reader.attribute_all(".close-doc .icon.hot", "stroke"),
        vec![moonowl::palette::hex(red)],
        "the cross is the theme's own negative",
    );

    // And the label beside it is not: only the glyph is unhappy.
    let label = reader.text_all(".close-doc");
    assert_eq!(label, vec!["Close file".to_string()]);

    // Away again, and it goes back. A hover that only ever turns on is a button
    // that stays red for the rest of the session.
    reader.point_to(x, y + 300.0);
    assert_eq!(
        shown(&reader, ".close-doc"),
        "rest",
        "the cross stayed red after the pointer left"
    );

    // Close window takes Close's place in the bar once the start screen's
    // bar is narrow enough to fold to its symbols. Under a pointer that has
    // not moved since, it is hovered, and its cross is red without a
    // `mouseenter` to say so.
    let (x, y) = reader.harness.center_of(".close-doc");
    reader.click(".close-doc");
    reader.resize(630, 800);
    reader.settle();
    let (left, top, width, height) = reader
        .box_of(".close-window")
        .expect("Close window in the empty bar");
    assert!(
        (left..left + width).contains(&x) && (top..top + height).contains(&y),
        "Close window is not where Close was, so this proves nothing",
    );
    assert_eq!(shown(&reader, ".close-window"), "hot");
}

/// **And so does the cross that closes Settings**, as the bar's two do.
#[test]
fn the_cross_on_a_window_reddens_under_the_pointer() {
    let mut reader = book();
    reader.press_chord("mod+,");
    let width = |reader: &Reader, which: &str| {
        reader
            .width_of(&format!(".window-close .icon.{which}"))
            .unwrap_or(0.0)
    };
    assert!(width(&reader, "rest") > 0.0 && width(&reader, "hot") == 0.0);
    let (x, y) = reader.harness.center_of(".window-close");
    reader.point_to(x, y);
    assert!(width(&reader, "hot") > 0.0 && width(&reader, "rest") == 0.0);
    let parsed: theme::Theme = toml::from_str(theme::BUILT_IN[shipped(theme::DEFAULT_LIGHT)].1)
        .expect("Moonowl Light parses");
    let red = moonowl::palette::resolve(&parsed, false).negative();
    assert_eq!(
        reader.attribute_all(".window-close .icon.hot", "stroke"),
        vec![moonowl::palette::hex(red)],
    );
}

/// **And so does the cross that takes a document off the start screen's
/// list.**
#[test]
fn the_cross_on_a_recent_document_reddens_under_the_pointer() {
    let mut reader = book();
    reader.click(".close-doc");
    let width = |reader: &Reader, which: &str| {
        reader
            .width_of(&format!(".recent-forget .icon.{which}"))
            .unwrap_or(0.0)
    };
    assert!(width(&reader, "rest") > 0.0 && width(&reader, "hot") == 0.0);
    let (x, y) = reader.harness.center_of(".recent-forget");
    reader.point_to(x, y);
    assert!(width(&reader, "hot") > 0.0 && width(&reader, "rest") == 0.0);
}

/// **The box fitting its contents settles three digits and not one.**
///
/// The floor holds page 1 in a box wide enough for three, so there are
/// twenty-odd pixels of slack in it and Blitz lays the run out from the leading
/// edge, so the number the go-to-page key has just selected would jump to the
/// left wall of its own field the moment the readout became one. The slack is split
/// and paid as left padding, which is the one half of centring Blitz does
/// honour.
#[test]
fn the_number_stays_in_the_middle_of_a_box_wider_than_it() {
    fn padding(reader: &Reader) -> f64 {
        let style = reader
            .harness
            .attr(".page-field", "style")
            .unwrap_or_default();
        style
            .split("padding-left:")
            .nth(1)
            .and_then(|rest| {
                rest.trim()
                    .trim_end_matches(&[';', 'x', 'p'][..])
                    .trim()
                    .parse()
                    .ok()
            })
            .unwrap_or_else(|| panic!("no padding in {style:?}"))
    }

    let mut reader = book();
    reader.press("p");
    // One digit in a 44px box: the sheet's own 6px, and half the slack again.
    let one = padding(&reader);
    assert!(one > 12.0, "page 1 is pushed off the wall: {one}");

    // Four digits fill the box they grew, so there is no slack to split and the
    // padding is the sheet's — which is what keeps the two cases one rule
    // rather than a special case for short numbers.
    reader.type_text("1250");
    let four = padding(&reader);
    assert!(
        (four - 6.0).abs() < 0.5,
        "a fitted number is not moved: {four}"
    );
}

/// **The go-to-page key borrows a toolbar that is not there.**
///
/// There is nowhere to put the cursor with the bar away, so the shortcut brings
/// it in itself rather than making the reader do that first — and gives it back
/// when the jump is made or abandoned, because it borrowed the bar without
/// changing the setting.
#[test]
fn the_go_to_page_key_brings_a_hidden_toolbar_in_and_puts_it_back() {
    let mut reader = book();
    reader.press_action(Action::Toolbar);
    assert!(!reader.state().toolbar, "the toolbar is away");

    reader.press("p");
    assert!(
        reader.harness.query(".toolbar").is_some(),
        "and the key that needs it brings it in",
    );
    assert!(typing(&reader), "with the field open and holding the page");

    reader.type_text("37");
    reader.press("Enter");
    assert!(
        reader.harness.query(".toolbar").is_none(),
        "the loan ends with the jump",
    );
    reader.press_action(Action::Toolbar);
    assert_eq!(reader.state().page, 37, "which is still made");

    // Abandoning it gives the bar back too, and neither is the setting: the
    // switch in the Settings menu still says what the reader chose.
    reader.press_action(Action::Toolbar);
    reader.press("p");
    assert!(reader.harness.query(".toolbar").is_some());
    reader.press("Escape");
    assert!(
        reader.harness.query(".toolbar").is_none(),
        "and so does abandoning it",
    );
}

/// **The pointer goes away where the reader asked for it, and nowhere else.**
///
/// The wait is a real clock, because the rest is measured against one: see
/// `CURSOR_RESTS` and `Event::CursorTimeout` in `app/listen.rs`.
#[test]
fn the_pointer_goes_away_when_it_is_left_alone() {
    let mut reader = Reader::open_with(
        &Reader::book(),
        Options {
            settings: vec![
                ("hide_cursor".into(), serde_json::json!(true)),
                ("hide_cursor_after".into(), serde_json::json!(1.0)),
            ],
            ..Options::default()
        },
    );
    let (width, height) = reader.window();
    let (x, y) = (width as f32 / 2.0, height as f32 / 2.0);

    reader.point_to(x, y);
    assert!(
        reader.cursor_shown(),
        "a pointer that has just moved is there"
    );
    reader.later(0.9);
    assert!(reader.cursor_shown(), "not yet");
    reader.later(0.2);
    assert!(!reader.cursor_shown(), "and one left alone is not");
    // What keeps it hidden is that Blitz hands the window no cursor at all,
    // so a cursor Blitz sets while the pointer rests is an invisible one.
    assert_eq!(reader.harness.doc.inner().get_cursor(), None);

    // A scroll arrives as a move to the same place, and leaves it away.
    reader.point_to(x, y);
    assert!(!reader.cursor_shown(), "scrolling leaves it away");

    // Moving it brings it straight back, without waiting for anything.
    reader.point_to(x + 40.0, y + 40.0);
    assert!(reader.cursor_shown(), "it comes back the moment it moves");
    assert!(reader.harness.doc.inner().get_cursor().is_some());
}

/// And with the setting off — which is how it ships — nothing ever takes it
/// away.
#[test]
fn the_pointer_stays_unless_it_was_asked_to_go() {
    let mut reader = book();
    let (width, height) = reader.window();
    reader.point_to(width as f32 / 2.0, height as f32 / 2.0);
    reader.later(10.0);
    assert!(reader.cursor_shown(), "off is off");
}

/// And the wait is the reader's: a longer one is still waiting when a short
/// one would have finished.
#[test]
fn the_pointer_waits_as_long_as_it_was_told_to() {
    let mut reader = Reader::open_with(
        &Reader::book(),
        Options {
            settings: vec![
                ("hide_cursor".into(), serde_json::json!(true)),
                ("hide_cursor_after".into(), serde_json::json!(5.0)),
            ],
            ..Options::default()
        },
    );
    let (width, height) = reader.window();
    reader.point_to(width as f32 / 2.0, height as f32 / 2.0);
    reader.later(4.9);
    assert!(reader.cursor_shown(), "five seconds is not 4.9");
    reader.later(0.2);
    assert!(!reader.cursor_shown(), "and it goes at five");
}

/// **Left and Right are in the bar, a press away**, never behind a menu:
/// turning a sideways page is free and frictionless here, which is a point
/// about this reader — Acrobat Reader meets the same wish with a paywall.
#[test]
fn the_rotations_are_in_the_toolbar() {
    let mut reader = book();
    reader.click(".chip.rotate-right");
    assert_eq!(reader.state().notice, "The pages are turned 90°.");
    reader.click(".chip.rotate-left");
    assert_eq!(reader.state().notice, "The pages are upright.");
}

/// At every width a window can have, every control in the bar is there,
/// folded to its symbol, nothing in the bar stands on anything else, and
/// nothing hangs off the end of it.
#[test]
fn the_toolbar_never_overlaps_itself_however_narrow_the_window() {
    let mut reader = book();
    let controls = ".toolbar button, .toolbar input";
    let all = reader.harness.query_all(controls).len();
    for width in [1400u32, 1210, 1190, 1120, 1100, 1000, 730, 710, 610, 600] {
        reader.resize(width, 800);
        reader.settle();
        let shown = (reader.harness.query_all(controls).into_iter())
            .filter(|&node| reader.harness.layout_rect_of(node).width > 0.0)
            .count();
        assert_eq!(shown, all, "every control is there at {width}px");
        let centre = reader.box_of(".bar-center").expect("page controls");
        let right = reader.box_of(".bar-right").expect("the right of the bar");
        for chip in [
            ".chip.contents",
            ".chip.open",
            ".chip.close-doc",
            ".chip.title",
        ] {
            // Hidden is `None` or a box of nothing, depending on the step.
            let Some((x, _, w, _)) = reader.box_of(chip).filter(|b| b.2 > 0.0) else {
                continue;
            };
            assert!(
                x + w <= centre.0 + 0.5,
                "{chip} runs under the page controls at {width}px"
            );
        }
        assert!(
            centre.0 + centre.2 <= right.0 + 0.5,
            "the middle meets the right at {width}px"
        );
        assert!(
            right.0 + right.2 <= width as f32 + 0.5,
            "the bar runs off a {width}px window"
        );
    }
}

/// **In a window too narrow for the document's name, the button folds to
/// its document symbol**, and it still opens the Document menu.
#[test]
fn the_documents_name_folds_to_a_symbol() {
    let mut reader = book();
    let shown = |reader: &Reader, part: &str| reader.box_of(part).is_some_and(|b| b.2 > 0.0);
    assert!(shown(&reader, ".chip.title .title-name"));
    assert!(shown(&reader, ".chip.title .title-icon"));
    reader.resize(700, 800);
    reader.settle();
    assert!(!shown(&reader, ".chip.title .title-name"));
    assert!(shown(&reader, ".chip.title .title-icon"));
    reader.click(".chip.title");
    assert!(reader.harness.query(".menu.document").is_some());
}

/// **The start screen's bar keeps its words** until the window is too
/// narrow for them: it holds five chips, where a document's holds a dozen,
/// and folding them at a document's width would leave a wide bar of bare
/// symbols.
#[test]
fn the_start_screens_bar_keeps_its_words_while_they_fit() {
    let mut reader = Reader::empty(Options::default());
    let labels = [
        ".chip.open",
        ".chip.new-window",
        ".chip.close-window",
        ".chip.theme",
        ".chip.settings",
    ];
    for width in [1300u32, 1000, 700, 660] {
        reader.resize(width, 800);
        reader.settle();
        let shown = reader.text_all(".toolbar .chip-label");
        assert_eq!(shown.len(), labels.len(), "{shown:?} at {width}px");
        for chip in labels {
            let (_, _, w, _) = reader.box_of(&format!("{chip} .chip-label")).expect(chip);
            assert!(w > 0.0, "{chip} has its word at {width}px");
        }
        let left = reader
            .box_of(".bar-left .chip.close-window")
            .expect("the left of the bar");
        let right = reader.box_of(".chip.theme").expect("the right of the bar");
        assert!(
            left.0 + left.2 <= right.0,
            "the two sides meet at {width}px"
        );
    }
    reader.resize(600, 800);
    reader.settle();
    let (_, _, w, _) = reader.box_of(".chip.open .chip-label").unwrap_or_default();
    assert_eq!(w, 0.0, "and at 600px the words go");
}

/// **The bar coming and going does not move the words.** The page field
/// borrows the toolbar when it is away, and the page must not jump down
/// under the reader's eyes while they type a number.
#[test]
fn the_page_stays_put_when_the_bar_is_borrowed() {
    let mut reader = book();
    reader.press_action(Action::Toolbar);
    reader.press("j");
    reader.press("j");
    reader.settle();
    let before = reader.box_of(".page").expect("a page").1;
    reader.press("p");
    reader.settle();
    let after = reader.box_of(".page").expect("a page").1;
    assert!((before - after).abs() <= 1.5, "{before} then {after}");
}

/// **Labels with no icon take a new theme's ink at once.** Bare text in a
/// button is laid out in an anonymous box. If Blitz styled that box only
/// once, when it was built, "of 425", the zoom readout and the document's
/// name would stay in the last theme's colour until something touched them.
#[test]
fn bare_labels_take_a_new_themes_ink() {
    let mut reader = Reader::open_with(&moonowl::fixture::offprint_pdf(), Options::default());
    let brightest = |reader: &mut Reader, selector: &str| {
        let (x, y, w, h) = reader.box_of(selector).expect(selector);
        let shot = reader.screenshot();
        let scale = shot.width as f32 / reader.width_of(".root").expect("a root") as f32;
        let mut best = 0;
        for dx in 0..(w * scale) as u32 {
            for dy in 0..(h * scale) as u32 {
                let pixel = shot.at((x * scale) as u32 + dx, (y * scale) as u32 + dy);
                best = best.max(pixel[0].min(pixel[1]).min(pixel[2]));
            }
        }
        best
    };
    reader.click(".chip.theme");
    let rows = reader.text_all(".menu.theme .menu-item");
    let dark = rows
        .iter()
        .position(|row| row.contains("Moonowl Dark"))
        .expect("listed");
    reader.click_nth(".menu.theme .menu-item", dark);
    reader.press("Escape");
    for label in [".of.choice", ".chip.fit", ".chip.title"] {
        let ink = brightest(&mut reader, label);
        assert!(
            ink > 140,
            "{label} is still in the light theme's ink: {ink}"
        );
    }
}

/// **A notice said again keeps its own four seconds.** The timer of the
/// first "Nothing to undo." does not clear the same words said a second
/// time: only the timer armed last clears the line.
#[test]
fn an_earlier_notice_timer_leaves_a_later_notice_alone() {
    use moonowl::emit::{Event, News};
    let mut reader = Reader::open_with(&Reader::book(), Options::default());
    reader.press_chord("mod+z");
    reader.press_chord("mod+shift+z");
    reader.press_chord("mod+z");
    assert_eq!(reader.state().notice, "Nothing to undo.");
    let timeout = |token| News {
        event: Event::NoticeTimeout(token),
        target: None,
    };
    for token in 1..=2 {
        reader.deliver(timeout(token));
    }
    assert_eq!(
        reader.state().notice,
        "Nothing to undo.",
        "not the first one's to clear"
    );
    for token in 3..=20 {
        reader.deliver(timeout(token));
    }
    assert_eq!(reader.state().notice, "", "and the last one clears it");
}

/// Search paints the current match in the accent and the other matches in
/// the selection colour, so every shipped theme needs the two to differ.
#[test]
fn every_shipped_theme_tells_the_current_match_from_the_others() {
    for (id, text) in theme::BUILT_IN {
        let parsed: theme::Theme = toml::from_str(text).unwrap();
        let palette = moonowl::palette::resolve(&parsed, true);
        assert_ne!(palette.accent, palette.selection_area, "{id}");
    }
    // Glamour's selected words stay readable on its selection colour.
    let parsed: theme::Theme = toml::from_str(theme::BUILT_IN[shipped("glamour")].1).unwrap();
    let palette = moonowl::palette::resolve(&parsed, true);
    let contrast = moonowl::palette::contrast_ratio(palette.selection_text, palette.selection_area);
    assert!(contrast >= 4.5, "{contrast:.1}:1");
}

/// **A Document menu with no room for all of its rows fades out at the
/// bottom**, which shows that there are more, and scrolls to the last one. A
/// menu with the room has neither the fade nor the empty space under it.
#[test]
fn a_document_menu_cut_off_fades_out() {
    for (height, cut) in [(640, true), (1000, false)] {
        let mut reader = Reader::open_with(
            &moonowl::fixture::prose_pdf(),
            Options {
                height,
                ..Options::default()
            },
        );
        reader.click(".chip.title");
        assert_eq!(reader.harness.query(".menu-rows.cut").is_some(), cut);
        let menu = reader.box_of(".menu.document").unwrap();
        assert!(menu.1 + menu.3 <= height as f32);
        reader.wheel_over(".menu.document", 2000.0);
        let last = reader.box_of(".menu.document [data-item=information]");
        let under = menu.1 + menu.3 - (last.unwrap().1 + last.unwrap().3);
        let fade = if cut { 48.0 } else { 0.0 };
        assert!(
            (fade..fade + 10.0).contains(&under),
            "{height}: {under}px are under the last row"
        );
    }
}

/// **A press on one button that is let go of on another presses neither**,
/// and one let go of anywhere on its own button presses it. Blitz sends the
/// click to the nearest element that holds both, in our fork.
#[test]
fn a_press_let_go_of_on_another_button_presses_neither() {
    let mut reader = book();
    let search = reader.harness.center_of(".chip.find");
    let settings = reader.harness.layout_rect(".chip.settings");
    let (left, right) = (settings.x + 3.0, settings.x + settings.width - 3.0);
    let middle = settings.y + settings.height / 2.0;

    reader.harness.mouse_down_at(search.0, search.1);
    reader.harness.mouse_up_at(right, middle);
    reader.settle();
    assert_eq!(reader.state().menu, None);
    assert_eq!(reader.state().find, None);

    reader.harness.mouse_down_at(left, middle);
    reader.harness.mouse_up_at(right, middle);
    reader.settle();
    assert!(reader.harness.query(".menu.settings").is_some());
}
