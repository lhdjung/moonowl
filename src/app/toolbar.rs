//! The toolbar, and the find card that hangs off its Search chip.
//!
//! **A component of its own so that a scroll frame is not a toolbar render.**
//! `Reader` renders on every write to the viewer, which is every frame of a
//! scroll; the toolbar reads [`Bar`], a memo of the few dozen things it shows,
//! and renders only when one of them changes. Its hooks are `Reader`'s, handed
//! down: a door taken from context here would miss `Reader`'s fallbacks.

use super::*;

/// Everything the toolbar shows, read off the viewer in one go. Compared
/// after every write, so a write that changes none of it renders nothing.
#[derive(Clone, PartialEq)]
pub(super) struct Bar {
    empty: bool,
    /// One tab of several, where the window verb is "Close tab".
    tabbed: bool,
    sidebar_open: bool,
    find_open: bool,
    /// Whether the chips have lost their words — the first `@media` step in
    /// `styles.rs`, whose 1200 this is — and the find card would run out of
    /// the window if it hung off its chip.
    bar_tight: bool,
    menu: Option<Menu>,
    /// How tall the long menus may be: the window's own height, handed down,
    /// rather than `100vh`, which Stylo can leave stale after a move to a
    /// screen of another density (see `html, body, #main` in the sheet).
    menu_reach: f64,
    /// The shelf. It is a file on the disk, so it is read when the Open menu
    /// is open and not otherwise.
    recents: Vec<crate::store::Recent>,
    /// The title button exists only where there is a document, so this is the
    /// document's name and nothing else.
    shelf_name: String,
    typing_page: bool,
    page_field: String,
    page_box: f64,
    page_pad: f64,
    own_numbering: bool,
    /// What follows "of", which is not always the number of pages. See
    /// [`Viewer::pages_text`].
    pages_text: String,
    numbering_printed: bool,
    numbering_as_printed: String,
    numbering_by_position: String,
    fit: Fit,
    zoom: String,
    zoom_now: f64,
    shown_percent: f64,
    actual_100: bool,
    reading_line: bool,
    /// How the document is set as text, if it is shown as text.
    as_text: Option<crate::typeset::Style>,
    theme_name: String,
    theme_rows: Vec<ThemeRow>,
    theme_index: usize,
    worn_built_in: bool,
    dark_now: bool,
    following: bool,
    /// A machine that reports no appearance leaves the switch nothing to do,
    /// and says so rather than looking broken.
    unfollowable: bool,
    /// The switch in the Settings menu, which has to keep saying what the
    /// reader chose while the page field borrows the bar.
    toolbar_set: bool,
    full_screen: bool,
    scroll_mode: crate::layout::Mode,
    spread: crate::layout::Spread,
    page_pill: bool,
    /// What an icon is drawn in: the quiet shade, the accent for a chip whose
    /// thing is in force, the faint shade, and the cross on Close under the
    /// pointer. Strings rather than classes — see [`Icon`].
    ink: String,
    ink_on: String,
    faint: String,
    danger: String,
    /// The colours for the toolbar itself, which can differ from the rest of
    /// the window: its CSS variables and its icon colours. The menus that open
    /// from the toolbar get the window's variables back (`menu_vars`).
    bar_vars: String,
    bar_ink: String,
    bar_ink_on: String,
    menu_vars: String,
    key_open: String,
    key_new_window: String,
    key_new_tab: String,
    key_mark: String,
    key_print: String,
    key_fit_width: String,
    key_fit_page: String,
    key_actual: String,
    key_dark: String,
    key_toolbar: String,
    key_fullscreen: String,
    key_present: String,
    key_settings: String,
    key_help: String,
    key_rotate_left: String,
    key_rotate_right: String,
    key_as_text: String,
    /// The Document menu's items, while it is open.
    document: Option<super::menus::DocumentFacts>,
}

/// A theme as the Theme menu lists it. Its two colours are read through
/// `palette` rather than handed raw to CSS: a swatch that shows a colour the
/// renderer cannot read is the one place meant to show what you are about
/// to get lying about it.
#[derive(Clone, Debug, PartialEq)]
struct ThemeRow {
    name: String,
    /// The colours its swatch is drawn in.
    ink: String,
    paper: String,
    /// Whether the reader wrote it.
    yours: bool,
    /// Whether its page is light.
    light: bool,
    /// Whether it leaves the page as printed.
    printed: bool,
}

/// What the bar shows that changes seldom — the Theme menu's rows, drawn
/// from every theme's colours, and seventeen chords looked up in the keymap —
/// read again only when the themes or the keys are replaced, which
/// `Store::themes_rev` and `Viewer::keys_rev` say. [`Bar::of`] runs on every
/// write of the viewer, so a scroll frame; this does not.
#[derive(Clone, Debug, PartialEq)]
struct Seldom {
    theme_rows: Vec<ThemeRow>,
    keys: [String; 17],
}

impl Seldom {
    fn of(held: &Viewer) -> Seldom {
        Seldom {
            theme_rows: held
                .store
                .themes()
                .iter()
                .map(|theme| {
                    let ink = crate::palette::read_colour(&theme.text).unwrap_or([0, 0, 0]);
                    let paper = if theme.recolor {
                        crate::palette::read_colour(&theme.background).unwrap_or([255, 255, 255])
                    } else {
                        [255, 255, 255]
                    };
                    ThemeRow {
                        name: theme.name.clone(),
                        ink: crate::palette::hex(ink),
                        paper: crate::palette::hex(paper),
                        yours: !theme.built_in,
                        light: crate::palette::shows_light(theme),
                        printed: !theme.recolor,
                    }
                })
                .collect(),
            keys: [
                Action::Open,
                Action::NewWindow,
                Action::NewTab,
                Action::Mark,
                Action::Print,
                Action::FitWidth,
                Action::FitPage,
                Action::ActualSize,
                Action::Dark,
                Action::Toolbar,
                Action::Fullscreen,
                Action::Present,
                Action::Settings,
                Action::Help,
                Action::RotateLeft,
                Action::RotateRight,
                Action::Reflow,
            ]
            .map(|action| held.chord_for(action)),
        }
    }
}

impl Bar {
    fn of(held: &Viewer, seldom: &Seldom) -> Bar {
        let [key_open, key_new_window, key_new_tab, key_mark, key_print, key_fit_width, key_fit_page, key_actual, key_dark, key_toolbar, key_fullscreen, key_present, key_settings, key_help, key_rotate_left, key_rotate_right, key_as_text] =
            seldom.keys.clone();
        let wearing = held.palette();
        let on_bar = wearing.on_bars();
        let page_field = held.page_field();
        let digits = page_field.chars().count() as f64;
        // How wide the page box is: padding, border and the number in it,
        // with a floor so page 1 of a pamphlet is not a slot. Blitz cannot
        // centre an input's text, so the box is made to fit rather than the
        // text made to sit in the middle of it.
        //
        // **The floor is 44px**, not the smallest box a digit
        // fits in: a narrower floor makes page 1 a slot half the size of the
        // count beside it. Growing past 44 only happens at four digits.
        let page_box = (14.0 + 9.1 * digits).max(44.0);
        // **And where the number sits inside that box, which the box's width
        // alone does not settle.** `.page-field` says `text-align: center`
        // and Blitz ignores it on an input — `create_text_editor` calls
        // `editor.set_width(None)`, so the run starts at the leading edge.
        // The slack the floor leaves is split in half and paid as left
        // padding, which is the one thing Blitz does honour — so a one-digit
        // field is centred and a four-digit one, already fitted, is unchanged.
        let page_pad = 6.0 + ((page_box - 14.0 - 9.1 * digits) / 2.0).max(0.0);
        let (numbering_as_printed, numbering_by_position) = held.numbering_choices();
        // The remembered zoom, which is what the presets tick against, and
        // what is actually on screen, which is where the stepper starts. In a
        // fit mode those are different numbers — see [`Viewer::zoom_percent`].
        let zoom_now = held.layout.zoom * 100.0;
        Bar {
            empty: held.empty(),
            tabbed: held.tabbed,
            sidebar_open: held.sidebar_open,
            find_open: held.find_open,
            bar_tight: held.window_width <= 1200.0,
            menu: held.menu,
            menu_reach: (held.window_height - 62.0).max(120.0),
            recents: if held.menu == Some(Menu::Open) {
                held.open_recents.clone()
            } else {
                Vec::new()
            },
            shelf_name: held.store.title().to_string(),
            typing_page: held.typing_page,
            page_field,
            page_box,
            page_pad,
            own_numbering: held.has_own_numbering(),
            pages_text: held.pages_text(),
            numbering_printed: held.numbering_printed(),
            numbering_as_printed,
            numbering_by_position,
            fit: held.layout.fit,
            zoom: match held.layout.fit {
                _ if held.as_text() => format!("{:.0}%", held.zoom_percent()),
                Fit::Width => "Fit width".to_string(),
                Fit::Page => "Fit page".to_string(),
                Fit::Actual => format!("{:.0}%", held.layout.zoom * 100.0),
            },
            zoom_now,
            // Whole percent, as the zoom notice says it: a pinch leaves
            // fractions nobody asked to read.
            shown_percent: held.zoom_percent().round(),
            // "Actual size" is a fit mode *and* a zoom of 1, so it is ticked
            // only when both are true.
            actual_100: held.layout.fit == Fit::Actual && (zoom_now - 100.0).abs() < 0.5,
            reading_line: held.reading_line_on(),
            as_text: held.as_text().then(|| held.text_style()),
            theme_name: held.theme_name(),
            theme_rows: seldom.theme_rows.clone(),
            theme_index: held.store.theme_index(),
            worn_built_in: held.store.theme().built_in,
            dark_now: held.store.dark_now(),
            following: held.store.flag("follow_system_theme"),
            unfollowable: held.store.outside().is_none(),
            toolbar_set: held.toolbar,
            full_screen: held.full_screen,
            scroll_mode: held.layout.mode,
            spread: held.layout.spread,
            page_pill: held.page_pill(),
            ink: crate::palette::hex(wearing.muted()),
            ink_on: crate::palette::hex(wearing.accent),
            faint: crate::palette::hex(wearing.faint()),
            bar_vars: crate::styles::variables(&on_bar),
            bar_ink: crate::palette::hex(on_bar.muted()),
            bar_ink_on: crate::palette::hex(on_bar.accent),
            danger: crate::palette::hex(on_bar.negative()),
            menu_vars: crate::styles::variables(&wearing),
            key_open,
            key_new_window,
            key_new_tab,
            key_mark,
            key_print,
            key_fit_width,
            key_fit_page,
            key_actual,
            key_dark,
            key_toolbar,
            key_fullscreen,
            key_present,
            key_settings,
            key_help,
            key_rotate_left,
            key_rotate_right,
            key_as_text,
            document: (held.menu == Some(Menu::Document))
                .then(|| super::menus::DocumentFacts::of(held, None)),
        }
    }
}

#[component]
pub(super) fn Toolbar(
    viewer: Signal<Viewer>,
    frame: Frame,
    pick: Pick,
    printer: Printer,
    reveal: Reveal,
    clip: Clip,
) -> Element {
    crate::stats::add(&crate::stats::TOOLBAR_RENDERS, 1);
    // The cheap memo runs on every write and changes seldom; the dear one
    // reads it, and the viewer without subscribing, so it runs only then.
    let rare = use_memo(move || {
        let held = viewer.read();
        (held.store.themes_rev(), held.keys_rev)
    });
    let seldom = use_memo(move || {
        rare.read();
        Seldom::of(&viewer.peek())
    });
    let bar = use_memo(move || Bar::of(&viewer.read(), &seldom.read()));
    let Bar {
        empty,
        tabbed,
        sidebar_open,
        find_open,
        bar_tight,
        menu,
        menu_reach,
        recents,
        shelf_name,
        typing_page,
        page_field,
        page_box,
        page_pad,
        own_numbering,
        pages_text,
        numbering_printed,
        numbering_as_printed,
        numbering_by_position,
        fit,
        zoom,
        zoom_now,
        shown_percent,
        actual_100,
        reading_line,
        as_text,
        theme_name,
        theme_rows,
        theme_index,
        worn_built_in,
        dark_now,
        following,
        unfollowable,
        toolbar_set,
        full_screen,
        scroll_mode,
        spread,
        page_pill,
        ink,
        ink_on,
        faint,
        danger,
        bar_vars,
        bar_ink,
        bar_ink_on,
        menu_vars,
        key_open,
        key_new_window,
        key_new_tab,
        key_mark,
        key_print,
        key_fit_width,
        key_fit_page,
        key_actual,
        key_dark,
        key_toolbar,
        key_fullscreen,
        key_present,
        key_settings,
        key_help,
        key_rotate_left,
        key_rotate_right,
        key_as_text,
        document,
    } = bar();
    // The window, for the two switches in the Settings menu that ask it to go
    // full screen.
    let full_screen_frame = frame.clone();
    let full_screen_label_frame = frame.clone();

    rsx! {
        div { class: if empty { "toolbar empty" } else { "toolbar" }, style: "{bar_vars}",
            // **Everything in this bar that is about a document is gone when
            // there is none**. What is left is what is still true of an empty
            // window: how to put something in it, and what it looks like.
            //
            // **Three groups, and the middle one is why.** A flat row with a
            // spacer would put the page readout wherever the row ran out of
            // chips, which is the far right. `.bar-left` gives way because a
            // title has somewhere to shrink to, `.bar-center` never gives way,
            // and `.bar-right` grows against the left so the two sides share
            // the slack.
            div { class: "bar-group bar-left",
                if !empty {
                button {
                    // Not `.sidebar`, which is the panel itself: a selector
                    // that matches the button *and* the thing the button
                    // opens is a test that cannot tell them apart.
                    class: if sidebar_open { "chip contents on" } else { "chip contents" },
                    // A name for when it is folded to its symbol: Blitz draws no
                    // tooltip, so `title` names nothing. The same on each chip
                    // below that folds.
                    "aria-label": "Sidebar",
                    // The sidebar button closes the find bar for the same
                    // reason the menus do — see `show_menu`. The *keyboard*
                    // action does not: a shortcut
                    // asked for the panel and said nothing about the
                    // search. A panel the search borrowed goes down with
                    // the bar, which is the whole of what this press asked.
                    onclick: move |_| {
                        let mut viewer = viewer.write();
                        let borrowed = viewer.results_borrowed;
                        viewer.close_find();
                        if !borrowed {
                            viewer.toggle_sidebar();
                        }
                    },
                    Icon { name: "contents", stroke: if sidebar_open { bar_ink_on.clone() } else { bar_ink.clone() } }
                    span { class: "chip-label", "Sidebar" }
                }
                }
                // **The way to another document, which is not the same
                // question as what can be done with this one.** The picker,
                // a second window and the shelf all answer "open
                // something"; a mark, a highlight and a print belong to the
                // document already on screen. Both hanging off the title
                // would mean a menu opened by pressing the name of the paper you
                // are reading, four of whose items are about papers you are
                // not.
                //
                // **Every menu hangs inside an anchor of its own, and that
                // is the whole of where a menu appears.** An absolutely
                // positioned child of a `position: relative` wrapper needs
                // no measurement, and the engine keeps it in step, as a
                // single layer pinned to the toolbar's ends would not. Out of
                // the flow, so the 46px row stays 46px whatever hangs off
                // it.
                div { class: "anchor",
                    button {
                        class: if menu == Some(Menu::Open) { "chip open on" } else { "chip open" },
                        "aria-label": "Open",
                        onmousedown: move |event| event.stop_propagation(),
                        onclick: move |_| viewer.write().show_menu(Menu::Open),
                        Icon {
                            name: "folder",
                            stroke: if menu == Some(Menu::Open) { bar_ink_on.clone() } else { bar_ink.clone() },
                        }
                        span { class: "chip-label", "Open…" }
                    }
                    if menu == Some(Menu::Open) {
                        div { class: "menu open", style: "{menu_vars}", role: "menu", "aria-label": "Open",
                            style: "max-height: {menu_reach}px;",
                            // A press inside a menu is not a press outside it: the root
                            // puts the menu away, and the item's own click comes after
                            // the press.
                            onmousedown: move |event| event.stop_propagation(),
                            button {
                                class: "menu-item",
                                "data-item": "open",
                                onclick: {
                                    let pick = pick.clone();
                                    move |_| {
                                        viewer.write().close_menu();
                                        pick.ask(Opening::Here);
                                    }
                                },
                                Icon { name: "folder", stroke: ink.clone() }
                                span { class: "menu-label", "Open document…" }
                                span { class: "menu-key", "{key_open}" }
                            }
                            if cfg!(target_os = "macos") {
                                button {
                                    class: "menu-item",
                                    "data-item": "open-in-tab",
                                    onclick: {
                                        let pick = pick.clone();
                                        move |_| {
                                            viewer.write().close_menu();
                                            pick.ask(Opening::InTab);
                                        }
                                    },
                                    Icon { name: "tab", stroke: ink.clone() }
                                    span { class: "menu-label", "Open document in new tab…" }
                                }
                            }
                            // The two-documents-at-once route in one step:
                            // pick the second and it arrives beside the
                            // first rather than on top of it. A menu item
                            // and not a key.
                            button {
                                class: "menu-item",
                                "data-item": "open-beside",
                                onclick: {
                                    let pick = pick.clone();
                                    move |_| {
                                        viewer.write().close_menu();
                                        pick.ask(Opening::Beside);
                                    }
                                },
                                Icon { name: "windows", stroke: ink.clone() }
                                span { class: "menu-label", "Open document in new window…" }
                            }
                            // **A new tab, asked for.** macOS would turn a
                            // new window into a tab of its own accord while
                            // the app is full screen, which
                            // is a good thing to be able to ask for and a
                            // bad thing to be given — so it is switched
                            // off (see `tabs.rs`) and said here instead.
                            // macOS alone has tabs, so the item is there
                            // alone.
                            if cfg!(target_os = "macos") {
                                button {
                                    class: "menu-item",
                                    "data-item": "new-tab",
                                    onclick: {
                                        let frame = frame.clone();
                                        move |_| {
                                            viewer.write().close_menu();
                                            frame.ask(Ask::NewTab);
                                        }
                                    },
                                    Icon { name: "tabPlus", stroke: ink.clone() }
                                    span { class: "menu-label", "New tab" }
                                    span { class: "menu-key", "{key_new_tab}" }
                                }
                            }
                            button {
                                class: "menu-item",
                                onclick: {
                                    let frame = frame.clone();
                                    move |_| {
                                        viewer.write().close_menu();
                                        frame.ask(Ask::NewWindow);
                                    }
                                },
                                Icon { name: "windowPlus", stroke: ink.clone() }
                                span { class: "menu-label", "New window" }
                                span { class: "menu-key", "{key_new_window}" }
                            }
                            // Pages from several files arranged into one: the
                            // page organiser with nothing in it. Here and not
                            // under the document, since it needs no document.
                            button {
                                class: "menu-item",
                                "data-item": "combine",
                                onclick: move |_| viewer.write().combine_files(),
                                Icon { name: "pages", stroke: ink.clone() }
                                span { class: "menu-label", "Combine or split files…" }
                            }
                            // And the shelf, which is the same list the
                            // start screen shows. It is here for the reader
                            // who has a document open: the start screen is
                            // unreachable without first putting that one
                            // down.
                            if !recents.is_empty() {
                                div { class: "menu-rule" }
                                div { class: "menu-section", "Recently read" }
                                for entry in recents.iter().cloned() {
                                    button {
                                        key: "{entry.path}",
                                        class: "menu-item",
                                        "data-item": "recent",
                                        onclick: {
                                            let path = entry.path.clone();
                                            move |_| {
                                                viewer.write().close_menu();
                                                viewer.write().open_here(&path);
                                            }
                                        },
                                        // The middle button opens it
                                        // beside this one, a tab or a
                                        // window as "Open documents in
                                        // tabs" says. On the release, as
                                        // a browser's middle click is;
                                        // Blitz makes no `auxclick`.
                                        onmouseup: {
                                            let frame = frame.clone();
                                            let path = entry.path.clone();
                                            move |event: MouseEvent| {
                                                if event.trigger_button() != Some(dioxus::html::input_data::MouseButton::Auxiliary) {
                                                    return;
                                                }
                                                event.stop_propagation();
                                                viewer.write().close_menu();
                                                frame.ask(Ask::SendOn(path.clone()));
                                            }
                                        },
                                        // A drawing, quieter than the
                                        // ones above the rule, so the
                                        // section reads as a shelf rather
                                        // than as four more commands. One
                                        // drawing and not two: a second
                                        // icon would say the same thing
                                        // about the same file.
                                        Icon { name: "document", stroke: faint.clone() }
                                        span { class: "menu-label", "{entry.title}" }
                                        span { class: "menu-key", "p. {entry.label}" }
                                    }
                                }
                                div { class: "menu-rule" }
                                button {
                                    class: "menu-item",
                                    "data-item": "clear-recents",
                                    onclick: move |_| viewer.write().ask_clear_recents(),
                                    Icon { name: "trash", stroke: ink.clone() }
                                    span { class: "menu-label", "Clear recently read" }
                                }
                            }
                        }
                    }
                }
                // The two window verbs, in the bar only while there is
                // nothing else in it: a window with a document has better
                // things to spend the room on, and one with none has ⌘N
                // and ⌘W and no way of knowing it.
                if empty {
                button {
                    class: "chip new-window",
                    "aria-label": "New window",
                    onclick: {
                        let frame = frame.clone();
                        move |_| frame.ask(Ask::NewWindow)
                    },
                    Icon { name: "windowPlus", stroke: bar_ink.clone() }
                    span { class: "chip-label", "New window" }
                }
                button {
                    class: "chip close-window",
                    "aria-label": if tabbed { "Close tab" } else { "Close window" },
                    onclick: {
                        let frame = frame.clone();
                        move |_| frame.ask(Ask::Close)
                    },
                    Icon { name: "close", stroke: bar_ink.clone(), class: "rest" }
                    Icon { name: "close", stroke: danger.clone(), class: "hot" }
                    span { class: "chip-label", if tabbed { "Close tab" } else { "Close window" } }
                }
                }
                if !empty {
                // The one place a document can be put down without the
                // window going with it. A button rather than a menu item: a reader looking
                // for how to put a document down does not look inside a
                // menu named after the document. In one tab of several the
                // tab goes with it: an empty tab beside full ones is a step
                // to undo, and ⌘T is there for a start screen.
                button {
                    class: "chip close-doc",
                    "aria-label": "Close file",
                    "data-item": "close-document",
                    onclick: {
                        let frame = frame.clone();
                        move |_| {
                            viewer.write().close_menu();
                            if viewer.read().tabs.get() {
                                if viewer.write().may_put_down(Going::Leave(Ask::Close)) {
                                    frame.ask(Ask::Close);
                                }
                                return;
                            }
                            viewer.write().close_document();
                            // A write still going into the document keeps
                            // it open, and then the window is not empty.
                            if !viewer.read().empty() {
                                return;
                            }
                            // The desk, the restore list and the document
                            // watch all belong to the process, and an
                            // empty path is how this window says it is
                            // showing none. See [`Ask::Showing`].
                            frame.ask(Ask::Showing {
                                path: String::new(),
                                title: String::new(),
                            });
                        }
                    },
                    Icon { name: "closeDocument", stroke: bar_ink.clone(), class: "rest" }
                    Icon { name: "closeDocument", stroke: danger.clone(), class: "hot" }
                    span { class: "chip-label", "Close file" }
                }
                // What the document is called — its own `/Title` where
                // that is worth having and the file's name where it is not,
                // see `store::worth_calling` — and the button its menu
                // hangs off.
                // The extra air in front of the name lives on
                // the anchor rather than on the button, so that the menu
                // still comes down flush with the button it belongs to.
                div { class: "anchor titled",
                    button {
                        class: if menu == Some(Menu::Document) { "chip title on" } else { "chip title" },
                        onmousedown: move |event| event.stop_propagation(),
                        onclick: move |_| viewer.write().show_menu(Menu::Document),
                        // A document in front of the name, so that the
                        // name reads as a button, as the other buttons
                        // do. In a window too narrow for the name, the
                        // button folds to this symbol and the arrow.
                        Icon { name: "document", stroke: if menu == Some(Menu::Document) { bar_ink_on.clone() } else { bar_ink.clone() }, class: "title-icon" }
                        span { class: "title-name", "{shelf_name}" }
                        // The chevron says that the name opens a menu.
                        Icon { name: "down", stroke: if menu == Some(Menu::Document) { bar_ink_on.clone() } else { bar_ink.clone() }, class: "title-chevron" }
                    }
                    if menu == Some(Menu::Document) {
                        div { class: "menu document", style: "{menu_vars}", role: "menu", "aria-label": "Document",
                            onmousedown: move |event| event.stop_propagation(),
                            if let Some(facts) = &document {
                                div {
                                    class: if menu_reach < menus::document_menu_height(facts) { "menu-rows cut" } else { "menu-rows" },
                                    // Less the menu's own padding and border.
                                    style: "max-height: {menu_reach - 14.0}px;",
                                    {document_items(viewer, &reveal, &printer, &clip, &ink, &key_mark, &key_print, None, facts)}
                                    if menu_reach < menus::document_menu_height(facts) {
                                        div { class: "menu-rows-end" }
                                    }
                                }
                            }
                        }
                    }
                }
                }
            }
            // The middle of the bar, and the only thing in it: where you
            // are, with a step either side. A page is turned by a key or
            // by scrolling far more often than by pressing an arrow, but
            // the pair is what makes the number between them read as a
            // control rather than a readout.
            div { class: "bar-group bar-center",
                if !empty {
                button {
                    class: "chip page-previous",
                    "aria-label": "Previous page",
                    onclick: move |_| viewer.write().previous_page(),
                    Icon { name: "up", stroke: bar_ink.clone() }
                }
                // The page field, which is a field rather than a readout
                // because stepping is fine for nudging and
                // hopeless for arriving, and a reader with a citation in
                // front of them has a number to type. What it shows is the
                // page's *label* — see [`Viewer::label`].
                // **The box is the width of the number in it, and that is a
                // workaround wearing a design's clothes.** `text-align:
                // center` on an input does nothing in Blitz:
                // `create_text_editor` never gives parley an alignment and
                // calls `editor.set_width(None)`, so there is no box to
                // align within. Making the box fit its contents is the
                // available answer and the better one — the field grows as
                // digits are typed. The button and the field take the same
                // width, so opening the field moves nothing.
                div { class: "pill",
                    // **A readout that becomes a field, rather than a field
                    // that is always one** — Blitz's focus rule decides it,
                    // not taste. The keyboard goes to the innermost element
                    // asking for it, so a field always in the toolbar either
                    // always asks (and every keystroke goes into it) or stops
                    // asking while still holding the focus, which is the same
                    // dead keyboard. The find bar's field *stops existing*
                    // when the bar closes; this is that, borrowed.
                    if typing_page {
                    input {
                        class: "page-field",
                        style: "width: {page_box}px; padding-left: {page_pad}px;",
                        r#type: "text",
                        value: "{page_field}",
                        // Not the root's business: see its `onmousedown`.
                        onmousedown: move |event| event.stop_propagation(),
                        "aria-label": "Go to page",
                        "data-keyboard": "goto",
                        // Arrives with the number selected, so typing
                        // replaces it. See [`place_carets`].
                        "data-caret": "all",
                        onmounted: move |event| {
                            let node = event.data();
                            let task = node.set_focus(true);
                            spawn(async move { let _ = task.await; });
                        },
                        oninput: move |event| viewer.write().type_page(&event.value()),
                        // As the find field: a plain key typed here would
                        // otherwise bubble to the root and scroll the
                        // document. See [`field_keeps`].
                        onkeydown: move |event| {
                            match event.key() {
                                Key::Enter => {
                                    event.stop_propagation();
                                    viewer.write().commit_page();
                                }
                                // **A menu is outermost and this field owns
                                // the keyboard.** The keyboard belongs to the
                                // innermost element asking, so
                                // a field that has it must defer to the menu
                                // itself. `Action::Dismiss` is the same list
                                // for when no field has the keyboard.
                                Key::Escape => {
                                    event.stop_propagation();
                                    if !viewer.write().close_menu() {
                                        viewer.write().cancel_page();
                                    }
                                }
                                _ => field_keeps(&event),
                            }
                        },
                    }
                    } else {
                    button {
                        class: "page-now",
                        style: "width: {page_box}px;",
                        "aria-label": "Page {page_field}. Go to another page",
                        onclick: move |_| viewer.write().open_page_field(),
                        "{page_field}"
                    }
                    }
                    // **The count is a menu where the document numbers
                    // itself.** "407 of 425" and "1 of 19" are both true of
                    // an offprint, and which a reader wants depends on
                    // whether they hold a citation or a thumb: the choice
                    // hangs off the count, which is the thing it changes.
                    if own_numbering {
                        div { class: "anchor",
                            button {
                                class: if menu == Some(Menu::Numbering) { "of choice on" } else { "of choice" },
                                "aria-label": "Page numbers",
                                onmousedown: move |event| event.stop_propagation(),
                                onclick: move |_| viewer.write().show_menu(Menu::Numbering),
                                "of {pages_text}"
                            }
                            if menu == Some(Menu::Numbering) {
                                div { class: "menu numbering", style: "{menu_vars}", role: "menu", "aria-label": "Page numbers",
                                    onmousedown: move |event| event.stop_propagation(),
                                    div { class: "menu-section", "Page numbers" }
                                    button {
                                        class: if numbering_printed { "menu-item on" } else { "menu-item" },
                                        onclick: move |_| { viewer.write().set_page_numbering(true); viewer.write().close_menu(); },
                                        Tick { on: numbering_printed, stroke: ink_on.clone() }
                                        span { class: "menu-label", "{numbering_as_printed}" }
                                        span { class: "menu-key", "As printed" }
                                    }
                                    button {
                                        class: if !numbering_printed { "menu-item on" } else { "menu-item" },
                                        onclick: move |_| { viewer.write().set_page_numbering(false); viewer.write().close_menu(); },
                                        Tick { on: !numbering_printed, stroke: ink_on.clone() }
                                        span { class: "menu-label", "{numbering_by_position}" }
                                        span { class: "menu-key", "Count from 1" }
                                    }
                                }
                            }
                        }
                    } else {
                        span { class: "of", "of {pages_text}" }
                    }
                }
                button {
                    class: "chip page-next",
                    "aria-label": "Next page",
                    onclick: move |_| viewer.write().next_page(),
                    Icon { name: "down", stroke: bar_ink.clone() }
                }
                }
            }
            div { class: "bar-group bar-right",
                if !empty {
                // The search button: a shortcut is not a way in for
                // somebody who does not already know it is there.
                // A second click puts the card away, as it does a menu.
                div { class: "anchor",
                    button {
                        class: if find_open { "chip find on" } else { "chip find" },
                        "aria-label": "Search",
                        onclick: move |_| {
                            if viewer.read().find_open {
                                viewer.write().close_find();
                            } else {
                                let token = viewer.write().open_find();
                                rescan(viewer, token);
                            }
                        },
                        Icon { name: "search", stroke: if find_open { bar_ink_on.clone() } else { bar_ink.clone() } }
                        span { class: "chip-label", "Search" }
                    }
                    if find_open && !bar_tight {
                        FindCard { viewer, place: "top: calc(100% + 8px); left: 0;", on_bar: true }
                    }
                }
                // **Left and Right, in the bar** and never behind a menu:
                // turning a page that came in sideways is one press, free,
                // which is a point about this reader — Acrobat Reader
                // meets the same wish with a paywall.
                if as_text.is_none() {
                button {
                    class: "chip rotate-left",
                    "aria-label": "Turn the page left",
                    title: "Turn the page left — {key_rotate_left}",
                    onclick: move |_| viewer.write().rotate(-1),
                    Icon { name: "rotateLeft", stroke: bar_ink.clone() }
                    span { class: "chip-label", "Left" }
                }
                button {
                    class: "chip rotate-right",
                    "aria-label": "Turn the page right",
                    title: "Turn the page right — {key_rotate_right}",
                    onclick: move |_| viewer.write().rotate(1),
                    Icon { name: "rotateRight", stroke: bar_ink.clone() }
                    span { class: "chip-label", "Right" }
                }
                }
                // The one switch between the pages and the document as text.
                button {
                    class: if as_text.is_some() { "chip as-text on" } else { "chip as-text" },
                    "aria-label": "Reflow",
                    "aria-pressed": "{as_text.is_some()}",
                    title: if as_text.is_some() { "Show the pages again — {key_as_text}" } else { "Reflow the document into one column — {key_as_text}" },
                    onclick: {
                        let on = as_text.is_none();
                        move |_| viewer.write().show_as_text(on)
                    },
                    Icon { name: "text", stroke: if as_text.is_some() { bar_ink_on.clone() } else { bar_ink.clone() } }
                    span { class: "chip-label", "Reflow" }
                }
                }
                if !empty {
                // The chip *says* what is in force, which is how the harness
                // and a reader both read it, and clicking shows the choices
                // rather than stepping to the next.
                //
                // Three in one sunk group, minus left and plus right. Three
                // quiet words in a row of quiet words read as three more
                // labels; a stepper with the readout between its ends reads as
                // one control, from the same three elements.
                div { class: "zoom-group",
                    button {
                        class: "chip zoom-out",
                        "aria-label": "Zoom out",
                        onclick: move |_| viewer.write().zoom(false),
                        Icon { name: "minus", stroke: bar_ink.clone() }
                    }
                    div { class: "anchor",
                        button {
                            class: if menu == Some(Menu::View) { "chip fit on" } else { "chip fit" },
                            onmousedown: move |event| event.stop_propagation(),
                            onclick: move |_| viewer.write().show_menu(Menu::View),
                            "{zoom}"
                        }
                        if let (Some(style), Some(Menu::View)) = (&as_text, menu) {
                            div { class: "menu view text-view", style: "{menu_vars}", role: "menu", "aria-label": "Reflow",
                                style: "max-height: {menu_reach}px;",
                                onmousedown: move |event| event.stop_propagation(),
                                // The sheet as it is, larger or smaller.
                                // Below it is what sets the lines anew.
                                div { class: "menu-row",
                                    label { class: "menu-row-text",
                                        span { class: "menu-row-label", "Zoom to" }
                                    }
                                    crate::prefs::Stepper {
                                        label: "Zoom to",
                                        value: shown_percent,
                                        min: 25.0,
                                        max: 600.0,
                                        step: 25.0,
                                        unit: "%".to_string(),
                                        live: false,
                                        arrive: true,
                                        onchange: move |value: f64| viewer.write().set_text_zoom(value / 100.0),
                                    }
                                }
                                div { class: "menu-rule" }
                                for (label, key, value, (min, max), step, unit) in [
                                    ("Text size", "text_size", style.size, super::text::TEXT_SIZES, 1.0, "px"),
                                    ("Line spacing", "text_spacing", style.spacing, super::text::TEXT_SPACINGS, 0.1, "×"),
                                    ("Column width", "text_width", viewer.peek().store.number("text_width"), super::text::TEXT_WIDTHS, 40.0, "px"),
                                ] {
                                    div { key: "{key}", class: "menu-row",
                                        label { class: "menu-row-text",
                                            span { class: "menu-row-label", "{label}" }
                                        }
                                        crate::prefs::Stepper {
                                            label, value, min, max, step,
                                            unit: unit.to_string(),
                                            live: false,
                                            onchange: move |value: f64| viewer.write().set_text_setting(key, json!(value)),
                                        }
                                    }
                                }
                                div { class: "menu-row",
                                    label { class: "menu-row-text",
                                        onclick: {
                                            let on = !style.justified;
                                            move |_| viewer.write().set_text_setting("text_justified", json!(on))
                                        },
                                        span { class: "menu-row-label", "Justify text" }
                                    }
                                    crate::prefs::Toggle {
                                        label: "Justify text",
                                        on: style.justified,
                                        onchange: move |on: bool| viewer.write().set_text_setting("text_justified", json!(on)),
                                    }
                                }
                                div { class: "menu-rule" }
                                button {
                                    class: "menu-item choose-font",
                                    onclick: move |_| viewer.write().choose_font(),
                                    span { class: "menu-tick" }
                                    span { class: "menu-label", "Font…" }
                                }
                                ReadingItems { viewer, reading_line, stroke: ink_on.clone() }
                            }
                        } else if menu == Some(Menu::View) {
                            div { class: "menu view", style: "{menu_vars}", role: "menu", "aria-label": "View",
                                style: "max-height: {menu_reach}px;",
                                // A press inside a menu is not a press outside it: the root
                                // puts the menu away, and the item's own click comes after
                                // the press.
                                onmousedown: move |event| event.stop_propagation(),
                                // **A number to type, the fits and the
                                // presets.** Spread is in the Settings menu
                                // and rotation is two buttons in the bar,
                                // since neither is what a reader pressing
                                // the zoom is asking about.
                                //
                                // Nothing in here puts the menu away: a zoom
                                // is something you try on, like a theme.
                                //
                                // The sizes the presets do not name, first,
                                // and holding the keyboard: a click on the
                                // zoom and a number typed is the zoom. It
                                // starts from what is on the screen rather
                                // than the remembered zoom: in a fit mode
                                // those differ, and the one being looked at
                                // is the one to type over.
                                div { class: "menu-row",
                                    label { class: "menu-row-text",
                                        span { class: "menu-row-label", "Zoom to" }
                                    }
                                    crate::prefs::Stepper {
                                        label: "Zoom to",
                                        value: shown_percent,
                                        min: 25.0,
                                        max: 600.0,
                                        step: 25.0,
                                        unit: "%".to_string(),
                                        // Applied once it is typed out rather
                                        // than on the way: 150 passes through
                                        // 1 and 15, and each is a relayout.
                                        live: false,
                                        arrive: true,
                                        onchange: move |value: f64| viewer.write().set_zoom(value / 100.0),
                                    }
                                }
                                div { class: "menu-rule" }
                                button {
                                    class: if fit == Fit::Width { "menu-item on" } else { "menu-item" },
                                    onclick: move |_| viewer.write().set_fit(Fit::Width),
                                    Tick { on: fit == Fit::Width, stroke: ink_on.clone() }
                                    span { class: "menu-label", "Fit width" }
                                    span { class: "menu-key", "{key_fit_width}" }
                                }
                                button {
                                    class: if fit == Fit::Page { "menu-item on" } else { "menu-item" },
                                    onclick: move |_| viewer.write().set_fit(Fit::Page),
                                    Tick { on: fit == Fit::Page, stroke: ink_on.clone() }
                                    span { class: "menu-label", "Fit page" }
                                    span { class: "menu-key", "{key_fit_page}" }
                                }
                                button {
                                    class: if actual_100 { "menu-item on" } else { "menu-item" },
                                    onclick: move |_| viewer.write().actual_size(),
                                    Tick { on: actual_100, stroke: ink_on.clone() }
                                    span { class: "menu-label", "Actual size" }
                                    span { class: "menu-key", "{key_actual}" }
                                }
                                div { class: "menu-rule" }
                                for percent in [50.0_f64, 75.0, 100.0, 125.0, 150.0, 175.0, 200.0, 300.0] {
                                    {
                                        let on = fit == Fit::Actual && (zoom_now - percent).abs() < 0.5;
                                        rsx! {
                                            button {
                                                key: "{percent}",
                                                class: if on { "menu-item on" } else { "menu-item" },
                                                onclick: move |_| viewer.write().set_zoom(percent / 100.0),
                                                Tick { on, stroke: ink_on.clone() }
                                                span { class: "menu-label", "{percent:.0}%" }
                                            }
                                        }
                                    }
                                }
                                div { class: "menu-rule" }
                                ReadingItems { viewer, reading_line, stroke: ink_on.clone() }
                            }
                        }
                    }
                    button {
                        class: "chip zoom-in",
                        "aria-label": "Zoom in",
                        onclick: move |_| viewer.write().zoom(true),
                        Icon { name: "plus", stroke: bar_ink.clone() }
                    }
                }
                }
                div { class: "anchor",
                    button {
                        class: if menu == Some(Menu::Theme) { "chip theme on" } else { "chip theme" },
                        "aria-label": "Theme",
                        onmousedown: move |event| event.stop_propagation(),
                        onclick: move |_| viewer.write().show_menu(Menu::Theme),
                        // **"Theme", not the theme's name**: a button says
                        // what pressing it does, and the theme in force is a
                        // tick in the menu where the fourteen are. The
                        // harness reads it off `data-theme` instead, which
                        // is not a label anybody has to look at.
                        "data-theme": "{theme_name}",
                        Icon { name: "theme", stroke: if menu == Some(Menu::Theme) { bar_ink_on.clone() } else { bar_ink.clone() } }
                        span { class: "chip-label", "Theme" }
                    }
                    if menu == Some(Menu::Theme) {
                        div { class: "menu theme", style: "{menu_vars}", role: "menu", "aria-label": "Theme",
                            style: "max-height: {menu_reach}px;",
                            // A press inside a menu is not a press outside it: the root
                            // puts the menu away, and the item's own click comes after
                            // the press.
                            onmousedown: move |event| event.stop_propagation(),
                            // **The two switches above the list.** Dark mode
                            // is a move between the pair the reader chose and
                            // following the machine does it for them, so both
                            // belong where the themes are rather than a
                            // window away on the Appearance page.
                            div { class: "menu-row",
                                label { class: "menu-row-text",
                                    onclick: move |_| viewer.write().set_dark(!dark_now),
                                    span { class: "menu-row-label", "Dark mode" }
                                    span { class: "menu-row-note", "{key_dark}" }
                                }
                                crate::prefs::Toggle {
                                    label: "Dark mode",
                                    on: dark_now,
                                    onchange: move |on: bool| viewer.write().set_dark(on),
                                }
                            }
                            div { class: "menu-row",
                                label { class: "menu-row-text",
                                    onclick: move |_| viewer.write().set_follow_system(!following),
                                    span { class: "menu-row-label", "Follow the system" }
                                    if unfollowable {
                                        span { class: "menu-row-note", "The system reports no appearance." }
                                    }
                                }
                                crate::prefs::Toggle {
                                    label: "Follow the system",
                                    on: following,
                                    onchange: move |on: bool| viewer.write().set_follow_system(on),
                                }
                            }
                            div { class: "menu-rule" }
                            // **Only the list of themes scrolls.** The
                            // switches above it and the actions below it
                            // stay in view however many themes there are.
                            // The reader's own themes come first, because
                            // they are the ones somebody chose to make. The
                            // built-in themes follow under Light and Dark, in
                            // the order of `themes/order`.
                            // Nothing in here that only changes an
                            // appearance puts the menu away: a theme is
                            // something you try on, so the tick moves and
                            // the list stays.
                            // See `.scroll-clip` in `styles.rs`.
                            div { class: "scroll-clip",
                                div { class: "theme-list",
                                    {
                                        let ink_on = ink_on.clone();
                                        let row = move |(index, ThemeRow { name, ink, paper, printed, .. }): (usize, ThemeRow)| {
                                            let worn = index == theme_index;
                                            rsx! {
                                                button {
                                                    key: "{index}:{name}",
                                                    class: if worn { "menu-item on" } else { "menu-item" },
                                                    // The list opens scrolled to the theme in use.
                                                    "data-reveal": worn.then_some("current"),
                                                    onclick: move |_| viewer.write().set_theme(index),
                                                    Tick { on: worn, stroke: ink_on.clone() }
                                                    // A letter in the theme's own
                                                    // colours, read through
                                                    // `palette`: a swatch that
                                                    // hands a raw string to CSS
                                                    // shows a colour the renderer
                                                    // cannot read.
                                                    span {
                                                        class: "swatch",
                                                        "aria-hidden": "true",
                                                        style: "background: {paper}; color: {ink};",
                                                        "A"
                                                    }
                                                    span { class: "menu-label", "{name}" }
                                                    // A theme that does not recolour
                                                    // changes only the interface, which
                                                    // the swatch alone does not say.
                                                    if printed {
                                                        span { class: "menu-aside", "As printed" }
                                                    }
                                                }
                                            }
                                        };
                                        let (yours, shipped): (Vec<_>, Vec<_>) =
                                            theme_rows.iter().cloned().enumerate().partition(|(_, theme)| theme.yours);
                                        let (light, dark): (Vec<_>, Vec<_>) =
                                            shipped.into_iter().partition(|(_, theme)| theme.light);
                                        rsx! {
                                            if !yours.is_empty() {
                                                div { class: "menu-section", "Your themes" }
                                                {yours.into_iter().map(row.clone())}
                                            }
                                            div { class: "menu-section", "Light" }
                                            {light.into_iter().map(row.clone())}
                                            div { class: "menu-section", "Dark" }
                                            {dark.into_iter().map(row)}
                                        }
                                    }
                                }
                            }
                            // The three at the foot of the theme menu, and
                            // the whole of the way in to the theme editor
                            // from the bar. A built-in is copied rather than
                            // edited, because a shipped theme is written back
                            // on every run.
                            div { class: "menu-rule" }
                            button {
                                class: "menu-item",
                                "data-item": "new-theme",
                                onclick: move |_| {
                                    viewer.write().close_menu();
                                    viewer.write().begin_theme(None);
                                    viewer.write().show_pane(Pane::Appearance);
                                },
                                span { class: "menu-tick", "" }
                                Icon { name: "plusCircle", stroke: ink.clone() }
                                span { class: "menu-label", "New theme…" }
                            }
                            button {
                                class: "menu-item",
                                "data-item": "edit-theme",
                                onclick: move |_| {
                                    viewer.write().close_menu();
                                    let worn = viewer.read().store.theme().clone();
                                    viewer.write().begin_theme(Some(worn));
                                    viewer.write().show_pane(Pane::Appearance);
                                },
                                span { class: "menu-tick", "" }
                                Icon { name: "edit", stroke: ink.clone() }
                                span { class: "menu-label",
                                    {if worn_built_in {
                                        "Copy this theme…"
                                    } else {
                                        "Edit this theme…"
                                    }}
                                }
                            }
                            if !worn_built_in {
                                button {
                                    class: "menu-item",
                                    "data-item": "delete-theme",
                                    onclick: move |_| {
                                        let worn = viewer.read().store.theme().clone();
                                        viewer.write().ask_delete_theme(worn);
                                    },
                                    span { class: "menu-tick", "" }
                                    Icon { name: "trash", stroke: ink.clone() }
                                    span { class: "menu-label", "Delete this theme" }
                                }
                            }
                            div { class: "menu-rule" }
                            button {
                                class: "menu-item",
                                "data-item": "appearance-settings",
                                onclick: move |_| {
                                    viewer.write().close_menu();
                                    viewer.write().show_pane(Pane::Appearance);
                                },
                                span { class: "menu-tick", "" }
                                Icon { name: "settings", stroke: ink.clone() }
                                span { class: "menu-label", "All appearance settings…" }
                            }
                        }
                    }
                }
                // **The cog opens a menu, not the window**: the switches
                // somebody reaches for while reading, and "All settings…" at
                // the bottom for the rest. Going straight to the window would
                // mean a window over the document for a switch that is one press.
                div { class: "anchor",
                    button {
                        class: if menu == Some(Menu::Settings) { "chip settings on" } else { "chip settings" },
                        "aria-label": "Settings",
                        onmousedown: move |event| event.stop_propagation(),
                        onclick: move |_| viewer.write().show_menu(Menu::Settings),
                        Icon { name: "settings", stroke: if menu == Some(Menu::Settings) { bar_ink_on.clone() } else { bar_ink.clone() } }
                        span { class: "chip-label", "Settings" }
                    }
                    if menu == Some(Menu::Settings) {
                        div { class: "menu settings", style: "{menu_vars}", role: "menu", "aria-label": "Settings",
                            style: "max-height: {menu_reach}px;",
                            onmousedown: move |event| event.stop_propagation(),
                            div { class: "menu-section", "Window" }
                            div { class: "menu-row",
                                label { class: "menu-row-text",
                                    onclick: move |_| {
                                        viewer.write().toggle_toolbar();
                                        viewer.write().close_menu();
                                    },
                                    span { class: "menu-row-label", "Show menu bar" }
                                    span { class: "menu-row-note", "{key_toolbar}" }
                                }
                                // And then leave: this menu hangs off a
                                // button in the toolbar, so turning the
                                // toolbar off leaves it anchored to
                                // nothing.
                                crate::prefs::Toggle {
                                    label: "Show menu bar",
                                    on: toolbar_set,
                                    onchange: move |_| {
                                        viewer.write().toggle_toolbar();
                                        viewer.write().close_menu();
                                    },
                                }
                            }
                            div { class: "menu-row",
                                label { class: "menu-row-text",
                                    onclick: move |_| {
                                        viewer.write().set_full_screen(!full_screen);
                                        full_screen_label_frame.ask(Ask::FullScreen(!full_screen));
                                    },
                                    span { class: "menu-row-label", "Full screen" }
                                    span { class: "menu-row-note", "{key_fullscreen}" }
                                }
                                crate::prefs::Toggle {
                                    label: "Full screen",
                                    on: full_screen,
                                    onchange: move |on: bool| {
                                        viewer.write().set_full_screen(on);
                                        full_screen_frame.ask(Ask::FullScreen(on));
                                    },
                                }
                            }
                            // Presenting, from the one menu somebody looks
                            // in, besides the key and a pane of Settings. A
                            // switch, as it is in Settings
                            // and as full screen above it is — and off
                            // whenever this menu can be seen, presenting
                            // having put the bar away.
                            div { class: "menu-row",
                                label { class: "menu-row-text",
                                    onclick: {
                                        let frame = frame.clone();
                                        move |_| {
                                            viewer.write().close_menu();
                                            let full = viewer.write().present(true);
                                            frame.ask(Ask::FullScreen(full));
                                        }
                                    },
                                    span { class: "menu-row-label", "Presenting" }
                                    span { class: "menu-row-note", "{key_present}" }
                                }
                                crate::prefs::Toggle {
                                    label: "Presenting",
                                    on: false,
                                    onchange: {
                                        let frame = frame.clone();
                                        move |_| {
                                            viewer.write().close_menu();
                                            let full = viewer.write().present(true);
                                            frame.ask(Ask::FullScreen(full));
                                        }
                                    },
                                }
                            }
                            div { class: "menu-rule" }
                            div { class: "menu-section", "Reading" }
                            button {
                                class: if scroll_mode == crate::layout::Mode::Continuous { "menu-item on" } else { "menu-item" },
                                onclick: move |_| {
                                    viewer.write().set_scroll_mode(crate::layout::Mode::Continuous);
                                    viewer.write().close_menu();
                                },
                                Tick { on: scroll_mode == crate::layout::Mode::Continuous, stroke: ink_on.clone() }
                                span { class: "menu-label", "Continuous scrolling" }
                                span { class: "menu-key", "Default" }
                            }
                            button {
                                class: if scroll_mode == crate::layout::Mode::Paged { "menu-item on" } else { "menu-item" },
                                onclick: move |_| {
                                    viewer.write().set_scroll_mode(crate::layout::Mode::Paged);
                                    viewer.write().close_menu();
                                },
                                Tick { on: scroll_mode == crate::layout::Mode::Paged, stroke: ink_on.clone() }
                                span { class: "menu-label", "One page at a time" }
                            }
                            div { class: "menu-rule" }
                            div { class: "menu-section", "Pages side by side" }
                            for (choice, label) in [
                                (crate::layout::Spread::Single, "One page across"),
                                (crate::layout::Spread::Two, "Two pages across"),
                                (crate::layout::Spread::Cover, "Two, cover alone"),
                            ] {
                                button {
                                    class: if spread == choice { "menu-item on" } else { "menu-item" },
                                    onclick: move |_| {
                                        viewer.write().set_spread(choice);
                                        viewer.write().close_menu();
                                    },
                                    Tick { on: spread == choice, stroke: ink_on.clone() }
                                    span { class: "menu-label", "{label}" }
                                }
                            }
                            div { class: "menu-rule" }
                            div { class: "menu-row",
                                label { class: "menu-row-text",
                                    onclick: move |_| viewer.write().set_page_pill(!page_pill),
                                    span { class: "menu-row-label", "Show page number while scrolling" }
                                    span { class: "menu-row-note", "Only when the menu bar is hidden." }
                                }
                                crate::prefs::Toggle {
                                    label: "Show page number while scrolling",
                                    on: page_pill,
                                    onchange: move |on: bool| viewer.write().set_page_pill(on),
                                }
                            }
                            div { class: "menu-rule" }
                            div { class: "menu-section", "Page numbers" }
                            button {
                                class: if numbering_printed { "menu-item on" } else { "menu-item" },
                                onclick: move |_| { viewer.write().set_page_numbering(true); viewer.write().close_menu(); },
                                Tick { on: numbering_printed, stroke: ink_on.clone() }
                                span { class: "menu-label", "As printed on the page" }
                                span { class: "menu-key", "Default" }
                            }
                            button {
                                class: if !numbering_printed { "menu-item on" } else { "menu-item" },
                                onclick: move |_| { viewer.write().set_page_numbering(false); viewer.write().close_menu(); },
                                Tick { on: !numbering_printed, stroke: ink_on.clone() }
                                span { class: "menu-label", "Count from 1" }
                            }
                            div { class: "menu-rule" }
                            button {
                                class: "menu-item",
                                "data-item": "settings",
                                onclick: move |_| {
                                    viewer.write().close_menu();
                                    viewer.write().open_settings();
                                },
                                span { class: "menu-tick", "" }
                                Icon { name: "settings", stroke: ink.clone() }
                                span { class: "menu-label", "All settings…" }
                                span { class: "menu-key", "{key_settings}" }
                            }
                            // The one list of what every key does, which
                            // would otherwise be only F1 — a key nobody who
                            // needs the list knows about.
                            button {
                                class: "menu-item",
                                "data-item": "keyboard",
                                onclick: move |_| {
                                    viewer.write().close_menu();
                                    viewer.write().show_pane(Pane::Keyboard);
                                },
                                span { class: "menu-tick", "" }
                                Icon { name: "keyboard", stroke: ink.clone() }
                                span { class: "menu-label", "Keyboard shortcuts…" }
                                span { class: "menu-key", "{key_help}" }
                            }
                            button {
                                class: "menu-item",
                                "data-item": "about",
                                onclick: move |_| {
                                    viewer.write().close_menu();
                                    viewer.write().show_pane(Pane::About);
                                },
                                span { class: "menu-tick", "" }
                                Icon { name: "info", stroke: ink.clone() }
                                span { class: "menu-label", "About Moonowl…" }
                                span { class: "menu-key", "" }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The search card. **It hangs off the Search chip** by its left edge, the
/// way every other panel in the bar hangs off the button that opens it — the
/// chips to its right are wider than the card. Placed twice: inside the
/// chip's own `.anchor` while the toolbar is up, and at the window's edge
/// when the toolbar is away, or once the chips have lost their words and the
/// card would run out of the window.
///
/// It reads the viewer directly, so it renders on every write while it is
/// up: its count moves as a search runs, and it is up only while one is.
/// What the find bar shows. See [`FindCard`].
#[derive(Clone, Debug, PartialEq)]
struct FindFacts {
    ink: String,
    ink_on: String,
    faint: String,
    danger: String,
    find_query: String,
    find_asked: u32,
    find_count: String,
    /// Whether there is a match to step to. The arrows are dimmed without one.
    found: bool,
    find_options: crate::search::Options,
    highlight_all: bool,
    /// The comment field is inside the pages, and before the find bar in
    /// the document, so the find field stops asking while it is up.
    commenting: bool,
    typing_page: bool,
}

impl FindFacts {
    /// `on_bar` when the card hangs inside the toolbar, which wears the bar's
    /// colours (see [`Palette::on_bars`](crate::palette::Palette::on_bars)).
    fn of(held: &Viewer, on_bar: bool) -> FindFacts {
        let window = held.palette();
        let wearing = if on_bar { window.on_bars() } else { window };
        FindFacts {
            ink: crate::palette::hex(wearing.muted()),
            ink_on: crate::palette::hex(wearing.accent),
            faint: crate::palette::hex(wearing.faint()),
            danger: crate::palette::hex(wearing.negative()),
            find_query: held.find_query.clone(),
            find_asked: held.find_asked,
            find_count: held.find_count(),
            found: held.search.state().total > 0,
            find_options: held.search.options(),
            highlight_all: held.highlight_all,
            commenting: held.commenting.is_some(),
            typing_page: held.typing_page,
        }
    }
}

#[component]
pub(super) fn FindCard(viewer: Signal<Viewer>, place: String, on_bar: bool) -> Element {
    crate::stats::add(&crate::stats::FIND_RENDERS, 1);
    // A memo of what it shows, as the toolbar reads `Bar`: a scroll frame
    // writes the viewer and changes none of this, so it does not render.
    let card = use_memo(move || FindFacts::of(&viewer.read(), on_bar));
    let FindFacts {
        ink,
        ink_on,
        faint,
        danger,
        find_query,
        find_asked,
        find_count,
        found,
        find_options,
        highlight_all,
        commenting,
        typing_page,
    } = card();
    let tick = |on: bool| if on { "boxChecked" } else { "box" };
    rsx! {
        div { class: "find-bar", style: "{place}",
        // The card sits *below* the toolbar, so without this the root's
        // "a press past the bar puts it away" fires on the bar's own
        // switches and Highlight all closes the search it was about to
        // change. Said once here rather than on all eight controls.
        onmousedown: move |event| event.stop_propagation(),
        div { class: "find-row",
            span { class: "find-icon", Icon { name: "search", stroke: faint.clone() } }
            input {
                class: "find-field",
                r#type: "text",
                value: "{find_query}",
                // Selected, every time ⌘F is pressed, so that
                // typing replaces it. See [`place_carets`].
                "data-caret": "all {find_asked}",
                placeholder: "Search this document",
                "aria-label": "Search this document",
                // While the bar is up, this is the element that wants
                // the keyboard, inside the one that otherwise does —
                // which is what makes `give_keyboard_back`'s rule "the
                // innermost one asking".
                //
                // Unless the page field is up: the two are siblings, so
                // "innermost" cannot separate them and document order
                // would hand ⌥⌘G's field to the find bar. Two fields
                // never both ask.
                "data-keyboard": if typing_page || commenting { None } else { Some("find") },
                onmounted: move |event| {
                    let node = event.data();
                    let task = node.set_focus(true);
                    spawn(async move { let _ = task.await; });
                },
                oninput: move |event| {
                    let typed = event.value();
                    let token = viewer.write().find(&typed);
                    rescan(viewer, token);
                },
                // Every key typed here also bubbles to the root, which
                // turns keys into actions — so without this, typing
                // "just" into the field scrolls the document four times.
                // See [`field_keeps`].
                onkeydown: move |event| {
                    let modifiers = event.modifiers();
                    match event.key() {
                        // Enter is the find bar's own, and is not in
                        // `keys.toml`: it means "the next one" here
                        // and nothing anywhere else.
                        Key::Enter => {
                            event.stop_propagation();
                            viewer.write().step_match(!modifiers.shift());
                        }
                        // The menu first, for the reason the page
                        // field gives above.
                        Key::Escape => {
                            event.stop_propagation();
                            if !viewer.write().close_menu() {
                                viewer.write().close_find();
                            }
                        }
                        // A one-line field has no pages to turn, so
                        // these go on to the document being searched.
                        Key::PageUp | Key::PageDown => {}
                        _ => field_keeps(&event),
                    }
                },
            }
            // The count, and the way to the list behind it — see
            // [`Viewer::show_results`]. A button rather than a
            // readout, and one that only looks pressable when it has
            // something to show, said with a class because Blitz has
            // no `:empty`.
            button {
                class: if find_count.is_empty() { "find-count" } else { "find-count ready" },
                "aria-label": if find_count.is_empty() {
                    "Show every match".to_string()
                } else {
                    format!("{find_count}. Show every match")
                },
                // Said as it changes, since it is the answer to a search.
                "aria-live": "polite",
                onmousedown: move |event| event.stop_propagation(),
                onclick: move |_| viewer.write().show_results(),
                "{find_count}"
            }
            // Up and down: the matches
            // are a place in the document rather than a list to walk
            // left and right along.
            button {
                class: "chip icon-only find-previous",
                "aria-label": "Previous match",
                disabled: (!found).then_some("true"),
                onclick: move |_| viewer.write().step_match(false),
                Icon { name: "up", stroke: ink.clone() }
            }
            button {
                class: "chip icon-only find-next",
                "aria-label": "Next match",
                disabled: (!found).then_some("true"),
                onclick: move |_| viewer.write().step_match(true),
                Icon { name: "down", stroke: ink.clone() }
            }
            // A cross, not a word: closing the find bar finishes
            // nothing, it puts a thing away.
            button {
                class: "chip icon-only find-close",
                "aria-label": "Close search",
                onclick: move |_| viewer.write().close_find(),
                Icon { name: "close", stroke: ink.clone(), class: "rest" }
                Icon { name: "close", stroke: danger.clone(), class: "hot" }
            }
        }
        // **The three switches, under the field they belong to.** Two change
        // what is found; the first changes only how much of it is painted, and
        // is the one a reader reaches for most. Each wears a box, ticked when
        // on and empty when off, as Firefox's do; the box is there either way,
        // so turning one on does not shuffle the others sideways.
        div { class: "find-options",
            button {
                class: if highlight_all { "find-option find-all on" } else { "find-option find-all" },
                onclick: move |_| viewer.write().toggle_highlight_all(),
                Icon { name: tick(highlight_all), stroke: if highlight_all { ink_on.clone() } else { faint.clone() } }
                "Highlight all"
            }
            button {
                class: if find_options.match_case { "find-option find-case on" } else { "find-option find-case" },
                onclick: move |_| {
                    let token = viewer.write().set_find_options(crate::search::Options {
                        match_case: !find_options.match_case,
                        whole_words: find_options.whole_words,
                    });
                    rescan(viewer, token);
                },
                Icon { name: tick(find_options.match_case), stroke: if find_options.match_case { ink_on.clone() } else { faint.clone() } }
                "Match case"
            }
            button {
                class: if find_options.whole_words { "find-option find-words on" } else { "find-option find-words" },
                onclick: move |_| {
                    let token = viewer.write().set_find_options(crate::search::Options {
                        match_case: find_options.match_case,
                        whole_words: !find_options.whole_words,
                    });
                    rescan(viewer, token);
                },
                Icon { name: tick(find_options.whole_words), stroke: if find_options.whole_words { ink_on.clone() } else { faint.clone() } }
                "Whole words"
            }
        }
        }
    }
}

/// The end of the menu behind the zoom, which is the same for the pages and
/// for the text.
#[component]
fn ReadingItems(viewer: Signal<Viewer>, reading_line: bool, stroke: String) -> Element {
    rsx! {
        // A band under the line being read. See [`Viewer::set_reading_line`].
        button {
            class: if reading_line { "menu-item reading-line on" } else { "menu-item reading-line" },
            onclick: move |_| viewer.write().set_reading_line(!reading_line),
            Tick { on: reading_line, stroke }
            span { class: "menu-label", "Reading line" }
        }
        // Stopped by any press, key or wheel. See
        // [`Viewer::scroll_by_itself`].
        button {
            class: "menu-item scroll-by-itself",
            onclick: move |_| viewer.write().scroll_by_itself(),
            span { class: "menu-tick" }
            span { class: "menu-label", "Auto-scroll" }
        }
    }
}
