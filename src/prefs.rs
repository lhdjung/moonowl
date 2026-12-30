//! The Settings window: five pages in a frame over the reader.
//!
//! A scrim and a frame in the same document rather than a window of the
//! system's. A second winit window would be a second [`Viewer`] over a second
//! `Store`, and every setting changed in it would reach the reader on its next
//! launch — a staleness that is tolerable between two documents and not
//! between a switch and the thing the switch is about.
//!
//! What is not here: the theme editor, which is a page of its own. The
//! `follow_system_theme` switch is on the Appearance page, and follows
//! `WindowEvent::ThemeChanged` — see [`crate::app::Appearance`].

use dioxus::prelude::*;

use crate::app::{Icon, Pane, Viewer};
use crate::keymap::{self, Action};
use crate::layout::{Fit, Mode, Spread};

/// The whole window, or nothing at all.
///
/// The window is a component of its own so that closing it unmounts it, and
/// each time it opens, its search field starts empty.
#[component]
pub fn Settings(viewer: Signal<Viewer>, frame: crate::app::Frame) -> Element {
    if viewer.read().pane.is_none() {
        return rsx! {};
    }
    rsx! { SettingsWindow { viewer, frame } }
}

/// What is typed into the search field in the Settings window's bar. Every
/// setting on the page below hides itself unless it contains each word typed.
/// It is empty while the theme editor is open, so that none of its colours
/// and neither of its buttons is hidden.
#[derive(Clone, Copy)]
struct Filter(Memo<String>);

/// Whether `text` contains every word of `query`, ignoring case. An empty
/// query matches everything.
fn matches(query: &str, text: &str) -> bool {
    let text = text.to_lowercase();
    query
        .to_lowercase()
        .split_whitespace()
        .all(|word| text.contains(word))
}

/// Whether something with these words is shown under the Settings search.
/// Outside the Settings window, everything is shown.
fn use_shown(text: &str) -> bool {
    try_use_context::<Filter>().is_none_or(|filter| matches(&filter.0.read(), text))
}

/// A box that is to be scrolled back to its top. The pane carries the search
/// in this attribute, so each new search sets it again. The shell answers it
/// after every event and takes it off, as it does `sidebar::REVEAL`. Without
/// this, fewer matches than the pane was scrolled past sit above the top of
/// the box, and the pane looks empty.
const SCROLL_TOP: &str = "data-scroll-top";

/// Scroll every box that asks for it back to its top. `true` when one moved,
/// which is a frame to draw.
pub fn scroll_to_top(doc: &mut blitz_dom::BaseDocument) -> bool {
    let Ok(asking) = doc.query_selector_all(&format!("[{SCROLL_TOP}]")) else {
        return false;
    };
    let mut moved = false;
    for id in asking {
        if let Some(element) = doc
            .get_node_mut(id)
            .and_then(|node| node.element_data_mut())
        {
            let name = element
                .attrs
                .iter()
                .find(|attr| &*attr.name.local == SCROLL_TOP)
                .map(|attr| attr.name.clone());
            if let Some(name) = name {
                element.attrs.remove(&name);
            }
        }
        let Some(scrolled) = doc.get_node(id).map(|node| *node.scroll_offset()) else {
            continue;
        };
        if scrolled.y > 0.0 {
            doc.scroll_to(id, scrolled.x, 0.0, blitz_dom::ScrollBehavior::Instant);
            moved = true;
        }
    }
    moved
}

/// One match on a page of Settings. While something is typed into the search
/// field, every page is shown at once, and `hide_empty` hides a page with no
/// match on it.
#[component]
fn Hit() -> Element {
    rsx! { span { class: "settings-hit" } }
}

/// Hide every page of Settings that has no match on it, and the "No matches"
/// line when some page has one. `true` when anything changed, which is a frame
/// to draw.
///
/// The shell calls this after every render and before the window is painted,
/// so it is decided in the frame the matches are drawn in. Counting matches in
/// effects takes a frame or two, and in between the pages and the line
/// flicker. The stylesheet cannot decide it, because Blitz has no `:has()`.
pub fn hide_empty(doc: &mut blitz_dom::BaseDocument) -> bool {
    // Asked on every render of every window, so it stops at the first
    // question when nothing is being searched.
    let pages = doc.query_selector_all(".searching").unwrap_or_default();
    if pages.is_empty() {
        return false;
    }
    let hits = doc.query_selector_all(".settings-hit").unwrap_or_default();
    let notes = doc.query_selector_all(".no-match").unwrap_or_default();
    let mut found = std::collections::HashSet::new();
    for hit in hits {
        let mut at = Some(hit);
        while let Some(id) = at {
            if pages.contains(&id) {
                found.insert(id);
                break;
            }
            at = doc.get_node(id).and_then(|node| node.parent);
        }
    }
    let name = blitz_dom::QualName::new(None, blitz_dom::ns!(), "data-hide".into());
    let mut changed = false;
    let wanted = pages
        .iter()
        .map(|page| (*page, !found.contains(page)))
        .chain(notes.into_iter().map(|note| (note, !found.is_empty())));
    for (id, hide) in wanted.collect::<Vec<_>>() {
        let hidden = doc
            .get_node(id)
            .and_then(|node| node.attr(name.local.clone()))
            .is_some();
        if hide != hidden {
            let mut mutator = doc.mutate();
            if hide {
                mutator.set_attribute(id, name.clone(), "");
            } else {
                mutator.clear_attribute(id, name.clone());
            }
            changed = true;
        }
    }
    changed
}

/// One page of Settings while the search is in use. It shows only the
/// settings that match, and it is hidden when none of them do.
#[component]
fn SearchedPage(viewer: Signal<Viewer>, frame: crate::app::Frame, page: Pane) -> Element {
    rsx! {
        div { class: "searching",
            {page_body(page, viewer, frame)}
        }
    }
}

/// The contents of one page of Settings.
fn page_body(page: Pane, viewer: Signal<Viewer>, frame: crate::app::Frame) -> Element {
    match page {
        Pane::Reading => rsx! { Reading { viewer } },
        Pane::Appearance => rsx! { Appearance { viewer } },
        Pane::Window => rsx! { WindowPage { viewer, frame } },
        Pane::Keyboard => rsx! { Keyboard { viewer } },
        Pane::About => rsx! { About { viewer } },
    }
}

#[component]
fn SettingsWindow(viewer: Signal<Viewer>, frame: crate::app::Frame) -> Element {
    let mut typed = use_signal(String::new);
    let filter = use_context_provider(|| {
        Filter(Memo::new(move || {
            let held = viewer.read();
            if held.pane == Some(Pane::Appearance) && held.editing.is_some() {
                String::new()
            } else {
                typed.read().trim().to_string()
            }
        }))
    });
    let root: crate::app::RootFocus = use_context();
    let held = viewer.read();
    let asked = held.settings_search_asked;
    // Only a ⌘F pressed while this window is up puts the keyboard in the
    // field. One pressed while it was last open does not.
    let opened_with = use_hook(|| asked);
    let Some(pane) = held.pane else {
        return rsx! {};
    };
    let searching = !filter.0.read().is_empty();
    let theme = held.store.theme_index();
    // The theme editor is a page of its own to the eye, so it opens at its
    // top, and the theme list comes back at its own: see the key below.
    let editor = if held.editing.is_some() {
        "-editor"
    } else {
        ""
    };
    // Whether the reader behind is being judged: a theme being written, or
    // highlight colours being chosen in the window over this one.
    let preview = held.editing.is_some() || held.palette_draft.is_some();
    let wearing = held.palette();
    let (ink, ink_on) = (
        crate::palette::hex(wearing.muted()),
        crate::palette::hex(wearing.accent),
    );
    let danger = crate::palette::hex(wearing.negative());
    drop(held);

    rsx! {
        // The scrim takes the press, which is how clicking beside the window
        // closes it — and the frame stops it, which is how clicking inside
        // does not. Blitz has no `position: fixed`, so this is absolute
        // against the root; see `.window-scrim` in `styles.rs`.
        div {
            // Clear while the reader behind is a preview: a wash of the
            // surround over it would be a colour the theme does not put on
            // the page.
            class: if preview { "window-scrim clear" } else { "window-scrim" },
            onmousedown: move |event| {
                event.stop_propagation();
                viewer.write().close_settings();
            },
            div {
                class: "window",
                role: "dialog",
                "aria-modal": "true",
                "aria-label": "Settings",
                // See the highlight colours window: a press anywhere a picker
                // is not puts the picker away.
                onmousedown: move |event| {
                    event.stop_propagation();
                    crate::app::window_menu(viewer, &event);
                    viewer.write().close_picker();
                },
                div { class: "window-bar",
                    span { class: "window-title", "Settings" }
                    // Keyed on the presses of ⌘F, so that each press makes a
                    // new field, which takes the focus as it is mounted.
                    div { class: "window-find",
                        // Blitz draws no placeholder, so the symbol says what
                        // the field is.
                        Icon { name: "search", stroke: ink.clone() }
                        for asked in [asked] {
                            input {
                                key: "{asked}",
                                class: "window-search",
                                r#type: "text",
                                "aria-label": "Search all settings",
                                value: "{typed}",
                                onmounted: move |event| {
                                    if asked > opened_with {
                                        let task = event.data().set_focus(true);
                                        spawn(async move { let _ = task.await; });
                                    }
                                },
                                oninput: move |event| typed.set(event.value()),
                                onkeydown: move |event: KeyboardEvent| search_key(&event, typed, root),
                            }
                        }
                    }
                    button {
                        class: "chip window-close",
                        "aria-label": "Close",
                        onclick: move |_| { viewer.write().close_settings(); },
                        Icon { name: "close", stroke: ink.clone(), class: "rest" }
                        Icon { name: "close", stroke: danger.clone(), class: "hot" }
                    }
                }
                div { class: "window-body",
                    nav { class: "window-nav", "aria-label": "Settings",
                        for page in Pane::ALL {
                            button {
                                key: "{page.label()}",
                                class: if page == pane { "nav-item on" } else { "nav-item" },
                                onclick: move |_| viewer.write().show_pane(page),
                                Icon {
                                    name: page.icon(),
                                    stroke: if page == pane { ink_on.clone() } else { ink.clone() },
                                }
                                "{page.label()}"
                            }
                        }
                    }
                    // **A keyed list of one, so that changing the page changes
                    // the element.** The pane scrolls — Reading is taller than
                    // 600px and says so where `.window-pane` is styled — and a
                    // scroll offset belongs to the node, not to what is in it.
                    // With one node for all five pages, a short page such as
                    // About would keep the offset a long page was scrolled to,
                    // and sit entirely above the top of the box. A
                    // key here is the one way to say "a different node" — a key
                    // on a lone child is not diffed. A new search keeps the
                    // node and scrolls it back to the top: see `SCROLL_TOP`.
                    for page in [pane] {
                        div { key: "{page.label()}{editor}", class: "window-pane settings-pane",
                            "data-scroll-top": "{filter.0}",
                            // **And a second one inside it, keyed on the theme,
                            // so that a new theme is new nodes.** In the window
                            // — never in the harness — Blitz answers the root's
                            // variables changing by breaking every `.field`'s
                            // text again at a probe width and keeping the old
                            // boxes: each label and note became a column a
                            // hundred pixels wide, running down over the
                            // fields below it. Inside the pane rather than on
                            // it, because the scroll offset is the pane's and
                            // a theme chosen from the third row must not jump
                            // to the top.
                            for theme in [theme] {
                                div { key: "{theme}",
                                    // The open page's matches come first, because the
                                    // reader may have gone to that page to search it.
                                    if searching {
                                        for each in std::iter::once(page).chain(Pane::ALL.into_iter().filter(|each| *each != page)) {
                                            SearchedPage {
                                                key: "{each.label()}",
                                                viewer,
                                                frame: frame.clone(),
                                                page: each,
                                            }
                                        }
                                        p { class: "pane-note no-match",
                                            "No matches for \u{201c}{filter.0}\u{201d}. Press Escape to clear the search."
                                        }
                                    } else {
                                        {page_body(page, viewer, frame.clone())}
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/* ------------------------------------------------------------ the pieces */

/// One setting: what it is called, the control, and the sentence under it.
///
/// The note is the part worth keeping — every switch in this window says what
/// it is for in a sentence, which is most of why the window reads as calm
/// rather than as a form.
#[component]
pub(crate) fn Field(
    label: String,
    #[props(default)] note: Option<String>,
    children: Element,
) -> Element {
    use_context_provider(|| FieldName(label.clone()));
    if !use_shown(&format!("{label} {}", note.as_deref().unwrap_or(""))) {
        return rsx! {};
    }
    rsx! {
        div { class: "field",
            Hit {}
            div { class: "field-head",
                span { class: "field-label", "{label}" }
                div { class: "field-control", {children} }
            }
            if let Some(note) = note {
                p { class: "field-note", "{note}" }
            }
        }
    }
}

/// What a [`Field`] is called, for the control inside it to tell a screen
/// reader.
#[derive(Clone)]
struct FieldName(String);

/// The name a control was given, or else that of the field it is in.
fn named(label: Option<String>) -> Option<String> {
    label.or_else(|| try_consume_context::<FieldName>().map(|name| name.0))
}

/// A setting that is a switch: the words beside it flip it too, as a label
/// does beside a checkbox. Otherwise the switch alone is a 34×20 target with
/// a sentence next to it that does nothing.
#[component]
pub(crate) fn SwitchField(
    label: String,
    #[props(default)] note: Option<String>,
    on: bool,
    onchange: EventHandler<bool>,
) -> Element {
    if !use_shown(&format!("{label} {}", note.as_deref().unwrap_or(""))) {
        return rsx! {};
    }
    rsx! {
        div { class: "field",
            Hit {}
            div { class: "field-head",
                span {
                    class: "field-label flips",
                    onclick: move |_| onchange.call(!on),
                    "{label}"
                }
                div { class: "field-control", Toggle { label, on, onchange } }
            }
            if let Some(note) = note {
                p { class: "field-note", "{note}" }
            }
        }
    }
}

/// A switch. `role="switch"` and `aria-checked`, because it is a button that
/// answers a yes-or-no question and the shape of it says nothing.
#[component]
pub(crate) fn Toggle(label: String, on: bool, onchange: EventHandler<bool>) -> Element {
    rsx! {
        button {
            class: if on { "switch on" } else { "switch" },
            role: "switch",
            "aria-label": label,
            "aria-checked": if on { "true" } else { "false" },
            onclick: move |_| onchange.call(!on),
            span { class: "switch-knob" }
        }
    }
}

/// " Press ⌘D to switch.", for the end of a note: how to do what it
/// describes from the keyboard, said in words. Nothing where the action has
/// no key, which a `keys.toml` can leave it with.
fn press(chord: &str, to: &str) -> String {
    if chord.is_empty() {
        String::new()
    } else {
        format!(" Press {chord} to {to}.")
    }
}

/// A row of choices, one of which is in force. `ui.segmented`.
#[component]
fn Segmented(
    options: Vec<(String, String)>,
    chosen: String,
    /// The choice a fresh install has, tagged quietly as the menus tag it.
    #[props(default)]
    default: Option<&'static str>,
    onchange: EventHandler<String>,
) -> Element {
    rsx! {
        div { class: "segmented",
            for (value, label) in options {
                button {
                    key: "{value}",
                    class: if value == chosen { "segment on" } else { "segment" },
                    "aria-pressed": if value == chosen { "true" } else { "false" },
                    onclick: {
                        let value = value.clone();
                        move |_| onchange.call(value.clone())
                    },
                    // Two words, though they stand in one line.
                    "aria-label": (default == Some(value.as_str())).then(|| format!("{label}, default")),
                    "{label}"
                    if default == Some(value.as_str()) {
                        span { class: "segment-default", "Default" }
                    }
                }
            }
        }
    }
}

/// A number with a step either side of it, and the number can be typed.
///
/// **The unit is beside the field and not in it**: a field reading "16 px" puts the caret wherever the pointer
/// landed, so typing 30 gives "3016 px" and a setting at its maximum. And the
/// box is the width of what is in it, because Blitz cannot centre an input's
/// text — see the comment on `.pill` in `app.rs`, which is the same finding
/// one window along.
#[component]
pub(crate) fn Stepper(
    value: f64,
    min: f64,
    max: f64,
    step: f64,
    #[props(default)] unit: Option<String>,
    /// What the number is, for a screen reader, outside a [`Field`].
    #[props(default)]
    label: Option<String>,
    /// Whether every keystroke is applied, or only the finished number.
    ///
    /// Live by default, which is what a setting wants: the page gap moves
    /// under the reader as they type it. **Off where a half-typed number is
    /// expensive** — "150" passes through 1 and 15, and a zoom clamps both to
    /// 25% and lays the whole document out at it on the way.
    #[props(default = true)]
    live: bool,
    /// Whether the field takes the keyboard when it appears, with its number
    /// selected, so that what is typed next replaces the number.
    #[props(default)]
    arrive: bool,
    onchange: EventHandler<f64>,
) -> Element {
    let root: crate::app::RootFocus = use_context();
    // Two places after the point, in every field: enough for 0.65 s, and what
    // keeps a pinched zoom of 137.4826% readable.
    let scale = 100.0;
    let shown = format!("{}", (value * scale).round() / scale);
    // **What the field is showing, which is the number until somebody types
    // into it.** A typed number is clamped on the way out, so a field being
    // typed into can disagree with the setting for a keystroke or two — "9"
    // on its way to "90" in a stepper whose maximum is 64 — and echoing the
    // clamped number back would rewrite the editor's text under the caret.
    // Leaving the field puts the setting's own number back.
    let mut typed = use_signal(|| None::<String>);
    // What a typed number means: clamped to the range and never snapped to
    // the step — the step is how far one press moves, not a list of the
    // answers allowed. A decimal comma is
    // read as a point, which is how half the readers of this app write a half.
    let meant = move |text: &str| {
        text.trim()
            .replace(',', ".")
            .parse::<f64>()
            .ok()
            .filter(|n| !n.is_nan())
            .map(|number| ((number * scale).round() / scale).clamp(min, max))
    };
    let said = move |text: &str| {
        if let Some(number) = meant(text) {
            onchange.call(number);
        }
    };
    // **A number typed and not confirmed is confirmed by a press anywhere
    // else**, before the press does anything. See [`crate::app::Unconfirmed`].
    let mut unconfirmed: crate::app::Unconfirmed = use_context();
    let confirm = use_callback(move |()| {
        let text = typed.write().take();
        if let Some(text) = text {
            said(&text);
        }
    });
    use_drop(move || {
        if unconfirmed.peek().is_some_and(|other| other == confirm) {
            unconfirmed.set(None);
        }
    });
    // The step goes from the number typed, if there is one. The slot may
    // keep `confirm` after this, which then has nothing left to confirm.
    let mut base = move || {
        let typed = typed.write().take();
        typed.and_then(|text| meant(&text)).unwrap_or(value)
    };
    let showing = typed.read().clone().unwrap_or_else(|| shown.clone());
    let width = (14.0 + 8.5 * showing.chars().count() as f64).max(34.0);
    rsx! {
        div { class: "stepper",
            // The stepper's own presses are not presses elsewhere.
            onpointerdown: move |event| event.stop_propagation(),
            button {
                class: "chip step-down",
                "aria-label": "Less",
                onclick: move |_| {
                    let from = base();
                    onchange.call((from - step).clamp(min, max));
                },
                "−"
            }
            // **A click selects the number**, so that typing replaces it —
            // `app::select_on_arrival`, on the first click only, and a second
            // one puts the caret where the pointer is. Tab arrives with the
            // caret after the number — `app::caret_on_arrival`. It does not
            // ask for the keyboard
            // (`data-keyboard`): the innermost element asking wins every event,
            // so a stepper asking would take the focus from every other field
            // on the page and not let go of it on a click elsewhere.
            input {
                class: "step-field",
                "aria-label": named(label),
                style: "width: {width}px;",
                r#type: "text",
                value: "{showing}",
                "data-caret": if arrive { Some("all") } else { None },
                onmounted: move |event| {
                    if arrive {
                        let task = event.data().set_focus(true);
                        spawn(async move {
                            let _ = task.await;
                        });
                    }
                },
                oninput: move |event| {
                    let text = event.value();
                    typed.set(Some(text.clone()));
                    if live {
                        said(&text);
                    } else {
                        unconfirmed.set(Some(confirm));
                    }
                },
                onblur: move |_| {
                    if !live {
                        confirm.call(());
                    }
                    typed.set(None);
                },
                onkeydown: move |event: KeyboardEvent| {
                    // Enter confirms the way a click elsewhere does: the
                    // field shows the setting's own number and lets go.
                    if event.key() == Key::Enter && crate::keymap::plain(event.modifiers()) {
                        if !live {
                            confirm.call(());
                        }
                        typed.set(None);
                        event.stop_propagation();
                        crate::app::leave_field(root);
                        return;
                    }
                    if event.key() == Key::Escape {
                        typed.set(None);
                    }
                    typing_is_not_a_shortcut(&event, root);
                },
            }
            if let Some(unit) = unit {
                span { class: "step-unit", "{unit}" }
            }
            button {
                class: "chip step-up",
                "aria-label": "More",
                onclick: move |_| {
                    let from = base();
                    onchange.call((from + step).clamp(min, max));
                },
                "+"
            }
        }
    }
}

/// A heading inside a page, and a paragraph that is not about one setting.
#[component]
fn Note(text: String) -> Element {
    rsx! { p { class: "pane-note", "{text}" } }
}

/* ------------------------------------------------------------- the pages */

/// The whole path of the app, in double quotes if it has spaces, for an
/// editor to run. The name alone is not enough: the app is not on the PATH
/// on macOS, and there and on Windows `Moonowl` also finds the command-line
/// tool, `moonowl`. An AppImage runs from a folder that goes when it quits,
/// so its own file is named instead.
fn own_program() -> String {
    let named = |name| std::env::var_os(name).map(std::path::PathBuf::from);
    // The folder may be reached through a link, and the program's path is not.
    let mounted = named("APPDIR").map(|dir| dir.canonicalize().unwrap_or(dir));
    let exe = std::env::current_exe().ok();
    let program = program_file(named("APPIMAGE"), mounted, exe)
        .map_or("Moonowl".to_string(), |path| path.display().to_string());
    match program.contains(' ') {
        true => format!("\"{program}\""),
        false => program,
    }
}

/// `appimage` if the program `exe` runs from `mounted`, the folder that
/// AppImage is unpacked in, and `exe` itself otherwise: a program started
/// from another one's AppImage, such as an editor's, is given its variables.
fn program_file(
    appimage: Option<std::path::PathBuf>,
    mounted: Option<std::path::PathBuf>,
    exe: Option<std::path::PathBuf>,
) -> Option<std::path::PathBuf> {
    let inside =
        (mounted.as_ref().zip(exe.as_ref())).is_some_and(|(dir, exe)| exe.starts_with(dir));
    appimage.filter(|_| inside).or(exe)
}

/// The fonts installed, to choose one from. It is a component of its own so
/// that the list, which can be hundreds of names, is only made again when the
/// choice changes.
#[component]
fn FontList(viewer: Signal<Viewer>, chosen: String, onchange: EventHandler<String>) -> Element {
    let root: crate::app::RootFocus = use_context();
    let families = use_hook(|| std::rc::Rc::new(crate::typeset::families()));
    // Whether Settings was opened to choose a font, and so opens here.
    let asked = use_hook(|| viewer.peek().choosing_font);
    let ink = crate::palette::hex(viewer.peek().palette().muted());
    let mut typed = use_signal(String::new);
    let query = typed.read().trim().to_string();
    let rows: Vec<(&str, &str)> = std::iter::once(("", "The system's font"))
        .chain(families.iter().map(|name| (name.as_str(), name.as_str())))
        .filter(|(_, label)| matches(&query, label))
        .collect();
    rsx! {
        div { class: "fonts", "data-reveal": asked.then_some("true"),
            // Blitz draws no placeholder, so the symbol says what the field is.
            div { class: "font-find",
                Icon { name: "search", stroke: ink }
                input {
                    class: "text-field font-search",
                    r#type: "text",
                    placeholder: "Search fonts",
                    "aria-label": "Search fonts",
                    value: "{typed}",
                    onmounted: move |event| {
                        // Taken back, so that the list does not take the keyboard
                        // when a search of all settings makes it anew.
                        if viewer.peek().choosing_font {
                            viewer.write().choosing_font = false;
                            let task = event.data().set_focus(true);
                            spawn(async move { let _ = task.await; });
                        }
                    },
                    oninput: move |event| typed.set(event.value()),
                    onkeydown: move |event: KeyboardEvent| search_key(&event, typed, root),
                }
            }
            // See `.scroll-clip` in `styles.rs`.
            div { class: "scroll-clip",
                div { class: "font-list",
                    // Each search is shown from its first match.
                    "data-scroll-top": "{query}",
                    if rows.is_empty() {
                        p { class: "font-none", "No font has this name." }
                    }
                    for (name, label) in rows {
                        button {
                            key: "{name}",
                            class: if name == chosen { "menu-item on" } else { "menu-item" },
                            "aria-pressed": "{name == chosen}",
                            "data-reveal": (name == chosen).then_some("true"),
                            onclick: {
                                let name = name.to_string();
                                move |_| onchange.call(name.clone())
                            },
                            span { class: "menu-label", "{label}" }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn Reading(viewer: Signal<Viewer>) -> Element {
    let held = viewer.read();
    let mode = held.layout.mode;
    let spread = held.layout.spread;
    let gap = held.layout.gap;
    // The fit Settings chose, not a zoom the reader made for the moment.
    let fit = held.stored_fit();
    let zoom = held.layout.zoom;
    let trimming = held.trims_margins();
    let (remember, reopen, pill, hide_cursor, offer) = (
        held.store.flag("remember_position"),
        held.store.flag("reopen_last_document"),
        held.store.flag("show_page_pill"),
        held.store.flag("hide_cursor"),
        held.store.flag("offer_highlight_on_select"),
    );
    let tabs = held.store.flag("open_in_tabs");
    let previews = held.store.flag("show_link_previews");
    let preview_after = held.store.number("link_preview_after");
    let reading_line = held.reading_line_on();
    let glide_speed = held.scroll_speed();
    let zoom_notice = held.store.flag("show_zoom_notice");
    let key_mark = held.chord_for(Action::Markup);
    let rest = held.store.number("hide_cursor_after");
    let printed = held.numbering_printed();
    let fourth = held.store.text("fourth_click");
    let author = held.store.text("author");
    let editor = held.store.text("synctex_editor");
    let text_font = held.store.text("text_font");
    let text_justified = held.store.flag("text_justified");
    // The document as text. See [`Viewer::show_as_text`].
    use crate::app::text::{TEXT_SIZES, TEXT_SPACINGS, TEXT_WIDTHS};
    let number = |key| held.store.number(key);
    let text_fields = [
        (
            "Text size",
            "The size of the words when the document is reflowed. A new size moves words from line to line, which zooming does not.",
            "text_size",
            number("text_size"),
            TEXT_SIZES,
            1.0,
            "px",
        ),
        (
            "Line spacing",
            "The height of a line of that text, as a multiple of its size.",
            "text_spacing",
            number("text_spacing"),
            TEXT_SPACINGS,
            0.1,
            "×",
        ),
        (
            "Column width",
            "How wide the text is. A window with less room than that shows it narrower.",
            "text_width",
            number("text_width"),
            TEXT_WIDTHS,
            // The least, the default and the most are all whole steps apart.
            40.0,
            "px",
        ),
    ];
    drop(held);
    // The editor whose command is in the field, if it is one Settings offers.
    let preset = (crate::synctex::EDITORS.iter())
        .find(|(_, command)| *command == editor)
        .map_or(String::new(), |(name, _)| name.to_string());

    rsx! {
        h2 { class: "pane-title", "Reading" }
        Field {
            label: "Page progression",
            Segmented {
                default: "continuous",
                options: vec![
                    ("continuous".into(), "Continuous".into()),
                    ("paged".into(), "One page at a time".into()),
                ],
                chosen: if mode == Mode::Paged { "paged".to_string() } else { "continuous".to_string() },
                onchange: move |value: String| {
                    let mode = if value == "paged" { Mode::Paged } else { Mode::Continuous };
                    viewer.write().set_scroll_mode(mode);
                },
            }
        }
        Field {
            label: "Pages side by side",
            note: "Two pages across reads like a book. \u{201c}Two, cover alone\u{201d} shows page 1 alone but two pages afterwards.",
            Segmented {
                default: "single",
                options: vec![
                    ("single".into(), "One".into()),
                    ("two".into(), "Two".into()),
                    ("cover".into(), "Two, cover alone".into()),
                ],
                chosen: match spread {
                    Spread::Single => "single",
                    Spread::Two => "two",
                    Spread::Cover => "cover",
                }.to_string(),
                onchange: move |value: String| {
                    let spread = match value.as_str() {
                        "two" => Spread::Two,
                        "cover" => Spread::Cover,
                        _ => Spread::Single,
                    };
                    viewer.write().set_spread(spread);
                },
            }
        }
        Field {
            label: "Space between pages",
            note: "How much room to leave between two pages.",
            Stepper {
                value: gap, min: 0.0, max: 64.0, step: 4.0, unit: "px",
                onchange: move |value| viewer.write().set_page_gap(value),
            }
        }
        SwitchField {
            label: "Trim the margins",
            note: "Remove the blank margins around the text.",
            on: trimming,
            onchange: move |on| viewer.write().set_trim(on),
        }
        Field {
            label: "Zoom",
            note: "Fit width adjusts to the window; a fixed zoom is a custom zoom level.",
            Segmented {
                default: "width",
                options: vec![
                    ("width".into(), "Fit width".into()),
                    ("page".into(), "Fit page".into()),
                    ("actual".into(), "Fixed".into()),
                ],
                chosen: match fit {
                    Fit::Width => "width".to_string(),
                    Fit::Page => "page".to_string(),
                    Fit::Actual => "actual".to_string(),
                },
                onchange: move |value: String| {
                    match value.as_str() {
                        "page" => viewer.write().set_fit(Fit::Page),
                        "actual" => viewer.write().set_fit(Fit::Actual),
                        _ => viewer.write().set_fit(Fit::Width),
                    }
                },
            }
        }
        // Only where there is a fixed zoom to set.
        if fit == Fit::Actual {
            Field {
                label: "Fixed zoom",
                Stepper {
                    value: zoom * 100.0, min: 25.0, max: 600.0, step: 25.0, unit: "%",
                    live: false,
                    onchange: move |value: f64| viewer.write().set_zoom(value / 100.0),
                }
            }
        }
        for (label, note, key, value, (min, max), step, unit) in text_fields {
            Field { key: "{key}",
                label, note,
                Stepper {
                    value, min, max, step, unit,
                    live: false,
                    onchange: move |value: f64| viewer.write().set_text_setting(key, serde_json::json!(value)),
                }
            }
        }
        SwitchField {
            label: "Justify text",
            note: "The lines of a reflowed document all end at the same edge. If turned off, the space between words is always the same instead.",
            on: text_justified,
            onchange: move |on: bool| viewer.write().set_text_setting("text_justified", serde_json::json!(on)),
        }
        Field {
            label: "Font",
            note: "The font of a reflowed document, taken from this computer.",
            FontList {
                viewer,
                chosen: text_font,
                onchange: move |name: String| viewer.write().set_text_setting("text_font", serde_json::json!(name)),
            }
        }
        SwitchField {
            label: "Come back to where I stopped",
            note: "Each document reopens on the page you left it on.",
            on: remember,
            onchange: move |on| viewer.write().set_flag("remember_position", on),
        }
        SwitchField {
            label: "Reopen last document",
            note: "Start on the PDF that was open the last time you quit. If you close a PDF yourself, it is not reopened.",
            on: reopen,
            onchange: move |on| viewer.write().set_flag("reopen_last_document", on),
        }
        // macOS alone: nowhere else has tabs to open into.
        if cfg!(target_os = "macos") {
            SwitchField {
                label: "Open documents in tabs",
                note: "Documents opened from outside of Moonowl appear as tabs. If turned off, they open in new windows.",
                on: tabs,
                onchange: move |on| viewer.write().set_flag("open_in_tabs", on),
            }
        }
        Field {
            label: "Page numbers",
            note: "\u{201c}As printed\u{201d} uses the page numbers printed in the document itself, like 407 to 425 or i, ii, iii. \u{201c}Count from 1\u{201d} counts from 1 to the end.",
            Segmented {
                default: "printed",
                options: vec![
                    ("printed".into(), "As printed".into()),
                    ("position".into(), "Count from 1".into()),
                ],
                chosen: if printed { "printed".to_string() } else { "position".to_string() },
                onchange: move |value: String| viewer.write().set_page_numbering(value == "printed"),
            }
        }
        SwitchField {
            label: "Show page number while scrolling",
            note: "A brief \u{201c}page 23 of 197\u{201d} while you scroll with the menu bar hidden.",
            on: pill,
            onchange: move |on| viewer.write().set_flag("show_page_pill", on),
        }
        SwitchField {
            label: "Show zoom level while zooming",
            note: "A brief \u{201c}150%\u{201d} in the corner while you zoom with the menu bar hidden.",
            on: zoom_notice,
            onchange: move |on| viewer.write().set_flag("show_zoom_notice", on),
        }
        SwitchField {
            label: "Offer highlight colours on selecting",
            note: format!("If turned on, the colours appear when you select text.{}", press(&key_mark, "bring them up for a selection")),
            on: offer,
            onchange: move |on| viewer.write().set_flag("offer_highlight_on_select", on),
        }
        SwitchField {
            label: "Preview links",
            note: "If turned on, resting the pointer on a link to another page shows that part of the page under the link.",
            on: previews,
            onchange: move |on| viewer.write().set_flag("show_link_previews", on),
        }
        // Only while there are previews to wait for, as with the pointer's
        // wait below.
        if previews {
            Field {
                label: "Wait before previewing a link",
                Stepper {
                    value: preview_after, min: Viewer::GLANCE_WAITS.0, max: Viewer::GLANCE_WAITS.1, step: 50.0, unit: "ms",
                    onchange: move |value: f64| viewer.write().set_glance_after(value),
                }
            }
        }
        SwitchField {
            label: "Reading line",
            note: "If turned on, a band lies under the line you are reading. \u{2193} and \u{2191} move it a line at a time, and the page follows it.",
            on: reading_line,
            onchange: move |on| viewer.write().set_reading_line(on),
        }
        Field {
            label: "Auto-scroll speed",
            note: "Auto-scroll in the View menu starts the page moving. Any key, click or scroll stops it.",
            Stepper {
                value: glide_speed, min: Viewer::SCROLL_SPEEDS.0, max: Viewer::SCROLL_SPEEDS.1, step: 5.0, unit: "pixels a second",
                onchange: move |value: f64| viewer.write().set_scroll_speed(value),
            }
        }
        Field {
            label: "Your name",
            note: "Written into each highlight and comment you make, so other apps show who made it. Leave it empty to stay unnamed.",
            TextField {
                value: author,
                onchange: move |name: String| viewer.write().set_author(name),
            }
        }
        Field {
            label: "Four clicks select",
            note: "Two clicks select a word, three a line. Four select the current paragraph or sentence.",
            Segmented {
                default: "paragraph",
                options: vec![
                    ("paragraph".into(), "Paragraph".into()),
                    ("sentence".into(), "Sentence".into()),
                ],
                chosen: fourth,
                onchange: move |value: String| viewer.write().set_fourth_click(&value),
            }
        }
        Field {
            label: "Editor for LaTeX sources",
            note: "With a SyncTeX file beside the document, \u{21e7}\u{2318}-click on a page (Ctrl+Shift-click elsewhere) opens the source at the line that made it.",
            Segmented {
                options: (crate::synctex::EDITORS.iter())
                    .map(|(name, _)| (name.to_string(), name.to_string()))
                    .collect::<Vec<_>>(),
                chosen: preset,
                onchange: move |name: String| {
                    if let Some((_, command)) = crate::synctex::EDITORS.iter().find(|(n, _)| *n == name) {
                        viewer.write().set_synctex_editor(command.to_string());
                    }
                },
            }
        }
        Field {
            label: "Editor command",
            note: format!("Moonowl runs this with %file and %line filled in. To show a line here from your editor, have it run {} --synctex-forward LINE:0:FILE.tex FILE.pdf.", own_program()),
            TextField {
                value: editor,
                onchange: move |command: String| viewer.write().set_synctex_editor(command),
            }
        }
        SwitchField {
            label: "Hide the pointer while you read",
            note: "The pointer goes away once it has sat still for a while, and comes back the moment you move it.",
            on: hide_cursor,
            onchange: move |on| viewer.write().set_flag("hide_cursor", on),
        }
        // Only where there is a wait to set, which is what the fixed zoom
        // above does and for the same reason: a number that does nothing is
        // a question the reader has to work out the answer to.
        if hide_cursor {
            Field {
                label: "Wait before hiding the pointer",
                Stepper {
                    value: rest, min: 0.0, max: 30.0, step: 1.0, unit: "s",
                    onchange: move |value: f64| viewer.write().set_cursor_rest(value),
                }
            }
        }
    }
}

#[component]
fn Appearance(viewer: Signal<Viewer>) -> Element {
    let post =
        use_hook(|| dioxus_core::try_consume_context::<crate::emit::Post>().unwrap_or_default());
    let query = use_context::<Filter>().0.read().clone();
    let held = viewer.read();
    let editing = held.editing.clone();
    let chosen = held.store.theme_index();
    let worn = held.store.theme().clone();
    let themes: Vec<(usize, String, [String; 3], bool)> = held
        .store
        .themes()
        .iter()
        .enumerate()
        .map(|(index, theme)| {
            // Resolved rather than handed over raw. Nothing may show a
            // theme's colour without going through `parseColor` — a swatch
            // that shows a colour the renderer cannot read is the picker
            // lying about the page. See `AGENTS.md`.
            let colours = crate::palette::resolve(theme, true);
            // **A theme that leaves the document alone leaves its links alone
            // too**, so the card shows what such a page really looks like
            // rather than the theme's own three colours — `themeCard`'s own
            // branch and its own two fallbacks.
            let card = if colours.recolor {
                [
                    crate::palette::hex(colours.background),
                    crate::palette::hex(colours.text),
                    crate::palette::hex(colours.link),
                ]
            } else {
                [
                    "#ffffff".to_string(),
                    "#2f3237".to_string(),
                    "#1a5fb4".to_string(),
                ]
            };
            (index, theme.name.clone(), card, !theme.built_in)
        })
        .filter(|(_, name, _, _)| matches(&query, name))
        .collect();
    let dark = held.store.dark_now();
    let following = held.store.flag("follow_system_theme");
    let keep_colour = held.store.flag("keep_colour");
    let decorative_title = held.store.flag("decorative_title");
    // What the machine says, which is the difference between a switch that
    // does something and a switch that cannot: a platform reporting nothing
    // has no light and dark to follow, and saying so is better than leaving
    // an inert switch on the page.
    let machine = held.store.outside();
    let folder = held.store.themes_dir().display().to_string();
    let refused = crate::shelf::problems(held.store.themes_dir());
    let highlight = held.store.highlight_palette().clone();
    let shown = held.palette();
    let highlight_dots: Vec<String> = highlight
        .colors
        .iter()
        .map(|colour| shown.mark_shown(colour))
        .collect();
    let palettes_folder = held.store.palettes_dir().display().to_string();
    let palettes_refused = crate::shelf::problems(held.store.palettes_dir());
    let key_dark = held.chord_for(Action::Dark);
    let key_themes = format!(
        "{}{}",
        press(
            &held.chord_for(Action::NextTheme),
            "switch to the next theme"
        ),
        press(
            &held.chord_for(Action::PreviousTheme),
            "go back to the previous one"
        ),
    );
    drop(held);

    rsx! {
        h2 { class: "pane-title", "Appearance" }
        // The three switches, in `appearancePage`'s own order.
        SwitchField {
            label: "Follow the system",
            note: match machine {
                Some(_) => "Use the light theme when the system is light and the dark one when it is dark. A theme you choose against it stays until the system next switches.".to_string(),
                None => "The system does not report an appearance, so there is nothing to follow.".to_string(),
            },
            on: following,
            onchange: move |on| viewer.write().set_follow_system(on),
        }
        SwitchField {
            label: "Dark mode",
            note: format!("Switches between the light theme and the dark theme you last chose.{}", press(&key_dark, "switch")),
            on: dark,
            onchange: move |on| viewer.write().set_dark(on),
        }
        // Only where the theme recolours at all: one that leaves the page
        // alone leaves its pictures alone too, and a switch that is on and
        // does nothing is a switch that looks broken.
        if worn.recolor {
            SwitchField {
                label: "Keep colours in pictures",
                note: "If turned on, pictures and other coloured parts of the page keep their colours, made lighter or darker to suit the theme. If turned off, the whole page is drawn in the theme's text and background colours.".to_string(),
                on: keep_colour,
                onchange: move |on| viewer.write().set_keep_colour(on),
            }
        }
        if let Some(draft) = editing {
            ThemeEditor { viewer, draft }
        } else {
            if !themes.is_empty() {
                h3 { class: "pane-group matched", Hit {} "Themes" }
            }
            if !key_themes.is_empty() {
                Note { text: key_themes.trim_start().to_string() }
            }
            for problem in refused {
                Note { text: problem }
            }
            if !themes.is_empty() {
            div { class: "theme-grid",
                for (index, name, colours, mine) in themes {
                    button {
                        key: "{index}",
                        class: if index == chosen { "theme-card on" } else { "theme-card" },
                        "aria-pressed": if index == chosen { "true" } else { "false" },
                        onclick: move |_| viewer.write().set_theme(index),
                        // **A page, not a palette.** The card shows what
                        // reading under a theme looks like — a word of body text
                        // and a link, in the ink each would really be drawn in.
                        // The link colour is the one a reader picks a theme for
                        // and cannot otherwise see until they meet a link.
                        div {
                            class: "theme-swatch",
                            "aria-hidden": "true",
                            style: "background: {colours[0]}; color: {colours[1]};",
                            span { class: "swatch-body", "Aa" }
                            span { class: "swatch-link", style: "color: {colours[2]};", "Link" }
                        }
                        span { class: "theme-name", "{name}" }
                        // The Theme menu lists the reader's own themes
                        // under a heading of their own.
                        if mine { span { class: "theme-mine", "Yours" } }
                    }
                }
            }
            }
            div { class: "pane-actions",
                button {
                    class: "chip action",
                    onclick: move |_| viewer.write().begin_theme(None),
                    "New theme…"
                }
                button {
                    class: "chip action",
                    onclick: {
                        let worn = worn.clone();
                        move |_| viewer.write().begin_theme(Some(worn.clone()))
                    },
                    // A built-in is copied rather than edited, which is the
                    // app's own rule and its own wording: a shipped theme is
                    // written back on every run, so an edit in place would be
                    // silently reverted.
                    {if worn.built_in {
                        format!("Copy {}…", worn.name)
                    } else {
                        format!("Edit {}…", worn.name)
                    }}
                }
                button {
                    class: "chip action",
                    onclick: {
                        let post = post.clone();
                        move |_| theme_file_dialog(post.clone(), None)
                    },
                    "Import theme…"
                }
                button {
                    class: "chip action",
                    onclick: {
                        let post = post.clone();
                        let file = format!("{}.toml", worn.id);
                        move |_| theme_file_dialog(post.clone(), Some(file.clone()))
                    },
                    "Export theme…"
                }
                if !worn.built_in {
                    button {
                        class: "chip action danger",
                        onclick: {
                            let worn = worn.clone();
                            move |_| viewer.write().ask_delete_theme(worn.clone())
                        },
                        "Delete {worn.name}"
                    }
                }
            }
            div { class: "pane-actions",
                OpenPath { viewer, label: "Open themes folder".to_string(), path: folder }
            }
            // The palette new highlights are made in, and the way to the
            // window that chooses and edits them — which a selection's … and a
            // highlight's menu open too.
            h3 { class: "pane-group", "Highlight colours" }
            for problem in palettes_refused {
                Note { text: problem }
            }
            div { class: "palette-current",
                span { class: "palette-dots",
                    for (at, colour) in highlight_dots.iter().enumerate() {
                        span {
                            key: "{at}",
                            class: "palette-dot",
                            style: "background: {colour};",
                        }
                    }
                }
                span { class: "palette-name", "{highlight.name}" }
            }
            div { class: "pane-actions",
                button {
                    class: "chip action",
                    onclick: move |_| viewer.write().open_markup_colours(),
                    "Edit highlight colours…"
                }
                OpenPath { viewer, label: "Open palettes folder".to_string(), path: palettes_folder }
            }
            h3 { class: "pane-group", "Start screen" }
            SwitchField {
                label: "Decorative title",
                note: "Sets \u{201c}Moonowl\u{201d} and the line under it in ornamental type. You can also right-click the title to change this.".to_string(),
                on: decorative_title,
                onchange: move |on| viewer.write().set_decorative_title(on),
            }
        }
    }
}

/// The system's file dialog for a theme: `None` asks which file to import,
/// `Some(name)` where to export the worn theme under that name. On a thread
/// of its own and answered into the mailbox, for `Pick`'s reason — a modal
/// dialog re-enters winit's handler. Cancelling sends nothing.
fn theme_file_dialog(post: crate::emit::Post, export: Option<String>) {
    std::thread::spawn(move || {
        let dialog = rfd::FileDialog::new().add_filter("Moonowl theme", &["toml"]);
        use crate::emit::Event;
        let (event, chosen): (fn(String) -> Event, _) = match export {
            Some(name) => (Event::ExportTheme, dialog.set_file_name(name).save_file()),
            None => (Event::ImportTheme, dialog.pick_file()),
        };
        if let Some(path) = chosen {
            post.send(crate::emit::News {
                event: event(path.to_string_lossy().into_owned()),
                target: None,
            });
        }
    });
}

/// A theme being written, field by field.
///
/// Blitz has no colour input, so each colour is a [`ColorField`].
/// Seven fields, each with a sentence under it, the draft worn while it is
/// being written, and Cancel, Save and Delete at the foot.
#[component]
fn ThemeEditor(viewer: Signal<Viewer>, draft: crate::theme::Theme) -> Element {
    let post =
        use_hook(|| dioxus_core::try_consume_context::<crate::emit::Post>().unwrap_or_default());
    // Import and export stand still while there is something unsaved: export
    // writes the theme as saved, and import would put the draft down.
    let unsaved = viewer.read().draft_unsaved();
    let file = format!("{}.toml", draft.id);
    // What the page will actually use, which is what the fields have to show:
    // four of the seven are derived when the file does not name them, and a
    // field standing in with something else is the picker lying again.
    let shown = crate::palette::resolve(&draft, true);
    // A colour the draft names but Moonowl cannot read is shown as it is
    // written, so the reader sees why Save refuses it and can correct it.
    let bad = crate::palette::unreadable(&draft);
    let show = |field: &str, raw: Option<&String>, colour| {
        if bad.contains(&field) {
            raw.cloned().unwrap_or_default()
        } else {
            crate::palette::hex(colour)
        }
    };
    let fresh = draft.id.trim().is_empty();
    // While the document is not recoloured, the page keeps its printed text
    // and paper, which is easy to forget while choosing either colour.
    let printed = (!draft.recolor).then(|| {
        "While \"Recolour the document\" below is off, the page keeps the colours it was printed in, so this colour does not change it.".to_string()
    });

    rsx! {
        h3 { class: "pane-group", {if fresh { "New theme" } else { "Edit theme" }} }
        Field { label: "Name",
            TextField {
                value: draft.name.clone(),
                onchange: move |value| viewer.write().draft_set("name", value),
            }
        }
        Field {
            label: "Text",
            note: printed.clone(),
            ColorField {
                viewer,
                field: "text",
                value: show("text", Some(&draft.text), shown.text),
            }
        }
        Field {
            label: "Background",
            note: printed.clone(),
            ColorField {
                viewer,
                field: "background",
                value: show("background", Some(&draft.background), shown.background),
            }
        }
        Field {
            label: "Around the page",
            note: "The space beside and between pages, and behind the start screen. Unless you choose one, it is the background colour made a little darker.".to_string(),
            ColorField {
                viewer,
                field: "surround",
                value: show("surround", draft.surround.as_ref(), shown.surround),
            }
        }
        Field {
            label: "Menu bar and sidebar",
            note: "Unless you choose one, it is the background colour. If this colour is much darker or lighter than the background, their text uses the background colour instead.".to_string(),
            ColorField {
                viewer,
                field: "bars",
                value: show("bars", draft.bars.as_ref(), shown.bars),
            }
        }
        Field {
            label: "Accent",
            note: "Buttons that go ahead, switches that are on, the selected tab, and the page you are on in the thumbnails. Unless you choose a selection area, it is a wash of this colour.".to_string(),
            ColorField {
                viewer,
                field: "accent",
                value: show("accent", draft.accent.as_ref(), shown.accent),
            }
        }
        // Only while the document is recoloured: otherwise links keep the
        // colour they were printed in, and a field for one would do nothing.
        if draft.recolor {
            Field {
                label: "Links",
                note: "The colour of every link on the page, including links to other places in the document, such as the references.".to_string(),
                ColorField {
                    viewer,
                    field: "link",
                    upward: true,
                    value: show("link", draft.link.as_ref(), shown.link),
                }
            }
        }
        Field {
            label: "Selection area",
            note: "The colour behind text you select. Unless you choose one, it is a light wash of the accent colour over the background.".to_string(),
            ColorField {
                viewer,
                field: "selection_area",
                upward: true,
                value: show("selection_area", draft.selection_area.as_ref(), shown.selection_area),
            }
        }
        Field {
            label: "Selected text",
            note: "The colour of text you select. Unless you choose one, it is whichever of the text and background colours stands out more against the selection area.".to_string(),
            ColorField {
                viewer,
                field: "selection_text",
                upward: true,
                value: show("selection_text", draft.selection_text.as_ref(), shown.selection_text),
            }
        }
        SwitchField {
            label: "Recolour the document",
            note: "Off leaves every page exactly as printed.".to_string(),
            on: draft.recolor,
            onchange: move |on| viewer.write().draft_recolor(on),
        }
        div { class: "pane-actions",
            button {
                class: "chip action",
                onclick: move |_| viewer.write().cancel_theme(),
                "Cancel"
            }
            button {
                class: "chip action primary",
                onclick: move |_| viewer.write().save_theme(),
                "Save theme"
            }
            // A theme not yet on disk has nothing to export, and taking a file
            // in would throw away what is being made.
            if !fresh {
                button {
                    class: "chip action",
                    // Absent rather than "false": Blitz disables on the attribute alone.
                    disabled: unsaved.then_some("true"),
                    onclick: {
                        let post = post.clone();
                        move |_| if !unsaved { theme_file_dialog(post.clone(), None) }
                    },
                    "Import theme…"
                }
                button {
                    class: "chip action",
                    // Absent rather than "false": Blitz disables on the attribute alone.
                    disabled: unsaved.then_some("true"),
                    onclick: {
                        let post = post.clone();
                        let file = file.clone();
                        move |_| if !unsaved { theme_file_dialog(post.clone(), Some(file.clone())) }
                    },
                    "Export theme…"
                }
            }
            // Only a theme already on disk can be deleted: "New theme…" and a
            // copy of a built-in have not been saved yet.
            if !fresh {
                button {
                    class: "chip action danger",
                    onclick: move |_| viewer.write().ask_delete_theme(draft.clone()),
                    "Delete this theme"
                }
            }
        }
    }
}

/// A question before something that cannot be undone — "Delete Nord?",
/// "Break the signature?", "Remove all highlights?" — in a small window of
/// its own over whatever asked it. See [`crate::app::Asking`].
#[component]
pub(crate) fn Ask(viewer: Signal<Viewer>) -> Element {
    let held = viewer.read();
    let Some((title, says, other, go)) = held.asking.as_ref().map(|asked| {
        (
            asked.title.clone(),
            asked.says.clone(),
            match asked.other {
                crate::app::Other::Keep(keep) => Err(keep),
                crate::app::Other::Also(also, _) => Ok(also),
            },
            asked.go,
        )
    }) else {
        return rsx! {};
    };
    let ink = crate::palette::hex(held.palette().muted());
    let danger = crate::palette::hex(held.palette().negative());
    drop(held);
    rsx! {
        div {
            class: "window-scrim",
            onmousedown: move |event| {
                event.stop_propagation();
                viewer.write().close_asking();
            },
            div {
                class: "window ask-window",
                role: "dialog",
                "aria-modal": "true",
                "aria-label": "{title}",
                onmousedown: move |event| {
                    event.stop_propagation();
                    crate::app::window_menu(viewer, &event);
                },
                div { class: "window-bar",
                    span { class: "window-title", "{title}" }
                    button {
                        class: "chip window-close",
                        "aria-label": "Close",
                        onclick: move |_| { viewer.write().close_asking(); },
                        Icon { name: "close", stroke: ink.clone(), class: "rest" }
                        Icon { name: "close", stroke: danger.clone(), class: "hot" }
                    }
                }
                div { class: "ask-body",
                    p { class: "pane-lede", "{says}" }
                    div { class: "pane-actions ask-actions",
                        if let Ok(also) = other {
                            // Two ways to go ahead. The window's close button
                            // and Escape cancel; `go` is the default, so it
                            // takes the focus, and Enter presses it.
                            button {
                                class: "chip action ask-also",
                                onclick: move |_| viewer.write().go_also(),
                                "{also}"
                            }
                            button {
                                class: "chip action primary ask-go",
                                onmounted: move |event| {
                                    let task = event.data().set_focus(true);
                                    spawn(async move { let _ = task.await; });
                                },
                                onclick: move |_| viewer.write().go_ahead(),
                                "{go}"
                            }
                        } else if let Err(keep) = other {
                            // Going ahead loses something, so keeping it is
                            // the default: it takes the focus, and Enter
                            // presses it.
                            button {
                                class: "chip action ask-keep",
                                onmounted: move |event| {
                                    let task = event.data().set_focus(true);
                                    spawn(async move { let _ = task.await; });
                                },
                                onclick: move |_| { viewer.write().close_asking(); },
                                "{keep}"
                            }
                            button {
                                class: "chip action danger ask-go",
                                onclick: move |_| viewer.write().go_ahead(),
                                "{go}"
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The highlight palettes: which one new marks are made in, and the six
/// colours of it, each with the full picker. Opened from the … on the swatches
/// a selection brings up; the swatches stay under it and offer the palette as
/// it is being edited.
///
/// The palettes are files, kept as themes are (see `shelf.rs`): a shipped one
/// changed is saved as a copy, and one of the reader's own can be renamed and
/// deleted.
#[component]
pub(crate) fn MarkupColours(viewer: Signal<Viewer>) -> Element {
    let held = viewer.read();
    let palettes = held.store.palettes().to_vec();
    let chosen = held.store.highlight_palette().id.clone();
    let Some(draft) = held.palette_draft.clone() else {
        return rsx! {};
    };
    let unsaved = held.palette_unsaved();
    let colours: Vec<String> = draft
        .colors
        .iter()
        .map(|colour| crate::palette::offered(colour))
        .collect();
    let worn = held.palette();
    let ink = crate::palette::hex(worn.muted());
    let danger = crate::palette::hex(worn.negative());
    // **Opened over a highlight, the window can apply one of the six to it**:
    // a "Change colour…" window that could only edit the six, and not change
    // the colour, would not do what it says.
    let for_mark = held
        .mark_open
        .as_ref()
        .map(|(_, _, _, colour)| colour.clone());
    drop(held);
    rsx! {
        div {
            // Clear, as behind the theme editor: the highlights on the page
            // are what these colours are being chosen for.
            class: "window-scrim clear",
            onmousedown: move |event| {
                event.stop_propagation();
                viewer.write().close_markup_colours();
            },
            div {
                class: "window colours-window",
                role: "dialog",
                "aria-modal": "true",
                "aria-label": "Highlight colours",
                // A press anywhere in the window a picker is not puts the
                // picker away; the field stops the press itself.
                onmousedown: move |event| {
                    event.stop_propagation();
                    crate::app::window_menu(viewer, &event);
                    viewer.write().close_picker();
                },
                div { class: "window-bar",
                    span { class: "window-title", "Highlight colours" }
                    button {
                        class: "chip window-close",
                        "aria-label": "Close",
                        onclick: move |_| { viewer.write().close_markup_colours(); },
                        Icon { name: "close", stroke: ink.clone(), class: "rest" }
                        Icon { name: "close", stroke: danger.clone(), class: "hot" }
                    }
                }
                div { class: "colours-body",
                    p { class: "field-note",
                        if for_mark.is_some() {
                            "Apply one to this highlight, or change one to give it that colour. The palette keeps a change only when you save it."
                        } else {
                            "New highlights are made in the palette chosen here. Highlights already made keep their colours."
                        }
                    }
                    div { class: "palette-list", role: "listbox", "aria-label": "Palettes",
                        for one in palettes {
                            button {
                                key: "{one.id}",
                                class: if one.id == chosen { "palette-choice on" } else { "palette-choice" },
                                role: "option",
                                "aria-selected": if one.id == chosen { "true" } else { "false" },
                                "data-palette": "{one.id}",
                                onclick: {
                                    let id = one.id.clone();
                                    move |_| viewer.write().choose_palette(&id)
                                },
                                span { class: "palette-dots",
                                    for (at, colour) in one.colors.iter().enumerate() {
                                        // Through the parser, as every swatch here
                                        // is: a raw string is a colour CSS may not
                                        // read. And as it comes out on the page,
                                        // as the swatches under a selection are.
                                        span {
                                            key: "{at}",
                                            class: "palette-dot",
                                            style: "background: {worn.mark_shown(colour)};",
                                        }
                                    }
                                }
                                span { class: "palette-name", "{one.name}" }
                                if one.id == chosen {
                                    span { class: "palette-current-tag", "Current" }
                                }
                            }
                        }
                    }
                    div { class: "colours-row",
                        span { class: "colours-label", "Name" }
                        TextField {
                            label: "Name",
                            value: draft.name.clone(),
                            onchange: move |name| viewer.write().set_palette_name(name),
                        }
                    }
                    for (index, (key, colour)) in crate::app::PALETTE_FIELDS.iter().zip(colours).enumerate() {
                        div { key: "{key}", class: "colours-row",
                            span { class: "colours-label", "Colour {index + 1}" }
                            ColorField {
                                viewer,
                                label: "Colour {index + 1}",
                                field: *key,
                                upward: index >= 3,
                                value: colour.clone(),
                                onchange: move |hex: String| viewer.write().set_markup_color(index + 1, hex),
                            }
                            if worn.recolor {
                                if let Some(rgb) = crate::palette::read_colour(&colour) {
                                    span {
                                        class: "colours-on-page",
                                        title: "On the page",
                                        style: "background: {crate::palette::hex(worn.on_page(rgb))};",
                                    }
                                }
                            }
                            if let Some(wearing) = for_mark.as_ref() {
                                if wearing.eq_ignore_ascii_case(&colour) {
                                    span { class: "chip action colours-use in-use", "In use" }
                                } else {
                                    button {
                                        class: "chip action colours-use",
                                        onclick: move |_| viewer.write().use_markup_colour(&colour),
                                        "Apply"
                                    }
                                }
                            }
                        }
                    }
                    // Why the picker's knob stops short of the foot of the
                    // square: see `palette::legible`.
                    p { class: "field-note",
                        "Colours stop short of the darkest shades, so the words under a highlight stay readable here and in other PDF readers."
                    }
                    div { class: "pane-actions",
                        if unsaved {
                            button {
                                class: "chip action primary",
                                onclick: move |_| { viewer.write().save_palette(); },
                                {if draft.built_in { "Save as a copy" } else { "Save palette" }}
                            }
                            button {
                                class: "chip action",
                                onclick: move |_| viewer.write().discard_palette(),
                                "Discard changes"
                            }
                        } else {
                            button {
                                class: "chip action",
                                onclick: move |_| viewer.write().new_palette(),
                                "New palette"
                            }
                            if !draft.built_in {
                                button {
                                    class: "chip action",
                                    onclick: move |_| viewer.write().ask_delete_palette(),
                                    "Delete palette"
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// **A plain key typed into a field is not a shortcut**, and every field in
/// this reader has to say so for itself.
///
/// The root's `onkeydown` hears every key in the window, because that is how a
/// key with nothing focused reaches the reader at all — see the root element in
/// `app.rs`. A field with the focus therefore gets its keystroke *and* so does
/// the keymap, so without this, typing a name into the theme editor would
/// scroll the document behind it: `space` is a screen down and `d` is half of
/// one.
///
/// The field's editing chords stay in it, as [`crate::app::field_keeps`] keeps
/// them: ⌘Z here undoes the typing, never a highlight. Any other chord is let
/// through, so that ⌘, still closes Settings from inside a field.
fn typing_is_not_a_shortcut(event: &KeyboardEvent, root: crate::app::RootFocus) {
    // **Escape leaves the field, and that is all it does here.** Escape is the
    // way out of the window the field is in only once there is nothing nearer
    // to leave, and a field is nearer. Let through to the root's handler, it
    // would close the window, and thinking better of six hexadecimal digits
    // would take the whole theme editor with it.
    //
    // So the keyboard goes back to the reader instead, which is what makes the
    // *next* Escape mean the picker and the one after it mean the window —
    // `Action::Dismiss` outward in the order the reader arrived at them, with
    // the field as its innermost step. The stepper says the same thing by
    // handling Escape itself.
    //
    // Enter leaves the field too. Every field here keeps what is typed as it
    // is typed (or, for a colour, when the field is left), so leaving is all
    // that is left for Enter to do.
    let modifiers = event.modifiers();
    if event.key() == Key::Escape || (event.key() == Key::Enter && crate::keymap::plain(modifiers))
    {
        event.stop_propagation();
        crate::app::leave_field(root);
        return;
    }
    // Through `plain`, which knows ⌘ arrives as SUPER rather than META: read
    // by hand here it counted as typing, and ⌘, never left a field.
    if crate::keymap::plain(modifiers)
        || crate::keymap::edits_a_field(&event.key(), event.code(), modifiers)
    {
        event.stop_propagation();
    }
}

/// A key pressed in a search field. Escape empties the field first, and leaves
/// it only once it is empty.
fn search_key(event: &KeyboardEvent, mut typed: Signal<String>, root: crate::app::RootFocus) {
    if event.key() == Key::Escape && !typed.peek().is_empty() {
        event.stop_propagation();
        typed.set(String::new());
    } else {
        typing_is_not_a_shortcut(event, root);
    }
}

/// A line of text somebody types.
///
/// What is typed is taken as it is typed, so Enter only leaves the field.
#[component]
pub(crate) fn TextField(
    value: String,
    /// What it is, for a screen reader, outside a [`Field`].
    #[props(default)]
    label: Option<String>,
    onchange: EventHandler<String>,
) -> Element {
    let root: crate::app::RootFocus = use_context();
    rsx! {
        input {
            class: "text-field",
            "aria-label": named(label),
            r#type: "text",
            value: "{value}",
            oninput: move |event| onchange.call(event.value()),
            onkeydown: move |event: KeyboardEvent| typing_is_not_a_shortcut(&event, root),
        }
    }
}

/// A colour as typed into a hex field: what the parser reads, or the same
/// digits with the `#` a copied colour so often comes without.
fn typed_colour(text: &str) -> Option<crate::palette::Rgb> {
    let text = text.trim();
    crate::palette::read_colour(text).or_else(|| crate::palette::read_colour(&format!("#{text}")))
}

/// The colours the picker keeps ready to hand, in the order they are laid out:
/// eight greys, then ten hues in four steps each from pale to deep.
///
/// **A shortcut, not the picker.** Forty colours is enough to land on something
/// close in one press, and the square and the strip above them are how any
/// other colour is reached.
const SWATCHES: &[&str] = &[
    "#ffffff", "#f2f3f5", "#d9dce1", "#b4b9c1", "#868d99", "#575d68", "#2f3237", "#000000",
    "#fde2e2", "#f2a2a2", "#d64545", "#8f2020", "#fdeada", "#f4bc80", "#d97a1c", "#8c4a0a",
    "#fdf6d3", "#f0dd8a", "#c9a227", "#7d6410", "#e3f3dd", "#a8d99a", "#4f9e3f", "#2c5f22",
    "#daf1ee", "#8fd3cb", "#2f9c8e", "#175c53", "#dcecfa", "#9ec9ee", "#2f7fc4", "#174d7a",
    "#e2e2f7", "#a9a9e4", "#5a5ac0", "#333376", "#f2dcf3", "#d9a4dd", "#a44eb0", "#6b2f72",
];

/// The saturation/value square and the hue strip, in CSS pixels.
///
/// Numbers rather than a measurement, because the measurement is not
/// available: a pointer's position has to become a fraction of the box, and
/// the box cannot be measured from inside an event handler. So the size is
/// written here and nowhere else — inlined into the element's own `style`,
/// exactly as the Sign window's pad is, because a box sized in the stylesheet
/// and read in Rust is two numbers that have to agree and a handler that is
/// wrong by their difference. Border-box sizes, which is what
/// `element_coordinates` measures against. The width is the swatch grid's
/// own: eight of 24 with 4 between them (`.color-grid`).
const SQUARE_W: f64 = 220.0;
const SQUARE_H: f64 = 116.0;
const STRIP_H: f64 = 18.0;

/// The three `background` lists that draw one position marker.
///
/// Kept together because they are only correct together: the images, their
/// positions and their sizes are three parallel lists, and one layer is the
/// same index in each.
struct Marker {
    image: String,
    position: String,
    size: String,
}

/// A marker on the square or the strip, as three stacked background layers —
/// a dark outline, a white ring inside it, and the picked colour in the
/// middle, so that it reads on a white corner and a black one alike.
///
/// **Background layers rather than child elements**, and that is the one
/// non-obvious decision here: a child on top of the square is what the pointer
/// hits, and Blitz measures element coordinates against the node that was hit
/// — so the square's arithmetic would be reading offsets from the marker.
///
/// **Not a `radial-gradient`.** Blitz resolves a radial gradient's centre in
/// CSS pixels and adds it to a rectangle already in device pixels, so on a 2×
/// display the ring lands at half the offset. `background-position` and
/// `background-size` are both scaled before use, and `linear-gradient(c, c)`
/// is a flat fill, so a marker built from those is drawn where it was put at
/// any scale.
///
/// The centre is held half a marker inside the box: a layer is clipped to its
/// element, so an unclamped marker on a fully black or fully saturated colour
/// would be a sliver against the edge — which is exactly when somebody is
/// looking for it.
fn marker(x: f64, y: f64, width: f64, height: f64, fill: crate::palette::Rgb) -> Marker {
    /// Half the outermost square, which is how far in the centre is held.
    const REACH: f64 = 8.0;

    let x = x.clamp(REACH, width - REACH);
    let y = y.clamp(REACH, height - REACH);
    let fill = crate::palette::hex(fill);
    let corner = |inset: f64| format!("{:.1}px {:.1}px", x - inset, y - inset);

    Marker {
        image: format!(
            "linear-gradient({fill}, {fill}), \
             linear-gradient(#ffffff, #ffffff), \
             linear-gradient(rgba(0,0,0,0.55), rgba(0,0,0,0.55))"
        ),
        position: format!("{}, {}, {}", corner(4.0), corner(6.0), corner(REACH)),
        size: "8px 8px, 12px 12px, 16px 16px".to_string(),
    }
}

/// A colour as the picker holds it: hue in degrees, the rest on 0…1.
#[derive(Clone, Copy, PartialEq)]
struct Hsv {
    hue: f64,
    saturation: f64,
    value: f64,
}

fn to_hsv(rgb: crate::palette::Rgb) -> Hsv {
    let (r, g, b) = (
        f64::from(rgb[0]) / 255.0,
        f64::from(rgb[1]) / 255.0,
        f64::from(rgb[2]) / 255.0,
    );
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let span = max - min;
    let hue = if span == 0.0 {
        0.0
    } else if max == r {
        60.0 * (((g - b) / span) % 6.0)
    } else if max == g {
        60.0 * ((b - r) / span + 2.0)
    } else {
        60.0 * ((r - g) / span + 4.0)
    };
    Hsv {
        hue: if hue < 0.0 { hue + 360.0 } else { hue },
        saturation: if max == 0.0 { 0.0 } else { span / max },
        value: max,
    }
}

fn from_hsv(hsv: Hsv) -> crate::palette::Rgb {
    let Hsv {
        hue,
        saturation,
        value,
    } = hsv;
    let sector = hue.rem_euclid(360.0) / 60.0;
    let span = value * saturation;
    let middle = span * (1.0 - (sector % 2.0 - 1.0).abs());
    let base = value - span;
    let (r, g, b) = match sector as u32 {
        0 => (span, middle, 0.0),
        1 => (middle, span, 0.0),
        2 => (0.0, span, middle),
        3 => (0.0, middle, span),
        4 => (middle, 0.0, span),
        _ => (span, 0.0, middle),
    };
    let channel = |part: f64| ((part + base) * 255.0).round().clamp(0.0, 255.0) as u8;
    [channel(r), channel(g), channel(b)]
}

/// A colour: what it looks like, the six digits that say so, and a grid of
/// colours to point at instead.
///
/// **The field takes anything, and complains rather than correcting.**
/// Rewriting a keystroke that does not parse would put back under the caret
/// what a Backspace just took out. What is typed stays typed — marked as
/// unreadable while it is — and Enter or leaving the field puts the last
/// readable colour back if what is in the box is not one. A colour that *does*
/// parse is passed on as it is typed, so the window recolours under the hand.
///
/// The hex field takes every notation the renderer reads rather than only the
/// long one — a theme file may perfectly well say `#fff` — and what leaves
/// here is always the six-digit form, because that is what is written back to
/// the file.
#[component]
pub(crate) fn ColorField(
    viewer: Signal<Viewer>,
    /// The theme file's own name for this colour, which is both what a change
    /// is written to and which picker is open. See [`Viewer::draft_set`] and
    /// [`Viewer::picking`].
    field: &'static str,
    value: String,
    /// What the colour is of, for a screen reader, outside a [`Field`].
    #[props(default)]
    label: Option<String>,
    /// Where a change goes, when it is not a theme draft — the highlight
    /// colours write straight to the settings.
    #[props(default)]
    onchange: Option<EventHandler<String>>,
    /// Open the picker above the field rather than below: for the last few
    /// fields of a page, where below is past the end of what scrolls, and
    /// Blitz neither scrolls to nor hit-tests it.
    #[props(default)]
    upward: bool,
) -> Element {
    let root: crate::app::RootFocus = use_context();
    let open = viewer.read().picking == Some(field);
    let mut change = move |hex: String| match onchange.as_ref() {
        Some(onchange) => onchange.call(hex),
        None => viewer.write().draft_set(field, hex),
    };
    // What is in the box while it is being typed in, and nothing when it is
    // not: the same shape as the stepper's, one field along, and for the same
    // reason — Blitz's `set_text` moves no caret, so a value written back
    // under the caret puts it at the front.
    let mut typed = use_signal(|| None::<String>);
    let showing = typed.read().clone().unwrap_or_else(|| value.clone());
    // Empty is a colour of its own: one derived from the others.
    let unreadable = !showing.trim().is_empty() && typed_colour(&showing).is_none();
    // Leaving the field, whether by Enter or by pressing elsewhere: what is
    // readable is kept, and what is not is dropped for what the theme has.
    let mut settle = move || typed.set(None);

    // **Where the square and the strip are pointed, which is not simply read
    // off the colour.** The round trip through hue, saturation and value is
    // lossy exactly where a picker is used — a grey has no hue, black has
    // neither hue nor saturation — so a square dragged into its own left edge
    // would snap the strip to red and strand whoever was dragging it.
    //
    // So the picker remembers what it last wrote, and that stands wherever the
    // colour cannot say. A colour arriving from anywhere else — the hex field,
    // a swatch, another theme opened into the same fields — is told apart by
    // not being what the remembered one would produce, and is read afresh.
    let picked = crate::palette::read_colour(&value).unwrap_or([0, 0, 0]);
    let mut kept = use_signal(|| to_hsv(picked));
    let hsv = if from_hsv(*kept.peek()) == picked {
        *kept.peek()
    } else {
        // Read afresh, but what the colour cannot say is still the
        // picker's: a grey has no hue and black no saturation either, and a
        // highlight's colour comes back lifted to a grey from a drag along
        // the square's left edge.
        let mut read = to_hsv(picked);
        let was = *kept.peek();
        if read.saturation == 0.0 {
            read.hue = was.hue;
        }
        if read.value == 0.0 {
            read.hue = was.hue;
            read.saturation = was.saturation;
        }
        read
    };
    // A press takes hold and a release lets go; `peek` rather than a read,
    // because a drag must not re-render the window on every move.
    let mut dragging = use_signal(|| false);

    let mut apply = move |next: Hsv| {
        kept.set(next);
        typed.set(None);
        change(crate::palette::hex(from_hsv(next)));
    };
    let mut pick_square = move |event: MouseEvent| {
        let on = event.element_coordinates();
        apply(Hsv {
            saturation: (on.x / SQUARE_W).clamp(0.0, 1.0),
            value: 1.0 - (on.y / SQUARE_H).clamp(0.0, 1.0),
            ..hsv
        });
    };
    let mut pick_strip = move |event: MouseEvent| {
        let on = event.element_coordinates();
        apply(Hsv {
            hue: (on.x / SQUARE_W).clamp(0.0, 1.0) * 360.0,
            ..hsv
        });
    };

    let square_mark = marker(
        hsv.saturation * SQUARE_W,
        (1.0 - hsv.value) * SQUARE_H,
        SQUARE_W,
        SQUARE_H,
        picked,
    );
    // The hue itself, at full saturation and value: what the square washes
    // white and black over, and what the strip's own marker is filled with.
    let pure = from_hsv(Hsv {
        hue: hsv.hue,
        saturation: 1.0,
        value: 1.0,
    });
    let strip_mark = marker(
        hsv.hue / 360.0 * SQUARE_W,
        STRIP_H / 2.0,
        SQUARE_W,
        STRIP_H,
        pure,
    );
    let pure = crate::palette::hex(pure);
    // Through the parser, like every colour shown: the raw string is whatever
    // a hand-edited file says, and CSS reads things the renderer cannot.
    let swatch = crate::palette::hex(picked);

    rsx! {
        span { class: "color-field",
            // Said, not only shown in red: what the field wants is not
            // obvious to somebody who has never typed a colour.
            if unreadable {
                span { class: "color-hint", "Like #2f3237" }
            }
            button {
                class: "color-swatch",
                "aria-label": "Choose a colour",
                style: "background: {swatch};",
                // The window closes a picker on any press; this press is the
                // one that opens or closes it, so it must not reach the window.
                onmousedown: move |event| event.stop_propagation(),
                onclick: move |_| viewer.write().toggle_picker(field),
            }
            input {
                class: if unreadable { "text-field color-hex unreadable" } else { "text-field color-hex" },
                "aria-label": named(label),
                r#type: "text",
                value: "{showing}",
                onkeydown: move |event: KeyboardEvent| {
                    if !crate::keymap::plain(event.modifiers()) {
                        return;
                    }
                    match event.key() {
                        // Enter and Escape both finish with this field. A
                        // readable colour stands, anything else is replaced
                        // by the last colour, and the keyboard goes back to
                        // the reader. Saving the theme is the Save button's
                        // job. The picker below is the next Escape's business;
                        // see `typing_is_not_a_shortcut`.
                        Key::Enter | Key::Escape => {
                            settle();
                            typing_is_not_a_shortcut(&event, root);
                        }
                        _ => typing_is_not_a_shortcut(&event, root),
                    }
                },
                onblur: move |_| settle(),
                oninput: move |event| {
                    let text = event.value();
                    if let Some(read) = typed_colour(&text) {
                        change(crate::palette::hex(read));
                    } else if text.trim().is_empty() {
                        // Emptied: a colour that is derived goes back to being.
                        change(String::new());
                    }
                    typed.set(Some(text));
                },
            }
            if open {
                div { class: if upward { "color-picker up" } else { "color-picker" },
                    onmousedown: move |event| event.stop_propagation(),
                    // **Four background layers**, which is what a saturation/
                    // value square is with no `<canvas>` to draw one in: the
                    // marker, black washed up from the foot, white washed in
                    // from the left, and the hue itself as a gradient from one
                    // colour to the same colour — a flat fill, written that way
                    // so every layer is an image and the three lists line up
                    // entry for entry.
                    div {
                        class: "color-square",
                        "data-square": "true",
                        style: "width: {SQUARE_W}px; height: {SQUARE_H}px; \
                            background-image: {square_mark.image}, \
                            linear-gradient(to top, #000000, rgba(0,0,0,0)), \
                            linear-gradient(to right, #ffffff, rgba(255,255,255,0)), \
                            linear-gradient({pure}, {pure}); \
                            background-position: {square_mark.position}, 0px 0px, 0px 0px, 0px 0px; \
                            background-size: {square_mark.size}, auto, auto, auto; \
                            background-repeat: no-repeat;",
                        onmousedown: move |event: MouseEvent| {
                            event.stop_propagation();
                            dragging.set(true);
                            pick_square(event);
                        },
                        onmousemove: move |event: MouseEvent| {
                            if *dragging.peek() {
                                pick_square(event);
                            }
                        },
                        onmouseup: move |_| dragging.set(false),
                        onmouseleave: move |_| dragging.set(false),
                    }
                    div {
                        class: "color-strip",
                        "data-strip": "true",
                        style: "width: {SQUARE_W}px; height: {STRIP_H}px; \
                            background-image: {strip_mark.image}, \
                            linear-gradient(to right, #ff0000, #ffff00, #00ff00, #00ffff, #0000ff, #ff00ff, #ff0000); \
                            background-position: {strip_mark.position}, 0px 0px; \
                            background-size: {strip_mark.size}, auto; \
                            background-repeat: no-repeat;",
                        onmousedown: move |event: MouseEvent| {
                            event.stop_propagation();
                            dragging.set(true);
                            pick_strip(event);
                        },
                        onmousemove: move |event: MouseEvent| {
                            if *dragging.peek() {
                                pick_strip(event);
                            }
                        },
                        onmouseup: move |_| dragging.set(false),
                        onmouseleave: move |_| dragging.set(false),
                    }
                    div { class: "color-grid", role: "listbox", "aria-label": "Colours",
                        for swatch in SWATCHES.iter().copied() {
                            button {
                                key: "{swatch}",
                                class: if swatch.eq_ignore_ascii_case(&value) { "color-choice on" } else { "color-choice" },
                                "aria-label": "{swatch}",
                                style: "background: {swatch};",
                                onclick: move |_| {
                                    viewer.write().close_picker();
                                    if let Some(rgb) = crate::palette::read_colour(swatch) {
                                        apply(to_hsv(rgb));
                                    }
                                },
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn WindowPage(viewer: Signal<Viewer>, frame: crate::app::Frame) -> Element {
    let held = viewer.read();
    let toolbar = held.toolbar;
    let sidebar = held.sidebar_open;
    let search_sidebar = held.store.flag("search_shows_sidebar");
    let width = held.sidebar_width;
    let full = held.full_screen;
    let presenting = held.presenting;
    // Read off the keymap, as every menu does, so a rebound key shows the
    // key it was bound to rather than the one it shipped with.
    let key_toolbar = held.chord_for(Action::Toolbar);
    let key_sidebar = held.chord_for(Action::Sidebar);
    let key_full = held.chord_for(Action::Fullscreen);
    let key_present = held.chord_for(Action::Present);
    let (key_larger, key_smaller) = (
        held.chord_for(Action::UiLarger),
        held.chord_for(Action::UiSmaller),
    );
    let ui = held.ui_scale();
    let by_file = held.store.by_file_name();
    drop(held);

    rsx! {
        h2 { class: "pane-title", "Window" }
        Field {
            label: "Name documents by",
            note: "In the menu bar, the window's title and the list of recent documents, and in a quote copied with its page number. A document without a usable title is named by its file either way.",
            Segmented {
                default: "title",
                options: vec![
                    ("title".into(), "Title".into()),
                    ("file".into(), "File name".into()),
                ],
                chosen: if by_file { "file".to_string() } else { "title".to_string() },
                onchange: move |value: String| viewer.write().set_name_by_file(value == "file"),
            }
        }
        Field {
            label: "Interface size",
            note: format!(
                "Everything but the document, larger or smaller.{}{}",
                press(&key_larger, "make it larger"),
                press(&key_smaller, "make it smaller"),
            ),
            Stepper {
                value: ui * 100.0, min: 80.0, max: 200.0, step: 10.0, unit: "%",
                live: false,
                onchange: move |value: f64| viewer.write().set_ui_scale(value / 100.0),
            }
        }
        SwitchField {
            label: "Show menu bar",
            note: format!("The bar along the top. If hidden, the top edge of the window brings it back.{}", press(&key_toolbar, "show or hide it")),
            on: toolbar,
            onchange: move |_| viewer.write().toggle_toolbar(),
        }
        SwitchField {
            label: "Show sidebar",
            note: format!("Chapters and page thumbnails, down the left.{}", press(&key_sidebar, "show or hide it")),
            on: sidebar,
            onchange: move |_| viewer.write().toggle_sidebar(),
        }
        SwitchField {
            label: "Make search show sidebar",
            note: "Any results open in the sidebar and close with the search bar. If turned off, the count in the search bar still opens them.",
            on: search_sidebar,
            onchange: move |on| viewer.write().set_flag("search_shows_sidebar", on),
        }
        Field {
            label: "Sidebar width",
            note: "It can also be dragged by its edge.",
            Stepper {
                value: width, min: crate::sidebar::MIN_WIDTH, max: crate::sidebar::MAX_WIDTH, step: 8.0, unit: "px",
                live: false,
                onchange: move |value| viewer.write().set_sidebar_width(value),
            }
        }
        // Both of these are the *window's* rather than the page's, so throwing
        // one is an `Ask` — which is why this component takes the `Frame` the
        // reader holds.
        SwitchField {
            label: "Full screen",
            note: format!("Press Escape to leave it.{}", press(&key_full, "go in or out")),
            on: full,
            onchange: {
                let frame = frame.clone();
                move |on| {
                    viewer.write().set_full_screen(on);
                    frame.ask(crate::app::Ask::FullScreen(on));
                }
            },
        }
        SwitchField {
            label: "Presenting",
            note: format!("Full screen with nothing else on it. Press Escape to stop.{}", press(&key_present, "start or stop")),
            on: presenting,
            onchange: {
                let frame = frame.clone();
                move |on| {
                    let full = viewer.write().present(on);
                    frame.ask(crate::app::Ask::FullScreen(full));
                }
            },
        }
    }
}

#[component]
fn Keyboard(viewer: Signal<Viewer>) -> Element {
    // **Drawn from the keymap, never from a list of its own.** A hand-written
    // table drifts, and cannot know about a key the reader rebound. Every
    // row here is an action out of `keymap.rs` with whatever `keys.toml` gave
    // it, so the page is a view of what the reader will actually get.
    let held = viewer.read();
    let keymap = held.keymap.clone();
    let query = use_context::<Filter>().0.read().clone();
    let keys_file = held.store.dir().join("keys.toml").display().to_string();
    drop(held);
    let mac = keymap.mac();

    rsx! {
        h2 { class: "pane-title", "Keyboard" }
        // What could not be read comes first: a key that does nothing is
        // otherwise found out about by pressing it.
        if !keymap.problems.is_empty() {
            h3 { class: "pane-group", "In your keys.toml" }
            for problem in keymap.problems.clone() {
                Note { text: problem }
            }
        }
        for group in keymap::GROUPS {
            {
                let rows: Vec<(String, String)> = keymap::every()
                    .filter(|spec| spec.group == group)
                    .filter_map(|spec| {
                        let chords = keymap.by_action.get(&spec.id)?;
                        if chords.is_empty() {
                            return None;
                        }
                        let shown = chords
                            .iter()
                            .map(|chord| keymap::describe_binding(chord, mac))
                            .collect::<Vec<_>>()
                            .join("  or  ");
                        Some((spec.label.to_string(), shown))
                    })
                    .filter(|(what, chord)| matches(&query, &format!("{what} {chord}")))
                    .collect();
                rsx! {
                    if !rows.is_empty() {
                        h3 { class: "pane-group matched", Hit {} "{group.as_str()}" }
                        div { class: "keys matched",
                            for (what, chord) in rows {
                                span { key: "{what}", class: "key-what", "{what}" }
                                span { class: "key-chord", "{chord}" }
                            }
                        }
                    }
                }
            }
        }
        {
            let rows: Vec<(&str, &str)> = [
                ("Bring the menu bar back when it is hidden", "The top edge of the window"),
                ("Open something else you have been reading", "Open… in the bar"),
                ("Move a page that is wider than the window", "Two fingers across, or ⇧ and the wheel"),
            ]
            .into_iter()
            .filter(|(what, how)| matches(&query, &format!("{what} {how}")))
            .collect();
            rsx! {
                if !rows.is_empty() {
                    h3 { class: "pane-group matched", Hit {} "Without the keyboard" }
                    div { class: "keys matched",
                        for (what, how) in rows {
                            span { key: "{what}", class: "key-what", "{what}" }
                            span { class: "key-chord", "{how}" }
                        }
                    }
                }
            }
        }
        h3 { class: "pane-group", "Changing shortcuts" }
        Note { text: "Every shortcut is listed in keys.toml in your config folder, commented out. Uncomment a line and change its keys, then press Reload." }
        div { class: "pane-actions",
            // The file itself, opened in whatever edits text here. It is beside
            // Reload because the two are one gesture — change the file, then
            // say so.
            OpenPath {
                viewer,
                label: "Open keys file".to_string(),
                path: keys_file,
            }
            button {
                class: "chip action",
                onclick: move |_| viewer.write().reload_keys(),
                "Reload"
            }
        }
    }
}

#[component]
fn About(viewer: Signal<Viewer>) -> Element {
    let held = viewer.read();
    let config = held.store.dir().display().to_string();
    let themes = held.store.themes_dir().display().to_string();
    let settings_file = held.store.dir().join("settings.toml").display().to_string();
    drop(held);
    let licenses = licenses_dir();
    let away = use_hook(|| {
        dioxus_core::try_consume_context::<crate::app::Away>()
            .unwrap_or_else(crate::app::Away::to_the_system)
    });

    rsx! {
        h2 { class: "pane-title", "Moonowl" }
        p { class: "pane-lede", "A calm place to read." }
        Note { text: "Your settings and themes are stored in plain text on this computer and not sent anywhere else." }
        div { class: "keys",
            span { class: "key-what", "Version" }
            span { class: "key-chord", {env!("CARGO_PKG_VERSION")} }
            span { class: "key-what", "Made by" }
            span { class: "key-chord", "Lukas Jung using Claude" }
            span { class: "key-what", "Settings and keys" }
            span { class: "key-chord", "{config}" }
            span { class: "key-what", "Themes" }
            span { class: "key-chord", "{themes}" }
        }
        div { class: "pane-actions",
            button {
                class: "chip action github",
                onclick: move |_| away.open("https://github.com/lhdjung/moonowl"),
                "Browse source code"
            }
            OpenPath {
                viewer,
                label: "Open settings file".to_string(),
                path: settings_file,
            }
            OpenPath {
                viewer,
                label: "Open themes folder".to_string(),
                path: themes.clone(),
            }
            if let Some(path) = licenses {
                OpenPath {
                    viewer,
                    label: "Open licences folder".to_string(),
                    path,
                }
            }
        }
    }
}

/// Where the installer put the licence notices — pdfium's and its libraries',
/// and the app's own — or `None` from a bare `cargo run`, which has none.
///
/// The same three places `pdfium.rs` looks for the library, one level over:
/// `Contents/Resources` in the `.app`, `/usr/lib/Moonowl` beside `/usr/bin`,
/// and the executable's own directory on Windows. `Cargo.toml` says why the
/// folder exists.
fn licenses_dir() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    [
        dir.join("../Resources/licenses"),
        dir.join("../lib/Moonowl/licenses"),
        dir.join("licenses"),
    ]
    .into_iter()
    .find(|d| d.is_dir())
    .map(|d| d.display().to_string())
}

/// A button that hands a path to whatever the platform opens it with.
///
/// Three of these, and all three are about the same thing: the files this
/// reader keeps are plain text, and the point of saying so is that they can be
/// opened. Through [`crate::app::Reveal`], which is the one door in this crate
/// that starts another program — so a test writes the path down instead.
#[component]
fn OpenPath(viewer: Signal<Viewer>, label: String, path: String) -> Element {
    let reveal = use_hook(|| {
        dioxus_core::try_consume_context::<crate::app::Reveal>()
            .unwrap_or_else(crate::app::Reveal::to_the_system)
    });
    rsx! {
        button {
            class: "chip action",
            onclick: move |_| {
                if let Err(said) = reveal.show(&path) {
                    viewer.write().notice = said;
                }
            },
            "{label}"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An AppImage names its own file, and a program started from another
    /// one's AppImage is not taken for that one.
    #[test]
    fn only_the_apps_own_appimage_is_named() {
        let path = |path: &str| Some(std::path::PathBuf::from(path));
        let named = |exe| {
            program_file(
                path("/apps/One.AppImage"),
                path("/tmp/.mount_One"),
                path(exe),
            )
        };
        assert_eq!(
            named("/tmp/.mount_One/usr/bin/Moonowl"),
            path("/apps/One.AppImage")
        );
        assert_eq!(named("/usr/bin/Moonowl"), path("/usr/bin/Moonowl"));
        assert_eq!(
            program_file(None, None, path("/usr/bin/Moonowl")),
            path("/usr/bin/Moonowl")
        );
    }
}
