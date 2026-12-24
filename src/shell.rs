//! A window shell for Dioxus Native, because `launch()` only makes one window.
//!
//! `DioxusNativeApplication::add_window` is public and does not do what its
//! name says: it pushes onto `BlitzApplication::pending_windows`, drained in
//! `can_create_surfaces()` and nowhere else, and the Dioxus half of the setup
//! (the contexts, `initial_build()`) happens only for the one window `launch`
//! created. A second window added that way comes up empty and stays empty.
//!
//! So the shell is ours. It owns `BlitzApplication` directly — its fields are
//! public — and does the per-window Dioxus setup itself. What `dioxus-native`
//! keeps private (the net provider for `dioxus://` assets, the navigation
//! provider) is small enough to restate; see `nav.rs`.
//!
//! A window can only be created from inside a winit callback, because
//! `event_loop.create_window` wants the `&dyn ActiveEventLoop` only a callback
//! has. So asking for a window is a `WindowSpec` on a queue plus a wake-up
//! through the shell proxy.
//!
//! **Everything a window is asked to do arrives as one of those events, even
//! what could be done on the spot.** Closing a window and putting it in full
//! screen are reached from a Dioxus event handler, which runs inside a borrow
//! of the document *and* the shell's borrow of the window map — taking the
//! window out of that map from in there cannot be written. So the ask is
//! posted and answered on the next turn. It costs a frame nobody can see and
//! makes every window verb one shape.
//!
//! What this file deliberately does not know is what a window is *for*: no
//! document, no library, no settings. A window is a virtual DOM, a label and a
//! place, and what happens when one goes is a closure somebody else set — see
//! [`Shell::on_close`]. The bookkeeping is `windows.rs`, the wiring `main.rs`.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc::Receiver;

use blitz_shell::{BlitzApplication, BlitzShellEvent, BlitzShellProxy, View, WindowConfig};
use dioxus_core::{provide_context, ScopeId, VirtualDom};
use dioxus_native::{DioxusDocument, DocumentConfig};

use crate::steady::Steady;
use winit::application::ApplicationHandler;
use winit::data_transfer::TypeHint;
use winit::dpi::{Position, Size};
use winit::event::{ElementState, StartCause, TouchPhase, WindowEvent};
use winit::event_loop::{ActiveEventLoop, AsyncRequestSerial, DndAction};
use winit::window::{WindowAttributes, WindowId};

/// What a window is made of, before it has one.
pub struct WindowSpec {
    /// What this window is called: `main`, then `reader-1`. The name is the
    /// shell's only interest in it — it is handed back to [`Shell::on_close`]
    /// and given to the window's own [`crate::app::Frame`] — and everything
    /// that name means is `windows.rs`'s.
    pub label: String,
    pub attributes: WindowAttributes,
    /// Where the window should be, applied *after* it is created as well as
    /// through the attributes.
    ///
    /// On macOS a window given a position by the builder can be moved onto
    /// the launch window's frame when it is shown, so every window would land
    /// on top of every other. The position is therefore set twice, and the
    /// second time is reported.
    pub position: Option<Position>,
    /// Whether this window is to join the front one's tab group rather than
    /// stand beside it. macOS only, and asked for rather than inferred — see
    /// `tabs.rs`.
    pub tab: bool,
    pub vdom: VirtualDom,
}

impl WindowSpec {
    pub fn new(label: impl Into<String>, vdom: VirtualDom, attributes: WindowAttributes) -> Self {
        Self {
            label: label.into(),
            attributes,
            position: None,
            tab: false,
            vdom,
        }
    }

    pub fn at(mut self, position: impl Into<Position>) -> Self {
        self.position = Some(position.into());
        self
    }

    pub fn tabbed(mut self, tab: bool) -> Self {
        self.tab = tab;
        self
    }
}

/// The door a component opens a window through. Available as a context.
#[derive(Clone)]
pub struct Windows {
    queue: Rc<RefCell<Vec<WindowSpec>>>,
    proxy: BlitzShellProxy,
}

/// The wake-up. It carries nothing: the spec is in the queue, because a
/// `VirtualDom` cannot cross a channel that wants `Send + Sync`.
struct Spawn;

/// "Make a window, on this document" — the shape `hand_over` has in the real
/// app, where a document arrives from somewhere with no window of its own to
/// describe. A path and nothing else, so it can be sent from any thread: the
/// Dock menu's item and the single-instance listener are both on one.
///
/// `None` means "a window, and you choose the document", which is what ⌘N is
/// in a reader with no start screen — see [`crate::windows::Desk::hand_over`].
///
/// The flag is whether it is to be a *tab* of the window in front rather than
/// a window of its own: `Some` when the reader asked for one by name (⌘N is a
/// window, "New tab" a tab), `None` for a document arriving from outside,
/// which goes where the factory's spec says — the reader's "Open documents in
/// tabs" setting. macOS would otherwise tab on its own; see `tabs.rs`.
///
/// The sender, when there is one, is told once the window has been asked
/// for. A launch handing its document over waits for that, so a request still
/// queued when the last window closes is dropped with the queue and the
/// launch opens the document itself. The channel holds nothing, so the
/// telling succeeds only while the door still waits for it: a request that
/// arrives after the door has stopped waiting opens nothing, because the
/// launch has gone on without it.
struct Wanted(
    Option<String>,
    Option<bool>,
    Option<std::sync::mpsc::SyncSender<()>>,
);

/// What a screen reader asks a window for.
pub enum ReadOut {
    /// What is in the window. It is asked once, and by any program that
    /// reads windows, such as one that arranges them.
    Everything,
    /// To have something on this page in sight, by its place in the page's
    /// box.
    OnPage(usize, crate::render::Rect),
}

/// This window, closed, from inside one of its own event handlers.
struct CloseOne(WindowId);

/// This window is showing a different document now — the path and the name.
///
/// Deferred through the proxy like every other ask, and for the ordinary
/// reason: it arrives from a Dioxus handler, inside a borrow of the very
/// window it is about. What answers it is [`Shell::on_swap`], because the
/// shell does not know what a document is.
struct Swapped(WindowId, String, String);

/// Bring the window with this name forward — what a document that is already
/// open answers with, rather than opening a second copy of itself. See
/// [`crate::windows::Handover::Front`].
struct Show(String);

/// The nth tab of this window's group, brought to the front. One-based, as
/// ⌘1 is. macOS alone has tabs, so everywhere else this is a no-op.
struct SelectTab(WindowId, usize);

/// The tab beside this window's, to the right when `true`. macOS alone.
struct StepTab(WindowId, bool);

/// This window, in or out of full screen. Deferred for the reason above: the
/// ask comes from a Dioxus handler, and on macOS the answer is an animation
/// the window is in the middle of being borrowed for.
struct FullScreen(WindowId, bool);

/// This window, minimized. Deferred for the same reason.
struct Minimize(WindowId);

/// This window's interface drawn at this scale: the viewport's zoom. See
/// `Viewer::scale_ui`.
struct UiScale(WindowId, f32);

/// Print this window's document — the path — through the system: a sheet
/// on the window on macOS, the print dialog and a GDI job on Windows. See
/// `print.rs`.
#[cfg(any(target_os = "macos", target_os = "windows"))]
struct Print(WindowId, String);

/// The app asked to end by the system: the application menu's Quit, the
/// Dock. Every window is asked in turn, the one in front first, and each
/// answers with [`QuitNow`].
struct Quit;

/// This window may go with the app, and the rest of the windows are asked
/// in turn; once every one has answered, the app ends. The window's own
/// Quit, having already asked, sends this with `true`, which begins the
/// round again; a window answering the round sends it with `false`.
struct QuitNow(WindowId, bool);

impl Windows {
    pub fn open(&self, spec: WindowSpec) {
        self.queue.borrow_mut().push(spec);
        self.proxy
            .send_event(BlitzShellEvent::embedder_event(Spawn));
    }

    /// Ask the shell's own factory for the next window, on this document.
    /// Unlike `open`, this needs nothing that is `!Send`, so it can be sent
    /// from another thread — which is what the Dock menu item does, and what
    /// a second launch of the app does through the single-instance socket.
    pub fn request(&self, path: Option<String>) {
        self.proxy
            .send_event(BlitzShellEvent::embedder_event(Wanted(path, None, None)));
    }

    /// A handle that can cross threads, carrying only the proxy.
    pub fn remote(&self) -> Remote {
        Remote {
            proxy: self.proxy.clone(),
        }
    }

    pub fn quit(&self) {
        self.proxy.send_event(BlitzShellEvent::embedder_event(Quit));
    }
}

/// The `Send` half of [`Windows`]: it can ask for a window and it can end the
/// app, and it cannot carry a `VirtualDom`.
#[derive(Clone)]
pub struct Remote {
    proxy: BlitzShellProxy,
}

impl Remote {
    pub fn request(&self, path: Option<String>) {
        self.proxy
            .send_event(BlitzShellEvent::embedder_event(Wanted(path, None, None)));
    }

    /// The same, telling `taken` once the window has been asked for.
    pub fn hand(&self, path: Option<String>, taken: std::sync::mpsc::SyncSender<()>) {
        self.proxy
            .send_event(BlitzShellEvent::embedder_event(Wanted(
                path,
                None,
                Some(taken),
            )));
    }

    /// Bring a window forward by name.
    pub fn show(&self, label: &str) {
        self.proxy
            .send_event(BlitzShellEvent::embedder_event(Show(label.to_string())));
    }

    pub fn quit(&self) {
        self.proxy.send_event(BlitzShellEvent::embedder_event(Quit));
    }
}

/// Where a window comes from, asked by path. `None` back means no window
/// after all — a document that will not open.
type Factory = Box<dyn FnMut(Option<String>) -> Option<WindowSpec>>;

/// What a window gives back when it goes, by name. See [`Shell::on_close`].
type Tidy = Box<dyn FnMut(&str)>;

/// A window's name and the document it has swapped to. See [`Shell::on_swap`].
type Swap = Box<dyn FnMut(&str, &str)>;

/// A window's name, said again every time the window changes size. See
/// [`Shell::on_resized`].
type Resized = Box<dyn FnMut(&str, f64, f64, bool, bool)>;
/// That two fingers moved apart or together on a window, or lifted (`None`).
/// See [`Shell::on_pinch`].
type Pinched = Box<dyn FnMut(&str, Option<f64>)>;

/// A window's name, said again every time the machine goes light or dark. See
/// [`Shell::on_theme`].
type Themed = Box<dyn FnMut(&str)>;

/// A file dragged over a window, or let go over one. See [`Shell::on_drop`].
type Dropped = Box<dyn FnMut(&str, Drag)>;
/// A window asked to close, or the app to end through it (`true`).
type Closing = Box<dyn FnMut(&str, bool)>;

/// What is happening with a file over a window.
///
/// The paths winit hands over are filtered to documents this reader can open
/// before they get here, so `Over(true)` is "this will be caught" and
/// `Over(false)` is "this will not" — which is the difference between a hint
/// that means something and a hint that appears for every drag across the
/// screen. `Drop` carries the one path that is going to be opened, because a
/// reader dropping four files on one window means one document and three they
/// will have to drop again; the app takes the first the same way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Drag {
    /// Over the window, and whether there is a document in it.
    Over(bool),
    /// Gone, without anything being let go.
    Left,
    /// Let go, on these documents.
    Drop(Vec<String>),
    /// Let go, on something this reader will not open. A case of its own
    /// rather than [`Drag::Left`] with the hint taken down, because the reader
    /// did something and deserves to be told why nothing happened — "That is
    /// not a PDF".
    Refused,
}

/// Whether a dragged path is something this reader would open: a PDF, or a
/// picture, which the organiser makes into a page.
///
/// By extension and nothing else. The alternative is opening the file to find
/// out, and this runs on the thread drawing the window every time a pointer
/// carrying a file crosses it.
pub fn is_document(path: &std::path::Path) -> bool {
    has_extension(path, &["pdf"]) || is_picture(path)
}

/// Whether a path is a picture the organiser can make into a page.
pub fn is_picture(path: &std::path::Path) -> bool {
    has_extension(path, &["png", "jpg", "jpeg"])
}

fn has_extension(path: &std::path::Path, any: &[&str]) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| any.iter().any(|one| ext.eq_ignore_ascii_case(one)))
}

pub struct Shell {
    inner: BlitzApplication<Steady>,
    proxy: BlitzShellProxy,
    windows: Windows,
    /// Where a window comes from when nobody handed one over: one place that
    /// makes them, which is what `spawn_window` is today. It answers `None`
    /// when there is to be no window after all — a document that will not
    /// open, or a picker the reader closed.
    factory: Option<Factory>,
    /// The launch window, decided at the first `can_create_surfaces` rather
    /// than before the loop — the moment a Finder launch's documents are known.
    launch: Option<Box<dyn FnOnce() -> Option<WindowSpec>>>,
    /// What each window is called, so that a `WindowId` arriving from winit
    /// can be handed to [`Shell::on_close`] as a name.
    labels: std::collections::HashMap<WindowId, String>,
    /// The window that last had the keyboard, for when none has it now —
    /// the app in the background while a document is double-clicked in the
    /// Finder. See [`Shell::front_view`].
    last_focused: Option<WindowId>,
    /// The windows still to be asked before the app quits.
    quitting: crate::windows::Quitting<WindowId>,
    /// What to do when a window goes: give back its place in the library, its
    /// mailbox and its document watch. The shell knows none of that and does
    /// not want to — see the module comment.
    tidy: Option<Tidy>,
    /// What a window has swapped its document for, by name. See
    /// [`Shell::on_swap`].
    swap: Option<Swap>,
    /// Which window has the keyboard, reported as winit says so.
    focus: Option<Box<dyn FnMut(String, bool)>>,
    /// Told when a window can no longer be seen, or can be again.
    seen: Option<Box<dyn FnMut(String, bool)>>,
    /// Told what a screen reader asks for. See [`Shell::on_read_out`].
    read_out: Option<Box<dyn FnMut(String, ReadOut)>>,
    /// The windows that are minimised, on Windows and X11, which do not say
    /// when a window is minimised.
    #[cfg(not(target_os = "macos"))]
    minimised: std::collections::HashSet<WindowId>,
    /// Which windows have drawn at least once.
    ///
    /// **So that a window which comes up with a field already in it gets the
    /// keyboard**, which is the password window and nothing else so far: every
    /// other field in this reader is opened by a key or a click, and both of
    /// those already hand the focus back afterwards. A window made *asking*
    /// for a password has had no event at all, so the field it exists for
    /// would sit there unfocused until the reader touched something. Once per
    /// window rather than once per frame, because the query below walks the document
    /// and a scroll is the one path in this app that must not grow work.
    painted: std::collections::HashSet<WindowId>,
    /// The windows whose renderer this shell made ready itself, so the
    /// `ResumeReady` that follows is dropped. See [`Shell::finish_resume`].
    ready_early: std::collections::HashSet<WindowId>,
    /// The interface scale each window asked for. **Blitz zooms the viewport
    /// on ⌃/⌘ with =, − and 0 by itself**, which here are the document's
    /// zoom keys; after every key the window is put back at this.
    ui_scales: std::collections::HashMap<WindowId, f32>,
    /// Where the focus was when the pointer went down, for
    /// `app::select_on_arrival` when it comes back up.
    pressed_from: Option<(WindowId, Option<blitz_dom::NodeId>)>,
    /// That AppKit has just moved a caret in this window. See [`caret`].
    appkit_moved: Option<WindowId>,
    /// The modifier keys held down, which a key event does not carry. See
    /// [`crate::app::keys_on_controls`], which answers only plain keys.
    modifiers: winit::keyboard::ModifiersState,
    /// That a window changed size. See [`Shell::on_resized`].
    resized: Option<Resized>,
    /// That two fingers moved apart or together on it.
    pinched: Option<Pinched>,
    /// That the machine went light or dark. See [`Shell::on_theme`].
    themed: Option<Themed>,
    /// That a document is being dragged over a window, or has been let go
    /// over one. See [`Shell::on_drop`].
    dropped: Option<Dropped>,
    /// The file lists asked of a drag and not yet arrived: which window, and
    /// whether it was let go (`true`) or is only over it. winit hands the
    /// files over in an event of their own, after the drag event.
    fetches: std::collections::HashMap<AsyncRequestSerial, (WindowId, bool)>,
    /// Raised before the first window of a quit goes.
    leaving: Option<Box<dyn FnMut()>>,
    /// Asked of a window before the system closes it, or ends the app
    /// (`true`) through it. See [`Shell::on_closing`].
    closing: Option<Closing>,
    /// Whether winit has told us surfaces can be created yet. A window made
    /// before that is left for `BlitzApplication::can_create_surfaces` to
    /// bring up; one made after has to be brought up here, because nothing
    /// else will.
    ///
    /// Resuming a window *twice* is not harmless: `View::resume` builds a fresh
    /// renderer and orphans every resource a widget registered with the old
    /// one, so the next frame handing back a cached texture dies with "Tried to
    /// draw an invalid empty image … maybe it was registered to a different
    /// renderer". The widget's side of that is `destroy_surfaces` and
    /// `can_create_surfaces`.
    started: bool,
    /// Reported once per window, so that "where did it actually land" is
    /// answerable from the terminal rather than from a ruler on the screen.
    pub trace: bool,
}

impl Shell {
    /// Put this window's viewport at the scale it asked for, if anything —
    /// Blitz's own zoom keys — has moved it. See [`Shell::ui_scales`].
    fn pin_ui_scale(&mut self, id: WindowId) {
        let scale = self.ui_scales.get(&id).copied().unwrap_or(1.0);
        if let Some(view) = self.inner.windows.get_mut(&id) {
            if view.doc.inner().viewport().zoom() != scale {
                view.doc.inner_mut().viewport_mut().set_zoom(scale);
                // The media queries measure the window in scaled pixels, so
                // the toolbar needs a window as much wider as the scale is.
                let (width, height) = crate::session::SMALLEST;
                view.window.set_min_surface_size(Some(
                    winit::dpi::LogicalSize::new(width * scale as f64, height * scale as f64)
                        .into(),
                ));
                view.request_redraw();
            }
        }
    }

    pub fn new(proxy: BlitzShellProxy, event_queue: Receiver<BlitzShellEvent>) -> Self {
        Self {
            inner: BlitzApplication::new(proxy.clone(), event_queue),
            windows: Windows {
                queue: Rc::new(RefCell::new(Vec::new())),
                proxy: proxy.clone(),
            },
            proxy,
            factory: None,
            launch: None,
            labels: std::collections::HashMap::new(),
            last_focused: None,
            quitting: Default::default(),
            tidy: None,
            swap: None,
            focus: None,
            seen: None,
            read_out: None,
            #[cfg(not(target_os = "macos"))]
            minimised: std::collections::HashSet::new(),
            painted: std::collections::HashSet::new(),
            ready_early: std::collections::HashSet::new(),
            ui_scales: std::collections::HashMap::new(),
            pressed_from: None,
            appkit_moved: None,
            modifiers: Default::default(),
            resized: None,
            pinched: None,
            themed: None,
            dropped: None,
            fetches: std::collections::HashMap::new(),
            leaving: None,
            closing: None,
            started: false,
            trace: true,
        }
    }

    /// Say where a window comes from when one is asked for by path only.
    pub fn on_request(
        &mut self,
        factory: impl FnMut(Option<String>) -> Option<WindowSpec> + 'static,
    ) {
        self.factory = Some(Box::new(factory));
    }

    /// Say what the launch window is, asked once surfaces can be made.
    pub fn on_launch(&mut self, launch: impl FnOnce() -> Option<WindowSpec> + 'static) {
        self.launch = Some(Box::new(launch));
    }

    /// Say what a window has to give back when it goes.
    ///
    /// Called with the window's label, before the window is taken down. What
    /// it touches is `windows.rs`.
    pub fn on_close(&mut self, tidy: impl FnMut(&str) + 'static) {
        self.tidy = Some(Box::new(tidy));
    }

    /// Say what has to happen before the app goes: raising the flag that
    /// tells a window closing because of a quit from a window closed by the
    /// reader. See [`crate::windows::Desk::closing`].
    pub fn on_quit(&mut self, leaving: impl FnMut() + 'static) {
        self.leaving = Some(Box::new(leaving));
    }

    /// Say what happens when the system asks a window to close (the close
    /// button, a tab's), or asks the app to end through the window in front
    /// (the application menu's Quit, `quit` is `true`). The window answers
    /// with [`crate::app::Ask::Close`] or [`crate::app::Ask::QuitAnswered`] when it
    /// may go, and asks the reader first when pages are arranged and not
    /// saved. With nothing told here, the window closes at once.
    pub fn on_closing(&mut self, asked: impl FnMut(&str, bool) + 'static) {
        self.closing = Some(Box::new(asked));
    }

    /// Say what happens when a window changes size.
    ///
    /// **Blitz answers a resize itself and tells nobody**, which a reader sees
    /// as two faults: `SurfaceResized` sets the document's viewport and asks
    /// for a redraw, so the *chrome* follows the window and the *document* does
    /// not. A window opened at 1100 and dragged wider leaves the pages laid out
    /// for 1100, so the page sits left of centre and Fit width fits a width the
    /// window no longer has.
    ///
    /// There is no `ResizeObserver` and `get_client_rect` cannot be called from
    /// inside an event, so the news comes through the window's mailbox like
    /// everything else. `main.rs` turns this into an emit.
    pub fn on_resized(&mut self, resized: impl FnMut(&str, f64, f64, bool, bool) + 'static) {
        self.resized = Some(Box::new(resized));
    }

    /// Say what happens when two fingers pinch on a window.
    pub fn on_pinch(&mut self, pinched: impl FnMut(&str, Option<f64>) + 'static) {
        self.pinched = Some(Box::new(pinched));
    }

    /// **Backspace is a question the window has to have asked to be told the
    /// answer to**.
    ///
    /// See [`ApplicationHandlerExtMacOS`] below for the first half. Forwarding
    /// the callback is not enough on its own, because **winit only reads a
    /// keystroke against the standard key bindings when IME is enabled on the
    /// window**: `key_down` calls `interpretKeyEvents` inside `if
    /// ime_capabilities.is_some()`, and that is the only thing that ever calls
    /// `doCommandBySelector:`.
    ///
    /// `blitz-dom` means to enable it — `Node::focus` asks the shell for IME
    /// when the focused node is a text input — but **it asks one moment too
    /// early**: a text input's editor is built by `create_text_editor` during
    /// *layout construction*, and this app focuses its fields from `onmounted`,
    /// which runs before the first layout. So `text_input_data()` is still
    /// `None`, the request is never made, and the focus never moves away and
    /// back to make it again.
    ///
    /// So the window is asked here instead, whenever the focus has landed on
    /// something being typed into. Nothing turns it off again: winit's
    /// `set_ime_allowed` returns early when IME is on, so `ImeRequest::Disable`
    /// does nothing and "enabled once" is the only reachable state.
    fn keep_ime_in_step(&mut self, window_id: WindowId) {
        use winit::window::{ImeCapabilities, ImeEnableRequest, ImeRequest, ImeRequestData};
        let Some(view) = self.inner.windows.get(&window_id) else {
            return;
        };
        let editing = {
            let doc = view.doc.inner();
            doc.get_focussed_node_id()
                .and_then(|id| doc.get_node(id))
                .and_then(|node| node.element_data())
                .is_some_and(|data| data.text_input_data().is_some())
        };
        if !editing {
            return;
        }
        if let Some(ask) = ImeEnableRequest::new(ImeCapabilities::new(), ImeRequestData::default())
        {
            // `Err(AlreadyEnabled)` is the ordinary answer from the second
            // keystroke onwards, and is nothing to report.
            let _ = view.window.request_ime_update(ImeRequest::Enable(ask));
        }
    }

    /// Say what happens when the machine goes light or dark.
    ///
    /// winit's `WindowEvent::ThemeChanged`, which arrives per window rather
    /// than per process — so every window's reader follows, which is the right
    /// shape: a setting changed in one window is not seen by another until it
    /// opens again.
    ///
    /// Like a resize, the event carries no answer worth carrying: it says there
    /// is a new one and the reader asks the window through
    /// [`crate::app::Appearance`], so one place answers the question and a
    /// harness answers it from one cell.
    pub fn on_theme(&mut self, themed: impl FnMut(&str) + 'static) {
        self.themed = Some(Box::new(themed));
    }

    /// Say what happens when a document is dragged onto a window.
    ///
    /// "Or drop a PDF here" is the start screen's last line
    /// and it is a promise. There is no webview and no DOM event here; winit
    /// reports it on the window, which is the right place, because what is
    /// dropped is a *file*.
    ///
    /// Three states rather than one, because the hint is half the gesture:
    /// [`Drag::Over`] carries what would be opened, so a folder or a `.txt` is
    /// turned away before it is let go rather than after.
    pub fn on_drop(&mut self, dropped: impl FnMut(&str, Drag) + 'static) {
        self.dropped = Some(Box::new(dropped));
    }

    /// Say what happens when a window opens a different document in itself.
    ///
    /// Two things outside the window have to hear about it and neither is the
    /// window's: the desk, which is where the restore list is read from, and
    /// the watch, which is following the file that was open a moment ago.
    /// Both belong to the process — see `session.rs` — which is why this is a
    /// closure here rather than something the reader does for itself.
    pub fn on_swap(&mut self, swapped: impl FnMut(&str, &str) + 'static) {
        self.swap = Some(Box::new(swapped));
    }

    /// Say where "which window is in front" should be written down.
    pub fn on_focus(&mut self, tell: impl FnMut(String, bool) + 'static) {
        self.focus = Some(Box::new(tell));
    }

    /// Told when a window is minimised, covered or a tab not chosen, with
    /// `false`, and when it can be seen again, with `true`. macOS says when
    /// a window is covered or minimised, X11 only when it is covered, and
    /// Windows neither, so on X11 and Windows the shell asks whether a
    /// window is minimised. Wayland tells a window neither, so there a
    /// window keeps its pages.
    pub fn on_seen(&mut self, tell: impl FnMut(String, bool) + 'static) {
        self.seen = Some(Box::new(tell));
    }

    /// Passes on what only the window can answer. See
    /// [`Shell::on_read_out`].
    fn read_out_asked(&mut self, id: WindowId, asked: &blitz_shell::accesskit_xplat::WindowEvent) {
        use blitz_dom::accesskit::Action;
        use blitz_shell::accesskit_xplat::WindowEvent as Asked;
        let wanted = match asked {
            Asked::InitialTreeRequested => Some(ReadOut::Everything),
            Asked::ActionRequested(request) if request.action == Action::ScrollIntoView => {
                (self.inner.windows.get(&id))
                    .and_then(|view| {
                        let node = blitz_dom::NodeId::from_u64(request.target_node.0);
                        crate::app::place_on_page(&view.doc.inner(), node)
                    })
                    .map(|(page, place)| ReadOut::OnPage(page, place))
            }
            _ => None,
        };
        if let (Some(wanted), Some(tell), Some(label)) =
            (wanted, self.read_out.as_mut(), self.labels.get(&id))
        {
            tell(label.clone(), wanted);
        }
    }

    /// Told what a screen reader asks for that the window has to answer and
    /// Blitz cannot. The rest, such as pressing a button, Blitz does.
    pub fn on_read_out(&mut self, tell: impl FnMut(String, ReadOut) + 'static) {
        self.read_out = Some(Box::new(tell));
    }

    /// Where every window is, in logical pixels — what a new one cascades
    /// past. See [`crate::windows::cascade`].
    pub fn corners(&self) -> Vec<(f64, f64)> {
        self.inner
            .windows
            .values()
            .filter_map(|view| {
                let scale = view.window.scale_factor();
                let at = view.window.outer_position().ok()?.to_logical::<f64>(scale);
                Some((at.x, at.y))
            })
            .collect()
    }

    /// The handle to hand out before the loop starts.
    pub fn windows(&self) -> Windows {
        self.windows.clone()
    }

    /// The window with the keyboard, else the one that had it last, else any
    /// window at all. What "in front" means to a tab looking for the group it
    /// is joining — which is macOS alone, hence the gate; the cascade below
    /// asks the same question of the corners rather than of the window.
    ///
    /// The one that had it last, because with the app in the background none
    /// has it, and "any" is the order of a hash map: a document opened from
    /// the Finder would join whichever window's tabs came up first.
    #[cfg(target_os = "macos")]
    fn front(&self) -> Option<std::sync::Arc<dyn winit::window::Window>> {
        self.front_view()
            .map(|view| std::sync::Arc::clone(&view.window))
    }

    /// The window in front: the one with the keyboard, else the one that had
    /// it last, else any.
    fn front_view(&self) -> Option<&View<Steady>> {
        self.inner
            .windows
            .values()
            .find(|view| view.window.has_focus())
            .or_else(|| self.last_focused.and_then(|id| self.inner.windows.get(&id)))
            .or_else(|| self.inner.windows.values().next())
    }

    /// One step down from the window in front, keeping its edges, and on
    /// again while the spot is taken. `None` when there is no window to step
    /// off, which is the first one.
    fn next_spot(&self) -> Option<(Position, Size)> {
        let frame = |view: &View<Steady>| {
            let scale = view.window.scale_factor();
            let at = view.window.outer_position().ok()?.to_logical::<f64>(scale);
            // The *surface* size, because that is what a window can be asked
            // to be. The outer height less the step would give a surface
            // that, with its title bar back on top, is as tall as before.
            let size = view.window.surface_size().to_logical::<f64>(scale);
            Some((at.x, at.y, size.width, size.height))
        };
        let front = self.front_view().and_then(frame);
        let (x, y, width, height) = crate::windows::cascade(front, &self.corners())?;
        Some((
            winit::dpi::LogicalPosition::new(x, y).into(),
            winit::dpi::LogicalSize::new(width, height).into(),
        ))
    }

    fn drain(&mut self, event_loop: &dyn ActiveEventLoop) {
        let specs: Vec<WindowSpec> = self.windows.queue.borrow_mut().drain(..).collect();
        for spec in specs {
            self.open(event_loop, spec);
        }
    }

    /// **A window's renderer is made ready as soon as it is resumed.** On
    /// the desktop the renderer makes its device before `resume` returns, and
    /// then sends `ResumeReady` through the proxy. But while macOS animates a
    /// window being maximized, which takes about 300ms, it does not deliver
    /// what the proxy sends, so the window would draw nothing until the
    /// animation ended. So the shell completes the resume itself, and drops
    /// the `ResumeReady` that arrives later, since completing twice would
    /// register the page widgets' textures twice.
    fn finish_resume(&mut self, id: WindowId) {
        if let Some(view) = self.inner.windows.get_mut(&id) {
            if view.complete_resume() {
                self.ready_early.insert(id);
            }
        }
    }

    fn open(&mut self, event_loop: &dyn ActiveEventLoop, spec: WindowSpec) {
        // Which window a tab is joining, asked before this one is made.
        #[cfg(target_os = "macos")]
        let joining = if spec.tab { self.front() } else { None };
        // One renderer per window: `DioxusNativeWindowRenderer` is an
        // `Rc<RefCell<VelloWindowRenderer>>` over one surface, and a surface
        // belongs to one window. [`Steady`] is that renderer with the scene
        // reset at the top of every frame — see `steady.rs`, which is the
        // whole account of why.
        let renderer = Steady::new();

        let mut doc = DioxusDocument::new(
            spec.vdom,
            DocumentConfig {
                navigation_provider: Some(crate::nav::provider()),
                // Without this, `dangerous_inner_html` silently does nothing,
                // and every icon comes out blank. `dioxus_native::launch`
                // passes it behind its `html` feature; a shell that makes its
                // own windows has to pass it too.
                html_parser_provider: Some(std::sync::Arc::new(blitz_html::HtmlProvider)),
                ..Default::default()
            },
        );
        crate::styles::title_font(&mut blitz_dom::Document::inner_mut(&mut doc));

        let config =
            WindowConfig::with_attributes(Box::new(doc) as _, renderer.clone(), spec.attributes);
        let mut view = View::init(config, event_loop, &self.proxy);
        self.labels.insert(view.window_id(), spec.label.clone());

        // The Dioxus half, which `BlitzApplication` knows nothing about.
        let windows = self.windows.clone();
        let winit_window = std::sync::Arc::clone(&view.window);
        let shell_provider = view.doc.inner().shell_provider.clone();
        // What `use_window()` was reached for and the only thing it was
        // reached for. See `Screen` in `app.rs`: a component that asks winit
        // how big it is cannot be built without winit, and the harness has no
        // window at all.
        let screen = {
            let window = std::sync::Arc::clone(&view.window);
            crate::app::Screen::new(move || {
                let size = window.surface_size();
                let scale = window.scale_factor();
                (size.width as f64 / scale, size.height as f64 / scale, scale)
            })
        };
        // What this window can be asked to do. Every one of them goes back
        // out through the proxy rather than being done here — see the module
        // comment: the ask arrives from inside a borrow of this very window.
        // What the machine says about light and dark. `None` where the
        // platform will not say, which winit allows and this reader answers
        // by leaving the theme alone. See [`crate::app::Appearance`].
        let appearance = {
            let window = std::sync::Arc::clone(&view.window);
            crate::app::Appearance::new(move || {
                window
                    .theme()
                    .map(|theme| theme == winit::window::Theme::Dark)
            })
        };
        let tabs = {
            #[cfg(target_os = "macos")]
            let window = std::sync::Arc::clone(&view.window);
            crate::app::Tabs::new(move || {
                #[cfg(target_os = "macos")]
                {
                    use winit::platform::macos::WindowExtMacOS;
                    window.num_tabs() > 1
                }
                #[cfg(not(target_os = "macos"))]
                false
            })
        };
        let frame = {
            let proxy = self.proxy.clone();
            let id = view.window_id();
            crate::app::Frame::new(move |ask| {
                let event = match ask {
                    crate::app::Ask::NewWindow => {
                        BlitzShellEvent::embedder_event(Wanted(None, Some(false), None))
                    }
                    crate::app::Ask::NewTab => {
                        BlitzShellEvent::embedder_event(Wanted(None, Some(true), None))
                    }
                    crate::app::Ask::SelectTab(at) => {
                        BlitzShellEvent::embedder_event(SelectTab(id, at))
                    }
                    crate::app::Ask::StepTab(right) => {
                        BlitzShellEvent::embedder_event(StepTab(id, right))
                    }
                    crate::app::Ask::Close => BlitzShellEvent::embedder_event(CloseOne(id)),
                    crate::app::Ask::Quit => BlitzShellEvent::embedder_event(QuitNow(id, true)),
                    crate::app::Ask::QuitAnswered => {
                        BlitzShellEvent::embedder_event(QuitNow(id, false))
                    }
                    crate::app::Ask::Minimize => BlitzShellEvent::embedder_event(Minimize(id)),
                    crate::app::Ask::FullScreen(on) => {
                        BlitzShellEvent::embedder_event(FullScreen(id, on))
                    }
                    // The picker's two answers. A window of its own goes
                    // through the same door the Dock menu and a second launch
                    // use, so a document already open is brought forward
                    // rather than opened twice.
                    crate::app::Ask::NewWindowOn(path) => {
                        BlitzShellEvent::embedder_event(Wanted(Some(path), Some(false), None))
                    }
                    crate::app::Ask::NewTabOn(path) => {
                        BlitzShellEvent::embedder_event(Wanted(Some(path), Some(true), None))
                    }
                    crate::app::Ask::UiScale(scale) => {
                        BlitzShellEvent::embedder_event(UiScale(id, scale as f32 / 100.0))
                    }
                    crate::app::Ask::SendOn(path) => {
                        BlitzShellEvent::embedder_event(Wanted(Some(path), None, None))
                    }
                    crate::app::Ask::Showing { path, title } => {
                        BlitzShellEvent::embedder_event(Swapped(id, path, title))
                    }
                };
                proxy.send_event(event);
            })
        };
        // Printing, which wants the window — a sheet on it, or a dialog
        // owned by it — and so has to be answered by the shell. The reader's
        // own default hands the file to another program, which is what Linux
        // still does and what these fall back to.
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        let printer = {
            let proxy = self.proxy.clone();
            let id = view.window_id();
            crate::app::Printer::new(move |path| {
                let path = crate::app::Printer::present(path)?;
                proxy.send_event(BlitzShellEvent::embedder_event(Print(id, path)));
                Ok(())
            })
        };
        let doc = view.downcast_doc_mut::<DioxusDocument>();
        doc.vdom.in_scope(ScopeId::ROOT, move || {
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            provide_context(printer);
            provide_context(renderer);
            provide_context(windows);
            provide_context(winit_window);
            provide_context(shell_provider);
            provide_context(screen);
            provide_context(appearance);
            provide_context(tabs);
            provide_context(frame);
        });
        doc.initial_build();

        // Where it goes: what the spec asked for, else one step down from
        // the window in front of it, the same width and that much shorter
        // so its bottom edge stays on the screen. The cascade is
        // `windows::cascade` and the argument for it is there; what is here
        // is that the shell is the only thing that knows where the windows
        // actually are, and it knows *now* rather than when the spec was
        // made. Here the window is made, placed and drawn in one turn, so
        // nothing is seen in between.
        // …unless it is a tab, which has no frame of its own to place: the
        // window it joins owns the frame and the cascade would be a window
        // stepping off itself. Only macOS has tabs; elsewhere a "tab" is a
        // window, and it is placed as one.
        let position = if spec.tab && cfg!(target_os = "macos") {
            None
        } else if let Some(position) = spec.position {
            Some(position)
        } else if let Some((position, size)) = self.next_spot() {
            let _ = view.window.request_surface_size(size);
            Some(position)
        } else {
            None
        };
        if let Some(position) = position {
            let before = view.window.outer_position().ok();
            view.window.set_outer_position(position);
            if self.trace {
                let after = view.window.outer_position().ok();
                eprintln!(
                    "shell: window {:?} asked for {:?}; before {:?}, after {:?}",
                    view.window_id(),
                    position,
                    before,
                    after
                );
            }
        }

        let id = view.window_id();
        self.inner.windows.insert(id, view);
        // The tab is joined once the window exists and before anything else
        // happens to it. `joining` was read before it did, because "the
        // window in front" stops meaning what it meant the moment there is a
        // new one. See `tabs.rs`.
        #[cfg(target_os = "macos")]
        if let (Some(front), Some(view)) = (joining, self.inner.windows.get(&id)) {
            crate::tabs::tab_onto(front.as_ref(), view.window.as_ref());
        }
        if self.started {
            // A window made after the first `can_create_surfaces` is resumed
            // here, and made ready at once (see `finish_resume`). Both need
            // the view in the map, which is why the insert above happens
            // either way.
            if let Some(view) = self.inner.windows.get_mut(&id) {
                view.resume();
                view.request_redraw();
            }
            self.finish_resume(id);
        }
    }
}

/// **Backspace is not a key on a Mac.**
///
/// AppKit does not deliver the editing keys as keystrokes. It reads them
/// against the standard key bindings and calls `doCommandBySelector:` with a
/// name — `deleteBackward:`, `moveToBeginningOfLine:` — which winit surfaces as
/// [`ApplicationHandlerExtMacOS::standard_key_binding`], a *separate* callback
/// from `window_event`. `blitz-dom` knows this: its `Key::Backspace` arm is
/// `#[cfg(not(target_os = "macos"))]`.
///
/// `BlitzApplication` implements the callback and returns itself from
/// `macos_handler`; a shell that wraps it and implements `ApplicationHandler`
/// itself answers `None` by default and drops every one of those commands, and
/// every text field is then write-only.
#[cfg(target_os = "macos")]
impl winit::platform::macos::ApplicationHandlerExtMacOS for Shell {
    fn standard_key_binding(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        window_id: WindowId,
        action: &str,
    ) {
        if keystroke_did(action) {
            return;
        }
        if action.starts_with("move") {
            self.appkit_moved = Some(window_id);
        }
        self.inner
            .standard_key_binding(event_loop, window_id, action);
    }
}

/// **An arrow is a key on a Mac, and a command as well.** AppKit sends
/// `moveLeft:` for ← *and* winit delivers the keystroke, and `blitz-dom` acts
/// on both — its arrow and forward-delete arms have no `cfg`, unlike
/// Backspace's — so the caret would go two characters for every press. These are
/// the commands the keystroke has already carried out, for the same key with
/// the same modifiers; everything else (⌥← as a word, Backspace) is AppKit's.
pub fn keystroke_did(command: &str) -> bool {
    matches!(
        command,
        "moveLeft:"
            | "moveRight:"
            | "moveUp:"
            | "moveDown:"
            | "moveLeftAndModifySelection:"
            | "moveRightAndModifySelection:"
            | "moveUpAndModifySelection:"
            | "moveDownAndModifySelection:"
            | "deleteForward:"
            | "insertNewline:"
    )
}

/// **⌥← on a Mac is a command and then a keystroke, in that order.** AppKit
/// sends `moveWordLeft:` first — winit queues it ahead of the key — and
/// `blitz-dom`'s arrow arm, which reads ⌘ as its word modifier and ignores
/// Option, then moves the caret one character more: over the space the word
/// has stopped at. The keystroke still goes to the page, for the keymap; what
/// it does to the caret is taken back with [`put_caret`].
pub fn caret(doc: &mut blitz_dom::BaseDocument) -> Option<(blitz_dom::NodeId, usize, usize)> {
    let id = doc.get_focussed_node_id()?;
    let mut caret = None;
    doc.with_text_input(id, |driver| {
        let selection = driver.editor.raw_selection();
        caret = Some((id, selection.anchor().index(), selection.focus().index()));
    });
    caret
}

pub fn put_caret(
    doc: &mut blitz_dom::BaseDocument,
    (id, anchor, focus): (blitz_dom::NodeId, usize, usize),
) {
    doc.with_text_input(id, |mut driver| driver.select_byte_range(anchor, focus));
}

impl Shell {
    /// A window's event, the close included: `CloseRequested` here closes
    /// the window, whoever asked.
    fn handle(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        if matches!(event, WindowEvent::CloseRequested) {
            if self.trace {
                eprintln!(
                    "shell: closing {:?}, {} open",
                    window_id,
                    self.inner.windows.len()
                );
            }
            // Before `BlitzApplication` drops the window, because everything
            // this gives back is asked *of* the window: what it was showing,
            // and the document it was having watched. Afterwards there is a
            // `WindowId` and nothing to look it up in.
            // An id is an address and comes round again: a later window must
            // still get its first paint.
            self.painted.remove(&window_id);
            self.ui_scales.remove(&window_id);
            self.ready_early.remove(&window_id);
            #[cfg(not(target_os = "macos"))]
            self.minimised.remove(&window_id);
            // The last window going ends the event loop, and a document
            // handed over from now on would be sent to nothing. Left
            // unanswered, the launch that sent it opens it itself.
            if self.inner.windows.len() <= 1 {
                crate::single::closing();
            }
            if let Some(label) = self.labels.remove(&window_id) {
                if let Some(tidy) = self.tidy.as_mut() {
                    tidy(&label);
                }
            }
        }
        // Which window has the keyboard, which is what a new window cascades
        // off and what a handed-over document prefers. winit is the only
        // thing that knows, and it says so exactly once per change.
        if let WindowEvent::Occluded(hidden) = event {
            if let (Some(tell), Some(label)) = (self.seen.as_mut(), self.labels.get(&window_id)) {
                tell(label.clone(), !hidden);
            }
        }
        // Windows and X11 do not say when a window is minimised, so it is
        // asked when the window moves or its focus changes, as minimising
        // and restoring both do. winit says nothing of the size a minimised
        // window reports. On Wayland the answer is never yes.
        #[cfg(not(target_os = "macos"))]
        if matches!(event, WindowEvent::Focused(_) | WindowEvent::Moved(_)) {
            let minimised = self
                .inner
                .windows
                .get(&window_id)
                .is_some_and(|view| view.window.is_minimized() == Some(true));
            let changed = if minimised {
                self.minimised.insert(window_id)
            } else {
                self.minimised.remove(&window_id)
            };
            if let (true, Some(tell), Some(label)) =
                (changed, self.seen.as_mut(), self.labels.get(&window_id))
            {
                tell(label.clone(), !minimised);
            }
        }
        if let WindowEvent::Focused(gained) = event {
            if gained {
                self.last_focused = Some(window_id);
            }
            if let (Some(tell), Some(label)) = (self.focus.as_mut(), self.labels.get(&window_id)) {
                tell(label.clone(), gained);
            }
        }
        // A click clears the focus off the page, after which every shortcut
        // goes to `<html>`. Giving it back belongs to whoever owns the window,
        // because the one call that asks for the focus panics from inside an
        // event handler — see `app::KEYBOARD`.
        //
        // A key as well as a click, because a key can take the focused node away
        // with it: Escape closes the find bar, the field stops existing, and the
        // focus goes with it.
        let moved_focus = matches!(
            event,
            WindowEvent::PointerButton {
                state: ElementState::Released,
                ..
            } | WindowEvent::KeyboardInput { .. }
        );
        // A resize, which Blitz answers for the chrome and nobody answers for
        // the document. See [`Shell::on_resized`]. The scale factor counts as
        // one: a window dragged to a screen of a different density is the same
        // number of CSS pixels changing under the same layout.
        let resized = matches!(
            event,
            WindowEvent::SurfaceResized(_) | WindowEvent::ScaleFactorChanged { .. }
        );
        // …and a two-finger pinch, which is how a trackpad asks to zoom and is
        // not a wheel: macOS reports it as a gesture of its own, so an
        // application listening only for ⌃-wheel hears the opening of the
        // gesture at best and usually nothing at all. Blitz has no DOM event
        // for it, so it goes down the mailbox like the resize.
        // The end of the gesture is news of its own: two fingers resting on
        // the trackpad send nothing, and only the phase tells a pause from
        // the fingers lifting. See `Viewer::end_pinch`.
        let pinched = match event {
            WindowEvent::PinchGesture {
                phase: TouchPhase::Ended | TouchPhase::Cancelled,
                ..
            } => Some(None),
            WindowEvent::PinchGesture { delta, .. } if delta.is_finite() && delta != 0.0 => {
                Some(Some(delta))
            }
            _ => None,
        };
        // …and the machine going light or dark, which nothing else in this
        // process hears. See [`Shell::on_theme`].
        let themed = matches!(event, WindowEvent::ThemeChanged(_));
        // …and a document being dragged onto the window. Read *before* the
        // event is handed on, like the two above it, because `window_event`
        // takes the event by value. `DragPosition` is deliberately not
        // answered: it fires for every pixel the pointer travels and says
        // nothing that `DragEntered` has not already said.
        //
        // The files are not on the drag event: they are asked for, and come
        // in `DataTransferReceived`. A drag is taken as a copy from the moment
        // it enters, or the system turns it away before it is let go.
        let dragging = match event {
            WindowEvent::DragEntered { id, .. } => {
                let _ = event_loop.set_valid_dnd_actions(id, &[DndAction::Copy]);
                if let Ok(serial) = event_loop.fetch_data_transfer(id, &TypeHint::UriList) {
                    self.fetches.insert(serial, (window_id, false));
                }
                None
            }
            WindowEvent::DragLeft { .. } => {
                // Anything still on its way is about a drag that is gone.
                self.fetches.retain(|_, (window, _)| *window != window_id);
                Some(Drag::Left)
            }
            WindowEvent::DragDropped { id, .. } => {
                match event_loop.fetch_data_transfer(id, &TypeHint::UriList) {
                    Ok(serial) => {
                        self.fetches.insert(serial, (window_id, true));
                        None
                    }
                    Err(_) => Some(Drag::Refused),
                }
            }
            WindowEvent::DataTransferReceived {
                serial, ref value, ..
            } => self.fetches.remove(&serial).map(|(_, dropped)| {
                #[cfg_attr(not(target_os = "macos"), allow(clippy::map_identity))]
                let documents: Vec<String> = value
                    .try_as_file_paths()
                    .unwrap_or_default()
                    .into_iter()
                    .map(|path| {
                        #[cfg(target_os = "macos")]
                        let path = crate::openfiles::resolved(path);
                        path
                    })
                    .filter(|path| is_document(path))
                    .map(|path| path.to_string_lossy().into_owned())
                    .collect();
                match (dropped, documents.is_empty()) {
                    (false, empty) => Drag::Over(!empty),
                    (true, true) => Drag::Refused,
                    (true, false) => Drag::Drop(documents),
                }
            }),
            _ => None,
        };
        // …and the first frame a window draws, which is the one moment a field
        // can already be on screen without anything having happened. See
        // [`Shell::painted`]. Asked before the event is handed on, because
        // that consumes it.
        let first_paint =
            matches!(event, WindowEvent::RedrawRequested) && self.painted.insert(window_id);
        // Where the focus was before a key, for `app::caret_on_arrival`.
        let focus_before = matches!(event, WindowEvent::KeyboardInput { .. }).then(|| {
            self.inner
                .windows
                .get(&window_id)
                .and_then(|view| view.doc.inner().get_focussed_node_id())
        });
        let button = match event {
            WindowEvent::PointerButton { state, .. } => Some(state),
            _ => None,
        };
        if button == Some(ElementState::Pressed) {
            self.pressed_from = self
                .inner
                .windows
                .get(&window_id)
                .map(|view| (window_id, view.doc.inner().get_focussed_node_id()));
            // Before Blitz puts the selection down. See `app::window_menu`.
            if let Some(view) = self.inner.windows.get(&window_id) {
                crate::app::note_selection(&view.doc.inner());
            }
        }
        // See [`caret`].
        let arrow = match &event {
            WindowEvent::KeyboardInput { event, .. } => {
                use winit::keyboard::{Key, NamedKey};
                matches!(
                    event.logical_key,
                    Key::Named(
                        NamedKey::ArrowLeft
                            | NamedKey::ArrowRight
                            | NamedKey::ArrowUp
                            | NamedKey::ArrowDown
                    )
                )
            }
            _ => false,
        };
        let keyed = matches!(event, WindowEvent::KeyboardInput { .. });
        let kept = if keyed {
            let moved = self.appkit_moved.take() == Some(window_id);
            (moved && arrow)
                .then(|| self.inner.windows.get_mut(&window_id))
                .flatten()
                .and_then(|view| caret(&mut view.doc.inner_mut()))
        } else {
            None
        };
        if let WindowEvent::ModifiersChanged(held) = &event {
            self.modifiers = held.state();
        }
        // Enter or Space on a focused button, and the arrows in a menu, are
        // answered here and go no further. See [`crate::app::keys_on_controls`].
        let control = match &event {
            WindowEvent::KeyboardInput { event: key, .. }
                if key.state == ElementState::Pressed && self.modifiers.is_empty() =>
            {
                use crate::app::ControlKey;
                use winit::keyboard::{Key, NamedKey};
                match &key.logical_key {
                    Key::Named(NamedKey::Enter) if !key.repeat => Some(ControlKey::Enter),
                    Key::Character(c) if c == " " && !key.repeat => Some(ControlKey::Space),
                    Key::Named(NamedKey::ArrowUp) => Some(ControlKey::Up),
                    Key::Named(NamedKey::ArrowDown) => Some(ControlKey::Down),
                    _ => None,
                }
            }
            _ => None,
        };
        let answered = control.is_some_and(|control| {
            let Some(view) = self.inner.windows.get_mut(&window_id) else {
                return false;
            };
            let answer = crate::app::keys_on_controls(&mut view.doc.inner_mut(), control);
            match answer {
                crate::app::OnControls::Pass => false,
                crate::app::OnControls::Moved => {
                    view.request_redraw();
                    true
                }
                crate::app::OnControls::Press(button, events) => {
                    for event in *events {
                        view.doc.handle_ui_event(event);
                    }
                    crate::app::after_press(&mut view.doc.inner_mut(), button);
                    view.request_redraw();
                    true
                }
            }
        });
        #[cfg(target_os = "macos")]
        let pointed = matches!(
            event,
            WindowEvent::PointerMoved { .. } | WindowEvent::PointerButton { .. }
        );
        if !answered {
            self.inner.window_event(event_loop, window_id, event);
        }
        #[cfg(target_os = "macos")]
        if let Some(icon) = pointed
            .then(|| self.inner.windows.get(&window_id))
            .flatten()
            .and_then(|view| view.doc.inner().get_cursor())
        {
            show_cursor(icon);
        }
        if keyed {
            self.pin_ui_scale(window_id);
        }
        if let (Some(kept), Some(view)) = (kept, self.inner.windows.get_mut(&window_id)) {
            put_caret(&mut view.doc.inner_mut(), kept);
        }
        if resized {
            // The size goes with the news, because the one thing that wants
            // it outside this file is the setting that remembers it — and
            // `main.rs`, which is where that is written, has no window to
            // ask. Logical, not physical: a setting written in device pixels
            // comes back at half the size on the next screen.
            let geometry = self.inner.windows.get(&window_id).map(|view| {
                let scale = view.window.scale_factor();
                let size = view.window.surface_size();
                (
                    size.width as f64 / scale,
                    size.height as f64 / scale,
                    view.window.is_maximized(),
                    view.window.fullscreen().is_some(),
                )
            });
            if let (Some(label), Some((width, height, maximized, full)), Some(tell)) = (
                self.labels.get(&window_id).cloned(),
                geometry,
                self.resized.as_mut(),
            ) {
                tell(&label, width, height, maximized, full);
            }
        }
        if let Some(delta) = pinched {
            if let (Some(label), Some(tell)) =
                (self.labels.get(&window_id).cloned(), self.pinched.as_mut())
            {
                tell(&label, delta);
            }
        }
        if themed {
            if let (Some(label), Some(tell)) =
                (self.labels.get(&window_id).cloned(), self.themed.as_mut())
            {
                tell(&label);
            }
        }
        if let Some(drag) = dragging {
            if let (Some(label), Some(tell)) =
                (self.labels.get(&window_id).cloned(), self.dropped.as_mut())
            {
                tell(&label, drag);
            }
        }
        if moved_focus || first_paint {
            if let Some(view) = self.inner.windows.get_mut(&window_id) {
                crate::app::give_keyboard_back(&mut view.doc.inner_mut());
                view.request_redraw();
            }
        }
        if button == Some(ElementState::Released) {
            // A press in one window and a release in another is not a click
            // in either, and the node it remembers is the other document's.
            if let (Some((_, before)), Some(view)) = (
                self.pressed_from.take_if(|(from, _)| *from == window_id),
                self.inner.windows.get_mut(&window_id),
            ) {
                if crate::app::select_on_arrival(&mut view.doc.inner_mut(), before) {
                    view.request_redraw();
                }
            }
        }
        if let (Some(before), Some(view)) = (focus_before, self.inner.windows.get_mut(&window_id)) {
            if crate::app::caret_on_arrival(&mut view.doc.inner_mut(), before) {
                view.request_redraw();
            }
        }
        // Asked on every event rather than only where the focus moved: a
        // field's editor is not built until the layout after it is mounted,
        // and a layout happens on a redraw rather than on anything this sees
        // go past. See [`Shell::keep_ime_in_step`], which does nothing at all
        // unless something is being typed into.
        self.keep_ime_in_step(window_id);
        // The same timing for the same reason: a field's caret can only be
        // placed once the field has an editor. See [`crate::app::place_carets`].
        if let Some(view) = self.inner.windows.get_mut(&window_id) {
            let mut doc = view.doc.inner_mut();
            // See [`crate::sidebar::reveal_rows`], which wants the same. It
            // comes after `scroll_to_top`, which would undo it in a Settings
            // that opens at the fonts.
            let moved = crate::app::place_carets(&mut doc)
                | crate::prefs::scroll_to_top(&mut doc)
                | crate::sidebar::reveal_rows(&mut doc)
                | crate::app::keyboard_if_lost(&mut doc);
            if moved {
                drop(doc);
                view.request_redraw();
            }
        }
    }
}

impl ApplicationHandler for Shell {
    /// See [`ApplicationHandlerExtMacOS`] above: without this, winit answers
    /// `None` and every editing key on a Mac is lost.
    #[cfg(target_os = "macos")]
    fn macos_handler(
        &mut self,
    ) -> Option<&mut dyn winit::platform::macos::ApplicationHandlerExtMacOS> {
        Some(self)
    }

    /// Where a window is actually born. Winit calls this once the platform can
    /// make surfaces, and again after a `destroy_surfaces`; everything queued
    /// so far is brought up by `BlitzApplication`, which resumes every window
    /// it holds.
    fn can_create_surfaces(&mut self, event_loop: &dyn ActiveEventLoop) {
        // Winit calls this more than once — on macOS it comes again after the
        // window is on screen — and `BlitzApplication::can_create_surfaces`
        // resumes *every* window it holds each time. A second resume builds a
        // second renderer, and the first one's registered textures are still
        // in the window renderer's map: the next frame draws an image whose
        // override belongs to a renderer that no longer exists, which Vello
        // reports as "tried to draw an invalid empty image ... maybe it was
        // registered to a different renderer", a panic. So the first call
        // is the one that resumes; after it, a new window resumes itself in
        // `open`.
        if let Some(spec) = self.launch.take().and_then(|launch| launch()) {
            self.windows.queue.borrow_mut().push(spec);
        }
        self.drain(event_loop);
        if !self.started {
            // **⌘N is a window, where macOS would make it a tab.**
            // `allowsAutomaticWindowTabbing` is on by default, and Apple's own
            // default for *Prefer tabs when opening documents* is "In Full
            // Screen" — so a reader in full screen who asked for a second
            // window would get a second tab, with no way to ask for the other
            // thing. Off, a tab is something asked for by name and nothing
            // else; explicit tabbing goes on working, which is what `tabs.rs`
            // uses. The call has to be made from inside the loop because that
            // is where an `ActiveEventLoop` exists.
            #[cfg(target_os = "macos")]
            {
                use winit::platform::macos::ActiveEventLoopExtMacOS;
                event_loop.set_allows_automatic_window_tabbing(false);
            }
            self.inner.can_create_surfaces(event_loop);
            self.started = true;
            let ids: Vec<WindowId> = self.inner.windows.keys().copied().collect();
            for id in ids {
                self.finish_resume(id);
            }
        }
    }

    fn destroy_surfaces(&mut self, event_loop: &dyn ActiveEventLoop) {
        self.started = false;
        self.inner.destroy_surfaces(event_loop);
    }

    fn resumed(&mut self, event_loop: &dyn ActiveEventLoop) {
        self.inner.resumed(event_loop);
    }

    fn suspended(&mut self, event_loop: &dyn ActiveEventLoop) {
        self.inner.suspended(event_loop);
    }

    fn new_events(&mut self, event_loop: &dyn ActiveEventLoop, cause: StartCause) {
        self.inner.new_events(event_loop, cause);
    }

    fn window_event(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        // The close button: the window is asked, and closes itself through
        // `CloseOne` when it may.
        if matches!(event, WindowEvent::CloseRequested) {
            if let (Some(label), Some(asked)) =
                (self.labels.get(&window_id).cloned(), self.closing.as_mut())
            {
                asked(&label, false);
                return;
            }
        }
        self.handle(event_loop, window_id, event);
    }

    /// Blitz's events arrive on a channel and the proxy only says "there
    /// is something on it", so the shell drains the same queue the
    /// application would and takes its own three events out of it.
    fn proxy_wake_up(&mut self, event_loop: &dyn ActiveEventLoop) {
        while let Ok(event) = self.inner.event_queue.try_recv() {
            if let BlitzShellEvent::Embedder(ref payload) = event {
                if payload.downcast_ref::<Spawn>().is_some() {
                    self.drain(event_loop);
                    continue;
                }
                if let Some(wanted) = payload.downcast_ref::<Wanted>() {
                    // A request queued behind the last window's close would
                    // make a window that goes with the event loop. Left
                    // unanswered, the launch opens the document itself.
                    if crate::single::is_closing() {
                        continue;
                    }
                    if let Some(taken) = &wanted.2 {
                        if taken.send(()).is_err() {
                            continue;
                        }
                    }
                    // Taken out and put back rather than borrowed, because the
                    // factory is `FnMut` and what it does is make a window
                    // through this same shell.
                    if let Some(mut factory) = self.factory.take() {
                        let spec = factory(wanted.0.clone());
                        self.factory = Some(factory);
                        if let Some(spec) = spec {
                            let tab = wanted.1.unwrap_or(spec.tab);
                            self.open(event_loop, spec.tabbed(tab));
                        }
                    } else {
                        eprintln!("shell: asked for a window with no factory set");
                    }
                    continue;
                }
                if let Some(Show(label)) = payload.downcast_ref::<Show>() {
                    let id = self
                        .labels
                        .iter()
                        .find(|(_, known)| *known == label)
                        .map(|(id, _)| *id);
                    if let Some(view) = id.and_then(|id| self.inner.windows.get(&id)) {
                        view.window.set_minimized(false);
                        view.window.focus_window();
                    }
                    continue;
                }
                if let Some(Swapped(id, path, title)) = payload.downcast_ref::<Swapped>() {
                    // The window wears the document's name, spelled the way
                    // `Session::window` spells it for a window that was born
                    // on one.
                    if let Some(view) = self.inner.windows.get(id) {
                        // …and wears the application's own name when it is
                        // showing nothing, rather than " — Moonowl" with a
                        // hole where a document used to be.
                        view.window.set_title(&if title.is_empty() {
                            "Moonowl".to_string()
                        } else {
                            format!("{title} — Moonowl")
                        });
                    }
                    if let (Some(label), Some(swap)) =
                        (self.labels.get(id).cloned(), self.swap.as_mut())
                    {
                        swap(&label, path);
                    }
                    continue;
                }
                if let Some(CloseOne(id)) = payload.downcast_ref::<CloseOne>() {
                    // The same path a click on the close button takes, rather
                    // than a second way of closing a window: everything that
                    // has to be given back is hung off `CloseRequested`. The
                    // window has answered the question already.
                    self.handle(event_loop, *id, WindowEvent::CloseRequested);
                    continue;
                }
                if let Some(SelectTab(id, at)) = payload.downcast_ref::<SelectTab>() {
                    // One-based coming in, because ⌘1 is the first tab, and
                    // winit's own call is zero-based. Past the last tab is the
                    // last tab: ⌘9 with three tabs is the third.
                    #[cfg(target_os = "macos")]
                    if let Some(view) = self.inner.windows.get(id) {
                        use winit::platform::macos::WindowExtMacOS;
                        let last = view.window.num_tabs().saturating_sub(1);
                        view.window
                            .select_tab_at_index(at.saturating_sub(1).min(last));
                    }
                    #[cfg(not(target_os = "macos"))]
                    let _ = (id, at);
                    continue;
                }
                if let Some(StepTab(id, right)) = payload.downcast_ref::<StepTab>() {
                    #[cfg(target_os = "macos")]
                    if let Some(view) = self.inner.windows.get(id) {
                        crate::tabs::step(view.window.as_ref(), *right);
                    }
                    #[cfg(not(target_os = "macos"))]
                    let _ = (id, right);
                    continue;
                }
                #[cfg(any(target_os = "macos", target_os = "windows"))]
                if let Some(Print(id, path)) = payload.downcast_ref::<Print>() {
                    if let Some(view) = self.inner.windows.get(id) {
                        // The hand-off is the fallback, not the answer: a
                        // document the system will not print is still one
                        // somebody wants on paper.
                        #[cfg(target_os = "macos")]
                        if let Err(said) = crate::print::sheet(view.window.as_ref(), path) {
                            eprintln!("print: {said}");
                            let _ = crate::app::Printer::to_the_system().print(path);
                        }
                        // Modal dialog, then the job: both block, so neither
                        // runs on the event loop.
                        #[cfg(target_os = "windows")]
                        {
                            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
                            let hwnd = match view.window.window_handle().map(|h| h.as_raw()) {
                                Ok(RawWindowHandle::Win32(h)) => h.hwnd.get(),
                                _ => 0,
                            };
                            let path = path.clone();
                            let name = std::path::Path::new(&path)
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| path.clone());
                            std::thread::spawn(move || {
                                if let Err(said) = crate::print::dialog(hwnd, &path, &name) {
                                    eprintln!("print: {said}");
                                    let _ = crate::app::Printer::to_the_system().print(&path);
                                }
                            });
                        }
                    }
                    continue;
                }
                if let Some(FullScreen(id, on)) = payload.downcast_ref::<FullScreen>() {
                    if let Some(view) = self.inner.windows.get(id) {
                        view.window.set_fullscreen(
                            on.then_some(winit::monitor::Fullscreen::Borderless(None)),
                        );
                    }
                    continue;
                }
                if let Some(UiScale(id, scale)) = payload.downcast_ref::<UiScale>() {
                    self.ui_scales.insert(*id, *scale);
                    self.pin_ui_scale(*id);
                    continue;
                }
                if let Some(Minimize(id)) = payload.downcast_ref::<Minimize>() {
                    if let Some(view) = self.inner.windows.get(id) {
                        view.window.set_minimized(true);
                    }
                    continue;
                }
                // A Quit asks every window in turn, the one in front first;
                // each asks the reader if it has to and answers with
                // `QuitNow`. Once none is left to ask, the app ends.
                let quit = payload.downcast_ref::<Quit>().is_some();
                let now = payload.downcast_ref::<QuitNow>();
                let agreed = now.map(|QuitNow(id, _)| *id);
                // A Quit of the reader's own begins again, so that a window
                // that kept its draft last time, or came since, is asked.
                let fresh = quit || now.is_some_and(|QuitNow(_, own)| *own);
                if fresh || agreed.is_some() {
                    let open: Vec<WindowId> = (self.inner.windows.keys().copied())
                        .filter(|id| self.labels.contains_key(id))
                        .collect();
                    let next = self.quitting.heard(fresh, agreed, self.last_focused, &open);
                    if let (Some(next), Some(asked)) = (next, self.closing.as_mut()) {
                        if let Some(view) = self.inner.windows.get(&next) {
                            // A minimized window would be asked where
                            // nobody sees it, and the Quit would seem to do
                            // nothing.
                            view.window.set_minimized(false);
                            view.window.focus_window();
                        }
                        asked(&self.labels[&next], true);
                        continue;
                    }
                    if let Some(leaving) = self.leaving.as_mut() {
                        leaving();
                    }
                    // Every window closed through the door a window closes
                    // through, so that each of them gives back what it holds
                    // — and whoever raised the flag that says this is a quit
                    // has already done so, which is what stops the session
                    // being forgotten on the way out. See
                    // [`crate::windows::Desk::closing`].
                    let ids: Vec<WindowId> = self.inner.windows.keys().copied().collect();
                    for id in ids {
                        self.handle(event_loop, id, WindowEvent::CloseRequested);
                    }
                    self.inner.windows.clear();
                    event_loop.exit();
                    continue;
                }
            }
            if let BlitzShellEvent::ResumeReady { window_id } = event {
                if self.ready_early.remove(&window_id) {
                    continue;
                }
            }
            if let BlitzShellEvent::Accessibility { window_id, data } = &event {
                self.read_out_asked(*window_id, data);
            }
            self.inner.handle_blitz_shell_event(event_loop, event);
        }
        // A field can arrive without a window event to announce it: ⌘F is a
        // keystroke, the bar it opens is rendered on the poll that follows,
        // and the field's editor is not built until the layout after that. So
        // the question is asked again once the queue is drained, and every
        // window is asked because a poll names none. See
        // [`Shell::keep_ime_in_step`].
        let ids: Vec<WindowId> = self.inner.windows.keys().copied().collect();
        for id in ids {
            self.keep_ime_in_step(id);
            // A render happens on a poll, so this is the last chance before
            // the window is painted. See [`crate::prefs::hide_empty`].
            if let Some(view) = self.inner.windows.get_mut(&id) {
                if crate::prefs::hide_empty(&mut view.doc.inner_mut()) {
                    view.request_redraw();
                }
            }
        }
    }
}

/// Shows the pointer shape that Blitz chose for whatever is under the pointer.
///
/// winit gives the shape to AppKit as a cursor rectangle, and AppKit applies
/// it only when it next checks its cursor rectangles, which can be as late as
/// the next click. Setting the cursor directly shows the new shape as soon as
/// the pointer moves, so the sidebar's narrow edge shows the resize shape
/// while it is hovered.
#[cfg(target_os = "macos")]
fn show_cursor(icon: winit::cursor::CursorIcon) {
    use objc2::runtime::{AnyClass, AnyObject};
    use objc2::sel;
    use winit::cursor::CursorIcon;
    let Some(class) = AnyClass::get(c"NSCursor") else {
        return;
    };
    // These are the shapes the stylesheet asks for. Any other shape is left to winit.
    let name = match icon {
        CursorIcon::Default => sel!(arrowCursor),
        CursorIcon::Text => sel!(IBeamCursor),
        CursorIcon::Pointer => sel!(pointingHandCursor),
        CursorIcon::Crosshair => sel!(crosshairCursor),
        // `columnResizeCursor` exists from macOS 15 on, and winit uses it there too.
        CursorIcon::ColResize if class.class_method(sel!(columnResizeCursor)).is_some() => {
            sel!(columnResizeCursor)
        }
        CursorIcon::ColResize => sel!(resizeLeftRightCursor),
        _ => return,
    };
    unsafe {
        let cursor: *mut AnyObject = objc2::msg_send![class, performSelector: name];
        if let Some(cursor) = cursor.as_ref() {
            let _: () = objc2::msg_send![cursor, set];
        }
    }
}
