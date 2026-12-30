//! The windows over the reader that ask or tell one thing: the document's
//! details, the report window, the Sign window, and the password prompt.
//!
//! Each is shown only while it is open, and reads what it shows off the
//! viewer in a memo, so that a write to the viewer that changes none of it,
//! such as a frame of a scroll behind the window, renders nothing.

use super::*;

/// The close button every one of these windows has in its bar: the quiet
/// cross, and the red one for while the pointer is over it. An icon's stroke
/// is an attribute, never the cascade (see [`Icon`]), so both crosses are
/// drawn and `:hover` picks one — `.icon.hot` in `styles.rs`. A flag set on
/// `mouseenter` misses the button that appears under a pointer that has not
/// moved.
fn shades(held: &Viewer) -> (String, String) {
    let wearing = held.palette();
    (
        crate::palette::hex(wearing.muted()),
        crate::palette::hex(wearing.negative()),
    )
}

#[component]
pub(super) fn DetailsWindow(viewer: Signal<Viewer>) -> Element {
    let shown = use_memo(move || {
        let held = viewer.read();
        let (ink, danger) = shades(&held);
        let shelf_name = held.store.title().to_string();
        // The details that can be changed are fields, and not rows as well. A
        // document whose details cannot change shows them all as rows, and why.
        let refused = held.details_refused();
        let draft = held.details_draft.clone();
        let title = (refused.is_some() && !draft.title.is_empty())
            .then(|| ("Title".to_string(), draft.title.clone()));
        let details_rows: Vec<(String, String)> = (title.into_iter())
            .chain(held.details())
            .filter(|(label, _)| refused.is_some() || (label != "Author" && label != "Subject"))
            .collect();
        let fields = match refused {
            Some(_) => Vec::new(),
            None => vec![
                (0, "Title", draft.title),
                (1, "Author", draft.author),
                (2, "Subject", draft.subject),
            ],
        };
        (ink, danger, shelf_name, refused, details_rows, fields)
    });
    let (ink, danger, shelf_name, refused, details_rows, fields) = shown();
    rsx! {
        div {
            class: "window-scrim",
            // Details typed and not saved are not thrown away by a press
            // that missed the window.
            onmousedown: move |event| {
                event.stop_propagation();
                if !viewer.read().details_unsaved() {
                    viewer.write().close_details();
                }
            },
            div {
                class: "window details-window",
                role: "dialog",
                "aria-modal": "true",
                "aria-label": "Information",
                onmousedown: move |event| {
                    event.stop_propagation();
                    window_menu(viewer, &event);
                },
                div { class: "window-bar",
                    span { class: "window-title", "Information" }
                    button {
                        class: "chip window-close",
                        "aria-label": "Close",
                        onclick: move |_| { viewer.write().close_details(); },
                        Icon { name: "close", stroke: ink.clone(), class: "rest" }
                        Icon { name: "close", stroke: danger.clone(), class: "hot" }
                    }
                }
                // `.window-pane`, not `.note-body`: this is rows that
                // can outrun the window, where a note is a paragraph
                // that cannot. The padding and the scroll come with the
                // class.
                // The pane asks for the keyboard rather than each field: the
                // last element that asks wins, so three fields that asked
                // sent every key to the third.
                div { class: "window-pane details-body", "data-keyboard": "details",
                    h2 { class: "pane-title details-name", "{shelf_name}" }
                    for (which, label, value) in fields {
                        div { class: "details-row", key: "{label}",
                            span { class: "details-label", "{label}" }
                            input {
                                class: "details-field",
                                r#type: "text",
                                value: "{value}",
                                "aria-label": "{label}",
                                "data-detail": "{which}",
                                oninput: move |event| viewer.write().type_detail(which, &event.value()),
                                onkeydown: move |event| match event.key() {
                                    Key::Enter => {
                                        event.stop_propagation();
                                        viewer.write().save_details();
                                    }
                                    Key::Escape => {
                                        event.stop_propagation();
                                        viewer.write().close_details();
                                    }
                                    _ => field_keeps(&event),
                                },
                            }
                        }
                    }
                    for (label, value) in details_rows {
                        div { class: "details-row", key: "{label}",
                            span { class: "details-label", "{label}" }
                            span { class: "details-value", "{value}" }
                        }
                    }
                    if let Some(said) = refused {
                        p { class: "pane-note details-refused", "{said}" }
                    } else {
                        div { class: "details-actions",
                            button {
                                class: "chip action details-save",
                                onclick: move |_| viewer.write().save_details(),
                                "Save"
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The comparison window: the two files compared, side by side, A on the
/// left and B on the right, each chosen with a click, and the colours a
/// report marks them in. From here the differences are shown in the
/// window or saved as a report. See [`Viewer::compare_with`].
#[component]
pub(super) fn ReportWindow(viewer: Signal<Viewer>) -> Element {
    let shown = use_memo(move || {
        let held = viewer.read();
        let (ink, danger) = shades(&held);
        let colours = (held.report_options.as_ref()).map(|options| options.colours.clone());
        let shown_here = held.report_files_shown();
        (ink, danger, held.report_files(), colours, shown_here)
    });
    let (ink, danger, files, colours, shown_here) = shown();
    let (Some([a, b]), Some(colours)) = (files, colours) else {
        return rsx! {};
    };
    let both = a.is_some() && b.is_some();
    // Until both files are chosen, there is nothing to compare.
    let waiting = (!both).then_some("true");
    let mut close = move || {
        let mut held = viewer.write();
        held.close_picker();
        held.close_report_options();
    };
    let field = move |index: usize| {
        rsx! {
            crate::prefs::ColorField {
                viewer,
                field: compare::REPORT_COLOURS[index],
                // The last field's picker opens upwards, so that it stays
                // inside a short window.
                upward: index == 2,
                value: colours[index].clone(),
                onchange: move |hex: String| viewer.write().set_report_colour(index, hex),
            }
        }
    };
    let side = {
        let ink = ink.clone();
        move |index: usize, letter: &'static str, name: Option<String>| {
            let chosen = name.is_some();
            let name = name.unwrap_or_else(|| "Choose a file\u{2026}".into());
            rsx! {
                button {
                    class: if chosen { "report-side" } else { "report-side empty" },
                    "data-side": "{letter}",
                    onclick: move |_| viewer.write().choose_report_side(index),
                    Icon { name: "document", stroke: ink.clone() }
                    span { class: "report-side-letter", "{letter}" }
                    span { class: "report-file", "{name}" }
                }
            }
        }
    };
    rsx! {
        div {
            class: "window-scrim",
            onmousedown: move |event| {
                event.stop_propagation();
                close();
            },
            div {
                class: "window colours-window report-window",
                role: "dialog",
                "aria-modal": "true",
                "aria-label": "Compare documents",
                // A press anywhere in the window a picker is not puts the
                // picker away; the field stops the press itself.
                onmousedown: move |event| {
                    event.stop_propagation();
                    window_menu(viewer, &event);
                    viewer.write().close_picker();
                },
                div { class: "window-bar",
                    span { class: "window-title", "Compare documents" }
                    button {
                        class: "chip window-close",
                        "aria-label": "Close",
                        onclick: move |_| close(),
                        Icon { name: "close", stroke: ink.clone(), class: "rest" }
                        Icon { name: "close", stroke: danger.clone(), class: "hot" }
                    }
                }
                div { class: "colours-body",
                    div { class: "report-sides",
                        {side(0, "A", a)}
                        button {
                            class: "chip action report-swap",
                            onclick: move |_| viewer.write().swap_report_files(),
                            Icon { name: "swap", stroke: ink.clone() }
                            "Swap"
                        }
                        {side(1, "B", b)}
                    }
                    p { class: "field-note",
                        "Click A or B to choose a file."
                    }
                    for (index, label) in [(0, "Only in A"), (1, "Only in B")] {
                        div { key: "{index}", class: "colours-row",
                            span { class: "colours-label", "{label}" }
                            {field(index)}
                        }
                    }
                    div { class: "colours-row",
                        span { class: "colours-label", "Moved" }
                        {field(2)}
                    }
                    p { class: "field-note",
                        "These are the report\u{2019}s colours: words only in A are marked in the first, words only in B in the second, and passages that moved in the third. Many people find red and green hard to tell apart; orange and blue, for example, are easier. In this window, the differences are marked in the theme\u{2019}s colours."
                    }
                    div { class: "pane-actions",
                        if !shown_here {
                            button {
                                class: "chip action primary report-show",
                                disabled: waiting,
                                onclick: move |_| viewer.write().show_differences(),
                                "Show differences"
                            }
                        }
                        button {
                            class: if shown_here { "chip action primary report-save" } else { "chip action report-save" },
                            disabled: waiting,
                            onclick: move |_| viewer.write().choose_report_file(),
                            "Save as a report\u{2026}"
                        }
                        button {
                            class: "chip action report-default",
                            onclick: move |_| viewer.write().default_report_colours(),
                            "Default colours"
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub(super) fn SignWindow(viewer: Signal<Viewer>) -> Element {
    let shown = use_memo(move || {
        let held = viewer.read();
        let pad = held.signing.clone()?;
        let (ink, danger) = shades(&held);
        // A signature, drawn as it will look on the page: `sign::INK`, the navy
        // that goes into the file, where the theme leaves pages alone, and the
        // theme's own ink where it recolours them — on a dark theme's pad the
        // navy could hardly be seen.
        let wearing = held.palette();
        let pen = if wearing.recolor {
            crate::palette::hex(wearing.text)
        } else {
            crate::sign::INK.to_string()
        };
        let arming = held.arming.clone();
        let wheres: Vec<String> = (pad.signed_here.iter())
            .map(|placed| format!("page {}", held.label(placed.page)))
            .collect();
        Some((pad, ink, danger, pen, arming, wheres))
    });
    let Some((pad, ink, danger, pen, arming, wheres)) = shown() else {
        return rsx! {};
    };
    // The three lists, read when the window opened, not here, because one of
    // them opens the file. See `Signing::kept`.
    let (kept, signed_here, seals) = (pad.kept.clone(), pad.signed_here.clone(), pad.seals.clone());
    // Asked before the list is consumed by the rows below it.
    let nothing_kept = kept.is_empty();
    rsx! {
        div {
            class: "window-scrim",
            onmousedown: move |event| {
                event.stop_propagation();
                viewer.write().close_signing_unless_drawn();
            },
            div {
                class: "window sign-window",
                role: "dialog",
                "aria-modal": "true",
                "aria-label": "Sign this document",
                onmousedown: move |event| {
                    event.stop_propagation();
                    window_menu(viewer, &event);
                },
                div { class: "window-bar",
                    span { class: "window-title", "Sign this document" }
                    button {
                        class: "chip window-close",
                        "aria-label": "Close",
                        onclick: move |_| { viewer.write().close_signing(); },
                        Icon { name: "close", stroke: ink.clone(), class: "rest" }
                        Icon { name: "close", stroke: danger.clone(), class: "hot" }
                    }
                }
                div { class: "sign-body",
                    // **The sentence that keeps this honest**, and it
                    // is the first thing in the window rather than a
                    // footnote under it. A reader who wanted the other
                    // kind of signing should find that out before they
                    // have drawn anything.
                    p { class: "pane-lede",
                        "This draws your signature on the page. It is written into the document and any reader can see it. It is not a digital signature: it proves nothing about who signed or whether the file has changed since."
                    }
                    // **What the document is already signed with, in
                    // the other sense of the word.** First, because a
                    // reader who came here wanting the green tick should
                    // meet the document's own signatures before the
                    // pad.
                    if !seals.is_empty() {
                        h3 { class: "pane-group", "Digital signatures" }
                        div { class: "sign-list",
                            for (nth, seal) in seals.iter().enumerate() {
                                div { key: "{nth}", class: "sign-row sign-seal",
                                    span { class: "sign-placed",
                                        span { class: "sign-name",
                                            {if seal.filled { "Signed" } else { "Signature field" }}
                                        }
                                        span { class: "sign-where", "{seal.says()}" }
                                    }
                                }
                            }
                        }
                    }
                    // **What is already on this document**, first,
                    // because a reader who opens this window on a
                    // document they have signed is at least as likely
                    // to be here to take one off as to add another.
                    if !signed_here.is_empty() {
                        h3 { class: "pane-group", "On this document" }
                        div { class: "sign-list",
                            for (placed, at) in signed_here.into_iter().zip(wheres) {
                                div {
                                    key: "{placed.page}-{placed.index}",
                                    class: "sign-row",
                                    span { class: "sign-placed",
                                        span { class: "sign-name",
                                            // The words for a line of
                                            // type, the name for a
                                            // hand — and for either
                                            // one this reader did not
                                            // write, what it is.
                                            {if !placed.by.is_empty() {
                                                placed.by.clone()
                                            } else if placed.kind == crate::sign::Written::Hand {
                                                "Ink".to_string()
                                            } else if placed.kind == crate::sign::Written::Picture {
                                                "A picture".to_string()
                                            } else {
                                                "A stamp".to_string()
                                            }}
                                        }
                                        span { class: "sign-where", "{at}" }
                                    }
                                    if arming == Some(crate::app::Arming::Placed(placed.page, placed.index)) {
                                        button {
                                            class: "sign-forget armed",
                                            onclick: {
                                                let (page, index) = (placed.page, placed.index);
                                                let kind = placed.kind;
                                                move |_| {
                                                    viewer.write().arming = None;
                                                    viewer.write().unsign(page, index, kind);
                                                }
                                            },
                                            "Remove"
                                        }
                                    } else {
                                        button {
                                            class: "sign-forget",
                                            "aria-label": "Remove this from the document",
                                            onclick: {
                                                let (page, index) = (placed.page, placed.index);
                                                move |_| { viewer.write().arm(crate::app::Arming::Placed(page, index)); }
                                            },
                                            Icon { name: "trash", stroke: ink.clone() }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if !nothing_kept {
                        h3 { class: "pane-group", "Kept" }
                        p { class: "pane-lede", "Click one to place it on the page." }
                        div { class: "sign-list",
                            for entry in kept {
                                div { key: "{entry.id}", class: "sign-row",
                                    button {
                                        class: "sign-use",
                                        onclick: {
                                            let entry = entry.clone();
                                            move |_| viewer.write().sign_with(entry.clone())
                                        },
                                        // The signature itself, drawn
                                        // from the strokes on disk, by
                                        // the same arithmetic
                                        // `sign::place` uses onto a
                                        // page.
                                        Scrawl { signature: entry.clone(), width: 132.0, height: 44.0, ink: pen.clone() }
                                        span { class: "sign-name", "{entry.name}" }
                                    }
                                    if arming == Some(crate::app::Arming::Kept(entry.id.clone())) {
                                        button {
                                            class: "sign-forget armed",
                                            onclick: {
                                                let id = entry.id.clone();
                                                move |_| {
                                                    viewer.write().arming = None;
                                                    viewer.write().forget_signature(&id);
                                                }
                                            },
                                            "Delete"
                                        }
                                    } else {
                                        button {
                                            class: "sign-forget",
                                            "aria-label": "Delete this signature",
                                            onclick: {
                                                let id = entry.id.clone();
                                                move |_| { viewer.write().arm(crate::app::Arming::Kept(id.clone())); }
                                            },
                                            Icon { name: "trash", stroke: ink.clone() }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    h3 { class: "pane-group",
                        {if nothing_kept { "Draw one" } else { "Or draw another" }}
                    }
                    // **The pad.** A press begins a stroke; the moves
                    // and the release are heard on the root, because a
                    // hand signing a name leaves the box it started in
                    // more often than not.
                    div {
                        class: "sign-pad",
                        // **The size is written here and nowhere
                        // else.** The stylesheet is a `const &str` and
                        // cannot interpolate, so a pad sized in CSS and
                        // read in Rust would be two numbers that have to
                        // agree — and the handler is wrong by exactly
                        // their difference.
                        style: "width: {PAD_WIDTH}px; height: {PAD_HEIGHT}px;",
                        onmousedown: move |event| {
                            event.stop_propagation();
                            let on = event.element_coordinates();
                            let client = event.client_coordinates();
                            viewer.write().draw_from(
                                (on.x, on.y),
                                (client.x, client.y),
                                (PAD_WIDTH, PAD_HEIGHT),
                            );
                        },
                        Scrawl {
                            ink: pen.clone(),
                            signature: crate::sign::Signature {
                                name: String::new(),
                                id: String::new(),
                                // In the pad's own pixels, which is
                                // what `literal` below draws in.
                                strokes: pad.strokes.clone(),
                            },
                            width: PAD_WIDTH,
                            height: PAD_HEIGHT,
                            // The pad draws what was drawn, at the place
                            // it was drawn — not stretched to its own
                            // extent, which is what the saved ones are
                            // shown at and would make the ink jump
                            // under the hand drawing it.
                            literal: true,
                        }
                        if pad.strokes.iter().all(|stroke| stroke.is_empty()) {
                            span { class: "sign-pad-hint", "Draw your name here" }
                        }
                    }
                    crate::prefs::Field { label: "Name",
                        crate::prefs::TextField {
                            value: pad.name.clone(),
                            onchange: move |value| {
                                if let Some(signing) = viewer.write().signing.as_mut() {
                                    signing.name = value;
                                }
                            },
                        }
                    }
                    div { class: "pane-actions",
                        button {
                            class: "chip action",
                            onclick: move |_| viewer.write().clear_pad(),
                            "Clear"
                        }
                        // A signature already on paper, photographed or
                        // scanned, is placed as a picture.
                        button {
                            class: "chip action sign-picture",
                            onclick: move |_| viewer.write().choose_signature_picture(),
                            "Use a picture…"
                        }
                        button {
                            class: "chip action primary",
                            onclick: move |_| { viewer.write().keep_signature(); },
                            "Keep this signature"
                        }
                    }
                    // **The other half of signing something**: a date,
                    // a place, a printed version of what was just drawn.
                    // Here rather than in a window of its own because it
                    // is the same errand, and last because the signature
                    // is the thing being asked for.
                    h3 { class: "pane-group", "Or a date, or a line of text" }
                    crate::prefs::Field { label: "Text",
                        crate::prefs::TextField {
                            value: pad.line.clone(),
                            onchange: move |value| {
                                if let Some(signing) = viewer.write().signing.as_mut() {
                                    signing.line = value;
                                }
                            },
                        }
                    }
                    div { class: "pane-actions",
                        button {
                            class: "chip action sign-today",
                            // Fills the field rather than placing
                            // anything, so a reader who wants a
                            // different date can edit it and one who
                            // wants today's is one press from it.
                            onclick: move |_| {
                                if let Some(signing) = viewer.write().signing.as_mut() {
                                    signing.line = crate::sign::today();
                                }
                            },
                            "Today"
                        }
                        button {
                            class: "chip action primary sign-place-text",
                            onclick: {
                                let line = pad.line.clone();
                                move |_| viewer.write().type_with(line.clone())
                            },
                            "Place this on the page"
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub(super) fn PasswordWindow(viewer: Signal<Viewer>, frame: Frame) -> Element {
    let shown = use_memo(move || {
        let held = viewer.read();
        let asking = held.locked.clone()?;
        let (ink, danger) = shades(&held);
        Some((asking, ink, danger))
    });
    let Some((asking, ink, danger)) = shown() else {
        return rsx! {};
    };
    // A file to be compared is not the one on screen, so it is named.
    let (title, needs, go) = match asking.compares {
        Some(_) => (
            format!("{} is locked", crate::store::file_name(&asking.path)),
            "It needs a password before it can be compared.",
            "Continue",
        ),
        None => (
            "This document is locked".to_string(),
            "It needs a password before it can be opened.",
            "Open",
        ),
    };
    rsx! {
        div {
            class: "window-scrim",
            // A press outside is not "not now": a question with a field
            // in it is not something to lose by clicking beside it.
            onmousedown: move |event| event.stop_propagation(),
            div {
                class: "window ask-window",
                role: "dialog",
                "aria-modal": "true",
                "aria-label": "{title}",
                onmousedown: move |event| {
                    event.stop_propagation();
                    window_menu(viewer, &event);
                },
                div { class: "window-bar",
                    span { class: "window-title", "{title}" }
                    button {
                        class: "chip window-close",
                        "aria-label": "Close",
                        onclick: move |_| { viewer.write().stop_unlocking(); },
                        Icon { name: "close", stroke: ink.clone(), class: "rest" }
                        Icon { name: "close", stroke: danger.clone(), class: "hot" }
                    }
                }
                div { class: "ask-body",
                    p { class: "pane-lede",
                        {if asking.wrong {
                            "That password was not right. Try again."
                        } else {
                            needs
                        }}
                    }
                    {password_field(viewer, asking.typed.clone(), Password::Unlock)}
                    div { class: "pane-actions ask-actions",
                        button {
                            class: "chip action",
                            "data-item": "not-now",
                            onclick: move |_| { viewer.write().stop_unlocking(); },
                            "Not now"
                        }
                        button {
                            class: "chip action primary",
                            "data-item": "unlock",
                            onclick: {
                                move |_| {
                                    viewer.write().unlock();
                                }
                            },
                            "{go}"
                        }
                    }
                }
            }
        }
    }
}

/// Which password a [`password_field`] is for.
#[derive(Clone, Copy, PartialEq)]
enum Password {
    /// The one that opens a locked document.
    Unlock,
    /// The one a copy is given, and the same typed again.
    Chosen,
    Again,
}

/// A field for a password, which shows bullets.
///
/// **What is on screen is bullets and what is in the
/// field is the password.** Blitz reads
/// `type="password"`, builds a text editor and gives
/// it the right accessibility role — and does not
/// *mask* it, so a field left to itself shows
/// somebody's password to the room.
///
/// So the ink is taken away (`color: transparent`
/// with its own `caret-color`) and a span above it
/// holds one bullet a character. The attribute stays
/// `password`, so the role is kept and the day Blitz
/// masks it this is a bullet under a bullet rather
/// than a fault.
///
/// **The other way round does not work.** Bullets in
/// the field's own `value` work until a key is pressed
/// twice: `set_text`
/// touches the editor only when the string differs,
/// and setting it collapses the selection to the
/// front — so the caret is thrown to offset 0 after
/// every keystroke and "moonowl" is typed in as "lwonoom".
/// Backspace cannot be intercepted to work around it
/// either: on macOS it is a `doCommandBySelector:`
/// the editor answers directly.
///
/// The cost is that the password is in the DOM while
/// the question is up, which is where a browser keeps
/// it too.
fn password_field(mut viewer: Signal<Viewer>, typed: String, which: Password) -> Element {
    let label = match which {
        Password::Again => "The same password again",
        _ => "Password",
    };
    let mut on_type = move |typed: String| match which {
        Password::Unlock => viewer.write().type_password(&typed),
        Password::Chosen => viewer.write().type_protecting(&typed, false),
        Password::Again => viewer.write().type_protecting(&typed, true),
    };
    let mut on_enter = move || match which {
        Password::Unlock => viewer.write().unlock(),
        // Enter in the first field before the second is typed is not yet
        // an answer, and would only say the two differ.
        Password::Chosen
            if (viewer.read().protecting.as_ref()).is_some_and(|p| p.again.is_empty()) => {}
        _ => viewer.write().protect(),
    };
    let mut on_escape = move || match which {
        Password::Unlock => viewer.write().stop_unlocking(),
        _ => viewer.write().stop_protecting(),
    };
    // The bullets the field shows, counted here because a format hole in
    // `rsx!` cannot hold a string literal of its own.
    let shown = "\u{2022}".repeat(typed.chars().count());
    rsx! {
        div {
        // Blitz draws no placeholder, so the label is beside the field.
        span { class: "ask-label", "{label}" }
        span { class: "ask-field-wrap",
            input {
                class: "text-field ask-field",
                r#type: "password",
                value: "{typed}",
                "aria-label": label,
                // The protect window's two fields are inside one element
                // that asks for the keyboard, so that a click on the second
                // does not hand the keys back to the first.
                "data-keyboard": (which == Password::Unlock).then_some("password"),
                onmounted: move |event| {
                    if which != Password::Again {
                        let node = event.data();
                        let task = node.set_focus(true);
                        spawn(async move { let _ = task.await; });
                    }
                },
                oninput: move |event| on_type(event.value()),
                // [`field_keeps`], as every field has — a plain key would
                // otherwise scroll the document behind the window — plus
                // the two keys this one is for.
                onkeydown: move |event: KeyboardEvent| match event.key() {
                    Key::Enter => {
                        event.stop_propagation();
                        event.prevent_default();
                        on_enter();
                    }
                    Key::Escape => {
                        event.stop_propagation();
                        on_escape();
                    }
                    // A password is not copied out of its field, as a
                    // browser's password field refuses to.
                    key if crate::keymap::copies(&key, event.code(), event.modifiers()) => {
                        event.stop_propagation();
                        event.prevent_default();
                    }
                    _ => field_keeps(&event),
                },
            }
            span { class: "ask-bullets", "{shown}" }
        }
        }
    }
}

/// "With a password" under Export: the password a copy is given, typed
/// twice, since a mistake in it would lock the reader out of the copy.
#[component]
pub(super) fn ProtectWindow(viewer: Signal<Viewer>) -> Element {
    let shown = use_memo(move || {
        let held = viewer.read();
        let protecting = held.protecting.clone()?;
        let (ink, danger) = shades(&held);
        Some((protecting, ink, danger))
    });
    let Some((protecting, ink, danger)) = shown() else {
        return rsx! {};
    };
    rsx! {
        div {
            class: "window-scrim",
            onmousedown: move |event| event.stop_propagation(),
            div {
                class: "window ask-window",
                role: "dialog",
                "aria-modal": "true",
                "aria-label": "Save a copy with a password",
                onmousedown: move |event| {
                    event.stop_propagation();
                    window_menu(viewer, &event);
                },
                div { class: "window-bar",
                    span { class: "window-title", "Save a copy with a password" }
                    button {
                        class: "chip window-close",
                        "aria-label": "Close",
                        onclick: move |_| { viewer.write().stop_protecting(); },
                        Icon { name: "close", stroke: ink.clone(), class: "rest" }
                        Icon { name: "close", stroke: danger.clone(), class: "hot" }
                    }
                }
                div { class: "ask-body", "data-keyboard": "password",
                    p { class: "pane-lede",
                        {if protecting.differ {
                            "The two passwords are not the same. Type it again."
                        } else {
                            "The copy will open only with this password. This document stays as it is."
                        }}
                    }
                    {password_field(viewer, protecting.typed.clone(), Password::Chosen)}
                    {password_field(viewer, protecting.again.clone(), Password::Again)}
                    div { class: "pane-actions ask-actions",
                        button {
                            class: "chip action",
                            "data-item": "not-now",
                            onclick: move |_| { viewer.write().stop_protecting(); },
                            "Cancel"
                        }
                        button {
                            class: "chip action primary",
                            "data-item": "protect",
                            onclick: move |_| viewer.write().protect(),
                            "Save…"
                        }
                    }
                }
            }
        }
    }
}
