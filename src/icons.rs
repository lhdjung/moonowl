//! The app's icon set.
//!
//! **The paths are the drawing**, on a 24px grid, and this is their only
//! copy. Only the icons this reader's chrome actually uses are here.

/// The owl off `icons/app-icon.svg`, for the start screen, whose scroll is
/// drawn around the screen itself (see `Start`). Its points and its
/// `scale(1.22,1.32)` restated (one half, drawn twice rather than `use`d), so
/// a change to the owl's face is a change in all three drawings. Lines take the
/// `<svg>`'s stroke; eyes and beak its CSS `color`; its body is filled with
/// `fill`, which hides the roll behind it as the icon's does.
pub fn owl(fill: &str, eyes: &str) -> String {
    const HALF: &str = "M0,-400 L95,-385 L165,-320 L185,-230 L180,-150 L175,-60 L150,20 L95,60 L0,70 M0,-315 L60,-345 L130,-300 L150,-230 L110,-170 L0,-140 M95,-385 L60,-345 M165,-320 L130,-300 M185,-230 L150,-230 M180,-150 L110,-170 M0,-140 L70,-60 L180,-150 M110,-170 L70,-60 M70,-60 L0,10 L0,70 M70,-60 L125,10 L175,-60 M125,10 L95,60 M0,10 L95,60 M70,62 L40,100 M70,62 L72,106 M70,62 L104,100";
    format!(
        r#"<g transform="scale(1.22,1.32)"><path d="M0,-400 L95,-385 L165,-320 L185,-230 L180,-150 L175,-60 L150,20 L95,60 L0,70 L-95,60 L-150,20 L-175,-60 L-180,-150 L-185,-230 L-165,-320 L-95,-385 Z" fill="{fill}" stroke="none"/><path d="{HALF}"/><path transform="scale(-1,1)" d="{HALF}"/><path d="M0,-215 L22,-195 L0,-165 L-22,-195 Z" fill="currentColor" stroke="currentColor" stroke-width="14"/><circle cx="75" cy="-255" r="12" fill="{eyes}" stroke="none"/><circle cx="-75" cy="-255" r="12" fill="{eyes}" stroke="none"/></g>"#
    )
}

/// The shapes of one icon, as the inside of an `<svg viewBox="0 0 24 24">`.
///
/// Every button that shows the same icon asks for it by the same name.
pub fn path(name: &str) -> Option<&'static str> {
    Some(match name {
        "contents" => r#"<path d="M4 6.5h.01M4 12h.01M4 17.5h.01M9 6.5h11M9 12h11M9 17.5h7"/>"#,
        "pages" => {
            r#"<rect x="4" y="4" width="7" height="7" rx="1.4"/><rect x="13" y="4" width="7" height="7" rx="1.4"/><rect x="4" y="13" width="7" height="7" rx="1.4"/><rect x="13" y="13" width="7" height="7" rx="1.4"/>"#
        }
        "search" => r#"<circle cx="11" cy="11" r="6.5"/><path d="M16 16l4.5 4.5"/>"#,
        "minus" => r#"<path d="M5.5 12h13"/>"#,
        "plus" => r#"<path d="M12 5.5v13M5.5 12h13"/>"#,
        "eye" => {
            r#"<path d="M2.5 12c1-2.4 4.5-7 9.5-7s8.5 4.6 9.5 7c-1 2.4-4.5 7-9.5 7s-8.5-4.6-9.5-7z"/><circle cx="12" cy="12" r="3"/>"#
        }
        "eyeOff" => {
            r#"<path d="M4 4l16 16"/><path d="M9.9 5.3A9.6 9.6 0 0 1 12 5c5 0 8.5 4.6 9.5 7a14 14 0 0 1-2.7 3.8M6.5 6.6C4.5 8 3.1 10.2 2.5 12c1 2.4 4.5 7 9.5 7 1.9 0 3.6-.6 5-1.5"/><path d="M9.9 9.9a3 3 0 0 0 4.2 4.2"/>"#
        }
        "close" => r#"<path d="M6.5 6.5l11 11M17.5 6.5l-11 11"/>"#,
        "check" => r#"<path d="M5 12.5l4.6 4.5L19 7.5"/>"#,
        "box" => r#"<rect x="4.5" y="4.5" width="15" height="15" rx="3"/>"#,
        "boxChecked" => {
            r#"<rect x="4.5" y="4.5" width="15" height="15" rx="3"/><path d="M8 12.2l2.8 2.8L16 9.5"/>"#
        }
        "document" => {
            r#"<path d="M13.5 3.5H7.5A2 2 0 0 0 5.5 5.5v13a2 2 0 0 0 2 2h9a2 2 0 0 0 2-2V8.5z"/><path d="M13.5 3.5v5h5"/>"#
        }
        // A document with lines of text on it.
        "text" => {
            r#"<path d="M13.5 3.5H7.5A2 2 0 0 0 5.5 5.5v13a2 2 0 0 0 2 2h9a2 2 0 0 0 2-2V8.5z"/><path d="M13.5 3.5v5h5M8.8 12.5h6.4M8.8 15.8h6.4"/>"#
        }
        // A framed picture of a hill under the sun.
        "picture" => {
            r#"<rect x="3.5" y="4.5" width="17" height="15" rx="2.2"/><circle cx="9" cy="9.6" r="1.6"/><path d="M3.8 17.2l5.4-5.1 3.9 3.7 2.6-2.5 4.5 4.3"/>"#
        }
        // A cross in a tab with rounded top corners, standing on a line, for
        // closing the document as a browser's tab is closed. A plain cross reads as closing the
        // window, and a document with a cross would look too much like the
        // document beside the name.
        "closeDocument" => {
            r#"<path d="M2.5 19h19M4.5 19V9.5a3 3 0 0 1 3-3h9a3 3 0 0 1 3 3V19"/><path d="M9.8 10.6l4.4 4.4M14.2 10.6l-4.4 4.4"/>"#
        }
        "fitWidth" => {
            r#"<path d="M4 6.5v11M20 6.5v11M8 12h8M8 12l2.5-2.5M8 12l2.5 2.5M16 12l-2.5-2.5M16 12l2.5 2.5"/>"#
        }
        "fitPage" => {
            r#"<rect x="6" y="4" width="12" height="16" rx="1.6"/><path d="M12 8.5v7M12 8.5l-2 2M12 8.5l2 2M12 15.5l-2-2M12 15.5l2-2"/>"#
        }
        "rotateRight" => {
            r#"<path d="M7.2 18.1A7.5 7.5 0 1 1 18.5 12"/><path d="M15 8.5l3.5 3.5L22 8.5"/>"#
        }
        "rotateLeft" => {
            r#"<path d="M16.8 18.1A7.5 7.5 0 1 0 5.5 12"/><path d="M9 8.5l-3.5 3.5L2 8.5"/>"#
        }
        "plusCircle" => r#"<circle cx="12" cy="12" r="8.2"/><path d="M12 8.5v7M8.5 12h7"/>"#,
        "trash" => {
            r#"<path d="M5.5 7h13M9.5 7V5.5h5V7M7 7l.8 12a1.6 1.6 0 0 0 1.6 1.5h5.2a1.6 1.6 0 0 0 1.6-1.5L17 7"/>"#
        }
        "edit" => {
            r#"<path d="M4.5 19.5h4l10-10a2.1 2.1 0 0 0-3-3l-10 10z"/><path d="M14.5 6.5l3 3"/>"#
        }
        "print" => {
            r#"<path d="M7 9V4h10v5"/><rect x="4" y="9" width="16" height="7" rx="1.6"/><path d="M7 14h10v6H7z"/>"#
        }
        "copy" => {
            r#"<rect x="9" y="9" width="11" height="11" rx="2"/><path d="M15 5.5A1.5 1.5 0 0 0 13.5 4H5.5A1.5 1.5 0 0 0 4 5.5v8A1.5 1.5 0 0 0 5.5 15"/>"#
        }
        "mark" => r#"<path d="M7 4h10v16l-5-4-5 4z"/>"#,
        "speak" => {
            r#"<path d="M4.5 9.5h3l4.5-4v13l-4.5-4h-3z"/><path d="M15.5 9a4 4 0 0 1 0 6"/><path d="M18 6.5a7.5 7.5 0 0 1 0 11"/>"#
        }
        "highlighter" => {
            r#"<path d="M13.5 4.5l6 6-7.5 7.5-6-6z"/><path d="M6 12l-1.5 4.5 3 3L12 18"/><path d="M3.5 21h7"/>"#
        }
        "undo" => r#"<path d="M9 6.5L4.5 11 9 15.5"/><path d="M4.5 11H14a5 5 0 0 1 0 10h-2"/>"#,
        "comment" => {
            r#"<path d="M5.5 5h13A1.5 1.5 0 0 1 20 6.5v8a1.5 1.5 0 0 1-1.5 1.5H11l-4.5 3.5V16h-1A1.5 1.5 0 0 1 4 14.5v-8A1.5 1.5 0 0 1 5.5 5z"/>"#
        }
        "fullscreen" => {
            r#"<path d="M4 9V5.5A1.5 1.5 0 0 1 5.5 4H9M15 4h3.5A1.5 1.5 0 0 1 20 5.5V9M20 15v3.5a1.5 1.5 0 0 1-1.5 1.5H15M9 20H5.5A1.5 1.5 0 0 1 4 18.5V15"/>"#
        }
        "link" => {
            r#"<path d="M10.5 13.5a3.8 3.8 0 0 0 5.4 0l3-3a3.8 3.8 0 0 0-5.4-5.4l-1.2 1.2"/><path d="M13.5 10.5a3.8 3.8 0 0 0-5.4 0l-3 3a3.8 3.8 0 0 0 5.4 5.4l1.2-1.2"/>"#
        }
        // A drawing per window item of the Open menu: a window with a plus
        // is the empty one "New" makes; a tab is that window with its title
        // bar split and the left tab open into the page; a second window
        // stands behind the first for "in new window".
        "windowPlus" => {
            r#"<rect x="3.5" y="4.5" width="17" height="15" rx="2"/><path d="M3.5 9.2h17M12 11.6v5.4M9.3 14.3h5.4"/>"#
        }
        "tab" => {
            r#"<rect x="3.5" y="4.5" width="17" height="15" rx="2"/><path d="M11 4.5v4.7h9.5"/>"#
        }
        "tabPlus" => {
            r#"<rect x="3.5" y="4.5" width="17" height="15" rx="2"/><path d="M11 4.5v4.7h9.5M12 11.6v5.4M9.3 14.3h5.4"/>"#
        }
        "windows" => {
            r#"<path d="M7.5 8.5V5.5a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v7a2 2 0 0 1-2 2h-2"/><rect x="3.5" y="8.5" width="13" height="12" rx="2"/><path d="M3.5 12.3h13"/>"#
        }
        // A page cut across the middle, with its halves apart.
        "split" => {
            r#"<path d="M5.5 8.8V5.5a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v3.3M5.5 15.2v3.3a2 2 0 0 0 2 2h9a2 2 0 0 0 2-2v-3.3"/><path d="M3 12h3M9 12h6M18 12h3"/>"#
        }
        // Two arrows, one above the other, pointing opposite ways: two things
        // trading places.
        "swap" => r#"<path d="M5 8.5h14M15.5 5l3.5 3.5-3.5 3.5M19 15.5H5M8.5 12L5 15.5 8.5 19"/>"#,
        "folder" => {
            r#"<path d="M3 7.5A2.5 2.5 0 0 1 5.5 5h3.2l2 2.2h7.8A2.5 2.5 0 0 1 21 9.7v7.8A2.5 2.5 0 0 1 18.5 20h-13A2.5 2.5 0 0 1 3 17.5z"/>"#
        }
        "theme" => {
            r#"<circle cx="12" cy="12" r="8.2"/><path d="M12 3.8a8.2 8.2 0 0 1 0 16.4z" fill="currentColor" stroke="none"/>"#
        }
        "up" => r#"<path d="M6 14.5L12 8.5l6 6"/>"#,
        "back" => r#"<path d="M19 12H5.5M11 6l-6 6 6 6"/>"#,
        "down" => r#"<path d="M6 9.5l6 6 6-6"/>"#,
        "book" => {
            r#"<path d="M4 5.5A1.5 1.5 0 0 1 5.5 4H10a2 2 0 0 1 2 2v13a1.8 1.8 0 0 0-1.8-1.5H4z"/><path d="M20 5.5A1.5 1.5 0 0 0 18.5 4H14a2 2 0 0 0-2 2v13a1.8 1.8 0 0 1 1.8-1.5H20z"/>"#
        }
        // A window with its top band filled in: the bar that runs along the
        // top of the window, for the rows that show it again.
        "menubar" => {
            r#"<rect x="3.5" y="4.5" width="17" height="15" rx="2.2"/><path d="M5.7 4.5h12.6a2.2 2.2 0 0 1 2.2 2.2v2.8h-17V6.7a2.2 2.2 0 0 1 2.2-2.2z" fill="currentColor"/>"#
        }
        "sidebar" => {
            r#"<rect x="3.5" y="4.5" width="17" height="15" rx="2.2"/><path d="M10 4.5v15"/>"#
        }
        "keyboard" => {
            r#"<rect x="2.8" y="6.5" width="18.4" height="11" rx="2.2"/><path d="M6.5 10h.01M9.8 10h.01M13.1 10h.01M16.4 10h.01M6.5 13.2h.01M9.8 13.2h.01M13.1 13.2h.01M16.4 13.2h.01M8.5 16h7"/>"#
        }
        "info" => {
            r#"<circle cx="12" cy="12" r="8.2"/><path d="M12 11v5.2"/><path d="M12 7.9h.01"/>"#
        }
        "settings" => {
            r#"<path d="M9.4 3.4h5.2l.2 2.3 1.3.7 2-1 2.7 4.6-1.9 1.3v1.4l1.9 1.3-2.7 4.6-2-1-1.3.7-.2 2.3H9.4l-.2-2.3-1.3-.7-2 1L3.2 14l1.9-1.3v-1.4L3.2 10l2.7-4.6 2 1 1.3-.7zM15.1 12a3.1 3.1 0 1 0-6.2 0 3.1 3.1 0 0 0 6.2 0z" fill="currentColor" fill-rule="evenodd"/><circle cx="12" cy="12" r="3.1"/>"#
        }
        // A nib with a name trailing off it — the shape every
        // application uses for this, and the one that reads as *ink* rather
        // than as a certificate, which is the whole distinction
        // [`crate::sign`] is built around.
        "sign" => {
            r#"<path d="M3.5 18.5c3-.6 4.4-2.6 5.2-5.1.7-2.2 1-4.6 2.3-4.6 1.1 0 1 1.6.3 2.8-.8 1.3-2 1.8-2 3 0 .8.7 1.2 1.6 1.2 1.6 0 2.6-1.1 3.6-1.1.7 0 1 .5 1 1.1"/><path d="M17.5 15.8c1.4 0 2.2-.6 3-1.4"/><path d="M14.2 8.4l4.6-4.6a1.7 1.7 0 0 1 2.4 2.4l-4.6 4.6-2.9.5z"/>"#
        }
        _ => return None,
    })
}
