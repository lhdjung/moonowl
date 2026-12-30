//! The reader, as components and one piece of state.
//!
//! A signal holds one `Viewer`, and the DOM is an `rsx!` block rebuilt from
//! that state whenever the state moves.
//!
//! Four things about it are Blitz's doing rather than choices:
//!
//! *Nothing is `position: fixed`*, because Blitz has no such thing. The root
//! is a flex column — toolbar, viewer, notice — so nothing is over a scrolling
//! body and nothing needs to be.
//!
//! *The keyboard is one handler on the root.* Blitz sends a key to the focused
//! node and falls back to the root when there is none, and events bubble — so
//! a `keydown` on the root is the app-level handler, including for a page,
//! which cannot be focused. An event becomes a chord and the chord
//! is looked up in [`crate::keymap`]; `perform` at the bottom is one arm per
//! action, and a missing arm is a compile error. The winit route,
//! `use_window_event`, is closed to us: it takes its `WindowEventHandlers` out
//! of a context only `dioxus_native`'s own application provides, and the type
//! is private.
//!
//! *A page is a `<div>` with an `<object>` in it*, absolutely positioned
//! against the viewer at where-it-is minus where-the-reader-is. Blitz has no
//! `position: static`, so an absolutely positioned node is placed against its
//! immediate parent — which is what this layout wants anyway.
//!
//! *And the scrolling is ours.* `overflow: scroll` does not survive the second
//! half of scrolling, which is the app moving the document itself — a page
//! jump, Home, a zoom that keeps the reader's place. Every one of those goes
//! through `MountedData`, and **every `MountedData` call borrows the document
//! while it is already borrowed**: an event handler runs inside `EventDriver`'s
//! borrow, a mounted handler inside `flush_queued_mounted_events`'s, so
//! `scroll` and `get_client_rect` panic with "RefCell already borrowed" rather
//! than failing. So the scroll offset is a number in this file, the wheel
//! moves it, and the pages are placed against it. What is lost is the
//! platform's fling, and the scrollbar, which is drawn here instead: [`Viewer::bar_thumb`] and the
//! `.scrollbar` in the block below.

use crate::shelf::Kept;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use dioxus::html::geometry::WheelDelta;
use dioxus::prelude::*;
use dioxus_native::CustomWidgetAttr;
use serde_json::json;

use crate::emit::Event;
use crate::keymap::{Action, Keymap, Press};
use crate::layout::{Anchor, Fit, Layout, Mode, Size, Spread, PAD_X};
use crate::page::{Chosen, PageWidget};
use crate::palette::Palette;
use crate::render::{Heading, Link, PageSource, PageText, Pin, Rect, Target};
use crate::search::{folded, Options as Find, Search};
use crate::select::{Selection, Spot, Unit};
use crate::sidebar::{Column, Sidebar, Tab};
use crate::store::Store;

/// A door out of this reader: one closure, held so a component can take it as
/// a prop.
///
/// Dioxus compares props to decide whether to render and there is nothing in a
/// closure to compare, so two of these are the same door when they are the
/// same `Rc` — which is what a shell handing the same one down every render
/// produces. The doors differ only in their name and in what they are
/// handed; each carries its own defaults and its own way of being called, in
/// the `impl` block beneath it.
macro_rules! door {
    ($(#[$note:meta])* $name:ident ($($arg:ty),*) $(-> $ret:ty)?) => {
        $(#[$note])*
        #[derive(Clone)]
        pub struct $name(Rc<dyn Fn($($arg),*) $(-> $ret)?>);

        impl PartialEq for $name {
            fn eq(&self, other: &Self) -> bool {
                Rc::ptr_eq(&self.0, &other.0)
            }
        }

        impl $name {
            pub fn new(through: impl Fn($($arg),*) $(-> $ret)? + 'static) -> Self {
                $name(Rc::new(through))
            }
        }
    };
}

/// An open document, wrapped so that it can be a component's prop.
///
/// Two handles to the same open document are the same document, and no two
/// documents are ever equal: Dioxus wants this to decide whether a component's
/// props have changed, and there is nothing in an open file to compare.
#[derive(Clone)]
pub struct Handle(pub Arc<dyn PageSource>);

impl PartialEq for Handle {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

door!(
    /// Hides the pointer at once, or lets it come back, in whatever owns the
    /// window.
    ///
    /// The page's `cursor: none` is what keeps a resting pointer hidden (see
    /// `Viewer::pointer_away`), but AppKit applies a new cursor only when it
    /// next checks its cursor rectangles, which can be as late as the next
    /// click. So on a Mac this also asks AppKit to hide the pointer until the
    /// mouse moves. Elsewhere the cursor Blitz sets is enough.
    Pointer(bool)
);

impl Pointer {
    /// The default, for a window. The harness has no window and provides a
    /// door that does nothing.
    pub fn to_the_window() -> Self {
        Pointer::new(|on| {
            #[cfg(target_os = "macos")]
            {
                use objc2::runtime::{AnyClass, Bool};
                if let Some(class) = AnyClass::get(c"NSCursor") {
                    let _: () = unsafe {
                        objc2::msg_send![class, setHiddenUntilMouseMoves: Bool::new(!on)]
                    };
                }
            }
            #[cfg(not(target_os = "macos"))]
            let _ = on;
        })
    }

    pub fn show(&self, on: bool) {
        (self.0)(on)
    }
}

/// What the pointer's rest is measured against: when it last moved, and
/// whether a timer is already out for it.
///
/// **A hook beside the handler, never a capture inside one** — see the note on
/// `use_effect` in `AGENTS.md`. None of it is in the [`Viewer`], because a
/// signal written on every move of the mouse would be a render on every move.
/// Whether the pointer is hidden is in the viewer, since it changes the page:
/// see `Viewer::pointer_away`.
#[derive(Default)]
struct Resting {
    moved: Cell<Option<std::time::Instant>>,
    /// Where it last was. A move to the same place leaves it away, and that
    /// is how a scroll arrives: winit on macOS reports one before each.
    at: Cell<Option<(f64, f64)>>,
    waiting: Cell<bool>,
}

door!(
    /// What handing the document to something that prints does. The program
    /// is **named** rather than left to the system's default handler, because
    /// that default may well be this reader and handing a document to
    /// ourselves to print is a loop. A test must not be able to open Preview.
    ///
    /// The answer is nothing, or a sentence for the notice line.
    Printer(&str) -> Result<(), String>
);

impl Printer {
    /// The path, if the document is still there — else the sentence that
    /// says it is not, which is the one thing every printer checks first.
    pub fn present(path: &str) -> Result<String, String> {
        let file = std::path::PathBuf::from(path);
        if file.exists() {
            return Ok(path.to_string());
        }
        let name = file
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string());
        Err(format!("{name} is no longer there."))
    }

    /// The hand-off: the platform's own program. On macOS the shell provides a
    /// printer of its own — the system's print panel, see `print.rs` — and this
    /// is what it falls back to.
    pub fn to_the_system() -> Self {
        Printer::new(|path| {
            let file = std::path::PathBuf::from(Printer::present(path)?);

            #[cfg(target_os = "macos")]
            let mut command = {
                let mut command = std::process::Command::new("open");
                command.arg("-a").arg("Preview").arg(&file);
                command
            };

            // Edge by absolute path, because it is not on `PATH` and because
            // naming it is the whole point: `ShellExec_RunDLL` alone opens the
            // file with the *default* handler, which after installing this
            // reader may be this reader.
            #[cfg(target_os = "windows")]
            let mut command = {
                let edge = std::env::var("ProgramFiles(x86)")
                    .or_else(|_| std::env::var("ProgramFiles"))
                    .map(|root| {
                        std::path::PathBuf::from(root)
                            .join(r"Microsoft\Edge\Application\msedge.exe")
                    })
                    .ok()
                    .filter(|path| path.exists());
                match edge {
                    Some(edge) => {
                        let mut command = std::process::Command::new(edge);
                        command.arg(&file);
                        command
                    }
                    None => {
                        let mut command = std::process::Command::new("rundll32.exe");
                        command.arg("shell32.dll,ShellExec_RunDLL").arg(&file);
                        command
                    }
                }
            };

            // The default handler, unless the default is this reader — which
            // the .deb makes it, and then ⌘P would come straight back here and
            // print nothing. Then a viewer that has a print dialog.
            #[cfg(not(any(target_os = "macos", target_os = "windows")))]
            let mut command = {
                let ours = std::process::Command::new("xdg-mime")
                    .args(["query", "default", "application/pdf"])
                    .output()
                    .map(|out| {
                        String::from_utf8_lossy(&out.stdout)
                            .to_lowercase()
                            .contains("moonowl")
                    })
                    .unwrap_or(false);
                let on_path = |name: &str| {
                    std::env::var_os("PATH").is_some_and(|paths| {
                        std::env::split_paths(&paths).any(|dir| dir.join(name).is_file())
                    })
                };
                let program = if ours {
                    ["evince", "okular", "atril", "xreader", "papers"]
                        .into_iter()
                        .find(|name| on_path(name))
                        .ok_or_else(|| {
                            "Moonowl is this computer's PDF viewer, so there is no other to print \
                             from. Install one with a print dialog, such as Evince or Okular."
                                .to_string()
                        })?
                } else {
                    "xdg-open"
                };
                let mut command = std::process::Command::new(program);
                command.arg(&file);
                command
            };

            command
                .spawn()
                .map(|_| ())
                .map_err(|err| format!("Could not hand the document over to print: {err}"))
        })
    }

    pub fn print(&self, path: &str) -> Result<(), String> {
        (self.0)(path)
    }
}

door!(
    /// The document, shown where it lives — "Show in Finder", and its two other
    /// names on the two other platforms. A door beside [`Printer`] and for the
    /// same reason: it hands a path to a program outside this process.
    Reveal(&str) -> Result<(), String>
);

impl Reveal {
    pub fn to_the_system() -> Self {
        Reveal::new(|path| {
            let file = std::path::PathBuf::from(path);
            if !file.exists() {
                return Err(format!("{} is no longer there.", where_it_lives(&file)));
            }
            // A folder is shown by opening it, not by selecting it in its
            // parent: "Open themes folder" means the themes, not their
            // neighbours.
            let folder = file.is_dir();

            #[cfg(target_os = "macos")]
            let mut command = {
                let mut command = std::process::Command::new("open");
                if !folder {
                    command.arg("-R");
                }
                command.arg(&file);
                command
            };

            #[cfg(target_os = "windows")]
            let mut command = {
                use std::os::windows::process::CommandExt;
                let mut command = std::process::Command::new("explorer.exe");
                if folder {
                    command.arg(&file);
                } else {
                    // Written out as it is, because Explorer reads only the
                    // path after `/select,` in quotes: the whole argument
                    // quoted, which is what `arg` does to a path with a space
                    // in it, opens the Documents folder instead.
                    command.raw_arg(format!("/select,\"{}\"", file.display()));
                }
                command
            };

            // Nothing on Linux selects a file portably, so the folder it is in
            // is what opens. Saying the folder is the whole of what the item
            // promises anywhere.
            #[cfg(not(any(target_os = "macos", target_os = "windows")))]
            let mut command = {
                let mut command = std::process::Command::new("xdg-open");
                command.arg(if folder {
                    file.as_path()
                } else {
                    file.parent().unwrap_or(&file)
                });
                command
            };

            command
                .spawn()
                .map(|_| ())
                .map_err(|err| format!("Could not show the document: {err}"))
        })
    }

    pub fn show(&self, path: &str) -> Result<(), String> {
        (self.0)(path)
    }
}

fn where_it_lives(file: &std::path::Path) -> String {
    file.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| file.display().to_string())
}

/// What the file manager is called here.
pub fn file_manager_name() -> &'static str {
    if cfg!(target_os = "macos") {
        "Finder"
    } else if cfg!(target_os = "windows") {
        "File Explorer"
    } else {
        "the file manager"
    }
}

/// Where the reader's settings and themes live, and what to wear for this run.
///
/// A path rather than an open [`Store`], because a component's props have to
/// be `Clone` and `PartialEq` and a settings table is neither — and because
/// the store is this window's, made where the window's state is made.
#[derive(Clone, PartialEq)]
pub struct Config {
    pub dir: std::path::PathBuf,
    /// `--theme N`, which chooses for this run without writing it down.
    pub theme: Option<usize>,
    /// Whether to watch the themes directory and the open document — see
    /// [`crate::watch`].
    ///
    /// **Only the harness reads this**: the binary provides one
    /// `Arc<Watching>` per process as a context and a window uses it whatever
    /// this says. Off with no context, because `Watching` has no way to stop —
    /// the thread outlives the handle, which is nothing at one per process and
    /// a hundred threads on a `cargo test`. A test posts news into the mailbox
    /// itself; one test asks for the real watcher.
    pub watch: bool,
    /// What this window is called — `main`, then `reader-1`, and so on.
    ///
    /// It is the name `watch.rs` reports a rewritten document to, and the
    /// name [`crate::emit::Exchange`] routes that report by, which is the
    /// whole of why a window needs one. See [`crate::windows`].
    pub window: String,
}

impl Config {
    /// The reader's own directory. See [`crate::config::config_dir`]: it is
    /// deliberately not the installed app's.
    pub fn here() -> Config {
        Config {
            dir: crate::config::config_dir(),
            theme: None,
            watch: true,
            window: crate::windows::MAIN.to_string(),
        }
    }

    pub fn at(dir: impl Into<std::path::PathBuf>) -> Config {
        Config {
            dir: dir.into(),
            theme: None,
            watch: false,
            window: crate::windows::MAIN.to_string(),
        }
    }
}

door!(
    /// How big the window is, asked of whatever knows: width and height in
    /// logical pixels, and the scale factor.
    ///
    /// A number rather than `use_window()`, which consumes an `Arc<dyn
    /// winit::Window>` a headless test cannot provide. The shell answers it out of
    /// the real window and the harness out of its own viewport — and a component
    /// that reaches into winit is a component that knows what it is running
    /// under.
    Screen() -> (f64, f64, f64)
);

impl Screen {
    /// A window of a fixed size, which is what a test has.
    pub fn fixed(width: f64, height: f64, scale: f64) -> Self {
        Screen::new(move || (width, height, scale))
    }

    pub fn get(&self) -> (f64, f64, f64) {
        (self.0)()
    }
}

door!(
    /// Whether the machine is in dark mode, asked of whatever knows. [`Screen`]'s
    /// sibling, for the same reason.
    ///
    /// `Option<bool>`, because winit says `Option<Theme>` and the absence is
    /// real: a platform that does not
    /// report an appearance must leave the reader wearing what they chose rather
    /// than be read as "light". See [`crate::store::Store::outside`].
    Appearance() -> Option<bool>
);

door!(
    /// Whether this window is one tab of several, asked of the window: a tab
    /// is macOS's idea, and everywhere else the answer is no.
    Tabs() -> bool
);

impl Tabs {
    pub fn get(&self) -> bool {
        (self.0)()
    }
}

impl Appearance {
    /// A machine that will not say, which is what a shell that has not
    /// provided one leaves behind and what most tests want.
    pub fn unknown() -> Self {
        Appearance::new(|| None)
    }

    pub fn get(&self) -> Option<bool> {
        (self.0)()
    }
}

/// Said beside a theme chosen against the machine while following it: the
/// choice holds, and the reader has to know for how long.
pub const UNTIL_THE_SYSTEM_SWITCHES: &str = "Until the system next switches light and dark.";

/// Asked before the pages of a signed document change. A highlight or ink
/// is not asked about: it is appended after the signed bytes, which is
/// what other programs expect of a signed document (`objects::incremental`).
pub const CHANGING_BREAKS_A_SIGNATURE: &str = "This document carries a digital signature. \
     The signed version stays in the file, but most programs will say that its pages \
     were changed after it was signed.";

/// One change to the highlights, as it can be taken back: the journal as it
/// was, and the file as it was when the change went into the file. Undoing
/// one puts both back and leaves its opposite on the other stack.
struct Step {
    journal: Vec<crate::library::Highlight>,
    file: Option<crate::markup::Before>,
    /// The bookmarks that were on pages the step brings back, for a page
    /// edit, which took them out with the pages. Every other bookmark moves
    /// with its page by `moved`, so that one set or taken off since the
    /// edit stays as it is.
    marks: Vec<crate::library::Mark>,
    /// Where each page of the document goes when the step is taken, for a
    /// page edit: the reader's place, the selection and the history follow
    /// it.
    moved: Option<crate::arrange::Moved>,
}

/// How many changes back ⌘Z reaches. Each one in the file is a copy of it.
const UNDO_DEPTH: usize = 30;

/// How much of the disk those copies may take, per window: thirty of a
/// paper, five of a 100MB book. The last change can always be taken back.
const UNDO_BYTES: u64 = 512 << 20;

/// Something weighty, held until the reader says yes: a rewrite of a signed
/// document, a theme deleted, every highlight taken out.
/// See [`crate::prefs::Ask`].
///
/// **A window with a button, not "do it again".** With "do it again", a
/// double click would break a signature nobody had agreed to break, and a
/// question spent the moment it was asked would let the next change, minutes
/// later, break it without a word.
pub struct Asking {
    /// The window's title, which is the question: "Delete Nord?".
    pub title: String,
    /// What the question says.
    pub says: String,
    /// What the button that goes ahead says: "Highlight anyway".
    pub go: &'static str,
    /// Whether the question is about the open document. A reload or another
    /// document takes such a question down; one about a theme or a palette
    /// stays up.
    of_document: bool,
    then: Then,
    /// The other button, beside `go`.
    pub other: Other,
}

/// The second button of a question.
pub enum Other {
    /// A button that goes back, and what it says: "Cancel".
    Keep(&'static str),
    /// A second way to go ahead, what it says, and what it does. With this,
    /// `go` is the default answer and the window has no Cancel button:
    /// Escape and the close button cancel.
    Also(&'static str, Then),
}

/// What a question does when it is answered.
type Then = Box<dyn FnOnce(&mut Viewer)>;

/// The toolbar's height, the notice line's, and the hairline between them and
/// the document.
///
/// Stated rather than measured: there is no `ResizeObserver` and no
/// `get_client_rect` callable safely from an event. Three numbers rather than
/// one because either of the first two can be taken away — the toolbar key
/// puts it down, presenting puts everything down. See [`Viewer::chrome`].
pub const TOOLBAR: f64 = 46.0;
/// The toolbar's own bottom border. It is the only hairline: the notice line
/// has none.
const HAIRLINE: f64 = 1.0;

/// What the chrome costs with all of it on screen, which is what a window
/// opens with.
pub const CHROME: f64 = TOOLBAR + HAIRLINE;

/// How far one press of an arrow moves the page.
const LINE: f64 = 60.0;

/// What the scrollbar moves: how far it scrolls, how tall its window and its
/// content are, where it is, and what is above it in the window.
struct Rolled {
    room: f64,
    track: f64,
    content: f64,
    at: f64,
    above: f64,
}

/// How wide the scrollbar is, and the shortest its thumb is allowed to be.
/// The width is in `styles.rs` as well, and has to be: the bar is drawn by
/// CSS and positioned by arithmetic — the page count sits to its left.
pub const BAR: f64 = 12.0;
const MIN_THUMB: f64 = 34.0;

/// What a screen keeps of itself when a screen is scrolled, so a paragraph
/// read across the join is not lost. Half a screen is half of *this* rather
/// than half the window,
/// or `d` twice and Space once land in two different places.
const OVERLAP: f64 = 60.0;

/// How many places back a reader can step.
///
/// Deep enough to walk out of a chain of cross-references, shallow enough that
/// it is a history rather than a log.
const HISTORY_LIMIT: usize = 50;

/// A place Back or Forward goes to. It is kept as both views show it, so that
/// a look at the other one leaves it where it was.
#[derive(Clone, Copy)]
struct Been {
    /// On the pages, as a fraction of the page as it is trimmed and turned.
    on_pages: Anchor,
    /// In the text view, if that is where the reader was.
    in_text: Option<Anchor>,
}

/// The sizes the interface steps through. See [`Viewer::scale_ui`].
const UI_SCALES: [f64; 9] = [0.8, 0.9, 1.0, 1.1, 1.2, 1.3, 1.5, 1.75, 2.0];

/// How much of the window a match is brought to when the reader is taken to
/// one: a third down, so there is something above it to read into.
const REVEAL: f64 = 0.3;

/// How many pages of text are kept for the sake of a selection.
///
/// A page is about 100KB of characters and boxes, and every mounted page a
/// selection touches asks for its text on every render — which at a quarter
/// size, or in a spread, is sixteen pages. Eight would hold a spread and its
/// neighbours, but a longer sweep would then extract every page again each
/// frame. Twenty-four is 2.4MB against the 23MB two page textures cost. See
/// [`Viewer::texts`], the one cache in this file that is bounded where the
/// links beside it are not.
pub const TEXT_CACHE: usize = 24;

/// How long after a press a second one in the same place is the same gesture.
/// Blitz's own number for the fields it owns, restated because a page cannot
/// be told about a double click and has to count one — see
/// [`Viewer::begin_sweep`].
/// The six colour fields of the palette being edited, in swatch order, as
/// [`Viewer::picking`] names them.
pub const PALETTE_FIELDS: [&str; crate::palettes::SIZE] = [
    "palette_color_1",
    "palette_color_2",
    "palette_color_3",
    "palette_color_4",
    "palette_color_5",
    "palette_color_6",
];

/// How long the first half of a key sequence waits for the second.
const SEQUENCE_LASTS: std::time::Duration = std::time::Duration::from_millis(1200);

/// How long ago `then` was, on the clock the reader's timers count by. See
/// [`crate::emit::now`].
pub(crate) fn since(then: std::time::Instant) -> std::time::Duration {
    crate::emit::now().saturating_duration_since(then)
}

/// How long a message stays on the notice line.
const NOTICE_LASTS: std::time::Duration = std::time::Duration::from_millis(4200);

/// How long the way back from a link stays on screen. Long enough to read the
/// reference the link led to; ⌘[ still goes back after it has gone.
const BACK_LASTS: std::time::Duration = std::time::Duration::from_secs(6);

/// The space between a link and its card, in CSS pixels.
const GLANCE_GAP: f64 = 6.0;

/// The height of the strip on the card's side next to the link, which says
/// where the link leads. Only the strip takes the pointer: the rest of the
/// card lets presses through to the text under it.
const GLANCE_STRIP: f64 = 30.0;

/// How long a card stays after the pointer leaves its link, so the pointer
/// can cross the gap onto the card's strip. On the strip, it stays until the
/// pointer leaves the strip.
const GLANCE_GRACE: std::time::Duration = std::time::Duration::from_millis(300);

/// A link the pointer rests on, and where it leads.
#[derive(Clone, Debug, PartialEq)]
struct Glance {
    /// The page the link is on, one-based, and the link's place among that
    /// page's links.
    page: usize,
    at: usize,
    /// The link's area, in CSS pixels from the top left of its page's box.
    area: Rect,
    /// Where it leads, one-based, and where on that page.
    to: usize,
    spot: Option<Pin>,
    /// Whether the pointer has rested long enough for the card to show.
    shown: bool,
    /// Whether the pointer is on the card, which keeps it up.
    held: bool,
    /// Whether the pointer is on the link, which also keeps the card up.
    on_link: bool,
    /// Where the document was scrolled to when the pointer came to rest. A
    /// scroll moves the link away from the pointer, so the card goes.
    scroll: f64,
    /// Set when the pointer rests on a reference with no link behind it,
    /// such as "[12]" or "Figure 3", rather than on a link. `at` is then
    /// [`REFERENCE`], and `to` is nought until the line is found.
    reference: Option<Referred>,
}

/// What [`Glance`] keeps of a reference with no link behind it.
#[derive(Clone, Debug, PartialEq)]
struct Referred {
    /// Where the reference begins among its page's characters, which tells
    /// one reference on a page from another.
    from: usize,
    /// Whether it names a figure, whose caption is usually under it.
    figure: bool,
    /// The line it leads to, in the page's points, once it is found.
    line: Option<Rect>,
    /// The look for that line, while it lasts.
    looking: Option<Landing<Leads>>,
}

/// The place among its page's links that [`Glance`] gives a reference with
/// no link behind it, which no link has.
const REFERENCE: usize = usize::MAX;

/// The card that shows where a link leads: a band of the page it leads to,
/// as wide as the link's page and in the window's space.
#[derive(Clone, Debug, PartialEq)]
pub struct GlanceCard {
    /// One page widget is made for each rest on a link, so this is its key.
    pub rest: u64,
    /// The page shown, from nought.
    pub index: usize,
    pub top: f64,
    pub left: f64,
    pub width: f64,
    /// The height of the band of the page, without the strip.
    pub height: f64,
    /// Whether the card is above the link, so that its strip is at its
    /// bottom.
    pub above: bool,
    /// What the reader calls the page.
    pub label: String,
    /// The band of the page that the card shows.
    pub view: crate::layout::View,
    /// The links on the page, in fractions of the band, so that they are
    /// tinted as they are on the page itself.
    pub links: Vec<[f32; 4]>,
}

/// The comment cards beside a page, where the window leaves room for them:
/// how far from the page, and how narrow the room may be before there are
/// only badges.
const CARD_GAP: f64 = 14.0;
/// `.scrollbar`'s width, which is drawn over the window's right edge.
const SCROLLBAR: f64 = 12.0;
const CARD_MIN: f64 = 160.0;
const CARD_MAX: f64 = 280.0;
/// The room a card leaves above and below it in the window, when it is as
/// tall as the window allows. See [`Card::capped`].
const CARD_MARGIN: f64 = 24.0;

/// Where the card of a comment not yet written sits among a page's notes,
/// which no note in a document can: a comment on a passage not yet marked is
/// written in a card beside the page, as one on a mark is.
const DRAFT: Rect = Rect {
    left: -1.0,
    top: -1.0,
    width: 0.0,
    height: 0.0,
};

/// A card and its passage where they were drawn, and the comment they are:
/// its page and where it sits on it. See [`Viewer::note_under`].
type NoteSpot = (Rect, Rect, (usize, Rect));

/// A comment shown beside its page: where, and what it says.
struct Card {
    page: usize,
    top: f64,
    left: f64,
    width: f64,
    /// How tall stacking took it to be.
    tall: f64,
    /// **Its words are more than the window holds**, so the card is as tall
    /// as the window allows and they scroll inside it: nothing of a comment
    /// is ever out of reach. `None` for a card that shows all of it.
    capped: Option<f64>,
    /// The passage it is about, in the same coordinates.
    passage: Rect,
    note: crate::render::Note,
}

/// **Every comment on a mounted page, in the margin beside it, as a word
/// processor shows them** — on whichever side of the page the window has
/// room, and as a badge where it has none: the page is never narrowed to make
/// room. Right of the page by preference, left of it for a comment on the
/// left column of a two-column page, and for any on the left page of a
/// spread. A card starts level with its line and is pushed down past the one
/// above it, so two comments close together do not cover each other.
///
/// **All of every comment can be reached**: a card is never taller than the
/// window (its words scroll inside it past that, see [`Card::capped`]) and
/// never runs past the end of the document, where no scroll could reach it.
///
/// In the layout's own coordinates; the caller takes the scroll off.
fn comment_cards(
    boxes: &[Placed],
    viewport: Size,
    content_height: f64,
    scroll_left: f64,
    on_the_left: impl Fn(usize, Rect) -> bool,
) -> Vec<Card> {
    // The document's right edge on screen, less the scrollbar drawn over
    // it. And its left, which is the window's.
    let edge = scroll_left + viewport.width - SCROLLBAR;
    let start = scroll_left;
    let mut cards: Vec<Card> = Vec::new();
    for placed in boxes {
        let beside = |other: &&Placed| {
            other.top < placed.top + placed.height && placed.top < other.top + other.height
        };
        // What is right of the page: the next page of a spread, or the edge.
        let right = placed.left + placed.width;
        let beyond = boxes
            .iter()
            .filter(beside)
            .map(|other| other.left)
            .filter(|left| *left >= right)
            .fold(edge, f64::min);
        let room = beyond - right - 2.0 * CARD_GAP;
        let rightwards = (room >= CARD_MIN).then(|| (right + CARD_GAP, room.min(CARD_MAX)));
        // And left of it: the page before it in a spread, or the start.
        let before = boxes
            .iter()
            .filter(beside)
            .map(|other| other.left + other.width)
            .filter(|end| *end <= placed.left)
            .fold(start, f64::max);
        let room = placed.left - before - 2.0 * CARD_GAP;
        let leftwards = (room >= CARD_MIN).then(|| {
            let width = room.min(CARD_MAX);
            (placed.left - CARD_GAP - width, width)
        });
        for (area, note) in &placed.notes {
            // Left for the left column; and any comment on the left page of
            // a spread goes left for want of room at its right.
            let side = if on_the_left(placed.index + 1, note.rect) {
                leftwards.or(rightwards)
            } else {
                rightwards.or(leftwards)
            };
            let Some((left, width)) = side else {
                continue;
            };
            cards.push(Card {
                page: placed.index + 1,
                top: placed.top + area.top,
                left,
                width,
                tall: 0.0,
                capped: None,
                passage: Rect {
                    left: placed.left + area.left,
                    top: placed.top + area.top,
                    width: area.width,
                    height: area.height,
                },
                note: note.clone(),
            });
        }
    }
    cards.sort_by(|a, b| {
        (a.left, a.top)
            .partial_cmp(&(b.left, b.top))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let tallest = (viewport.height - 2.0 * CARD_MARGIN).max(CARD_MIN);
    let mut below: Option<(f64, f64)> = None;
    for card in &mut cards {
        if let Some((_, bottom)) = below.filter(|(left, _)| (*left - card.left).abs() < 0.5) {
            card.top = card.top.max(bottom + 8.0);
        }
        // Its lines under a line for who wrote it and when and over Edit.
        // `.note-card-text`'s line is the 22; Edit's row is the 30.
        let lines = note_lines(&card.note.text, card.width - 24.0) as f64;
        let tall = 18.0 + 17.0 + 30.0 + lines * 22.0;
        if tall > tallest {
            card.capped = Some(tallest);
        }
        card.tall = tall.min(tallest);
        // Up from the end of the document rather than past it.
        card.top = card
            .top
            .min(content_height - CARD_MARGIN - card.tall)
            .max(0.0);
        below = Some((card.left, card.top + card.tall));
    }
    cards
}

/// About how many lines a comment takes at a width: `.note-card-text`'s 16px
/// type at about eight pixels a character, each paragraph on lines of its own.
fn note_lines(text: &str, width: f64) -> usize {
    let per_line = ((width / 8.4) as usize).max(1);
    text.split('\n')
        .map(|line| line.chars().count().div_ceil(per_line).max(1))
        .sum()
}

/// How far down the window the pointer counts as reaching for the toolbar.
///
/// **The handle's own band and everything above it, not the window's edge.**
/// macOS slides its own title bar and traffic lights over the top eight
/// pixels the moment a pointer arrives there, so a handle there would be under
/// the one thing the system puts in front of it. The handle sits lower (see
/// `.peek-line`), so the reach runs from the edge down past the foot of it:
/// wherever the pointer is in that band it is either on the handle or on its
/// way to it.
const PEEK_REACH: f64 = 130.0;

/// And how far down it stays once it is down. It must be below [`PEEK_REACH`]
/// with room to spare: a handle that goes away as the hand arrives is worse
/// than one that was never offered.
const PEEK_KEEP: f64 = 180.0;

/// How long the page pill stays up after a scroll.
const PILL_LASTS: std::time::Duration = std::time::Duration::from_millis(1100);

/// And how long the scrollbar stays up after one. Longer than the pill by
/// some way: the pill is a sentence, read once and done with, and the bar is
/// where the reader's hand goes next — a bar that leaves as fast as the pill
/// is a bar that cannot be caught.
const BAR_LASTS: std::time::Duration = std::time::Duration::from_millis(2500);

const DOUBLE_CLICK: std::time::Duration = std::time::Duration::from_millis(500);

/// How far a press may slide, in CSS pixels, and still be a click. Pressing a
/// clickpad down moves the pointer; at 2 a tap on a mark is a sweep about
/// one time in three on Windows. Windows' own drag threshold is 4.
const CLICK_SLOP: f64 = 4.0;

/// How long a zoom gesture goes on being one after its last event: long
/// enough that a slow drag is not cut into three, short enough that the page
/// comes back sharp before the reader has read a line. See
/// [`Viewer::settle_zoom`].
const ZOOM_SETTLES: std::time::Duration = std::time::Duration::from_millis(180);

/// How long a page turn asked for by a wheel keeps the next one waiting.
///
/// **A swipe is a stream and a keystroke is not.** One flick of a trackpad is
/// dozens of events and then its momentum, and at the foot of a page in paged
/// mode every one of them would turn one, and a swipe would run through a
/// chapter. Only the wheel is held back, and only at an edge; a key turns
/// every time it is pressed.
// ponytail: a plain gap, so a mouse wheel spun hard turns about three pages a
// second. If that is ever too few, the phase winit knows about — momentum or
// the reader's own fingers — is the thing to ask.
const TURN_GAP: std::time::Duration = std::time::Duration::from_millis(400);

/// How wide the stationary scroll's marker is, and so how far its own edge is
/// held back from the window's: half of itself, because it is centred on the
/// point the button went down on.
///
/// The only place the number is written. `.still-anchor` carries no size of
/// its own — the box and the drawing inside it are both set from here, which
/// is the whole reason the marker is an `<svg>` rather than a bordered div.
const STILL_MARK: f64 = 34.0;

/// The marker itself, on the 24px grid the rest of the icons are drawn on: a
/// ring in the theme's own surface and line, a chevron for each way the
/// document can move from where it is (see [`Viewer::still_ways`]), and the
/// point the distance is measured from.
///
/// **Drawn rather than bordered.** As a div with `border-radius: 50%` and a
/// hairline border, on a 2x screen the ring comes out heavier down one
/// side than the other — a grey sliver on the left of a shape whose whole job
/// is to be symmetrical. A stroked circle goes through the same path
/// rasteriser as every other icon in the window and is round by construction.
fn still_mark(paper: &str, line: &str, ink: &str, ways: Ways) -> String {
    // Up, down, left and right, in the order of `Ways`.
    const CHEVRONS: [&str; 4] = [
        "M12 5.2l-3.4 3.7M12 5.2l3.4 3.7",
        "M12 18.8l-3.4-3.7M12 18.8l3.4-3.7",
        "M5.2 12l3.7-3.4M5.2 12l3.7 3.4",
        "M18.8 12l-3.7-3.4M18.8 12l-3.7 3.4",
    ];
    let chevrons: String = CHEVRONS
        .iter()
        .zip(ways)
        .filter(|(_, open)| *open)
        .map(|(path, _)| *path)
        .collect();
    format!(
        r#"<circle cx="12" cy="12" r="11.4" fill="{paper}" stroke="{line}" stroke-width="0.72"/><path d="{chevrons}" fill="none" stroke="{ink}" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round"/><circle cx="12" cy="12" r="1.4" fill="{ink}"/>"#
    )
}

/// Whether the document can move up, down, left and right from where it is.
type Ways = [bool; 4];

/// The names of the ways that are open, for the marker's `data-ways`.
fn ways_named(ways: Ways) -> String {
    ["up", "down", "left", "right"]
        .iter()
        .zip(ways)
        .filter(|(_, open)| *open)
        .map(|(name, _)| *name)
        .collect::<Vec<_>>()
        .join(" ")
}

/// The stationary scroll's dead zone: a pointer within this many pixels of
/// the anchor moves the document not at all. Firefox's own number, and the
/// whole of what keeps a hand resting on the button from creeping down the
/// page.
const STILL_DEAD: f64 = 12.0;

/// How often the stationary scroll steps — a frame — and the interval the
/// speed curve below is quoted in, which is not the same number. See
/// [`still_speed`].
const STILL_TICK: std::time::Duration = std::time::Duration::from_millis(16);

/// How near the top or bottom of the document a sweep has to come for the
/// document to scroll under it.
const SWEEP_EDGE: f64 = 24.0;
const STILL_STEP: f64 = 20.0;

/// The zoom ladder, in sixteen steps from 25% to 600%.
const ZOOMS: [f64; 16] = [
    0.25, 0.33, 0.5, 0.67, 0.75, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0, 6.0,
];

/// How fast the stationary scroll runs when the pointer is `delta` pixels from
/// the anchor, in pixels per [`STILL_STEP`].
///
/// **Firefox's own curve**, `d^1.5 - 1` past the dead zone, because this is
/// Firefox's gesture: a reader who has it in their fingers should find it
/// here behaving exactly as it does there. It is why the pointer just outside
/// the marker creeps and the pointer at the edge of the window flies, with no
/// step between the two.
fn still_speed(delta: f64) -> f64 {
    let far = delta / STILL_DEAD;
    if far > 1.0 {
        far * far.sqrt() - 1.0
    } else if far < -1.0 {
        far * (-far).sqrt() + 1.0
    } else {
        0.0
    }
}

door!(
    /// What opening a link outside the document does.
    ///
    /// A context rather than a call, for the reason [`Screen`] is one.
    /// `webbrowser::open` is the default, so a shell providing nothing still opens
    /// links; a harness providing its own can watch where a link would have gone
    /// without a browser window arriving on somebody's screen mid-`cargo test`.
    /// A document's own links do not go through the DOM, so they need their own
    /// way out — `nav.rs` is the same door for an `<a href>` in the chrome.
    Away(&str)
);

/// A link's address as [`Away`] will open it, or `None` where it will not.
/// The two shapes documents write without a scheme get one: a bare `www.`
/// and a `doi:`.
fn openable(url: &str) -> Option<String> {
    let url = url.trim();
    let lower = url.to_ascii_lowercase();
    if crate::nav::opens(url) {
        Some(url.to_string())
    } else if lower.starts_with("www.") {
        Some(format!("https://{url}"))
    } else if lower.starts_with("doi:") {
        Some(format!("https://doi.org/{}", url[4..].trim_start()))
    } else {
        None
    }
}

/// Where "Look up" sends a word: the system's dictionary on macOS, and a
/// web search for its meaning elsewhere.
fn look_up_address(word: &str) -> String {
    let encoded: String = (word.bytes())
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (byte as char).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect();
    if cfg!(target_os = "macos") {
        format!("dict://{encoded}")
    } else {
        format!("https://duckduckgo.com/?q=define+{encoded}")
    }
}

impl Away {
    /// The default: hand the address to the system, if it is one this app
    /// opens at all. See [`crate::nav::opens`]. A dictionary address is
    /// the app's own, from "Look up", and goes to Dictionary.
    pub fn to_the_system() -> Self {
        Away::new(|url| {
            if cfg!(target_os = "macos") && url.starts_with("dict://") {
                match std::process::Command::new("open").arg(url).spawn() {
                    // Waited for, so that it does not stay behind as a
                    // process that has ended until the app does.
                    Ok(mut child) => {
                        std::thread::spawn(move || child.wait());
                    }
                    Err(err) => eprintln!("could not look up {url}: {err}"),
                }
            } else if crate::nav::opens(url) {
                if let Err(err) = webbrowser::open(url) {
                    eprintln!("could not open {url}: {err}");
                }
            }
        })
    }

    pub fn open(&self, url: &str) {
        (self.0)(url);
    }
}

door!(
    /// Where a copied passage goes.
    ///
    /// A context holding one closure, for the reason [`Away`] is one: a suite that
    /// took the real clipboard would empty the clipboard of whoever is running
    /// `cargo test`.
    ///
    /// The selection is the reader's own ([`crate::select`]), so copying it is
    /// too. Answers whether the clipboard took it.
    Clip(Clipped<'_>) -> bool
);

/// What goes on the clipboard: words, or a picture as rows of RGBA bytes.
#[derive(Clone, Copy)]
pub enum Clipped<'a> {
    Text(&'a str),
    Picture {
        width: u32,
        height: u32,
        rgba: &'a [u8],
    },
}

impl Clip {
    /// The default: the system's clipboard, through the shell provider Blitz
    /// already hands every window. `None` for a shell that provided none,
    /// which says so once rather than silently copying nothing — a reader who
    /// presses ⌘C and pastes what they copied an hour ago has no way to tell
    /// that from a key that is not bound.
    ///
    /// A picture goes through arboard, which the shell has no door for. The
    /// window keeps its clipboard once it has one, since on Linux the window
    /// that copied is what hands the picture to the program it is pasted in.
    pub fn to_the_system(shell: Option<Arc<dyn blitz_traits::shell::ShellProvider>>) -> Self {
        let board = std::cell::RefCell::new(None::<arboard::Clipboard>);
        Clip::new(move |clipped| match clipped {
            Clipped::Text(text) => shell
                .as_ref()
                .is_some_and(|shell| shell.set_clipboard_text(text.to_string()).is_ok()),
            Clipped::Picture {
                width,
                height,
                rgba,
            } => {
                let mut board = board.borrow_mut();
                if board.is_none() {
                    *board = arboard::Clipboard::new().ok();
                }
                board.as_mut().is_some_and(|board| {
                    board
                        .set_image(arboard::ImageData {
                            width: width as usize,
                            height: height as usize,
                            bytes: rgba.into(),
                        })
                        .is_ok()
                })
            }
        })
    }

    /// Copy `text`, and say `done` — or, when the clipboard would not take
    /// it, say that instead: "Copied." over a clipboard still holding what
    /// was there before is a paste of the wrong thing later.
    pub fn copy(&self, text: &str, done: &str) -> String {
        self.put(Clipped::Text(text), done)
    }

    /// [`Self::copy`] for anything the clipboard takes.
    pub fn put(&self, clipped: Clipped, done: &str) -> String {
        if (self.0)(clipped) {
            done.into()
        } else {
            "The clipboard would not take it, so nothing was copied.".into()
        }
    }
}

door!(
    /// Which document the reader chose, when they were asked.
    ///
    /// A context holding one closure, for the reason [`Clip`] is one: the thing it
    /// stands for is a modal window belonging to the operating system, and a test
    /// that opened one would sit there until somebody clicked it. `blitz-shell`
    /// already carries the picker — `open_file_dialog` on the shell provider,
    /// behind its `file-dialog` feature, which is `rfd` — so this is a door in the
    /// shell like the clipboard beside it rather than a dependency of its own.
    ///
    /// **It asks and does not answer, and that is a crash rather than a taste.**
    /// `rfd` runs `NSOpenPanel` *modally*, which spins a nested run loop, which
    /// delivers events to winit while it is still inside `EventHandler::handle` —
    /// a click on a menu item is what got us here. That handler panics on
    /// re-entry, correctly. So the picker opens on a thread of its own, where
    /// `rfd` dispatches it back onto the main queue once the click has been
    /// handled, and the answer comes back as news in the mailbox like the document
    /// dropped on the window and the one handed over by a second launch.
    ///
    /// A picker the reader closed sends nothing, which is what cancelling means.
    Pick(Opening)
);

door!(
    /// A file named for a page edit: where a new file is saved, or which files
    /// are read. `Some(path)` is the name a save dialog suggests; an open
    /// dialog has none. Like [`Pick`], it asks on a thread and answers into
    /// the mailbox, as [`crate::emit::Event::Chosen`]; a dialog the reader
    /// closed sends nothing.
    Choose(Choosing, Option<String>)
);

pub use crate::emit::Choosing;

impl Choose {
    /// The system's own dialogs, through `rfd`, on a thread for `Pick`'s
    /// reason.
    pub fn from_the_system(post: crate::emit::Post) -> Self {
        Choose::new(move |choosing, suggested| {
            let post = post.clone();
            std::thread::spawn(move || {
                let mut dialog = (choosing.filters().iter())
                    .fold(rfd::FileDialog::new(), |dialog, (name, extensions)| {
                        dialog.add_filter(*name, extensions)
                    });
                if let Some(title) = choosing.title() {
                    dialog = dialog.set_title(title);
                }
                let chosen: Vec<std::path::PathBuf> = match &suggested {
                    Some(path) => {
                        let path = std::path::Path::new(path);
                        let mut dialog = dialog;
                        if let Some(folder) = path.parent() {
                            dialog = dialog.set_directory(folder);
                        }
                        if let Some(name) = path.file_name() {
                            dialog = dialog.set_file_name(name.to_string_lossy());
                        }
                        dialog.save_file().into_iter().collect()
                    }
                    None if choosing.folder() => {
                        rfd::FileDialog::new().pick_folder().into_iter().collect()
                    }
                    None if choosing.several() => dialog.pick_files().unwrap_or_default(),
                    None => dialog.pick_file().into_iter().collect(),
                };
                if !chosen.is_empty() {
                    let chosen = chosen
                        .iter()
                        .map(|path| path.to_string_lossy().into_owned())
                        .collect();
                    post.send(crate::emit::News {
                        event: crate::emit::Event::Chosen(choosing, chosen),
                        target: None,
                    });
                }
            });
        })
    }

    /// Nobody to ask: nothing is chosen.
    pub fn unanswered() -> Self {
        Choose::new(|_, _| {})
    }

    /// Ask for a file. What comes back, comes back later.
    pub fn ask(&self, choosing: Choosing, suggested: Option<String>) {
        (self.0)(choosing, suggested);
    }
}

/// Which door a chosen document goes through: this window, or one of its own.
///
/// The two are a menu item apart in the interface and a whole window apart
/// underneath, and the choice has to travel with the ask because by the time
/// the answer arrives the menu it was chosen from is long shut.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opening {
    /// Here, replacing what this window is showing. ⌘O and the start screen.
    Here,
    /// Beside it, in a window of its own — "Open document in new window…",
    /// which is the two-documents-at-once route in one step.
    Beside,
    /// Beside it, as a tab of this window — "Open document in new tab…".
    /// macOS alone has tabs.
    InTab,
}

impl Opening {
    /// The news a chosen document arrives as. All three are handled in
    /// `Reader`'s one mailbox task, and `OpenDocument` is answered with
    /// `HandedOver`, which a drop and a second launch send: a picked document
    /// is the same thing happening for a different reason.
    pub(crate) fn event(self, path: String) -> crate::emit::Event {
        use crate::emit::Event;
        match self {
            Opening::Here => Event::OpenDocument(path),
            Opening::Beside => Event::OpenDocumentBeside(path),
            Opening::InTab => Event::OpenDocumentInTab(path),
        }
    }
}

impl Pick {
    /// The default: the system's own picker, filtered to PDFs, opened on a
    /// thread and answered into the mailbox.
    pub fn from_the_system(
        shell: Option<Arc<dyn blitz_traits::shell::ShellProvider>>,
        post: crate::emit::Post,
    ) -> Self {
        Pick::new(move |opening| {
            // Said once rather than silently choosing nothing, which is
            // `Clip`'s rule and the same reason: a reader who presses ⌘O and
            // gets no window cannot tell a shell that provided no picker from
            // a picker they cancelled.
            let Some(shell) = shell.clone() else {
                eprintln!("there is no picker to choose a document with");
                return;
            };
            let post = post.clone();
            std::thread::spawn(move || {
                let filter = blitz_traits::shell::FileDialogFilter {
                    name: "PDF".to_string(),
                    extensions: vec!["pdf".to_string()],
                };
                let chosen = shell
                    .open_file_dialog(false, Some(filter))
                    .into_iter()
                    .next();
                if let Some(path) = chosen {
                    post.send(crate::emit::News {
                        event: opening.event(path.to_string_lossy().into_owned()),
                        target: None,
                    });
                }
            });
        })
    }

    /// Ask for a document. What comes back, comes back later.
    pub fn ask(&self, opening: Opening) {
        (self.0)(opening);
    }
}

/// What the *window* can be asked to do, which is not the page's business.
///
/// A shell answers these against winit; the harness writes them down, which is
/// how "⌘N asks for a window" is a test rather than something checked by hand.
/// One closure and an enum rather than five closures, because a test that
/// wants to know what the reader asked for wants the list in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    /// A window of its own, on the start screen. See
    /// [`crate::windows::Desk::hand_over`].
    NewWindow,
    /// A *tab* of the window in front, which is macOS's own idea and is
    /// nothing anywhere else. It is asked for by name because the system will
    /// otherwise do it uninvited — see `tabs.rs` and `shell.rs`'s
    /// `can_create_surfaces` — and a reader who pressed ⌘N wanted a window.
    NewTab,
    /// The nth tab of this window's group, brought forward. One-based: ⌘1 is
    /// the first. A window that is not in a tab group has one tab, so this
    /// costs nothing where there are none.
    SelectTab(usize),
    /// The tab beside this one: to the right when `true`.
    StepTab(bool),
    /// This window, closed. On the last window that ends the app, which is
    /// how most people quit it.
    Close,
    /// All of them, and the app with them. Every other window is asked
    /// again from the start, whatever an earlier Quit left unasked.
    Quit,
    /// This window may go with the app: its answer when a Quit asks it.
    QuitAnswered,
    /// This window, minimized.
    Minimize,
    /// This document, in a window of its own — ⇧⌘O, and the menu item under
    /// it. Answered by `hand_over`, so a document already open somewhere is
    /// brought forward rather than opened twice.
    NewWindowOn(String),
    /// This document, in a tab of this window — "Open document in new tab…".
    NewTabOn(String),
    /// The interface drawn at this scale, in percent — the viewport's zoom.
    /// See [`Viewer::scale_ui`].
    UiScale(u32),
    /// A document handed to this window that it has no room for, sent on.
    /// Like [`Ask::NewWindowOn`], but whether it is a tab or a window is the
    /// setting's to say, as it is for a document arriving from outside.
    SendOn(String),
    /// This window is showing a different document now: where it is, and what
    /// to call it.
    ///
    /// Three things outside the reader have to be told and none is the
    /// reader's to reach: the desk (the restore list), the watch (still
    /// following the file open a moment ago) and the window's own title. The
    /// name travels with the path because the reader has already worked it out
    /// — `store::called` — and asking pdfium again means opening the file
    /// again.
    Showing { path: String, title: String },
    /// Full screen, on or off. Presenting is this and the chrome taken away,
    /// and the second half is the page's own — see [`Viewer::present`].
    FullScreen(bool),
}

door!(Frame(Ask));

door!(
    /// What starting a program does: the editor SyncTeX opens a source
    /// file in. The answer is nothing, or a sentence for the notice line. A
    /// harness writes the command down instead of starting anything.
    Launch(&[String]) -> Result<(), String>
);

door!(
    /// The voice that reads aloud: `Some` words to read, which stop whatever
    /// it was reading, or `None` to stop. When the words have been read, or
    /// the voice has failed to read them, it sends
    /// [`crate::emit::Event::Spoken`] with the token. The answer is
    /// nothing, or a sentence for the notice line. A harness writes the
    /// words down instead. See [`Viewer::read_aloud`].
    Voice(Option<String>, u64) -> Result<(), String>
);

impl Voice {
    /// The system's own voice: on macOS and Windows the command
    /// [`crate::speech::speak`] starts, and elsewhere speech-dispatcher,
    /// through a [`crate::speech::Speaker`] that the voice owns, so that the
    /// window going closes the connection and cancels what it was reading.
    pub fn to_the_system(post: crate::emit::Post) -> Self {
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        return Voice::speaking(post, crate::speech::speak);
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            let speaker = crate::speech::Speaker::new(post);
            Voice::new(move |words, token| speaker.say(words, token))
        }
    }

    /// A voice that reads through `speak`, which starts a process that
    /// reads the words it is given. The words have been read when the
    /// process ends well.
    pub fn speaking(
        post: crate::emit::Post,
        speak: fn(&str) -> std::io::Result<std::process::Child>,
    ) -> Self {
        type Reading = Arc<std::sync::Mutex<Option<std::process::Child>>>;
        /// Stops the voice when the window goes.
        struct Silencer(Reading);
        impl Drop for Silencer {
            fn drop(&mut self) {
                silence(self.0.lock().unwrap_or_else(|e| e.into_inner()).take());
            }
        }
        /// Stops the process reading, which is the voice.
        fn silence(child: Option<std::process::Child>) {
            if let Some(mut child) = child {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
        let reading: Reading = Arc::default();
        let silencer = Silencer(reading.clone());
        Voice::new(move |words, token| {
            let mut held = silencer.0.lock().unwrap_or_else(|e| e.into_inner());
            silence(held.take());
            let Some(words) = words else {
                return Ok(());
            };
            let child = speak(&words).map_err(|e| {
                format!(
                    "Reading aloud needs {}, which could not be started: {e}",
                    crate::speech::VOICE
                )
            })?;
            let id = child.id();
            *held = Some(child);
            let (reading, post) = (reading.clone(), post.clone());
            // ponytail: polled every 30ms, since the child is shared with
            // whatever stops it; a pipe that closes when it ends is the
            // upgrade if the poll ever shows.
            std::thread::spawn(move || loop {
                std::thread::sleep(std::time::Duration::from_millis(30));
                let mut held = reading.lock().unwrap_or_else(|e| e.into_inner());
                match held.as_mut() {
                    Some(child) if child.id() == id => match child.try_wait() {
                        Ok(None) => continue,
                        ended => {
                            held.take();
                            // Let go before telling, since the news may
                            // start the next sentence, which takes the lock.
                            drop(held);
                            let read = match ended {
                                Ok(Some(status)) if status.success() => Ok(()),
                                _ => Err(String::new()),
                            };
                            post.send(crate::emit::News {
                                event: crate::emit::Event::Spoken(token, read),
                                target: None,
                            });
                            return;
                        }
                    },
                    // Stopped, or reading something else now.
                    _ => return,
                }
            });
            Ok(())
        })
    }

    /// A voice that reads nothing, until the window has its own.
    pub fn silent() -> Self {
        Voice::new(|_, _| Ok(()))
    }

    pub fn say(&self, words: Option<String>, token: u64) -> Result<(), String> {
        (self.0)(words, token)
    }
}

impl Launch {
    pub fn to_the_system() -> Self {
        Launch::new(crate::synctex::launch)
    }

    pub fn open(&self, command: &[String]) -> Result<(), String> {
        (self.0)(command)
    }
}

impl Frame {
    /// What a window with nobody listening does, which is say so once. A
    /// reader who presses ⌘N and gets silence has no way to tell a shortcut
    /// that did nothing from one that is not bound.
    pub fn unanswered() -> Self {
        Frame::new(|ask| eprintln!("nothing is listening for {ask:?}"))
    }

    pub fn ask(&self, ask: Ask) {
        (self.0)(ask);
    }
}

/// Who left a note and when, as the line over its words says it: only when,
/// where the document names nobody.
fn byline(note: &crate::render::Note) -> String {
    [note.by.as_str(), note.when.as_str()]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

/// How tall a signature is dropped, in the page's own points.
///
/// Fixed rather than a fraction of the page: a signature is a fact about a
/// hand and not about the paper, and a name on a postcard is the same size as
/// the same name on a poster. Forty points is about 14mm.
const HAND_HEIGHT: f64 = 40.0;

/// The drawing pad in the Sign window, in CSS pixels.
///
/// Written down rather than measured, because a stroke arrives as a point
/// inside the element and Blitz gives an event its coordinates and not its
/// target's box. Sized from these on the element itself rather than in
/// `styles.rs`, which is a `const &str` and cannot interpolate — two numbers
/// that have to agree is the copy this codebase keeps warning about.
pub const PAD_WIDTH: f64 = 440.0;
pub const PAD_HEIGHT: f64 = 150.0;

/// One row of the markup list, wherever the mark itself is being kept.
#[derive(Clone, Debug, PartialEq)]
pub struct MarkRow {
    pub page: usize,
    pub color: String,
    /// The words under it — read off the page for a mark in the document,
    /// and remembered for one the journal is holding, because a mark that is
    /// beside a document may be beside a document that has been rewritten.
    pub quote: String,
    /// Its comment, or nothing. See [`crate::markup::Mark::note`].
    pub note: String,
    /// When it was made, if that is known. See [`crate::markup::Mark::made`].
    pub made: Option<crate::markup::PdfDate>,
    /// A highlight, another text markup, an area or a drawing.
    pub style: crate::markup::Style,
    pub key: MarkKey,
}

/// A control that takes something away for good, pressed once: the second
/// press on the same one is the one that acts. See [`Viewer::arm`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Arming {
    /// A highlight's row in the panel.
    Mark(MarkKey),
    /// A signature on the document: its page and annotation index.
    Placed(usize, usize),
    /// A kept signature, by id.
    Kept(String),
}

/// How to find a mark again in order to take it out.
///
/// A mark in the file is named by where it sits and removed by removing it; a
/// mark beside the file is named by an id this reader made up and removed from
/// a TOML table.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum MarkKey {
    /// In the document: the page, and where among that page's annotations.
    /// Good for as long as the document is the one it was read from, which
    /// is until the next write — and every write here is followed by a
    /// reopen and a re-read.
    InFile(usize, usize),
    /// Beside the document, in `library.toml`, by the id it was given.
    Beside(String),
}

/// A fit mode, spelled the way `settings.toml` spells it. One function rather
/// than two match arms in two places, because the value written and the value
/// read back have to be the same word and nothing else checks that they are.
fn name_of(fit: Fit) -> &'static str {
    match fit {
        Fit::Width => "width",
        Fit::Page => "page",
        Fit::Actual => "actual",
    }
}

/// Which page of the Settings window is open.
///
/// **A window in the flow rather than one of the system's**, because a second
/// winit window would be a second `Viewer` over a
/// second `Store`, and every setting changed in it would reach the reader on
/// its next launch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pane {
    Reading,
    Appearance,
    Window,
    Keyboard,
    About,
}

impl Pane {
    /// The five, in the order the nav column lists them.
    pub const ALL: [Pane; 5] = [
        Pane::Reading,
        Pane::Appearance,
        Pane::Window,
        Pane::Keyboard,
        Pane::About,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Pane::Reading => "Reading",
            Pane::Appearance => "Appearance",
            Pane::Window => "Window",
            Pane::Keyboard => "Keyboard",
            Pane::About => "About",
        }
    }

    /// The icon beside it, by the app's own name for the drawing.
    pub fn icon(self) -> &'static str {
        match self {
            Pane::Reading => "book",
            Pane::Appearance => "theme",
            Pane::Window => "sidebar",
            Pane::Keyboard => "keyboard",
            Pane::About => "info",
        }
    }
}

/// The toolbar's menus: what document is open, what it looks like, and how it
/// is laid out.
///
/// A list of choices with no room to show itself is what `keymap::EXTRA`'s
/// first two entries exist for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Menu {
    /// Under the document's name: what can be done with the document that is
    /// open — mark it, highlight in it, print it, copy what it is called.
    Document,
    /// Under "Open…": every way to bring a *different* document onto the
    /// screen, and the shelf of what was read before. Kept apart from
    /// [`Menu::Document`] because a menu opened by pressing
    /// the name of the paper you are reading should not be four items about
    /// papers you are not.
    Open,
    /// Under the theme's name: every theme installed, the one in use ticked.
    Theme,
    /// Under the zoom: the fit modes, a stepper and the presets.
    View,
    /// Under the cog: the switches somebody reaches for while reading, and
    /// the way to the window that holds all of them.
    Settings,
    /// Under "of 425": whether a page is called by the number printed on it
    /// or by where it falls in the file. Only where the two differ.
    Numbering,
    /// Under the pointer, from a right-click on the document: what can be
    /// done with what was clicked. See [`Viewer::context`].
    Context,
    /// Under the pointer, from a right-click on the start screen's title:
    /// whether the title is in plain or decorative type.
    Title,
    /// Under the pointer, from a right-click on a thumbnail: the page edits.
    /// See [`Viewer::open_pages_menu`].
    Pages,
}

impl Menu {
    /// What the button that opens it is called, which is also what the menu
    /// is called to a screen reader.
    pub fn label(self) -> &'static str {
        match self {
            Menu::Document => "Document",
            Menu::Open => "Open",
            Menu::Theme => "Theme",
            Menu::View => "View",
            Menu::Settings => "Settings",
            Menu::Numbering => "Page numbers",
            Menu::Context => "Actions",
            Menu::Title => "Title",
            Menu::Pages => "Pages",
        }
    }
}

/// A right-click on the document: where it was, and what was under it.
#[derive(Clone, Debug, PartialEq)]
pub struct Context {
    /// In the window's coordinates, which is where the menu opens.
    pub at: (f64, f64),
    /// The page it was on, one-based — the one in the middle of the window
    /// when it was not on a page.
    pub page: usize,
    /// Where on that page, in its box's space, when it was on one.
    pub on: Option<(f64, f64)>,
    pub over: Over,
    /// The picture under it, as [`crate::render::PageSource::pictures_of`]
    /// lists that page's: the smallest one, where they overlap. It comes
    /// with the stamp of the document it was found in, since the same place
    /// in the list is another picture once the file has changed.
    pub figure: Option<(usize, Option<crate::render::Stamp>)>,
}

/// What a right-click landed on, most particular first: a selection is
/// asked about before the link. A mark is asked about between the two, and
/// answers with its own menu — see [`Viewer::open_context`].
#[derive(Clone, Debug, PartialEq)]
pub enum Over {
    Selection,
    /// A link out of the document. One inside it is a click, and the page.
    Link(String),
    Page,
}

/// Everything the reader is looking at, and everything that changes it.
/// A document that will not open without a password, and what has been said
/// to it so far.
///
/// pdfium answers at open, so a locked document is a piece of *state*: the
/// window shows whatever it was showing, with a question over it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Locked {
    /// The document being asked about. Not opened, and not the document this
    /// window is showing: a reader who declines keeps what they had.
    pub path: String,
    /// What has been typed, in the clear. What is on screen is bullets — see
    /// [`Viewer::type_password`].
    pub typed: String,
    /// Whether an answer has already been given and refused, which is the
    /// difference between the two sentences over the field.
    pub wrong: bool,
    /// What goes on with the password, where the document is to be compared
    /// and not opened.
    pub compares: Option<Compares>,
}

/// What a comparison that met a locked file goes on with once it has the
/// password. See [`Viewer::ask_to_compare`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Compares {
    /// "Show differences".
    Show,
    /// "Save as a report…", with the path the report goes to.
    Report(String),
}

/// The sentence being read aloud: on page `page` (one-based), its place among
/// the page's sentences, its characters, and the token its voice answers with.
#[derive(Clone, Debug, PartialEq)]
pub struct Aloud {
    pub page: usize,
    pub nth: usize,
    pub runs: Vec<(usize, usize)>,
    pub token: u64,
}

/// A sticky note being written: a new one where a right-click asked for
/// it, or one already in the document. Its words are
/// [`Viewer::commenting`]. See [`Viewer::add_note_at`].
#[derive(Clone, Debug, PartialEq)]
pub enum Pinning {
    /// On page `page` (one-based), with its icon's top left at `at`, in
    /// the page's own points.
    New { page: usize, at: (f64, f64) },
    /// The note on page `page`, as it was read.
    Kept {
        page: usize,
        note: crate::render::Note,
    },
    /// Not a note: the picture in `file`, to go on page `page` with its top
    /// left at `at`, in the page's own points. The card's words are its
    /// description. See [`Viewer::add_picture_at`].
    Picture {
        page: usize,
        at: (f64, f64),
        file: String,
    },
}

/// The window that asks for the password a copy is given: the password,
/// typed twice, and whether the two were not the same when Save was
/// pressed. The password is never printed, as [`crate::emit::Password`]
/// is not.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Protecting {
    pub typed: String,
    pub again: String,
    pub differ: bool,
}

impl std::fmt::Debug for Protecting {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        (f.debug_struct("Protecting"))
            .field("differ", &self.differ)
            .finish_non_exhaustive()
    }
}

/// The Sign window: what is drawn on the pad, and what it will be called.
///
/// **The pad is the one place in this reader where the pointer draws**, so the
/// points are kept as they arrive, in the pad's own space, and normalised only
/// when the pad's size is in hand; see [`Viewer::draw_to`]. They are
/// deliberately not a `Signature` until then: a signature is a thing on disk
/// in a unit box, and these are pixels on a pad.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Signing {
    /// What the reader is calling it. A name is asked for because several are
    /// the ordinary case — a full name and a set of initials — and a list of
    /// rows all called the same thing is a list nobody can choose from.
    pub name: String,
    /// The strokes so far, in the pad's own pixels from its top left.
    pub strokes: Vec<Vec<[f64; 2]>>,
    /// Whether the pointer is down, which is what makes a move add a point to
    /// the last stroke rather than start one.
    pub drawing: bool,
    /// How big the pad was when it was last drawn on, so that the strokes can
    /// be put into the unit box without asking the DOM. Written by the pad's
    /// own press handler, which is the one place the size is known.
    pub pad: (f64, f64),
    /// Where the pad's top left corner is in the window, worked out at the
    /// press from the difference between the two coordinate systems the event
    /// carries. See [`Viewer::draw_from`].
    pub origin: (f64, f64),
    /// **The other half of a signature** — a date, a place, a printed name.
    /// Kept beside the strokes rather than in a window of its own because it
    /// is the same errand.
    pub line: String,
    /// What the window lists, read when it opens rather than on every render
    /// — each stroke on the pad is a render, and one of these opens the file.
    /// The signatures kept on disk, the ones already on the document's
    /// pages, and the digital signatures it carries.
    pub kept: Vec<crate::sign::Signature>,
    pub signed_here: Vec<crate::sign::Placed>,
    pub seals: Vec<crate::sign::Seal>,
}

/// What is armed and waiting for a click on a page.
///
/// **Signing is two gestures and this is the gap between them.** Choosing what
/// to put down and choosing where it goes are different questions, and a
/// window that answered both would have to contain the page. So the window
/// closes, this is armed, the pointer answers the second question, and Escape
/// disarms it like everything else in this reader that waits.
pub enum Placing {
    /// A name, drawn. Goes in as `/Ink`.
    Hand(crate::sign::Signature),
    /// A date or a line of text. Goes in as a `/Stamp` — see
    /// [`crate::sign::place_text`] for why not the annotation named for it.
    Line(String),
    /// A picture of a signature, from this file. Goes in as a `/Stamp`; see
    /// [`crate::sign::place_picture`].
    Picture(String),
}

/// Drawing on the pages, while the pen or the highlighter is out. See
/// [`Viewer::begin_drawing`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drawing {
    /// The pen or the highlighter, for the next stroke.
    pub nib: crate::markup::Nib,
    /// The colour of the next stroke, as written in the highlight palette.
    pub colour: String,
    /// Each stroke drawn, with its page (one-based), its points in the
    /// page's own points from the top left, and its colour and nib. Nothing
    /// is written until the drawing is finished.
    pub strokes: Vec<(usize, Vec<[f64; 2]>, String, crate::markup::Nib)>,
    /// Whether the pointer is down and the last stroke is still being drawn.
    pub running: bool,
    /// Whether this is redaction rather than drawing: each stroke is then a
    /// box to black out, from its first point to its last, and the boxes go
    /// into a redacted copy rather than the document. See
    /// [`Viewer::begin_redacting`].
    pub redact: bool,
    /// Whether writing these strokes into the document was refused. The
    /// reader has been told, so closing the window lets them go rather than
    /// trying again, until another stroke is drawn.
    pub refused: bool,
}

/// How a write went, the file as that write left it, and the document read
/// again after it.
type Landed = (
    Result<(), String>,
    Option<crate::render::Stamp>,
    Result<Arc<dyn PageSource>, crate::render::Refusal>,
    Option<MarkupRead>,
    Paged,
);

/// What a write does to the document's pages, said before it is made.
pub(crate) enum Paging {
    /// Nothing: a highlight, a comment, a signature. The pages are where they
    /// were.
    Same,
    /// A page edit, which says where every page goes.
    Edit(crate::arrange::Edit),
    /// A page edit undone or redone, which puts the whole file back. The
    /// pages go as this says, and the bookmarks and the journal were put
    /// back with the step.
    Back(crate::arrange::Moved),
    /// Something that cannot be followed page by page: a reload is somebody
    /// else's document.
    Unknown,
}

/// What a write did to the document's pages, once it has landed: what
/// [`Viewer::adopt`] follows. A write that failed moved nothing.
pub(crate) enum Paged {
    Same,
    Moved(crate::arrange::Moved),
    Back(crate::arrange::Moved),
    Unknown,
}

impl Paged {
    /// Where the pages went, if that is known.
    fn moved(&self) -> Option<&crate::arrange::Moved> {
        match self {
            Paged::Moved(moved) | Paged::Back(moved) => Some(moved),
            Paged::Same | Paged::Unknown => None,
        }
    }
}

/// What the document is put down for, and so what is done once it may be.
/// See [`Viewer::may_put_down`].
#[derive(Clone)]
pub(super) enum Going {
    /// The window goes, or the app: the [`Ask`] that says which.
    Leave(Ask),
    /// "Close file", which leaves the window on the start screen.
    CloseFile,
    /// Another document to be opened in its place, with its password.
    Open(String, Option<String>),
    /// …which has been read, and now takes its place.
    Opened,
}

impl Going {
    fn go(self, viewer: &mut Viewer) {
        match self {
            Going::Leave(ask) => viewer.frame.ask(ask),
            Going::CloseFile => viewer.close_document(),
            Going::Open(path, password) => viewer.open_here_with(&path, password.as_deref()),
            Going::Opened => viewer.opened(),
        }
    }
}

/// A document opened on its thread for [`Viewer::open_here`]: which file,
/// whether a password was given for it, and how the open went.
pub struct Opened {
    path: String,
    with_password: bool,
    opened: Result<Arc<dyn PageSource>, crate::render::Refusal>,
}

/// A document's markup and whether it can take more, read where waiting is
/// cheap. It is every page's annotations, the words under each mark, and a
/// probe file written beside the document — on the thread that draws, that
/// would be a stall after every highlight and every recompile.
struct MarkupRead {
    marks: Vec<crate::markup::Mark>,
    /// The files attached to pages, found on the same walk.
    files: Vec<crate::render::Attached>,
    quotes: Vec<String>,
    standing: crate::markup::Standing,
    /// How each page with a comment on it is set in columns, where it is.
    /// See [`crate::markup::columns`].
    columns: HashMap<usize, crate::markup::Columns>,
}

impl MarkupRead {
    /// [`Self::of`], or nothing that can be written into, if reading the
    /// document panicked. Until a read lands, the window refuses every
    /// change as busy, so a read that panicked still lands.
    fn caught(document: &dyn PageSource, pages: Option<&[usize]>) -> MarkupRead {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| Self::of(document, pages)))
            .unwrap_or_else(|_| MarkupRead {
                marks: Vec::new(),
                files: Vec::new(),
                quotes: Vec::new(),
                standing: crate::markup::Standing {
                    refused: "The marks in this document could not be read.".into(),
                    ..Default::default()
                },
                columns: HashMap::new(),
            })
    }

    /// Over `pages` alone where they are known — the pages a write of this
    /// reader's own can have left a mark on — and the whole document else.
    fn of(document: &dyn PageSource, pages: Option<&[usize]>) -> MarkupRead {
        let (marks, files) = document.walk(pages);
        let quotes = marks
            .iter()
            .map(|mark| {
                let text = document.text_of(mark.page.saturating_sub(1));
                crate::markup::quote_of(&text, mark).unwrap_or_default()
            })
            .collect();
        let path = document.path();
        let standing = if path.is_empty() {
            crate::markup::Standing::default()
        } else {
            crate::markup::standing(
                path,
                document.encrypted(),
                document.sealed(),
                document.certified(),
            )
        };
        let commented: std::collections::BTreeSet<usize> = marks
            .iter()
            .filter(|mark| !mark.note.is_empty())
            .map(|mark| mark.page)
            .collect();
        let columns = commented
            .into_iter()
            .filter_map(|page| {
                crate::markup::columns(&document.text_of(page.saturating_sub(1)))
                    .map(|set| (page, set))
            })
            .collect();
        MarkupRead {
            marks,
            files,
            quotes,
            standing,
            columns,
        }
    }
}
/// The page and line a reference leads to, if it leads anywhere, or why
/// it was not looked for to the end. See [`Viewer::follow_reference`].
type Leads = Result<Option<(usize, Rect)>, String>;

/// Where references led, by the page each is on and where it begins. See
/// `Viewer::references_led`.
type ReferencesLed = HashMap<(usize, usize), Option<(usize, Rect)>>;
/// …where it lands, with the reference, the page it was on, and the
/// document it was read in.
/// The source file and line that made a place on a page, or why there is
/// none, once the thread has read the SyncTeX file.
type SourceLanding = Landing<Result<(std::path::PathBuf, u32), String>>;

type LeadsReading = (Landing<Leads>, crate::refs::Reference, usize, u64);

/// The signatures on a document's pages and the seals it carries.
type SignedRead = (Vec<crate::sign::Placed>, Vec<crate::sign::Seal>);
/// …and of which document, held weakly: a draft since replaced is not kept
/// alive by its lists.
type SignedOf = (std::sync::Weak<dyn PageSource>, SignedRead);

/// The second half of whatever asked for a write. See [`Viewer::write_step`].
type Done = Box<dyn FnOnce(&mut Viewer, Result<(), String>)>;

/// Where an answer from the disk lands, and what takes it up. See
/// [`Viewer::on_disk`].
type Shelving = (
    Landing<Box<dyn std::any::Any + Send>>,
    Box<dyn FnOnce(&mut Viewer, Box<dyn std::any::Any + Send>)>,
);

/// Where a thread's answer waits for the window, which takes it up when the
/// news the thread sends arrives. A slot the window has let go of or
/// replaced is never taken up: its answer is about something put down.
pub(super) struct Landing<T>(Arc<Mutex<Option<T>>>);

impl<T> Clone for Landing<T> {
    fn clone(&self) -> Self {
        Landing(Arc::clone(&self.0))
    }
}

/// The same slot, and not the same answer.
impl<T> PartialEq for Landing<T> {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl<T> std::fmt::Debug for Landing<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Landing")
    }
}

impl<T> Landing<T> {
    pub(super) fn new() -> Self {
        Landing(Arc::new(Mutex::new(None)))
    }

    /// Put the answer down, and tell the window it is there.
    pub(super) fn land(&self, answer: T, post: &crate::emit::Post, event: Event) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(answer);
        post.send(crate::emit::News {
            event,
            target: None,
        });
    }

    /// The answer, once it has landed.
    pub(super) fn take(&self) -> Option<T> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).take()
    }

    /// An answer taken and not wanted yet, put back to be taken again.
    pub(super) fn put_back(&self, answer: T) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(answer);
    }

    /// Whether the window has let go of the slot, so the answer is not
    /// wanted any more.
    pub(super) fn abandoned(&self) -> bool {
        Arc::strong_count(&self.0) == 1
    }
}

pub struct Viewer {
    pub document: Arc<dyn PageSource>,
    pub layout: Layout,
    pub scroll_top: f64,
    /// Where the window sits across the document, as the fraction of the
    /// content its middle is over. `None` until the reader moves it, which
    /// shows the middle of a page, and the beginning of lines in Reflow.
    ///
    /// **A fraction rather than an offset, and that is what keeps the page
    /// centred.** The pages are placed absolutely, so centring is arithmetic,
    /// and an offset would have to be recomputed at every one of the dozen
    /// places that relay the document out. [`Viewer::scroll_left`] resolves a fraction against
    /// whatever the content is now, which is the answer for a zoom step and
    /// for a window made narrower alike.
    across: Option<f64>,
    /// Where the pointer last was over the window, in client pixels — what a
    /// pinch zooms around, since the gesture itself arrives with no position.
    /// A `Cell` so the move that records it is not a render.
    pub pointer: std::cell::Cell<Option<(f64, f64)>>,
    /// The settings table and the themes, which is everything this reader
    /// remembers between runs. It is not a signal and does not need to be:
    /// every change to it goes through a method here, and this whole struct
    /// is behind one.
    pub store: Store,
    chosen: Chosen,
    /// One line at the bottom of the window.
    pub notice: String,
    /// A notice that offers to open a file, and the file: the button shows
    /// while that notice is the one up. See [`Viewer::notice_offers`].
    notice_opens: Option<(String, String)>,
    /// Whether such a notice has been up as long as any other, and now waits
    /// for the reader to do something. See [`Viewer::notice_over`].
    offer_aged: bool,
    /// What the long job under way says on the notice line until it is done,
    /// or nothing. See [`Viewer::say_progress`].
    progress: String,
    /// A document is being dragged over this window, and whether it is one this
    /// reader would open, as winit reports it rather than the DOM. `None` is
    /// nothing over the window, which is almost always.
    pub dragging: Option<bool>,
    /// Every key the reader can press, and what it asks for. Built once from
    /// the defaults with `keys.toml` over the top; see [`crate::keymap`].
    pub keymap: Keymap,
    /// The first half of a sequence, waiting to find out what follows it —
    /// `g`, on its way to `g g`. Empty almost always.
    pending: String,
    /// When `pending` was pressed.
    pending_at: std::time::Instant,
    /// Bumped whenever every page has to be drawn again. It is not in the
    /// texture's key — the widget compares sizes and themes itself — but the
    /// components have to be told that something they cannot see has moved.
    pub generation: u64,
    /// The panel on the left, and what it is showing. All three are settings,
    /// so a reader who reads with the contents open gets them back.
    pub sidebar_open: bool,
    /// **Whether the panel on screen is one the search borrowed.** The count
    /// in the find bar is the way through to the list, and a panel that came
    /// up on its own goes away on its own, so one Escape takes the bar down and the panel with
    /// it — but only when the panel was shut to begin with.
    results_borrowed: bool,
    /// Where the reader was before a comparison brought up the Differences
    /// tab: the tab, and whether the panel was shut, so that it is shut again
    /// once the comparison is put away. A panel the reader takes hold of
    /// meanwhile stays open, as with `results_borrowed`.
    before_changes: Option<(Tab, bool)>,
    /// The one removal waiting for its second press, if any.
    pub arming: Option<Arming>,
    /// The two-page arrangement the spread key goes back to.
    pub last_pair: Spread,
    /// The fit a spread fitted to the width gave way to, which one page
    /// across brings back. See [`Viewer::fit_the_pair`].
    fit_before_pair: Option<Fit>,
    /// Whether the last press put a menu away, which is all it did.
    pub pressed_to_dismiss: bool,
    /// Whether the press under way did something of its own on the page,
    /// such as placing a signature, so that its release is not a click on
    /// what is under it. See [`Viewer::let_go`].
    press_used: bool,
    /// The panel's tab before a search took it over. See [`Viewer::show_results_tab`].
    tab_before_results: Option<Tab>,
    /// The page pill: whether it is up, and which flash put it there.
    ///
    /// A token rather than a timer, as the notice line is: the thread that
    /// takes the pill down carries the number it was started for, so a scroll
    /// while it is up keeps it up rather than letting it vanish on the first
    /// one's clock.
    /// When a page was last turned at the foot of one, so that the rest of
    /// the flick that turned it does not turn another. See [`TURN_GAP`].
    turned_at: Option<std::time::Instant>,
    pill_up: bool,
    /// A `Cell`, as `bar_token` is: starting the clock again on a pill or bar
    /// already up changes nothing on screen, so it takes no write — on every
    /// scroll frame that write would be a second render.
    pill_token: Cell<u64>,
    /// Which arming of the notice's four seconds is the live one: an earlier
    /// timer finding the same words on the line is not theirs to clear.
    notice_token: Cell<u64>,
    /// Where the last relayout — a zoom, a resize — left the scroll. The
    /// document moved there without the reader scrolling, so the pill, which
    /// answers a scroll, stays down. See [`Viewer::relaid`].
    relaid_at: f64,
    /// Where the reader is to land once the document is read again, after a
    /// page edit whose document did not reopen moved the page they were on,
    /// with the page in view when it was owed. A reader who has gone to
    /// another page since is not taken back there.
    place_owed: Option<(crate::layout::Anchor, usize)>,
    /// The scrollbar, which is the same thing again: up while the document is
    /// moving and for [`BAR_LASTS`] after it stops.
    ///
    /// **It is not drawn at all while it is away**, rather than drawn
    /// transparent: the track is twelve live pixels hard against the edge of
    /// the window, and an invisible control that jumps the document when it
    /// is pressed is worse than no control.
    bar_up: bool,
    bar_token: Cell<u64>,
    /// Scrolls asked for. See [`Viewer::scroll_gesture`].
    scrolls: u64,
    /// Whether the handle that gives the toolbar back is down. See
    /// [`Viewer::reach_for_toolbar`].
    peek: bool,
    /// The toolbar is on screen for as long as the page field is in use, though
    /// the setting still says it is hidden. See [`Viewer::open_page_field`].
    borrowed_toolbar: bool,
    /// Whether this search has already put its results on screen. Once per
    /// search, like [`Viewer::revealed`] beside it and for the same reason:
    /// a scan is many slices and the reader must be able to close what one of
    /// them opened. See [`Viewer::show_the_matches`].
    offered_results: bool,
    pub sidebar_width: f64,
    /// The pointer's `client_x` and the panel's width when the edge was
    /// picked up — everything `drag_sidebar` needs and nothing it has to ask
    /// the DOM for. `None` outside a drag, which is most of the time and is
    /// what root's `onmousemove` checks before touching the signal at all.
    resize_from: Option<(f64, f64)>,
    /// The pointer's `client_y` and the offset the document was at when the
    /// scrollbar's thumb was picked up. `None` outside a drag, exactly as
    /// `resize_from` is, and checked in the same place for the same reason.
    bar_from: Option<(f64, f64)>,
    /// **The stationary scroll**, which the middle button starts: where it
    /// went down in the window, and where the pointer has got to since. The
    /// distance between the two is the speed — see [`still_speed`].
    ///
    /// `None` is the gesture not running, which is almost always, and is what
    /// every press, key and wheel checks before ending it.
    still_from: Option<(f64, f64)>,
    still_at: (f64, f64),
    /// Which run of it the clock is stepping, so that a gesture started and
    /// stopped twice in a second does not end up with two tickers driving one
    /// document. Zero before the first.
    still_token: u64,
    /// The page is scrolling by itself, at the speed Settings gives, on the
    /// stationary scroll's clock. Every key and wheel that ends the
    /// stationary scroll ends this too, and so does any press, a middle
    /// one included, and the window losing the keyboard. See
    /// [`Viewer::scroll_by_itself`].
    glide: bool,
    /// Whether the press under way stopped the stationary scroll or the
    /// page scrolling by itself. The root stops both on the pointer's
    /// press, before any `mousedown`, so the press handlers read this to
    /// know the press is spent.
    glide_stopped: bool,
    pub tab: Tab,
    /// Which toolbar menu is down, if any. `None` almost always.
    ///
    /// **One at a time, and the state is the reader's rather than the
    /// button's**: opening a second menu has to
    /// close the first, and nothing inside one menu can know about another.
    /// Escape closes it, and so does a press anywhere the menu is not.
    pub menu: Option<Menu>,
    /// What [`Menu::Context`] is about, while it is down.
    pub context: Option<Context>,
    /// The right-click menu over words selected in a window: where it was
    /// asked for, in the window, and the words. See [`window_menu`].
    pub copy_menu: Option<((f64, f64), String)>,
    /// Where [`Menu::Title`] was asked for, in the window.
    pub title_menu_at: (f64, f64),
    /// Where [`Menu::Pages`] was asked for, in the window, the pages it is
    /// about, and the page that was clicked.
    pub pages_menu: Option<((f64, f64), usize)>,
    /// The recently read documents the Open menu lists, read when it opens.
    /// The toolbar's memo runs on every scroll frame, and reading them there
    /// would ask the disk about `library.toml` each time.
    pub open_recents: Vec<crate::store::Recent>,
    /// What is typed in that menu's "Number pages from here…" field, while
    /// it is open: the label the first page is to have.
    pub numbering: Option<String>,
    /// Where "Sign here…" asked for the signature to go, in the page's own
    /// points, while the Sign window is up, and the text edition it was
    /// asked in. See [`Viewer::sign_with`].
    sign_here: Option<(usize, (f64, f64), u64)>,
    /// Which page of Settings is up, if any. See [`Pane`].
    pub pane: Option<Pane>,
    /// How many times ⌘F has been pressed over Settings. Each press remounts
    /// the window's search field, and a mounted field takes the focus.
    pub settings_search_asked: u32,
    /// Whether Settings is to open at the list of fonts. The list takes this
    /// back once it is there. See [`Viewer::choose_font`].
    pub choosing_font: bool,
    /// And which page it was on when it was last put away, so that reopening
    /// it comes back to where the reader was.
    pane_last: Pane,
    /// Where the thumbnail column has been scrolled to. Ours for the reason
    /// the document's own scroll offset is ours — see the module comment.
    pub thumb_scroll: f64,
    /// Where every thumbnail sits, for the panel at its current width.
    pub column: Column,
    /// The document's own table of contents, read once when it was opened.
    pub headings: Rc<Vec<Heading>>,
    /// The heading last clicked in Contents, which wins a tie with another
    /// at the same height — see [`crate::sidebar::heading_for`].
    pub picked_heading: Option<usize>,
    /// A spot jumped to on a page whose space was not yet known: the page,
    /// one-based, and the spot, landed on once the page has been read. See
    /// [`Viewer::land_on`].
    landing: Option<(usize, Pin)>,
    /// What the document calls its own pages, or empty when it calls them 1
    /// to n — see [`crate::render::PageSource::labels`]. Read once at open,
    /// like the outline, and for the same reason: it decides what the toolbar
    /// *says*, and a number that arrives late is a number that was wrong.
    labels: Vec<String>,
    /// The links on each page that has been asked about, kept.
    ///
    /// **Behind a `RefCell` because it is filled while the reader is being
    /// *read***: a page's links are wanted by the render that mounts it, and a
    /// render holds a `read()` of this struct. Filling it from outside would
    /// mean every method that changes which pages are mounted remembering to,
    /// and forgetting one is a page whose cross-references quietly do nothing.
    ///
    /// At most [`ANNOTATED_KEPT`] pages are kept, with their notes and
    /// fields: a note's words have no limit on their length.
    links: RefCell<HashMap<usize, Rc<Vec<Link>>>>,
    /// And the notes on it, kept the same way and for the same reason: a
    /// document that carries none — which is most of them — asks pdfium once
    /// per page and gets an empty list it can hold on to.
    notes: RefCell<HashMap<usize, Rc<Vec<crate::render::Note>>>>,
    /// Each page's form fields, read with its notes.
    fields: RefCell<HashMap<usize, Rc<Vec<crate::render::Field>>>>,
    /// Each page's pictures and their areas, read with its notes, for a
    /// right-click on one. See [`Viewer::figure_at`].
    pictures: RefCell<HashMap<usize, Rc<Pictures>>>,
    /// Links and notes being read off the thread that draws. See
    /// [`Viewer::links_on`].
    annotations: Arc<Mutex<Annotations>>,
    /// The note the reader has opened, if any. See the note window in
    /// [`Reader`].
    pub note_open: Option<(usize, crate::render::Note)>,
    /// The sticky note being written, if one is. See [`Pinning`].
    pub pinning: Option<Pinning>,
    /// Whether the window that edits the six highlight colours is up. See
    /// [`crate::prefs::MarkupColours`].
    pub colours_open: bool,
    /// The palette that window is editing, as edited so far, and as it was
    /// when the editing began: [`Viewer::editing`]'s pair, for a palette.
    /// The swatches under a selection offer the draft, so a colour changed is
    /// seen at once; the file is written by Save, or by the window closing.
    pub palette_draft: Option<crate::palettes::HighlightPalette>,
    palette_from: Option<crate::palettes::HighlightPalette>,
    /// The colour last chosen in that window while it was opened from a
    /// highlight's menu, which the highlight takes when the window goes: a
    /// picker writes on every move of a drag, and a highlight's is a rewrite
    /// of the file.
    recolour_to: Option<String>,
    /// The document waiting on a password, if one is. See [`Locked`].
    pub locked: Option<Locked>,
    /// Whether the Information window is up: what the document says about
    /// itself, which nothing else in this reader shows.
    pub details_open: bool,
    /// The title, author and subject as they are typed in that window,
    /// written into the document by its Save.
    pub details_draft: crate::objects::Details,
    /// The theme being written, if one is. A draft is installed as the live
    /// theme while it is being made, which is how the app around you becomes
    /// the preview.
    pub editing: Option<crate::theme::Theme>,
    /// The draft as it stood when editing began, so the editor can tell
    /// whether anything is unsaved.
    pub editing_from: Option<crate::theme::Theme>,
    /// The draft as it stood when closing the window could not save it.
    /// Closing again while the draft is still this puts it down unsaved.
    pub refused_on_close: Option<crate::theme::Theme>,
    /// The Sign window, when it is up. See [`Signing`], and [`crate::sign`]
    /// for what the word does and does not mean here.
    pub signing: Option<Signing>,
    /// The window asking for a copy's password, while it is up. See
    /// [`Viewer::begin_protecting`].
    pub protecting: Option<Protecting>,
    /// A signature chosen and waiting for somewhere to go. See [`Placing`].
    pub placing: Option<Placing>,
    /// The text of the pages the pointer has touched, and where every
    /// character of it is.
    ///
    /// Behind a `RefCell` for the reason the links are, and **bounded where
    /// the links are not**: a page of text is a `char` and a `Rect` per
    /// character, about thirty-six bytes each, so a four-hundred-page book read
    /// end to end would be 40MB — a quarter of what this reader costs, held for
    /// a feature nobody may have used. [`TEXT_CACHE`] pages, oldest out first.
    ///
    /// The search keeps its own copy while the find bar is up and gives it back
    /// with [`Search::forget`]; the two do not share one, because a selection
    /// outlives the find bar and would otherwise stop being copyable for no
    /// reason the reader could see.
    texts: RefCell<Vec<(usize, Rc<PageText>)>>,
    /// Whether a screen reader has asked what is in the window. Until one
    /// has, the pages do not say their words. See [`Viewer::words_on`].
    read_out: bool,
    /// The words of the mounted pages, for a screen reader.
    words: RefCell<HashMap<usize, words::PageWords>>,
    /// The lines of the last few pages' texts, each with the band the
    /// reading line puts under it, in the page's own space. See
    /// `Viewer::bands_of`.
    reading_bands: RefCell<Vec<reading::ReadingBands>>,
    /// What the reader has swept over, or nothing.
    ///
    /// One selection for the document rather than one per page: a sweep that
    /// runs off the bottom of a page carries on down the next one, which is
    /// what continuous scrolling is for. See [`crate::select`].
    selection: Option<Selection>,
    /// Every highlight in the document, read out of the file at open and
    /// again after every reload. See [`crate::markup`].
    ///
    /// **The file is the record and this is a reading of it**, so there is
    /// nothing to keep in step: a mark is written, the document is reopened
    /// through the path a recompile already uses, and this is filled from what
    /// came back.
    pub markup: Vec<crate::markup::Mark>,
    /// The words under each of `markup`, in order, read with them.
    quotes: Vec<String>,
    /// Which pages are set in columns. See [`MarkupRead::columns`].
    columns: HashMap<usize, crate::markup::Columns>,
    /// Where a mark can go on this document, asked once when it opened.
    standing: crate::markup::Standing,
    /// Whether the reader has been told about the standing yet. Once per
    /// document: a sentence repeated on every gesture is
    /// a sentence nobody reads.
    said_standing: bool,
    /// The page organiser, while it is open. See [`crate::organiser`].
    pub organiser: Option<crate::organiser::Organiser>,
    /// How many clocks have been started that scroll the organiser under a
    /// drag held at its edge. See [`Viewer::roll_sheets`].
    sheet_rolls: u64,
    /// The colour popover: which page it is over and where on that page, in
    /// the same space as a mark's own quads.
    ///
    /// `None` almost always. It opens where the selection ends rather than off
    /// a toolbar button, because nothing in the toolbar is what it is about.
    pub markup_at: Option<(usize, Rect)>,
    /// Whether the popover shows its row of styles (Highlight, Underline,
    /// Strike out) under the colours. It closes with the popover.
    pub markup_styles: bool,
    /// The question up, waiting for its yes. See [`Asking`].
    pub asking: Option<Asking>,
    /// The mark the pointer was last clicked on, and what to say about it:
    /// which page, where its menu opens, what colour it is and how to take it
    /// out.
    ///
    /// Where it opens is in the layout's coordinates, so it scrolls with the
    /// page: the pointer's `left`, and the line the menu is about (`top`,
    /// `height`) for it to open under — or over, where there is no room. A
    /// comment's menu has no line and opens at the pointer.
    ///
    /// A mark is a thing on a page, so the way to take it off is on the page —
    /// a × on a row in a panel behind a tab is reachable and is not findable.
    pub mark_open: Option<(usize, Rect, MarkKey, String)>,
    /// Whether that menu was asked for over the mark's comment, which offers
    /// what can be done to the comment rather than to the passage.
    pub comment_menu: bool,
    /// The comment being written in whichever of the two popovers is up —
    /// on the selection, or on the mark clicked — as typed so far.
    pub commenting: Option<String>,
    /// The words of a comment whose write was refused for good and put back
    /// into its field. They do not keep the window from closing, since they
    /// would be refused again. Words refused only for now, because the
    /// document was changing on disk, are written again when the window
    /// closes, as a form field's are.
    refused_comment: Option<String>,
    /// The reader quit while a change was being written: what the window
    /// answers once it is. See [`Viewer::may_put_down`].
    quits_after: Option<Ask>,
    /// The form's text field being typed in. See [`Viewer::press_field`].
    pub filling: Option<forms::Filling>,
    /// Whether the comment was confirmed while another write was under way.
    /// It is saved when that write lands.
    comment_owed: bool,
    /// Boxes and buttons of the form clicked while another write of the
    /// reader's own, or a thread reading the document, was under way, as
    /// (page, spot). They are clicked when it lands. See [`Viewer::landed`].
    clicks_owed: Vec<(usize, crate::render::Spot)>,
    /// The field whose words or click are being written, as (page, spot).
    filled: Option<(usize, crate::render::Spot)>,
    /// Text fields closed while another write or a thread reading the
    /// document was under way. Their words are written when it lands.
    fields_owed: Vec<forms::Filling>,
    /// Text fields a signature locks, as (page, spot), found when their
    /// words were refused. They are not opened for typing again.
    fields_locked: Vec<(usize, crate::render::Spot)>,
    /// The colour this window last highlighted in, which a comment on a new
    /// selection takes. `None` until the first highlight.
    last_colour: Option<String>,
    /// Which colour field of the theme editor has its picker down, named by
    /// the theme key it writes — `None` when none of them has.
    ///
    /// Here rather than in the component, and for [`Viewer::markup_at`]'s
    /// reason: a popover has to close on Escape, and Escape reaches the root's
    /// handler whenever the pointer has left the focus anywhere that is not a
    /// field — which is what pressing the swatch to open the picker does. Six
    /// fields, so it is *which* rather than whether.
    pub picking: Option<&'static str>,
    /// Where the last press landed, in the page's own space, so that letting
    /// go without having swept anywhere can ask what is under it.
    pressed_on: Option<(usize, f64, f64)>,
    /// Where the content's top left is, in the coordinates a mouse event
    /// arrives in, worked out from the press that began the sweep.
    ///
    /// **Not asked of the DOM, because it cannot be asked from here** — a
    /// `MountedData` call borrows the document and every place a component can
    /// call one from is already inside a borrow of it. The press arrives with
    /// both its client coordinates and its coordinates within the page it
    /// landed on, and the layout knows where that page is: subtract. Worked
    /// out once per sweep, with the scroll offset added back on every move, so
    /// scrolling mid-sweep extends the selection through the text that goes
    /// past rather than through the pixels the pointer is over.
    ///
    /// `None` outside a sweep, which root's `onmousemove` checks before
    /// touching the signal at all.
    sweep_from: Option<(f64, f64)>,
    /// An area being boxed, or boxed and waiting for a colour: its page, and
    /// the box in the page's own points. See [`Viewer::begin_area`].
    pub area: Option<(usize, Rect)>,
    /// Where on the page the box began, while the pointer is still down.
    area_from: Option<(f64, f64)>,
    /// The pen or the highlighter, while it is out. See
    /// [`Viewer::begin_drawing`].
    pub drawing: Option<Drawing>,
    /// The nib the last drawing was made with, for the next one.
    last_nib: crate::markup::Nib,
    /// A finished drawing on its way into the file, the token of the timer
    /// that takes it off each page once pdfium has drawn the page with it,
    /// and when it goes from every page. See [`Viewer::ink_drawn`].
    inked: Vec<crate::markup::Drawn>,
    inked_until: u64,
    inked_by: std::time::Instant,
    /// Where the pointer is while sweeping, and the token of the clock that
    /// scrolls the document while it is held past the top or bottom edge.
    sweep_at: (f64, f64),
    sweep_roll: Option<u64>,
    sweep_rolls: u64,
    /// When and where the pointer last went down on a page, and how many times
    /// in a row it has there, which is the whole of what tells a second click
    /// from a first one and a third from a second. See
    /// [`Viewer::begin_sweep`].
    pressed: Option<(std::time::Instant, f64, f64, u8)>,
    /// What the sweep under way takes hold of, and the unit it began on, so
    /// that dragging on from a double click extends by words from that word
    /// rather than by characters from wherever the pointer twitched to.
    sweep_seed: (Unit, Spot, Spot),
    /// The highlight being written, by page, in the page's own points and
    /// the colour it was chosen in — painted until the write lands. See
    /// [`crate::page::Ramped::marking`], which says what the two colours are.
    marking: Vec<(usize, Vec<Rect>, crate::page::Ground, crate::page::Ground)>,
    /// Whether the pointer has gone further than a twitch from the press.
    /// See [`Viewer::sweep_to`].
    sweep_left: bool,
    /// The scale a zoom gesture began at, while one is under way.
    ///
    /// A pinch is a stream rather than a step, and this is what makes the
    /// stream one gesture: every page keeps the texture it was drawn at when
    /// the fingers went down and is stretched to whatever the layout says this
    /// frame. Dividing by it gets back to that size, which is what keeps the
    /// component key still. See [`crate::page::Chosen::holding`].
    zoom_from: Option<f64>,
    /// Whether a pinch is under way, which is what keeps the settle timer
    /// from ending it. See [`Viewer::end_pinch`].
    pinching: bool,
    /// Which gesture the settle timer is for; see [`Viewer::settle_zoom`].
    zoom_token: u64,
    /// Where the reader has jumped from, and where they came back from.
    ///
    /// Moving *through* a document leaves no trace — scrolling, turning a
    /// page, stepping through matches. Jumping *across* it does: a
    /// cross-reference, a chapter, a typed page number. Those three are what
    /// go through [`Viewer::jump_to`].
    past: Vec<Been>,
    future: Vec<Been>,
    /// Whether the resting pointer is hidden. While it is, the root wears
    /// `data-pointer="away"`, whose `cursor: none` Blitz hands to the window
    /// as an invisible cursor. Hiding it in the window directly is undone
    /// whenever Blitz sets a cursor of its own, which it does when what is
    /// under a still pointer changes: a page's text arriving, or a scroll.
    pointer_away: bool,
    /// Whether the way back is on screen as a chip: raised by following a
    /// link, put down by its ×. See [`Viewer::back_offer`].
    back_offered: bool,
    /// How many times a link has raised the chip. Each raising arms a timer
    /// that puts the chip away only if no later link has raised it again.
    back_offers: u64,
    /// Whether the pointer is over the chip. While it is, the timer leaves
    /// the chip up, and moving the pointer off starts the time again.
    back_held: bool,
    /// The link the pointer rests on, if it leads into the document. See
    /// [`Viewer::rest_on_link`].
    glance: Option<Glance>,
    /// The line the reading line is under: its page, and the character it
    /// begins at. `None` puts it under the first line in the window. See
    /// [`Viewer::step_reading_line`].
    reading: Option<(usize, usize)>,
    /// The document as text. See [`Viewer::show_as_text`].
    text: text::TextView,
    /// The other version the document is being compared with, and what
    /// changed. See [`Viewer::compare_with`].
    pub comparing: Option<Comparing>,
    /// The report window, while it is up. See [`Viewer::save_report`].
    pub report_options: Option<compare::ReportOptions>,
    /// How many times the pointer has come to rest on a link. Each rest arms
    /// a timer that shows the card only if no later rest has begun.
    glance_rests: u64,
    /// How many times the window has been hidden, and whether it is hidden
    /// now. See [`Viewer::hide`].
    hidden: (u64, bool),
    /// Whether the window has given its pages back, which a window does
    /// that has been hidden for [`crate::emit::HIDDEN_FOR`].
    pub put_away: bool,
    /// How many times the pointer has left a link or its card.
    glance_leaves: u64,
    /// Whether the reader is typing a page number into the field in the
    /// toolbar, and what they have typed.
    ///
    /// The field shows the current page's label when nobody is typing in it,
    /// and what has been typed when somebody is.
    ///
    /// **It arrives holding the page it is on, all of it selected**, so the
    /// first thing typed replaces the lot. The editor is asked for that
    /// through `data-caret="all"` (see [`place_carets`]).
    /// An empty field would lose the reader the one thing it was showing them.
    pub typing_page: bool,
    pub page_typed: String,
    /// Whether what is in the field is the page it opened on rather than
    /// anything the reader has typed: Enter on it is "never mind".
    pub page_fresh: bool,
    /// The index, the matches, and where the reader is in them. See
    /// [`crate::search`]: it knows nothing about this struct, which is what
    /// lets the whole of it be tested with no document and no window.
    pub search: Search,
    /// Whether the find bar is up. The index is put down when it goes — see
    /// [`Search::forget`] — so this is a memory decision as well as a
    /// visible one.
    pub find_open: bool,
    /// The match the bar went down on, which outlives the index.
    find_left: Option<crate::search::Hit>,
    /// What is in the field, which is not the same as what has been searched
    /// for: the field is ahead of the scan by however long a keystroke takes
    /// to reach it.
    pub find_query: String,
    /// How many times the find bar has been asked for. Every ⌘F selects the
    /// whole query, as Firefox and Chrome do — so pressing it again is the
    /// way to type a new search over the old one — and a new number is what
    /// makes Dioxus write the attribute that asks for it. See [`place_carets`].
    pub find_asked: u32,
    /// Whether every match is painted or only the one the reader is on. The
    /// third search switch, and the one that changes nothing about what is
    /// found — which is why it lives here and not in [`crate::search`].
    pub highlight_all: bool,
    /// Which scan is running. A keystroke starts a new one and the task
    /// driving the old one stops at its next slice.
    scan: u64,
    /// Whether this search has already taken the reader to its first match.
    /// Once, and only for the first result to arrive — after that the reader
    /// is moved by asking, not by the scan catching up.
    revealed: bool,
    /// The match the reader was last taken to. See [`Viewer::step_match`].
    match_shown: Option<crate::search::Hit>,
    /// Whether the find bar, since it came up, has filed where the reader
    /// was in the history. See [`Viewer::reveal_match`].
    search_noted: bool,
    /// Whether the reader has asked for the margins to come off. Not the
    /// same question as whether any came off — see [`Viewer::trimmed`].
    trimming: bool,
    /// How wide the window is, which is not how wide the document is: the
    /// panel takes its share first. Kept because opening the panel has to
    /// relay out against the same window.
    window_width: f64,
    /// The comment the pointer is over, on its card or on its passage — the
    /// page and where the note sits on it, and whether it is the card. See
    /// [`Viewer::note_under`].
    pub hot_note: Option<((usize, Rect), bool)>,
    /// Where each card and its passage were drawn, in `.body`'s coordinates,
    /// written by the frame that drew them.
    note_spots: RefCell<Vec<NoteSpot>>,
    /// How tall the window is, which is not the same as how tall the document
    /// area is: the difference is the chrome, and the chrome comes and goes.
    /// See [`Viewer::chrome`] and [`Viewer::fit_window`].
    window_height: f64,
    /// Whether the toolbar is on screen. A setting, so a reader who reads
    /// without one gets none next time.
    pub toolbar: bool,
    /// Full screen, as this reader last asked for it. The window is the thing
    /// that is actually in it, and this is the asking — see [`Frame`]. It is
    /// deliberately not a setting: a reader who quit in full screen and
    /// launched into it again with no chrome would have nothing to press.
    pub full_screen: bool,
    /// Presenting: full screen with nothing else on it. Full screen plus the
    /// chrome away, held apart from both so that leaving one puts the other
    /// back the way it was.
    pub presenting: bool,
    /// Whether the launch window is still to be put back in the full screen
    /// it was put down in. See [`Viewer::window_full`].
    restoring_full: bool,
    /// Whether the window has reported full screen since presenting began.
    /// See [`Viewer::window_full`].
    presented_full: bool,
    /// Where the last run left the reader, waiting for a window to put it
    /// back in.
    ///
    /// **A held place rather than a scroll offset, because there is no
    /// viewport yet.** `Viewer::new` runs before anything is mounted, so the
    /// layout is 0×0 and every page in it zero high — a place turned into an
    /// offset there comes back as page one the moment the window says how big
    /// it is. [`Viewer::resize`] spends it on the first layout with room in it.
    ///
    /// It is also what stops the restore writing over itself:
    /// [`Viewer::remember_place`] says nothing while one is pending.
    place: Option<Anchor>,
    /// Which draft of the document this is: a recompile, a mark written in.
    /// What the markup rows are cached against. Not in the page's key —
    /// see [`Viewer::opened`] and [`crate::page::Chosen::show`].
    pub edition: u64,
    /// Which document this is, counting from the first. **In the page's key,
    /// and it is the only thing that could be.** A page keeps its texture
    /// while its key does not move — page, size, theme, view — and a
    /// different document changes none of those while changing every pixel.
    /// `generation` cannot do it: opening the sidebar bumps that, and that
    /// must not throw a texture away. Nor can `edition`: a new draft of the
    /// same document is drawn in place, over the old one, which is what keeps
    /// a highlight from blanking the page.
    pub opened: u64,
    /// The process's watch and this window's name in it, so that a write of
    /// this window's own is not reported back to it as news. See
    /// [`crate::watch::Watching::wrote`]. Absent in a reader with no watch.
    pub watching: Option<Arc<crate::watch::Watching>>,
    pub window: String,
    /// This window's mailbox, which is where a write on a thread of its own
    /// says it has landed. See [`Viewer::write_step`].
    pub post: crate::emit::Post,
    /// Who is showing what, so that a document open in another window is
    /// brought forward rather than opened here too. Absent in a reader with
    /// one window and no process around it.
    pub desk: Option<crate::windows::Desk>,
    /// The window's own door, for asking that other window forward.
    pub frame: Frame,
    /// Where a page edit asks for a file. See [`Choose`].
    pub choose: Choose,
    /// How the editor is started for SyncTeX. See [`Launch`].
    pub launch: Launch,
    /// What reads aloud. See [`Voice`].
    pub voice: Voice,
    /// The sentence being read aloud, if one is. See
    /// [`Viewer::read_aloud`].
    pub aloud: Option<Aloud>,
    /// The sentences of the page being read aloud, with its number and the
    /// text they were found in. See [`Viewer::sentences_on`].
    sentences: Option<aloud::Sentences>,
    /// Whether the window is one tab of several, and what it last said. The
    /// toolbar's "Close tab" reads the second, which is asked again when the
    /// window comes forward; closing a document asks the window itself.
    pub tabs: Tabs,
    pub tabbed: bool,
    /// The write in flight: where its result lands, and what to do with it.
    writing: Option<(Landing<Landed>, Done)>,
    /// The document being opened on its thread, and where it lands. See
    /// [`Viewer::opened`].
    pub(crate) opening: Option<Landing<Opened>>,
    /// What the next write keeps beside the document if it is refused. The
    /// thread that writes runs it, not the window, because the window may
    /// have closed by the time the refusal lands.
    unwritten: Option<Box<dyn FnOnce() + Send>>,
    /// Whether what is in flight is a reload rather than a write of ours,
    /// which is what [`Viewer::busy`] says.
    reloading: bool,
    /// The file changed while that write or reload was in flight, after its
    /// thread may already have read it: one more reload when it lands.
    reload_owed: bool,
    /// Where the markup of the document just opened lands, read on a thread
    /// of its own. See [`Viewer::read_markup`].
    markup_reading: Option<Landing<MarkupRead>>,
    /// The files attached to pages, found by the markup read.
    pub attached: Vec<crate::render::Attached>,
    /// Where the line a ⌘-clicked reference leads to lands, with the
    /// reference and the edition it was read in. See
    /// [`Viewer::follow_reference`].
    reference_reading: Option<LeadsReading>,
    /// Where the source line a ⇧⌘-click asked for lands, with the text
    /// edition it was asked in. See [`Viewer::source_at`].
    source_reading: Option<(SourceLanding, u64)>,
    /// A click to the source made while another was looked up: its page,
    /// its place in SyncTeX's points and the text edition it was made in,
    /// looked up once that one lands.
    source_owed: Option<(usize, (f64, f64), u64)>,
    /// The comparison to make once the other file has opened here. See
    /// [`Viewer::swap_comparison`].
    swapping: Option<compare::Swap>,
    /// Where the Sign window's lists of the document land, with which
    /// document they are of. See [`Viewer::read_signed`].
    signed_reading: Option<Landing<SignedOf>>,
    /// A theme or palette being written or deleted. See [`Viewer::on_disk`].
    shelving: Option<Shelving>,
    /// A file the reader asked for being made, kept apart from `shelving`
    /// so that a long one does not hold up a theme being saved. See
    /// [`Viewer::on_thread`].
    making: Option<Shelving>,
    /// Whether that thread reads the open document, so that a write, which
    /// lets go of the document, has to wait for it.
    making_reads: Reads,
    /// The editor's request that came while that thread was busy, so that
    /// it is taken up when the thread is done.
    forward_owed: Option<u64>,
    /// What the notice says once the document at this path has opened
    /// here, since opening a document clears the notice.
    said_once_open: Option<(String, String)>,
    /// The long job that the Document menu offers to stop, while it runs,
    /// and the flag that stops it.
    stoppable: Option<(Stoppable, Arc<std::sync::atomic::AtomicBool>)>,
    /// Counts the changes to the document's text: another document, a
    /// reload, or pages edited. A highlight or a form filled in leaves the
    /// text as it was.
    text_edition: u64,
    /// Where each reference rested on led, found or not, by its page and
    /// where it begins, and the text edition that was read in, so that
    /// resting on it again reads no page.
    references_led: (u64, ReferencesLed),
    /// Whether that is the theme draft or the palette draft being saved. A
    /// window that closes meanwhile does not save the draft a second time,
    /// because the job already on the scribe does all of it.
    saving_theme: bool,
    saving_palette: bool,
    /// The lists last read, and of which document: the Sign window opened
    /// again on the same draft shows them rather than reading every page
    /// again.
    signed_known: Option<SignedOf>,
    /// Goes up whenever the keymap is rebuilt, so what the toolbar draws
    /// from it is drawn again only then. See `Seldom` in `toolbar.rs`.
    keys_rev: u64,
    /// The file as a write of ours left it, when the reopen after it failed
    /// and the handle kept is still stamped with the draft before. Without
    /// it ⌘Z would take our own write for somebody else's, be refused, and
    /// forget the one copy that could put the file back.
    left: Option<crate::render::Stamp>,
    /// The writes of our own to take back, and the ones taken back. See
    /// [`Viewer::undo`].
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// Which measuring of the margins is the current one, so that a sample
    /// taken of the last document is not laid over this one. See
    /// [`Viewer::measure_crop`].
    crop_token: u64,
    /// Whether the reader asked for the trim just now and is owed a word
    /// about what was found.
    crop_asked: bool,
    /// The markup list as last built, with the edition and journal reading
    /// it was built for. See [`Viewer::markup_rows`].
    mark_rows: RefCell<Option<(u64, u64, Vec<MarkRow>)>>,
}

/// **A window that goes saves the drafts open in it**, as closing Settings or
/// the Highlight colours window does. ⌘W, ⌘Q and the window's close button
/// never reach those, and every quit closes each window first, so a draft
/// is saved here. The writes go to the scribe, which a quit waits for.
impl Drop for Viewer {
    fn drop(&mut self) {
        self.forget_forward();
        self.stop_reading_job();
        // A window that goes while it asks for a password will not take up
        // an editor's request for that document.
        if let Some(locked) = &self.locked {
            crate::synctex::forget_for(&locked.path);
        }
        let theme = (self.editing.take())
            .filter(|draft| !self.saving_theme && Some(draft) != self.editing_from.as_ref());
        if let Some(draft) = theme {
            let naming = self.theme_naming(&draft);
            let (themes, settings) = (
                self.store.themes_dir().to_path_buf(),
                self.store.dir().to_path_buf(),
            );
            crate::store::later(move || {
                let _ = save_theme_file(&themes, &settings, &draft, naming);
            });
        }
        let palette = (!self.saving_palette && self.palette_kept())
            .then(|| self.palette_to_save())
            .flatten();
        if let Some(draft) = palette {
            let (palettes, settings) = (
                self.store.palettes_dir().to_path_buf(),
                self.store.dir().to_path_buf(),
            );
            crate::store::later(move || {
                let _ = markup::save_palette_file(&palettes, &settings, &draft);
            });
        }
    }
}

/// Write a theme draft, and if the save renamed its file, move the settings
/// in `naming` to the new id. This runs on the scribe, for Save and for a
/// window that closes, so the settings follow the theme even when no window
/// is left to hear that the save landed.
fn save_theme_file(
    themes: &std::path::Path,
    settings: &std::path::Path,
    draft: &crate::theme::Theme,
    naming: Vec<String>,
) -> Result<crate::theme::Theme, String> {
    let saved = crate::theme::Theme::save(themes, draft)?;
    if saved.id != draft.id && !naming.is_empty() {
        let moving = (naming.into_iter())
            .map(|key| (key, serde_json::json!(saved.id)))
            .collect();
        crate::store::refused(
            settings,
            "settings",
            crate::settings::set_many(settings, moving),
        );
    }
    Ok(saved)
}

impl Viewer {
    pub fn new(document: Arc<dyn PageSource>, chosen: Chosen, store: Store) -> Self {
        let sizes = (0..document.pages())
            .map(|index| document.size_of(index))
            .collect();
        // The reader's file over the defaults, and its complaints in front of
        // the keymap's own: `keys.rs` reports the shapes TOML can describe and
        // this side cannot use, `keymap` reports the chords and the action
        // names — and to a reader looking at one line at the bottom of a
        // window they are all just things wrong with `keys.toml`.
        let file = store.keyboard();
        let mut keymap = Keymap::build(crate::keymap::this_machine(), &file.bindings);
        keymap.problems = file
            .problems
            .into_iter()
            .chain(keymap.problems.drain(..))
            .collect();
        chosen.show(document.clone());
        let mut viewer = Viewer {
            layout: Layout::new(sizes),
            scroll_top: 0.0,
            across: None,
            pointer: Default::default(),
            sidebar_open: false,
            results_borrowed: false,
            before_changes: None,
            arming: None,
            last_pair: Spread::Cover,
            fit_before_pair: None,
            pressed_to_dismiss: false,
            press_used: false,
            tab_before_results: None,
            offered_results: false,
            note_open: None,
            pinning: None,
            colours_open: false,
            palette_draft: None,
            palette_from: None,
            recolour_to: None,
            locked: None,
            details_open: false,
            details_draft: Default::default(),
            editing: None,
            editing_from: None,
            refused_on_close: None,
            signing: None,
            protecting: None,
            placing: None,
            turned_at: None,
            pill_up: false,
            pill_token: Cell::new(0),
            notice_token: Cell::new(0),
            relaid_at: f64::NAN,
            place_owed: None,
            bar_up: false,
            bar_token: Cell::new(0),
            scrolls: 0,
            peek: false,
            borrowed_toolbar: false,
            sidebar_width: 252.0,
            resize_from: None,
            bar_from: None,
            still_from: None,
            still_at: (0.0, 0.0),
            still_token: 0,
            glide: false,
            glide_stopped: false,
            tab: Tab::Contents,
            menu: None,
            context: None,
            copy_menu: None,
            title_menu_at: (0.0, 0.0),
            pages_menu: None,
            open_recents: Vec::new(),
            numbering: None,
            sign_here: None,
            pane: None,
            settings_search_asked: 0,
            choosing_font: false,
            pane_last: Pane::Reading,
            thumb_scroll: 0.0,
            column: Column::default(),
            headings: Rc::new(document.outline()),
            picked_heading: None,
            landing: None,
            labels: document.labels(),
            links: RefCell::new(HashMap::new()),
            notes: RefCell::new(HashMap::new()),
            fields: RefCell::new(HashMap::new()),
            pictures: RefCell::new(HashMap::new()),
            annotations: Default::default(),
            texts: RefCell::new(Vec::new()),
            read_out: false,
            words: RefCell::new(HashMap::new()),
            reading_bands: RefCell::new(Vec::new()),
            selection: None,
            markup: Vec::new(),
            quotes: Vec::new(),
            columns: HashMap::new(),
            standing: crate::markup::Standing::default(),
            said_standing: false,
            organiser: None,
            sheet_rolls: 0,
            markup_at: None,
            markup_styles: false,
            asking: None,
            mark_open: None,
            comment_menu: false,
            commenting: None,
            refused_comment: None,
            quits_after: None,
            filling: None,
            comment_owed: false,
            clicks_owed: Vec::new(),
            filled: None,
            fields_owed: Vec::new(),
            fields_locked: Vec::new(),
            last_colour: None,
            picking: None,
            pressed_on: None,
            sweep_from: None,
            area: None,
            area_from: None,
            drawing: None,
            last_nib: crate::markup::Nib::Pen,
            inked: Vec::new(),
            inked_until: 0,
            inked_by: std::time::Instant::now(),
            sweep_at: (0.0, 0.0),
            sweep_roll: None,
            sweep_rolls: 0,
            sweep_left: false,
            marking: Vec::new(),
            sweep_seed: (
                Unit::Char,
                Spot { page: 0, index: 0 },
                Spot { page: 0, index: 0 },
            ),
            pressed: None,
            zoom_from: None,
            zoom_token: 0,
            pinching: false,
            past: Vec::new(),
            future: Vec::new(),
            pointer_away: false,
            back_offered: false,
            back_offers: 0,
            back_held: false,
            glance: None,
            reading: None,
            text: Default::default(),
            comparing: None,
            report_options: None,
            glance_rests: 0,
            hidden: (0, false),
            put_away: false,
            glance_leaves: 0,
            typing_page: false,
            page_typed: String::new(),
            page_fresh: false,
            search: Search::new(),
            find_open: false,
            find_left: None,
            find_query: String::new(),
            find_asked: 0,
            highlight_all: true,
            scan: 0,
            revealed: false,
            match_shown: None,
            search_noted: false,
            trimming: false,
            window_width: 0.0,
            hot_note: None,
            note_spots: RefCell::new(Vec::new()),
            window_height: 0.0,
            toolbar: true,
            full_screen: false,
            presenting: false,
            restoring_full: false,
            presented_full: false,
            place: None,
            edition: 0,
            opened: 0,
            watching: None,
            window: String::new(),
            post: crate::emit::Post::default(),
            desk: None,
            frame: Frame::unanswered(),
            choose: Choose::unanswered(),
            launch: Launch::to_the_system(),
            voice: Voice::silent(),
            aloud: None,
            sentences: None,
            tabs: Tabs::new(|| false),
            tabbed: false,
            writing: None,
            opening: None,
            unwritten: None,
            reloading: false,
            reload_owed: false,
            markup_reading: None,
            attached: Vec::new(),
            reference_reading: None,
            source_reading: None,
            source_owed: None,
            swapping: None,
            signed_reading: None,
            shelving: None,
            making: None,
            making_reads: Reads::Nothing,
            forward_owed: None,
            said_once_open: None,
            stoppable: None,
            text_edition: 0,
            references_led: Default::default(),
            saving_theme: false,
            saving_palette: false,
            signed_known: None,
            keys_rev: 0,
            left: None,
            undo: Vec::new(),
            redo: Vec::new(),
            crop_token: 0,
            crop_asked: false,
            mark_rows: RefCell::new(None),
            notice: String::new(),
            notice_opens: None,
            offer_aged: false,
            progress: String::new(),
            dragging: None,
            keymap,
            pending: String::new(),
            pending_at: crate::emit::now(),
            generation: 0,
            chosen,
            document,
            store,
        };
        // The document goes into `library.toml` before anything is restored,
        // because that is what gives a mark somewhere to live — see
        // `Store::opened`.
        let path = viewer.document.path().to_string();
        if !path.is_empty() {
            let declared = viewer.document.title();
            viewer.place = viewer.store.opened(&path, &declared);
        }
        viewer
    }

    /// Put back what the last run left: settings survive, and are independent
    /// of each other.
    ///
    /// Read once and then never again — the table is this window's copy from
    /// here on, so a setting changed in another window is not seen until this
    /// one opens again.
    ///
    /// Called by `Reader` once the window's mailbox is in, because a trim
    /// restored here is measured on a thread that answers through it.
    /// The fit mode the reader chose, as the settings have it. The layout's
    /// differs from it while a spread is fitted for the moment (see
    /// [`Viewer::set_spread`]), and while the reader has zoomed a page that
    /// Settings fits (see [`Viewer::zoom`]).
    pub fn stored_fit(&self) -> Fit {
        match self.store.text("fit_mode").as_str() {
            "page" => Fit::Page,
            "actual" => Fit::Actual,
            _ => Fit::Width,
        }
    }

    pub fn restore(&mut self) {
        self.layout.fit = self.stored_fit();
        // A zoom out of the range the ladder covers is a zoom nothing can step
        // away from, and `settings.rs` only promises the value is a number.
        self.layout.ui = self
            .store
            .number("ui_scale")
            .clamp(UI_SCALES[0], UI_SCALES[UI_SCALES.len() - 1]);
        self.layout.zoom = self
            .store
            .number("zoom")
            .clamp(ZOOMS[0], ZOOMS[ZOOMS.len() - 1]);
        self.layout.spread = match self.store.text("spread_mode").as_str() {
            "two" => Spread::Two,
            "cover" => Spread::Cover,
            _ => Spread::Single,
        };
        if self.layout.spread != Spread::Single {
            self.last_pair = self.layout.spread;
        }
        self.layout.gap = self.store.number("page_gap").clamp(0.0, 64.0);
        // Continuous unless the file says otherwise, and the file is the only
        // way to say otherwise: see [`Mode`].
        self.layout.mode = match self.store.text("scroll_mode").as_str() {
            "paged" => Mode::Paged,
            _ => Mode::Continuous,
        };
        self.sidebar_open = self.store.flag("show_sidebar");
        self.toolbar = self.store.flag("show_toolbar");
        if self.window == crate::windows::MAIN {
            self.full_screen = self.store.flag("full_screen");
            // A window that opens on the start screen has nothing to present,
            // as `present` says. The setting stays as it is, and a document
            // opened later in this window is read in an ordinary window.
            self.presenting = self.store.flag("presenting") && !self.empty();
            self.restoring_full = self.full_screen || self.presenting;
        }
        // The switch is a setting; the crop is this document's, laid out
        // from what the library kept and measured again. Both at the end of
        // `restore`, because measuring draws eight pages and the layout has
        // not been built yet.
        self.trimming = self.store.flag("trim_margins");
        // Where a match is looked for is a way of reading rather than a
        // property of a document, so these outlive the find bar they are set
        // from and the session they were set in — which is the comment
        // `settings.rs` already carries above the three of them.
        self.highlight_all = self.store.flag("search_highlight_all");
        self.search.set_options(Find {
            match_case: self.store.flag("search_match_case"),
            whole_words: self.store.flag("search_whole_words"),
        });
        self.sidebar_width = self
            .store
            .number("sidebar_width")
            .clamp(crate::sidebar::MIN_WIDTH, crate::sidebar::MAX_WIDTH);
        // Which tab is showing is not a setting.
        self.tab = self.opening_tab();
        self.relay_column();
        if self.trimming {
            self.layout.crop = self.remembered_crop();
            self.measure_crop();
        }
        if self.store.as_text().is_some() && !self.empty() {
            self.begin_text(true);
        }
        self.layout.relayout();
        self.chosen.set(self.store.palette());
        // Two things can be wrong with the reader's files at startup and there
        // is one line to say so in. The theme wins, because it is about what is
        // on screen right now; the keyboard's is still there at the next
        // keystroke that does nothing.
        if let Some(said) = self
            .store
            .complaint
            .clone()
            .or_else(|| self.keymap.complaint())
        {
            self.notice = said;
        }
    }

    pub fn page(&self) -> usize {
        self.layout.page_at(self.scroll_top)
    }

    pub fn pages(&self) -> usize {
        self.layout.pages()
    }

    /// The theme in use, as colours. The name beside it is the theme's, and
    /// the toolbar shows that rather than this.
    pub fn palette(&self) -> Palette {
        self.store.palette()
    }

    pub fn theme_name(&self) -> String {
        self.store.theme().name.clone()
    }

    /// The window changed size, or the sidebar did. The one entry point that
    /// both relays out and puts the reader back where they were.
    ///
    /// The width handed in is the *window's*; the document gets that minus the
    /// panel, which is why opening the sidebar is a resize.
    pub fn resize(&mut self, width: f64, height: f64) {
        self.window_width = width;
        let width = self.document_width();
        let settled = (self.layout.viewport.width - width).abs() < 0.5
            && (self.layout.viewport.height - height).abs() < 0.5;
        // A window that has not changed size still owes the reader their
        // place, so this is the one thing that gets past the early return.
        if settled && self.place.is_none() {
            return;
        }
        let anchor = self.layout.anchor(self.scroll_top);
        self.layout.viewport = Size { width, height };
        self.layout.relayout();
        self.scroll_top = self.layout.scroll_target(anchor);
        self.relaid_at = self.scroll_top;
        // A narrower window may leave the text less room.
        self.set_text_anew();
        // The column is laid out for a panel of a width and clamped against a
        // panel of a height, and this is where both of those move.
        self.relay_column();
        self.reveal_thumb();
        // And where the last run left off, spent on the first window this
        // reader gets: a place is a page and a fraction of it, and turning
        // that into a scroll offset needs pages that have been laid out. It
        // goes through `go_to` rather than through `scroll_target` because in
        // paged mode arriving at a page is a relayout — see [`Viewer::go_to`].
        if let Some(place) = self.place.take() {
            // Kept of the whole upright page, and the margins may be in
            // already.
            self.go_to_kept(place);
            self.relaid_at = self.scroll_top;
        }
    }

    /// Whether something on a page, in its own points, is in the first
    /// column of a page set in columns. See [`crate::markup::Columns`].
    fn left_of_gutter(&self, page: usize, rect: Rect) -> bool {
        self.columns
            .get(&page)
            .is_some_and(|set| set.on_the_left(rect))
    }

    /// **Which comment the pointer is over**, on its card or on its passage,
    /// and `true` for the card. Either lights the card; only the card rings
    /// the passage, so a card is never read against the wrong lines — two
    /// columns side by side put another passage level with it — and a
    /// highlight being read is not boxed in.
    pub fn note_under(&self, client: (f64, f64)) -> Option<((usize, Rect), bool)> {
        let (x, y) = (client.0 - self.panel_width(), client.1 - self.chrome());
        let inside = |r: &Rect| {
            (r.left..r.left + r.width).contains(&x) && (r.top..r.top + r.height).contains(&y)
        };
        self.note_spots
            .borrow()
            .iter()
            .find(|(card, passage, _)| inside(card) || inside(passage))
            .map(|(card, _, key)| (*key, inside(card)))
    }

    /// How much of the window the document has: everything the panel is not
    /// standing on.
    fn document_width(&self) -> f64 {
        (self.window_width - self.panel_width()).max(120.0)
    }

    /// How much of the window's left the panel stands on. Presenting takes
    /// the panel with the rest of the chrome, and it does so here rather than
    /// by closing it: a reader who stops presenting gets back the sidebar
    /// they had open, which is the whole difference between hiding something
    /// and turning it off.
    fn panel_width(&self) -> f64 {
        if self.sidebar_open && !self.presenting {
            self.sidebar_width
        } else {
            0.0
        }
    }

    /* ------------------------------------------------------- the sidebar */

    /// Open or shut the panel, and remember which.
    pub fn toggle_sidebar(&mut self) {
        // A panel the reader has now taken hold of is theirs, whoever opened
        // it: closing the find bar must not take away something that was
        // asked for in between. See `results_borrowed`.
        self.results_borrowed = false;
        self.keep_changes_panel();
        self.set_sidebar(!self.sidebar_open, true);
    }

    /// The panel, opened or shut. `remember` is the difference between a fact
    /// about the reader and a fact about what is on screen: a panel the reader
    /// opened is a setting, and one the search borrowed is not.
    fn set_sidebar(&mut self, open: bool, remember: bool) {
        if self.sidebar_open == open {
            return;
        }
        self.sidebar_open = open;
        if remember {
            self.store.set(vec![("show_sidebar".into(), json!(open))]);
        }
        // The document is now a different width, and the reader should be
        // looking at the same words afterwards — which is exactly what
        // `resize` promises, so this goes through it rather than around it.
        let (width, height) = (self.window_width, self.layout.viewport.height);
        self.layout.viewport.width = -1.0;
        self.resize(width, height);
        self.generation += 1;
        if self.sidebar_open {
            self.reveal_thumb();
        }
    }

    /// The panel's edge has been picked up, at this `client_x`.
    pub fn start_resize_sidebar(&mut self, client_x: f64) {
        self.resize_from = Some((client_x, self.sidebar_width));
    }

    /// The pointer has moved to `client_x`. A no-op outside a drag, which is
    /// what lets `onmousemove` sit on the root and fire on every move in the
    /// window without a drag costing a render it did not ask for.
    ///
    /// **Only the panel's own width moves here — the document does not.**
    /// `sidebar_width` is in `PageWidget`'s key, so relaying the document out
    /// at every width a drag passes through is a fresh pdfium render and
    /// texture upload for every mounted page, every frame, with nothing to
    /// show while either runs. `.sidebar`'s width is a plain style attribute,
    /// so the boundary still follows the pointer, and
    /// `finish_resize_sidebar` is the one deferred relayout.
    ///
    /// **The column of thumbnails is the exception.** A thumbnail is a
    /// twenty-fifth of a page in area, so the whole visible column costs less
    /// than one page — and it is directly under the pointer, which is the one
    /// place the deferral reads as a fault rather than a saving. So
    /// `relay_column` is live and the document's relayout is not.
    pub fn drag_sidebar(&mut self, client_x: f64) {
        let Some((start_x, start_width)) = self.resize_from else {
            return;
        };
        // Whole pixels, because a drag's arithmetic is 237.4px and nobody wants
        // to read it in the width's field. A typed width keeps its fraction.
        let width = (start_width + (client_x - start_x))
            .round()
            .clamp(crate::sidebar::MIN_WIDTH, crate::sidebar::MAX_WIDTH);
        if width == self.sidebar_width {
            return;
        }
        self.sidebar_width = width;
        self.relay_column();
    }

    /// The pointer let go: the one relayout the drag deferred, and the one
    /// write — same reasoning as `toggle_sidebar`.
    pub fn finish_resize_sidebar(&mut self) {
        if self.resize_from.take().is_some() {
            let (window_width, height) = (self.window_width, self.layout.viewport.height);
            self.layout.viewport.width = -1.0;
            self.resize(window_width, height);
            self.store
                .set(vec![("sidebar_width".into(), json!(self.sidebar_width))]);
        }
    }

    /* --------------------------------------------------------- the window */

    /// What the chrome costs on screen right now.
    ///
    /// **Only the toolbar costs anything.** The notice is a pill over the
    /// document and goes away by itself; as a row of the flex column it would
    /// take 30px off the document whether or not it had anything to say. It
    /// outlives the toolbar, because the message saying how to
    /// get the toolbar back is written on it. Presenting is where everything
    /// goes, which is what presenting *is*.
    pub fn chrome(&self) -> f64 {
        if self.presenting || !self.toolbar_up() {
            return 0.0;
        }
        TOOLBAR + HAIRLINE
    }

    /// A new zoom, said in the corner — only with the bar away, since with
    /// it up the zoom chip already says it, and only if the reader wants it.
    fn say_zoom(&mut self, zoom: f64) {
        if self.chrome() == 0.0 && self.store.flag("show_zoom_notice") {
            self.notice = format!("{:.0}%", zoom * 100.0);
        }
    }

    /// Whether the bar is on screen, which is not the same question as whether
    /// the reader wants it there: the page field borrows it for as long as it
    /// is in use. See [`Viewer::open_page_field`].
    pub fn toolbar_up(&self) -> bool {
        self.toolbar || self.borrowed_toolbar
    }

    /// The window is this big. What the document gets is the rest.
    ///
    /// The one place the chrome is subtracted, and a method rather than a
    /// constant because the chrome comes and goes: a subtraction at the call
    /// site only knows what was on screen when it was written.
    /// The window's size as the system gives it, which is in the interface's
    /// pixels only once its scale is taken out. See [`Viewer::scale_ui`].
    pub fn fit_screen(&mut self, width: f64, height: f64) {
        let ui = self.layout.ui;
        self.fit_window(width / ui, height / ui);
    }

    /// The interface one step larger (`Some(true)`), smaller, or back to its
    /// usual size (`None`). A setting, shared by every window: each hears
    /// `Event::UiScaled` and asks its own shell for the size — see
    /// [`Viewer::ui_scaled`].
    pub fn scale_ui(&mut self, larger: Option<bool>) {
        let now = self.layout.ui;
        let next = match larger {
            Some(true) => UI_SCALES.iter().copied().find(|&s| s > now + 0.001),
            Some(false) => UI_SCALES.iter().copied().rev().find(|&s| s < now - 0.001),
            None => Some(1.0),
        };
        let Some(next) = next else { return };
        self.notice = format!("The interface is at {}%.", (next * 100.0).round());
        self.set_ui_scale(next);
    }

    /// The interface at a scale of the reader's choosing, from Settings:
    /// anything in the range, not only the steps the keys take.
    pub fn set_ui_scale(&mut self, scale: f64) {
        self.store
            .set_ui_scale(scale.clamp(UI_SCALES[0], UI_SCALES[UI_SCALES.len() - 1]));
    }

    pub fn ui_scale(&self) -> f64 {
        self.layout.ui
    }

    /// The interface's scale, as the settings have it now: the layout is
    /// redone for the new number of CSS pixels, and the window asked to
    /// draw at it.
    pub fn ui_scaled(&mut self) {
        let next = self
            .store
            .number("ui_scale")
            .clamp(UI_SCALES[0], UI_SCALES[UI_SCALES.len() - 1]);
        self.frame.ask(Ask::UiScale((next * 100.0).round() as u32));
        let before = self.layout.ui;
        if (next - before).abs() < 0.001 {
            return;
        }
        let (width, height) = (self.window_width * before, self.window_height * before);
        self.layout.ui = next;
        self.layout.viewport.width = -1.0;
        self.fit_screen(width, height);
        self.generation += 1;
    }

    pub fn fit_window(&mut self, width: f64, height: f64) {
        self.window_height = height;
        self.resize(width, (height - self.chrome()).max(120.0));
        self.relay_organiser();
    }

    /// The same window, with a different amount of it left for the document.
    ///
    /// **The words stay where they were on the screen.** The document's top
    /// edge moves with the bar, and kept at the same place in the document it
    /// would take every line with it: the page field borrowing the bar would
    /// shift the page 47px under the reader's eyes.
    fn refit(&mut self) {
        let (width, height) = (self.window_width, self.window_height);
        // The window is the same size, so what the document lost in height
        // is what the chrome gained — read off the viewport, because every
        // caller has already changed what `chrome` answers.
        let before = self.layout.viewport.height;
        self.fit_window(width, height);
        let moved = before - self.layout.viewport.height;
        if moved != 0.0 {
            self.scroll_top = (self.scroll_top + moved).clamp(0.0, self.layout.max_scroll());
            self.relaid_at = self.scroll_top;
        }
    }

    /// The toolbar, put away or brought back.
    ///
    /// With it gone there is nothing on screen saying how to get it back, so
    /// the notice says — reading the keymap rather than stating a chord,
    /// because `keys.toml` decides which key it is.
    pub fn toggle_toolbar(&mut self) {
        self.toolbar = !self.toolbar;
        // Asking for the bar by name ends the loan: otherwise its key while the
        // page field is open reads as a no-op, and closing the field then
        // takes away a toolbar the reader had just asked for.
        self.borrowed_toolbar = false;
        // The page field goes with the bar it is in, or it would hold the
        // keyboard with nothing on screen and take an Escape to get out of.
        if !self.toolbar {
            self.cancel_page();
        }
        self.store
            .set(vec![("show_toolbar".into(), json!(self.toolbar))]);
        if !self.toolbar {
            let key = self
                .keymap
                .by_action
                .get(&Action::Toolbar)
                .and_then(|chords| chords.first())
                .map(|chord| crate::keymap::describe_binding(chord, crate::keymap::this_machine()));
            self.notice = match key {
                Some(key) => format!("Menu bar hidden.\n{key} brings it back."),
                // Unbound, which `keys.toml` can do: an empty list unbinds.
                // Then the sentence that names a key would be naming none.
                None => "Menu bar hidden.".to_string(),
            };
        }
        self.refit();
        self.generation += 1;
    }

    /// Full screen, as this reader is asking for it. The window is what is
    /// actually in it — see [`Frame`] — and this is the half that is the
    /// page's: nothing changes shape, because full screen is a bigger window
    /// and a bigger window is a resize like any other.
    pub fn set_full_screen(&mut self, on: bool) {
        self.full_screen = on;
        self.remember("full_screen", on);
    }

    /// Full screen and presenting are settings, and **the launch window's**,
    /// as its size is: one remembered answer and several windows, so the
    /// window a launch comes back in is the one that writes it. Each is
    /// written on its own, since a launch window on the start screen is not
    /// presenting while the setting says it will be.
    fn remember(&mut self, key: &str, on: bool) {
        if self.window == crate::windows::MAIN {
            self.store.set(vec![(key.into(), json!(on))]);
        }
    }

    /// The window says whether it is in full screen, having been resized.
    ///
    /// **Presenting ends with the full screen it lives in.** Otherwise, left
    /// by the green button, presenting would stay on in an ordinary window
    /// with nothing on it. Only once presenting has been seen in full screen, because the
    /// resizes on the way *in* can still say it is not.
    pub fn window_full(&mut self, full: bool) {
        // The first report from a launch window that was put down in full
        // screen: it is on screen now, which is when a window can be asked.
        // One that is in full screen already is presenting in it.
        if std::mem::take(&mut self.restoring_full) && !full {
            self.frame.ask(Ask::FullScreen(true));
            return;
        }
        if self.presenting {
            if full {
                self.presented_full = true;
            } else if self.presented_full {
                self.present(false);
                self.set_full_screen(false);
            }
        } else if self.full_screen != full {
            // The green button or a tab born into full screen asks nobody:
            // without this Escape would not leave it and the switch would say
            // Off.
            self.set_full_screen(full);
        }
    }

    /// Presenting: full screen with nothing else on it. Answers what full
    /// screen should now be — presenting turns it on, and *stopping* puts it
    /// back to whatever the reader asked for themselves rather than turning it
    /// off, so somebody who was already in full screen stays there.
    pub fn present(&mut self, on: bool) -> bool {
        // On the start screen there is nothing to present, and a full
        // screen of it would only hide the window.
        if on && self.empty() {
            self.notice = "Open a document to present it.".into();
            return self.full_screen;
        }
        // See `toggle_toolbar`: the field is not on screen to be typed in.
        if on {
            self.cancel_page();
        }
        self.presenting = on;
        self.remember("presenting", on);
        self.presented_full = false;
        self.peek = false;
        self.notice = if on {
            self.presenting_notice()
        } else {
            String::new()
        };
        self.refit();
        self.generation += 1;
        on || self.full_screen
    }

    /// The line that says how to stop presenting. The keys for the sidebar,
    /// the toolbar and the page field show it too, because none of the three
    /// can be shown while presenting, and so no key changes its setting.
    pub fn presenting_notice(&self) -> String {
        match self.chord_for(crate::keymap::Action::Dismiss) {
            chord if chord.is_empty() => "You are presenting.".to_string(),
            chord => format!("You are presenting. Press {chord} to stop."),
        }
    }

    /// How to ask for this action from the keyboard, as it should be read —
    /// ⌘O on a Mac, Ctrl+O elsewhere — or nothing where it is not bound.
    ///
    /// **Read off the keymap rather than written beside the menu item**: a
    /// menu that states its own shortcut cannot show a rebound one, and a
    /// reader who unbinds ⌘O sees a menu item with no chord on it, which is
    /// true.
    pub fn chord_for(&self, action: Action) -> String {
        let bindings = self.keymap.by_action.get(&action);
        let shown = bindings.and_then(|bindings| {
            // **A bare function key is the system's on a Mac.** F11 is
            // Mission Control and F1 the brightness, so a menu naming either
            // is naming a key that will not arrive. Where an action has a
            // chord as well, that is the one to show.
            if self.keymap.mac() {
                if let Some(chord) = bindings.iter().find(|binding| binding.contains("mod+")) {
                    return Some(chord);
                }
            }
            bindings.first()
        });
        shown
            .map(|binding| crate::keymap::describe_binding(binding, self.keymap.mac()))
            .unwrap_or_default()
    }

    /// Put a menu down, or take the one that is down away. Asking for the
    /// menu that is already open closes it, which is what clicking its own
    /// button means.
    pub fn show_menu(&mut self, menu: Menu) {
        // One thing down at a time: the swatches are a menu in everything but
        // name, and two of them must never be open at once.
        self.markup_at = None;
        // **And the find bar is one of the things that go down**, because two
        // panels claiming the same corner with one of them still holding the
        // keyboard is not a place anybody meant to be. The menus are all of
        // it; the chips that merely move around the document — page arrows,
        // rotations, zoom steppers — leave the bar alone, there and here.
        //
        // **The index stays, though.** A menu opened mid-search is a zoom or a
        // theme tried on, not a search finished with, and ⌘F or ⌘G after it
        // is the same search again — read out of what is kept rather than
        // rescanned. Escape is what puts the index down.
        if self.find_open {
            self.put_find_away();
            self.search.clear();
        }
        self.menu = if self.menu == Some(menu) {
            None
        } else {
            Some(menu)
        };
        if self.menu == Some(Menu::Open) {
            self.open_recents = self.recents();
        }
    }

    /* ------------------------------------------------------- the settings */

    /// Put the Settings window up, on the page it was last left on.
    ///
    /// Coming back to the same page is what a window with a nav column is
    /// expected to do. It lives as long as the reader, not as long as the
    /// window.
    pub fn open_settings(&mut self) {
        self.close_menu();
        self.let_go_of_keyboard();
        self.pane = Some(self.pane_last);
    }

    /// The find bar and the page field down, for a window that covers them.
    /// Both ask for the keyboard, and the innermost asker wins every event:
    /// left up behind Settings, each click in a Settings field would hand the
    /// keyboard straight back to them, and what was typed would go into a
    /// search nobody could see. The index is kept, as a menu keeps it.
    fn let_go_of_keyboard(&mut self) {
        if self.find_open {
            self.put_find_away();
            self.search.clear();
        }
        if self.typing_page {
            self.cancel_page();
        }
    }

    /// **A theme being edited is saved with the window closing**, however
    /// unfinished: a stray click beside the window must not lose the work. A
    /// draft nobody touched is put down instead, so opening the editor and
    /// leaving makes no theme. A save the disk or the checks refuse keeps the
    /// window up, with the reason on the notice line, and closing it again
    /// without changing the draft puts the draft down.
    pub fn close_settings(&mut self) -> bool {
        self.picking = None;
        let Some(pane) = self.pane.take() else {
            return false;
        };
        self.pane_last = pane;
        if self.editing.is_some()
            && (self.editing == self.editing_from || self.editing == self.refused_on_close)
        {
            self.cancel_theme();
        } else if self.editing.is_some() {
            // The window stays up until the save lands, and stays with why
            // if it is refused.
            self.pane = Some(pane);
            self.save_theme_and(true);
        }
        true
    }

    /// The colour picker under one of the theme editor's swatches, opened or
    /// put away. Pressing the swatch that opened it closes it, which is what
    /// every other popover in this app does.
    pub fn toggle_picker(&mut self, field: &'static str) {
        self.picking = (self.picking != Some(field)).then_some(field);
    }

    /// Take it down. `false` when it was not down, which is what lets Escape
    /// go on to the next thing it means — see [`Viewer::close_markup`], which
    /// is the same shape for the same reason.
    pub fn close_picker(&mut self) -> bool {
        self.picking.take().is_some()
    }

    /// Open Settings at the list of fonts for the document as text, with the
    /// keyboard in its search field.
    pub fn choose_font(&mut self) {
        self.close_menu();
        self.show_pane(Pane::Reading);
        self.choosing_font = true;
    }

    pub fn show_pane(&mut self, pane: Pane) {
        self.let_go_of_keyboard();
        self.pane = Some(pane);
        self.pane_last = pane;
    }

    /// A flag straight through to the settings file, for the switches whose
    /// whole effect is that they are written down — `remember_position` is
    /// read at the next open, `reopen_last_document` by the next launch.
    pub fn set_flag(&mut self, key: &str, on: bool) {
        self.store.set(vec![(key.to_string(), json!(on))]);
    }

    /// The gap between one page and the next, which is a distance on the
    /// screen and therefore a relayout.
    pub fn set_page_gap(&mut self, gap: f64) {
        let gap = gap.clamp(0.0, 64.0);
        self.store.set(vec![("page_gap".into(), json!(gap))]);
        if gap == self.layout.gap {
            return;
        }
        self.keeping_place(|layout| layout.gap = gap);
    }

    /// The panel's width, set from the field rather than dragged. Goes through
    /// the same relayout the drag's own ending does — see
    /// [`Viewer::finish_resize_sidebar`], and the comment there about why a
    /// whole number.
    pub fn set_sidebar_width(&mut self, width: f64) {
        let width = width.clamp(crate::sidebar::MIN_WIDTH, crate::sidebar::MAX_WIDTH);
        self.store.set(vec![("sidebar_width".into(), json!(width))]);
        if width == self.sidebar_width {
            return;
        }
        self.sidebar_width = width;
        let (window_width, height) = (self.window_width, self.layout.viewport.height);
        self.layout.viewport.width = -1.0;
        self.resize(window_width, height);
    }

    /// What the page on screen is actually drawn at, as a percentage.
    ///
    /// **Not the remembered zoom**, which in a fit mode is a number nobody is
    /// looking at. The stepper starts from what is on screen, because that is
    /// what somebody types over.
    pub fn zoom_percent(&self) -> f64 {
        self.layout
            .zoom_of(self.page().saturating_sub(1))
            .map(|zoom| zoom * 100.0)
            .unwrap_or(self.layout.zoom * 100.0)
    }

    /// A zoom asked for outright ends any gesture that was running, or the
    /// pages would hold a stale texture until its timer came round.
    fn end_zoom(&mut self) {
        self.zoom_token += 1;
        self.zoom_from = None;
        self.chosen.hold(false);
    }

    /// The zoom in force: the text view's own, a fixed one, or where a fit
    /// has got to, so that the first step from there does not jump.
    fn zoom_now(&self) -> f64 {
        if self.layout.fit == Fit::Actual && !self.as_text() {
            return self.layout.zoom;
        }
        self.layout.zoom_of(self.page() - 1).unwrap_or(1.0)
    }

    /// Zoom to `next` around a point in the window. Answers what to write to
    /// the settings: the text view's zoom is not that of the pages.
    ///
    /// **A zoom is for the moment when the reader fits the page.** Only the
    /// zoom is written, and the fit chosen in Settings comes back with the
    /// next window. Whether the fit is a spread's is written too, since the
    /// reader has now chosen a zoom of their own.
    fn zoom_around(
        &mut self,
        next: f64,
        at: Option<(f64, f64)>,
    ) -> Vec<(String, serde_json::Value)> {
        self.say_zoom(next);
        if self.as_text() {
            self.zoom_text(next, at);
            return vec![("text_zoom".into(), json!(next))];
        }
        self.keeping_point(at, |layout| {
            layout.fit = Fit::Actual;
            layout.zoom = next;
        });
        self.fit_before_pair = None;
        vec![
            ("zoom".into(), json!(next)),
            ("spread_fitted".into(), json!(false)),
        ]
    }

    /// A fixed zoom, typed rather than stepped. See [`Viewer::zoom`].
    pub fn set_zoom(&mut self, zoom: f64) {
        self.end_zoom();
        let zoom = zoom.clamp(0.25, 6.0);
        self.keeping_place(|layout| {
            layout.fit = Fit::Actual;
            layout.zoom = zoom;
        });
        self.fit_before_pair = None;
        self.store.set(vec![
            ("zoom".into(), json!(zoom)),
            ("spread_fitted".into(), json!(false)),
        ]);
    }

    /// Zoom by a proportion of where we are, which is what a pinch asks for.
    ///
    /// **A pinch and a ⌃-wheel cannot be steps on the ladder**: a trackpad
    /// sends a stream of small events and a mouse one large one, so stepping
    /// on each would take 125% to 400% in one gesture. Leaving a fit mode starts
    /// from the size the fit had reached, so the first squeeze moves the page
    /// a little rather than jumping to the remembered zoom.
    ///
    /// Written through `set_soon`: a pinch produces one of these a frame and
    /// the file only needs the one it ends on.
    pub fn zoom_by(&mut self, factor: f64) {
        // A pinch arrives whatever the window holds, and with no page to
        // measure this would make "actual size" of nothing and save it.
        if self.empty() {
            return;
        }
        let current = self.zoom_now();
        let next = (current * factor).clamp(0.25, 6.0);
        if (next - current).abs() < 0.0005 {
            return;
        }
        // **The gesture begins here and is what keeps the document on screen
        // while it lasts.** Every page holds the texture it has and is
        // stretched to the size the layout asks for, so the words grow under
        // the fingers instead of the document going blank until they stop.
        // The page key divides by `zoom_from` to stay one key for the whole
        // gesture — see [`crate::page::Chosen::holding`].
        if self.zoom_from.is_none() {
            self.zoom_from = Some(current);
            self.chosen.hold(true);
        }
        self.zoom_token += 1;
        let written = self.zoom_around(next, self.pointer.get());
        self.store.set_soon(written);
    }

    /// Which gesture is running, for the timer that ends it.
    /// How many scrolls have been asked for, moved or not.
    ///
    /// What the page pill watches, beside the offset. A wheel at either end of
    /// the document changes nothing and is still a gesture the reader made, so
    /// the pill flashes for it too.
    pub fn scroll_gesture(&self) -> u64 {
        self.scrolls
    }

    pub fn zoom_gesture(&self) -> Option<u64> {
        self.zoom_from.map(|_| self.zoom_token)
    }

    /// How much smaller than the box a page is currently drawn, while a zoom
    /// gesture is under way: 1.0 when there is none. Every page's key is
    /// multiplied by it, so the key does not move while the gesture does.
    pub fn zoom_held_at(&self) -> f64 {
        self.zoom_from.map_or(1.0, |from| from / self.zoom_now())
    }

    /// The fingers stopped. Draw the pages again, at the size they are now.
    ///
    /// Guarded by the token for the reason [`Viewer::unflash_pill`] is: a
    /// gesture that went on past the settle is a second timer, and the first
    /// one must not end it. And not while a pinch is under way: two fingers
    /// resting on the trackpad send nothing, and a timer that ended the
    /// gesture in that pause would redraw every page at the size the pause
    /// was at, and again when the fingers lifted. The pinch says when it ends.
    pub fn settle_zoom(&mut self, token: u64) {
        if self.zoom_token != token || self.pinching {
            return;
        }
        self.zoom_from = None;
        self.chosen.hold(false);
    }

    /// Two fingers moved on the trackpad. See [`Viewer::zoom_by`]; the
    /// difference is that the gesture ends with [`Viewer::end_pinch`] rather
    /// than with the timer.
    pub fn pinch_by(&mut self, factor: f64) {
        self.pinching = true;
        self.zoom_by(factor);
    }

    /// The fingers lifted.
    pub fn end_pinch(&mut self) {
        self.pinching = false;
        self.zoom_from = None;
        self.chosen.hold(false);
    }

    /// Whether a picture on a recoloured page keeps its colours.
    ///
    /// It is in the *palette* rather than beside it — `resolve` takes it — so
    /// changing it is a new palette and every drawn page is stale. See
    /// `store.rs`, where the same flag is read.
    pub fn set_keep_colour(&mut self, on: bool) {
        self.store.set_keep_colour(on);
        self.chosen.set(self.store.palette());
        self.generation += 1;
    }

    /// Whether the start screen's title is set in decorative type rather
    /// than the interface's own.
    pub fn decorative_title(&self) -> bool {
        self.store.flag("decorative_title")
    }

    pub fn set_decorative_title(&mut self, on: bool) {
        self.store.set_decorative_title(on);
    }

    /// Whether the page pill appears while the reader scrolls with the
    /// toolbar away. See the pill in `Reader`.
    pub fn page_pill(&self) -> bool {
        self.store.flag("show_page_pill")
    }

    /// Whether the pointer goes away when it has been left alone. Off unless
    /// the reader asked for it — see the default in `settings.rs`.
    pub fn hides_cursor(&self) -> bool {
        self.store.flag("hide_cursor")
    }

    /// And how long it has to sit still first. Zero is allowed and means "as
    /// soon as it stops", which is a fifth of a second in practice: a pointer
    /// being moved slowly goes quiet between events for longer than one turn
    /// of the clock, and hiding it in those gaps would make it flicker.
    pub fn cursor_rests(&self) -> std::time::Duration {
        // A hand-edited 1e20 is past what a `Duration` holds, and would panic.
        std::time::Duration::from_secs_f64(
            self.store.number("hide_cursor_after").clamp(0.2, 3600.0),
        )
    }

    pub fn set_cursor_rest(&mut self, seconds: f64) {
        self.store
            .set(vec![("hide_cursor_after".into(), json!(seconds))]);
    }

    /// The slowest and fastest the page scrolls by itself, in pixels a
    /// second. The stepper in Settings offers these, and a speed written
    /// into the settings file by hand is held to them.
    pub const SCROLL_SPEEDS: (f64, f64) = (5.0, 400.0);

    /// How fast the page scrolls by itself, in pixels a second, held to
    /// [`Self::SCROLL_SPEEDS`].
    pub fn scroll_speed(&self) -> f64 {
        (self.store.number("scroll_by_itself_speed"))
            .clamp(Self::SCROLL_SPEEDS.0, Self::SCROLL_SPEEDS.1)
    }

    /// How fast the page scrolls by itself, in pixels a second.
    pub fn set_scroll_speed(&mut self, speed: f64) {
        self.store
            .set(vec![("scroll_by_itself_speed".into(), json!(speed))]);
    }

    pub fn set_page_pill(&mut self, on: bool) {
        self.store.set(vec![("show_page_pill".into(), json!(on))]);
    }

    /// Whether a page is called by the number printed on it rather than by
    /// its place in the file. The setting is `page_numbering`.
    pub fn numbering_printed(&self) -> bool {
        self.store.text("page_numbering") != "position"
    }

    /// What a fourth click takes. See [`Viewer::begin_sweep`].
    pub fn set_fourth_click(&mut self, unit: &str) {
        self.store.set(vec![("fourth_click".into(), json!(unit))]);
    }

    /// Whether documents are named by their file's name or their own title.
    pub fn set_name_by_file(&mut self, by_file: bool) {
        self.store
            .set_name_documents_by(if by_file { "file" } else { "title" });
    }

    /// Documents were named another way, in this window or another: the
    /// bar draws again, and the window is told its new title.
    pub fn names_changed(&mut self) {
        self.generation += 1;
        if !self.empty() {
            self.frame.ask(Ask::Showing {
                path: self.document.path().to_string(),
                title: self.store.title(),
            });
        }
    }

    pub fn set_page_numbering(&mut self, printed: bool) {
        self.store
            .set_page_numbering(if printed { "printed" } else { "position" });
        if let Some(organiser) = self.organiser.as_mut() {
            organiser.call_by(printed);
        }
    }

    /// Whether this document has numbers of its own to show — which is when
    /// the choice above is worth offering at all.
    pub fn has_own_numbering(&self) -> bool {
        !self.labels.is_empty()
    }

    /// The labels in force: the document's own, unless the reader has asked
    /// for positions, in which case there are none.
    fn labels(&self) -> &[String] {
        if self.numbering_printed() {
            &self.labels
        } else {
            &[]
        }
    }

    /// Read `keys.toml` again, exactly as the launch did.
    ///
    /// A button rather than a watcher: the config directory is written to
    /// several times a minute while somebody is scrolling, so a watch on it
    /// would be answering its own writes.
    pub fn reload_keys(&mut self) {
        self.read_keys();
        // The page redraws either way, so the line is what says it happened:
        // a file with nothing wrong in it redraws to exactly what was there.
        self.notice = match self.keymap.problems.len() {
            0 => "The keys were read again from keys.toml.".to_string(),
            // A problem is not always a line: two actions given the same
            // key are one problem.
            _ => "The keys were read again from keys.toml. Not all of it could be used, and \
                  the list below says why."
                .to_string(),
        };
        self.store.keys_reloaded();
    }

    /// `keys.toml`, read into this window's keymap.
    pub fn read_keys(&mut self) {
        let file = self.store.keyboard();
        let mut keymap = Keymap::build(crate::keymap::this_machine(), &file.bindings);
        keymap.problems = file
            .problems
            .into_iter()
            .chain(keymap.problems.drain(..))
            .collect();
        self.keymap = keymap;
        self.keys_rev += 1;
    }

    /* ------------------------------------------------------------- menus */

    /// Whatever is down, put away. Answers whether there was anything, so
    /// that Escape can fall through to the next thing when there was not.
    pub fn close_menu(&mut self) -> bool {
        self.context = None;
        self.pages_menu = None;
        self.numbering = None;
        let copying = self.copy_menu.take().is_some();
        self.menu.take().is_some() || copying
    }

    /// A right-click on the document: the menu for what is under it, at the
    /// pointer. `on` is where on `page` it landed, and nothing for a press
    /// between the pages, which is about the document as a whole.
    ///
    /// **Opened on the press**, as a Mac opens one: a page is a custom widget
    /// and Blitz makes no `contextmenu` out of one, any more than a `click`.
    pub fn open_context(&mut self, page: usize, on: Option<(f64, f64)>, at: (f64, f64)) {
        if self.empty() {
            return;
        }
        // A comment being written is kept by a press elsewhere, this one too.
        if !self.save_comment() {
            return;
        }
        if let Some(((page, rect), true)) = self.note_under(at) {
            if self.open_note_menu(page, rect, at) {
                return;
            }
        }
        let over = on.map_or(Over::Page, |(x, y)| self.over(page, x, y));
        // **A mark has one menu**, whichever button asked: the one a click
        // opens, under its line. Two menus for the same highlight, offering
        // nearly the same things, would be one too many. A selection under the
        // pointer joins it, rows and all; one elsewhere is put down, as a
        // click on the mark would.
        if let Some((_, area, key, colour)) = on.and_then(|(x, y)| self.mark_under(page, x, y)) {
            if self.typing_page {
                self.cancel_page();
            }
            if over != Over::Selection {
                self.clear_selection();
            }
            self.open_mark(page, area, key, colour);
            return;
        }
        // Everything a press on the root would have put away, which this one
        // does not reach: see the page's `onmousedown`.
        if self.typing_page {
            self.cancel_page();
        }
        self.mark_open = None;
        // Not through [`Viewer::show_menu`], which puts the find bar away for
        // the menus in its corner: this one is at the pointer, and a match
        // right-clicked to be copied is a search still going.
        self.markup_at = None;
        self.menu = Some(Menu::Context);
        let figure =
            (on.and_then(|on| self.figure_at(page, on))).map(|at| (at, self.document.stamp()));
        self.context = Some(Context {
            at,
            page,
            on,
            over,
            figure,
        });
    }

    /// The picture at `on` in page `page`'s box, if there is one. See
    /// [`Context::figure`]. The pictures are read with the page's links and
    /// notes, off the thread that draws; only a page whose read has not
    /// landed yet is read here, and only if pdfium is free.
    fn figure_at(&self, page: usize, on: (f64, f64)) -> Option<usize> {
        let index = page.checked_sub(1)?;
        let (x, y) = self.layout.unplace_on(index, on.0, on.1);
        let inside = |rect: &Rect| {
            (rect.left..=rect.left + rect.width).contains(&x)
                && (rect.top..=rect.top + rect.height).contains(&y)
        };
        // What the thread has read already is taken first, as for the text.
        self.take_annotations(index);
        let kept = self.pictures.borrow().get(&index).cloned();
        let pictures = kept.or_else(|| Some(Rc::new(self.document.try_pictures_of(index)?)))?;
        (pictures.iter().enumerate())
            .filter(|(_, (rect, _))| inside(rect))
            .min_by(|(_, (_, a)), (_, (_, b))| a.total_cmp(b))
            .map(|(at, _)| at)
    }

    /// **A comment has a menu of its own**, over its card, which a click and
    /// a right-click on the card both open: what can be done to the words,
    /// and the colours of the passage they are on. `rect` names the comment
    /// as [`Viewer::note_under`] does; `at` is the pointer, in the window.
    /// Nothing opens while a comment being written waits for another write
    /// to land, since opening a menu would put its words away.
    pub fn open_note_menu(&mut self, page: usize, rect: Rect, at: (f64, f64)) -> bool {
        let Some((key, colour)) = self.mark_of_note(page, rect) else {
            return false;
        };
        if !self.save_comment() {
            return false;
        }
        if self.typing_page {
            self.cancel_page();
        }
        let (x, y) = (
            at.0 - self.panel_width() + self.scroll_left(),
            at.1 - self.chrome() + self.scroll_top,
        );
        self.open_mark(
            page,
            Rect {
                left: x,
                top: y,
                width: 0.0,
                height: 0.0,
            },
            key,
            colour,
        );
        self.comment_menu = true;
        true
    }

    /// A double click on a card, or its Edit: its words, edited where they
    /// are.
    pub fn edit_note(&mut self, (page, rect): (usize, Rect), at: (f64, f64)) {
        if self.open_note_menu(page, rect, at) {
            self.begin_comment();
        }
    }

    /// What is under a point on a page, as a right-click asks it.
    fn over(&self, page: usize, x: f64, y: f64) -> Over {
        let inside =
            |a: &Rect| x >= a.left && x <= a.left + a.width && y >= a.top && y <= a.top + a.height;
        if self.selected_areas(page).iter().any(inside) {
            return Over::Selection;
        }
        match self
            .link_areas(page)
            .into_iter()
            .find(|(area, _)| inside(area))
        {
            Some((_, Target::Away(url))) => Over::Link(url),
            _ => Over::Page,
        }
    }

    /// The words under a mark, for its Copy.
    pub fn mark_quote(&self, key: &MarkKey) -> String {
        match key {
            MarkKey::InFile(page, index) => self
                .markup
                .iter()
                .find(|mark| mark.page == *page && mark.index == *index)
                .and_then(|mark| crate::markup::quote_of(&self.text_on(*page), mark))
                .unwrap_or_default(),
            MarkKey::Beside(id) => self
                .store
                .journal()
                .iter()
                .find(|held| held.id == *id)
                .map(|held| held.quote.clone())
                .unwrap_or_default(),
        }
    }

    /// What is selected, on one line and cut short, as a Find row names it.
    pub fn find_label(&self) -> String {
        let words = self
            .selected_text()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if words.chars().count() > QUOTED {
            format!(
                "{}…",
                words.chars().take(QUOTED).collect::<String>().trim_end()
            )
        } else {
            words
        }
    }

    /// The find bar, asked for what is selected: every other place the
    /// passage occurs. On one line, however many it was swept across.
    pub fn find_selected(&mut self) -> Option<u64> {
        let query = self
            .selected_text()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if query.is_empty() {
            return None;
        }
        self.find_query = query;
        self.open_find()
    }

    /// The mark's own popover, with the colours in it, as a click on the mark
    /// puts up. See [`Viewer::mark_open`].
    pub fn open_mark(&mut self, page: usize, area: Rect, key: MarkKey, colour: String) {
        self.close_menu();
        self.markup_at = None;
        self.close_comment();
        self.comment_menu = false;
        self.mark_open = Some((page, area, key, colour));
    }

    /* ---------------------------------------------------- the thumbnails */

    /// A panel the search borrowed becomes the reader's the moment they
    /// reach for one of its other tabs: that is asking for the sidebar, and
    /// the press that closes the find bar must not take it down with it.
    pub fn adopt_sidebar(&mut self) {
        let borrowed = std::mem::take(&mut self.results_borrowed);
        if self.keep_changes_panel() || borrowed {
            self.store.set(vec![("show_sidebar".into(), json!(true))]);
        }
    }

    /// A panel the search borrowed stays open for the Differences tab when the
    /// press on it closes the find bar, and is shut with the comparison.
    pub fn lend_sidebar_to_changes(&mut self) {
        if let Some((_, shut)) = self.before_changes.as_mut() {
            *shut |= std::mem::take(&mut self.results_borrowed);
        }
    }

    /// The panel stays open once the comparison is put away. Answers whether
    /// it would have been shut.
    fn keep_changes_panel(&mut self) -> bool {
        (self.before_changes.as_mut()).is_some_and(|(_, shut)| std::mem::take(shut))
    }

    pub fn show_tab(&mut self, tab: Tab) {
        self.tab = tab;
        if tab == Tab::Pages {
            self.reveal_thumb();
        }
    }

    /// How tall the thumbnail panel is: the row the sidebar shares with the
    /// document, less the tab strip above it. Everything that scrolls the
    /// column asks this rather than the viewport, or the foot of the last
    /// thumbnail is unreachable — see [`crate::sidebar::TABS`].
    pub fn thumb_panel(&self) -> f64 {
        (self.layout.viewport.height - crate::sidebar::TABS).max(1.0)
    }

    /// Lay the thumbnail column out for the panel as it stands.
    fn relay_column(&mut self) {
        let sizes: Vec<Size> = (0..self.layout.pages())
            .map(|index| self.layout.size_of(index))
            .collect();
        self.column = Column::new(&sizes, self.sidebar_width);
        self.thumb_scroll = self
            .thumb_scroll
            .clamp(0.0, self.column.max_scroll(self.thumb_panel()));
    }

    pub fn scroll_thumbs(&mut self, delta: f64) {
        let height = self.thumb_panel();
        self.thumb_scroll = (self.thumb_scroll + delta).clamp(0.0, self.column.max_scroll(height));
    }

    /// Bring the page the reader is on into the column, if it is not there
    /// already. See `Column::reveal`: doing nothing is most of the behaviour.
    fn reveal_thumb(&mut self) {
        if !self.sidebar_open || self.tab != Tab::Pages {
            return;
        }
        let height = self.thumb_panel();
        if let Some(to) = self
            .column
            .reveal(self.page() - 1, self.thumb_scroll, height)
        {
            self.thumb_scroll = to;
        }
    }

    /* --------------------------------------- moving through the document */

    /// Go to a page, one-based — what a row in either list does when it is
    /// clicked, and a *jump*: see [`Viewer::jump_to`].
    pub fn go_to_page(&mut self, page: usize) {
        self.jump_to(page, 0.0);
    }

    /// The row after this one, not the page: side by side, the page after
    /// the left one is on the same row, and "next" would go nowhere. A step, not
    /// a jump — it leaves no history behind.
    ///
    /// From the page at the top of the window, not [`Viewer::page`]'s probe a
    /// third of the way down: at a small zoom that probe is already a page or
    /// two ahead, and "next" would skip one while "previous" stood still.
    pub fn next_page(&mut self) {
        let at = self.layout.anchor(self.scroll_top).page;
        let row = self.layout.row_of(at - 1);
        let next = row.last().map_or(at + 1, |last| last + 2);
        // Past the last row there is only the rest of the last page, and
        // `scroll_target` clamping to its top would send the reader back up it.
        if next > self.pages() {
            self.scroll_to(self.layout.max_scroll());
            return;
        }
        self.go_to(Anchor {
            page: next,
            offset: 0.0,
        });
    }

    /// The row before this one; see [`Viewer::next_page`].
    pub fn previous_page(&mut self) {
        let row = self
            .layout
            .row_of(self.layout.anchor(self.scroll_top).page - 1);
        let previous = row.first().copied().unwrap_or(0).max(1);
        self.go_to(Anchor {
            page: previous,
            offset: 0.0,
        });
    }

    /// Land at a place in the document, turning the page first if that is
    /// what landing means here.
    ///
    /// **The one place the two scroll modes differ to a caller.** In
    /// continuous mode a page is somewhere to scroll to; in paged mode it is
    /// the only page laid out, so arriving is a relayout. Everything that
    /// moves the reader goes through this, so nothing else has to know which
    /// mode is on.
    pub fn go_to(&mut self, anchor: Anchor) {
        if self.layout.mode_now() == Mode::Paged {
            let page = anchor.page.clamp(1, self.pages().max(1));
            if page != self.layout.current {
                self.layout.current = page;
                self.layout.relayout();
                self.generation += 1;
                self.scroll_top = 0.0;
                self.reveal_thumb();
                // A page turn where both sides sit at the top of their page
                // does not move `scroll_top` at all, so the write cannot be
                // left to `scroll_to` — and the page is the whole of what
                // there is to remember in this mode.
                self.remember_place();
            }
        }
        let target = self.layout.scroll_target(anchor);
        self.scroll_to(target);
    }

    /// The start and the end of the document, which are not the same thing as
    /// the top and the bottom of what is laid out.
    pub fn to_start(&mut self) {
        let from = self.layout.anchor(self.scroll_top);
        match self.layout.mode_now() {
            Mode::Paged => self.go_to(Anchor {
                page: 1,
                offset: 0.0,
            }),
            Mode::Continuous => {
                self.scroll_to(0.0);
            }
        }
        self.note_jump(from);
    }

    pub fn to_end(&mut self) {
        let from = self.layout.anchor(self.scroll_top);
        match self.layout.mode_now() {
            Mode::Paged => {
                let last = self.pages().max(1);
                self.go_to(Anchor {
                    page: last,
                    offset: 0.0,
                });
                let bottom = self.layout.max_scroll();
                self.scroll_to(bottom);
            }
            Mode::Continuous if self.as_text() => self.go_to_end_of_text(),
            Mode::Continuous => {
                let bottom = self.layout.max_scroll();
                self.scroll_to(bottom);
            }
        }
        self.note_jump(from);
    }

    /// Whether there is nowhere left to scroll the page this way, which in
    /// paged mode is where a page turn begins.
    fn at_edge(&self, delta: f64) -> bool {
        if delta > 0.0 {
            self.scroll_top >= self.layout.max_scroll() - 1.0
        } else {
            self.scroll_top <= 1.0
        }
    }

    /// The same, asked by a wheel: one flick is a stream of events and the
    /// page is turned by the first of them. See [`TURN_GAP`].
    pub fn wheel_nudge(&mut self, delta: f64) {
        if self.layout.mode_now() == Mode::Paged
            && self.at_edge(delta)
            && self.turned_at.is_some_and(|then| since(then) < TURN_GAP)
        {
            return;
        }
        self.nudge(delta);
    }

    /// Move by a distance, and turn the page when there is nowhere left to
    /// move. One function, because a key and a wheel ask the same question.
    ///
    /// In paged mode the strip holds one page, so a page that fits cannot be
    /// scrolled and a taller one stops at its own bottom edge — either way the
    /// reader pushes and nothing happens, which is the gesture everybody tries
    /// first.
    pub fn nudge(&mut self, delta: f64) {
        if self.layout.mode_now() == Mode::Continuous || delta == 0.0 {
            let to = self.scroll_by(delta);
            self.scroll_to(to);
            return;
        }
        if !self.at_edge(delta) {
            let to = self.scroll_by(delta);
            self.scroll_to(to);
            return;
        }
        let page = self.layout.current;
        let next = if delta > 0.0 {
            self.layout
                .row_of(page - 1)
                .last()
                .copied()
                .unwrap_or(page - 1)
                + 2
        } else {
            // The first of this row, counted from nought, is the number of
            // the page before it — and nought is "there is none". After a jump
            // `current` is as often the right-hand page, and the page before
            // *that* is the same spread.
            self.layout.row_of(page - 1).first().copied().unwrap_or(0)
        };
        if next < 1 || next > self.pages() {
            return;
        }
        self.turned_at = Some(crate::emit::now());
        self.go_to(Anchor {
            page: next,
            offset: 0.0,
        });
        // Backwards is the *bottom* of the page arrived at, because that is
        // where the reader was reading: turning back to the top of the
        // previous page skips everything they were about to re-read.
        if delta < 0.0 {
            let bottom = self.layout.max_scroll();
            self.scroll_to(bottom);
        }
    }

    /// One page at a time, or continuous.
    ///
    /// A setting and nothing else — there is no shortcut and no chip, which
    /// is the brief's own instruction: continuous is a strong default and a
    /// key that leaves it by accident is the failure it names. See [`Mode`].
    ///
    /// **The choice is written even when this window already shows it.**
    /// Every window keeps its own layout over one settings table, so another
    /// window may have written the other mode since, and the reader's choice
    /// here is the one the next launch should open in.
    pub fn set_scroll_mode(&mut self, mode: Mode) {
        self.store.set(vec![(
            "scroll_mode".into(),
            json!(match mode {
                Mode::Paged => "paged",
                Mode::Continuous => "continuous",
            }),
        )]);
        if mode == self.layout.mode {
            return;
        }
        let here = self.layout.anchor(self.scroll_top);
        self.layout.mode = mode;
        self.layout.current = here.page;
        self.layout.relayout();
        self.scroll_top = self.layout.scroll_target(here);
        self.relaid_at = self.scroll_top;
        self.generation += 1;
    }

    /* ------------------------------------------------------ where you were */

    /// Go somewhere the reader asked to go, remembering where they were.
    ///
    /// The citation on page 12 that lands on page 190 is what the history
    /// exists for; the twenty keystrokes of scrolling that reached page 12 are
    /// not. Home and End, `g g` and `G`, and a search's first move are jumps
    /// too: see [`Viewer::note_jump`].
    ///
    /// `offset` is as the document states it, down the page's own height;
    /// see [`Layout::shown_down`].
    pub fn jump_to(&mut self, page: usize, offset: f64) -> bool {
        let from = self.layout.anchor(self.scroll_top);
        let to = page.clamp(1, self.pages().max(1));
        if self.unset(to) && offset != 0.0 {
            self.land_later(to, text::Landing::Down(offset));
        } else {
            let offset = self.layout.shown_down(to, offset);
            self.go_to(Anchor { page: to, offset });
        }
        self.note_jump(from)
    }

    /// The reader was at `from` and a jump has moved them: file `from` away
    /// to come back to. Answers whether it did. A jump that lands where the
    /// reader already was is not one — without that test, Home twice files
    /// the first page away as somewhere worth returning to. The two pages of
    /// a spread are one place, since both are on the screen.
    fn note_jump(&mut self, from: Anchor) -> bool {
        let to = self.layout.anchor(self.scroll_top);
        let row = |at: Anchor| self.layout.row_of(at.page.saturating_sub(1));
        if row(to) == row(from) && (to.offset - from.offset).abs() < 0.01 {
            return false;
        }
        self.past.push(self.been(from));
        if self.past.len() > HISTORY_LIMIT {
            self.past.remove(0);
        }
        // A jump made after stepping back throws away what was ahead, which
        // is what every back button does and what nobody is surprised by.
        self.future.clear();
        // The chip says the way back from a link; after any other jump the
        // way back is somewhere else. A link's [`Viewer::follow`] puts it up
        // again after this.
        self.back_offered = false;
        true
    }

    /// A place in the view that is on, for the way back to it.
    fn been(&self, at: Anchor) -> Been {
        match self.as_text() {
            true => Been {
                on_pages: self.layout.page_from_kept(self.layout.kept(at)),
                in_text: Some(at),
            },
            false => Been {
                on_pages: at,
                in_text: None,
            },
        }
    }

    fn return_to(&mut self, been: Been) {
        let on_pages = been.on_pages;
        match been.in_text.filter(|_| self.as_text()) {
            Some(at) => self.go_to(at),
            None if !self.as_text() => self.go_to(on_pages),
            // From the pages, and the text view is on now.
            None => {
                let printed = self.layout.page_kept(on_pages);
                match self.unset(printed.page) && printed.offset != 0.0 {
                    true => self.land_later(printed.page, text::Landing::Down(printed.offset)),
                    false => self.go_to(self.layout.from_kept(printed)),
                }
            }
        }
    }

    /// Back to where the last jump started, or forward again.
    ///
    /// `false` when there is nowhere to go, so that the caller can say so:
    /// silence at the end of the history is indistinguishable from a key that
    /// does not work.
    pub fn go_back(&mut self) -> bool {
        // Used, the chip is done: the next step back is not the link's.
        self.back_offered = false;
        let Some(place) = self.past.pop() else {
            return false;
        };
        self.future
            .push(self.been(self.layout.anchor(self.scroll_top)));
        self.return_to(place);
        true
    }

    /// What the chip over the document says, while there is somewhere to
    /// go back to and the reader got there by a link: ⌘[ is a key nobody
    /// finds, and a reference list is exactly where a reader wants to know
    /// the way back to the sentence that sent them.
    pub fn back_offer(&self) -> Option<String> {
        let place = self.past.last().filter(|_| self.back_offered)?;
        Some(format!("Back to page {}", self.label(place.on_pages.page)))
    }

    pub fn dismiss_back(&mut self) {
        self.back_offered = false;
    }

    pub fn go_forward(&mut self) -> bool {
        let Some(place) = self.future.pop() else {
            return false;
        };
        self.past
            .push(self.been(self.layout.anchor(self.scroll_top)));
        self.return_to(place);
        true
    }

    /* ------------------------------------------------------------- links */

    /// The links on a page, asked for once and kept. See [`Viewer::links`].
    ///
    /// **Read on a thread, not here.** Asking pdfium takes its one lock, and
    /// the render thread holds that for a whole page, so asking here would make
    /// the frame wait for whatever page is being drawn. Until the answer lands
    /// a page has no links, which is also what it has before it has been drawn.
    pub fn links_on(&self, index: usize) -> Rc<Vec<Link>> {
        if let Some(known) = self.links.borrow().get(&index) {
            return known.clone();
        }
        self.ask_annotations(index);
        self.links.borrow().get(&index).cloned().unwrap_or_default()
    }

    /// Take up what the thread has read for a page: its links, its notes and
    /// its text. Returns whether the thread had read the page.
    fn take_annotations(&self, index: usize) -> bool {
        let arrived = self
            .annotations
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .arrived
            .remove(&index);
        let Some((links, notes, text, fields, pictures)) = arrived else {
            return false;
        };
        self.links.borrow_mut().insert(index, Rc::new(links));
        self.notes.borrow_mut().insert(index, Rc::new(notes));
        self.fields.borrow_mut().insert(index, Rc::new(fields));
        self.pictures.borrow_mut().insert(index, Rc::new(pictures));
        self.keep_text(index + 1, Rc::new(text));
        self.trim_annotations(index);
        true
    }

    /// Past [`ANNOTATED_KEPT`] pages, the pages furthest from the reader
    /// let go of their links, notes and fields, and they are read again
    /// when they are next shown. A page on screen is kept, and so is
    /// `taken`, the page just read, which may be off screen because a link's
    /// preview shows it.
    fn trim_annotations(&self, taken: usize) {
        let mut links = self.links.borrow_mut();
        if links.len() <= ANNOTATED_KEPT {
            return;
        }
        let mounted = self.mounted();
        let here = mounted.first().copied().unwrap_or(0);
        let mut far: Vec<usize> = (links.keys().copied())
            .filter(|index| *index != taken && !mounted.contains(index))
            .collect();
        far.sort_unstable_by_key(|index| std::cmp::Reverse(index.abs_diff(here)));
        far.truncate(links.len() - ANNOTATED_KEPT);
        let (mut notes, mut fields) = (self.notes.borrow_mut(), self.fields.borrow_mut());
        let mut pictures = self.pictures.borrow_mut();
        let mut held = self.annotations.lock().unwrap_or_else(|e| e.into_inner());
        for index in far {
            links.remove(&index);
            notes.remove(&index);
            fields.remove(&index);
            pictures.remove(&index);
            held.asked.remove(&index);
        }
    }

    /// Take up what the thread has read for a page, or ask it to read it:
    /// its links, its notes and its text.
    fn ask_annotations(&self, index: usize) {
        if self.take_annotations(index) {
            return;
        }
        let mut held = self.annotations.lock().unwrap_or_else(|e| e.into_inner());
        if !held.asked.insert(index) {
            return;
        }
        held.queue.push(index);
        // A drag through a long book asks for every page it passes, and each
        // costs three page loads: only the newest are kept. One dropped while
        // still mounted is asked for again by its next render.
        if held.queue.len() > ANNOTATIONS_QUEUED {
            let passed = held.queue.remove(0);
            held.asked.remove(&passed);
        }
        if held.running {
            return;
        }
        held.running = true;
        let epoch = held.epoch;
        drop(held);
        let (document, annotations, post) = (
            self.document.clone(),
            Arc::clone(&self.annotations),
            self.post.clone(),
        );
        let working = crate::stats::Writing::begin();
        std::thread::spawn(move || {
            let _working = working;
            loop {
                let index = {
                    let mut held = annotations.lock().unwrap_or_else(|e| e.into_inner());
                    // Another document, or another draft: its own thread
                    // answers for it.
                    if held.epoch != epoch {
                        return;
                    }
                    // Newest first: the page just scrolled to.
                    match held.queue.pop() {
                        Some(index) => index,
                        None => {
                            held.running = false;
                            return;
                        }
                    }
                };
                // A page that cannot be read has no links, notes or fields,
                // and the pages after it are still read.
                let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    (
                        document.links_of(index),
                        // A text box says its words on the page already,
                        // and a note with no words has nothing to show.
                        (document.notes_of(index).into_iter())
                            .filter(|note| !note.boxed && !note.text.is_empty())
                            .collect(),
                        document.text_of(index),
                        document.fields_of(index),
                        document.pictures_of(index),
                    )
                }))
                .unwrap_or_default();
                {
                    let mut held = annotations.lock().unwrap_or_else(|e| e.into_inner());
                    if held.epoch != epoch {
                        return;
                    }
                    // A page that scrolled away before its read landed is
                    // not taken up until it is shown again. Past the cap,
                    // one of those is dropped and read again when it is.
                    if held.arrived.len() >= ANNOTATIONS_QUEUED {
                        if let Some(&passed) = held.arrived.keys().next() {
                            held.arrived.remove(&passed);
                            held.asked.remove(&passed);
                        }
                    }
                    held.arrived.insert(index, read);
                }
                post.send(crate::emit::News {
                    event: Event::AnnotationsRead,
                    target: None,
                });
            }
        });
    }

    /// Every page's links and notes, forgotten: the document changed.
    fn forget_annotations(&mut self) {
        // The link card was made from a link of the document that has gone,
        // and the page it shows may not exist in the new one.
        self.glance = None;
        self.links.borrow_mut().clear();
        self.notes.borrow_mut().clear();
        self.fields.borrow_mut().clear();
        self.pictures.borrow_mut().clear();
        let mut held = self.annotations.lock().unwrap_or_else(|e| e.into_inner());
        *held = Annotations {
            epoch: held.epoch + 1,
            ..Annotations::default()
        };
    }

    /// The links on a mounted page, as rectangles in CSS pixels from the top
    /// left of its box — which is the space the page's own overlay is laid
    /// out in, and the same one [`Viewer::highlights`] answers in.
    pub fn link_areas(&self, page: usize) -> Vec<(Rect, Target)> {
        let Some(index) = page.checked_sub(1) else {
            return Vec::new();
        };
        if self.layout.box_of(index).is_none() {
            return Vec::new();
        }
        self.links_on(index)
            .iter()
            .flat_map(|link| {
                (self.layout.places_on(index, link.rect).into_iter())
                    .map(|area| (area, link.target.clone()))
            })
            .collect()
    }

    /// What a theme tints of each of those links, in the same pixels.
    fn link_tints(&self, page: usize) -> Vec<Rect> {
        let index = page - 1;
        (self.links_on(index).iter())
            .flat_map(|link| self.layout.places_on(index, link.tint))
            .collect()
    }

    /* ------------------------------------------------------ link previews */

    /// The pointer came onto a link. If the link leads into the document,
    /// the card showing where it leads goes up after [`Viewer::glance_after`], unless
    /// the pointer leaves first. `client` is where the pointer is.
    pub fn rest_on_link(
        &mut self,
        page: usize,
        at: usize,
        area: Rect,
        target: &Target,
        client: (f64, f64),
    ) {
        let &Target::Place { page: to, spot } = target else {
            return;
        };
        // A link under the card is out of sight, and the pointer is on the
        // card.
        if self.on_glance(client) {
            return;
        }
        // The pen passes over links without asking where they lead.
        if self.drawing.is_some() {
            return;
        }
        if !self.store.flag("show_link_previews") || to == 0 || to > self.document.pages() {
            return;
        }
        // Back on the link whose card is up, before the card went: it stays.
        if let Some(glance) = self.glance.as_mut().filter(|glance| {
            glance.page == page
                && glance.at == at
                && glance.shown
                && glance.scroll == self.scroll_top
        }) {
            glance.on_link = true;
            return;
        }
        // Reading the page's links loads it, which is what lets its space,
        // and so the spot on it, be known by the time the card goes up.
        self.ask_annotations(to - 1);
        self.glance_rests += 1;
        self.glance = Some(Glance {
            page,
            at,
            area,
            to,
            spot,
            shown: false,
            held: false,
            on_link: true,
            scroll: self.scroll_top,
            reference: None,
        });
        crate::emit::after(
            self.glance_after(),
            self.post.clone(),
            Event::GlanceDue(self.glance_rests),
        );
    }

    /// The reference with no link behind it under the pointer, if previews
    /// are on and the page's text has been read: its page, the reference,
    /// and its area in CSS pixels from the top left of the page's box. None
    /// under the card, where it is out of sight. Asked
    /// on every move of the pointer, so it never reads a page itself.
    pub fn reference_under(
        &self,
        client: (f64, f64),
    ) -> Option<(usize, crate::refs::Reference, Rect)> {
        if !self.store.flag("show_link_previews")
            || self.drawing.is_some()
            || self.on_glance(client)
        {
            return None;
        }
        let x = client.0 - self.panel_width() + self.scroll_left();
        let y = client.1 - self.chrome() + self.scroll_top;
        let (index, on_x, on_y) = self.layout.page_at_point(x, y)?;
        let (reference, area) = self.reference_at(index + 1, (on_x, on_y), false)?;
        Some((index + 1, reference, self.layout.place_on(index, area)))
    }

    /// The reference the card is for, as the page it is on and where it
    /// begins, and whether the pointer is still on it.
    pub fn glanced_reference(&self) -> Option<(usize, usize, bool)> {
        let glance = self.glance.as_ref()?;
        let reference = glance.reference.as_ref()?;
        Some((glance.page, reference.from, glance.on_link))
    }

    /// The pointer moved, and is on the reference `under`, or on none. A
    /// reference is rested on as a link is, and left as one is.
    pub fn hover_reference(&mut self, under: Option<(usize, crate::refs::Reference, Rect)>) {
        let Some((page, reference, area)) = under else {
            if let Some((page, _, true)) = self.glanced_reference() {
                self.leave_link(page, REFERENCE);
            }
            return;
        };
        if let Some(glance) = self.glance.as_mut().filter(|glance| {
            glance.page == page
                && glance
                    .reference
                    .as_ref()
                    .is_some_and(|it| it.from == reference.from)
                && glance.scroll == self.scroll_top
        }) {
            glance.on_link = true;
            return;
        }
        self.glance_rests += 1;
        self.glance = Some(Glance {
            page,
            at: REFERENCE,
            area,
            to: 0,
            spot: None,
            shown: false,
            held: false,
            on_link: true,
            scroll: self.scroll_top,
            reference: Some(Referred {
                from: reference.from,
                figure: reference.word == "Figure",
                line: None,
                looking: None,
            }),
        });
        crate::emit::after(
            self.glance_after(),
            self.post.clone(),
            Event::GlanceDue(self.glance_rests),
        );
    }

    /// The line a rested-on reference leads to has been looked for. The
    /// card goes up if it was found, and the rest ends if it was not.
    pub fn reference_glanced(&mut self) {
        let Some(glance) = self.glance.as_mut() else {
            return;
        };
        let Some(referred) = glance.reference.as_mut() else {
            return;
        };
        let Some(leads) = referred.looking.as_ref().and_then(|landing| landing.take()) else {
            return;
        };
        referred.looking = None;
        if let Ok(found) = leads {
            let edition = self.text_edition;
            let (read_in, led) = &mut self.references_led;
            if *read_in != edition {
                *read_in = edition;
                led.clear();
            }
            led.insert((glance.page, referred.from), found);
        }
        self.reference_led(leads);
    }

    /// The card for the reference rested on goes up where `leads` says, or
    /// the rest ends if it leads nowhere.
    fn reference_led(&mut self, leads: Leads) {
        let Some(glance) = self.glance.as_mut() else {
            return;
        };
        let Some(referred) = glance.reference.as_mut() else {
            return;
        };
        match leads {
            Ok(Some((page, line))) => {
                glance.to = page;
                referred.line = Some(line);
                glance.shown = true;
                // Its links are read with it, so that the card tints them.
                self.ask_annotations(page - 1);
            }
            _ => self.glance = None,
        }
    }

    /// How long the pointer rests on a link before its card goes up. A
    /// number written into the settings file by hand is held to the range
    /// the stepper in Settings offers.
    pub fn glance_after(&self) -> std::time::Duration {
        let (least, most) = Self::GLANCE_WAITS;
        std::time::Duration::from_millis(
            self.store.number("link_preview_after").clamp(least, most) as u64
        )
    }

    /// The shortest and longest wait before a link's card goes up, in
    /// milliseconds.
    pub const GLANCE_WAITS: (f64, f64) = (0.0, 2000.0);

    pub fn set_glance_after(&mut self, milliseconds: f64) {
        self.store
            .set(vec![("link_preview_after".into(), json!(milliseconds))]);
    }

    /// The pointer left a link. A card not yet up never comes. A card that
    /// is up stays for [`GLANCE_GRACE`], and longer if the pointer reaches
    /// it in that time.
    pub fn leave_link(&mut self, page: usize, at: usize) {
        let Some(glance) = self
            .glance
            .as_mut()
            .filter(|glance| glance.page == page && glance.at == at)
        else {
            return;
        };
        glance.on_link = false;
        if !glance.shown {
            self.glance = None;
            return;
        }
        self.arm_glance_grace();
    }

    /// The pointer left the card. The card stays for
    /// [`GLANCE_GRACE`], so that the pointer can go back to the link.
    pub fn leave_glance(&mut self) {
        let Some(glance) = &mut self.glance else {
            return;
        };
        glance.held = false;
        self.arm_glance_grace();
    }

    /// The card goes after [`GLANCE_GRACE`] unless the pointer is back on
    /// the card or the link by then. Only the timer armed last decides.
    fn arm_glance_grace(&mut self) {
        self.glance_leaves += 1;
        crate::emit::after(
            GLANCE_GRACE,
            self.post.clone(),
            Event::GlanceLeft(self.glance_leaves),
        );
    }

    /// Whether the timer armed as the pointer left the link or the card,
    /// the `leaves`th time it did, should take the card down: no later
    /// timer was armed, and the pointer is on neither the card nor the link.
    pub fn glance_abandoned(&self, leaves: u64) -> bool {
        leaves == self.glance_leaves
            && self
                .glance
                .as_ref()
                .is_some_and(|glance| !glance.held && !glance.on_link)
    }

    pub fn drop_glance(&mut self) {
        self.glance = None;
    }

    /// Whether the pointer at `client` has come onto the card or left it:
    /// `Some(true)` or `Some(false)` when that changes, `None` otherwise.
    pub fn glance_hold_changes(&self, client: (f64, f64)) -> Option<bool> {
        let held = self.glance.as_ref().filter(|glance| glance.shown)?.held;
        let on = self.on_glance(client);
        (on != held).then_some(on)
    }

    /// Whether `client` is on the card. The card lets presses through to the
    /// page under it, so it hears no pointer of its own, and its rectangle
    /// is what tells.
    fn on_glance(&self, client: (f64, f64)) -> bool {
        let Some(card) = self.glance_card() else {
            return false;
        };
        let x = client.0 - self.panel_width();
        let y = client.1 - self.chrome();
        x >= card.left
            && x <= card.left + card.width
            && y >= card.top
            && y <= card.top + card.height + GLANCE_STRIP
    }

    /// The pointer came onto the card, which keeps it up.
    pub fn hold_glance(&mut self) {
        if let Some(glance) = &mut self.glance {
            glance.held = true;
        }
    }

    /// A click on the card's strip goes where its link leads, as a click on
    /// the link does.
    pub fn follow_glance(&mut self) {
        if let Some(glance) = self.glance.take() {
            if let Some(Referred {
                line: Some(line),
                figure,
                ..
            }) = glance.reference
            {
                self.reveal_line(glance.to, line, figure);
                return;
            }
            self.follow(&Target::Place {
                page: glance.to,
                spot: glance.spot,
            });
        }
    }

    /// The card's own button: link previews stop, as the switch in Settings
    /// stops them, and the notice says where to turn them back on.
    pub fn stop_link_previews(&mut self) {
        self.set_flag("show_link_previews", false);
        self.glance = None;
        self.notice = "Link previews are off. Settings turns them back on under Reading.".into();
    }

    /// The window can no longer be seen, or, with `false`, can be seen
    /// again. A window hidden for [`crate::emit::HIDDEN_FOR`] lets its
    /// pages go, and draws them again when it is shown.
    pub fn hide(&mut self, hidden: bool) {
        if hidden == self.hidden.1 {
            return;
        }
        self.hidden.1 = hidden;
        if hidden {
            self.hidden.0 += 1;
            let event = Event::PutAway(self.hidden.0);
            crate::emit::after(crate::emit::HIDDEN_FOR, self.post.clone(), event);
        } else {
            self.put_away = false;
        }
    }

    /// Whether the window is still hidden as it was with this number.
    pub fn hidden_since(&self, times: u64) -> bool {
        self.hidden == (times, true)
    }

    /// Whether the timer armed by rest number `rests` should put the card
    /// up: the pointer is still on that link and has not been shown it yet.
    pub fn glance_waiting(&self, rests: u64) -> bool {
        rests == self.glance_rests
            && (self.glance.as_ref())
                .is_some_and(|glance| !glance.shown && glance.scroll == self.scroll_top)
    }

    /// The pointer has rested long enough. A link's card goes up; a
    /// reference's line is looked for first, and its card goes up once the
    /// line is found. See [`Viewer::reference_glanced`].
    pub fn show_glance(&mut self) {
        let Some(glance) = &self.glance else {
            return;
        };
        let Some(referred) = &glance.reference else {
            if let Some(glance) = &mut self.glance {
                glance.shown = true;
            }
            return;
        };
        if referred.looking.is_some() {
            return;
        }
        let (page, from) = (glance.page, referred.from);
        if self.references_led.0 == self.text_edition {
            if let Some(&found) = self.references_led.1.get(&(page, from)) {
                return self.reference_led(Ok(found));
            }
        }
        // The page was read when the pointer came onto the reference, and
        // is not read again here if it has been let go of since.
        let text = self.text_reading(page, false).unwrap_or_default();
        let Some(reference) = crate::refs::at(&text, from).filter(|it| it.from == from) else {
            self.glance = None;
            return;
        };
        let (landing, _) = self.look_up_line(page, &reference, Event::ReferenceGlanced);
        if let Some(referred) = self.glance.as_mut().and_then(|it| it.reference.as_mut()) {
            referred.looking = Some(landing);
        }
    }

    /// The card showing where the link under the pointer leads, if it is up.
    ///
    /// The card is as wide as the page the link is on, so that the page it
    /// shows is drawn at about the size the reader is reading at, and as
    /// tall as a third of the window. It shows the band of the page that
    /// begins a little above the place the link leads to, or the top of the
    /// page when the link names no place or the page has not been read yet.
    /// It goes under the link, or above it when there is no room below.
    pub fn glance_card(&self) -> Option<GlanceCard> {
        let glance = self
            .glance
            .as_ref()
            .filter(|glance| glance.shown && glance.to > 0 && glance.scroll == self.scroll_top)?;
        let from = self.layout.box_of(glance.page - 1)?;
        let index = glance.to - 1;
        let whole = self.layout.whole_size_of(index);
        let view = self.layout.view();
        let crop = view.crop.unwrap_or(crate::layout::Crop {
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
        });
        let viewport = self.layout.viewport;
        let width = from.width.min(viewport.width - 2.0 * GLANCE_GAP);
        let scale = width / (whole.width * crop.width);
        let tall = scale * whole.height * crop.height;
        let height = (viewport.height / 3.0).max(120.0).min(tall);
        let band = height / tall;
        let line = glance.reference.as_ref().and_then(|it| it.line);
        let down = match line {
            Some(line) => f64::from(self.layout.shown_fractions(index, line)[1]),
            None => glance
                .spot
                .and_then(|spot| self.document.place(glance.to, spot))
                .map_or(0.0, |down| match self.as_text() {
                    // The card shows the page as it is printed.
                    true => down,
                    false => self.layout.shown_down(glance.to, down),
                }),
        };
        let begins = (down - 0.1 * band).clamp(0.0, 1.0 - band);
        let link_top = from.top - self.scroll_top + glance.area.top;
        let below = link_top + glance.area.height + GLANCE_GAP;
        let whole = height + GLANCE_STRIP;
        let above = below + whole > viewport.height && link_top - GLANCE_GAP - whole >= 0.0;
        let top = if above {
            link_top - GLANCE_GAP - whole
        } else {
            below
        };
        let left = (from.left - self.scroll_left() + (from.width - width) / 2.0).clamp(
            GLANCE_GAP,
            (viewport.width - width - GLANCE_GAP).max(GLANCE_GAP),
        );
        Some(GlanceCard {
            rest: self.glance_rests,
            index,
            top,
            left,
            width,
            height,
            above,
            label: self.label(glance.to),
            links: self
                .links_on(index)
                .iter()
                .map(|link| {
                    let [left, top, right, bottom] = self.layout.shown_fractions(index, link.tint);
                    let in_band = |down: f32| (down - begins as f32) / band as f32;
                    [left, in_band(top), right, in_band(bottom)]
                })
                .collect(),
            view: crate::layout::View {
                rotation: view.rotation,
                crop: Some(crate::layout::Crop {
                    y: crop.y + begins * crop.height,
                    height: band * crop.height,
                    ..crop
                }),
            },
        })
    }

    /* ------------------------------------------------------------- notes */

    /// The notes on a page, asked for once and kept.
    pub fn notes_on(&self, index: usize) -> Rc<Vec<crate::render::Note>> {
        if let Some(known) = self.notes.borrow().get(&index) {
            return known.clone();
        }
        self.ask_annotations(index);
        self.notes.borrow().get(&index).cloned().unwrap_or_default()
    }

    /// The notes on a mounted page, placed in the same space as the links.
    pub fn note_areas(&self, page: usize) -> Vec<(Rect, crate::render::Note)> {
        let Some(index) = page.checked_sub(1) else {
            return Vec::new();
        };
        if self.layout.box_of(index).is_none() {
            return Vec::new();
        }
        self.notes_on(index)
            .iter()
            .map(|note| (self.place_note(index, note), note.clone()))
            .collect()
    }

    /// Where one note is. The icon of a sticky note is in the text view beside
    /// the line it is pinned to, since the picture of it is on the page.
    fn place_note(&self, index: usize, note: &crate::render::Note) -> Rect {
        let place = self.layout.place_on(index, note.rect);
        match note.icon && self.as_text() {
            true => Rect {
                left: -20.0,
                top: place.top,
                width: 16.0,
                height: 16.0,
            },
            false => place,
        }
    }

    /// **The lines a comment is about, placed as its page's notes are**: the
    /// quads of the highlight it is written on, or the foot of its area where
    /// it is on none of this reader's marks. What is underlined when the
    /// comment has no card beside the page.
    pub fn comment_lines(&self, page: usize, rect: Rect) -> Vec<Rect> {
        let Some(index) = page.checked_sub(1) else {
            return Vec::new();
        };
        let quads = match self.mark_of_note(page, rect) {
            Some((MarkKey::InFile(_, at), _)) => self
                .markup
                .iter()
                .find(|mark| mark.page == page && mark.index == at)
                .map(|mark| mark.quads.clone())
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        if quads.is_empty() {
            return vec![self.layout.place_on(index, rect)];
        }
        quads
            .into_iter()
            .flat_map(|quad| self.layout.places_on(index, quad))
            .collect()
    }

    /// Open one: its words in a card under it, on the page, as a comment's
    /// are beside the page. A press anywhere else or Escape puts it away.
    pub fn open_note(&mut self, page: usize, note: crate::render::Note) {
        // Words still owed to another note keep their card, alone.
        if !self.save_comment() {
            return;
        }
        self.note_open = Some((page, note));
    }

    /// The note whose card is open, while the note is still on its page as
    /// it was: the file may have been read again since, by an undo or a
    /// recompile, and the note gone from it.
    pub fn shown_note(&self) -> Option<&(usize, crate::render::Note)> {
        self.note_open.as_ref().filter(|(page, note)| {
            let Some(index) = page.checked_sub(1) else {
                return false;
            };
            (self.notes_on(index).iter()).any(|now| now.rect == note.rect && now.text == note.text)
        })
    }

    /// Puts the note's card away, and answers whether it was shown, so that
    /// Escape is not spent on a card nobody could see.
    pub fn close_note(&mut self) -> bool {
        let shown = self.shown_note().is_some();
        self.note_open = None;
        shown
    }

    /// What has been typed into the password field so far.
    ///
    /// Kept here because the field does not hold it: Blitz renders
    /// `type="password"` in the clear, so what is on screen is a row of
    /// bullets and this is the string they stand for. [`Reader`] keeps the two
    /// in step.
    pub fn type_password(&mut self, typed: &str) {
        if let Some(locked) = self.locked.as_mut() {
            locked.typed = typed.to_string();
        }
    }

    /// "Not now": the question is withdrawn and the reader is left with
    /// whatever they had — at launch, the start screen.
    ///
    /// **Declining is not answering with an empty password.** A reader who has
    /// decided not to open this document must not be asked again on the way
    /// out of the question.
    pub fn stop_unlocking(&mut self) -> bool {
        let Some(locked) = self.locked.take() else {
            return false;
        };
        crate::synctex::forget_for(&locked.path);
        // A comparison that waited for the document is not begun when it
        // opens later.
        self.swapping = None;
        // An empty window told the desk it shows the document it was asking
        // about; it shows nothing again.
        if self.empty() {
            self.frame.ask(Ask::Showing {
                path: String::new(),
                title: self.store.title().to_string(),
            });
        }
        true
    }

    /// The reader has answered. The document is opened with it on a thread,
    /// as [`Self::open_here`] opens one.
    pub fn unlock(&mut self) {
        let Some(locked) = self.locked.clone() else {
            return;
        };
        match locked.compares {
            Some(then) => self.unlock_compared(&locked.path, locked.typed, then),
            None => self.open_here_with(&locked.path, Some(&locked.typed)),
        }
    }

    /// What the document says about itself, in its own order — see
    /// [`crate::render::PageSource::details`]. The name and the file are the
    /// reader's rather than the document's, so they are added here.
    pub fn details(&self) -> Vec<(String, String)> {
        let mut rows = self.document.details();
        if !self.document.path().is_empty() {
            rows.push(("File".into(), self.document.path().to_string()));
        }
        rows
    }

    /* -------------------------------------------------- the theme editor */

    /// Begin a theme: a new one, or a copy of the one being worn.
    ///
    /// **The draft is installed as the live theme**, which is what makes the
    /// window around it the preview. A built-in keeping its own id would be
    /// overwritten on save, so a copy gets an empty id and `theme::save` mints
    /// one.
    pub fn begin_theme(&mut self, from: Option<crate::theme::Theme>) {
        let draft = match from {
            Some(theme) if theme.built_in => crate::theme::Theme {
                id: String::new(),
                name: crate::theme::Theme::free_name(
                    self.store.themes(),
                    &format!("{} copy", theme.name),
                ),
                built_in: false,
                ..theme
            },
            Some(theme) => theme,
            None => {
                let worn = self.store.theme().clone();
                // The selection follows the accent and the surround the
                // background unless they are chosen, and a new theme has not
                // chosen them.
                crate::theme::Theme {
                    id: String::new(),
                    name: crate::theme::Theme::free_name(self.store.themes(), "New theme"),
                    built_in: false,
                    selection_area: None,
                    selection_text: None,
                    surround: None,
                    bars: None,
                    ..worn
                }
            }
        };
        self.editing_from = Some(draft.clone());
        self.refused_on_close = None;
        self.editing = Some(draft);
        self.preview_draft();
    }

    /// Whether the draft differs from what is on disk. A theme with no id has
    /// never been saved, so it always does.
    pub fn draft_unsaved(&self) -> bool {
        match &self.editing {
            Some(draft) => draft.id.trim().is_empty() || self.editing_from.as_ref() != Some(draft),
            None => false,
        }
    }

    /// What is in the draft, worn without being remembered — `wear_for_now`,
    /// which is the same door the harness's theme override uses.
    pub fn preview_draft(&mut self) {
        let Some(draft) = self.editing.clone() else {
            return;
        };
        // **Without the draft that was previewed a keystroke ago.** A theme
        // that is not yet on disk has no id, so the search below would never
        // find the copy of it left by the last press of a key and would append
        // another — and a reader naming a theme Brownie would watch B, Br, Bro
        // and four more pile up in the theme list, all of them the same unsaved theme. An id
        // is what a saved theme has; nothing else belongs in that list.
        let mut themes: Vec<crate::theme::Theme> = self
            .store
            .themes()
            .iter()
            .filter(|theme| !theme.id.trim().is_empty())
            .cloned()
            .collect();
        // The draft stands in for the theme it is a version of, or is added
        // to the end when it is a new one.
        match themes
            .iter()
            .position(|theme| theme.id == draft.id && !draft.id.is_empty())
        {
            Some(at) => themes[at] = draft,
            None => themes.push(draft),
        }
        let at = themes.len() - 1;
        let at = self
            .editing
            .as_ref()
            .and_then(|draft| {
                themes
                    .iter()
                    .position(|theme| theme.id == draft.id && !draft.id.is_empty())
            })
            .unwrap_or(at);
        self.store.set_themes(themes);
        self.store.wear_for_now(at);
        self.chosen.set(self.store.palette());
        self.generation += 1;
    }

    /// Change one field of the draft and show it. The field's name is the
    /// theme file's own, which is what keeps this one function rather than
    /// seven.
    pub fn draft_set(&mut self, field: &str, value: String) {
        let Some(draft) = self.editing.as_mut() else {
            return;
        };
        let some = |value: String| (!value.trim().is_empty()).then_some(value);
        match field {
            "name" => draft.name = value,
            // These two have nothing to be derived from, so emptying one
            // keeps what it was.
            "text" | "background" if value.trim().is_empty() => return,
            "text" => draft.text = value,
            "background" => draft.background = value,
            "accent" => draft.accent = some(value),
            "link" => draft.link = some(value),
            "selection_area" => draft.selection_area = some(value),
            "selection_text" => draft.selection_text = some(value),
            "surround" => draft.surround = some(value),
            "bars" => draft.bars = some(value),
            _ => return,
        }
        self.preview_draft();
    }

    pub fn draft_recolor(&mut self, on: bool) {
        if let Some(draft) = self.editing.as_mut() {
            draft.recolor = on;
        }
        self.preview_draft();
    }

    /// Put the draft down and go back to what was on before it.
    pub fn cancel_theme(&mut self) {
        self.picking = None;
        // The themes as they were before the draft was previewed among them:
        // a new one taken out, an edited one put back as it was saved.
        let from = self.editing_from.take();
        self.editing = None;
        self.refused_on_close = None;
        let themes = self
            .store
            .themes()
            .iter()
            .filter(|theme| !theme.id.trim().is_empty())
            .map(|theme| match &from {
                Some(from) if from.id == theme.id => from.clone(),
                _ => theme.clone(),
            })
            .collect();
        self.took_themes(themes);
    }

    /// Write the draft to its file, wear it for real, and close the editor.
    pub fn save_theme(&mut self) {
        self.save_theme_and(false);
    }

    /// The same, and with `closing`, close the window once it is saved.
    fn save_theme_and(&mut self, closing: bool) {
        let Some(draft) = self.editing.clone() else {
            return;
        };
        let naming = self.theme_naming(&draft);
        let (dir, settings) = (
            self.store.themes_dir().to_path_buf(),
            self.store.dir().to_path_buf(),
        );
        let saving = self.on_disk(
            move || {
                let saved = save_theme_file(&dir, &settings, &draft, naming);
                (draft, saved, crate::theme::Theme::load_all(&dir))
            },
            move |viewer, (draft, saved, themes)| {
                viewer.saving_theme = false;
                match saved {
                    Ok(saved) => {
                        viewer.theme_saved(&draft, saved, themes);
                        if closing {
                            viewer.close_settings();
                        }
                    }
                    Err(said) if closing => {
                        viewer.notice =
                            format!("{said} Close Settings again to discard your changes.");
                        viewer.refused_on_close = Some(draft);
                    }
                    Err(said) => viewer.notice = said,
                }
            },
        );
        // A save refused because the last is still going leaves that one
        // in flight.
        if saving {
            self.saving_theme = true;
        }
    }

    /// The settings that name a theme: the theme worn and the two halves of
    /// the light and dark pair. A draft with no file yet is named by none.
    fn theme_naming(&self, draft: &crate::theme::Theme) -> Vec<String> {
        ["theme", "light_theme", "dark_theme"]
            .into_iter()
            .filter(|key| !draft.id.trim().is_empty() && self.store.text(key) == draft.id)
            .map(str::to_string)
            .collect()
    }

    fn theme_saved(
        &mut self,
        draft: &crate::theme::Theme,
        saved: crate::theme::Theme,
        themes: Vec<crate::theme::Theme>,
    ) {
        // **A theme that moved takes its references with it.** The file is
        // named for the theme, so renaming one renames the file — see
        // `theme::save` — and the two remembered halves of the light/dark
        // pair name themes by that id. Left alone, a renamed dark theme stops
        // being the dark theme.
        // The save already wrote them to disk; this is the table every
        // window reads.
        if saved.id != draft.id {
            let moving: Vec<(String, serde_json::Value)> = (self.theme_naming(draft).into_iter())
                .map(|key| (key, serde_json::json!(saved.id)))
                .collect();
            if !moving.is_empty() {
                self.store.set(moving);
            }
        }
        self.editing = None;
        self.editing_from = None;
        self.refused_on_close = None;
        self.took_themes(themes);
        self.wear_saved(&saved, "Saved");
    }

    /// Wear a theme just written, and say so.
    fn wear_saved(&mut self, saved: &crate::theme::Theme, done: &str) {
        let at = self
            .store
            .themes()
            .iter()
            .position(|theme| theme.id == saved.id);
        self.notice.clear();
        if let Some(at) = at {
            self.set_theme(at);
        }
        // Worn against the system, it holds only until the system switches,
        // and that is the half of the news they cannot see.
        let also = if self.notice.ends_with(UNTIL_THE_SYSTEM_SWITCHES) {
            format!(" {UNTIL_THE_SYSTEM_SWITCHES}")
        } else {
            String::new()
        };
        self.notice = format!("{done} {}.{also}", saved.name);
    }

    /// A theme file the reader chose, added to their own themes and worn.
    pub fn import_theme(&mut self, path: &str) {
        // Imported from the editor, the draft — saved, or the button would not
        // have been live — is put down so the imported theme can be worn.
        if self.editing.is_some() {
            self.cancel_theme();
        }
        let dir = self.store.themes_dir().to_path_buf();
        let path = path.to_string();
        self.on_disk(
            move || {
                let imported = std::fs::read_to_string(path)
                    .map_err(|e| e.to_string())
                    .and_then(|source| crate::theme::Theme::import(&dir, &source));
                (imported, crate::theme::Theme::load_all(&dir))
            },
            |viewer, (imported, themes)| match imported {
                Ok(theme) => {
                    viewer.took_themes(themes);
                    viewer.wear_saved(&theme, "Imported");
                }
                Err(said) => viewer.notice = said,
            },
        );
    }

    /// The theme being worn, written where the reader chose.
    pub fn export_theme(&mut self, path: &str) {
        let theme = self.store.theme().clone();
        let path = path.to_string();
        self.on_disk(
            move || {
                theme
                    .to_toml()
                    .and_then(|body| {
                        crate::atomic_write(std::path::Path::new(&path), body.as_bytes())
                    })
                    .map(|()| theme.name)
            },
            |viewer, exported| {
                viewer.notice = match exported {
                    Ok(name) => format!("Exported {name}."),
                    Err(said) => said,
                };
            },
        );
    }

    /// Ask whether to delete `theme`, in a window of its own.
    pub fn ask_delete_theme(&mut self, theme: crate::theme::Theme) {
        self.menu = None;
        self.asking = Some(Asking {
            title: format!("Delete {}?", theme.name),
            says: "This cannot be undone.".into(),
            other: Other::Keep("Keep it"),
            go: "Delete theme",
            of_document: false,
            then: Box::new(move |viewer| {
                viewer.begin_theme(Some(theme));
                viewer.delete_theme();
            }),
        });
    }

    /// "Cancel": nothing done, and the next attempt asks again.
    pub fn close_asking(&mut self) -> bool {
        self.asking.take().is_some()
    }

    /// Take down a question about the document, which a reload or another
    /// document makes stale.
    fn close_asking_of_document(&mut self) {
        if self.asking.as_ref().is_some_and(|asked| asked.of_document) {
            self.asking = None;
        }
    }

    /// The answer was yes.
    pub fn go_ahead(&mut self) {
        if let Some(asking) = self.asking.take() {
            (asking.then)(self);
        }
    }

    /// The answer was the other way to go ahead.
    pub fn go_also(&mut self) {
        if let Some(Other::Also(_, then)) = self.asking.take().map(|asking| asking.other) {
            then(self);
        }
    }

    /// Delete the theme being edited, which is only ever one that is on disk.
    pub fn delete_theme(&mut self) {
        let Some(draft) = self.editing.clone() else {
            return;
        };
        if draft.id.trim().is_empty() {
            self.cancel_theme();
            return;
        }
        let dir = self.store.themes_dir().to_path_buf();
        self.on_disk(
            move || {
                let deleted = crate::theme::Theme::delete(&dir, &draft.id);
                (draft, deleted, crate::theme::Theme::load_all(&dir))
            },
            |viewer, (draft, deleted, themes)| match deleted {
                Ok(()) => {
                    viewer.editing = None;
                    viewer.editing_from = None;
                    viewer.took_themes(themes);
                    let replacement = viewer.store.replacement_for(&draft).unwrap_or(0);
                    viewer.set_theme(replacement);
                    viewer.notice = format!("Deleted {}.", draft.name);
                }
                Err(said) => viewer.notice = said,
            },
        );
    }

    /// The themes as the directory now has them, and the chosen one worn.
    /// What every one of the five above ends with, because each has changed
    /// what is in it or what is worn.
    fn took_themes(&mut self, themes: Vec<crate::theme::Theme>) {
        self.store.set_themes(themes);
        // What the settings name, and not pinned for the run: a pinned theme
        // would never follow one chosen in another window.
        self.store.wear_chosen();
        self.chosen.set(self.store.palette());
        self.generation += 1;
    }

    /* ------------------------------------- details, and following a link */

    pub fn open_details(&mut self) {
        self.details_open = true;
        self.details_draft = self.given_details();
    }

    pub fn close_details(&mut self) -> bool {
        std::mem::take(&mut self.details_open)
    }

    /// The title, author and subject the document gives now.
    fn given_details(&self) -> crate::objects::Details {
        let rows = self.document.details();
        let row = |label: &str| {
            (rows.iter())
                .find(|(named, _)| named == label)
                .map_or_else(String::new, |(_, value)| value.trim().to_string())
        };
        crate::objects::Details {
            title: self.document.title().trim().to_string(),
            author: row("Author"),
            subject: row("Subject"),
            made_with: None,
        }
    }

    /// The details as they stand in the Information window. Spaces around
    /// one are not written, so they change nothing.
    fn typed_details(&self) -> crate::objects::Details {
        let mut draft = self.details_draft.clone();
        for field in [&mut draft.title, &mut draft.author, &mut draft.subject] {
            *field = field.trim().to_string();
        }
        draft
    }

    /// Whether the Information window has details typed in it that are not
    /// saved. A press beside the window then leaves it open, and
    /// [`Viewer::may_put_down`] asks before the document goes.
    pub fn details_unsaved(&self) -> bool {
        self.details_open && self.typed_details() != self.given_details()
    }

    /// A detail typed in the Information window: 0 is the title, 1 the
    /// author and 2 the subject.
    pub fn type_detail(&mut self, which: usize, typed: &str) {
        let draft = &mut self.details_draft;
        let field = match which {
            0 => &mut draft.title,
            1 => &mut draft.author,
            _ => &mut draft.subject,
        };
        *field = typed.to_string();
    }

    /// Why the document's details cannot be changed, in a sentence, or
    /// `None` when they can. No certification allows them to change.
    pub fn details_refused(&self) -> Option<String> {
        // Until the highlights are read, nothing is known about whether the
        // document can be changed.
        if !self.standing.into_file && self.markup_reading.is_some() {
            return Some(
                "This document is still being read. After that, its details can be changed \
                 here if the document allows it."
                    .into(),
            );
        }
        let why = if !self.standing.into_file {
            self.standing.refused.clone()
        } else if self.document.certified().is_some() {
            crate::markup::CERTIFIED_BY.to_string()
        } else {
            return None;
        };
        Some(match why.is_empty() {
            true => "The details of this document cannot be changed here.".into(),
            false => format!("{why}, so its details cannot be changed."),
        })
    }

    /// The Information window's Save: the details typed written into the
    /// document, and the window closed. Undo puts them back.
    pub fn save_details(&mut self) {
        let draft = self.typed_details();
        if draft == self.given_details() {
            self.close_details();
            return;
        }
        if let Some(said) = self.details_refused() {
            self.notice = said;
            return;
        }
        if self.busy() {
            return;
        }
        self.close_details();
        let typed = draft.clone();
        self.write_step(
            self.store.journal().to_vec(),
            move |path| crate::objects::write_details(path, &draft),
            move |viewer, written| {
                let undo = viewer.chord_for(Action::Undo);
                viewer.notice = match written {
                    Ok(()) => format!("Saved the details. {undo} puts them back."),
                    // The window comes back with what was typed in it.
                    Err(refused) => {
                        viewer.details_open = true;
                        viewer.details_draft = typed;
                        format!("{refused} Your words are still in the window.")
                    }
                };
            },
        );
    }

    /// Follow a link, and say what the window has to do about it.
    ///
    /// A place in this document is a jump and is done here. An address is not
    /// this struct's to open — there is no browser in a `Viewer` and none in
    /// the harness — so it is handed back, and one place decides what opening
    /// a link means.
    pub fn follow(&mut self, target: &Target) -> Option<String> {
        self.glance = None;
        match target {
            Target::Place { page, spot } => {
                // A link to where the reader already is files nothing away,
                // so the chip would offer the way back from an older jump.
                if self.land_on(*page, *spot) {
                    self.offer_back();
                }
                None
            }
            Target::Away(url) => match openable(url) {
                Some(url) => {
                    self.notice = format!("Opened {url}.");
                    Some(url)
                }
                // [`Away`] drops these, and the notice would say "Opened"
                // anyway.
                None => {
                    self.notice =
                        format!("{url} is not a web or mail address, so it was not opened.");
                    None
                }
            },
        }
    }

    /// Put up the chip that offers the way back from a jump just made.
    pub(super) fn offer_back(&mut self) {
        self.back_offered = true;
        self.back_offers += 1;
        // The chip just raised is not under the pointer yet. The last one may
        // have gone without the pointer leaving it.
        self.back_held = false;
    }

    /* --------------------------------------------------------- selecting */

    /// A page's text, asked for once and kept — see [`Viewer::texts`].
    /// One-based, like everything that says "page" in this file.
    ///
    /// A page on screen has usually been read already, on the thread that
    /// reads its links (see [`Viewer::ask_annotations`]), so a press on it
    /// does not wait for pdfium. Only a page whose read has not landed yet is
    /// read here, behind whatever page the renderer is drawing.
    pub fn text_on(&self, page: usize) -> Rc<PageText> {
        self.text_reading(page, true).unwrap_or_default()
    }

    /// The same, or with `wait` false, nothing when reading the page now
    /// would mean waiting for the renderer, as work done on every frame
    /// must not.
    pub(super) fn text_reading(&self, page: usize, wait: bool) -> Option<Rc<PageText>> {
        if let Some(known) = self.text_known(page) {
            return Some(known);
        }
        let index = page.checked_sub(1)?;
        let text = match wait {
            true => self.document.text_of(index),
            false => self.document.try_text_of(index)?,
        };
        let text = Rc::new(text);
        self.keep_text(page, text.clone());
        Some(text)
    }

    /// A page's text only if it has been read already, here or on the
    /// thread that reads links. The page is never read for it, so it costs
    /// nothing on every move of the pointer.
    pub(super) fn text_known(&self, page: usize) -> Option<Rc<PageText>> {
        let known = || {
            self.texts
                .borrow()
                .iter()
                .find(|(at, _)| *at == page)
                .map(|(_, text)| text.clone())
        };
        if let Some(known) = known() {
            return Some(known);
        }
        // Only what the thread has already read is taken. Asking it for the
        // page would read the text there a second time, after it is read here.
        self.take_annotations(page.checked_sub(1)?);
        known()
    }

    /// A page's text if it can be read without waiting for the renderer.
    /// Otherwise the thread that reads links reads it, and the window is
    /// drawn again when it has.
    pub(super) fn text_or_ask(&self, page: usize) -> Option<Rc<PageText>> {
        let text = self.text_reading(page, false);
        if text.is_none() {
            self.ask_text(page);
        }
        text
    }

    /// Have the thread that reads links read a page's text. The window is
    /// drawn again when it has.
    pub(super) fn ask_text(&self, page: usize) {
        let Some(index) = page.checked_sub(1) else {
            return;
        };
        // The thread has read this page before, and its text has since been
        // let go of, so it is asked again.
        if self.links.borrow().contains_key(&index) {
            let mut held = self.annotations.lock().unwrap_or_else(|e| e.into_inner());
            if !held.queue.contains(&index) {
                held.asked.remove(&index);
            }
        }
        self.ask_annotations(index);
    }

    /// Keep a page's text in [`Viewer::texts`], unless it is there already.
    fn keep_text(&self, page: usize, text: Rc<PageText>) {
        let mut held = self.texts.borrow_mut();
        if held.iter().any(|(at, _)| *at == page) {
            return;
        }
        held.push((page, text));
        // The oldest goes first, but not a page on screen while another can
        // go: at a small zoom more than `TEXT_CACHE` pages can be on screen,
        // and each would push out the next, which is then read again.
        // When every page held is on screen, none goes, so the cache grows
        // with the pages mounted, which `OVERSCAN` caps, and shrinks back
        // once they are fewer.
        if held.len() > TEXT_CACHE {
            let mounted = self.mounted();
            let shown = |at: &usize| mounted.contains(&(at - 1));
            while held.len() > TEXT_CACHE {
                let Some(oldest) = held.iter().position(|(at, _)| !shown(at)) else {
                    break;
                };
                held.remove(oldest);
            }
        }
        crate::stats::set(&crate::stats::TEXT_PAGES, held.len() as u64);
    }

    /// A point in the window, in CSS pixels from the top left of a page's
    /// box — where the page is drawn, less the panel, the toolbar and the
    /// scroll.
    pub fn on_page(&self, index: usize, client: (f64, f64)) -> Option<(f64, f64)> {
        let area = self.layout.box_of(index)?;
        Some((
            client.0 - self.panel_width() - area.left + self.scroll_left(),
            client.1 - self.chrome() - area.top + self.scroll_top,
        ))
    }

    /// The pointer went down on a page: where the sweep starts, and where the
    /// content is in the coordinates the pointer arrives in.
    ///
    /// `on` is the point within the page's own box, in CSS pixels from its top
    /// left, which is what the event carries; `client` is the same press said
    /// in the window's coordinates. The two together are the origin — see
    /// [`Viewer::sweep_from`].
    ///
    /// **A second press in the same place is a double click and takes the word
    /// under it, a third takes the line**, counted here rather than heard
    /// about: `dblclick` is a default action of `pointerup`, and a default
    /// action never runs over a custom widget. The numbers are Blitz's own, so
    /// a page and a text field in one window answer a double click alike.
    ///
    /// The unit is kept for the moves that follow: a mouse held still is not
    /// still, and the half-pixel twitch between the second press and its
    /// release arrives as a sweep, which would otherwise cut the word back to
    /// the letters before the pointer.
    pub fn begin_sweep(&mut self, page: usize, on: (f64, f64), client: (f64, f64)) {
        let Some(index) = page.checked_sub(1) else {
            return;
        };
        let Some(area) = self.layout.box_of(index) else {
            return;
        };
        // A comment being written is kept by a press elsewhere, before this
        // one puts away the mark and the passage it is written on.
        if !self.save_comment() {
            return;
        }
        self.sweep_from = Some((
            client.0 - on.0 - area.left,
            client.1 - on.1 - area.top + self.scroll_top,
        ));
        let count = match self.pressed {
            Some((when, x, y, count))
                if since(when) < DOUBLE_CLICK
                    && (x - client.0).abs() <= CLICK_SLOP
                    && (y - client.1).abs() <= CLICK_SLOP =>
            {
                count.saturating_add(1)
            }
            _ => 1,
        };
        self.pressed = Some((crate::emit::now(), client.0, client.1, count));
        // Where the press landed on the page, for [`Viewer::end_sweep`] to
        // ask what is under it when nothing was swept.
        self.pressed_on = Some((page, on.0, on.1));
        // A press anywhere puts away whatever the last one opened.
        self.mark_open = None;
        self.arming = None;
        let unit = match count {
            1 => Unit::Char,
            2 => Unit::Word,
            3 => Unit::Line,
            _ if self.store.text("fourth_click") == "sentence" => Unit::Sentence,
            _ => Unit::Paragraph,
        };
        self.sweep_left = false;
        self.sweep_unit(page, on, unit);
        // A new sweep is a new passage; the swatches offered for the last one
        // go with it.
        self.markup_at = None;
        self.area = None;
    }

    /// The pointer moved with the button down. A no-op outside a sweep, which
    /// is what lets this sit on the root and fire on every move in the window.
    pub fn sweep_to(&mut self, client: (f64, f64)) {
        let Some((left, top)) = self.sweep_from else {
            return;
        };
        let Some(mut sweep) = self.selection else {
            return;
        };
        self.sweep_at = client;
        // **A pointer that has not left the press is not sweeping**: the
        // twitch of a hand between a third press and its release would cross
        // into the next line and take two.
        if !self.sweep_left {
            if self.pressed.is_some_and(|(_, x, y, _)| {
                (x - client.0).abs() <= CLICK_SLOP && (y - client.1).abs() <= CLICK_SLOP
            }) {
                return;
            }
            self.sweep_left = true;
        }
        let x = client.0 - left;
        let y = client.1 - top + self.scroll_top;
        let Some((index, on_x, on_y)) = self.layout.page_at_point(x, y) else {
            return;
        };
        let head = self.spot_on(index, on_x, on_y);
        // Whole units, from the one the sweep began on: past its start the
        // selection runs back from the unit's end, otherwise on from its start.
        let (unit, from, to) = self.sweep_seed;
        let (before, after) = self.unit_at(index + 1, (on_x, on_y), unit);
        let (anchor, head) = if head < from {
            (
                to,
                Spot {
                    page: head.page,
                    index: before,
                },
            )
        } else {
            (
                from,
                Spot {
                    page: head.page,
                    index: after,
                },
            )
        };
        if head == sweep.head && anchor == sweep.anchor {
            return;
        }
        sweep.anchor = anchor;
        sweep.head = head;
        self.selection = Some(sweep);
    }

    /// How far to scroll this step of a sweep held against the top or bottom
    /// of the document — the further past the edge, the faster — or `None`
    /// when this roll is over.
    pub fn sweep_speed(&self, token: u64) -> Option<f64> {
        if self.sweep_roll != Some(token) || self.sweep_from.is_none() {
            return None;
        }
        let y = self.sweep_at.1;
        let (top, bottom) = (self.chrome() + SWEEP_EDGE, self.window_height - SWEEP_EDGE);
        let past = if y < top {
            y - top
        } else if y > bottom {
            y - bottom
        } else {
            return None;
        };
        Some((past * 0.8).clamp(-40.0, 40.0))
    }

    /// Start rolling if the sweep has reached an edge and is not rolling yet:
    /// the token of the clock to start, for [`Viewer::sweep_speed`].
    pub fn roll_sweep(&mut self) -> Option<u64> {
        if self.sweep_roll.is_some() {
            return None;
        }
        self.sweep_rolls += 1;
        self.sweep_roll = Some(self.sweep_rolls);
        if self.sweep_speed(self.sweep_rolls).is_none() {
            self.sweep_roll = None;
            return None;
        }
        self.sweep_roll
    }

    /// One step of it: the document moves, and the selection follows the
    /// pointer over what moved under it.
    pub fn roll(&mut self, down: f64) {
        let to = self.scroll_by(down);
        self.scroll_to(to);
        self.sweep_to(self.sweep_at);
    }

    /// The pointer let go. A sweep that covered nothing is a click, and a
    /// click puts the selection down rather than leaving a caret nobody can
    /// see blinking in a document nobody can type into.
    pub fn end_sweep(&mut self) {
        self.sweep_from = None;
        self.sweep_roll = None;
        if self.selection.is_some_and(|sweep| sweep.is_empty()) {
            self.selection = None;
        }
        // **A click on a mark is a question about that mark**, asked here
        // rather than on the press because a press is also where a sweep
        // begins — and an already-marked passage is exactly the one a reader
        // wants to copy. So the mark answers only when nothing was swept.
        if self.selection.is_none() {
            if let Some((page, x, y)) = self.pressed_on {
                self.mark_open = self.mark_under(page, x, y);
                self.close_comment();
                self.comment_menu = false;
            }
        }
        self.pressed_on = None;
    }

    /// The mark under a point on a page, if there is one, ready to be shown.
    ///
    /// Its menu opens at the pointer, under the line that was hit rather than
    /// under the first line of a mark that runs over three. See
    /// [`Viewer::mark_open`].
    fn mark_under(&self, page: usize, x: f64, y: f64) -> Option<(usize, Rect, MarkKey, String)> {
        let index = page.checked_sub(1)?;
        let placed = self.layout.box_of(index)?;
        // A mark inside a boxed area is the one meant, so areas are asked
        // last, and a highlight under a stroke of the pen before the stroke.
        let mut marks: Vec<_> = self
            .markup
            .iter()
            .filter(|mark| mark.page == page)
            .collect();
        marks.sort_by_key(|mark| match mark.style {
            crate::markup::Style::Area => 2,
            crate::markup::Style::Ink => 1,
            _ => 0,
        });
        marks.into_iter().find_map(|mark| {
            mark.quads
                .iter()
                .flat_map(|quad| self.layout.places_on(index, *quad))
                .find(|area| {
                    x >= area.left
                        && x <= area.left + area.width
                        && y >= area.top
                        && y <= area.top + area.height
                })
                .map(|area| {
                    let at = Rect {
                        left: placed.left + x,
                        top: placed.top + area.top,
                        width: 0.0,
                        height: area.height,
                    };
                    (
                        page,
                        at,
                        MarkKey::InFile(mark.page, mark.index),
                        mark.color.clone(),
                    )
                })
        })
    }

    /// The highlight a comment is written on, from the comment as the page's
    /// notes have it: the one on that page saying those words whose first line
    /// is inside the note's area.
    fn mark_of_note(&self, page: usize, rect: Rect) -> Option<(MarkKey, String)> {
        let note = self.notes_on(page.checked_sub(1)?);
        let said = note.iter().find(|note| note.rect == rect)?;
        self.markup
            .iter()
            .filter(|mark| mark.page == page && mark.note.trim() == said.text)
            .find(|mark| {
                mark.quads.first().is_some_and(|quad| {
                    let (x, y) = (quad.left + quad.width / 2.0, quad.top + quad.height / 2.0);
                    x >= rect.left
                        && x <= rect.left + rect.width
                        && y >= rect.top
                        && y <= rect.top + rect.height
                })
            })
            .map(|mark| (MarkKey::InFile(mark.page, mark.index), mark.color.clone()))
    }

    /// Put the mark's own popover away. `false` when it was not up, which is
    /// what lets Escape go on to the next thing it means — the same shape
    /// [`Viewer::close_markup`] has.
    pub fn close_mark(&mut self) -> bool {
        self.mark_open.take().is_some()
    }

    /// The button came up: whatever was being dragged is put down. `true` if
    /// something was, and then the release is not a click. A drag that began
    /// and ended on the same page would otherwise be a click on that page.
    pub fn let_go(&mut self) -> bool {
        let mut dragged = std::mem::take(&mut self.press_used)
            || self.dragging_bar()
            || self.pen_running()
            || self.resize_from.is_some()
            || self.organiser.as_ref().is_some_and(|o| o.drag.is_some())
            || self.signing.as_ref().is_some_and(|pad| pad.drawing);
        if self.dragging_bar() {
            self.drop_bar();
        }
        if self.pressed_on_sheet() {
            self.drop_sheets();
        }
        self.draw_done();
        self.pen_up();
        if self.resize_from.is_some() {
            self.finish_resize_sidebar();
        }
        if self.boxing() {
            self.end_area();
            dragged |= self.area.is_some();
        }
        if self.sweeping() {
            // A press that stayed within `CLICK_SLOP` is still a click.
            dragged |= self.sweep_left;
            self.end_sweep();
            // **A selection offers to mark it**, however it was made.
            // Letting go of a selection is the moment the reader is
            // looking at the passage, and ⌘⇧H alone is a feature nobody
            // finds. A setting, because a
            // reader who selects to copy has not asked to mark.
            if self.selection.is_some() && self.store.flag("offer_highlight_on_select") {
                self.open_markup();
            }
        }
        dragged
    }

    /// True while the pointer is down on a page.
    pub fn sweeping(&self) -> bool {
        self.sweep_from.is_some()
    }

    /// The unit under a point — the word a second click means, the line a
    /// third does, or the caret itself for a first.
    ///
    /// The anchor is left at the *start* of the unit and the head at its end,
    /// so a reader who goes on dragging extends from the word rather than from
    /// wherever inside it they happened to press.
    fn sweep_unit(&mut self, page: usize, on: (f64, f64), unit: Unit) {
        if page == 0 {
            return;
        }
        let (from, to) = self.unit_at(page, on, unit);
        let (anchor, head) = (Spot { page, index: from }, Spot { page, index: to });
        self.sweep_seed = (unit, anchor, head);
        self.selection = Some(Selection { anchor, head });
    }

    /// Where a caret goes for a point in a page's box.
    fn spot_on(&self, index: usize, on_x: f64, on_y: f64) -> Spot {
        let page = index + 1;
        let (index, _) = self.unit_at(page, (on_x, on_y), Unit::Char);
        Spot { page, index }
    }

    /// Everything on the page the reader is on, which is ⌘A.
    ///
    /// The *page* rather than the document: a reader who means the whole
    /// document means a file.
    pub fn select_page(&mut self) -> bool {
        let page = self.page();
        let text = self.swept_text(page);
        if text.is_empty() {
            self.notice = "There is no text on this page to select. \"Recognise text\" in the Document menu finds the words in a scan.".into();
            return false;
        }
        self.selection = Some(Selection {
            anchor: Spot { page, index: 0 },
            head: Spot {
                page,
                index: text.chars.len(),
            },
        });
        true
    }

    /// Put the selection down. `false` when there was none, so that whatever
    /// asked can go on to the next thing Escape means.
    pub fn clear_selection(&mut self) -> bool {
        self.sweep_from = None;
        self.markup_at = None;
        self.selection.take().is_some()
    }

    pub fn has_selection(&self) -> bool {
        self.selection.is_some_and(|sweep| !sweep.is_empty())
    }

    /// What is selected on one mounted page, as rectangles in CSS pixels from
    /// the top left of its box — the space [`Viewer::highlights`] and
    /// [`Viewer::link_areas`] answer in.
    /// The highlights on this page, in the page box's space: the ones in the
    /// file, and the one on its way. See [`Viewer::marking`].
    fn marking_areas(&self, page: usize) -> Vec<(Rect, crate::page::Ground, crate::page::Ground)> {
        let Some(index) = page.checked_sub(1) else {
            return Vec::new();
        };
        if self.layout.box_of(index).is_none() {
            return Vec::new();
        }
        // The marks in the file first, so the one on its way wins where the
        // two meet.
        let held = self
            .markup
            .iter()
            .filter(|mark| mark.page == page)
            .filter_map(|mark| {
                // A highlighter's strokes are over words as a highlight is.
                let style = match mark.nib {
                    Some(crate::markup::Nib::Highlighter) if self.as_text() => {
                        crate::markup::Style::Highlight
                    }
                    _ => mark.style,
                };
                let colour = Some(crate::page::Inked::read(style, &mark.color)?);
                Some((self.painted_on(index, mark), colour, colour))
            });
        let going = self
            .marking
            .iter()
            .filter(|(on, ..)| *on == page)
            // The line on its way under words is where the page has it, so
            // the text view shows it once it is in the file.
            .filter(|(.., from, to)| {
                !self.as_text() || to.or(*from).is_none_or(|mark| mark.highlight)
            })
            .map(|(_, quads, from, to)| {
                let areas = quads
                    .iter()
                    .flat_map(|quad| self.layout.places_on(index, *quad));
                (areas.collect(), *from, *to)
            });
        held.chain(going)
            .flat_map(|(areas, from, to)| {
                (areas as Vec<Rect>)
                    .into_iter()
                    .map(move |area| (area, from, to))
            })
            .collect()
    }

    /// Where a mark puts its colour on page `index`, placed as the page is.
    /// In the text view a line under words is under them where they are now. A
    /// box or a drawing by the pen is shown by [`Viewer::marked_around`].
    fn painted_on(&self, index: usize, mark: &crate::markup::Mark) -> Vec<Rect> {
        use crate::markup::{painted, Style};
        let place = |quads: Vec<Rect>| -> Vec<Rect> {
            (quads.into_iter())
                .flat_map(|quad| self.layout.places_on(index, quad))
                .collect()
        };
        match (self.as_text(), mark.style) {
            (false, _) => place(painted(mark.style, &mark.quads)),
            (true, Style::Ink) if mark.nib == Some(crate::markup::Nib::Highlighter) => {
                place(mark.quads.clone())
            }
            (true, Style::Area | Style::Ink) => Vec::new(),
            (true, _) => painted(mark.style, &place(mark.quads.clone())),
        }
    }

    /// The boxes and the pen's drawings on page `page` (one-based) that are
    /// over words, for the text view, where those words are in other lines: a
    /// box goes around their lines and a drawing gets a bar beside them. One on
    /// a picture alone is a part of the picture, and one on blank paper gets a
    /// bar at the line that is nearest to it.
    fn marked_around(&self, page: usize) -> Vec<Around> {
        use crate::markup::{Nib, Style};
        let index = page.saturating_sub(1);
        let Some(flow) = self.layout.flow(index) else {
            return Vec::new();
        };
        (self.markup.iter())
            .filter(|mark| mark.page == page && mark.nib != Some(Nib::Highlighter))
            .filter(|mark| matches!(mark.style, Style::Area | Style::Ink))
            .filter_map(|mark| {
                let on = mark.quads.iter().copied().reduce(Rect::around)?;
                // A line beside a paragraph or under it has no words on it.
                let beside = Rect {
                    left: on.left - 40.0,
                    top: on.top - 6.0,
                    width: on.width + 80.0,
                    height: on.height + 6.0,
                };
                let on_words = flow.words(on).into_iter().reduce(Rect::around);
                if on_words.is_none() && !flow.places(on).is_empty() {
                    return None;
                }
                let lines = on_words
                    .or_else(|| flow.words(beside).into_iter().reduce(Rect::around))
                    .or_else(|| {
                        let down = flow.down(on.top);
                        let away = |line: &Rect| (line.top - down).abs();
                        (flow.text_lines().map(|(_, line)| line))
                            .min_by(|a, b| away(a).total_cmp(&away(b)))
                    })?;
                Some(Around {
                    lines,
                    boxed: on_words.is_some() && mark.style == Style::Area,
                    key: MarkKey::InFile(mark.page, mark.index),
                    colour: mark.color.clone(),
                })
            })
            .collect()
    }

    /// Open the mark that a bar beside the lines stands for, at the bar.
    fn open_around(&mut self, page: usize, around: Around, at: (f64, f64)) {
        let Some(placed) = self.layout.box_of(page.saturating_sub(1)) else {
            return;
        };
        if self.pressed_to_dismiss || !self.save_comment() {
            return;
        }
        let area = Rect {
            left: at.0 - self.panel_width() + self.scroll_left(),
            top: placed.top + around.lines.top,
            width: 0.0,
            height: at.1 - self.chrome() + self.scroll_top - placed.top - around.lines.top,
        };
        self.open_mark(page, area, around.key, around.colour);
    }

    /// Where the selection lies on page `page` (one-based), placed as the
    /// page is. The sentence being read aloud is painted as the selection is,
    /// beside a selection made while it is read.
    pub fn selected_areas(&self, page: usize) -> Vec<Rect> {
        let Some(index) = page.checked_sub(1) else {
            return Vec::new();
        };
        if self.layout.box_of(index).is_none() {
            return Vec::new();
        }
        // A page of text that has not been set shows nothing yet.
        if self.unset(page) {
            return Vec::new();
        }
        let mut quads = Vec::new();
        if let Some(sweep) = (self.selection).filter(|sweep| sweep.pages().contains(&page)) {
            let text = self.swept_text(page);
            if let Some((from, to)) = sweep.range_on(page, text.chars.len()) {
                quads = text.quads(from, to);
            }
        }
        // Its runs, since it may go on in the next column.
        for aloud in self.aloud.iter().filter(|aloud| aloud.page == page) {
            let text = self.text_on(page);
            quads.extend((aloud.runs.iter()).flat_map(|&(from, to)| text.quads(from, to)));
        }
        (quads.into_iter())
            .flat_map(|quad| self.layout.places_on(index, quad))
            .collect()
    }

    /// The selection, when it is short enough to look up: three words at
    /// most, on one line.
    pub fn word_to_look_up(&self) -> Option<String> {
        // This is asked on every frame the popover is up. Three words span
        // two pages at most, so a long selection is given up on before any
        // of it is read. A page's text is nearly always kept already, since
        // the selection was made on it, and when it is not, it is read here
        // only if pdfium is free, so nothing waits for the renderer.
        let mut pages = self.selection?.pages();
        if pages.clone().count() > 2 || pages.any(|page| self.text_reading(page, false).is_none()) {
            return None;
        }
        let text = self.selected_as(true);
        let text = text.trim();
        let short = !text.is_empty() && text.split_whitespace().count() <= 3 && text.len() <= 60;
        short.then(|| text.to_string())
    }

    /// The selected words, in reading order, over as many pages as the sweep
    /// covers.
    pub fn selected_text(&self) -> String {
        self.selected_as(false)
    }

    /// The selection's words, as printed or as one line. See
    /// [`crate::select::quote_on_one_line`].
    fn selected_as(&self, one_line: bool) -> String {
        let Some(sweep) = self.selection else {
            return String::new();
        };
        let mut out = String::new();
        for page in sweep.pages() {
            let text = self.swept_text(page);
            let Some((from, to)) = sweep.range_on(page, text.chars.len()) else {
                continue;
            };
            let part = if one_line {
                crate::select::quote_on_one_line(&text, from, to)
            } else {
                crate::select::quote(&text, from, to)
            };
            if part.is_empty() {
                continue;
            }
            if one_line && !out.is_empty() && !out.ends_with('-') {
                out.push(' ');
            } else if !one_line && !out.is_empty() {
                // A page break is a paragraph break, which is what a reader
                // pasting two pages of a paper into their notes means by it.
                out.push('\n');
            }
            out.push_str(&part);
        }
        out
    }

    /// The selected words with where they came from, which is ⌘⇧C.
    ///
    /// Going back to find the page a quote was on is the constant tax of
    /// reading for work. The pages are the ones
    /// the selection has words on, not the one in the toolbar; the words are
    /// on one line, as a quotation in a sentence is.
    ///
    /// Returns the text to copy and the words for the notice line.
    pub fn quoted(&self) -> Option<(String, String)> {
        let sweep = self.selection?;
        let quoted = self.selected_as(true);
        if quoted.is_empty() {
            return None;
        }
        let name = self.store.title().to_string();
        // A sweep can end at the very start of the next page, which it then
        // has no words on.
        let mut worded = sweep.pages().filter(|&page| {
            sweep
                .range_on(page, self.swept_text(page).chars.len())
                .is_some_and(|(from, to)| from < to)
        });
        let first = worded.next()?;
        let last = worded.last().unwrap_or(first);
        let (first, last) = (self.label(first), self.label(last));
        let pages = if first == last {
            format!("p. {first}")
        } else {
            format!("pp. {first}–{last}")
        };
        let where_from = if name.is_empty() {
            pages
        } else {
            format!("{name}, {pages}")
        };
        Some((format!("“{quoted}” — {where_from}"), where_from))
    }

    /* ------------------------------------------------- what a page is called */

    /// Whether this document numbers its pages its own way.
    pub fn has_labels(&self) -> bool {
        !self.labels().is_empty()
    }

    /* ---------------------------------------------------- the toolbar peek */

    /// **With the toolbar away, the top edge of the window stands in for
    /// it.** A handle drops in when the pointer arrives at the edge and puts
    /// the bar back, and nothing is on screen until somebody reaches for it.
    /// Without this the only way back would be the key the notice names,
    /// which is a sentence that has to be read and remembered.
    ///
    /// The handle sits below the band the system reserves for itself rather
    /// than at the very top, in full screen and out of it alike — see
    /// [`PEEK_REACH`] — so there is one reach here and not two.
    ///
    /// **Presenting reaches for it too**, and finds the way out instead of
    /// the bar: otherwise a notice that goes after four seconds would be the
    /// only thing that says how to stop, and on Windows and Linux there is no
    /// title bar to leave by.
    pub fn reach_for_toolbar(&mut self, y: f64) {
        if self.toolbar_up() && !self.presenting {
            self.peek = false;
            return;
        }
        let reach = PEEK_REACH;
        if y <= reach {
            self.peek = true;
        } else if y > PEEK_KEEP {
            // Going away while it is being reached for is the one thing it
            // must not do, so it stays for a good way below where it appears.
            self.peek = false;
        }
    }

    /// Whether a move at this height would change anything, asked before the
    /// signal is written to: `onmousemove` fires on every move in the window
    /// and a write is a render. The same guard `resize_from` gets.
    pub fn peek_changes(&self, y: f64) -> bool {
        if self.toolbar_up() && !self.presenting {
            return self.peek;
        }
        let reach = PEEK_REACH;
        (y <= reach) != self.peek && (y <= reach || y > PEEK_KEEP)
    }

    pub fn peeking(&self) -> bool {
        self.peek
    }

    /* ------------------------------------------------------- the page pill */

    /// The reader scrolled: put the pill up, if there is any reason to.
    ///
    /// Two conditions: **only while the toolbar is away**, because with the
    /// bar up the number is already on screen, and only if the reader wants
    /// it. Returns the token of the flash, which the thread that takes it down
    /// carries.
    pub fn flash_pill(&mut self) -> Option<u64> {
        if !self.pill_wanted() {
            return None;
        }
        self.pill_up = true;
        Some(bump(&self.pill_token))
    }

    /// The pill already up: only its clock starts again.
    pub fn pill_again(&self) -> Option<u64> {
        (self.pill_up && self.pill_wanted()).then(|| bump(&self.pill_token))
    }

    pub fn pill_wanted(&self) -> bool {
        !(self.toolbar_up() || self.presenting || self.empty() || !self.page_pill())
    }

    /// Whether the scroll is where a relayout put it, rather than where the
    /// reader scrolled to.
    pub fn relaid(&self) -> bool {
        self.scroll_top == self.relaid_at
    }

    /// …and the end of that second, if nothing has happened since.
    pub fn unflash_pill(&mut self, token: u64) {
        if self.pill_token.get() == token {
            self.pill_up = false;
        }
    }

    /* --------------------------------------------- showing the scrollbar */

    /// The document moved: put the bar up. See [`Viewer::bar_shown`].
    ///
    /// Unconditional where [`Viewer::flash_pill`] has three conditions, and
    /// a token for the same reason: the thread that takes the bar down
    /// carries the number it was started for, so a scroll while it is up
    /// keeps it up rather than letting it go on the first one's clock.
    pub fn flash_bar(&mut self) -> u64 {
        self.bar_up = true;
        bump(&self.bar_token)
    }

    /// The bar already up: only its clock starts again.
    pub fn bar_again(&self) -> Option<u64> {
        self.bar_up.then(|| bump(&self.bar_token))
    }

    /// …and [`BAR_LASTS`] later, if nothing has moved since.
    pub fn unflash_bar(&mut self, token: u64) {
        if self.bar_token.get() == token {
            self.bar_up = false;
        }
    }

    /// Whether there is a bar on screen at all. A hand on it keeps it there
    /// however long the drag takes, which is the one gesture no timer should
    /// be able to interrupt.
    pub fn bar_shown(&self) -> bool {
        self.bar_up || self.dragging_bar()
    }

    /// **A hand on the scrollbar always gets the count, setting or no.** The
    /// setting is about scrolling — a message that appears of its own accord
    /// while somebody reads — and dragging a thumb through four hundred pages
    /// is the one gesture with nothing else on screen to say where it has
    /// arrived. That is why the setting is off by default: what it is there
    /// for is answered by the bar.
    pub fn pill_shown(&self) -> bool {
        // The page count is the document's, not the organiser's.
        self.pill_up || self.dragging_bar() && self.organiser.is_none()
    }

    /// What the pill says: the page, and how many there are. A document that
    /// numbers its own pages says both — "iii (3 of 400)" — because the label
    /// is what is printed on the page and the position is what says how far
    /// through it is.
    pub fn pill_text(&self) -> String {
        let (page, pages) = (self.page(), self.pages());
        if pages == 0 {
            return String::new();
        }
        if self.has_labels() {
            format!("{} ({page} of {pages})", self.label(page))
        } else {
            format!("{page} of {pages}")
        }
    }

    /// What to call a page, one-based, when showing it to a reader.
    pub fn label(&self, page: usize) -> String {
        match self.labels().get(page.wrapping_sub(1)) {
            Some(label) if !label.is_empty() => label.clone(),
            _ => page.to_string(),
        }
    }

    /// The page a reader means by what they typed.
    ///
    /// A label first, because that is what is printed on the page and what an
    /// index cites; the position second, so "page 7" still finds something in
    /// a document whose seventh page is called "vii", and so a page with a
    /// blank label is reachable at all.
    pub fn page_for_label(&self, text: &str) -> Option<usize> {
        let wanted = text.trim();
        if wanted.is_empty() {
            return None;
        }
        let folded = wanted.to_lowercase();
        if let Some(at) = self
            .labels()
            .iter()
            .position(|label| label.to_lowercase() == folded)
        {
            return Some(at + 1);
        }
        let number: usize = wanted.parse().ok()?;
        (number >= 1 && number <= self.pages()).then_some(number)
    }

    /// What stands after "of" in the toolbar, which is the number of pages
    /// unless the document numbers its own straight through.
    ///
    /// A journal offprint numbers its pages from where they fall in the issue,
    /// so the first of eighteen is printed 2669 — and the count beside it, read
    /// off the file rather than off the page, would make that "2669 of 18".
    /// The two halves have to be speaking about the same thing, and what the
    /// reader can see is the number on the paper, so the count follows it:
    /// "2669 of 2686".
    ///
    /// **Only where the labels are one ascending run of numbers**, which is
    /// what "numbers its own straight through" means and is the whole of the
    /// case this is for. A book whose front matter is i, ii, iii before a body
    /// that starts again at 1 has no last number to count to — its sixth page
    /// is called 3 — so that one says how many pages there are.
    pub fn pages_text(&self) -> String {
        let pages = self.pages();
        if pages == 0 {
            return "0".to_string();
        }
        straight_run(&self.label(1), &self.label(pages), pages).unwrap_or_else(|| pages.to_string())
    }

    /// What the readout would say under each numbering — "407 of 425" and
    /// "1 of 19" — for the menu that chooses between them.
    pub fn numbering_choices(&self) -> (String, String) {
        let (page, pages) = (self.page(), self.pages());
        let printed = match self.labels.get(page.wrapping_sub(1)) {
            Some(label) if !label.is_empty() => label.clone(),
            _ => page.to_string(),
        };
        let first = self.labels.first().cloned().unwrap_or_default();
        let last = self.labels.last().cloned().unwrap_or_default();
        let count = straight_run(&first, &last, pages).unwrap_or_else(|| pages.to_string());
        (
            format!("{printed} of {count}"),
            format!("{page} of {pages}"),
        )
    }

    /// What the field in the toolbar has in it.
    pub fn page_field(&self) -> String {
        if self.typing_page {
            self.page_typed.clone()
        } else {
            self.label(self.page())
        }
    }

    /// Put the reader in the page field, holding the page they are on with
    /// all of it selected; see [`Viewer::typing_page`].
    pub fn open_page_field(&mut self) {
        // Nothing to go to, and nowhere to type it: the bar's document half is
        // not there on an empty window, and presenting is where the whole bar
        // goes. Without the second the field would go into a state with no
        // field in it — `typing_page` true and nothing on screen holding the
        // keyboard — which takes an Escape to leave.
        if self.empty() || self.presenting {
            return;
        }
        // **There is nowhere to put the cursor when the toolbar is away**, so
        // the shortcut brings the bar in itself rather than making the reader
        // do that first — and only for as long as the field is in use. Unlike
        // the toolbar key this does not change the setting; committing or
        // abandoning the jump puts the bar back into hiding.
        if !self.toolbar {
            self.borrowed_toolbar = true;
            self.refit();
            self.generation += 1;
        }
        self.typing_page = true;
        self.page_typed = self.label(self.page());
        self.page_fresh = true;
    }

    /// Give the toolbar back, if the page field had borrowed it.
    ///
    /// Before the jump rather than after: `go_to_page` resolves a scroll offset
    /// against the window the document is about to have, and a bar that goes
    /// away afterwards leaves the reader a toolbar's height off.
    fn return_toolbar(&mut self) {
        if self.borrowed_toolbar {
            self.borrowed_toolbar = false;
            self.refit();
            self.generation += 1;
        }
    }

    /// The reader typed into the field: whatever is in it now.
    pub fn type_page(&mut self, text: &str) {
        self.typing_page = true;
        self.page_typed = text.to_string();
        self.page_fresh = false;
    }

    /// Go where the field says, or say that it says nowhere.
    ///
    /// Either way the field stops being typed in and goes back to naming the
    /// page the reader is on.
    pub fn commit_page(&mut self) {
        self.return_toolbar();
        let typed = std::mem::take(&mut self.page_typed);
        self.typing_page = false;
        // Nothing was typed: the field is holding the page it opened on, and
        // Enter on that means "never mind" rather than "go where I already
        // am" — which would otherwise put an entry in the history for a jump
        // that went nowhere.
        let untouched = std::mem::take(&mut self.page_fresh);
        if untouched || typed.trim().is_empty() {
            return;
        }
        if let Some(page) = self.page_for_label(&typed) {
            self.go_to_page(page);
            return;
        }
        // **A number past the end is the last page, not a complaint** — ⌘9 in
        // a browser with four tabs open — and one before the start, 0 or -1,
        // is the first. Only text that is neither a label nor a number is
        // worth a word: "xii" in a document numbered 1, 2, 3 is a reader
        // looking at the wrong book, and there is nowhere to clamp it to.
        if let Ok(number) = typed.trim().parse::<i64>() {
            if self.pages() > 0 {
                self.go_to_page(self.nearest_page(number));
            }
            return;
        }
        self.notice = format!("There is no page {} in this document.", typed.trim());
    }

    /// Where a number no page answers to goes: below every number the
    /// document uses, the first page; above them all, the last; and in a gap
    /// in its own numbering, the page numbered nearest. The gap is an offprint
    /// printed 357 onwards: 1 is still its first page by position, and 200 is
    /// before its start, not past the end of its fifteen pages.
    fn nearest_page(&self, number: i64) -> usize {
        let pages = self.pages();
        let numbered: Vec<(usize, i64)> = (1..=pages)
            .filter_map(|page| Some((page, self.label(page).parse().ok()?)))
            .collect();
        let numbers = || numbered.iter().map(|&(_, n)| n);
        if number < numbers().min().unwrap_or(1).min(1) {
            return 1;
        }
        if number > numbers().max().unwrap_or(0).max(pages as i64) {
            return pages;
        }
        numbered
            .iter()
            .min_by_key(|&&(_, n)| n.abs_diff(number))
            .map_or(1, |&(page, _)| page)
    }

    pub fn cancel_page(&mut self) {
        self.return_toolbar();
        self.typing_page = false;
        self.page_typed.clear();
        self.page_fresh = false;
    }

    /// What a mark on this page would be called: the section it falls in.
    ///
    /// A mark named for the chapter it sits in is worth a great deal more than
    /// one named "Page 214", and the outline has already been walked.
    pub fn section_for(&self, page: usize) -> String {
        crate::sidebar::heading_for(&self.headings, page, 1.0, None)
            .map(|at| self.headings[at].title.clone())
            .unwrap_or_default()
    }

    /// Put a pin in a page or take it out — the same gesture doing the same
    /// thing, which is what `toggle_mark` is.
    pub fn mark_page(&mut self, page: usize) {
        let title = self.section_for(page);
        let marked = self.store.toggle_mark(page, &title);
        let called = self.label(page);
        self.notice = if marked {
            format!("Bookmarked page {called}.")
        } else {
            format!("Took the bookmark off page {called}.")
        };
        // The panel opens on the pages when a document has no contents, and a
        // document with a mark in it has something to show there after all.
        // The rule is that narrow because taking the reader off the thumbnails
        // they were looking at, for a list they can see is there, is the panel
        // arguing.
        if marked && self.sidebar_open && self.tab == Tab::Pages && self.headings.is_empty() {
            self.tab = Tab::Contents;
        }
    }

    /* ------------------------------------------- zoom, fit and the theme */

    /// Relay out around a point in the window — the pointer, for a pinch or a
    /// ⌘-wheel — so that what is under it stays under it. Kept at the top
    /// edge, a formula pinched in the middle of the screen would slide to the
    /// bottom and off it. Anywhere outside the document is the top edge again.
    fn keeping_point(&mut self, at: Option<(f64, f64)>, change: impl FnOnce(&mut Layout)) {
        let viewport = self.layout.viewport;
        let inside = at
            .map(|(x, y)| (x - self.panel_width(), y - self.chrome()))
            .filter(|&(x, y)| {
                (0.0..=viewport.width).contains(&x) && (0.0..=viewport.height).contains(&y)
            });
        let Some((x, y)) = inside else {
            return self.keeping_place(change);
        };
        let anchor = self.layout.anchor(self.scroll_top + y);
        let across = (self.scroll_left() + x) / self.layout.content_width().max(1.0);
        change(&mut self.layout);
        self.layout.relayout();
        // Straight from the box rather than through `scroll_target`, which
        // lands on the space above a page and clamps before `y` comes off.
        let top = self
            .layout
            .box_of(anchor.page - 1)
            .map_or(0.0, |page| page.top + anchor.offset * page.height);
        self.scroll_top = (top - y).clamp(0.0, self.layout.max_scroll());
        let width = self.layout.content_width().max(1.0);
        self.across = (self.layout.max_scroll_x() > 0.0)
            .then(|| (across * width - x + viewport.width / 2.0) / width);
        self.relaid_at = self.scroll_top;
        self.generation += 1;
    }

    /// Relay out around the page the reader is on, which is what every change
    /// of fit, zoom or spread has to do.
    /// A new crop, keeping the line the reader was on.
    fn set_crop(&mut self, crop: Option<crate::layout::Crop>) {
        let anchor = self
            .layout
            .recropped(self.layout.anchor(self.scroll_top), crop);
        // The places Back and Forward go to are fractions of the page as it
        // is trimmed now, so they move with the reader's own place.
        for place in self.past.iter_mut().chain(&mut self.future) {
            place.on_pages = self.layout.page_recropped(place.on_pages, crop);
        }
        self.layout.crop = crop;
        self.layout.relayout();
        self.scroll_top = self.layout.scroll_target(anchor);
        self.relaid_at = self.scroll_top;
        self.generation += 1;
    }

    fn keeping_place(&mut self, change: impl FnOnce(&mut Layout)) {
        let anchor = self.layout.anchor(self.scroll_top);
        change(&mut self.layout);
        self.layout.relayout();
        self.scroll_top = self.layout.scroll_target(anchor);
        self.relaid_at = self.scroll_top;
        self.generation += 1;
    }

    pub fn set_fit(&mut self, fit: Fit) {
        // Choosing a fit mode ends a gesture too.
        self.end_zoom();
        self.keeping_place(|layout| layout.fit = fit);
        self.notice = match fit {
            Fit::Width => "Fit width".into(),
            Fit::Page => "Fit page".into(),
            Fit::Actual => format!("{:.0}%", self.layout.zoom * 100.0),
        };
        self.fit_before_pair = None;
        self.store.set(vec![
            ("fit_mode".into(), json!(name_of(fit))),
            ("spread_fitted".into(), json!(false)),
        ]);
    }

    /// Actual size: a zoom of 1. See [`Viewer::zoom`].
    pub fn actual_size(&mut self) {
        self.keeping_place(|layout| {
            layout.fit = Fit::Actual;
            layout.zoom = 1.0;
        });
        self.notice = "Actual size".into();
        self.fit_before_pair = None;
        self.store.set(vec![
            ("zoom".into(), json!(1.0)),
            ("spread_fitted".into(), json!(false)),
        ]);
    }

    pub fn zoom(&mut self, closer: bool) {
        // ⌘+ on the start screen, as a pinch there: see [`Viewer::zoom_by`].
        if self.empty() {
            return;
        }
        let current = self.zoom_now();
        let next = if closer {
            ZOOMS.iter().copied().find(|&step| step > current + 0.001)
        } else {
            ZOOMS
                .iter()
                .copied()
                .rev()
                .find(|&step| step < current - 0.001)
        };
        let Some(next) = next else { return };
        // Around the middle of the window, where the line being read is, as
        // a pinch is around the fingers: kept by its top edge, a line two
        // thirds down would go off the bottom at the second press.
        let middle = (
            self.panel_width() + self.layout.viewport.width / 2.0,
            self.chrome() + self.layout.viewport.height / 2.0,
        );
        // Lines nobody has moved sideways are still shown from their
        // beginning, and a page from its middle.
        let unmoved = self.across.is_none();
        let written = self.zoom_around(next, Some(middle));
        if unmoved {
            self.across = None;
        }
        self.store.set(written);
    }

    /// Take the margins off, or put them back.
    ///
    /// The switch is remembered and the measurement is not: the crop is a fact
    /// about a document rather than about the reader, so a run that opens a
    /// different document measures that one.
    ///
    /// **Left on when there is nothing to trim.** [`Viewer::trimmed`] is how
    /// the interface tells "off" from "on, and there was nothing there".
    pub fn set_trim(&mut self, on: bool) {
        self.trimming = on;
        self.store.set(vec![("trim_margins".into(), json!(on))]);
        // With no document open, there is nothing to measure or to say.
        if self.empty() {
            return;
        }
        if !on {
            self.set_crop(None);
            self.notice = "Margins put back.".into();
            return;
        }
        self.crop_asked = true;
        self.measure_crop();
    }

    pub fn trims_margins(&self) -> bool {
        self.trimming
    }

    /// Whether anything was actually found to trim.
    pub fn trimmed(&self) -> bool {
        self.layout.crop.is_some()
    }

    /// Measure the document and lay it out again against what was found.
    ///
    /// Measured on the page as the *document* has it and then turned to match
    /// the page as the reader has it, which is [`Layout::turn`]'s order:
    /// measuring after a rotation would draw eight pages sideways for an
    /// answer one transposition away from the one in hand.
    ///
    /// **Measured on a thread**: the sample is eight pages drawn through
    /// pdfium, which is a visible stall on a scan, and it is taken at every
    /// open and every rebuild. The answer comes back as `Event::CropMeasured` with
    /// the token it was asked under, and [`Viewer::measured`] lays it in.
    ///
    /// **The crop in force stays until the answer.** Cleared here, after the
    /// caller has laid the pages out under it, every box would keep the
    /// cropped shape while each page was drawn whole into it — stretched, with
    /// clicks and links in the wrong place — once per highlight written. A new
    /// document clears it before its pages are laid out: see
    /// [`Viewer::take_up`].
    fn measure_crop(&mut self) {
        self.crop_token += 1;
        let (token, document, post) = (self.crop_token, self.document.clone(), self.post.clone());
        let working = crate::stats::Writing::begin();
        std::thread::spawn(move || {
            let _working = working;
            // A document that cannot be measured is shown untrimmed.
            let crop = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                crate::crop::measure(&document)
            }))
            .unwrap_or(None);
            // A document released for a write refuses to be drawn, so what
            // was measured is not its margins. The reopen measures again.
            if document.released() {
                return;
            }
            post.send(crate::emit::News {
                event: Event::CropMeasured(crop, token),
                target: None,
            });
        });
    }

    /// Go to heading `at` of the outline.
    pub fn go_to_heading(&mut self, at: usize) {
        let Some(heading) = self.headings.get(at) else {
            return;
        };
        let Some(page) = heading.page else { return };
        let spot = heading.spot;
        self.picked_heading = Some(at);
        self.land_on(page, spot);
    }

    /// Jump to `spot` on `page` (one-based): straight there if the page's
    /// space is known, and otherwise to the page's top, with the spot kept
    /// to land on once the page has been read — which bringing it into view
    /// does. Placing it here instead would load the page on this thread,
    /// behind whatever page is being drawn. See [`PageSource::place`].
    ///
    /// Answers whether the jump moved the reader, as [`Viewer::note_jump`]
    /// does.
    fn land_on(&mut self, page: usize, spot: Option<Pin>) -> bool {
        let placed = spot.map_or(Some(0.0), |spot| self.document.place(page, spot));
        let moved = self.jump_to(page, placed.unwrap_or(0.0));
        self.landing = spot.filter(|_| placed.is_none()).map(|spot| (page, spot));
        moved
    }

    /// A page's links and notes, read on their thread: the render that asked
    /// for them had none to show. Reading them loads the page, so a heading
    /// on it can now be placed, and so can a spot waiting to be landed on.
    pub fn annotations_read(&mut self) {
        self.generation += 1;
        self.place_headings();
        let Some((page, spot)) = self.landing else {
            return;
        };
        let Some(offset) = self.document.place(page, spot) else {
            return;
        };
        self.landing = None;
        // Only if the reader is still on that page, or beside it in a
        // spread: a scroll since was a decision, and pulling them back would
        // undo it.
        let on = self.layout.anchor(self.scroll_top).page;
        if self.layout.row_of(on - 1).contains(&(page - 1)) {
            if self.unset(page) {
                return self.land_later(page, text::Landing::Down(offset));
            }
            let offset = self.layout.shown_down(page, offset);
            self.go_to(Anchor { page, offset });
        }
    }

    /// Place every heading whose page's space has become known since. In
    /// place, not read anew: an encyclopedia's outline is twenty thousand
    /// rows, and this runs as every page comes into view.
    ///
    /// The outline is only written when a heading moves. The sidebar holds a
    /// copy of the `Rc` while the Contents tab shows, so writing to it copies
    /// every heading and makes the sidebar rebuild every row.
    fn place_headings(&mut self) {
        let placed: Vec<(usize, f64)> = self
            .headings
            .iter()
            .enumerate()
            .filter(|(_, heading)| heading.offset == 0.0)
            .filter_map(|(at, heading)| {
                Some((at, self.document.place(heading.page?, heading.spot?)?))
            })
            // A heading at the very top of its page is placed at 0, which is
            // where it already is: writing it again changes nothing.
            .filter(|&(_, offset)| offset != 0.0)
            .collect();
        if placed.is_empty() {
            return;
        }
        let headings = Rc::make_mut(&mut self.headings);
        for (at, offset) in placed {
            headings[at].offset = offset;
        }
    }

    /// The margins, measured: laid over the document if it is still the one
    /// they were measured off and the reader still wants them trimmed.
    pub fn measured(&mut self, crop: Option<crate::layout::Crop>, token: u64) {
        if token != self.crop_token || !self.trimming {
            return;
        }
        self.store
            .set_crop(crop.map(|crop| [crop.x, crop.y, crop.width, crop.height]));
        let crop = self.turned(crop);
        // **A hair's difference is no difference.** A recompile measures
        // again, off different sample pages when the draft changed length,
        // and a crop that moved by a point would re-key every page — each
        // blank until pdfium drew it again — and nudge the scale under the
        // reader.
        if let (Some(new), Some(old)) = (crop, self.layout.crop) {
            let near = |a: f64, b: f64| (a - b).abs() < 0.01;
            if near(new.x, old.x)
                && near(new.y, old.y)
                && near(new.width, old.width)
                && near(new.height, old.height)
            {
                return;
            }
        }
        self.set_crop(crop);
        if std::mem::take(&mut self.crop_asked) {
            self.notice = if self.trimmed() {
                "Margins trimmed.".into()
            } else {
                "There are no margins to trim on this document.".into()
            };
        }
    }

    /// A crop of the unturned page, turned as the reader has turned it.
    fn turned(&self, mut crop: Option<crate::layout::Crop>) -> Option<crate::layout::Crop> {
        for _ in 0..(self.layout.rotation / 90) % 4 {
            crop = crop.map(crate::layout::Crop::turned);
        }
        crop
    }

    /// The margins the library has for this document, turned to the page.
    fn remembered_crop(&self) -> Option<crate::layout::Crop> {
        self.turned(
            self.store
                .crop()
                .map(|[x, y, width, height]| crate::layout::Crop {
                    x,
                    y,
                    width,
                    height,
                }),
        )
    }

    /// Turn the document a quarter at a time.
    ///
    /// Nothing is written down: a rotation is a way of looking rather than a
    /// property of the file, as in Preview, Acrobat and Sumatra.
    ///
    /// **And no cache is thrown away.** Links, notes and markup are held in
    /// the page's own unturned points, and [`Layout::place_on`] does the
    /// turning where they are drawn.
    pub fn rotate(&mut self, quarter_turns: i32) {
        // On the start screen there is nothing to turn, and a turn kept by the
        // window would open the next document sideways.
        if self.empty() {
            return;
        }
        // The places Back and Forward go to are fractions of the page as it
        // is turned now. They are said of the upright page while it turns,
        // which keeps them unless the page is turned on its side, where
        // only the page is kept.
        for place in self.past.iter_mut().chain(&mut self.future) {
            place.on_pages = self.layout.kept(place.on_pages);
        }
        self.keeping_place(|layout| layout.turn(quarter_turns));
        for place in self.past.iter_mut().chain(&mut self.future) {
            place.on_pages = self.layout.from_kept(place.on_pages);
        }
        let what = match self.as_text() {
            true => "pictures",
            false => "pages",
        };
        self.set_text_anew();
        self.notice = match self.layout.rotation {
            0 => format!("The {what} are upright."),
            degrees => format!("The {what} are turned {degrees}°."),
        };
    }

    pub fn set_spread(&mut self, spread: Spread) {
        if spread != Spread::Single {
            self.last_pair = spread;
        }
        self.keeping_place(|layout| layout.spread = spread);
        // A spread's left page keeps its comments at the left.
        if self.window_width > 0.0 {
            self.resize(self.window_width, self.layout.viewport.height);
        }
        // Of a document shown as text, the pages are fitted once they are
        // back. See [`Viewer::begin_text`].
        let fitting = !self.as_text() && self.fit_the_pair();
        // Whether the fit is the pair's rather than the reader's, which is
        // what a window opening on this spread has to know: see
        // [`Viewer::fit_the_pair`]. Two to Cover keeps the pair's fit without
        // fitting again, and is still the pair's. Any fit or zoom the reader
        // then chooses says `false` again.
        if spread == Spread::Single {
            if let Some(fit) = self.fit_before_pair.take() {
                self.keeping_place(|layout| layout.fit = fit);
            }
        }
        let fitted = self.fit_before_pair.is_some() || (self.as_text() && spread != Spread::Single);
        self.store.set(vec![
            (
                "spread_mode".into(),
                json!(match spread {
                    Spread::Single => "single",
                    Spread::Two => "two",
                    Spread::Cover => "cover",
                }),
            ),
            ("spread_fitted".into(), json!(fitted)),
        ]);
        if fitting {
            self.notice = "The zoom is now fit width, to show both pages.".into();
        }
    }

    /// **Two across has to mean two on screen.** At a fixed zoom it does not:
    /// 175% is 175% whatever is beside it, so a spread at one would put two
    /// pages of a letter book across 2,870 pixels of a window half that wide,
    /// centred, and the reader would see the inner half of each: the single
    /// page they were looking at with a seam down it. So the pair is fitted to
    /// the width — **for the moment**: the zoom is a setting of its own, and a
    /// spread does not change another setting, so only that the fit is the
    /// pair's is written (`spread_fitted`). Back to one page across, the
    /// reader's own fit and zoom come back with it. Asked when a spread is
    /// chosen, and when a window opens on one that was fitted, not zoomed by
    /// the reader. Answers whether it fitted.
    ///
    /// Only out of actual size, because the two fit modes cannot overflow.
    pub fn fit_the_pair(&mut self) -> bool {
        if self.layout.spread == Spread::Single || self.layout.max_scroll_x() <= 0.0 {
            return false;
        }
        self.fit_before_pair.get_or_insert(self.layout.fit);
        self.keeping_place(|layout| layout.fit = Fit::Width);
        true
    }

    /// Wear the theme at `index` in the list, and remember it.
    /// Another window wore a theme; this one wears it too.
    pub fn theme_worn(&mut self) {
        if self.editing.is_some() && self.pane.is_some() {
            return;
        }
        let palette = self.store.palette();
        if self.chosen.get() != palette {
            self.chosen.set(palette);
            self.generation += 1;
        }
    }

    pub fn set_theme(&mut self, index: usize) {
        let worn = self.store.wear(index);
        self.show_worn(worn);
    }

    /// [`Viewer::set_theme`] for ⌘D and the system switching. See
    /// [`Store::wear_half`].
    fn set_theme_half(&mut self, index: usize) {
        let worn = self.store.wear_half(index);
        self.show_worn(worn);
    }

    fn show_worn(&mut self, worn: crate::store::Worn) {
        if worn.name.is_empty() {
            return;
        }
        // Every mounted page reads this on its next paint, and the next paint
        // is the frame this change causes; each is redrawn in place over the
        // texture it has. See the header of `page.rs`.
        self.chosen.set(self.store.palette());
        // Three things could be said and one line says one, in the order of
        // how much the reader needs to know: a colour the renderer cannot
        // read, then a switch that moved without being touched, then the name
        // of what is now being read in.
        self.notice = match (self.store.complaint.clone(), worn.overruled) {
            (Some(complaint), _) => complaint,
            (None, true) => format!("{}. {UNTIL_THE_SYSTEM_SWITCHES}", worn.name),
            (None, false) => worn.name,
        };
        // The system switching light and dark, or ⌘D, while a theme is being
        // edited changes what Cancel goes back to — not what is on screen,
        // which is the draft until the editor is done with it.
        if self.editing.is_some() && self.pane.is_some() {
            self.preview_draft();
        }
        self.generation += 1;
    }

    /// ⌘D, and the switch on the Appearance page.
    ///
    /// The theme moves to the other half of the pair the reader chose — see
    /// [`Store::other_half`]. ⌘D at noon is a reader wanting the dark theme
    /// *now*, and it holds until the machine next switches — see
    /// [`Store::wear`].
    pub fn toggle_dark(&mut self) {
        self.set_dark(!self.store.dark_now());
    }

    pub fn set_dark(&mut self, on: bool) {
        match self.store.other_half(on) {
            Some(index) => self.set_theme_half(index),
            // It takes deleting half the themes directory to reach this, and
            // saying nothing would read as a broken key.
            None => {
                self.notice = format!(
                    "There is no {} theme in your themes folder.",
                    if on { "dark" } else { "light" }
                );
            }
        }
    }

    /// The machine's light or dark, at startup and whenever it changes.
    ///
    /// At startup because the machine can have changed its mind while the app
    /// was shut. A window does not always answer, so `None` leaves the reader
    /// wearing what they chose. See [`Store::outside`].
    pub fn follow_system(&mut self, dark: Option<bool>) {
        self.store.set_outside(dark);
        if let Some(index) = self.store.following() {
            let worn = self.store.follow(index);
            self.show_worn(worn);
        }
    }

    /// The switch itself. Turning it on takes effect at once rather than at
    /// the machine's next change, because a switch that says "follow the
    /// system" and leaves a light theme up on a dark machine has not been
    /// believed by anybody.
    pub fn set_follow_system(&mut self, on: bool) {
        self.store
            .set(vec![("follow_system_theme".into(), serde_json::json!(on))]);
        if on {
            self.store.stop_overruling();
            if let Some(index) = self.store.following() {
                self.set_theme_half(index);
            }
        }
    }

    /* --------------------------------------------------- moving the view */

    /// The theme `by` places along the list, which wraps around at both ends.
    pub fn step_theme(&mut self, by: isize) {
        let count = self.store.themes().len().max(1) as isize;
        let at = (self.store.theme_index() as isize + by).rem_euclid(count);
        self.set_theme(at as usize);
    }

    /// How far the document is scrolled across, in CSS pixels — nothing at
    /// all unless it is wider than the window. See [`Viewer::across`].
    pub fn scroll_left(&self) -> f64 {
        let room = self.layout.max_scroll_x();
        if room <= 0.0 {
            return 0.0;
        }
        let window = self.layout.viewport.width;
        if let Some(across) = self.across {
            return (across * self.layout.content_width() - window / 2.0).clamp(0.0, room);
        }
        // Until the reader moves it, the middle of a page is shown, and the
        // beginning of lines that are longer than the window is wide.
        let text = (self.layout.boxes().first().copied().flatten())
            .filter(|text| self.as_text() && text.width + 2.0 * PAD_X > window);
        match text {
            Some(text) => (text.left - PAD_X).clamp(0.0, room),
            None => room / 2.0,
        }
    }

    /// Move the document across under the window, which is what a trackpad's
    /// other axis and ⇧-wheel ask for. A no-op when there is nothing to move,
    /// and it puts the middle back in the middle when there stops being: a
    /// reader who zooms out to a page that fits should not find it off to one
    /// side because of where they had panned to.
    pub fn pan(&mut self, delta: f64) {
        let room = self.layout.max_scroll_x();
        if room <= 0.0 {
            self.across = None;
            return;
        }
        if delta == 0.0 {
            return;
        }
        let to = (self.scroll_left() + delta).clamp(0.0, room);
        self.across = Some((to + self.layout.viewport.width / 2.0) / self.layout.content_width());
    }

    /// Bring a stretch of the content's width into view, centred, unless it
    /// already is.
    fn reveal_across(&mut self, from: f64, to: f64) {
        let shown = self.scroll_left();
        if self.layout.max_scroll_x() <= 0.0
            || (from >= shown && to <= shown + self.layout.viewport.width)
        {
            return;
        }
        self.across = Some((from + to) / 2.0 / self.layout.content_width());
    }

    /// Where the reader would end up, clamped, in CSS pixels.
    pub fn scroll_by(&self, delta: f64) -> f64 {
        (self.scroll_top + delta).clamp(0.0, self.layout.max_scroll())
    }

    /// Move the document under the window. The one place `scroll_top` changes.
    pub fn scroll_to(&mut self, top: f64) -> bool {
        // Counted before the clamp, because a wheel at the top of the document
        // is still a scroll: the pill flashes for the gesture, not for the
        // offset. See [`Viewer::scroll_gesture`].
        self.scrolls = self.scrolls.wrapping_add(1);
        self.relaid_at = f64::NAN;
        let to = top.clamp(0.0, self.layout.max_scroll());
        if (to - self.scroll_top).abs() < 0.01 {
            return false;
        }
        self.scroll_top = to;
        // The link the card is for has moved from under the pointer, so the
        // card goes, and does not come back when the document is scrolled
        // back to where it was.
        self.glance = None;
        // The column follows the document, and only when it has to — see
        // `Column::reveal`.
        self.reveal_thumb();
        self.remember_place();
        true
    }

    /// Note where the reader is, for the next run.
    ///
    /// Called from the two places the reader actually moves — this one, and a
    /// page turned in paged mode, which does not go past [`Viewer::scroll_to`]
    /// when both sides of the turn sit at the top of their page. Costs a
    /// channel send: the disk is the scribe's. See [`Store::remember`].
    fn remember_place(&self) {
        // Not while the last run's place is still waiting for a window to be
        // put back in: the relayouts on the way to the first frame would
        // record page one over the place being restored.
        if self.place.is_some() {
            return;
        }
        self.write_place();
    }

    /// Hand the reader's place to the scribe: the page and how far down it,
    /// and in the text view the character at the top of the window too.
    fn write_place(&self) {
        let at = self.layout.anchor(self.scroll_top);
        // A page that has not been set yet has no character to name, and the
        // place that waits for it is the one to keep.
        if self.unset(at.page) && self.text_lands_on(at.page) {
            return;
        }
        let (at, text) = match self.as_text().then(|| self.spot_at_top()) {
            Some((page, character)) if page != at.page => {
                (Anchor { page, offset: 0.0 }, Some(character))
            }
            Some((_, character)) => (at, Some(character)),
            None => (at, None),
        };
        let label = self.label(at.page);
        self.store.remember(self.layout.kept(at), label, text);
    }

    /// Go to a place as the library keeps it: in the text view to the
    /// character it names, if the document was last read as text.
    fn go_to_kept(&mut self, place: Anchor) {
        match self.store.as_text().filter(|_| self.as_text()) {
            Some(character) => self.go_to_character(place.page, character),
            None => self.go_to(self.layout.from_kept(place)),
        }
    }

    /* --------------------------------------------------------- the scrollbar

    The one piece of the platform's scrolling this reader had to build for
    itself. `overflow: scroll` is not what moves this document — see the note
    at the top of this file — so there is no scrollbar to inherit, and a
    reader nine hundred pages into a book had nothing on screen saying so.

    It is drawn over the document rather than beside it: a column that took
    twelve pixels of layout would move the page off centre every time a
    document became long enough to need one. */

    /// The thumb: where it starts and how tall it is, in the viewer's own
    /// pixels. `None` when the document fits, which is when there is nothing
    /// to draw.
    ///
    /// The floor is the whole of what makes it usable in a long book: the
    /// honest height for one page of four hundred is two pixels, which is not
    /// something a pointer can catch.
    pub fn bar_thumb(&self) -> Option<(f64, f64)> {
        let Rolled {
            room,
            track,
            content,
            at,
            ..
        } = self.rolled();
        if room <= 0.5 || track <= MIN_THUMB {
            return None;
        }
        let thumb = (track * track / content.max(1.0)).clamp(MIN_THUMB, track);
        let top = (at / room) * (track - thumb);
        Some((top.clamp(0.0, track - thumb), thumb))
    }

    /// What the scrollbar moves: the organiser's grid while it is open, and
    /// the document otherwise.
    fn rolled(&self) -> Rolled {
        match self.organiser.as_ref() {
            Some(organiser) => Rolled {
                room: organiser.max_scroll(),
                track: organiser.height,
                content: organiser.grid.total,
                at: organiser.scroll,
                above: crate::organiser::BAR,
            },
            None => Rolled {
                room: self.layout.max_scroll(),
                track: self.layout.viewport.height,
                content: self.layout.content_height(),
                at: self.scroll_top,
                above: self.chrome(),
            },
        }
    }

    fn roll_to(&mut self, to: f64) {
        match self.organiser.as_mut() {
            Some(organiser) => organiser.scroll_by(to - organiser.scroll),
            None => _ = self.scroll_to(to),
        }
    }

    /// The bar was pressed at this `client_y`.
    ///
    /// One handler for both gestures the bar has: on the thumb it is a drag,
    /// anywhere else it is a jump — the thumb comes to the pointer and the
    /// drag begins from there, which is what every scrollbar built since the
    /// mouse wheel does and is one branch rather than two handlers.
    pub fn press_bar(&mut self, client_y: f64) {
        let Some((top, thumb)) = self.bar_thumb() else {
            return;
        };
        let rolled = self.rolled();
        let y = client_y - rolled.above;
        if !(top..top + thumb).contains(&y) {
            let track = rolled.track - thumb;
            if track > 0.0 {
                self.roll_to((y - thumb / 2.0) / track * rolled.room);
            }
        }
        self.bar_from = Some((client_y, self.rolled().at));
    }

    /// The pointer has moved to `client_y`. A no-op outside a drag, which is
    /// what lets this hang off the root's `onmousemove` — `drag_sidebar`'s
    /// reason, and the same guard.
    pub fn drag_bar(&mut self, client_y: f64) {
        let Some((from, was)) = self.bar_from else {
            return;
        };
        let Some((_, thumb)) = self.bar_thumb() else {
            return;
        };
        let rolled = self.rolled();
        let track = rolled.track - thumb;
        if track <= 0.0 {
            return;
        }
        self.roll_to(was + (client_y - from) * rolled.room / track);
    }

    pub fn drop_bar(&mut self) {
        self.bar_from = None;
    }

    /// Whether the reader is on the bar right now. The page count follows it
    /// while they are, whatever the setting says — see [`Viewer::pill_shown`].
    pub fn dragging_bar(&self) -> bool {
        self.bar_from.is_some()
    }

    /* -------------------------------------------------- the stationary scroll

    The middle button drops an anchor in the page and the document runs under
    it, the faster the further the pointer is carried from it. Firefox's
    gesture, down to the curve in [`still_speed`] and to the dead zone around
    the anchor, because half of what makes it good is that it is already in
    the reader's fingers.

    Nothing about it is a setting. It answers to a button nothing else in this
    reader uses, it says what it is doing with a marker on screen, and every
    press, key and wheel ends it — so there is nothing for a reader who does
    not want it to turn off. */

    /// The middle button went down at `at`, in the window's own coordinates.
    ///
    /// Pressed again while one is running it puts the gesture away instead,
    /// which is the other half of what Firefox answers to. Returns the token
    /// of the run to be stepped, or `None` when the press ended one.
    pub fn hold_still(&mut self, at: (f64, f64)) -> Option<u64> {
        if self.press_spent() {
            self.stop_still();
            return None;
        }
        self.still_from = Some(at);
        self.still_at = at;
        // The press that starts the gesture puts away a handle that was
        // down. Moving the pointer then steers the page and never reaches
        // for the toolbar, since the root's `onmousemove` steers and stops.
        self.peek = false;
        self.still_token += 1;
        Some(self.still_token)
    }

    /// The pointer moved. A no-op outside the gesture, which is what lets this
    /// hang off the root's `onmousemove` — [`Viewer::drag_bar`]'s reason, and
    /// the same guard.
    pub fn steer_still(&mut self, at: (f64, f64)) {
        if self.still_from.is_some() {
            self.still_at = at;
        }
    }

    pub fn stop_still(&mut self) {
        self.still_from = None;
        self.glide = false;
    }

    /// Whether one is running, or the page is scrolling by itself.
    pub fn scrolling_still(&self) -> bool {
        self.still_from.is_some() || self.glide
    }

    /// Whether the press under way is spent on ending the stationary scroll
    /// or the page scrolling by itself, and does nothing else.
    fn press_spent(&self) -> bool {
        self.scrolling_still() || self.glide_stopped
    }

    /// Start the page scrolling by itself, from the View menu. It is never
    /// started by a key, and any press, key or wheel stops it, as they stop
    /// the stationary scroll. It stops by itself where the document ends.
    // ponytail: in paged mode it stops at the foot of the page, as the
    // stationary scroll does; turn the page there if paged readers want it.
    pub fn scroll_by_itself(&mut self) {
        self.close_menu();
        // Less than a pixel left is nothing left: the page would creep
        // that far and stop without a word.
        if self.scroll_by(1.0) < self.scroll_top + 1.0 {
            let paged = self.layout.mode_now() == Mode::Paged;
            self.notice = match (paged, self.layout.max_scroll() > 0.0) {
                (false, true) => {
                    "This is the end of the document, so there is nothing further to scroll."
                }
                (false, false) => "The page fits in the window, so there is nothing to scroll.",
                (true, true) => {
                    "This is the foot of the page. With one page at a time, scrolling by \
                     itself stays on the page."
                }
                (true, false) => {
                    "The page fits in the window. With one page at a time, scrolling by \
                     itself stays on the page."
                }
            }
            .into();
            return;
        }
        self.still_from = None;
        self.glide = true;
        self.still_token += 1;
        crate::emit::after(
            STILL_TICK,
            self.post.clone(),
            Event::StillTick(self.still_token),
        );
    }

    /// Where the marker is drawn — which is not quite where the button went
    /// down, at the edges of the window.
    ///
    /// **The whole of it is always on screen.** Pressed hard against the side
    /// of the window a circle centred on the pointer would be half a circle,
    /// and half a circle at the edge of the screen reads as a rendering
    /// fault rather than as a mark; so it is held back by its own radius and
    /// its edge comes to rest against the window's, which is what Firefox
    /// does. What the speed is measured from is still the press itself — see
    /// [`Viewer::still_speed`] — so the gesture does not move when the marker
    /// does.
    ///
    pub fn still_anchor(&self) -> Option<(f64, f64)> {
        let (x, y) = self.still_from?;
        let edge = STILL_MARK / 2.0;
        let top = self.chrome() + edge;
        Some((
            x.clamp(edge, (self.window_width - edge).max(edge)),
            y.clamp(top, (self.window_height - edge).max(top)),
        ))
    }

    /// Which ways the stationary scroll can move the document from here: up,
    /// down, left and right. Less than half a pixel left is nothing left.
    /// The marker shows a chevron for each, so a page that fits the window's
    /// width shows only up and down, and at the top of the document the
    /// upward one goes.
    pub fn still_ways(&self) -> Ways {
        let down = self.layout.max_scroll();
        let across = self.layout.max_scroll_x();
        let left = self.scroll_left();
        [
            self.scroll_top > 0.5,
            self.scroll_top < down - 0.5,
            left > 0.5,
            left < across - 0.5,
        ]
    }

    /// How far to move this step, across and down — or `None` when this run is
    /// over and the clock should stop re-arming itself.
    ///
    /// **Asked before anything is written**, because the gesture spends most
    /// of its life parked in the dead zone: a step that wrote the viewer to
    /// move it nothing would be a render sixty times a second for as long as
    /// the anchor is up. See the note on `use_effect` in `AGENTS.md`.
    pub fn still_speed(&self, token: u64) -> Option<(f64, f64)> {
        if self.glide && self.still_token == token {
            return Some((0.0, self.scroll_speed() * STILL_TICK.as_secs_f64()));
        }
        let from = self.still_from.filter(|_| self.still_token == token)?;
        let step = STILL_TICK.as_secs_f64() * 1000.0 / STILL_STEP;
        Some((
            still_speed(self.still_at.0 - from.0) * step,
            still_speed(self.still_at.1 - from.1) * step,
        ))
    }

    /// Whether [`Viewer::drift`] would change anything. Pressed against an
    /// edge, the stationary scroll steps without moving, and writing the
    /// viewer for that would be a render a frame. The page scrolling by
    /// itself is written at the end, which stops it.
    pub fn drift_moves(&self, across: f64, down: f64) -> bool {
        let room = self.layout.max_scroll_x();
        let pans = across != 0.0
            && match room > 0.0 {
                true => {
                    ((self.scroll_left() + across).clamp(0.0, room) - self.scroll_left()).abs()
                        >= 0.01
                }
                false => self.across.is_some(),
            };
        let scrolls =
            down != 0.0 && ((self.scroll_by(down) - self.scroll_top).abs() >= 0.01 || self.glide);
        pans || scrolls
    }

    /// And the step itself.
    ///
    /// [`Viewer::nudge`] is deliberately not used: it turns the page when
    /// there is nowhere left to scroll, and a gesture that steps sixty times a
    /// second would turn sixty pages. In paged mode this runs within the page
    /// and stops at its edges, which is what that mode means.
    pub fn drift(&mut self, across: f64, down: f64) {
        if across != 0.0 {
            self.pan(across);
        }
        if down != 0.0 {
            let to = self.scroll_by(down);
            // The page scrolling by itself has reached the end.
            if !self.scroll_to(to) {
                self.glide = false;
            }
        }
    }
}

/// How many pages' links, notes and text wait to be read, and how many wait
/// to be taken up once they have been. See [`Viewer::ask_annotations`].
const ANNOTATIONS_QUEUED: usize = 32;

/// How many pages' links, notes and fields are kept. See
/// [`Viewer::trim_annotations`].
const ANNOTATED_KEPT: usize = 512;

/// A page's pictures, each with its area on the page.
type Pictures = Vec<(Rect, f64)>;

/// What is read of a page beside its pixels: its links, notes, text, form
/// fields and pictures.
type Read = (
    Vec<Link>,
    Vec<crate::render::Note>,
    PageText,
    Vec<crate::render::Field>,
    Pictures,
);

/// The links and notes being read for [`Viewer::links_on`], shared with the
/// thread that reads them.
#[derive(Default)]
struct Annotations {
    /// Bumped when the document changes, so a thread reading the old one
    /// stops and its answers are not taken.
    epoch: u64,
    asked: std::collections::HashSet<usize>,
    queue: Vec<usize>,
    arrived: HashMap<usize, Read>,
    running: bool,
}

/// One mounted page as the `rsx!` block needs it: which page, where its box
/// is, and the two overlays that go on top of it.
///
/// A struct rather than a tuple at seven things: reading the fourth `f64` in a
/// row off its position is correct until somebody inserts a field.
struct Placed {
    index: usize,
    /// The page as text, in the text view, once it has been set.
    leaf: Option<Rc<crate::typeset::Leaf>>,
    /// Its size as printed, and what it is called.
    paper: Size,
    number: String,
    /// See [`Viewer::marked_around`].
    around: Vec<Around>,
    top: f64,
    left: f64,
    width: f64,
    height: f64,
    hits: Vec<(Rect, bool)>,
    /// What changed since the version the document is compared with. See
    /// [`Viewer::change_areas`].
    changes: Vec<(Rect, &'static str, usize)>,
    /// Highlights kept beside the document, on this page. See
    /// [`Viewer::kept_areas`].
    kept: Vec<(Rect, String)>,
    links: Vec<(Rect, Target)>,
    /// What a theme tints of each link. See [`Link::tint`].
    tints: Vec<Rect>,
    /// The notes somebody else left on this page. See [`crate::render::Note`].
    notes: Vec<(Rect, crate::render::Note)>,
    /// The lines of the comments with no card beside the page, the shade they
    /// are underlined in, and the comment. See [`Viewer::comment_lines`].
    underlined: Vec<(Rect, String, crate::render::Note)>,
    /// The note opened on this page, under its own area. See
    /// [`Viewer::open_note`].
    opened: Option<(Rect, crate::render::Note)>,
    /// The sticky note being written on this page: where its icon is, and
    /// its words. See [`Pinning`].
    pinning: Option<(Rect, String, bool)>,
    /// What the reader has swept over, on this page, in the same space as the
    /// other two. See [`crate::select`].
    selected: Vec<Rect>,
    /// The highlight being written, on this page. See [`Viewer::marking`].
    marking: Vec<(Rect, crate::page::Ground, crate::page::Ground)>,
    /// The strokes of the pen on this page that pdfium has not drawn yet.
    /// See [`Viewer::ink_on`].
    ink: Vec<ink::Stroke>,
    /// The reading line, if it is on this page. See
    /// [`Viewer::reading_band`].
    band: Option<Rect>,
    /// Where the colour popover goes, when it is over this page. See
    /// [`Viewer::markup_at`].
    swatches: Option<Rect>,
    /// The area being boxed on this page. See [`Viewer::area_box`].
    area: Option<Rect>,
    /// The size the page's texture is keyed on, which is its box except under
    /// a zoom gesture. See [`Viewer::zoom_held_at`].
    drawn: (f64, f64),
    /// The box before it is rounded. See [`Layout::unrounded`].
    unrounded: (f64, f64),
    /// The comment being written in a popover on this page. See
    /// [`Viewer::commenting`].
    commenting: Option<String>,
    /// The form fields on this page. See [`Viewer::field_areas`].
    fields: Vec<(Rect, crate::render::Field)>,
    /// The text field being typed in on this page, and its words, or the
    /// list being chosen from, and whether it is a list.
    filling: Option<(Rect, String, bool)>,
    /// What a screen reader reads on this page. See [`Viewer::words_on`].
    words: Option<words::PageWords>,
    /// Whether it is far enough away not to be drawn. See
    /// [`Viewer::mounted`].
    unseen: bool,
}

/// A box or a drawing as the text view shows it. See
/// [`Viewer::marked_around`].
#[derive(Clone, PartialEq)]
struct Around {
    /// The lines it is on, in the page's box.
    lines: Rect,
    /// A box, rather than a drawing by the pen.
    boxed: bool,
    key: MarkKey,
    colour: String,
}

/// What a page is given to show its words as text.
#[derive(Clone, PartialEq)]
struct AsText {
    /// The page set in lines, once it has been.
    leaf: Option<Rc<crate::typeset::Leaf>>,
    /// Its size as printed, in points.
    paper: Size,
    /// What the page is called, which stands in the margin.
    number: String,
    zoom: f64,
    /// The margin of its sheet. See [`Layout::sheet`].
    margin: f64,
    /// The boxes and the drawings on its words.
    around: Vec<Around>,
}

impl AsText {
    /// The part of the left margin that its number may take. A wide margin
    /// has more space between the number and the lines.
    fn number_width(&self) -> f64 {
        self.margin - (self.margin - 30.0 * self.zoom).clamp(6.0 * self.zoom, 26.0 * self.zoom)
    }

    /// The pictures in it: where each is, and the part of the page it shows.
    fn pictures(&self) -> Vec<(Rect, Rect)> {
        let flow = self.leaf.as_ref().map(|leaf| Arc::clone(&leaf.flow));
        (flow.iter().flat_map(|flow| &flow.pictures))
            .filter(|picture| !picture.inline)
            .map(|picture| (picture.place, picture.area))
            .collect()
    }

    /// Where the number goes to stand level with the first line.
    fn number_top(&self) -> f64 {
        let flow = self.leaf.as_ref().map(|leaf| &leaf.flow);
        // A page that begins with a picture has it at the picture's top.
        let picture = flow.and_then(|flow| flow.pictures.iter().find(|picture| !picture.inline));
        let line = flow.and_then(|flow| flow.lines.first());
        match (line, picture) {
            (Some(line), Some(picture)) if picture.place.top < line.top => picture.place.top,
            (Some(line), _) => (line.top + line.height / 2.0 - 10.0 * self.zoom).max(0.0),
            (None, Some(picture)) => picture.place.top,
            (None, None) => 0.0,
        }
    }
}

/// The whole window.
///
#[component]
pub fn Reader(
    document: Handle,
    chosen: Chosen,
    config: Config,
    /// A document this window is to ask for the password to, if there is one.
    ///
    /// A prop rather than a message down the mailbox because it is true
    /// *before* the first frame, and a question posted to a window that has
    /// not rendered yet is a question about arrival order.
    #[props(default)]
    asking: Option<String>,
    /// Why the document this window was made for would not open, said on the
    /// notice line of the empty window made instead.
    #[props(default)]
    refused: Option<String>,
) -> Element {
    crate::stats::add(&crate::stats::RENDERS, 1);
    // The root's own handle on itself, for everything below that has to give
    // the keyboard back to it. Provided here so that the Settings window and
    // the fields in it can reach it. See [`RootFocus`].
    let mut root_focus: RootFocus = use_context_provider(|| Signal::new(None));
    let mut unconfirmed: Unconfirmed = use_context_provider(|| Signal::new(None));
    // The viewport, taken from the window rather than from the element:
    // `get_client_rect` panics inside the document borrow every handler
    // already holds. The chrome above and below is a number this file knows,
    // and the scroll event carries the real client size, so the first scroll
    // corrects whatever this got wrong.
    let screen = use_hook(|| {
        dioxus_core::try_consume_context::<Screen>()
            // Nothing provided one, which is a shell that forgot rather than a
            // situation to cope with — so the number is stated rather than
            // guessed, and it is the one `main.rs` defaults to.
            .unwrap_or_else(|| Screen::fixed(1100.0, 900.0, 1.0))
    });
    // …and what it says about light and dark, which is asked in the same
    // breath and for the same reason. See [`Appearance`].
    let appearance = use_hook(|| {
        dioxus_core::try_consume_context::<Appearance>().unwrap_or_else(Appearance::unknown)
    });
    let mut viewer = use_signal(|| {
        let mut store = Store::at(&config.dir);
        if let Some(index) = config.theme {
            store.wear_for_now(index);
        }
        let mut viewer = Viewer::new(document.0.clone(), chosen.clone(), store);
        viewer.window = config.window.clone();
        viewer.watching = dioxus_core::try_consume_context::<Arc<crate::watch::Watching>>();
        viewer.post = dioxus_core::try_consume_context::<crate::emit::Post>().unwrap_or_default();
        viewer.desk = dioxus_core::try_consume_context::<crate::windows::Desk>();
        viewer.frame =
            dioxus_core::try_consume_context::<Frame>().unwrap_or_else(Frame::unanswered);
        viewer.choose = dioxus_core::try_consume_context::<Choose>()
            .unwrap_or_else(|| Choose::from_the_system(viewer.post.clone()));
        if let Some(tabs) = dioxus_core::try_consume_context::<Tabs>() {
            viewer.tabbed = tabs.get();
            viewer.tabs = tabs;
        }
        if let Some(launch) = dioxus_core::try_consume_context::<Launch>() {
            viewer.launch = launch;
        }
        viewer.voice = dioxus_core::try_consume_context::<Voice>()
            .unwrap_or_else(|| Voice::to_the_system(viewer.post.clone()));
        viewer.restore();
        // An editor that started the app asked for a line of this document.
        viewer.take_forward();
        // Once the mailbox it answers into is this window's.
        viewer.read_markup();
        // **Before the first frame, like the viewport above it**, for the
        // reader's sake rather than the renderer's: a machine in dark mode
        // must never see a white page on the way in. One question of the
        // window, and nothing else on the ordinary launch.
        viewer.follow_system(appearance.get());
        // **Sized before the first frame, not on mount.** Laid out at a
        // default viewport and corrected by `onmounted`, every page would be
        // drawn, re-keyed and drawn again — a round of pdfium renders thrown
        // away on every launch, and a frame in which *every* node is replaced
        // at once. That frame is the one that crashes: a texture registered while
        // something else is unregistered is one Vello cannot find at submit,
        // and the `fresh` flag only moves the collision a frame along. Asking
        // the window its size first avoids the collision.
        let (width, height, _scale) = screen.get();
        viewer.fit_screen(width, height);
        if viewer.store.flag("spread_fitted") {
            viewer.fit_the_pair();
        }
        if viewer.layout.ui != 1.0 {
            viewer
                .frame
                .ask(Ask::UiScale((viewer.layout.ui * 100.0).round() as u32));
        }
        if let Some(said) = refused.clone() {
            viewer.notice = said;
        }
        // And the question, if this window was made to ask one.
        if let Some(path) = asking.clone() {
            viewer.locked = Some(Locked {
                path,
                typed: String::new(),
                wrong: false,
                compares: None,
            });
        }
        viewer
    });
    // Where a link out of the document goes. See [`Away`]: the default is the
    // system browser, and a harness provides its own.
    let away =
        use_hook(|| dioxus_core::try_consume_context::<Away>().unwrap_or_else(Away::to_the_system));
    // And what the window itself can be asked to do. See [`Frame`]: the shell
    // answers these against winit, and a harness writes them down.
    let frame =
        use_hook(|| dioxus_core::try_consume_context::<Frame>().unwrap_or_else(Frame::unanswered));
    // And what hands the document to something that prints. See [`Printer`]:
    // the default is the platform's own program, and a harness writes the
    // path down instead of opening one.
    let printer = use_hook(|| {
        dioxus_core::try_consume_context::<Printer>().unwrap_or_else(Printer::to_the_system)
    });
    // …and what shows the document where it lives. See [`Reveal`]: the default
    // asks the platform's file manager, and a harness writes the path down.
    let reveal = use_hook(|| {
        dioxus_core::try_consume_context::<Reveal>().unwrap_or_else(Reveal::to_the_system)
    });
    // And where a copied passage goes. See [`Clip`]: the default is the
    // system's clipboard through the shell provider Blitz hands every window,
    // and a harness provides its own so that `cargo test` does not empty
    // anybody's.
    let clip = use_hook(|| {
        dioxus_core::try_consume_context::<Clip>().unwrap_or_else(|| {
            Clip::to_the_system(dioxus_core::try_consume_context::<
                Arc<dyn blitz_traits::shell::ShellProvider>,
            >())
        })
    });
    // And which document the reader chooses when they are asked for one. See
    // [`Pick`]: the default is the system's picker through the same shell
    // provider, and a harness answers with a path of its own.
    let pick = use_hook(|| {
        dioxus_core::try_consume_context::<Pick>().unwrap_or_else(|| {
            Pick::from_the_system(
                dioxus_core::try_consume_context::<Arc<dyn blitz_traits::shell::ShellProvider>>(),
                dioxus_core::try_consume_context::<crate::emit::Post>().unwrap_or_default(),
            )
        })
    });

    let resize_from_window = {
        let screen = screen.clone();
        move |mut viewer: Signal<Viewer>| {
            let (width, height, _scale) = screen.get();
            viewer.write().fit_screen(width, height);
        }
    };

    // Every key the reader can press is an *action*, and a chord is only a
    // way of asking for one. The event is turned into a chord and the chord is
    // looked up in `keymap.rs`, over `keys.toml`. What is left here is working
    // out what was asked for and doing it.
    let on_key = {
        let frame = frame.clone();
        let clip = clip.clone();
        let pick = pick.clone();
        let printer = printer.clone();
        move |event: KeyboardEvent| {
            // **Any key ends the stationary scroll**, the way any press
            // does — and the key itself still lands, because a reader who
            // has reached for ⌘F has finished with the anchor and not with
            // the keystroke.
            if viewer.read().scrolling_still() {
                viewer.write().stop_still();
            }
            // A half-pressed sequence goes stale after 1200ms: read at the
            // next key rather than by a timer, since there is no `setTimeout`
            // here. Without it a `g` pressed by accident would wait for ever,
            // and the next `g`, ten minutes of trackpad later, would go to
            // page one.
            //
            // **Read first, written only when something changes**: a write is
            // a render, and a bare ⌘ on its way to ⌘F is a keydown too.
            let stale = {
                let held = viewer.read();
                !held.pending.is_empty() && since(held.pending_at) > SEQUENCE_LASTS
            };
            if stale {
                viewer.write().pending.clear();
            }
            let (press, screen) = {
                let held = viewer.read();
                (
                    held.keymap
                        .press(&event.key(), event.code(), event.modifiers(), &held.pending),
                    held.layout.viewport.height,
                )
            };
            // The organiser's arrows and Enter, which the keymap does not
            // own: Shift with an arrow has to be seen as such. With another
            // key held they are chords, such as the ⌘↓ that goes to the end.
            let organiser_key = !event
                .modifiers()
                .intersects(Modifiers::CONTROL | Modifiers::ALT | Modifiers::META)
                && matches!(
                    event.key(),
                    Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown | Key::Enter
                );
            if asks_for_menu(&event) && viewer.read().organiser_hears() {
                viewer.write().open_picked_menu();
                return;
            }
            if organiser_key
                && viewer.read().organiser_hears()
                && viewer
                    .write()
                    .organiser_key(&event.key(), event.modifiers().shift())
            {
                return;
            }
            match press {
                // `g`, on its way to `g g`. A sequence half pressed and then
                // abandoned is dropped by the next chord that continues
                // nothing, or by going stale — see above.
                // A bare modifier answers the sequence it found, unchanged.
                Press::Wait(prefix) => {
                    if viewer.read().pending != prefix {
                        let mut held = viewer.write();
                        held.pending = prefix;
                        held.pending_at = crate::emit::now();
                    }
                }
                Press::Nothing => {
                    if !viewer.read().pending.is_empty() {
                        viewer.write().pending.clear();
                    }
                }
                // **The one action that asks which key was pressed.** ⌘1
                // through ⌘9 are nine chords on one action — see
                // `keymap.rs` — so the digit is read off the event here
                // rather than being nine arms of `perform`.
                Press::Act(Action::GoToTab) => {
                    viewer.write().pending.clear();
                    // The physical key first: on AZERTY ⌘1 types "&", which
                    // the chord lookup matches by its key, and this must too.
                    let code = event.code().to_string();
                    if let Some(at) = code
                        .strip_prefix("Digit")
                        .and_then(|digit| digit.parse::<u32>().ok())
                        .or_else(|| event.key().to_string().chars().next()?.to_digit(10))
                        .filter(|digit| *digit > 0)
                    {
                        frame.ask(Ask::SelectTab(at as usize));
                    }
                }
                Press::Act(action) => {
                    viewer.write().pending.clear();
                    // Over Settings, ⌘F searches the window, not the document
                    // behind it, and it does so with no document open too.
                    if action == Action::Find && viewer.read().pane.is_some() {
                        viewer.write().settings_search_asked += 1;
                        return;
                    }
                    // **The organiser answers its own keys**, and the
                    // document behind it hears none, as behind Settings.
                    let organising = viewer.read().organiser_hears();
                    if organising {
                        if !viewer.write().organiser_action(action) && answers_over_a_window(action)
                        {
                            perform(viewer, action, screen, &frame, &clip, &pick, &printer);
                        }
                        return;
                    }
                    // **An action about a document does nothing when there is
                    // none.** Without this, `j` on the start screen scrolls a
                    // layout of no pages, ⌘F puts up a find bar over nothing,
                    // and ⌘⇧H offers to highlight a selection that cannot
                    // exist.
                    if crate::keymap::needs_document(action) && viewer.read().empty() {
                        return;
                    }
                    // **Nor through a window over the reader.** Settings, the
                    // Sign window, the colours, the details, the
                    // password prompt and "Delete this theme?" are
                    // what the reader is looking at. Otherwise Space and `j`
                    // would scroll the document behind Settings, `t` would
                    // change its theme, and ⌘F would put a find bar under the
                    // scrim that takes the typing.
                    let windowed = {
                        let held = viewer.read();
                        held.pane.is_some()
                            || held.signing.is_some()
                            || held.protecting.is_some()
                            || held.colours_open
                            || held.details_open
                            || held.report_options.is_some()
                            || held.locked.is_some()
                            || held.asking.is_some()
                    };
                    if windowed && !answers_over_a_window(action) {
                        return;
                    }
                    perform(viewer, action, screen, &frame, &clip, &pick, &printer);
                }
            }
        }
    };

    // Two files the reader is looking at are not the reader's to change: the
    // themes, and the document. Both are watched by `watch.rs`, and both
    // arrive as news in a mailbox.
    //
    // **The pointer, and what keeps it on the screen.** Both are declared
    // before the mailbox below, because the timer that takes it away is read
    // out of that mailbox and a hook cannot be declared inside another hook's
    // initialiser. See [`Pointer`] and [`Resting`].
    let pointer = use_hook(|| {
        dioxus_core::try_consume_context::<Pointer>().unwrap_or_else(Pointer::to_the_window)
    });
    let resting = use_hook(|| Rc::new(Resting::default()));

    // **The task is the whole of the wiring on this side**, and it is a real
    // wait: the watcher thread wakes it, the wake marks the task ready, and
    // dioxus's waker takes it to the window. Nothing polls, and in the harness
    // the same wake makes the next `pump()` run it.
    let (watching, notifying) = use_hook(|| {
        // This window's mailbox, joined to the process's switchboard under
        // this window's name. Both come from whoever made the window; a
        // harness provides them and a window with neither watches nothing.
        let post = viewer.read().post.clone();
        viewer.read().store.listen(post.clone());
        let exchange = dioxus_core::try_consume_context::<crate::emit::Exchange>();
        if let Some(exchange) = exchange.as_ref() {
            exchange.join(&config.window, post.clone());
        }
        // **One watcher for the process, not one per window.** It follows one
        // themes directory and a document per window, which is the shape
        // `watch.rs` has: `follow` counts what wants a directory rather than
        // unwatching it with the document that named it, because two papers
        // recompiled in one folder is the ordinary case.
        let shared = dioxus_core::try_consume_context::<Arc<crate::watch::Watching>>();
        let held = match (shared, config.watch) {
            (Some(watching), _) => {
                let (path, stamp) = {
                    let held = viewer.read();
                    (held.document.path().to_string(), held.document.stamp())
                };
                if !path.is_empty() {
                    watching.opened(&config.window, &path, stamp);
                }
                Some(watching)
            }
            // Nobody made one, and this window wants one: the harness's own
            // case, and it is a watcher of one window's own.
            (None, true) => {
                let held = viewer.read();
                let (themes, palettes, path) = (
                    held.store.themes_dir().to_path_buf(),
                    held.store.palettes_dir().to_path_buf(),
                    held.document.path().to_string(),
                );
                drop(held);
                let exchange = exchange.clone().unwrap_or_else(|| {
                    let exchange = crate::emit::Exchange::new();
                    exchange.join(&config.window, post.clone());
                    exchange
                });
                let watching = Arc::new(crate::watch::start(exchange, themes, palettes));
                if !path.is_empty() {
                    let stamp = viewer.read().document.stamp();
                    watching.opened(&config.window, &path, stamp);
                }
                viewer.write_unchecked().watching = Some(Arc::clone(&watching));
                Some(watching)
            }
            (None, false) => None,
        };
        spawn(listen::listen(
            viewer,
            post.clone(),
            pointer.clone(),
            resting.clone(),
            screen.clone(),
            appearance.clone(),
            frame.clone(),
        ));
        // Held for the life of the reader. Dropping it stops nothing — see
        // `Config::watch` — but this is where it will be asked to. The
        // mailbox comes back out with it because the notice timer below
        // wants to post into it, and a hook cannot be declared inside
        // another hook's initialiser.
        (held, post)
    });
    // Read so that the handle is plainly alive rather than plainly unused.
    let _ = watching.is_some();

    // **The pointer moved, so it is on the screen and the clock starts over.**
    // One timer at a time: a fresh one per move of the mouse would be a
    // hundred a second, all of them outliving the move that armed them, so
    // the one that is out simply arms the remainder when it fires early. See
    // `Event::CursorTimeout` in `listen.rs`.
    let mut stir_pointer = {
        let notifying = notifying.clone();
        let pointer = pointer.clone();
        let resting = resting.clone();
        move |at: (f64, f64)| {
            if resting.at.replace(Some(at)) == Some(at) {
                // AppKit shows a pointer it was told to hide until the mouse
                // moves on any mouse event, even one that ends where it
                // began, so a pointer that stays away is hidden again.
                if viewer.read().pointer_away {
                    pointer.show(false);
                }
                return;
            }
            resting.moved.set(Some(crate::emit::now()));
            if viewer.read().pointer_away {
                viewer.write().pointer_away = false;
                pointer.show(true);
            }
            if !viewer.read().hides_cursor() || resting.waiting.replace(true) {
                return;
            }
            crate::emit::after(
                viewer.read().cursor_rests(),
                notifying.clone(),
                Event::CursorTimeout,
            );
        }
    };

    // What starts the clock that scrolls under a sweep held at an edge.
    let start_roll = {
        let notifying = notifying.clone();
        move |token: Option<u64>| {
            let Some(token) = token else { return };
            crate::emit::after(STILL_TICK, notifying.clone(), Event::SweepTick(token));
        }
    };

    // What starts the stationary scroll's clock. The gesture is begun from a
    // handler in the tree below and stepped from the mailbox above, and this
    // is the one line they share: arm the first tick, and the arm above arms
    // every one after it.
    let start_still = {
        let notifying = notifying.clone();
        move |token: Option<u64>| {
            let Some(token) = token else { return };
            crate::emit::after(STILL_TICK, notifying.clone(), Event::StillTick(token));
        }
    };

    // **What an effect remembers between runs lives in a hook, never in the
    // closure.**
    //
    // The three effects below each compare what they see against what they saw
    // last time. `use_effect` hands its closure to `use_callback`, which
    // *replaces the stored closure on every render*, so a `let mut` captured
    // by `move` would be a fresh one every time and the comparison would
    // always be against the initial value. The notice's timer would be
    // re-armed on every render, and the pill's effect, which also *writes* the
    // viewer, would dirty the component it had just been run by: a render, a
    // layout and a full paint per frame, 100% of a core with nobody touching
    // the app. `tests/settle.rs` asserts the reader stops rendering.
    //
    // **The notice puts itself away after four seconds.**
    //
    // A thread rather than a timer, because nothing in this reader is async
    // except the mailbox: it sleeps and posts through the same door `watch.rs`
    // uses. `Event::NoticeTimeout` in `listen.rs` throws the message away only
    // if this is still the timer last armed, so a later notice — the same words
    // said again after others included — does not vanish with an earlier one's
    // four seconds. A message said twice in a row keeps the first timer, which
    // is the one case this is imprecise about.
    {
        let notifying = notifying.clone();
        let last = use_hook(|| Rc::new(RefCell::new(String::new())));
        use_effect(move || {
            let said = viewer.read().notice.clone();
            if said == *last.borrow() {
                return;
            }
            *last.borrow_mut() = said.clone();
            if said.is_empty() {
                return;
            }
            let token = bump(&viewer.read().notice_token);
            crate::emit::after(NOTICE_LASTS, notifying.clone(), Event::NoticeTimeout(token));
        });
    }

    // A window arranging pages tells the desk, so that a document handed
    // over goes to another window instead of to this one and back again.
    {
        let last = use_hook(|| Rc::new(Cell::new(false)));
        use_effect(move || {
            let held = viewer.read();
            let arranging = held.organiser.is_some();
            if arranging != last.replace(arranging) {
                if let Some(desk) = &held.desk {
                    desk.arranging(&held.window, arranging);
                }
            }
        });
    }

    // **The way back from a link puts itself away after a few seconds**, the
    // same way as the notice. A later link restarts the time.
    {
        let notifying = notifying.clone();
        let last = use_hook(|| Rc::new(Cell::new(0u64)));
        use_effect(move || {
            let offers = viewer.read().back_offers;
            if offers == last.replace(offers) {
                return;
            }
            crate::emit::after(BACK_LASTS, notifying.clone(), Event::BackTimeout(offers));
        });
    }

    // **And the pill puts itself away after a second**, the same way and for
    // the same reason: it waits `PILL_LASTS`, restarted by every scroll. The
    // effect watches the scroll offset, so a wheel, a key, a jump and a link
    // all flash it without one of them having to remember to.
    {
        let notifying = notifying.clone();
        let last = use_hook(|| Rc::new(Cell::new((f64::NAN, u64::MAX))));
        use_effect(move || {
            let now = {
                let held = viewer.read();
                (held.scroll_top, held.scroll_gesture())
            };
            if now == last.get() {
                return;
            }
            last.set(now);
            // The bar first, and with no condition on it: the pill is a
            // setting and this is the only thing on screen saying how far
            // into the book the reader is.
            let again = viewer.peek().bar_again();
            let token = again.unwrap_or_else(|| viewer.write().flash_bar());
            crate::emit::after(BAR_LASTS, notifying.clone(), Event::BarTimeout(token));
            // A zoom or a resize moves the scroll too, and is not a scroll.
            if viewer.read().relaid() || !viewer.peek().pill_wanted() {
                return;
            }
            let again = viewer.peek().pill_again();
            let Some(token) = again.or_else(|| viewer.write().flash_pill()) else {
                return;
            };
            crate::emit::after(PILL_LASTS, notifying.clone(), Event::PillTimeout(token));
        });
    }

    // **And a zoom gesture ends when the fingers stop**: a pinch is a stream
    // with no end in it, so what ends it is the gap after the last event.
    // Until then every page is stretched rather than redrawn — see
    // [`crate::page::Chosen::holding`] — and this puts them back sharp.
    {
        let notifying = notifying.clone();
        let last = use_hook(|| Rc::new(Cell::new(0u64)));
        use_effect(move || {
            let Some(token) = viewer.read().zoom_gesture() else {
                return;
            };
            if token == last.get() {
                return;
            }
            last.set(token);
            crate::emit::after(ZOOM_SETTLES, notifying.clone(), Event::ZoomSettled(token));
        });
    }

    let held = viewer.read();
    let scroll_top = held.scroll_top;
    // How far across the document sits, which is nothing unless it is wider
    // than the window. See [`Viewer::across`].
    let scroll_left = held.scroll_left();
    let wearing = held.palette();
    // Where the render thread draws outwards from. See `page::render_thread`.
    chosen.set_middle(held.page().saturating_sub(1));
    // Which document is being drawn — in every page's key, so that another
    // document replaces the nodes and the textures with them. A recompile
    // does not: a new draft is drawn in place. See `Viewer::opened`.
    let opened = held.opened;
    let mounted = match held.put_away {
        true => Vec::new(),
        false => held.mounted(),
    };
    let content_width = held.layout.content_width();
    let content_height = held.layout.content_height();
    let notice = held.notice.clone();
    let notice_offers = held.notice_offers().is_some();
    // Read once for the whole render rather than per page: six strings out of
    // the settings table, and the great majority of renders draw no popover
    // at all. A highlight's colours are made lighter than a line's or a
    // box's: see [`Viewer::markup_colors`].
    // Every style but a highlight is offered the palette as it is, so
    // these two lists are all the colours offered.
    let markup_colours = held.markup_colors(crate::markup::Style::Highlight);
    let line_colours = held.markup_colors(crate::markup::Style::Underline);
    let colours_for = |style| match style {
        crate::markup::Style::Highlight => &markup_colours,
        _ => &line_colours,
    };
    let offered_colours = colours_for(held.marking_style()).clone();
    let commentable = held.offers_comment();
    let lookup = held.markup_at.and_then(|_| held.word_to_look_up());
    let style = held.markup_style();
    let styles_open = held.markup_styles;
    let offering = held.store.flag("offer_highlight_on_select");
    // Where the stationary scroll is anchored, and the strip above the
    // document that its point has to be measured against. `None` almost
    // always: see the block on it in `Viewer`.
    let still_anchor = held.still_anchor();
    // Built only when there is one to draw: this component renders on every
    // frame of a scroll, and the marker is up for a few seconds a session.
    let (mark, ways_open) = still_anchor
        .map(|_| {
            let ways = held.still_ways();
            let mark = still_mark(
                &crate::palette::hex(wearing.surface()),
                &crate::palette::hex(wearing.line()),
                &crate::palette::hex(wearing.muted()),
                ways,
            );
            (mark, ways_named(ways))
        })
        .unwrap_or_default();
    let chrome = held.chrome();
    let pointer_away = held.pointer_away;
    let sidebar_open = held.sidebar_open;
    let find_open = held.find_open;
    // Past the first `@media` step the chips lose their words and the find
    // card would run out of the window off its chip. See [`FindCard`].
    let bar_tight = held.window_width <= 1200.0;
    let presenting = held.presenting;
    // The bar on screen, which the page field can borrow with the setting
    // still off — see [`Viewer::toolbar_up`].
    let toolbar_on = held.toolbar_up() && !held.presenting;
    let colours_open = held.colours_open;
    // Mounted only while they are up: each reads the whole viewer, and a
    // component that does renders on every scroll frame.
    let settings_open = held.pane.is_some();
    let organising = held.organiser.is_some();
    let asking = held.asking.is_some();
    let copy_menu = held.copy_menu.is_some();
    let locked = held.locked.is_some();
    let details_open = held.details_open;
    let report_open = held.report_options.is_some();
    let signing = held.signing.is_some();
    let protecting = held.protecting.is_some();
    // Whether a signature is looking for somewhere to go, or the pen is out,
    // either of which changes what a click on a page means and what the
    // pointer looks like over one.
    let placing = held.placing.is_some() || held.drawing.is_some();
    // The pen's bar, while the pen is out: the nib, the colour, whether
    // anything is drawn yet, and the colours as written and as the page
    // shows them. See [`Viewer::begin_drawing`].
    let pen = (held.drawing.as_ref()).map(|drawing| {
        (
            drawing.nib,
            drawing.colour.clone(),
            !drawing.strokes.is_empty(),
            drawing.redact,
        )
    });
    let pen_colours: Vec<(String, String)> = match pen {
        Some((nib, ..)) => (held.nib_colours(nib).into_iter())
            .map(|colour| {
                let highlighter = nib == crate::markup::Nib::Highlighter;
                let shown = crate::palette::read_colour(&colour)
                    .map(|rgb| crate::palette::hex(wearing.style_on_page(rgb, highlighter)))
                    .unwrap_or_else(|| colour.clone());
                (colour, shown)
            })
            .collect(),
        None => Vec::new(),
    };
    let peeking = held.peeking();
    let pill_up = held.pill_shown();
    let pill_text = held.pill_text();
    let back_offer = held.back_offer();
    // A window put away mounts no page, and the preview is one.
    let glance = held.glance_card().filter(|_| !presenting && !held.put_away);
    // The scrollbar's thumb, and where the page count goes beside it. `None`
    // is a document that fits, which has neither. See [`Viewer::bar_thumb`].
    let thumb = held.bar_thumb();
    let on_bar = held.dragging_bar();
    // …and whether there is one on screen right now. See
    // [`Viewer::flash_bar`]: the bar comes up with the document's movement
    // and goes a few seconds after it stops.
    let bar_up = held.bar_shown();
    // In the root's space rather than the viewer's, because that is what the
    // pill is positioned against: the chrome above it, then the middle of the
    // thumb, less half a pill.
    let pill_y = thumb.map(|(top, height)| held.chrome() + top + height / 2.0 - 15.0);
    // Whether this window has a document in it, which decides whether the
    // body is the document or the start screen. See [`Viewer::empty`].
    let empty = held.empty();
    // A document over the window, if there is one. See [`Viewer::dragging`].
    let dragging = held.dragging;
    // What the menus need, read once with the rest of it.
    let menu = held.menu;
    let context = held.context.clone();
    // What an icon is drawn in, and why it is a string rather than a class.
    // An inline `<svg>` here is handed to usvg with no cascade behind it — see
    // [`Icon`] — so the shade a chip's label resolves to has to be passed down
    // beside it.
    let ink = crate::palette::hex(wearing.muted());
    let danger = crate::palette::hex(wearing.negative());
    // What a page is *drawn* at, against what it is *shown* at. The two are
    // the same number except under a zoom gesture, where the drawn size is
    // frozen at whatever it was when the fingers went down — see
    // [`Viewer::zoom_held_at`] and [`crate::page::Chosen::holding`].
    let held_at = held.zoom_held_at();
    let viewport = held.layout.viewport;
    let reading = held.reading_place();
    let boxes: Vec<Placed> = mounted
        .iter()
        .filter_map(|&index| {
            held.layout.box_of(index).map(|page| Placed {
                index,
                top: page.top,
                left: page.left,
                width: page.width,
                height: page.height,
                drawn: (
                    (page.width * held_at).round(),
                    (page.height * held_at).round(),
                ),
                leaf: held.leaf_on(index),
                paper: held.layout.size_of(index),
                number: held.label(index + 1),
                around: held.marked_around(index + 1),
                unrounded: held
                    .layout
                    .unrounded(index)
                    .unwrap_or((page.width, page.height)),
                hits: held.highlights(index + 1),
                changes: held.change_areas(index + 1),
                kept: held.kept_areas(index + 1),
                links: held.link_areas(index + 1),
                tints: held.link_tints(index + 1),
                notes: held.note_areas(index + 1),
                underlined: Vec::new(),
                opened: held
                    .shown_note()
                    .filter(|(page, _)| *page == index + 1)
                    .map(|(_, note)| (held.place_note(index, note), note.clone())),
                pinning: held.pinning_on(index + 1),
                selected: held.selected_areas(index + 1),
                marking: held.marking_areas(index + 1),
                ink: held.ink_on(index + 1),
                band: held.reading_band(index + 1, reading),
                area: held.area_box(index + 1),
                swatches: held
                    .markup_at
                    .filter(|(page, _)| *page == index + 1)
                    .map(|(_, area)| area),
                commenting: held
                    .commenting
                    .clone()
                    .filter(|_| held.markup_at.is_some_and(|(page, _)| page == index + 1)),
                fields: held.field_areas(index + 1),
                words: held.words_on(index + 1),
                unseen: held.is_ahead(index),
                filling: (held.filling.as_ref())
                    .filter(|filling| filling.page == index + 1)
                    .map(|filling| {
                        (
                            held.layout.place_on(index, filling.rect),
                            filling.draft.clone(),
                            filling.list().is_some(),
                        )
                    }),
            })
        })
        .collect();
    // **What each page paints into itself rather than draws over.** A link's
    // colour and a selected word's are the *page's*, baked into the bitmap —
    // see [`crate::page::Ramped`]. The rectangles are the box's own here and
    // fractions of it by the time a widget reads them, because a texture is
    // drawn at the box's size times the density, held under a ceiling and
    // frozen mid-pinch, and a fraction survives all three.
    //
    // The whole map at once, so a page scrolled out of the mounting window
    // takes its entry with it.
    //
    // A comment being written on the selection is one of its page's notes
    // for as long as it is being written. See [`DRAFT`].
    let mut boxes = boxes;
    if let (Some(draft), None, Some((page, area))) =
        (&held.commenting, &held.mark_open, held.markup_at)
    {
        if let Some(placed) = boxes.iter_mut().find(|placed| placed.index + 1 == page) {
            placed.notes.push((
                area,
                crate::render::Note {
                    rect: DRAFT,
                    icon: false,
                    by: held.author(),
                    when: String::new(),
                    dates: [None; 2],
                    colour: None,
                    marked: true,
                    text: draft.clone(),
                    index: 0,
                    pinned: false,
                    boxed: false,
                },
            ));
        }
    }
    let cards = if presenting {
        Vec::new()
    } else {
        comment_cards(
            &boxes,
            viewport,
            held.layout.content_height(),
            scroll_left,
            |page, rect| held.left_of_gutter(page, rect),
        )
    };
    held.note_spots.replace(
        cards
            .iter()
            .map(|card| {
                let shown = |r: Rect| Rect {
                    left: r.left - scroll_left,
                    top: r.top - scroll_top,
                    ..r
                };
                let face = Rect {
                    left: card.left,
                    top: card.top,
                    width: card.width,
                    height: card.tall,
                };
                (
                    shown(face),
                    shown(card.passage),
                    (card.page, card.note.rect),
                )
            })
            .collect(),
    );
    let hot_note = held.hot_note;
    // **A comment is edited in the card it was asked of**, where it is read;
    // the menu goes while it is. Its card beside the page when the menu was
    // opened over that card; the menu's own when it was opened over the
    // passage, which is where the reader is looking, so the caret does not
    // go off to the margin. A mark with no comment yet is written in
    // the menu too.
    let editing_note = match (&held.commenting, &held.mark_open) {
        (Some(_), None) => cards
            .iter()
            .map(|card| (card.page, card.note.rect))
            .find(|&(_, rect)| rect == DRAFT),
        (Some(_), Some((_, _, key @ MarkKey::InFile(..), _))) if held.comment_menu => cards
            .iter()
            .map(|card| (card.page, card.note.rect))
            .find(|&(page, rect)| {
                held.mark_of_note(page, rect)
                    .is_some_and(|(of, _)| of == *key)
            }),
        _ => None,
    };
    let mark_menu = held
        .mark_open
        .as_ref()
        .filter(|_| editing_note.is_none())
        .map(|(_, at, key, colour)| MarkMenu::placed(&held, *at, key, colour));
    let note_draft = held.commenting.clone().unwrap_or_default();
    let hot_ring = cards
        .iter()
        .find(|card| hot_note == Some(((card.page, card.note.rect), true)))
        .map(|card| {
            let ring = card.note.colour.map_or(String::new(), |colour| {
                format!(
                    " border-color: {};",
                    crate::palette::hex(wearing.on_page(colour))
                )
            });
            (card.passage, ring)
        });
    // **A comment with no card beside the page is underlined**, in a deeper
    // shade of its highlight: the passage itself says there is something to
    // read, on whichever side the card would be, and a press on the passage
    // (or the line) opens it. Google Docs and Notion mark commented text the
    // same way. A comment beside its page needs nothing: the words are there.
    // And one being written in its card has no popover either.
    for placed in &mut boxes {
        let page = placed.index + 1;
        for (_, note) in &placed.notes {
            let carded = cards
                .iter()
                .any(|card| card.page == page && card.note.rect == note.rect);
            if note.icon || note.rect == DRAFT || carded {
                continue;
            }
            let line = note.colour.map_or(wearing.accent, |colour| {
                crate::palette::mix(wearing.on_page(colour), wearing.text, 0.5)
            });
            let line = crate::palette::hex(line);
            for area in held.comment_lines(page, note.rect) {
                placed.underlined.push((area, line.clone(), note.clone()));
            }
        }
        placed
            .notes
            .retain(|(_, note)| note.icon && note.rect != DRAFT);
        if editing_note.is_some_and(|(page, rect)| rect == DRAFT && page == placed.index + 1) {
            placed.swatches = None;
            placed.commenting = None;
        }
    }
    chosen.place(
        boxes
            .iter()
            .map(|placed| {
                // A place on the page is a fraction of the unrounded box,
                // which is what pdfium draws the page across. Of the rounded
                // one it would move a little at every step of a pinch, and the
                // page would be drawn again at every step for links that had
                // not moved. What is in the window is a fraction of the box on
                // the screen, which is the rounded one.
                let fractions_of = |(across, down): (f64, f64)| {
                    let (across, down) = (across.max(1.0), down.max(1.0));
                    move |rect: &Rect| {
                        [
                            (rect.left / across) as f32,
                            (rect.top / down) as f32,
                            ((rect.left + rect.width) / across) as f32,
                            ((rect.top + rect.height) / down) as f32,
                        ]
                    }
                };
                let fractions = fractions_of(placed.unrounded);
                let on_screen = fractions_of((placed.width, placed.height));
                (
                    placed.index,
                    crate::page::Ramped {
                        links: placed.tints.iter().map(fractions).collect(),
                        selection: placed.selected.iter().map(fractions).collect(),
                        marking: placed
                            .marking
                            .iter()
                            .map(|(rect, from, to)| (fractions(rect), *from, *to))
                            .collect(),
                        band: placed.band.as_ref().map(fractions),
                        // What of it is in the window, which is what a
                        // detail widget draws. See [`PageWidget::detail`].
                        shown: on_screen(&Rect {
                            left: scroll_left - placed.left,
                            top: scroll_top - placed.top,
                            width: viewport.width,
                            height: viewport.height,
                        })
                        .map(|f| f.clamp(0.0, 1.0)),
                    },
                )
            })
            .collect(),
    );
    // How every page is drawn. It is handed to each page rather than put in
    // its key, so that a turn or a trim draws over the old texture instead of
    // blanking the page. See `PageWidget::view`.
    let view = held.layout.view();
    let as_text = held.as_text();
    let sheet = held.layout.sheet();
    let text_zoom = (held.layout.column.as_ref()).map_or(1.0, |column| column.zoom);
    let chosen = chosen.clone();
    drop(held);

    let variables = crate::styles::variables(&wearing);

    rsx! {
        // Never rewritten. See `styles.rs`: the theme is on the root as
        // variables, because a stylesheet that changes while something is
        // hovered takes Stylo down.
        style { {crate::styles::SHEET} }
        div {
            // Presenting is a class rather than a pile of conditions: the
            // chrome is gone from the DOM either way, and what is left for
            // CSS is the surround the document sits on.
            class: match (presenting, placing) {
                // A signature waiting for somewhere to go, or the pen, changes
                // what a click on the page means, so it changes what the
                // pointer looks like over one. A mode with nothing on screen
                // saying so is a mode a reader discovers by signing something
                // they did not mean to.
                (true, _) => "root presenting",
                (false, true) => "root placing",
                (false, false) => "root",
            },
            style: "{variables}",
            "data-pointer": if pointer_away { "away" } else { "here" },
            tabindex: 0,
            onkeydown: on_key,
            // A wheel anywhere ends the stationary scroll and stops the page
            // scrolling by itself, over the sidebar as over the page.
            onwheel: move |_| {
                put_offer_away(viewer);
                if viewer.read().scrolling_still() {
                    viewer.write().stop_still();
                }
            },
            onpointerdown: move |_| {
                // Any press stops the stationary scroll and the page
                // scrolling by itself, including one on a button, which
                // stops its `mousedown` before it reaches the root's handler
                // below. A press on a button still does what the button
                // does; a press on the page does nothing else. A middle
                // press on the page then finds `glide_stopped` and does not
                // begin a stationary scroll.
                let stops = viewer.read().scrolling_still();
                if stops || viewer.read().glide_stopped {
                    let mut viewer = viewer.write();
                    viewer.stop_still();
                    viewer.glide_stopped = stops;
                }
                let confirm = unconfirmed.write().take();
                if let Some(confirm) = confirm {
                    confirm.call(());
                }
            },
            // A key with nothing focused goes to the *root element*, which is
            // `<html>` — above anything a component can put a handler on. So
            // the reader's own root takes the focus as soon as it exists, and
            // every key arrives here.
            onmounted: move |event| {
                let node = event.data();
                // And kept, for everything that has to give the keyboard back
                // to it later. See [`RootFocus`].
                root_focus.set(Some(node.clone()));
                let task = node.set_focus(true);
                spawn(async move {
                    let _ = task.await;
                });
            },
            // And says so, for whoever owns the window: see [`KEYBOARD`] and
            // `give_keyboard_back`. A click takes the focus away from here
            // and a component cannot take it back.
            "data-keyboard": "reader",
            // The sidebar's resize handle starts a drag but cannot track it:
            // dragging widens the panel, which moves the pointer out from
            // under the element it started on. These sit on the root instead,
            // which is the one ancestor spanning the whole window.
            // `drag_sidebar` is a no-op with nothing to drag, so an ordinary
            // move is one `read` — `write` marks the signal dirty whether or
            // not anything changed, and every move reaches here.
            // A press anywhere a menu is not puts the menu away. The menu and
            // the buttons it hangs off stop propagation rather than being
            // tested for here: a press that closed the menu on its way down
            // would leave the button's own click to open it straight back up.
            // And a press anywhere the page field is not puts *that* away,
            // abandoning what was typed. The field stops propagation itself,
            // for the reason the menu buttons do.
            // And a press past the find bar puts *that* away: anything below
            // the toolbar is somewhere else, and going there is done with the
            // search — the results panel it borrowed goes with it, or every
            // search would end with a panel to be closed by hand.
            //
            // A handler here has no `closest` to ask with, so the top strip
            // is asked for by *height*, and the rest stop the press
            // themselves. The
            // results panel is the one worth naming: it is this search seen
            // larger, so picking a line out of it must not close what found
            // it — `sidebar.rs` stops the press over it and its tab.
            onmousedown: move |event| {
                put_offer_away(viewer);
                // **Any press ends the stationary scroll**, and ends it
                // instead of doing whatever else it would have done: the
                // press that puts the anchor away is spent on putting it
                // away. The page's own handler has already declined to begin
                // a sweep for the same reason.
                // A link or a form field under the press reads
                // `pressed_to_dismiss` on its click and does nothing.
                if viewer.read().press_spent() {
                    let mut viewer = viewer.write();
                    viewer.stop_still();
                    viewer.glide_stopped = false;
                    viewer.pressed_to_dismiss = true;
                    return;
                }
                // A press on the card's page goes through to the text under
                // it, and the card goes, since the pointer holds it up. The
                // strip stops its own presses.
                if viewer.read().glance.as_ref().is_some_and(|glance| glance.held) {
                    viewer.write().drop_glance();
                }
                // A press outside the comment being written is done writing
                // it; the card stops a press inside it. **And a press
                // anywhere the popovers are not puts them away** — the margin
                // beside a page included, which no page's own press reaches.
                // Both popovers stop their own presses. A press with none of
                // them up writes nothing, which would be a render for nothing.
                // A press outside the form field being typed in is done
                // with it, and its words are written.
                if viewer.read().filling.is_some() {
                    viewer.write().save_field();
                }
                let open = {
                    let held = viewer.read();
                    held.commenting.is_some()
                        || held.mark_open.is_some()
                        || held.markup_at.is_some()
                        || held.note_open.is_some()
                };
                if open {
                    let mut held = viewer.write();
                    if !held.save_comment() {
                        return;
                    }
                    held.close_mark();
                    held.close_markup();
                    held.close_note();
                }
                let (menu, typing, find, strip) = {
                    let held = viewer.read();
                    (
                        held.menu.is_some(),
                        held.typing_page,
                        held.find_open,
                        held.chrome(),
                    )
                };
                // Written on every press, so it is about this one: a link's
                // click comes after the press and asks it.
                if viewer.read().pressed_to_dismiss != menu {
                    viewer.write().pressed_to_dismiss = menu;
                }
                if menu {
                    viewer.write().close_menu();
                }
                if typing {
                    viewer.write().cancel_page();
                }
                // `chrome()` is nought with the bar away or while presenting,
                // which is the right answer both times: the find card comes up
                // to meet the window's edge and there is no strip to be inside
                // of, so every press that reaches the root is past it.
                if find && event.client_coordinates().y > strip {
                    let mut held = viewer.write();
                    held.close_find();
                    // The page's own handler has already begun a sweep at
                    // this press, measured against a layout the panel's
                    // closing has just changed: carried on, it would select a
                    // stray patch near the pointer. The press was spent on
                    // the bar.
                    held.clear_selection();
                }
            },
            onmousemove: move |event| {
                // Before anything else, because it is about the pointer
                // rather than about what the pointer is doing: every move
                // puts it back on the screen and starts its rest over.
                let at = event.client_coordinates();
                stir_pointer((at.x, at.y));
                // The stationary scroll, which is steered by where the
                // pointer *is* rather than by anything it does — and only
                // the root hears a pointer that has left the page it
                // anchored on. The page scrolling by itself is not steered,
                // so a move then writes nothing, which would be a render.
                if viewer.read().still_from.is_some() {
                    let at = event.client_coordinates();
                    viewer.write().steer_still((at.x, at.y));
                    return;
                }
                let (resizing, sweeping, drawing, on_bar, carrying, boxing, inking, used) = {
                    let held = viewer.read();
                    (
                        held.resize_from.is_some(),
                        held.sweeping(),
                        held.signing.as_ref().is_some_and(|pad| pad.drawing),
                        held.dragging_bar(),
                        held.pressed_on_sheet(),
                        held.boxing(),
                        held.pen_running(),
                        held.press_used,
                    )
                };
                // **A drag with no button down is a release nobody heard.**
                // Let go past the edge of the window, the button comes up
                // over nothing, and Blitz gives that to `<html>`, above this
                // handler — so the thumb, the sweep or the pen would follow the
                // pointer for ever after.
                if (resizing || sweeping || drawing || on_bar || carrying || boxing || inking || used)
                    && event.held_buttons().is_empty()
                {
                    let mut held = viewer.write();
                    held.sheets_let_go_outside();
                    held.let_go();
                    return;
                }
                // A thumbnail pressed and carried: the pages it stands for
                // go where it is let go of. Only the root hears the pointer
                // once it has left the thumbnail.
                if carrying {
                    let at = event.client_coordinates();
                    viewer.write().drag_sheets((at.x, at.y));
                    return;
                }
                // The scrollbar, for `drag_sidebar`'s reason: a drag that
                // began on the thumb has to go on being a drag when the
                // pointer leaves it, and only the root hears about that.
                if on_bar {
                    viewer.write().drag_bar(event.client_coordinates().y);
                    return;
                }
                // **A hand signing a name leaves the pad**, which is why this
                // is here and not on the pad. The point is taken in the pad's
                // own space, and a handler cannot ask an element where it is,
                // so it is remembered at the press. See [`Viewer::draw_from`].
                if drawing {
                    let at = event.client_coordinates();
                    viewer.write().draw_on_pad((at.x, at.y));
                    return;
                }
                // A stroke of the pen goes on wherever the pointer goes, and
                // stops at the edge of its page.
                if inking {
                    let at = event.client_coordinates();
                    viewer.write().pen_to((at.x, at.y));
                    return;
                }
                if boxing {
                    let at = event.client_coordinates();
                    viewer.write().area_to((at.x, at.y));
                } else if resizing {
                    let x = event.client_coordinates().x;
                    viewer.write().drag_sidebar(x);
                } else if sweeping {
                    // The pointer has left the page it went down on most of
                    // the time — a sweep of two lines crosses the gap between
                    // pages, and one down the margin is never over a page at
                    // all. So this works in the *content's* coordinates, which
                    // is what the origin recorded at the press is for.
                    let at = event.client_coordinates();
                    viewer.write().sweep_to((at.x, at.y));
                    let rolling = viewer.write().roll_sweep();
                    start_roll(rolling);
                } else {
                    // Kept for a pinch, which arrives with no position.
                    let at = event.client_coordinates();
                    viewer.read().pointer.set(Some((at.x, at.y)));
                    // A comment and its passage, lit together. Written only
                    // when it changes: this runs on every move.
                    let hot = viewer.read().note_under((at.x, at.y));
                    if hot != viewer.read().hot_note {
                        viewer.write().hot_note = hot;
                    }
                    // A reference with no link behind it, rested on as a
                    // link is. Written only when the pointer comes onto one
                    // or leaves the one it was on.
                    let under = viewer.read().reference_under((at.x, at.y));
                    let glanced = viewer.read().glanced_reference();
                    let moved = match (&under, glanced) {
                        (Some((page, reference, _)), Some((on, from, true))) => {
                            (*page, reference.from) != (on, from)
                        }
                        (Some(_), _) => true,
                        (None, glanced) => glanced.is_some_and(|(_, _, on)| on),
                    };
                    if moved {
                        viewer.write().hover_reference(under);
                    }
                    // The pointer on the link's card keeps it up.
                    let on_card = viewer.read().glance_hold_changes((at.x, at.y));
                    match on_card {
                        Some(true) => viewer.write().hold_glance(),
                        Some(false) => viewer.write().leave_glance(),
                        None => {}
                    }
                    // The top edge of the window, reached for. See
                    // [`Viewer::reach_for_toolbar`] — it does nothing at all
                    // while the toolbar is up, which is almost always.
                    let y = at.y;
                    if viewer.read().peek_changes(y) {
                        viewer.write().reach_for_toolbar(y);
                    }
                }
            },
            // Blitz makes the click after this handler has run, and makes none
            // if the default action is prevented.
            onmouseup: move |event| {
                // Letting go of a ⌃-click is not a click either: the menu it
                // opened may have come up under the pointer.
                if viewer.write().let_go() || asks_for_context(&event) {
                    event.prevent_default();
                }
            },
            if toolbar_on {
                Toolbar {
                    viewer,
                    frame: frame.clone(),
                    pick: pick.clone(),
                    printer: printer.clone(),
                    reveal: reveal.clone(),
                    clip: clip.clone(),
                }
            }
            // With the toolbar away there is no Search chip to hang under, so
            // the card comes up to meet the window's edge at the right.
            if find_open && !toolbar_on {
                FindCard { viewer, place: "top: 8px; right: 10px;", on_bar: false }
            } else if find_open && bar_tight {
                FindCard { viewer, place: "top: 54px; right: 10px;", on_bar: false }
            }
            div { class: "body",
            if empty {
                Start { viewer, pick: pick.clone(), frame: frame.clone() }
            }
            if empty && menu == Some(Menu::Title) {
                {title_menu(viewer)}
            }
            if menu == Some(Menu::Pages) {
                {pages_menu(viewer)}
            }
            if sidebar_open && !presenting && !empty {
                Sidebar {
                    viewer,
                    chosen: chosen.clone(),
                }
            }
            if !empty {
            div {
                class: if as_text { "viewer as-text" } else { "viewer" },
                onmounted: move |_| resize_from_window(viewer),
                // **The middle button drops the anchor**, and the press is
                // kept here rather than left to bubble: the root ends the
                // gesture on any press, and this is the one press that
                // begins one. See the stationary scroll in `Viewer`.
                onmousedown: move |event| {
                    // A right-click between the pages, which is about the
                    // document and the page being read. On one, the page's
                    // own handler has answered and stopped it.
                    if asks_for_context(&event) && !viewer.read().press_spent() {
                        event.stop_propagation();
                        let at = event.client_coordinates();
                        let page = viewer.read().page();
                        viewer.write().open_context(page, None, (at.x, at.y));
                        return;
                    }
                    if event.trigger_button() != Some(dioxus::html::input_data::MouseButton::Auxiliary) {
                        return;
                    }
                    event.stop_propagation();
                    let at = event.client_coordinates();
                    start_still(viewer.write().hold_still((at.x, at.y)));
                },
                // The root's own `onwheel` ends the stationary scroll.
                onwheel: move |event| {
                    // **⌃-wheel and ⌘-wheel are zoom**, which is how a mouse
                    // with no pinch says it and how winit reports a pinch on
                    // the platforms that do not send a gesture. The factor is
                    // exponential in the distance, so a fast flick and a slow
                    // drag arrive at the same place per pixel.
                    if crate::keymap::command(event.modifiers())
                        || event.modifiers().ctrl()
                    {
                        let down = match event.delta() {
                            WheelDelta::Pixels(delta) => delta.y,
                            WheelDelta::Lines(delta) => delta.y * LINE,
                            WheelDelta::Pages(delta) => {
                                delta.y * viewer.read().layout.viewport.height
                            }
                        };
                        let capped = down.clamp(-60.0, 60.0);
                        let at = event.client_coordinates();
                        viewer.read().pointer.set(Some((at.x, at.y)));
                        viewer.write().zoom_by((capped / 320.0).exp());
                        return;
                    }
                    // A trackpad sends pixels and a mouse sends lines; both
                    // arrive here. The sign is the platform's, not the DOM's:
                    // winit hands over a negative y for reading forwards and
                    // Blitz's own scroller negates it, so this does too.
                    let (across, down) = match event.delta() {
                        WheelDelta::Pixels(delta) => (delta.x, delta.y),
                        WheelDelta::Lines(delta) => (delta.x * LINE, delta.y * LINE),
                        WheelDelta::Pages(delta) => {
                            let height = viewer.read().layout.viewport.height;
                            (delta.x * height, delta.y * height)
                        }
                    };
                    // **A wheel that moves nothing is not a scroll.** macOS
                    // sends one when two fingers land on the trackpad, which
                    // is how every pinch begins, and it would flash the pill.
                    if across == 0.0 && down == 0.0 {
                        return;
                    }
                    // The other axis, which only ever has anything in it when
                    // the reader has zoomed past the width of the window.
                    // macOS turns ⇧-wheel into one of these before winit sees
                    // it, so this is both gestures.
                    if across != 0.0 {
                        viewer.write().pan(-across);
                    }
                    viewer.write().wheel_nudge(-down);
                },
                div {
                    class: "pages",
                    style: "width: {content_width}px; height: {content_height}px;",
                    // The one thing the reader can see and the DOM cannot
                    // say. Everything else the harness asserts on is text in
                    // the toolbar, which is better because it is what somebody
                    // reading the screen would check; a scroll offset is a
                    // number with no pixels of its own.
                    "data-scroll": "{scroll_top}",
                    // The sheets the text view's pages lie on. A page there
                    // is its text alone.
                    if as_text {
                        for placed in &boxes {
                            div {
                                key: "s{placed.index}",
                                class: "text-sheet",
                                style: "top: {placed.top - scroll_top - sheet}px; left: {placed.left - scroll_left - sheet}px; width: {placed.width + 2.0 * sheet}px; height: {placed.height + 2.0 * sheet}px;",
                            }
                        }
                    }
                    for placed in boxes {
                        Page {
                            // The page, its view and which document it is of.
                            // Not its size and not its colours: a page redraws
                            // itself at a new size or in a new theme, showing
                            // the old texture until the new one lands — see
                            // `page.rs`. With the theme in the key, ⌘D would
                            // blank every page until pdfium had drawn each
                            // again.
                            key: "{placed.index}:{opened}:{as_text}",
                            chosen: chosen.clone(),
                            index: placed.index,
                            text: as_text.then(|| AsText {
                                leaf: placed.leaf,
                                paper: placed.paper,
                                number: placed.number,
                                zoom: text_zoom,
                                margin: sheet,
                                around: placed.around,
                            }),
                            top: placed.top - scroll_top,
                            left: placed.left - scroll_left,
                            width: placed.width,
                            height: placed.height,
                            hits: placed.hits,
                            changes: placed.changes,
                            kept: placed.kept,
                            links: placed.links,
                            notes: placed.notes,
                            underlined: placed.underlined,
                            opened: placed.opened,
                            pinning: placed.pinning,
                            selected: placed.selected,
                            swatches: placed.swatches,
                            area: placed.area,
                            ink: placed.ink,
                            commenting: placed.commenting,
                            fields: placed.fields,
                            words: placed.words,
                            unseen: placed.unseen,
                            filling: placed.filling,
                            drawn: placed.drawn,
                            colours: offered_colours.clone(),
                            commentable,
                            lookup: lookup.clone(),
                            style,
                            styles_open,
                            offering,
                            view,
                            viewer,
                            away: away.clone(),
                            clip: clip.clone(),
                        }
                    }
                    // Where the link under the pointer leads. See
                    // [`Viewer::glance_card`].
                    if let Some(card) = glance {
                        GlanceView { key: "{card.rest}", chosen: chosen.clone(), card, viewer }
                    }
                    // The comments, beside the pages they are on, in words:
                    // who, when, and what they said. See [`comment_cards`].
                    for (at, card) in cards.into_iter().enumerate() {
                        {
                            let said = byline(&card.note);
                            // Its highlight's colour as the page shows it, so
                            // the card says which passage it is about.
                            let stripe = card.note.colour.map_or(String::new(), |colour| {
                                format!(" border-color: {};", crate::palette::hex(wearing.on_page(colour)))
                            });
                            let hot = hot_note.is_some_and(|(key, _)| key == (card.page, card.note.rect));
                            let spot = (card.page, card.note.rect);
                            let editing = editing_note == Some(spot);
                            let capped = card.capped.is_some() && !editing;
                            let tallest = card.capped.filter(|_| capped).map_or(String::new(), |most| {
                                format!(" max-height: {most}px;")
                            });
                            let text_class = if capped { "note-card-text scrolls" } else { "note-card-text" };
                            let class = match (editing, hot) {
                                (true, _) => "note-card editing",
                                (false, true) => "note-card hot",
                                (false, false) => "note-card",
                            };
                            rsx! {
                                div {
                                    key: "c{at}",
                                    class,
                                    style: "position: absolute; top: {card.top - scroll_top}px; left: {card.left - scroll_left}px; width: {card.width}px;{stripe}{tallest}",
                                    // A card whose words scroll takes the
                                    // wheel for them. See [`Card::capped`].
                                    onwheel: move |event| if capped { menus::keep_wheel(viewer, &event) },
                                    // Its field is the edit area: a press in
                                    // it must not reach the root, which would
                                    // call the comment done.
                                    onmousedown: move |event| if editing { event.stop_propagation() },
                                    // A click is a right-click, and a double
                                    // click writes in the card itself.
                                    onclick: move |event| if !editing {
                                        let at = event.client_coordinates();
                                        viewer.write().open_note_menu(spot.0, spot.1, (at.x, at.y));
                                    },
                                    ondoubleclick: move |event| if !editing {
                                        let at = event.client_coordinates();
                                        viewer.write().edit_note(spot, (at.x, at.y));
                                    },
                                    div { class: "note-card-by", "{said}" }
                                    if editing {
                                        NoteField { viewer, draft: note_draft.clone(), width: card.width }
                                    } else {
                                        div { class: text_class, "{card.note.text}" }
                                        // A double click edits too, which
                                        // nothing on screen says.
                                        div { class: "note-card-actions",
                                            button {
                                                class: "chip action note-card-edit",
                                                onclick: move |event| {
                                                    event.stop_propagation();
                                                    let at = event.client_coordinates();
                                                    viewer.write().edit_note(spot, (at.x, at.y));
                                                },
                                                "Edit"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    // The passage of the comment the pointer is on. See
                    // [`Viewer::note_under`].
                    if let Some((passage, ring)) = hot_ring {
                        div {
                            class: "note-passage",
                            style: "position: absolute; top: {passage.top - scroll_top - 3.0}px; left: {passage.left - scroll_left - 3.0}px; width: {passage.width + 6.0}px; height: {passage.height + 6.0}px;{ring}",
                        }
                    }
                    if let Some(menu) = mark_menu {
                        {
                            let colours = match menu.lines {
                                _ if !menu.inks.is_empty() => &menu.inks.clone(),
                                true => &line_colours,
                                false => &markup_colours,
                            };
                            mark_menu_rows(viewer, menu, colours, wearing, &clip, &ink)
                        }
                    }
                }
                // **The scrollbar, drawn over the document and hard against
                // the window's edge.** It is the last child of `.viewer` and
                // carries a `z-index` for the hit-testing reason every other
                // layer in this window does — without it the press goes to
                // the page underneath and begins a sweep.
                //
                // No margin on its right, and that is the requirement rather
                // than a detail: a pointer thrown at the edge of the screen
                // stops at the edge, and a bar an inch short of it is a bar
                // that has to be aimed at.
                // **Where the stationary scroll is anchored.** The one
                // thing on screen saying the gesture is running, and the
                // point the pointer's distance is measured from — so it is
                // drawn at the press, not at the pointer. `chrome()` is what
                // takes it from the window's coordinates into `.body`'s,
                // exactly as the scrollbar's own press does.
                if let Some((anchor_x, anchor_y)) = still_anchor {
                    div {
                        class: "still-anchor",
                        "data-ways": "{ways_open}",
                        style: "left: {anchor_x - STILL_MARK / 2.0}px; top: {anchor_y - chrome - STILL_MARK / 2.0}px;",
                        svg {
                            view_box: "0 0 24 24",
                            width: "{STILL_MARK}",
                            height: "{STILL_MARK}",
                            "aria-hidden": "true",
                            dangerous_inner_html: "{mark}",
                        }
                    }
                }
                // **What makes a popover on a page answer the pointer the
                // frame it appears.** See `.hit-layer`.
                div { class: "hit-layer" }
                // The way back from a link, at the foot of the document. See
                // [`Viewer::back_offer`].
                if let Some(back) = back_offer.clone().filter(|_| !presenting) {
                    div { class: "back-chip",
                        onmousedown: move |event| event.stop_propagation(),
                        onmouseenter: move |_| viewer.write().back_held = true,
                        onmouseleave: move |_| {
                            let mut held = viewer.write();
                            held.back_held = false;
                            held.back_offers += 1;
                        },
                        button {
                            class: "back-go",
                            onclick: move |_| {
                                viewer.write().go_back();
                            },
                            Icon { name: "back", stroke: ink.clone() }
                            "{back}"
                        }
                        button {
                            class: "back-close",
                            "aria-label": "Dismiss",
                            onclick: move |_| viewer.write().dismiss_back(),
                            Icon { name: "close", stroke: ink.clone(), class: "rest" }
                            Icon { name: "close", stroke: danger.clone(), class: "hot" }
                        }
                    }
                }
                if menu == Some(Menu::Context) {
                    if let Some(context) = context.clone() {
                        {context_menu(viewer, context, &reveal, &printer, &clip, &frame, &pick, &away, &ink)}
                    }
                }
                if let Some((thumb_top, thumb_height)) = thumb.filter(|_| bar_up) {
                    div {
                        class: "scrollbar",
                        // Left to bubble on purpose: a press here is still a
                        // press somewhere a menu is not, and the root is what
                        // puts one away.
                        onmousedown: move |event| {
                            viewer.write().press_bar(event.client_coordinates().y);
                        },
                        div {
                            class: if on_bar { "bar-thumb held" } else { "bar-thumb" },
                            "data-thumb": "{thumb_top as i64}:{thumb_height as i64}",
                            style: "top: {thumb_top}px; height: {thumb_height}px;",
                        }
                    }
                }
            }
            }
            }
            // **The way back to a toolbar that is not there.** Nothing is on
            // screen until somebody reaches for the top edge, and then a
            // handle drops in and puts the bar back. The notice that names the
            // key is four seconds long and this is not, which is the
            // difference between a way back and having been told one.
            if presenting && peeking {
                div { class: "peek-line",
                    button {
                        class: "toolbar-peek",
                        onclick: {
                            let frame = frame.clone();
                            move |_| {
                                let full = viewer.write().present(false);
                                frame.ask(Ask::FullScreen(full));
                            }
                        },
                        Icon { name: "close", stroke: ink.clone() }
                        "Stop presenting"
                    }
                }
            }
            if !toolbar_on && !presenting && peeking {
                div { class: "peek-line",
                    button {
                        class: "toolbar-peek",
                        onclick: move |_| viewer.write().toggle_toolbar(),
                        Icon { name: "menubar", stroke: ink.clone() }
                        // One line, with the icon beside it. On two lines the
                        // icon would sit in the gap between them.
                        "Show menu bar"
                    }
                }
            }
            // Where the reader is, while they scroll with the toolbar away —
            // see [`Viewer::flash_pill`].
            // **Beside the scrollbar, not over the middle of the page.**
            // Centred along the lower edge, it would be both hard to read and
            // in the way of what it is describing. The
            // bar is where the reader's eye already is while they are moving,
            // and the pill rides its thumb; with no bar — a document that
            // fits — there is nothing to ride, so it keeps to the corner.
            if pill_up && !presenting {
                div {
                    class: "pill-line",
                    style: match pill_y {
                        Some(y) => format!("top: {y}px; bottom: auto;"),
                        None => String::new(),
                    },
                    div { class: "page-pill", "{pill_text}" }
                }
            }
            if let Some((nib, colour, drawn, redact)) = pen.clone() {
                ink::DrawBar { viewer, nib, colour, drawn, redact, colours: pen_colours.clone(), ink: ink.clone() }
            }
            // The line the toolbar's own way back is written on, which is
            // why it outlives the toolbar — and presenting's, which is the
            // one mode with no other way to say how to leave it.
            if !notice.is_empty() {
                // Over the document, in the top right corner — under the
                // toolbar when there is one and up in its place when there is
                // not, which is the whole of what `tucked` changes. Two
                // elements rather than one because the placing is the outer
                // row's: a flex row does it with no transform, and a transform
                // is not something to lean on in Blitz. See `.notice-line`.
                // And below the find bar while it is open, which hangs in the
                // same corner.
                div { class: match (toolbar_on, find_open) {
                        (true, false) => "notice-line",
                        (false, false) => "notice-line tucked",
                        (true, true) => "notice-line under-find",
                        (false, true) => "notice-line tucked under-find",
                    },
                    // `status` has a screen reader say it as it appears.
                    div { class: "notice", role: "status",
                        "{notice}"
                        if notice_offers {
                            button {
                                class: "chip action notice-open",
                                onmousedown: move |event| event.stop_propagation(),
                                onclick: move |_| viewer.write().open_offered(),
                                "Open"
                            }
                        }
                    }
                }
            }
            // What the document says about itself, in a window rather than a
            // panel for the reason the note beside it is one: it is read once
            // and dismissed.
            if details_open {
                DetailsWindow { viewer }
            }
            // The comparison window, opened by Compare with… or Compare
            // documents…, and by Save as a report… in the Differences tab.
            if report_open {
                ReportWindow { viewer }
            }
            // **The Sign window**: see [`crate::sign`]. A window rather than a
            // panel for the reason the two above are windows — it is opened on
            // purpose, answered, and dismissed — and it is the only one in this
            // reader with a *drawing surface* in it.
            if signing {
                SignWindow { viewer }
            }
            // A document that will not open without a password. It is a
            // window for the reason the two above are: it is the only thing on screen worth
            // attending to, and the answer decides whether there is a document
            // at all.
            if locked {
                PasswordWindow { viewer, frame: frame.clone() }
            }
            if protecting {
                ProtectWindow { viewer }
            }
            // And Settings, over all of it. Last in the root so that it is
            // last in paint order too — Blitz paints by the rules, and a
            // scrim that comes before the document is a scrim behind it.
            // The page organiser, over the whole window. Under Settings and
            // the questions, which it can open.
            if organising {
                crate::organiser::OrganiserView { viewer }
            }
            // What a document being dragged over the window looks like. Over
            // everything but Settings, the organiser included, and outside
            // `.body` so that it covers the panel and the toolbar too: the
            // promise is "anywhere in this window", which has to be true of
            // the whole window.
            if let Some(takeable) = dragging {
                div { class: if takeable { "drop-hint" } else { "drop-hint refused" },
                    span { class: "drop-hint-word",
                        {match (takeable, organising) {
                            (true, true) => "Drop to add",
                            (true, false) => "Drop to open",
                            (false, _) => "That is not a PDF or a picture",
                        }}
                    }
                }
            }
            if settings_open {
                crate::prefs::Settings { viewer, frame: frame.clone() }
            }
            // The highlight palettes, edited: over Settings, which opens it
            // too. A window for the theme editor's reason: a full picker under
            // a swatch on a page would hang off the passage and off the edge
            // of the window with it.
            if colours_open {
                crate::prefs::MarkupColours { viewer }
            }
            // Over Settings, because the editor's Delete opens it from there.
            if asking {
                crate::prefs::Ask { viewer }
            }
            // Over every window, because it is opened from one.
            if copy_menu {
                CopyMenu { viewer, clip: clip.clone() }
            }
        }
    }
}

/// The window with nothing in it: what a reader sees before there is a
/// document, and after they have put one down.
///
/// The name, one line under it, the button that opens a document, the last
/// six read with the page each was left on, and the sentence saying a
/// document can be dropped on the window. It *replaces* the document region
/// rather than being laid over it, which is one fewer thing on screen.
///
/// Three other things rest on it: ⌘N opens a window here rather than on the
/// document already in front of somebody, `Handover::Fill` has an idle window
/// to fill, and a document can be closed without closing its window.
#[component]
fn Start(viewer: Signal<Viewer>, pick: Pick, frame: Frame) -> Element {
    // Read once for the render, like everything else the toolbar reads: this
    // is a file on the disk, and the alternative is reading it per row.
    let recents = viewer.read().recents();
    let chord = viewer.read().chord_for(crate::keymap::Action::Open);
    let no_recents = recents.is_empty();
    let decorative = viewer.read().decorative_title();
    // The screen stands on the surround, so it wears the theme as the
    // surround does: a light theme on a dark surround writes in its paper.
    let palette = viewer.read().palette().on_surround();
    let variables = crate::styles::variables(&palette);
    let ink = crate::palette::hex(palette.muted());
    let danger = crate::palette::hex(palette.negative());
    let accent = crate::palette::hex(palette.accent);
    // The owl's body is what is behind it.
    let fill = crate::palette::hex(palette.surround);
    let open = {
        let pick = pick.clone();
        move |_| pick.ask(Opening::Here)
    };
    rsx! {
        div { class: "start", style: "{variables}",
            // The icon's owl on its scroll, and the scroll is the screen: the
            // roll the owl stands on spans everything, the sheet holds it, and
            // a second roll, its curls turned up, closes it. In the theme's
            // own colours. The owl's lines are in the labels' ink, which sits
            // between the theme's text and its paper, so it is darker than the
            // surround on a light theme and lighter on a dark one. Its beak is
            // in the text colour, and its eyes and the scroll are in the
            // accent. At 0.17px a unit of `app-icon.svg`, as `.start-roll` and
            // `.start-sheet` are.
            div { class: "start-scroll",
                svg {
                    class: "start-owl",
                    view_box: "-240 -542 480 696",
                    width: "81.6",
                    height: "118.3",
                    fill: "none",
                    stroke: "{ink}",
                    stroke_width: "13",
                    stroke_linecap: "round",
                    stroke_linejoin: "round",
                    "aria-hidden": "true",
                    dangerous_inner_html: crate::icons::owl(&fill, &accent),
                }
                Roll { ink: accent.clone(), bottom: false }
                div { class: "start-sheet",
            div { class: "start-inner",
                // A right-click on the title asks whether it is plain or
                // decorative. See [`title_menu`].
                div {
                    class: if decorative { "start-title decorative" } else { "start-title" },
                    onmousedown: move |event| {
                        if asks_for_context(&event) {
                            event.stop_propagation();
                            let at = event.client_coordinates();
                            let mut held = viewer.write();
                            held.close_menu();
                            held.title_menu_at = (at.x, at.y);
                            held.menu = Some(Menu::Title);
                        }
                    },
                    h1 { class: "start-name", "Moonowl" }
                    p { class: "start-sub", "A calm place to read." }
                }
                div { class: "start-actions",
                    button {
                        class: "start-open",
                        onclick: open,
                        // The label's own colour, which is `--accent-contrast`
                        // and not the theme's paper: the two are close on a dark
                        // theme and are not the same colour, and `.btn-primary`
                        // names the first.
                        Icon { name: "folder", stroke: crate::palette::hex(palette.accent_contrast()) }
                        "Open a document"
                    }
                    // The page organiser, which needs no document open: the
                    // way to merge files or split one, said in those words.
                    // Beside it, two documents compared, for a report.
                    div { class: "start-more",
                        button {
                            class: "start-combine",
                            onclick: move |_| viewer.write().combine_files(),
                            Icon { name: "pages", stroke: ink.clone() }
                            "Combine or split…"
                        }
                        button {
                            class: "start-combine start-compare",
                            onclick: move |_| viewer.write().compare_documents(),
                            Icon { name: "text", stroke: ink.clone() }
                            "Compare documents…"
                        }
                    }
                }
                if !recents.is_empty() {
                    div { class: "recents",
                        div { class: "recents-head",
                            span { class: "recents-title", "Recently read" }
                            button {
                                class: "recents-clear",
                                onclick: move |_| viewer.write().ask_clear_recents(),
                                span { "Clear list" }
                            }
                        }
                        for entry in recents {
                            div {
                                key: "{entry.path}",
                                class: "recent",
                                button {
                                    class: "recent-open",
                                    // The whole row opens it. The × beside it
                                    // is a button of its own rather than a
                                    // click this one has to tell apart by
                                    // where it landed.
                                    onclick: {
                                        let path = entry.path.clone();
                                        move |_| {
                                            viewer.write().open_here(&path);
                                        }
                                    },
                                    Icon { name: "document", stroke: ink.clone() }
                                    span { class: "recent-name", "{entry.title}" }
                                    // Where they stopped, in a column of its
                                    // own — on every row rather than only the
                                    // ones past page one, so the list has a
                                    // straight edge.
                                    span { class: "recent-page", "p. {entry.label}" }
                                }
                                button {
                                    class: "recent-forget",
                                    "aria-label": "Remove from this list",
                                    onclick: {
                                        let path = entry.path.clone();
                                        move |_| viewer.write().forget(&path)
                                    },
                                    Icon { name: "close", stroke: ink.clone(), class: "rest" }
                                    Icon { name: "close", stroke: danger.clone(), class: "hot" }
                                }
                            }
                        }
                    }
                }
                p { class: "start-hint", "Or drop a PDF here" }
                // Without a list of recent documents the sheet has room for
                // one more line, and the shortcut works in any window.
                if no_recents && !chord.is_empty() {
                    p { class: "start-tip", "You can also press {chord} anywhere." }
                }
            }
                }
                Roll { ink: accent.clone(), bottom: true }
            }
        }
    }
}

/// One roll of the start screen's scroll: the icon's, a capsule with a curl
/// inside each end, stretched to the sheet's width. The bottom one is the top
/// one upside down, its curls turned up into the sheet.
#[component]
fn Roll(ink: String, bottom: bool) -> Element {
    let flip = if bottom {
        r#" transform="scale(1,-1)""#
    } else {
        ""
    };
    rsx! {
        div { class: "start-roll",
            for (side , sweep) in [("left", 0), ("right", 1)] {
                svg {
                    class: "start-curl {side}",
                    view_box: "-53.25 -53.25 106.5 106.5",
                    fill: "none",
                    stroke: "{ink}",
                    stroke_width: "16.5",
                    stroke_linecap: "round",
                    "aria-hidden": "true",
                    dangerous_inner_html: format!(r#"<path{flip} d="M0,45 A22,22 0 0 {sweep} 0,1"/>"#),
                }
            }
        }
    }
}

/// A signature, drawn: an SVG `polyline` per stroke, with round caps and joins
/// so a name looks written rather than plotted.
///
/// `literal` is the difference between the pad and the list. In the list a
/// signature is stretched to its box, which is what it will look like on the
/// page. The pad must not do that: stretching what is being drawn as it is
/// drawn moves the ink out from under the hand, and the second stroke lands
/// where the first has just been dragged away from.
#[component]
pub(crate) fn Scrawl(
    signature: crate::sign::Signature,
    width: f64,
    height: f64,
    /// What the strokes are drawn in — a string, as an icon's is: an inline
    /// `<svg>` has no cascade behind it. See [`Icon`].
    ink: String,
    #[props(default)] literal: bool,
) -> Element {
    // Fitted into the box, or taken as written. **One scale either way**, which
    // is the same rule `sign::place` follows and for the same reason: the
    // strokes are height-normalised, so x and y are in one unit and scaling
    // them differently is what turns a name into a scribble.
    let aspect = signature.aspect();
    let (scale, drawn_width, drawn_height) = if literal {
        // The pad's own space, where a point is already a pixel.
        (1.0, width, height)
    } else {
        // Whichever of the two constraints binds first, so a wide signature in
        // a short box is fitted across rather than clipped.
        let fitted = height.min(width / aspect.max(f64::EPSILON));
        (fitted, fitted * aspect, fitted)
    };
    let across = (width - drawn_width) / 2.0;
    let down = (height - drawn_height) / 2.0;
    let lines: Vec<String> = signature
        .strokes
        .iter()
        .filter(|stroke| !stroke.is_empty())
        .map(|stroke| {
            stroke
                .iter()
                .map(|point| {
                    format!(
                        "{:.2},{:.2}",
                        across + point[0] * scale,
                        down + point[1] * scale
                    )
                })
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect();
    rsx! {
        svg {
            class: "scrawl",
            width: "{width}",
            height: "{height}",
            view_box: "0 0 {width} {height}",
            for (at, points) in lines.iter().enumerate() {
                polyline {
                    key: "{at}",
                    points: "{points}",
                    fill: "none",
                    stroke: "{ink}",
                    "stroke-width": "2",
                    "stroke-linecap": "round",
                    "stroke-linejoin": "round",
                }
            }
        }
    }
}

/// What the popover calls a style of mark.
fn style_name(style: crate::markup::Style) -> &'static str {
    match style {
        crate::markup::Style::Underline => "Underline",
        crate::markup::Style::Strikeout => "Strike out",
        crate::markup::Style::Area => "Box",
        _ => "Highlight",
    }
}

/// The tick of a menu item that is in force. A screen reader says it too.
#[component]
pub(crate) fn Tick(on: bool, stroke: String) -> Element {
    rsx! {
        span { class: "menu-tick", "aria-label": on.then_some("Chosen"),
            if on { Icon { name: "check", stroke } }
        }
    }
}

/// One icon, at the size the chrome wants it.
///
/// **The colour is an attribute rather than `currentColor`, and that is
/// Blitz's shape rather than a choice.** An inline `<svg>` is not laid out as
/// elements: `construct.rs` hands the subtree's `outer_html` to usvg, which has
/// no CSS cascade and no idea what `color` its button resolved to. So the
/// theme's shade goes in as `stroke`, and what a browser gives for free — an
/// icon following its label through hover — has to be passed down.
#[component]
pub(crate) fn Icon(
    name: &'static str,
    #[props(default)] stroke: Option<String>,
    /// Beside `icon`: `hot` or `rest` for the pair a hover swaps.
    #[props(default)]
    class: &'static str,
) -> Element {
    // A name nothing draws is nothing drawn, rather than a panic.
    let Some(body) = crate::icons::path(name) else {
        return rsx! {};
    };
    let stroke = stroke.unwrap_or_else(|| "currentColor".to_string());
    rsx! {
        svg {
            class: "icon {class}",
            view_box: "0 0 24 24",
            width: "16",
            height: "16",
            fill: "none",
            stroke: "{stroke}",
            // And `color`, because two of these icons fill part of themselves
            // with `currentColor` — the theme circle's dark half, and the
            // cog's centre. usvg resolves that against the `color` property on
            // the element or an ancestor and falls back to black, which on a
            // dark theme is a hole in the middle of the icon.
            color: "{stroke}",
            stroke_width: "1.7",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            dangerous_inner_html: "{body}",
        }
    }
}

/// The room the highlight colours take beside a selection, a little more
/// than they need with every button showing.
const POPOVER_ROOM: f64 = 600.0;

/// How wide a card is where there is no room for it beside the page, and it
/// is written under the line instead.
const NOTE_FLOATS: f64 = 260.0;

/// The choices of a list in a form, under the field on the page, or over it
/// where there is more room above. `top` is how far down the window the page
/// begins. `draft` is the choices made, which is what this renders again for.
#[component]
fn FormList(viewer: Signal<Viewer>, area: Rect, top: f64, draft: String) -> Element {
    // Not `read`, or it would render again on every frame of a scroll.
    let held = viewer.peek();
    let Some(filling) = held.filling.clone() else {
        return rsx! {};
    };
    let Some(field) = filling.list().cloned() else {
        return rsx! {};
    };
    let typed = matches!(
        field.kind,
        crate::render::FieldKind::List { typed: true, .. }
    );
    let above = top + area.top;
    let below = held.layout.viewport.height - above - area.height;
    let accent = crate::palette::hex(held.palette().accent);
    drop(held);
    // The menu's padding and border, and a row for each choice.
    let rows = field.choices.len() + usize::from(typed);
    let whole = rows as f64 * menus::MENU_ROW + 14.0;
    let over = below < whole.min(FORM_LIST_TALL) && above > below;
    let room = if over { above } else { below } - 12.0;
    let tall = whole
        .min(FORM_LIST_TALL)
        .min(room.max(menus::MENU_ROW * 2.0));
    let at = match over {
        true => area.top - tall - 4.0,
        false => area.top + area.height + 4.0,
    };
    let focus = move |event: MountedEvent| {
        let task = event.data().set_focus(true);
        spawn(async move {
            let _ = task.await;
        });
    };
    rsx! {
        div {
            class: "menu form-list",
            role: "menu",
            "aria-label": "Choices",
            "data-keyboard": "form",
            style: "top: {at}px; left: {area.left}px; min-width: {area.width.max(160.0)}px; height: {tall}px;",
            onmounted: focus,
            onmousedown: move |event| event.stop_propagation(),
            onwheel: move |event| if tall < whole { menus::keep_wheel(viewer, &event) },
            // The arrows, and Enter on a line, are the shell's to answer. See
            // [`keys_on_controls`].
            onkeydown: move |event: KeyboardEvent| {
                if matches!(event.key(), Key::Escape | Key::Tab | Key::Enter) {
                    event.stop_propagation();
                    viewer.write().save_field();
                }
            },
            for (at, choice) in field.choices.iter().enumerate() {
                button {
                    key: "{at}",
                    class: if filling.picked.contains(&at) { "menu-item on" } else { "menu-item" },
                    "data-choice": "{at}",
                    onclick: move |_| viewer.write().pick(at),
                    Tick { on: filling.picked.contains(&at), stroke: accent.clone() }
                    span { class: "menu-label", "{choice.label}" }
                }
            }
            if typed {
                button {
                    class: "menu-item",
                    "data-choice": "typed",
                    onclick: move |_| viewer.write().type_instead(),
                    span { class: "menu-tick" }
                    span { class: "menu-label", "Something else…" }
                }
            }
        }
    }
}

/// The tallest a form's list opens, about nine lines. A longer one scrolls.
const FORM_LIST_TALL: f64 = 329.0;

/// The text field of a form being typed in, over the field on the page.
/// One line or several, as the field is; the words are a little smaller
/// than the field is tall, so that they fit as pdfium will draw them.
#[component]
fn FormField(viewer: Signal<Viewer>, area: Rect, draft: String) -> Element {
    let multiline = (viewer.peek().filling.as_ref()).is_some_and(|f| {
        matches!(
            &f.goes,
            forms::Goes::Field(crate::render::Field {
                kind: crate::render::FieldKind::Text { multiline: true },
                ..
            })
        )
    });
    // On a view turned a quarter the field is drawn turned, and the box the
    // words are typed into stays upright over its middle, at the field's
    // own shape. The sum of the sides is the same either way round.
    // A line added to the page is laid out as it is seen already.
    let filling = viewer.peek().filling.clone();
    let field = filling.as_ref().map(|f| f.rect);
    let scale = field.map_or(1.0, |f| (area.width + area.height) / (f.width + f.height));
    let (width, height) = match filling {
        Some(f) if matches!(f.goes, forms::Goes::Field(_)) => {
            (f.rect.width * scale, f.rect.height * scale)
        }
        _ => (area.width, area.height),
    };
    let (left, top) = (
        area.left + (area.width - width) / 2.0,
        area.top + (area.height - height) / 2.0,
    );
    let size = match multiline {
        true => 12.0 * scale,
        false => (12.0 * scale).min(height * 0.7),
    };
    let style = format!(
        "position: absolute; top: {top}px; left: {left}px; width: {width}px; height: {height}px; font-size: {size:.1}px;",
    );
    let keys = move |event: KeyboardEvent| {
        let key = event.key();
        match key {
            Key::Enter if !multiline || crate::keymap::command(event.modifiers()) => {
                event.stop_propagation();
                event.prevent_default();
                // Words refused before are tried once more, since the reader
                // may have done something about it.
                if let Some(filling) = viewer.write().filling.as_mut() {
                    filling.refused = None;
                }
                viewer.write().save_field();
            }
            // Tab takes the keyboard to the next button, so the field is
            // done with, as a press elsewhere is done with it.
            Key::Escape | Key::Tab => {
                event.stop_propagation();
                viewer.write().save_field();
            }
            _ if crate::keymap::edits_a_field(&key, event.code(), event.modifiers()) => {
                event.stop_propagation()
            }
            _ if crate::keymap::plain(event.modifiers()) || key == Key::Enter => {
                event.stop_propagation()
            }
            _ => {}
        }
    };
    let focus = move |event: MountedEvent| {
        let task = event.data().set_focus(true);
        spawn(async move {
            let _ = task.await;
        });
    };
    rsx! {
        if multiline {
            textarea {
                class: "form-field",
                style: "{style}",
                value: "{draft}",
                "aria-label": "Text field",
                "data-keyboard": "form",
                "data-caret": "end",
                onmounted: focus,
                onmousedown: move |event| event.stop_propagation(),
                oninput: move |event| viewer.write().type_field(&event.value()),
                onkeydown: keys,
            }
        } else {
            input {
                class: "form-field",
                r#type: "text",
                style: "{style}",
                value: "{draft}",
                "aria-label": "Text field",
                "data-keyboard": "form",
                "data-caret": "end",
                onmounted: focus,
                onmousedown: move |event| event.stop_propagation(),
                oninput: move |event| viewer.write().type_field(&event.value()),
                onkeydown: keys,
            }
        }
    }
}

/// A comment edited in its own card: the words, and Done. Enter is a new
/// line, as it is in every other place words are written, and ⌘Enter (Ctrl
/// off the Mac) is Done; so is Escape, since what was typed is never lost to
/// a key, and ⌘Z takes a comment back.
#[component]
fn NoteField(
    viewer: Signal<Viewer>,
    draft: String,
    width: f64,
    /// At most this many lines before the words scroll, where the card it is
    /// in holds fewer than the window does. See [`MENU_NOTE_LINES`].
    #[props(default)]
    lines: Option<usize>,
    /// Whether the words are a picture's description, which Place puts on
    /// the page with them. See [`Viewer::describe_picture`].
    #[props(default)]
    picture: bool,
) -> Element {
    // As tall as the words it holds, and a line to spare: Edit never shrinks
    // the card. The card's padding and border are the 24, the field's the 14.
    // But never taller than the window, past which the words scroll in the
    // field, which keeps its caret in sight: the card's padding, who wrote
    // it, Done and the field's own padding are the 83. See [`Card::capped`].
    let tallest = viewer.peek().layout.viewport.height - 2.0 * CARD_MARGIN;
    let most = (((tallest - 83.0) / 22.0) as usize).max(2);
    let wanted = note_lines(&draft, width - 24.0 - 14.0) + 1;
    let rows = wanted.min(most).min(lines.unwrap_or(usize::MAX));
    let capped = wanted > rows;
    rsx! {
        textarea {
            class: "note-card-field",
            rows: "{rows}",
            value: "{draft}",
            "aria-label": if picture { "Description" } else { "Comment" },
            "data-keyboard": "comment",
            "data-caret": "end",
            onmounted: move |event| {
                let task = event.data().set_focus(true);
                spawn(async move { let _ = task.await; });
            },
            oninput: move |event| viewer.write().type_comment(&event.value()),
            // Its words, not the document, while they scroll.
            onwheel: move |event| if capped { menus::keep_wheel(viewer, &event) },
            onkeydown: move |event| {
                let key = event.key();
                let plain = crate::keymap::plain(event.modifiers());
                match key {
                    Key::Enter if crate::keymap::command(event.modifiers()) || event.modifiers().ctrl() => {
                        event.stop_propagation();
                        event.prevent_default();
                        let _ = viewer.write().save_comment();
                    }
                    // Kept, as a press elsewhere keeps it: ⌘Z takes it back.
                    // A picture's description is not: Escape puts the
                    // picture away unplaced. "Break the signature?" is above
                    // the field, so Escape answers it first, as it does
                    // everywhere else.
                    Key::Escape => {
                        event.stop_propagation();
                        if viewer.write().close_asking() || viewer.write().drop_picture() {
                            return;
                        }
                        if viewer.write().save_comment() {
                            viewer.write().close_mark();
                        }
                    }
                    _ if crate::keymap::edits_a_field(&key, event.code(), event.modifiers()) => event.stop_propagation(),
                    _ if plain || key == Key::Enter => event.stop_propagation(),
                    _ => {}
                }
            },
        }
        div { class: "note-card-actions",
            button {
                class: "chip action primary note-card-done",
                onclick: move |_| {
                    let _ = viewer.write().save_comment();
                },
                if picture { "Place" } else { "Done" }
            }
        }
    }
}

/// One page, in its place.
#[component]
fn Page(
    chosen: Chosen,
    index: usize,
    /// Its words set as text, in place of the page as it is printed.
    text: Option<AsText>,
    top: f64,
    left: f64,
    width: f64,
    height: f64,
    /// Where the matches on this page are, in CSS pixels from its top left,
    /// and which of them the reader is on.
    ///
    /// **These are nodes, not pixels.** There is no text layer here: a match
    /// is a rectangle in PDF points, so it is a `div` over the page and
    /// the glyphs underneath are the ones pdfium drew.
    hits: Vec<(Rect, bool)>,
    /// What changed since the other version, each with its class: words
    /// added, or a bar where words were removed.
    changes: Vec<(Rect, &'static str, usize)>,
    /// Highlights the file could not take, drawn over the page since pdfium
    /// has nothing of them to draw: the rectangle and the colour as written.
    kept: Vec<(Rect, String)>,
    /// The notes on this page, in the same space as the links.
    notes: Vec<(Rect, crate::render::Note)>,
    /// The lines of its comments that have no card. See [`Placed::underlined`].
    underlined: Vec<(Rect, String, crate::render::Note)>,
    /// The note opened on it. See [`Placed::opened`].
    opened: Option<(Rect, crate::render::Note)>,
    /// The sticky note being written on this page, or a picture's
    /// description. See [`Placed::pinning`].
    pinning: Option<(Rect, String, bool)>,
    /// The document's own links on this page, in the same space as `hits`.
    ///
    /// A node each, for the reason the highlights are nodes: there is no text
    /// layer here to hang an anchor off, and a rectangle is what a link
    /// actually is in the file.
    links: Vec<(Rect, Target)>,
    /// What the reader has swept over, on this page.
    ///
    /// Rectangles like the matches. On the GPU the words under them are
    /// ramped to the theme's selection ink by [`crate::gpu::Recolorer::select`];
    /// these are what is pressed and what the software path paints.
    selected: Vec<Rect>,
    /// Where the colour popover goes on this page, when it is on this page.
    ///
    /// It hangs off the page rather than the window because that is the space
    /// it is positioned in: under the last line of the selection, which is a
    /// rectangle in the page's own box.
    swatches: Option<Rect>,
    /// The area being boxed on this page, if one is; the swatches then make
    /// a box around it.
    area: Option<Rect>,
    /// The strokes of the pen on this page that pdfium has not drawn yet.
    ink: Vec<ink::Stroke>,
    /// The comment being written in whichever popover is on this page.
    commenting: Option<String>,
    /// The form fields on this page, and the text field being typed in.
    /// See [`Viewer::press_field`].
    fields: Vec<(Rect, crate::render::Field)>,
    filling: Option<(Rect, String, bool)>,
    /// What a screen reader reads on this page. See [`Viewer::words_on`].
    words: Option<words::PageWords>,
    /// Whether the page is mounted for its words alone, and not drawn.
    unseen: bool,
    /// The size this page's texture is drawn at, which is its box except
    /// under a zoom gesture. See [`Viewer::zoom_held_at`].
    drawn: (f64, f64),
    /// The colours it offers. See [`Viewer::markup_colors`].
    colours: Vec<String>,
    /// Whether a comment can be written into the document, so whether the
    /// popover offers one. See [`Viewer::begin_comment`].
    commentable: bool,
    /// The word or short phrase under the selection, which the popover
    /// offers to look up. See [`Viewer::word_to_look_up`].
    lookup: Option<String>,
    /// What the swatches make. See [`Viewer::markup_style`].
    style: crate::markup::Style,
    /// Whether the popover shows its row of styles. See
    /// [`Viewer::markup_styles`].
    styles_open: bool,
    /// Whether selecting text brings the popover up by itself, which its
    /// eye button switches.
    offering: bool,
    /// How this page is turned and how much of it is drawn. Handed to the
    /// widget on every render; see `PageWidget::view`.
    view: crate::layout::View,
    /// Following a link is a jump, and a jump is the viewer's.
    viewer: Signal<Viewer>,
    /// …unless it leads out of the document, which is the window's. See
    /// [`Away`].
    away: Away,
    /// Where the popover's Copy puts the passage. See [`Clip`].
    clip: Clip,
) -> Element {
    // The widget is handed over the first time the attribute is set, so
    // `use_hook` is what keeps a re-render from building a second one — and
    // what makes a page that merely moved keep the texture it has.
    let worn = chosen.get();
    let on_page = move |colour: &String| {
        crate::palette::read_colour(colour)
            .map(|rgb| crate::palette::hex(worn.on_page(rgb)))
            .unwrap_or_else(|| colour.clone())
    };
    let line_on_page = move |colour: &String| {
        crate::palette::read_colour(colour)
            .map(|rgb| crate::palette::hex(worn.line_on_page(rgb)))
            .unwrap_or_else(|| colour.clone())
    };
    // A page in the text view, whose words are drawn by a widget of their own.
    // The key says which of the two a page is, so it never changes under one.
    let shown = use_hook(|| Rc::new(RefCell::new(crate::leaf::Shown::default())));
    if let Some(text) = &text {
        *shown.borrow_mut() = crate::leaf::Shown {
            leaf: text.leaf.clone(),
            paper: text.paper,
        };
    }
    let as_text = text.is_some();
    let (widget, detail, turned) = use_hook(|| {
        let shell = dioxus_core::try_consume_context::<
            std::sync::Arc<dyn blitz_traits::shell::ShellProvider>,
        >();
        let turned = std::rc::Rc::new(std::cell::Cell::new(view));
        if as_text {
            let leaf = crate::leaf::LeafWidget::new(index, shown.clone(), chosen.clone(), shell);
            return (CustomWidgetAttr::new(leaf), None, turned);
        }
        (
            CustomWidgetAttr::new(PageWidget::new(
                index,
                turned.clone(),
                chosen.clone(),
                shell.clone(),
            )),
            // Over it, what is on screen at full size once the page is too
            // big to draw whole. See [`PageWidget::detail`].
            Some(CustomWidgetAttr::new(
                PageWidget::new(index, turned.clone(), chosen.clone(), shell).detail(),
            )),
            turned,
        )
    });
    turned.set(view);
    // Over a boxed area, the swatches make a box.
    use crate::markup::Style;
    let style = if area.is_some() { Style::Area } else { style };

    rsx! {
        div {
            class: "page",
            // Which page this is. The mounting window is the single most
            // load-bearing thing in `layout.rs` and it is invisible from
            // outside without this.
            "data-page": "{index + 1}",
            // The size the texture under this page is drawn at, which is the
            // box's own except while a zoom gesture is running — see
            // [`Viewer::zoom_held_at`]. On the page because nothing else in the
            // DOM says it, and a test without it would have to photograph the
            // difference between sharp and stretched.
            "data-drawn": "{drawn.0}x{drawn.1}",
            style: "position: absolute; top: {top}px; left: {left}px; width: {width}px; height: {height}px;",
            // Where a sweep begins, and the whole of what a page hears from
            // the pointer.
            //
            // **`onclick` and `ondoubleclick` would never fire here.** A page is
            // a custom widget, and `handle_dom_event` forwards an event whose
            // target is a widget straight to the widget and *returns* — so the
            // default action never runs, and `click` and `dblclick` are both
            // default actions of `pointerup`. Handlers still run, the handler
            // phase being before the default action, which is why `onmousedown`
            // works at all. So the second click is counted here; see
            // [`Viewer::begin_sweep`].
            //
            // The rest of the sweep is on the root, because a pointer dragged
            // down a document leaves the page it started on within a line or
            // two.
            onmousedown: move |event| {
                // **The right button asks what can be done here**, and so
                // does ⌃-click on a Mac, which winit reports as the left
                // button with Control held. Kept from the root, which would
                // put the menu straight back away. See [`Viewer::open_context`].
                if asks_for_context(&event) {
                    if viewer.read().press_spent() {
                        return;
                    }
                    event.stop_propagation();
                    let client = event.client_coordinates();
                    let on = viewer.read().on_page(index, (client.x, client.y));
                    viewer.write().open_context(index + 1, on, (client.x, client.y));
                    return;
                }
                // **Only the left button does anything else to a page.** The
                // middle one drops the stationary scroll's anchor. A sweep
                // begun by it would put a stray selection down under the very
                // gesture that is about to do something else.
                if event.trigger_button() != Some(dioxus::html::input_data::MouseButton::Primary) {
                    return;
                }
                // The press that ends a stationary scroll is spent on ending
                // it; the root does that when the press gets there. **And so
                // is the press that puts a menu away**: the View menu stays
                // up on purpose, and the click on the page that closes it
                // would otherwise drop the selection or begin a new one.
                if viewer.read().press_spent() || viewer.read().menu.is_some() {
                    return;
                }
                // **From the window, not from the element**: a press on a link
                // or a note bubbles up here with Blitz's element coordinates
                // relative to *that* box, and a sweep begun on a citation
                // would select text near the page's top left.
                let client = event.client_coordinates();
                let Some(on) = viewer.read().on_page(index, (client.x, client.y)) else {
                    return;
                };
                // **A signature waiting for somewhere to go takes this press
                // instead of the sweep**, and is the first thing a press is
                // asked about: a sweep begun here would put the selection down
                // over the very page the reader is aiming at.
                if viewer.read().placing.is_some() {
                    let mut held = viewer.write();
                    held.press_used = true;
                    held.sign_at(index + 1, on);
                    return;
                }
                // So does the pen, while it is out. See
                // [`Viewer::begin_drawing`].
                if viewer.read().drawing.is_some() {
                    viewer.write().pen_down(index + 1, on);
                    return;
                }
                // With ⌥ (Alt) held, a drag boxes an area instead of
                // selecting words.
                if event.modifiers().alt() {
                    viewer.write().begin_area(index + 1, on);
                    return;
                }
                // With ⌘ (Ctrl elsewhere) held, a click on a reference with
                // no link behind it, such as "[12]" or "Figure 3", follows
                // it, and with ⇧ as well it opens the LaTeX source there.
                // See [`Viewer::follow_reference`] and [`Viewer::source_at`].
                let modifiers = event.modifiers();
                if crate::keymap::command(modifiers) || modifiers.ctrl() {
                    if modifiers.shift() {
                        let mut held = viewer.write();
                        held.press_used = true;
                        held.source_at(index + 1, on);
                        return;
                    }
                    if viewer.write().follow_reference(index + 1, on) {
                        return;
                    }
                }
                viewer.write().begin_sweep(index + 1, on, (client.x, client.y));
            },
            if !unseen {
                object {
                    "data": widget,
                    // A widget laid out at 0×0 is a blank window with nothing to
                    // say why, which is what `display: block` costs to avoid.
                    style: "display: block; width: {width}px; height: {height}px;",
                }
                if let Some(detail) = detail {
                    object {
                        "data": detail,
                        style: "position: absolute; top: 0; left: 0; display: block; width: {width}px; height: {height}px; pointer-events: none;",
                    }
                }
            }
            // Which printed page this is, beside its first line.
            if let Some(text) = &text {
                div {
                    class: "page-number",
                    style: "position: absolute; top: {text.number_top()}px; left: {-text.margin}px; width: {text.number_width()}px; height: {20.0 * text.zoom}px; line-height: {20.0 * text.zoom}px; font-size: {12.5 * text.zoom}px;",
                    "{text.number}"
                }
                for (at, mark) in text.around.iter().cloned().enumerate() {
                    if mark.boxed {
                        div {
                            key: "b{at}",
                            class: "boxed-words",
                            style: "position: absolute; top: {mark.lines.top - 4.0}px; left: {mark.lines.left - 8.0}px; width: {mark.lines.width.min(width - mark.lines.left) + 16.0}px; height: {mark.lines.height + 8.0}px; border-color: {line_on_page(&mark.colour)};",
                        }
                    } else {
                        div {
                            key: "b{at}",
                            class: "drawn-beside",
                            role: "button",
                            "aria-label": "Mark on the page",
                            title: "There is a drawing or a box here on the page",
                            style: "position: absolute; top: {mark.lines.top}px; left: {width + 14.0}px; width: 12px; height: {mark.lines.height}px;",
                            onclick: {
                                let mark = mark.clone();
                                move |event: MouseEvent| {
                                    let at = event.client_coordinates();
                                    viewer.write().open_around(index + 1, mark.clone(), (at.x, at.y));
                                }
                            },
                            div { class: "drawn-bar", style: "background: {line_on_page(&mark.colour)};" }
                        }
                    }
                }
                // A click on a picture goes to it on the page.
                for (at, (place, area)) in text.pictures().into_iter().enumerate() {
                    div {
                        key: "p{at}",
                        class: "cut",
                        role: "button",
                        "aria-label": "Picture. Show it on the page",
                        style: "position: absolute; top: {place.top}px; left: {place.left}px; width: {place.width}px; height: {place.height}px;",
                        onclick: move |_| viewer.write().show_picture(index + 1, area),
                    }
                }
            }
            if let Some(area) = area {
                div {
                    class: "area-box",
                    style: "position: absolute; top: {area.top}px; left: {area.left}px; width: {area.width}px; height: {area.height}px;",
                }
            }
            // The pen's strokes, as the page will show them once pdfium has
            // drawn them. The highlighter's are see-through here: the page
            // multiplies them under the type, which an `<svg>` over the page
            // cannot.
            if !ink.is_empty() {
                svg {
                    class: "ink",
                    width: "{width}",
                    height: "{height}",
                    view_box: "0 0 {width} {height}",
                    style: "position: absolute; top: 0; left: 0;",
                    for (at, stroke) in ink.iter().enumerate() {
                        if stroke.filled {
                            polygon {
                                key: "{at}",
                                class: "redaction",
                                points: ink::polyline(&stroke.points),
                                fill: on_page(&stroke.colour),
                            }
                        } else {
                        polyline {
                            key: "{at}",
                            points: ink::polyline(&stroke.points),
                            fill: "none",
                            stroke: if stroke.highlighter { on_page(&stroke.colour) } else { line_on_page(&stroke.colour) },
                            "stroke-width": "{stroke.width}",
                            "stroke-opacity": if stroke.highlighter { "0.45" } else { "1" },
                            "stroke-linecap": "round",
                            "stroke-linejoin": "round",
                        }
                        }
                    }
                }
            }
            for (at, area) in selected.iter().enumerate() {
                div {
                    key: "s{at}",
                    class: "selected",
                    style: "position: absolute; top: {area.top}px; left: {area.left}px; width: {area.width}px; height: {area.height}px;",
                }
            }
            for (at, (quad, colour)) in kept.iter().enumerate() {
                div {
                    key: "k{at}",
                    class: "kept",
                    style: "position: absolute; top: {quad.top}px; left: {quad.left}px; width: {quad.width}px; height: {quad.height}px; background: {on_page(colour)};",
                }
            }
            for (at, (quad, class, _)) in changes.iter().enumerate() {
                div {
                    key: "c{at}",
                    class: "change {class}",
                    style: "position: absolute; top: {quad.top}px; left: {quad.left}px; width: {quad.width}px; height: {quad.height}px;",
                }
            }
            // What takes a click on one, since the bar where words are
            // missing is too thin to be pressed.
            for (at, (quad, _, number)) in changes.iter().copied().enumerate() {
                div {
                    key: "h{at}",
                    class: "change-hit",
                    "data-shows": "{number}",
                    role: "button",
                    "aria-label": "Difference {number + 1}. Show it in the sidebar",
                    style: "position: absolute; top: {quad.top}px; left: {quad.left - (10.0 - quad.width).max(0.0) / 2.0}px; width: {quad.width.max(10.0)}px; height: {quad.height}px;",
                    onclick: move |_| {
                        let spent = {
                            let held = viewer.read();
                            held.pressed_to_dismiss || held.drawing.is_some()
                        };
                        if !spent {
                            viewer.write().show_change(number);
                        }
                    },
                }
            }
            for (at, (quad, current)) in hits.iter().enumerate() {
                div {
                    key: "{at}",
                    class: if *current { "hit current" } else { "hit" },
                    style: "position: absolute; top: {quad.top}px; left: {quad.left}px; width: {quad.width}px; height: {quad.height}px;",
                }
            }
            // **With no room beside the page, the card is written under the
            // line instead**, where the swatches are.
            if let (Some(area), Some(draft)) = (swatches, commenting.clone()) {
                div {
                    class: "note-card editing",
                    style: "position: absolute; top: {area.top + area.height + 8.0}px; left: {area.left}px; width: {NOTE_FLOATS}px;",
                    onmousedown: move |event| event.stop_propagation(),
                    NoteField { viewer, draft, width: NOTE_FLOATS }
                }
            } else if let Some(area) = swatches {
                {
                    let words = style != Style::Area;
                    let left = area.left.min((width - POPOVER_ROOM).max(0.0));
                    let muted = crate::palette::hex(worn.muted());
                    let ink = crate::palette::hex(worn.text);
                    // The highlight's sample is marked in the first colour,
                    // as the page shows it, with the page's own ink on it.
                    let sample = colours.first().map(on_page).unwrap_or_default();
                    let sample_ink = if worn.recolor { ink.clone() } else { "#222".to_string() };
                    rsx! {
                div {
                    class: "markup-popover",
                    // **A press on the swatches must not reach the page**, or it
                    // begins a sweep of its own and puts down the very selection
                    // it is there to mark. The selection is the reader's own,
                    // so stopping the press is enough.
                    onmousedown: move |event| event.stop_propagation(),
                    // Under the line it is about. The rectangle is the line's
                    // own, so the offset is simply its height. It is moved
                    // left to stay on the page, which takes no press past
                    // its edge, and on a page too narrow for it the buttons
                    // go on a second row.
                    style: "position: absolute; top: {area.top + area.height + 8.0}px; left: {left}px; max-width: {width - left}px;",
                    div {
                        class: "markup-bar",
                        // **Copy, where a selection is.** No platform has a
                        // menu bar with an Edit menu in it — the toolbar is
                        // the menu everywhere — so this is where copying is
                        // found. Over an area it copies the area as a
                        // picture. Commenting and the line styles are about
                        // words; an area has only its colours.
                        button {
                            class: "markup-action markup-copy",
                            onclick: {
                                let clip = clip.clone();
                                move |_| copy_selection(viewer, &clip)
                            },
                            Icon { name: "copy", stroke: muted.clone(), class: "rest" }
                            Icon { name: "copy", stroke: ink.clone(), class: "hot" }
                            "Copy"
                        }
                        if words {
                            // A comment is a mark with words on it: see
                            // [`Viewer::begin_comment`].
                            if commentable {
                                button {
                                    class: "markup-action markup-comment",
                                    onclick: move |_| viewer.write().begin_comment(),
                                    Icon { name: "comment", stroke: muted.clone(), class: "rest" }
                                    Icon { name: "comment", stroke: ink.clone(), class: "hot" }
                                    "Comment"
                                }
                            }
                            span { class: "markup-divider" }
                        }
                        // Each swatch shows the colour as the page will show
                        // it — see `Palette::on_page` — and carries the colour
                        // as written, which is what is marked in.
                        for colour in colours.iter() {
                            button {
                                key: "{colour}",
                                class: match style {
                                    Style::Highlight => "markup-swatch",
                                    Style::Area => "markup-swatch boxed",
                                    _ => "markup-swatch lined",
                                },
                                "data-colour": "{colour}",
                                "aria-label": match style {
                                    Style::Underline => format!("Underline in {colour}"),
                                    Style::Strikeout => format!("Strike out in {colour}"),
                                    Style::Area => format!("Box in {colour}"),
                                    _ => format!("Highlight in {colour}"),
                                },
                                style: match style {
                                    Style::Area => format!("border-color: {};", line_on_page(colour)),
                                    Style::Highlight => format!("background: {};", on_page(colour)),
                                    _ => format!("background: {};", line_on_page(colour)),
                                },
                                onclick: {
                                    let colour = colour.clone();
                                    move |_| {
                                        viewer.write().mark_selection(&colour);
                                    }
                                },
                            }
                        }
                        // The six are a shortcut, and this is the long way
                        // round: the window with the full picker, which is
                        // also where the six are changed.
                        button {
                            class: "markup-more",
                            "aria-label": "More colours",
                            title: "More colours…",
                            onclick: move |_| viewer.write().open_markup_colours(),
                            Icon { name: "plus", stroke: muted.clone() }
                        }
                        // What the swatches make, named, with the other two
                        // in a row that this opens under the bar.
                        if words {
                            span { class: "markup-divider" }
                            button {
                                class: if styles_open { "markup-action markup-styles-button on" } else { "markup-action markup-styles-button" },
                                "aria-expanded": "{styles_open}",
                                onclick: move |_| {
                                    let mut held = viewer.write();
                                    held.markup_styles = !held.markup_styles;
                                },
                                {style_name(style)}
                                Icon { name: "down", stroke: muted.clone() }
                            }
                            // After the swatches, so that they stay where they
                            // are whether a selection is short enough or not.
                            if let Some(word) = lookup.clone() {
                                button {
                                    class: "markup-action markup-look-up",
                                    onclick: {
                                        let away = away.clone();
                                        move |_| {
                                            viewer.write().markup_at = None;
                                            away.open(&look_up_address(&word));
                                        }
                                    },
                                    Icon { name: "search", stroke: muted.clone(), class: "rest" }
                                    Icon { name: "search", stroke: ink.clone(), class: "hot" }
                                    // Off macOS the word goes to a search on
                                    // the web, and the button says so.
                                    {if cfg!(target_os = "macos") { "Look up" } else { "Search the web" }}
                                }
                            }
                        }
                        span { class: "markup-divider" }
                        // **A way to stop the popover for good, on the
                        // popover**, for a reader who selects only to copy.
                        // It switches back too, where ⌘⇧H has brought the
                        // popover up after it was turned off.
                        if words {
                            {
                                let (eye, label, said) = if offering {
                                    ("eyeOff", "Turn off", "Don't show this when selecting")
                                } else {
                                    ("eye", "Turn on", "Show this when selecting")
                                };
                                rsx! {
                                    button {
                                        class: "markup-hide",
                                        "aria-label": "{said}",
                                        "aria-pressed": "{!offering}",
                                        title: "{said}",
                                        onclick: move |_| viewer.write().toggle_offering_markup(),
                                        Icon { name: eye, stroke: muted.clone(), class: "rest" }
                                        Icon { name: eye, stroke: ink.clone(), class: "hot" }
                                        span { "{label}" }
                                    }
                                }
                            }
                        }
                        // And a way to put the swatches away that is not
                        // Escape and not a press somewhere else, both of
                        // which take the selection down with them.
                        button {
                            class: "markup-close",
                            "aria-label": "Close",
                            title: "Close",
                            onclick: move |_| { viewer.write().close_markup(); },
                            Icon { name: "close", stroke: muted.clone(), class: "rest" }
                            Icon { name: "close", stroke: crate::palette::hex(worn.negative()), class: "hot" }
                        }
                    }
                    if words && styles_open {
                        div {
                            class: "markup-styles",
                            for (kind, class) in [
                                (Style::Highlight, "markup-style highlight"),
                                (Style::Underline, "markup-style underline"),
                                (Style::Strikeout, "markup-style strikeout"),
                            ] {
                                button {
                                    key: "{class}",
                                    class: if style == kind { format!("{class} on") } else { class.to_string() },
                                    "aria-pressed": "{style == kind}",
                                    onclick: move |_| viewer.write().choose_markup_style(kind),
                                    span {
                                        class: "markup-sample {class}",
                                        style: if kind == Style::Highlight { format!("background: {sample}; color: {sample_ink};") } else { String::new() },
                                        "Ab"
                                        if kind != Style::Highlight {
                                            span { class: "markup-sample-line" }
                                        }
                                    }
                                    {style_name(kind)}
                                }
                            }
                        }
                    }
                }
                    }
                }
            }
            // **The notes a document already carries, made readable.** pdfium
            // paints an annotation's appearance into the page, so a sticky note
            // arrives as the icon it was drawn as, and the words behind it live
            // in the annotation. Without this the icon would look like a button
            // and not be one.
            for (at, (area, note)) in notes.iter().enumerate() {
                {
                    let opening = note.clone();
                    let said = if note.by.is_empty() {
                        format!("Note. {}", note.text)
                    } else {
                        format!("Note. {}: {}", note.by, note.text)
                    };
                    rsx! {
                        div {
                            key: "n{at}",
                            class: "note-spot",
                            role: "button",
                            "aria-label": "{said}",
                            title: "{said}",
                            style: "position: absolute; top: {area.top}px; left: {area.left}px; width: {area.width}px; height: {area.height}px;",
                            onclick: move |_| {
                                // A stroke of the pen over a note draws, and
                                // opens nothing. Nor does a press that put a
                                // menu away.
                                if viewer.read().pressed_to_dismiss || viewer.read().drawing.is_some() {
                                    return;
                                }
                                viewer.write().open_note(index + 1, opening.clone());
                            },
                            if as_text {
                                Icon { name: "comment", stroke: crate::palette::hex(worn.accent) }
                            }
                        }
                    }
                }
            }
            // A comment with no room for its card, as a line under its
            // passage. The press lands on the passage's foot as well as on the
            // line, and opens what a click on a mark opens — the comment, to
            // read and edit — or, on no mark of this reader's, the note.
            for (at, (line, shade, note)) in underlined.iter().enumerate() {
                {
                    let (rect, opening) = (note.rect, note.clone());
                    rsx! {
                        div {
                            key: "u{at}",
                            class: "note-line",
                            role: "button",
                            "aria-label": "Comment: {note.text}",
                            style: "position: absolute; top: {line.top + line.height - 4.0}px; left: {line.left}px; width: {line.width}px; border-bottom-color: {shade};",
                            onclick: move |event| {
                                if viewer.read().pressed_to_dismiss || viewer.read().drawing.is_some() {
                                    return;
                                }
                                let at = event.client_coordinates();
                                let mut held = viewer.write();
                                // A comment being written is kept by a
                                // press elsewhere, this one too: both save
                                // it first.
                                if held.open_note_menu(index + 1, rect, (at.x, at.y)) {
                                    held.comment_menu = false;
                                } else {
                                    held.open_note(index + 1, opening.clone());
                                }
                            },
                        }
                    }
                }
            }
            // A note opened, under its marker and kept on the page: read
            // where it was left, and put away by a press anywhere else.
            if let Some((area, note)) = opened {
                div {
                    class: "note-card read",
                    style: "position: absolute; top: {area.top + area.height + 8.0}px; left: {area.left.min(width - NOTE_FLOATS).max(0.0)}px; width: {NOTE_FLOATS}px;",
                    onmousedown: move |event| event.stop_propagation(),
                    div { class: "note-card-by", "{byline(&note)}" }
                    div { class: "note-card-text", "{note.text}" }
                    // A sticky note can be changed, where the document
                    // takes changes. See [`Viewer::edit_pinned`].
                    if note.pinned && commentable {
                        div { class: "note-card-actions",
                            button {
                                class: "chip action note-card-remove",
                                onclick: {
                                    let note = note.clone();
                                    move |_| viewer.write().remove_pinned(index + 1, &note)
                                },
                                "Remove"
                            }
                            button {
                                class: "chip action note-card-edit",
                                onclick: {
                                    let note = note.clone();
                                    move |_| viewer.write().edit_pinned(index + 1, note.clone())
                                },
                                "Edit"
                            }
                        }
                    }
                }
            }
            // A sticky note being written, under where its icon goes.
            if let Some((area, draft, picture)) = pinning {
                div {
                    class: "note-card editing",
                    style: "position: absolute; top: {area.top + area.height + 8.0}px; left: {area.left.min(width - NOTE_FLOATS).max(0.0)}px; width: {NOTE_FLOATS}px;",
                    onmousedown: move |event| event.stop_propagation(),
                    // A picture's card asks for its description.
                    if picture {
                        div { class: "note-card-by", "Describe the picture for readers who cannot see it." }
                    }
                    NoteField { viewer, draft, width: NOTE_FLOATS, picture }
                }
            }
            // **A form's fields, to fill in.** pdfium draws them; these are
            // where a click lands. Over the links, since a field is what the
            // reader means to click.
            for (at, (area, field)) in fields.iter().enumerate() {
                {
                    let pressed = field.clone();
                    // A box or a radio button says whether it is on.
                    let (class, role, said, on) = match field.kind {
                        crate::render::FieldKind::Text { .. } => {
                            ("form-spot text", "button", "Text field", None)
                        }
                        crate::render::FieldKind::Check(on) => {
                            ("form-spot", "checkbox", "Check box", Some(on))
                        }
                        crate::render::FieldKind::Radio(on) => {
                            ("form-spot", "radio", "Radio button", Some(on))
                        }
                        crate::render::FieldKind::List { .. } => {
                            ("form-spot", "button", "List", None)
                        }
                    };
                    // A press on the field whose list is open does not reach
                    // the root, which would close the list before the click
                    // does.
                    let spot = field.spot;
                    rsx! {
                        div {
                            key: "f{at}",
                            onmousedown: move |event| {
                                let held = viewer.read();
                                let open = held.filling.as_ref().and_then(|f| f.list());
                                if open.is_some_and(|field| field.spot == spot) {
                                    event.stop_propagation();
                                }
                            },
                            class: "{class}",
                            role: "{role}",
                            "aria-label": "{said}",
                            "aria-checked": on.map(|on| on.to_string()),
                            "data-field": "{field.spot.index}",
                            style: "position: absolute; top: {area.top}px; left: {area.left}px; width: {area.width}px; height: {area.height}px;",
                            onclick: move |_| {
                                // A stroke of the pen over a field draws, and
                                // fills nothing in.
                                if viewer.read().pressed_to_dismiss || viewer.read().drawing.is_some() {
                                    return;
                                }
                                viewer.write().press_field(index + 1, pressed.clone());
                            },
                        }
                    }
                }
            }
            if let Some((area, draft, list)) = filling {
                if list {
                    FormList { viewer, area, top, draft }
                } else {
                    FormField { viewer, area, draft }
                }
            }
            if let Some(words) = words {
                words::PageSays { words }
            }
            for (at, (area, target)) in links.iter().enumerate() {
                div {
                    key: "l{at}",
                    class: "link",
                    // Deliberately not an `<a href>`: an `href` would go through
                    // `nav.rs`, the chrome's door, which knows only http, https
                    // and mailto — so an internal link would find no scheme it
                    // allows and do nothing at all.
                    role: "link",
                    // A name, because the element has no text of its own: it is
                    // a bare rectangle over printed words with no text layer to
                    // reach them through, and a page of cross-references would
                    // otherwise read as "link, link, link".
                    "aria-label": match target {
                        Target::Away(url) => url.clone(),
                        Target::Place { page, .. } => format!("Page {page} of this document"),
                    },
                    style: "position: absolute; top: {area.top}px; left: {area.left}px; width: {area.width}px; height: {area.height}px;",
                    // Resting on a link shows where it leads. See
                    // [`Viewer::rest_on_link`].
                    onmouseenter: {
                        let (area, target) = (*area, target.clone());
                        move |event: MouseEvent| {
                            let on = event.client_coordinates();
                            viewer.write().rest_on_link(index + 1, at, area, &target, (on.x, on.y));
                        }
                    },
                    onmouseleave: move |_| viewer.write().leave_link(index + 1, at),
                    onclick: {
                        let target = target.clone();
                        let away = away.clone();
                        move |_| {
                            // A click that put a menu away is spent on that,
                            // not on a jump to a cross-reference under it,
                            // and so is a stroke of the pen.
                            if viewer.read().pressed_to_dismiss || viewer.read().drawing.is_some() {
                                return;
                            }
                            // Bound first: in the `if let` the write would
                            // stay borrowed while the link is opened.
                            let away_to = viewer.write().follow(&target);
                            if let Some(url) = away_to {
                                away.open(&url);
                            }
                        }
                    },
                }
            }
        }
    }
}

/// The card that shows where a link leads: a page widget with the band of
/// the page as its view, as a thumbnail is drawn. A new rest on a link is a
/// new card, so the widget's page never changes.
#[component]
fn GlanceView(chosen: Chosen, card: GlanceCard, viewer: Signal<Viewer>) -> Element {
    let worn = chosen.get();
    let (widget, view, links) = use_hook(|| {
        let shell = dioxus_core::try_consume_context::<
            std::sync::Arc<dyn blitz_traits::shell::ShellProvider>,
        >();
        let view = Rc::new(Cell::new(card.view));
        let links = Rc::new(RefCell::new(card.links.clone()));
        (
            CustomWidgetAttr::new(
                PageWidget::new(card.index, view.clone(), chosen.clone(), shell)
                    .plain()
                    .with_links(links.clone()),
            ),
            view,
            links,
        )
    });
    // The spot on the page becomes known once the page has been read, which
    // moves the band, and the links arrive with it. The widget draws the page
    // again for a new view or new links.
    view.set(card.view);
    *links.borrow_mut() = card.links.clone();
    // The strip is on the side next to the link, where the pointer arrives.
    let strip = rsx! {
        div {
            class: "glance-strip",
            role: "link",
            "aria-label": "Go to page {card.label}",
            // A press here is the card's, not the start of a selection. It
            // still puts away a menu, as a press anywhere else does.
            onmousedown: move |event| {
                event.stop_propagation();
                if viewer.read().menu.is_some() {
                    viewer.write().close_menu();
                }
            },
            onclick: move |_| viewer.write().follow_glance(),
            Icon { name: "link", stroke: crate::palette::hex(worn.text) }
            span { class: "glance-label", "Go to page {card.label}" }
            // A way to stop the previews, on the preview, for a reader who
            // finds them in the way.
            button {
                class: "glance-off",
                "aria-label": "Don't show link previews",
                title: "Don't show link previews",
                onclick: move |event| {
                    event.stop_propagation();
                    viewer.write().stop_link_previews();
                },
                Icon { name: "eyeOff", stroke: crate::palette::hex(worn.muted()), class: "rest" }
                Icon { name: "eyeOff", stroke: crate::palette::hex(worn.text), class: "hot" }
                span { "Turn off" }
            }
        }
    };
    let picture = rsx! {
        object {
            "data": widget,
            style: "display: block; pointer-events: none; flex: none; width: {card.width}px; height: {card.height}px;",
        }
    };
    let whole = card.height + GLANCE_STRIP;
    rsx! {
        div {
            class: "glance",
            // Which page the card shows, and how far down it the band begins,
            // as a fraction of the page's height, for the tests to read.
            "data-shows": "{card.index + 1}",
            "data-from": "{card.view.crop.map_or(0.0, |crop| crop.y):.3}",
            style: "top: {card.top}px; left: {card.left}px; width: {card.width}px; height: {whole}px;",
            if card.above {
                {picture}
                {strip}
            } else {
                {strip}
                {picture}
            }
        }
    }
}

/// The next token of a flash: see [`Viewer::flash_bar`].
fn bump(token: &Cell<u64>) -> u64 {
    token.set(token.get() + 1);
    token.get()
}

/// A write's refusal as the reader is told it. The refusals written for the
/// reader are sentences — a capital and a full stop — and pass as they are;
/// anything else is pdfium's or the disk's own words, which go to the
/// terminal, and the reader gets one plain sentence instead.
fn plainly(refused: String) -> String {
    if refused.starts_with(char::is_uppercase) && refused.ends_with('.') {
        return refused;
    }
    eprintln!("moonowl: {refused}");
    "The document could not be written to.".into()
}

/// "One passage" and "three passages", which is a sentence rather than a
/// count followed by a noun.
fn said_of(many: usize, one: &str, more: &str) -> String {
    if many == 1 {
        format!("1 {one}")
    } else {
        format!("{many} {more}")
    }
}

/// Drive a scan that something restarted, from anywhere in the component.
///
/// The mailbox has a closure of this shape and cannot lend it out, being
/// spawned inside the task that owns the news — so this is it said once more,
/// for the gestures that reload the document without any news arriving.
pub(crate) fn rescan(mut viewer: Signal<Viewer>, token: Option<u64>) {
    let Some(token) = token else { return };
    spawn(async move {
        while viewer.write().scan_slice(token) {
            Breathe::once().await;
        }
    });
}

/// What a key still does while a window is up over the reader: leave it,
/// move between windows, and the few switches that are about the whole app.
fn answers_over_a_window(action: Action) -> bool {
    matches!(
        action,
        Action::Dismiss
            | Action::Settings
            | Action::Help
            | Action::CloseWindow
            | Action::Minimize
            | Action::Quit
            | Action::NewWindow
            | Action::NewTab
            | Action::PreviousTab
            | Action::NextTab
            | Action::Dark
            | Action::Fullscreen
            | Action::UiLarger
            | Action::UiSmaller
            | Action::UiReset
    )
}

mod actions;
mod aloud;
mod compare;
pub use compare::{ChangeRow, Comparing, OpenChange};
mod dialogs;
mod disk;
mod focus;
pub use focus::*;
mod forms;
mod ink;
mod listen;
mod markup;
mod menus;
mod organise;
mod pages;
mod reading;
mod search;
mod synctex;
pub(crate) mod text;
mod toolbar;
mod words;
pub use words::place_on_page;

use actions::perform;
use dialogs::{DetailsWindow, PasswordWindow, ProtectWindow, ReportWindow, SignWindow};
use disk::{Reads, Stoppable};
pub use markup::{highlights_as, HighlightFormat};
pub use menus::note_selection;
pub(crate) use menus::{asks_for_context, asks_for_menu, keep_wheel, window_menu};
use menus::{
    context_menu, copy_selection, document_items, mark_menu_rows, pages_menu, title_menu, CopyMenu,
    MarkMenu, QUOTED,
};
use pages::put_offer_away;
use toolbar::{FindCard, Toolbar};

/// One turn of the event loop, awaited: wake the task immediately and return
/// `Pending`, so the scheduler requeues it and whoever is driving the document
/// — the shell, or `pump()` in the harness — gets a turn first. Returning
/// `Ready` would keep the window out of the loop.
struct Breathe(bool);

impl Breathe {
    fn once() -> Breathe {
        Breathe(false)
    }
}

impl std::future::Future for Breathe {
    type Output = ();

    fn poll(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<()> {
        if self.0 {
            return std::task::Poll::Ready(());
        }
        self.0 = true;
        cx.waker().wake_by_ref();
        std::task::Poll::Pending
    }
}

/// The number the last page is printed with, when a document's labels are one
/// ascending run of numbers — and nothing, when they are anything else.
///
/// See [`Viewer::pages_text`], which is the only caller and says why.
fn straight_run(first: &str, last: &str, pages: usize) -> Option<String> {
    let first: usize = first.parse().ok()?;
    let last: usize = last.parse().ok()?;
    (last == first + pages.checked_sub(1)?).then(|| last.to_string())
}

#[cfg(test)]
mod counting {
    use super::straight_run;

    #[test]
    fn the_count_follows_the_numbers_printed_on_the_pages() {
        // An offprint: eighteen pages, printed 2669 to 2686.
        assert_eq!(
            straight_run("2669", "2686", 18).as_deref(),
            Some("2686"),
            "the pages are numbered straight through, from somewhere else"
        );
        // The ordinary document, which this changes nothing about.
        assert_eq!(straight_run("1", "400", 400).as_deref(), Some("400"));
        // Front matter in roman, then a body that starts again at 1: the
        // sixth page is called 3, and there is no last number to count to.
        assert_eq!(straight_run("i", "3", 6), None);
        // And a document whose labels are numbers but skip: 12 pages that end
        // at 30 are not a run.
        assert_eq!(straight_run("1", "30", 12), None);
    }
}

#[cfg(test)]
mod links {
    use super::openable;

    #[test]
    fn only_web_and_mail_addresses_are_opened() {
        assert_eq!(openable("HTTPS://a.org").as_deref(), Some("HTTPS://a.org"));
        assert_eq!(openable("www.a.org").as_deref(), Some("https://www.a.org"));
        assert_eq!(
            openable("doi:10.1/x").as_deref(),
            Some("https://doi.org/10.1/x")
        );
        assert_eq!(openable("file:///etc/passwd"), None);
        assert_eq!(openable("javascript:alert(1)"), None);
    }
}

#[cfg(test)]
mod refusals {
    use super::{plainly, Clip};

    #[test]
    fn a_refused_copy_is_not_called_copied() {
        assert_eq!(Clip::new(|_| true).copy("x", "Copied."), "Copied.");
        assert!(Clip::new(|_| false)
            .copy("x", "Copied.")
            .contains("nothing was copied"));
    }

    #[test]
    fn a_sentence_passes_and_pdfiums_words_do_not() {
        let said = "That highlight is no longer there.";
        assert_eq!(plainly(said.into()), said);
        assert_eq!(
            plainly("the highlight could not be made: PdfiumLibraryInternalError(Unknown)".into()),
            "The document could not be written to."
        );
    }
}
