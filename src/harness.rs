//! The reader, driven with no window and no screen.
//!
//! Most of it is upstream's. `blitz_test_harness::Harness` builds a
//! `DioxusDocument`, resolves style and layout against a stated viewport, and
//! synthesises pointer, wheel and key events through the *real* event
//! pipeline. What this file adds is three things:
//!
//! *A reader to drive* — the document, the theme, the viewport and the
//! contexts the components expect, in one call.
//!
//! *`state()`*, which reads the interface the way somebody looking at it
//! would: the page off the pill, the zoom off its chip, the theme off the
//! button that changes it. Deliberately not out of the `Viewer`, because the
//! *wiring* between the `Viewer` and the screen can break while the `Viewer`
//! itself is right. Two things come
//! from attributes instead, having no pixels of their own — where the reader
//! is scrolled to, and which pages the mounting window holds.
//!
//! *`screenshot()`*. `vello_cpu` is a
//! `PaintScene` that rasterises deterministically on any machine, and pages
//! come out of it through `Software` in `page.rs`.
//!
//! ```no_run
//! use moonowl::harness::Reader;
//! let mut reader = Reader::open("book.pdf");
//! reader.press("j");
//! assert!(reader.state().scroll > 0.0);
//! reader.save_png("/tmp/page.png");
//! ```

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use anyrender::PaintScene;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::Document as _;
use blitz_dom::DocumentConfig;
use blitz_test_harness::Harness;
use blitz_traits::events::BlitzImeEvent;
use blitz_traits::shell::{ColorScheme, Viewport};
use dioxus::prelude::VirtualDom;
use dioxus_core::{provide_context, ScopeId};
use dioxus_native::DioxusDocument;
use keyboard_types::{Code, Key, Modifiers};
use peniko::kurbo::Rect;
use peniko::{Color, Fill};

use crate::app::{Away, Config, Handle, Reader as ReaderComponent, ReaderProps, Screen};
use crate::emit::Event;
use crate::page::Chosen;
use crate::palette;
use crate::render::{self, PageSource};

/// How the reader is opened. The defaults are a window a book is comfortable
/// in, at a density of one — a test wants the same pixels on every machine,
/// and a retina factor of two quadruples what the CPU rasteriser has to do.
pub struct Options {
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    /// A place in the theme list, as `--theme` takes. `None` is whatever the
    /// settings say, which in a fresh directory is Moonowl Light.
    pub theme: Option<usize>,
    /// `keys.toml`, as a table: action name against the keys it should
    /// answer to. Written into the config directory before the reader opens,
    /// so what is exercised is the real path — `keys::load`, reading a real
    /// file off a real disk — rather than a table handed straight to the
    /// keymap.
    pub keys: BTreeMap<String, Vec<String>>,
    /// Settings written into the config directory before the reader opens,
    /// as key against value.
    ///
    /// Some of what this reader does is not reachable by pressing anything. `scroll_mode` is
    /// the case in point — the brief says continuous scrolling may only change
    /// if the reader opts in, so a line in `settings.toml` is the whole of the
    /// interface for it.
    ///
    /// Written through [`crate::settings::set_many`], so a test
    /// exercises the real loader reading a real file.
    pub settings: Vec<(String, serde_json::Value)>,
    /// Whether the real watcher runs behind this reader — `watch.rs`, on a
    /// thread, over the themes directory and the document.
    ///
    /// **Off by default, and a test should think before turning it on.** The
    /// thread cannot be stopped, so every reader that starts one leaves one
    /// behind for the rest of the run, reporting at the speed of the file
    /// system. [`Reader::deliver`] posts the same news deterministically; this
    /// is for the one test that has to prove the wire.
    pub watch: bool,
    /// A document this window is to ask the password for, if there is one —
    /// the prop `Session::window_on` hands a window it made on a locked file.
    /// See [`Reader::locked`].
    pub asking: Option<String>,
    /// What the picker answers with, in order — one path per Open, and
    /// nothing left means the reader cancelled.
    ///
    /// **The one door in this crate a test must not be able to open for
    /// real**: `Pick`'s default is the system's own file dialog, which is a
    /// modal window that would sit there until somebody clicked it. Same
    /// shape and same reason as [`crate::app::Clip`], one step further —
    /// a clipboard takes something away, a modal window takes the run.
    pub picks: Vec<String>,
    /// What a page edit's file dialog answers with, in order: one list of
    /// paths per dialog, and an empty list or nothing left is a dialog the
    /// reader cancelled. See [`crate::app::Choose`].
    pub chooses: Vec<Vec<String>>,
    /// What the machine says about light and dark before the reader opens.
    ///
    /// `None` is a machine that will not say, which is winit's own `None` and
    /// this harness's default — so a test that does not care about appearance
    /// gets a reader that follows nothing, whatever `follow_system_theme`
    /// happens to be.
    pub appearance: Option<bool>,
    /// Whether the window is one tab of several, which only macOS answers yes.
    pub tabbed: bool,
    /// What the other windows of the process are showing — the desk a
    /// reader asks before opening a document in a window of its own. `None`
    /// is a reader with no process around it, which most tests are.
    pub desk: Option<crate::windows::Desk>,
    /// Lay out in the machine's own font rather than the one in `tests/fonts`.
    ///
    /// **Off, and that is what makes a pass on one platform a pass on all
    /// three.** SF Pro, DejaVu and Segoe UI set the same words 10% apart, so
    /// an assertion with a width in it that is tuned on a Mac fails on
    /// Windows. Only what measures the Mac's own type asks for this:
    /// `tests/tracking.rs`.
    pub system_font: bool,
    /// Where this reader's settings and themes live.
    ///
    /// **A directory of its own per reader, and that is not fastidiousness.**
    /// `cargo test` runs test functions in parallel and every one of them
    /// changes settings — a theme, a zoom, a fit mode — so a shared directory
    /// would have tests writing over each other's table and reading back
    /// somebody else's answer, intermittently and by timing. It is also what
    /// keeps a test run away from the reader's own settings, which are in the
    /// directory the real binary uses.
    pub config: PathBuf,
}

/// One font and no others, so that a word is as wide on every machine.
fn pinned_font() -> blitz_dom::FontContext {
    use parley::fontique::{Blob, Collection, CollectionOptions, GenericFamily, SourceCache};
    const FONT: &[u8] = include_bytes!("../tests/fonts/DejaVuSans.ttf");
    let mut collection = Collection::new(CollectionOptions {
        shared: false,
        system_fonts: false,
    });
    let families: Vec<_> = collection
        .register_fonts(Blob::new(Arc::new(FONT) as _), None)
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    for generic in [
        GenericFamily::SansSerif,
        GenericFamily::UiSansSerif,
        GenericFamily::SystemUi,
        GenericFamily::Serif,
        GenericFamily::Monospace,
        GenericFamily::UiMonospace,
    ] {
        collection.set_generic_families(generic, families.iter().copied());
    }
    // The bullet font Blitz adds to its own default context.
    collection.register_fonts(Blob::new(Arc::new(blitz_dom::BULLET_FONT) as _), None);
    blitz_dom::FontContext {
        collection,
        source_cache: SourceCache::new_shared(),
    }
}

/// A directory nothing else in this process is using.
fn scratch_config() -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    crate::fixture::sweep();
    let dir = std::env::temp_dir().join(format!(
        "moonowl-harness-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    // A folder by this name is left over from an earlier process with the
    // same id, since the counter never repeats within one. Windows reuses
    // process ids within minutes, and the reader would otherwise start from
    // that process's settings and library.
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

impl Options {
    /// The defaults with `t` for the next theme and `s` for the spread, which
    /// ship unbound and are what a test stepping through them presses.
    pub fn with_letter_keys() -> Self {
        Options {
            keys: [
                ("next-theme".to_string(), vec!["t".to_string()]),
                ("spread".to_string(), vec!["s".to_string()]),
            ]
            .into(),
            ..Options::default()
        }
    }
}

impl Default for Options {
    fn default() -> Self {
        Options {
            width: 1100,
            height: 900,
            scale: 1.0,
            theme: None,
            keys: BTreeMap::new(),
            settings: Vec::new(),
            picks: Vec::new(),
            chooses: Vec::new(),
            watch: false,
            asking: None,
            appearance: None,
            tabbed: false,
            desk: None,
            system_font: false,
            config: scratch_config(),
        }
    }
}

/// What the interface says about itself, read off the interface.
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    /// The page the reader is on, off the field in the toolbar.
    ///
    /// **0 for a document that numbers its pages its own way**, because what
    /// the field holds is then "vii" and not a number at all — which is the
    /// interface being right rather than this being wrong: a reader looking at
    /// the front matter of a book is on page vii, and there is nowhere on
    /// screen that says it is also the seventh thing in the file. `label` is
    /// what the field actually says, and is the assertion to write for a
    /// document with labels.
    pub page: usize,
    /// What the page field says, verbatim.
    pub label: String,
    pub pages: usize,
    /// "Fit width", "Fit page", "150%" — whatever the chip says.
    pub zoom: String,
    pub theme: String,
    pub notice: String,
    /// Where the document has been moved to, in CSS pixels.
    pub scroll: f64,
    /// Which pages are in the DOM, one-based and in order. This is the
    /// mounting window, observed from outside.
    pub mounted: Vec<usize>,
    /// Whether the panel on the left is open, and which tab it is showing —
    /// "contents", "pages", or nothing at all when it is shut.
    pub sidebar: Option<String>,
    /// The panel's own width, in CSS pixels — 0.0 when it is shut. Read off
    /// its layout rather than off `sidebar_width` in the state, because a
    /// drag test is asking what the reader would actually see.
    pub sidebar_width: f64,
    /// Which thumbnails are in the DOM, one-based and in order: the column's
    /// own mounting window, which is what replaces `THUMB_CACHE`.
    pub thumbs: Vec<usize>,
    /// What the find bar says beside the field — "3 of 12", "No matches",
    /// "Searching…" — or `None` when the bar is not up.
    ///
    /// Off the interface, like everything else here: it is the sentence
    /// somebody searching would read, not a field of the `Search`.
    pub find: Option<String>,
    /// What is in the field.
    pub query: String,
    /// How many match rectangles are painted over the mounted pages. Not the
    /// number of matches — that is in `find` — but the number the reader can
    /// actually see, which is what "Highlight all" changes and the only thing
    /// that says the highlighting reached the page.
    pub hits: usize,
    /// Which results the list is showing, by their place in the whole list.
    pub results: Vec<usize>,
    /// What the document is called, off the toolbar: its own `/Title` where
    /// that is worth having, and the file's name where it is not.
    pub title: String,
    /// Whether the window is showing the start screen rather than a document.
    pub empty: bool,
    /// The recently-read list on the start screen, as it reads: the name and
    /// the page, one string a row. Empty when there is no start screen, which
    /// is what the reader would say too.
    pub recents: Vec<String>,
    /// What the drop hint says while something is being dragged over the
    /// window, or nothing at all. See [`crate::app::Viewer::dragging`].
    pub dragging: Option<String>,
    /// Whether the toolbar is on screen. ⌘T puts it away and presenting takes
    /// it with everything else — see [`crate::app::Viewer::chrome`]. Nearly
    /// every other field here is read *off* the toolbar, so a test that hides
    /// it is asserting on an empty string unless it means to.
    /// Which toolbar menu is down — "document", "theme", "view" — and nothing
    /// when none is. Read off the panel's own class, which is what a reader
    /// sees, rather than off the state behind it.
    pub menu: Option<String>,
    pub toolbar: bool,
    /// Full screen with nothing else on it.
    pub presenting: bool,
}

/// A reader with no window, driven by hand.
/// A file dialog a page edit opened: what for, and the name it suggested.
pub type Dialog = (crate::app::Choosing, Option<String>);

pub struct Reader {
    pub harness: Harness<DioxusDocument>,
    /// Kept because the harness borrows nothing of it and a test may want to
    /// ask the document a question the interface does not answer.
    pub document: Arc<dyn PageSource>,
    /// The settings directory this reader was given, so that a test can open
    /// a second reader on the same one and check that something was
    /// remembered.
    pub config: PathBuf,
    /// The colours every page paints in — what a page is drawn with, as
    /// against what the settings say.
    pub chosen: Chosen,
    width: u32,
    height: u32,
    scale: f64,
    /// The window's size as the reader itself asks for it. A `Cell` rather
    /// than the two numbers above because [`Screen`] is a closure the
    /// component holds and reads whenever it likes — which is the whole shape
    /// of the thing in the app, where it reads winit. See [`Reader::resize`].
    sizing: Rc<std::cell::Cell<(f64, f64, f64)>>,
    /// What the machine says about light and dark, read the same way and for
    /// the same reason. See [`Reader::set_appearance`].
    outside: Rc<std::cell::Cell<Option<bool>>>,
    opened: Rc<RefCell<Vec<String>>>,
    /// The mailbox the reader's watch task listens on. See [`Reader::deliver`].
    post: crate::emit::Post,
    /// Everything this reader has asked its window for, in order. See
    /// [`crate::app::Frame`]: there is no window here, so the asks are
    /// written down instead — which is how "⌘N asks for a window" and "Escape
    /// leaves full screen" are tests rather than things somebody checked once
    /// by hand in a running app.
    asks: Rc<RefCell<Vec<crate::app::Ask>>>,
    /// Everything this reader has copied, in order: what the app copied
    /// (see [`crate::app::Clip`]: the real one is the machine's clipboard,
    /// and a suite that took it would empty the clipboard of whoever is
    /// running `cargo test`), and what a text field copied through the
    /// shell (see [`FieldClipboard`]).
    copied: Arc<std::sync::Mutex<Vec<String>>>,
    /// Every document this reader handed over to print. See
    /// [`crate::app::Printer`].
    printed: Rc<RefCell<Vec<String>>>,
    /// Every file dialog a page edit opened, with the name it suggested.
    dialogs: Rc<RefCell<Vec<Dialog>>>,
    /// Every sentence the voice was asked to read aloud, with its token.
    spoken: Rc<RefCell<Vec<(String, u64)>>>,
    /// Whether the voice is reading: it was last given words, and not told
    /// to stop since.
    voice_on: Rc<std::cell::Cell<bool>>,
    /// Whether only the answers of threads are held, by
    /// [`Reader::while_answering`], and writes and reloads land.
    answers_only: bool,
}

/// The news [`Reader::while_writing`] holds back: the landing of a write or
/// of a document being opened, and the answer of a thread.
fn a_write(event: &Event) -> bool {
    matches!(
        event,
        Event::DocumentWritten | Event::Shelved | Event::DocumentOpened
    )
}

/// The news [`Reader::while_answering`] holds back: the answer of a thread.
fn an_answer(event: &Event) -> bool {
    matches!(
        event,
        Event::Shelved | Event::ReferenceFound | Event::ReferenceGlanced | Event::SourceFound
    )
}

impl Reader {
    /// Hold pdfium's lock on a thread for this long, as the renderer does
    /// while it draws a page. Returns once the lock is held.
    pub fn keep_pdfium_busy(time: std::time::Duration) -> std::thread::JoinHandle<()> {
        let (held, wait) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || {
            let _library = crate::pdfium::library();
            let _ = held.send(());
            std::thread::sleep(time);
        });
        let _ = wait.recv();
        thread
    }

    /// Tell this reader that something on the disk changed, exactly as the
    /// watcher would.
    ///
    /// The news `watch.rs` emits, in the shape it emits it, so what is tested
    /// is the reader's half of a real wire rather than a method called
    /// directly. What it skips is the file system.
    ///
    /// Pumps afterwards, because the task is woken rather than run.
    pub fn deliver(&mut self, news: crate::emit::News) {
        self.post.send(news);
        self.settle();
    }

    /// Two fingers moving apart or together on the trackpad, as one event of
    /// the stream a real gesture is.
    ///
    /// The news `main.rs` turns `WindowEvent::PinchGesture` into, delivered
    /// the way `deliver` delivers everything: there is no window here, and
    /// what is worth testing is what the reader does about the news. `delta`
    /// is the change since the last event, which is what macOS reports.
    pub fn pinch(&mut self, delta: f64) {
        self.deliver(crate::emit::News {
            event: Event::Pinched(delta),
            target: None,
        });
    }

    /// The fingers lifted, which is what ends a pinch.
    pub fn pinch_ended(&mut self) {
        self.deliver(crate::emit::News {
            event: Event::PinchEnded,
            target: None,
        });
    }

    /// A document dragged over the window, exactly as winit reports it —
    /// `true` for one this reader would open, `false` for anything else.
    ///
    /// The news `main.rs` turns `WindowEvent::DragEntered` into. What it
    /// skips is winit, which is the same line [`Reader::deliver`] draws for
    /// the watcher: there is no window here, and the half that is worth
    /// testing is what the reader does about the news.
    pub fn drag_over(&mut self, takeable: bool) {
        self.deliver(crate::emit::News {
            event: Event::DragOver(takeable),
            target: None,
        });
    }

    /// The system asked the window to close, as its close button does, or,
    /// with `quit`, asked the app to end through it, as the application
    /// menu's Quit does on a Mac.
    pub fn close_asked(&mut self, quit: bool) {
        self.deliver(crate::emit::News {
            event: Event::CloseAsked(quit),
            target: None,
        });
    }

    /// A screen reader starts reading the window, as the shell says when one
    /// first asks what is in it.
    pub fn read_out(&mut self) {
        self.deliver(crate::emit::News {
            event: Event::ReadOut,
            target: None,
        });
    }

    /// What a screen reader is told of the window now.
    pub fn told(&self) -> blitz_dom::accesskit::TreeUpdate {
        self.harness.doc.inner().build_accessibility_tree()
    }

    /// A screen reader asks something of the element it calls `name`, as
    /// `Shell` answers it. `false` when it came to nothing.
    pub fn screen_reader_asks(&mut self, name: &str, action: blitz_dom::accesskit::Action) -> bool {
        use blitz_dom::accesskit::{Action, ActionRequest, TreeId};
        let Some((node, _)) = (self.told().nodes.into_iter())
            .find(|(_, node)| node.label() == Some(name) || node.value() == Some(name))
        else {
            return false;
        };
        if action == Action::ScrollIntoView {
            let id = blitz_dom::NodeId::from_u64(node.0);
            let place = crate::app::place_on_page(&self.harness.doc.inner(), id);
            if let Some((page, place)) = place {
                self.deliver(crate::emit::News {
                    event: Event::ShowOnPage(page, place),
                    target: None,
                });
                return true;
            }
        }
        let request = ActionRequest {
            action,
            target_tree: TreeId::ROOT,
            target_node: node,
            data: None,
        };
        let answered = blitz_dom::handle_accessibility_action(&mut self.harness.doc, &request);
        self.settle();
        answered
    }

    /// The drag left the window without anything being let go.
    pub fn drag_left(&mut self) {
        self.deliver(crate::emit::News {
            event: Event::DragLeft,
            target: None,
        });
    }

    /// Something was let go on the window that this reader will not open.
    pub fn drag_refused(&mut self) {
        self.deliver(crate::emit::News {
            event: Event::DragRefused,
            target: None,
        });
    }

    /// A document let go on the window.
    pub fn drop_document(&mut self, path: &str) {
        self.drop_documents(&[path]);
    }

    /// A document handed to the window from outside: a second launch,
    /// "Open with", a double-click in the Finder.
    pub fn handed_over(&mut self, path: &str) {
        self.deliver(crate::emit::News {
            event: Event::HandedOver(path.to_string()),
            target: None,
        });
    }

    /// News that arrives without anything being waited for, so that what the
    /// test does next is done while a job this starts is still running.
    pub fn send(&mut self, event: Event) {
        self.post.send(crate::emit::News {
            event,
            target: None,
        });
        self.harness.pump();
    }

    /// Files let go on the window together.
    pub fn drop_documents(&mut self, paths: &[&str]) {
        self.deliver(crate::emit::News {
            event: Event::Dropped(paths.iter().map(|path| path.to_string()).collect()),
            target: None,
        });
    }

    /// A document opened into this window, as ⌘O and the start screen do.
    pub fn hand_over(&mut self, path: &str) {
        self.deliver(crate::emit::News {
            event: Event::OpenDocument(path.to_string()),
            target: None,
        });
    }

    /// A document opened into this window and, before it has landed,
    /// another handed over: both arrive in one turn of the mailbox.
    pub fn hand_over_while_opening(&mut self, first: &str, second: &str) {
        self.post.send(crate::emit::News {
            event: Event::OpenDocument(first.to_string()),
            target: None,
        });
        self.drop_document(second);
    }

    /// The whole theme set, again — what a saved theme file causes.
    pub fn themes_changed(&mut self, themes: &[crate::theme::Theme]) {
        self.deliver(crate::emit::News {
            event: Event::ThemesChanged(themes.to_vec()),
            target: None,
        });
    }

    /// The window is a different size, exactly as dragging its edge makes it.
    ///
    /// Three things happen and all three are what winit and the shell do:
    /// Blitz's own viewport moves, so the chrome is laid out against the new
    /// window; the number the reader reads when it asks how big the window is
    /// moves with it; and the news goes down the mailbox, which is the half
    /// `Shell::on_resized` supplies in the app. Leave any one of them out and
    /// this tests something other than the fault it exists for.
    pub fn resize(&mut self, width: u32, height: u32) {
        self.width = width;
        self.height = height;
        self.sizing.set((width as f64, height as f64, self.scale));
        self.harness.set_viewport_size(width, height);
        self.deliver(crate::emit::News {
            event: Event::WindowResized(None),
            target: Some(crate::windows::MAIN.into()),
        });
    }

    /// The machine went light or dark, exactly as changing it in System
    /// Settings does.
    ///
    /// Two halves, as [`Reader::resize`] has: the answer the reader gets when
    /// it asks moves, and the news goes down the mailbox — which is
    /// `Shell::on_theme` in the app. Leave the first out and the reader asks
    /// and hears the old answer; leave the second out and it never asks.
    pub fn set_appearance(&mut self, dark: Option<bool>) {
        self.outside.set(dark);
        self.deliver(crate::emit::News {
            event: Event::AppearanceChanged,
            target: Some(crate::windows::MAIN.into()),
        });
    }

    /// The open document was rewritten — what a recompile causes.
    pub fn document_changed(&mut self, path: &str) {
        self.deliver(Self::changed(path));
    }

    /// …twice, with a third draft written after the reload the first began
    /// has read the file and before it lands: the second news arrives while
    /// the reload is in flight, which is the moment it is easiest to drop.
    ///
    /// The reload's landing is held until the draft is on the disk. Without
    /// that, a fast machine finished both reloads before the draft was
    /// written, and nothing was left to read it.
    pub fn document_changed_during_reload(&mut self, path: &str, draft: impl FnOnce()) {
        self.hold_writes();
        self.post.send(Self::changed(path));
        self.post.send(Self::changed(path));
        for _ in 0..3 {
            self.harness.pump();
        }
        while crate::stats::WRITING.load(std::sync::atomic::Ordering::SeqCst) > 0 {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        draft();
        for news in self.post.release() {
            self.post.send(news);
        }
        self.settle();
    }

    /// `act` with every write of the reader's own still under way, and every
    /// document being opened: each lands when it is done, which is what a
    /// reader meets on a slow disk.
    pub fn while_writing(&mut self, act: impl FnOnce(&mut Self)) {
        self.hold_writes();
        act(self);
        for news in self.post.release() {
            self.post.send(news);
        }
        self.settle();
    }

    /// `act` with the reading of a document's highlights held back until it
    /// is done, as on a slow disk, for a document opened during `act`.
    pub fn while_reading_marks(&mut self, act: impl FnOnce(&mut Self)) {
        self.post.hold(|event| matches!(event, Event::MarkupRead));
        act(self);
        for news in self.post.release() {
            self.post.send(news);
        }
        self.settle();
    }

    /// `act` with a document being opened held back until it is done, as a
    /// large book is while it is measured.
    pub fn while_opening(&mut self, act: impl FnOnce(&mut Self)) {
        self.post
            .hold(|event| matches!(event, Event::DocumentOpened));
        act(self);
        for news in self.post.release() {
            self.post.send(news);
        }
        self.settle();
    }

    /// `act` with the answer of every thread (`Viewer::on_thread`) held back
    /// until it is done, while writes and reloads land as they finish: what
    /// a reader meets when a recompile lands during a long comparison.
    pub fn while_answering(&mut self, act: impl FnOnce(&mut Self)) {
        self.answers_only = true;
        self.while_writing(act);
        self.answers_only = false;
    }

    /// Keep the news of every write of the reader's own from here on, as
    /// [`Reader::while_writing`] does, for a test that closes the window
    /// while they are still under way.
    pub fn hold_writes(&mut self) {
        self.post.hold(match self.answers_only {
            true => an_answer,
            false => a_write,
        });
    }

    fn changed(path: &str) -> crate::emit::News {
        crate::emit::News {
            event: Event::DocumentChanged(path.to_string()),
            target: Some(crate::windows::MAIN.into()),
        }
    }

    /// Move the reader's clock on by `seconds`, firing every timer that falls
    /// due on the way, in order, and settling after each. No real time passes.
    pub fn later(&mut self, seconds: f64) {
        let now = crate::emit::stopped_at().unwrap_or_default();
        let until = now + std::time::Duration::from_secs_f64(seconds);
        while let Some((post, news)) = crate::emit::tick_until(until) {
            post.send(news);
            self.settle();
        }
        self.settle();
    }

    /// Move the reader's clock on a twentieth of a second at a time until
    /// `ready` says so, for at most `seconds`. Answers whether it happened.
    pub fn later_until(&mut self, seconds: f64, ready: impl Fn(&mut Reader) -> bool) -> bool {
        let mut left = seconds;
        while !ready(self) {
            if left <= 0.0 {
                return false;
            }
            self.later(0.05);
            left -= 0.05;
        }
        true
    }

    /// Whether `ready` says so once everything under way has landed: every
    /// thread the reader started, and the news it sent. No clock is read.
    pub fn settled(&mut self, ready: impl Fn(&mut Reader) -> bool) -> bool {
        self.settle();
        ready(self)
    }

    /// Turn the loop until `ready` says so — with a real clock, because the
    /// thing being waited for is a real file system. Only the test with the
    /// real watcher behind it needs this; every other test asks
    /// [`Reader::settled`].
    ///
    /// Answers whether it happened, so a test that gives up says what the
    /// reader was stuck on rather than that a timer went off.
    pub fn wait_until(&mut self, seconds: f64, ready: impl Fn(&mut Reader) -> bool) -> bool {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs_f64(seconds);
        loop {
            if ready(self) {
                return true;
            }
            if std::time::Instant::now() > deadline {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
            self.settle();
        }
    }

    /// Every file dialog a page edit opened, in order, with the name each
    /// suggested.
    pub fn dialogs(&self) -> Vec<Dialog> {
        self.dialogs.borrow().clone()
    }

    /// Every sentence the voice was asked to read aloud, in order.
    pub fn spoken(&self) -> Vec<String> {
        self.spoken
            .borrow()
            .iter()
            .map(|(words, _)| words.clone())
            .collect()
    }

    /// Whether the voice is reading: it was last given words, and has not
    /// been told to stop since.
    pub fn voice_reading(&self) -> bool {
        self.voice_on.get()
    }

    /// The voice finishes the sentence it was last asked to read, as the
    /// system's voice says when it has.
    pub fn finish_speaking(&mut self) {
        let last = self.spoken.borrow().len().saturating_sub(1);
        self.voice_answers(last, true);
    }

    /// The voice says it has finished sentence `sentence` (counted from 0
    /// in [`Reader::spoken`]), and whether it read it or failed.
    pub fn voice_answers(&mut self, sentence: usize, read: bool) {
        let Some(&(_, token)) = self.spoken.borrow().get(sentence) else {
            return;
        };
        self.post.send(crate::emit::News {
            event: crate::emit::Event::Spoken(
                token,
                if read { Ok(()) } else { Err(String::new()) },
            ),
            target: None,
        });
        self.settle();
    }

    /// Everything this reader has asked of the window it does not have.
    pub fn asks(&self) -> Vec<crate::app::Ask> {
        self.asks.borrow().clone()
    }

    /// Every address this reader has handed to the system, in order — see
    /// [`crate::app::Away`] — and every program it started, as its command
    /// ([`crate::app::Launch`]). Nothing is ever actually opened.
    pub fn opened(&self) -> Vec<String> {
        self.opened.borrow().clone()
    }

    /// Every document this reader handed to a program that prints, in order.
    /// Nothing was opened; see [`crate::app::Printer`].
    pub fn printed(&self) -> Vec<String> {
        self.printed.borrow().clone()
    }

    /// Everything this reader has copied, in order, whether the app copied
    /// it or a text field did. A picture is "picture 400×300 #ffffff": its
    /// size and the colour in its middle. Nothing reaches the machine's own
    /// clipboard.
    pub fn copied(&self) -> Vec<String> {
        self.copied.lock().unwrap().clone()
    }

    /// Whether the pointer is on the screen: whether the root is not wearing
    /// the `cursor: none` that hides it. See `Viewer::pointer_away`.
    pub fn cursor_shown(&self) -> bool {
        self.harness.query(r#"[data-pointer="away"]"#).is_none()
    }

    /// How big the window is, in CSS pixels. What a test needs to know how
    /// much of a page taller than the window is actually on screen.
    pub fn window(&self) -> (f64, f64) {
        (self.width as f64, self.height as f64)
    }

    /// Open a document with the default options.
    pub fn open(path: &str) -> Self {
        Self::open_with(path, Options::default())
    }

    /// Four hundred pages of plain text: the document the memory numbers are
    /// taken on.
    ///
    /// Written by [`crate::fixture::book_pdf`] on first use rather than kept
    /// in the repository, so that `cargo test` needs cargo and nothing else.
    pub fn book() -> String {
        crate::fixture::book_pdf()
    }

    /// A window with nothing in it — the start screen, as ⌘N gives it and as
    /// closing a document leaves it.
    ///
    /// Over [`crate::render::Nothing`], which is the same document the real
    /// empty window holds: there is no "no document" state to fake, and that
    /// is the whole reason the empty document exists.
    pub fn empty(options: Options) -> Self {
        Self::over(crate::render::nothing(), options)
    }

    /// A window made on a document that will not open without a password,
    /// which is what `Session::window_on` makes when pdfium refuses one:
    /// nothing in the window, and the question over it.
    pub fn locked(path: &str) -> Self {
        Self::empty(Options {
            asking: Some(path.to_string()),
            ..Options::default()
        })
    }

    pub fn open_with(path: &str, options: Options) -> Self {
        let document = render::open(path).unwrap_or_else(|err| panic!("{err}"));
        Self::over(document, options)
    }

    /// The same, over a document already open — which is how a test opens one
    /// document and drives several readers over it.
    pub fn over(document: Arc<dyn PageSource>, options: Options) -> Self {
        // The reader's timers wait for [`Reader::later`], not for the real
        // clock. See `emit::now`.
        crate::emit::stop_clock();
        write_keys(&options.config, &options.keys);
        write_settings(&options.config, &options.settings);
        // Corrected in `Viewer::new` during the first render, before anything
        // is painted. See `main.rs`, which does the same.
        let chosen = Chosen::new(palette::FALLBACK);
        let config = Config {
            dir: options.config.clone(),
            theme: options.theme,
            watch: options.watch,
            window: crate::windows::MAIN.to_string(),
        };
        // The mailbox the reader listens on, made here so that a test can put
        // news in it. With `watch` off this is the only thing that ever does.
        let post = crate::emit::Post::new();
        let vdom = VirtualDom::new_with_props(
            ReaderComponent,
            ReaderProps {
                document: Handle(document.clone()),
                chosen: chosen.clone(),
                config,
                asking: options.asking.clone(),
                refused: None,
            },
        );
        // What the shell provides out of the winit window, provided out of the
        // numbers instead. Nothing else the reader consumes is required: the
        // shell provider is asked for with `try_consume_context`, and without
        // one a page simply does not ask for a frame it is not going to get.
        let sizing = Rc::new(std::cell::Cell::new((
            options.width as f64,
            options.height as f64,
            options.scale as f64,
        )));
        let asked_size = sizing.clone();
        let outside = Rc::new(std::cell::Cell::new(options.appearance));
        let asked_appearance = outside.clone();
        let scale = options.scale as f64;
        // Where a link out of the document would have gone, written down
        // instead of opened. The default is the system browser and is right in
        // the app; a suite that took it would open a browser window on
        // whoever is running `cargo test`.
        let opened: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
        let recorder = opened.clone();
        let posting = post.clone();
        // And what this reader asked its window to do, which in the app is
        // answered against winit and here is a list.
        let asks: Rc<RefCell<Vec<crate::app::Ask>>> = Rc::new(RefCell::new(Vec::new()));
        let asked = asks.clone();
        // …and what it copied, for the same reason and with more at stake: a
        // clipboard is somebody's and taking it is worse than adding a window.
        let copied: Arc<std::sync::Mutex<Vec<String>>> = Arc::default();
        let copying = copied.clone();
        // …and what it handed to a program that prints, for the same reason
        // one step further again: a clipboard takes something away, a picker
        // takes the run, and printing takes somebody's paper.
        let printed: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
        let printing = printed.clone();
        // …and what the picker will answer with, taken from the front of the
        // list one Open at a time.
        let picks: Rc<RefCell<std::collections::VecDeque<String>>> =
            Rc::new(RefCell::new(options.picks.iter().cloned().collect()));
        let picking = picks.clone();
        let answering = post.clone();
        // …and what a page edit's dialogs answer with, and what each asked.
        let chooses: Rc<RefCell<std::collections::VecDeque<Vec<String>>>> =
            Rc::new(RefCell::new(options.chooses.iter().cloned().collect()));
        let dialogs: Rc<RefCell<Vec<Dialog>>> = Rc::default();
        let asking_for = dialogs.clone();
        // …and what the voice was asked to read aloud.
        let spoken: Rc<RefCell<Vec<(String, u64)>>> = Rc::default();
        let speaking = spoken.clone();
        let voice_on: Rc<std::cell::Cell<bool>> = Rc::default();
        let voicing = voice_on.clone();
        let choosing_post = post.clone();
        let desk = options.desk.clone();
        let tabbed = options.tabbed;
        vdom.in_scope(ScopeId::ROOT, move || {
            provide_context(crate::app::Tabs::new(move || tabbed));
            provide_context(posting);
            if let Some(desk) = desk {
                provide_context(desk);
            }
            provide_context(Screen::new(move || asked_size.get()));
            provide_context(crate::app::Appearance::new(move || asked_appearance.get()));
            let launching = recorder.clone();
            provide_context(Away::new(move |url| {
                recorder.borrow_mut().push(url.to_string());
            }));
            provide_context(crate::app::Launch::new(move |command| {
                launching.borrow_mut().push(command.join(" "));
                Ok(())
            }));
            provide_context(crate::app::Frame::new(move |ask| {
                asked.borrow_mut().push(ask);
            }));
            // The page's `cursor: none` is what the tests read; asking AppKit
            // to hide the pointer would hide the pointer of whoever is running
            // the tests.
            provide_context(crate::app::Pointer::new(|_| {}));
            // A picture is written down by its size and its colour in the
            // middle, which is enough to tell one part of a page from another.
            provide_context(crate::app::Clip::new(move |clipped| {
                copying.lock().unwrap().push(match clipped {
                    crate::app::Clipped::Text(text) => text.to_string(),
                    crate::app::Clipped::Picture {
                        width,
                        height,
                        rgba,
                    } => {
                        let middle =
                            4 * (height as usize / 2 * width as usize + width as usize / 2);
                        let (r, g, b) = (rgba[middle], rgba[middle + 1], rgba[middle + 2]);
                        format!("picture {width}×{height} #{r:02x}{g:02x}{b:02x}")
                    }
                });
                true
            }));
            provide_context(crate::app::Printer::new(move |path| {
                printing.borrow_mut().push(path.to_string());
                Ok(())
            }));
            // The picker answers into the mailbox rather than to its caller,
            // because in the app it cannot answer at all — see `app::Pick`.
            // Here that is one line and it keeps the two sides the same
            // shape: a test still hands over a queue of paths, and the reader
            // still finds out the way it finds out from a dropped document.
            provide_context(crate::app::Choose::new(move |choosing, suggested| {
                asking_for.borrow_mut().push((choosing.clone(), suggested));
                let chosen = chooses.borrow_mut().pop_front().unwrap_or_default();
                if !chosen.is_empty() {
                    choosing_post.send(crate::emit::News {
                        event: crate::emit::Event::Chosen(choosing, chosen),
                        target: None,
                    });
                }
            }));
            provide_context(crate::app::Voice::new(move |words, token| {
                voicing.set(words.is_some());
                if let Some(words) = words {
                    speaking.borrow_mut().push((words, token));
                }
                Ok(())
            }));
            provide_context(crate::app::Pick::new(move |opening| {
                let Some(path) = picking.borrow_mut().pop_front() else {
                    return;
                };
                answering.send(crate::emit::News {
                    event: opening.event(path),
                    target: None,
                });
            }));
        });

        // What this window is showing. An entry per window is the process's
        // business, not a store's: `Session::window` writes it in the app, and
        // here there is one reader and it is this line. See `store::opened`.
        let path = document.path().to_string();
        if !path.is_empty() {
            let _ = crate::library::set_open(&options.config, std::slice::from_ref(&path));
        }

        // And the document as text is set in the same one font.
        if !options.system_font {
            let _ = crate::typeset::PINNED.set(pinned_font);
        }
        // `Harness::from_vdom`, taken apart for the one field it does not
        // offer: the fonts.
        let mut doc = DioxusDocument::new(
            vdom,
            DocumentConfig {
                shell_provider: Some(Arc::new(FieldClipboard(copied.clone())) as _),
                viewport: Some(Viewport::new(
                    options.width,
                    options.height,
                    options.scale,
                    ColorScheme::Light,
                )),
                html_parser_provider: Some(Arc::new(blitz_html::HtmlProvider) as _),
                font_ctx: (!options.system_font).then(pinned_font),
                ..Default::default()
            },
        );
        crate::styles::title_font(&mut doc.inner_mut());
        doc.initial_build();
        let mut harness = Harness::wrap(doc);
        harness.pump();

        let mut reader = Reader {
            harness,
            document,
            config: options.config,
            chosen,
            width: options.width,
            height: options.height,
            scale,
            sizing,
            outside,
            opened,
            post,
            asks,
            copied,
            printed,
            dialogs,
            spoken,
            voice_on,
            answers_only: false,
        };
        reader.focus_root();
        // …and then to whatever inside it asks for the keyboard more
        // particularly, which is the shell's own first-frame handback — see
        // `Shell::painted`. A window that comes up with a field already in it
        // is the password window and only that; every other field here is
        // opened by a key or a click, both of which do this afterwards
        // already.
        reader.give_keyboard_back();
        reader.settle();
        reader
    }

    /// Give the reader's root the keyboard.
    ///
    /// The component asks for it on mount, through `MountedData::set_focus`,
    /// and that is a round trip through a spawned task and the shell — which
    /// there is not one of here. So the harness does it directly, which is
    /// also the honest thing: what is being tested is that a key pressed at
    /// the reader does what it should, not that focus arrives by one route
    /// rather than another.
    fn focus_root(&mut self) {
        if let Some(root) = self.harness.query(".root") {
            self.harness.base_mut().set_focus_to(root);
        }
        self.harness.pump();
    }

    /// Write down where the reader is, now, rather than when the scrolling
    /// stops.
    ///
    /// A position is the one thing this reader writes on a thread of its own
    /// and after a pause — see `Scribe` in `store.rs` — so a test that opens
    /// a second reader on the same directory has to say when the first one has
    /// finished. It is the same call quitting makes, which is what makes this
    /// the real path rather than a hook for the tests.
    pub fn flush(&self) {
        crate::store::flush();
    }

    /// Let everything that is going to happen, happen.
    ///
    /// Nothing here waits on a clock: `pump` polls the virtual DOM and
    /// resolves style and layout, and the only reason to do it more than once
    /// is that one round of that can produce work for the next — a resize that
    /// relays out, a relayout that mounts a page. Three is empirically enough
    /// and costs microseconds; the alternative is a sleep, which makes a suite
    /// slow and flaky at once.
    pub fn settle(&mut self) {
        use crate::stats::{READ, READING, WRITING, WRITTEN};
        use std::sync::atomic::Ordering::SeqCst;
        loop {
            // Read before the pumps: a thread that ended before this posted
            // its news first, so the pumps below deliver it.
            let written = WRITTEN.load(SeqCst);
            let read = READ.load(SeqCst);
            for _ in 0..3 {
                self.harness.pump();
                // What the shell does after every event. See `app::place_carets`.
                crate::app::place_carets(&mut self.harness.doc.inner_mut());
                crate::prefs::scroll_to_top(&mut self.harness.doc.inner_mut());
                crate::sidebar::reveal_rows(&mut self.harness.doc.inner_mut());
                crate::prefs::hide_empty(&mut self.harness.doc.inner_mut());
                crate::app::keyboard_if_lost(&mut self.harness.doc.inner_mut());
            }
            // A write of the document — or a rebuild's reopen — is on a thread
            // of its own, started by a pump above, and what it lands as is
            // news the next round delivers. See `Viewer::offload`. **One that
            // ended during the pumps is not done with either**: `WRITING` is
            // back at 0 and its news is still unread, and on a slow runner a
            // reload would leave the old draft on screen.
            if WRITING.load(SeqCst) == 0
                && WRITTEN.load(SeqCst) == written
                && READING.load(SeqCst) == 0
                && READ.load(SeqCst) == read
            {
                return;
            }
            while WRITING.load(SeqCst) > 0 || READING.load(SeqCst) > 0 {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }
    }

    /// Press a key, by the name the DOM gives it: "j", "ArrowDown", "Home",
    /// " ". A single character is a character; anything longer is looked up.
    pub fn press(&mut self, key: &str) {
        self.press_with(key, Modifiers::default());
    }

    pub fn press_with(&mut self, key: &str, modifiers: Modifiers) {
        let key = parse_key(key);
        if self.on_controls(&key, modifiers) {
            return;
        }
        let before = self.harness.doc.inner().get_focussed_node_id();
        let kept = self.apple_binding(&key, modifiers);
        self.harness.press_with(key.clone(), modifiers);
        self.keep_caret(kept);
        self.give_keyboard_back();
        crate::app::caret_on_arrival(&mut self.harness.doc.inner_mut(), before);
        self.settle();
    }

    /// What AppKit sends *instead of* an editing key, on a Mac.
    ///
    /// **Backspace is not a key there.** AppKit reads the editing keys against
    /// the standard key bindings and calls `doCommandBySelector:` with a name,
    /// which winit surfaces through a callback of its own. `blitz-dom` knows
    /// this — its `Key::Backspace` arm is `#[cfg(not(target_os = "macos"))]` —
    /// so on a Mac the keystroke alone deletes nothing.
    ///
    /// A harness has no AppKit and has to send the second half itself, or the
    /// editing story is untested on the one platform where it can break. See
    /// `ApplicationHandlerExtMacOS for Shell` in `shell.rs`, which also drops
    /// the commands the keystroke has already carried out
    /// ([`crate::shell::keystroke_did`]) — the arrows are here to say so.
    ///
    /// **The command comes first**, as winit queues it, and a command that
    /// moved the caret answers where the caret was left, for [`Self::keep_caret`]
    /// to hold it there through the keystroke — see [`crate::shell::caret`].
    #[cfg(target_os = "macos")]
    fn apple_binding(
        &mut self,
        key: &Key,
        modifiers: Modifiers,
    ) -> Option<(blitz_dom::NodeId, usize, usize)> {
        use blitz_traits::events::UiEvent;
        let shift = modifiers.shift();
        let command = match key {
            Key::Backspace if modifiers.alt() => "deleteWordBackward:",
            Key::Backspace => "deleteBackward:",
            Key::Delete if modifiers.alt() => "deleteWordForward:",
            Key::Delete => "deleteForward:",
            Key::ArrowLeft if modifiers.alt() && shift => "moveWordLeftAndModifySelection:",
            Key::ArrowLeft if modifiers.alt() => "moveWordLeft:",
            Key::ArrowRight if modifiers.alt() && shift => "moveWordRightAndModifySelection:",
            Key::ArrowRight if modifiers.alt() => "moveWordRight:",
            Key::ArrowLeft if shift => "moveLeftAndModifySelection:",
            Key::ArrowLeft => "moveLeft:",
            Key::ArrowRight if shift => "moveRightAndModifySelection:",
            Key::ArrowRight => "moveRight:",
            _ => return None,
        };
        if crate::shell::keystroke_did(command) {
            return None;
        }
        self.harness
            .dispatch(UiEvent::AppleStandardKeybinding(command.into()));
        self.harness.pump();
        let arrow = matches!(key, Key::ArrowLeft | Key::ArrowRight);
        (command.starts_with("move") && arrow)
            .then(|| crate::shell::caret(&mut self.harness.doc.inner_mut()))
            .flatten()
    }

    #[cfg(not(target_os = "macos"))]
    fn apple_binding(
        &mut self,
        _key: &Key,
        _modifiers: Modifiers,
    ) -> Option<(blitz_dom::NodeId, usize, usize)> {
        None
    }

    fn keep_caret(&mut self, kept: Option<(blitz_dom::NodeId, usize, usize)>) {
        if let Some(kept) = kept {
            crate::shell::put_caret(&mut self.harness.doc.inner_mut(), kept);
            self.harness.pump();
        }
    }

    /// Press a chord, written the way `keys.toml` writes one: "mod+0",
    /// "shift+g", "alt+left", "g".
    ///
    /// This is the shape a test wants, because it is the shape the binding it
    /// is testing is written in — and it keeps the platform out of the test:
    /// `mod` is ⌘ here and Ctrl on the machine CI runs on, exactly as it is
    /// for the reader.
    /// The key this machine actually binds to an action, pressed.
    ///
    /// A test that writes a chord out is a test *about the keyboard*; a test
    /// about what a key does wants whatever the binding is here, and two of
    /// them differ by platform — ⌘1 and ⌘2 belong to the window tabs on a Mac
    /// and to the zoom modes everywhere else. See `keymap.rs`.
    pub fn press_action(&mut self, action: crate::keymap::Action) {
        let map = crate::keymap::Keymap::shipped(crate::keymap::this_machine());
        let chord = map
            .by_action
            .get(&action)
            .and_then(|chords| chords.first())
            .cloned();
        let chord = chord.unwrap_or_else(|| panic!("{action:?} has no key by default"));
        self.press_chord(&chord);
    }

    pub fn press_chord(&mut self, chord: &str) {
        let (key, code, modifiers) = spell_out(chord);
        self.press_coded(key, code, modifiers);
    }

    /// A keystroke with a *physical key* behind it as well as a character.
    ///
    /// The one case that needs it: Option is not a letter on a Mac, so ⌥⌘G
    /// arrives as ©, and what makes the chord readable is `event.code` still
    /// saying `KeyG`. Upstream's `key_event` sends `Code::Unidentified`, which
    /// is right for typing and cannot express this.
    pub fn press_coded(&mut self, key: Key, code: Code, modifiers: Modifiers) {
        use blitz_test_harness::key_event;
        use blitz_traits::events::{KeyState, UiEvent};

        if self.on_controls(&key, modifiers) {
            return;
        }
        let kept = self.apple_binding(&key, modifiers);
        let mut down = key_event(key.clone(), KeyState::Pressed, modifiers);
        down.code = code;
        let mut up = key_event(key, KeyState::Released, modifiers);
        up.code = code;
        self.harness.dispatch(UiEvent::KeyDown(down));
        self.harness.dispatch(UiEvent::KeyUp(up));
        self.harness.pump();
        self.keep_caret(kept);
        self.give_keyboard_back();
        self.settle();
    }

    /// Type into whatever has the keyboard, one character at a time, the way
    /// somebody typing does — so the reader sees an `input` event per letter
    /// and starts a scan per letter, which is the shape the slicing exists
    /// for and the shape a test should exercise.
    pub fn type_text(&mut self, text: &str) {
        self.harness.type_text(text);
        self.settle();
    }

    /// Compose a word the way an input method does: a run of preedits, then
    /// the text itself.
    ///
    /// `stages` is what the candidate window shows on the way — "に", "にほん",
    /// "にほんご" — and `text` is what is chosen. Every stage is a `Preedit`;
    /// the choice is an **empty preedit and then a `Commit`**, which is winit's
    /// own contract: "right before this event winit will send empty
    /// [`Preedit`]". Leaving the empty one out composes on top of the composing
    /// region and gets にほん日本語, which reads like a Blitz fault and is not
    /// one.
    pub fn compose(&mut self, stages: &[&str], text: &str) {
        for stage in stages {
            self.preedit(stage);
        }
        self.preedit("");
        self.harness.ime(BlitzImeEvent::Commit(text.to_string()));
        self.settle();
    }

    /// The commit on its own, without the empty preedit `compose` sends
    /// first. Here so that a test can show what winit's contract is *for* —
    /// see `tests/ime.rs` — and for nothing else: a reader's input method
    /// always sends the empty one.
    pub fn commit(&mut self, text: &str) {
        self.harness.ime(BlitzImeEvent::Commit(text.to_string()));
        self.settle();
    }

    /// One stage of a composition, shown in the field and committed to
    /// nothing. An empty string clears the composing region.
    ///
    /// A preedit generates no `input` event — `apply_generated_text_input_event`
    /// answers `PreEditChange` with a redraw and nothing else — so the reader
    /// does not search for a half-typed romaji.
    pub fn preedit(&mut self, stage: &str) {
        let cursor = Some((stage.len(), stage.len()));
        self.harness
            .ime(BlitzImeEvent::Preedit(stage.to_string(), cursor));
        self.settle();
    }

    /// Read pages until the scan has finished, or until it plainly is not
    /// going to.
    ///
    /// **The scan is a task and a task is polled by whoever drives the
    /// document**, which in the real app is the event loop being woken and
    /// here is `pump()`. So a test that wants the whole document searched
    /// pumps until the bar stops saying so: it waits for the condition, not
    /// for the clock.
    pub fn scan_out(&mut self) {
        for _ in 0..4000 {
            let said = self.state().find.unwrap_or_default();
            if !said.ends_with('…') && said != "Searching…" {
                return;
            }
            self.harness.pump();
        }
    }

    /// Turn the wheel over the document. Positive reads forwards, which is the
    /// direction the reader thinks in and the opposite of the sign winit uses.
    pub fn wheel(&mut self, by: f64) {
        let (x, y) = (self.width as f32 / 2.0, self.height as f32 / 2.0);
        self.harness.wheel_at(x, y, 0.0, -by);
        self.settle();
    }

    /// Turn the wheel *across* the document, which on a Mac is two fingers
    /// sideways and ⇧-wheel both — AppKit turns the second into the first
    /// before winit sees it. Positive reads rightwards. Nothing moves unless
    /// the reader has zoomed past the width of the window.
    pub fn wheel_across(&mut self, by: f64) {
        let (x, y) = (self.width as f32 / 2.0, self.height as f32 / 2.0);
        self.harness.wheel_at(x, y, -by, 0.0);
        self.settle();
    }

    /// Turn the wheel over something in particular — the thumbnail column,
    /// which scrolls on its own and is not where the middle of the window is.
    pub fn wheel_over(&mut self, selector: &str, by: f64) {
        let (x, y) = self.harness.center_of(selector);
        self.harness.wheel_at(x, y, 0.0, -by);
        self.settle();
    }

    /// One screenful, which is what a reader means by turning the wheel.
    pub fn wheel_screen(&mut self) {
        let screen = self.height as f64 - crate::app::CHROME;
        self.wheel(screen * 0.9);
    }

    /// What the shell does when a button comes up: the keyboard back to the
    /// reader if the click left it nowhere, and a field it arrived in
    /// selected. See `app::select_on_arrival`.
    fn clicked(&mut self, before: Option<blitz_dom::NodeId>) {
        self.give_keyboard_back();
        crate::app::select_on_arrival(&mut self.harness.doc.inner_mut(), before);
        self.settle();
    }

    /// Click the first element matching a CSS selector — ".chip", ".pill".
    pub fn click(&mut self, selector: &str) {
        let before = self.harness.doc.inner().get_focussed_node_id();
        self.harness.click(selector);
        self.clicked(before);
    }

    /// Press on something, carry the pointer **with the button held**, and let
    /// go — which is not what `move_mouse_to` does.
    ///
    /// Blitz decides whether a gesture is a text selection by whether a move
    /// carries a held button. This tests a press that slides two pixels,
    /// which is most presses made with a mouse, and is the gesture that can
    /// stop a button in the toolbar from firing and highlight its label
    /// instead. The shared harness's own `drag` holds the button too, but
    /// takes points rather than a selector.
    pub fn press_and_drag(&mut self, selector: &str, by: f32) {
        use blitz_traits::events::{BlitzPointerId, MouseEventButton, MouseEventButtons, UiEvent};
        let (x, y) = self.harness.center_of(selector);
        let held = |x: f32, y: f32| {
            blitz_test_harness::pointer_event(
                BlitzPointerId::Mouse,
                x,
                y,
                MouseEventButton::Main,
                MouseEventButtons::Primary,
                Default::default(),
            )
        };
        self.harness.mouse_down_at(x, y);
        for step in 1..=4 {
            let at = x + by * step as f32 / 4.0;
            self.harness.dispatch(UiEvent::PointerMove(held(at, y)));
        }
        self.harness.mouse_up_at(x + by, y);
        self.give_keyboard_back();
        self.settle();
    }

    /// One move of a drag: the pointer carried **with the button held**, which
    /// is how the app tells a drag from a release it never heard about — see
    /// [`crate::app::Viewer::let_go`].
    pub fn carry(&mut self, x: f32, y: f32) {
        use blitz_traits::events::{BlitzPointerId, MouseEventButton, MouseEventButtons, UiEvent};
        self.harness
            .dispatch(UiEvent::PointerMove(blitz_test_harness::pointer_event(
                BlitzPointerId::Mouse,
                x,
                y,
                MouseEventButton::Main,
                MouseEventButtons::Primary,
                Default::default(),
            )));
    }

    /// The **middle** button, pressed and let go at a point — which is the
    /// whole of what starts and stops the stationary scroll.
    ///
    /// Spelled out rather than reached for through `click_at`, which the
    /// shared harness sends with the left button in it: which button is down
    /// is exactly what this gesture is about.
    pub fn middle_click_at(&mut self, x: f32, y: f32) {
        use blitz_traits::events::{BlitzPointerId, MouseEventButton, MouseEventButtons, UiEvent};
        let at = |buttons| {
            blitz_test_harness::pointer_event(
                BlitzPointerId::Mouse,
                x,
                y,
                MouseEventButton::Auxiliary,
                buttons,
                Default::default(),
            )
        };
        self.harness
            .dispatch(UiEvent::PointerDown(at(MouseEventButtons::Auxiliary)));
        self.harness
            .dispatch(UiEvent::PointerUp(at(MouseEventButtons::None)));
        self.settle();
    }

    /// Click a point in the window, which is what a test does when the thing
    /// to be clicked is the seventh row of a list rather than a selector.
    pub fn click_at(&mut self, x: f32, y: f32) {
        let before = self.harness.doc.inner().get_focussed_node_id();
        self.harness.click_at(x, y);
        self.clicked(before);
    }

    /// The same with keys held: ⌘-click and ⇧-click.
    pub fn click_at_with(&mut self, x: f32, y: f32, modifiers: Modifiers) {
        use blitz_traits::events::{BlitzPointerId, MouseEventButton, MouseEventButtons, UiEvent};
        let before = self.harness.doc.inner().get_focussed_node_id();
        let at = |buttons| {
            blitz_test_harness::pointer_event(
                BlitzPointerId::Mouse,
                x,
                y,
                MouseEventButton::Main,
                buttons,
                modifiers,
            )
        };
        self.harness
            .dispatch(UiEvent::PointerDown(at(MouseEventButtons::from(
                MouseEventButton::Main,
            ))));
        self.harness
            .dispatch(UiEvent::PointerUp(at(MouseEventButtons::empty())));
        self.clicked(before);
    }

    /// Pick up the panel's edge and carry it `by` pixels — negative narrows,
    /// positive widens. Three real events, the same three a pointer sends,
    /// because `drag_sidebar` reads its distance off the two ends of the
    /// drag and nothing shorter would exercise that.
    pub fn drag_sidebar_edge(&mut self, by: f32) {
        let (x, y) = self.harness.center_of(".sidebar-resize");
        self.harness.mouse_down_at(x, y);
        self.carry(x + by, y);
        self.harness.mouse_up_at(x + by, y);
        // The edge keeps the focus it was given by being pressed, so every
        // key after this one would go to a strip six pixels wide instead of
        // to the reader. The app puts the keyboard back where the pointer
        // leaves it — see [`crate::app::give_keyboard_back`] — and so does
        // [`Reader::press_and_drag`].
        self.give_keyboard_back();
        self.settle();
    }

    /// The pointer, moved to a point and left there — which is a gesture in
    /// its own right where the toolbar is away: reaching for the top edge is
    /// what brings the peek handle down. See `Viewer::reach_for_toolbar`.
    pub fn point_to(&mut self, x: f32, y: f32) {
        self.harness.move_mouse_to(x, y);
        self.settle();
    }

    /// Sweep the pointer from one point in the window to another, which is
    /// what selecting text is.
    ///
    /// All three events a pointer sends, because the selection is read off all
    /// three: the press decides where the content is, the moves extend it, and
    /// the release turns a sweep that covered nothing into no selection. The
    /// intermediate move is not decoration — a bug that only appears on the
    /// second move would never be seen.
    pub fn sweep(&mut self, from: (f32, f32), to: (f32, f32)) {
        self.harness.mouse_down_at(from.0, from.1);
        let middle = ((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0);
        self.carry(middle.0, middle.1);
        self.carry(to.0, to.1);
        self.harness.mouse_up_at(to.0, to.1);
        self.give_keyboard_back();
        self.settle();
    }

    /// Draw on the Sign window's pad: a press, several moves and a release,
    /// as fractions of the pad's own box.
    ///
    /// A gesture of its own rather than a `sweep` over the pad, because the
    /// two differ in the way that matters here — a sweep sends two moves and a
    /// signature is a *path*, so a stroke drawn with two points is a straight
    /// line whatever was meant by it. This sends one move per point, which is
    /// what a hand does.
    pub fn scrawl(&mut self, points: &[(f32, f32)]) {
        let Some(first) = points.first() else { return };
        let (x, y, width, height) = self.box_of(".sign-pad").expect("the pad is on screen");
        let onto = |at: &(f32, f32)| (x + at.0 * width, y + at.1 * height);
        let (from_x, from_y) = onto(first);
        self.harness.mouse_down_at(from_x, from_y);
        for point in points.iter().skip(1) {
            let (to_x, to_y) = onto(point);
            self.carry(to_x, to_y);
        }
        let (last_x, last_y) = onto(points.last().unwrap_or(first));
        self.harness.mouse_up_at(last_x, last_y);
        self.give_keyboard_back();
        self.settle();
    }

    /// A sweep across one line of a page, given as fractions of that page's
    /// box: a test says "a fifth of the way down, from a tenth across to
    /// nine tenths" and does not have to know where the page is on screen.
    ///
    /// The page is found by its `data-page` attribute, which is the one thing
    /// the DOM says about a page that a reader could also check.
    pub fn sweep_page(&mut self, page: usize, from: (f32, f32), to: (f32, f32)) {
        let (from, to) = (self.point_on(page, from), self.point_on(page, to));
        self.sweep(from, to);
    }

    /// A drag with ⌥ (Alt) held, which boxes an area of a page rather than
    /// selecting words, as fractions of that page's box.
    pub fn box_page(&mut self, page: usize, from: (f32, f32), to: (f32, f32)) {
        use blitz_traits::events::{BlitzPointerId, MouseEventButton, MouseEventButtons, UiEvent};
        let (from, to) = (self.point_on(page, from), self.point_on(page, to));
        let at = |(x, y): (f32, f32), buttons| {
            blitz_test_harness::pointer_event(
                BlitzPointerId::Mouse,
                x,
                y,
                MouseEventButton::Main,
                buttons,
                Modifiers::ALT,
            )
        };
        self.harness.dispatch(UiEvent::PointerDown(at(
            from,
            MouseEventButtons::from(MouseEventButton::Main),
        )));
        self.carry((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0);
        self.carry(to.0, to.1);
        self.harness
            .dispatch(UiEvent::PointerUp(at(to, MouseEventButtons::empty())));
        self.give_keyboard_back();
        self.settle();
    }

    /// One click at a point given as fractions of a page's box.
    ///
    /// `click_at` in window coordinates is the general form; this is the one
    /// a test wants when the thing being clicked is *on a page* — a mark, a
    /// note, a link — because where the page is on screen is the layout's
    /// business and not the test's. See [`Reader::point_on`].
    pub fn click_on_page(&mut self, page: usize, at: (f32, f32)) {
        let (x, y) = self.point_on(page, at);
        self.harness.click_at(x, y);
        self.give_keyboard_back();
        self.settle();
    }

    /// The same, with the pointer sliding `by` pixels between press and
    /// release — a clickpad pressed down.
    pub fn click_unsteadily_on_page(&mut self, page: usize, at: (f32, f32), by: f32) {
        let (x, y) = self.point_on(page, at);
        self.harness.mouse_down_at(x, y);
        self.carry(x + by, y);
        self.harness.mouse_up_at(x + by, y);
        self.give_keyboard_back();
        self.settle();
    }

    /// A right-click at a point given as fractions of a page's box. Spelled
    /// out, as [`Reader::middle_click_at`] is: which button is the gesture.
    pub fn right_click_on_page(&mut self, page: usize, at: (f32, f32)) {
        let (x, y) = self.point_on(page, at);
        self.right_click_at(x, y);
    }

    /// The same at a point in the window — between the pages, say.
    pub fn right_click_at(&mut self, x: f32, y: f32) {
        use blitz_traits::events::{BlitzPointerId, MouseEventButton, MouseEventButtons, UiEvent};
        let at = |buttons| {
            blitz_test_harness::pointer_event(
                BlitzPointerId::Mouse,
                x,
                y,
                MouseEventButton::Secondary,
                buttons,
                Default::default(),
            )
        };
        // What the shell does before every press. See `app::note_selection`.
        crate::app::note_selection(&self.harness.doc.inner());
        self.harness
            .dispatch(UiEvent::PointerDown(at(MouseEventButtons::Secondary)));
        self.harness
            .dispatch(UiEvent::PointerUp(at(MouseEventButtons::None)));
        self.settle();
    }

    /// Two clicks in the same place, quickly enough to be one gesture.
    ///
    /// Blitz decides that from the clock and the distance — under half a
    /// second and within two pixels — so this is two ordinary clicks and no
    /// synthesised event. Which is worth having: what is being tested is that
    /// a reader double-clicking a word gets the word, not that a `dblclick`
    /// handler runs when one is posted.
    pub fn double_click_on(&mut self, page: usize, at: (f32, f32)) {
        let (x, y) = self.point_on(page, at);
        self.harness.click_at(x, y);
        self.harness.click_at(x, y);
        self.give_keyboard_back();
        self.settle();
    }

    /// The same, anywhere in the window: on a comment's card, say.
    pub fn double_click_at(&mut self, x: f32, y: f32) {
        self.harness.click_at(x, y);
        self.harness.click_at(x, y);
        self.give_keyboard_back();
        self.settle();
    }

    /// Three clicks in the same place, quickly enough to be one gesture, which
    /// is what selecting a line is.
    pub fn triple_click_on(&mut self, page: usize, at: (f32, f32)) {
        let (x, y) = self.point_on(page, at);
        self.harness.click_at(x, y);
        self.harness.click_at(x, y);
        self.harness.click_at(x, y);
        self.give_keyboard_back();
        self.settle();
    }

    /// A double click made with a mouse rather than a script: each press is
    /// followed by a move of a pixel before the release, because a hand
    /// holding a mouse still is not holding it still.
    pub fn double_click_unsteadily_on(&mut self, page: usize, at: (f32, f32)) {
        let (x, y) = self.point_on(page, at);
        for _ in 0..2 {
            self.harness.mouse_down_at(x, y);
            self.carry(x + 1.0, y);
            self.harness.mouse_up_at(x + 1.0, y);
        }
        self.give_keyboard_back();
        self.settle();
    }

    /// Where a point given as fractions of a page's box is, in the window.
    ///
    /// The page is found by its `data-page` attribute, which is the one thing
    /// the DOM says about a page that a reader could also check — see the
    /// comment on it in `app.rs`, which is there because the mounting window
    /// is invisible from outside without it.
    pub fn point_on(&self, page: usize, at: (f32, f32)) -> (f32, f32) {
        let node = self
            .harness
            .query_all(&format!("[data-page='{page}']"))
            .first()
            .copied()
            .unwrap_or_else(|| panic!("page {page} is not mounted"));
        let rect = self.harness.layout_rect_of(node);
        (rect.x + rect.width * at.0, rect.y + rect.height * at.1)
    }

    /// What the shell does after a click *and after a key*, done here instead.
    ///
    /// A click clears the focus off the reader and onto `<html>`, and from
    /// then on every shortcut goes somewhere no component can hear — see
    /// [`crate::app::KEYBOARD`], which is the whole account of it. The real
    /// window answers this in `shell.rs`; a harness has no window, so it
    /// answers it here, in the same one line and through the same function.
    /// The same trick and the same reason as `focus_root` above.
    /// What the shell does before it hands a key to the document: Enter or
    /// Space presses the button that has the focus, and the arrows move
    /// through an open menu. `true` when the key went no further. See
    /// [`crate::app::keys_on_controls`].
    fn on_controls(&mut self, key: &Key, modifiers: Modifiers) -> bool {
        use crate::app::{ControlKey, OnControls};
        if !modifiers.is_empty() {
            return false;
        }
        let control = match key {
            Key::Enter => ControlKey::Enter,
            Key::Character(c) if c == " " => ControlKey::Space,
            Key::ArrowUp => ControlKey::Up,
            Key::ArrowDown => ControlKey::Down,
            _ => return false,
        };
        let answer = crate::app::keys_on_controls(&mut self.harness.doc.inner_mut(), control);
        match answer {
            OnControls::Pass => return false,
            OnControls::Moved => {}
            OnControls::Press(button, events) => {
                for event in *events {
                    self.harness.dispatch(event);
                }
                self.harness.pump();
                crate::app::after_press(&mut self.harness.doc.inner_mut(), button);
            }
        }
        self.harness.pump();
        self.give_keyboard_back();
        self.settle();
        true
    }

    /// The node that has the keyboard.
    pub fn focused(&self) -> Option<blitz_dom::NodeId> {
        self.harness.doc.inner().get_focussed_node_id()
    }

    fn give_keyboard_back(&mut self) {
        crate::app::give_keyboard_back(&mut self.harness.doc.inner_mut());
        self.harness.pump();
    }

    /// The nth element matching a selector, clicked. The toolbar is four chips
    /// in a row and they are told apart by their order, exactly as somebody
    /// looking at them would.
    pub fn click_nth(&mut self, selector: &str, nth: usize) {
        let nodes = self.harness.query_all(selector);
        let node = nodes
            .get(nth)
            .unwrap_or_else(|| panic!("no {selector} number {nth}"));
        let rect = self.harness.layout_rect_of(*node);
        let (x, y) = rect.center();
        let before = self.harness.doc.inner().get_focussed_node_id();
        self.harness.click_at(x, y);
        self.clicked(before);
    }

    /// What an element says, or nothing when there is no such element.
    ///
    /// `text_content` panics on a selector that matches nothing, which is the
    /// right default for a test asserting on something it expects to be
    /// there — and the wrong one for [`Reader::state`], which reads eight
    /// things off a toolbar that can now be put away. A reader with no
    /// toolbar has no zoom on screen; that is a fact about the state, not a
    /// failure to read it.
    fn text(&self, selector: &str) -> String {
        match self.harness.query(selector) {
            Some(_) => self.harness.text_content(selector),
            None => String::new(),
        }
    }

    /// What the interface says about itself.
    pub fn state(&self) -> State {
        // The page off the field and the count off the span beside it.
        // Reading a number out of an `<input>` is reading its editor rather
        // than its text: an input has no text content at all.
        let label = match self.harness.query(".page-field") {
            // Being typed into, and then what it says is what has been typed.
            Some(_) => self.field(".page-field"),
            None => self.text(".page-now"),
        };
        let page = label.trim().parse().unwrap_or(0);
        let pages = self
            .text(".of")
            // "of 400".
            .trim_start_matches("of")
            .trim()
            .parse()
            .unwrap_or(0);
        let mounted = self.numbered(".page", "data-page");
        let thumbs = self.numbered(".thumb", "data-thumb");
        let sidebar_node = self.harness.query(".sidebar");
        let sidebar = sidebar_node.map(|_| {
            for name in ["pages", "results"] {
                if self
                    .harness
                    .query(&format!(".tab.on[data-tab='{name}']"))
                    .is_some()
                {
                    return name.to_string();
                }
            }
            "contents".to_string()
        });
        let sidebar_width = sidebar_node
            .map(|node| self.harness.layout_rect_of(node).width as f64)
            .unwrap_or(0.0);
        State {
            page,
            label,
            pages,
            // By class rather than by position: the sidebar adds chips of its
            // own, and reading the wrong chip would go unnoticed.
            zoom: self.text(".chip.fit"),
            // Off the attribute rather than the label, because the label
            // is "Theme" — see the chip in `app.rs`. What the reader is
            // wearing is still on the button; it is just not written on it.
            theme: self
                .harness
                .query(".chip.theme")
                .and_then(|_| self.harness.attr(".chip.theme", "data-theme"))
                .unwrap_or_default(),
            notice: self.text(".notice"),
            // Guarded, because `attr` panics on a selector that matches
            // nothing and a window showing the start screen has no `.pages`
            // in it at all. Every other reader here goes through `text`,
            // which has been guarded all along for the same reason one level
            // down: the toolbar is not always on screen either.
            scroll: self
                .harness
                .query(".pages")
                .and_then(|_| self.harness.attr(".pages", "data-scroll"))
                .and_then(|value| value.parse().ok())
                .unwrap_or(0.0),
            mounted,
            sidebar,
            sidebar_width,
            thumbs,
            find: self
                .harness
                .query(".find-bar")
                .map(|_| self.harness.text_content(".find-count")),
            query: self.field(".find-field"),
            hits: self.harness.query_all(".hit").len(),
            results: self.numbered(".result", "data-result"),
            title: self.text(".title"),
            menu: ["document", "open", "theme", "view", "settings"]
                .into_iter()
                .find(|which| self.harness.query(&format!(".menu.{which}")).is_some())
                .map(str::to_string),
            toolbar: self.harness.query(".toolbar").is_some(),
            presenting: self.harness.query(".root.presenting").is_some(),
            empty: self.harness.query(".start").is_some(),
            // Read as one string a row, the way somebody looking at the list
            // would read it: "book.pdf p. 12". Two fields would be two
            // parallel arrays and one assertion apiece; a row is the thing on
            // the screen.
            recents: self
                .text_all(".recent-open")
                .into_iter()
                .map(|row| row.split_whitespace().collect::<Vec<_>>().join(" "))
                .collect(),
            dragging: self
                .harness
                .query(".drop-hint")
                .map(|_| self.text(".drop-hint-word")),
        }
    }

    /// What is in a text field, which is not in the DOM as text: an input
    /// holds an editor, and the editor holds the string. Empty when there is
    /// no such field, which is how "the find bar is not up" reads.
    ///
    /// Public because a field is where several of these tests do their
    /// reading — a colour is six digits in a box, and the box is the only
    /// place that says what was typed.
    pub fn field(&self, selector: &str) -> String {
        self.fields(selector).into_iter().next().unwrap_or_default()
    }

    /// What is in every text field matching `selector`, in document order.
    pub fn fields(&self, selector: &str) -> Vec<String> {
        let doc = self.harness.base();
        (self.harness.query_all(selector).into_iter())
            .filter_map(|node| {
                doc.get_node(node)?
                    .element_data()?
                    .text_input_data()
                    .map(|input| input.editor.raw_text().to_string())
            })
            .collect()
    }

    /// What every node matching `selector` says in one attribute, in document
    /// order — and an empty string for one that does not carry it.
    ///
    /// Public because a test outside this crate cannot walk the DOM itself:
    /// `blitz-dom` is not one of its dependencies and should not become one
    /// for the sake of reading an attribute. `tests/links.rs` picks a link out
    /// of a page by the name it tells a screen reader, which is the only thing
    /// on it that says where it goes.
    pub fn attribute_all(&self, selector: &str, attribute: &str) -> Vec<String> {
        self.harness
            .query_all(selector)
            .into_iter()
            .map(|node| {
                let doc = self.harness.base();
                doc.get_node(node)
                    .and_then(|node| node.attrs())
                    // By name rather than through `local_name!`, which only
                    // knows the atoms the HTML spec has: some of these are
                    // ours.
                    .and_then(|attrs| attrs.iter().find(|attr| &*attr.name.local == attribute))
                    .map(|attr| attr.value.to_string())
                    .unwrap_or_default()
            })
            .collect()
    }

    /// What every node matching `selector` says, in document order.
    ///
    /// [`Reader::attribute_all`]'s twin, and public for the same reason: a
    /// test outside this crate cannot walk the DOM. The Settings window is
    /// what wants it — a switch has no text of its own, so which switch is
    /// which is read off the labels beside them, in order.
    pub fn text_all(&self, selector: &str) -> Vec<String> {
        self.harness
            .query_all(selector)
            .into_iter()
            .map(|node| {
                let doc = self.harness.base();
                doc.get_node(node)
                    .map(|node| node.text_content())
                    .unwrap_or_default()
            })
            .collect()
    }

    /// Where the first node matching `selector` is laid out and how big it is,
    /// in CSS pixels — which is what a gesture over something needs and
    /// `width_of` beside it answers a quarter of.
    pub fn box_of(&self, selector: &str) -> Option<(f32, f32, f32, f32)> {
        self.harness.query(selector).map(|node| {
            let rect = self.harness.layout_rect_of(node);
            (rect.x, rect.y, rect.width, rect.height)
        })
    }

    /// How wide the first node matching `selector` is laid out, in CSS
    /// pixels, or `None` if there is no such node.
    ///
    /// Public for the reason [`Reader::text_all`] is: a test outside this crate
    /// cannot walk the DOM.
    pub fn width_of(&self, selector: &str) -> Option<f64> {
        self.harness
            .query(selector)
            .map(|node| self.harness.layout_rect_of(node).width as f64)
    }

    /// Every node matching `selector`, as the number its `attribute` carries,
    /// in document order. The two mounting windows are read this way — the
    /// document's pages and the sidebar's thumbnails — because neither has
    /// pixels that say which page it is.
    fn numbered(&self, selector: &str, attribute: &str) -> Vec<usize> {
        self.attribute_all(selector, attribute)
            .into_iter()
            .filter_map(|value| value.parse().ok())
            .collect()
    }

    /// The window, rasterised. RGBA8, `width * height * 4` bytes, top row
    /// first — the same buffer a PNG is written from.
    pub fn screenshot(&mut self) -> Shot {
        let width = (self.width as f64 * self.scale) as u32;
        let height = (self.height as f64 * self.scale) as u32;
        let scale = self.scale;
        let mut doc = self.harness.doc.inner_mut();
        let rgba = anyrender::render_to_buffer::<VelloCpuImageRenderer, _>(
            |scene| {
                // The page under the document, which the app paints in CSS and
                // a bare scene has no opinion about. White rather than the
                // theme's paper, so that a page failing to draw at all shows
                // as white on a dark theme rather than blending in.
                scene.fill(
                    Fill::NonZero,
                    Default::default(),
                    Color::WHITE,
                    Default::default(),
                    &Rect::new(0.0, 0.0, width as f64, height as f64),
                );
                blitz_paint::paint_scene(scene, &mut doc, scale, width, height, 0, 0);
            },
            width,
            height,
        );
        Shot {
            width,
            height,
            rgba,
        }
    }

    /// A screenshot, written where somebody can look at it.
    pub fn save_png(&mut self, path: &str) {
        self.screenshot().save(path);
    }
}

/// One rasterised window.
pub struct Shot {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Shot {
    /// The pixel at (x, y), as RGBA.
    pub fn at(&self, x: u32, y: u32) -> [u8; 4] {
        assert!(
            x < self.width && y < self.height,
            "({x}, {y}) is outside a {}x{} window",
            self.width,
            self.height
        );
        let at = ((y * self.width + x) * 4) as usize;
        [
            self.rgba[at],
            self.rgba[at + 1],
            self.rgba[at + 2],
            self.rgba[at + 3],
        ]
    }

    /// How many of the pixels in a rectangle are not the given colour, as a
    /// fraction. This is what "there is something on the page" means when the
    /// question is asked of a rasteriser rather than of a person.
    pub fn unlike(&self, colour: [u8; 3], rect: (u32, u32, u32, u32)) -> f64 {
        let (x0, y0, x1, y1) = rect;
        let mut seen = 0u64;
        let mut different = 0u64;
        for y in y0..y1.min(self.height) {
            for x in x0..x1.min(self.width) {
                let pixel = self.at(x, y);
                seen += 1;
                let far = (0..3)
                    .map(|c| (pixel[c] as i32 - colour[c] as i32).abs())
                    .max()
                    .unwrap_or(0);
                if far > 12 {
                    different += 1;
                }
            }
        }
        if seen == 0 {
            0.0
        } else {
            different as f64 / seen as f64
        }
    }

    /// The mean colour of a rectangle, which is how "this page got darker" is
    /// asked without caring which pixel did it.
    /// The first column of a band that has anything drawn on it, as an x in
    /// device pixels — and `None` for a band that is all one colour.
    ///
    /// "Anything" means: unlike the band's own top-left pixel, which is the
    /// ground it is drawn on. That is the only way to measure an indent here —
    /// the rows are the panel's width whatever their depth, so the indent is
    /// padding and the box does not move.
    pub fn leftmost_ink(&self, rect: (u32, u32, u32, u32)) -> Option<u32> {
        let (x0, y0, x1, y1) = rect;
        let ground = self.at(x0, y0);
        for x in x0..x1.min(self.width) {
            for y in y0..y1.min(self.height) {
                let pixel = self.at(x, y);
                let far = (0..3)
                    .map(|c| (pixel[c] as i32 - ground[c] as i32).abs())
                    .max()
                    .unwrap_or(0);
                if far > 12 {
                    return Some(x);
                }
            }
        }
        None
    }

    pub fn mean(&self, rect: (u32, u32, u32, u32)) -> [f64; 3] {
        let (x0, y0, x1, y1) = rect;
        let mut total = [0f64; 3];
        let mut seen = 0f64;
        for y in y0..y1.min(self.height) {
            for x in x0..x1.min(self.width) {
                let pixel = self.at(x, y);
                for c in 0..3 {
                    total[c] += pixel[c] as f64;
                }
                seen += 1.0;
            }
        }
        if seen == 0.0 {
            return [0.0; 3];
        }
        [total[0] / seen, total[1] / seen, total[2] / seen]
    }

    pub fn save(&self, path: &str) {
        let file = std::fs::File::create(path).unwrap_or_else(|err| panic!("{path}: {err}"));
        let mut encoder = png::Encoder::new(file, self.width, self.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&self.rgba)
            .unwrap();
    }
}

/// A chord as `keys.toml` writes it, taken apart into the event a keyboard
/// would have sent. The inverse of `keymap::parse_chord`, and deliberately in
/// the harness rather than beside it: nothing the reader ships needs to turn a
/// chord back into a keystroke.
fn spell_out(chord: &str) -> (Key, Code, Modifiers) {
    let mut rest = chord;
    let mut modifiers = Modifiers::default();
    while let Some(at) = rest.find('+') {
        // `+` is a key as well as a separator: `mod++` is a chord whose key
        // is the plus sign, and there is nothing before the last one to read
        // as a modifier.
        let (name, after) = rest.split_at(at);
        let flag = match name {
            // **`SUPER`, not `META`, and that is not a detail.**
            // `blitz-shell` answers winit's `meta_key()` with
            // `Modifiers::SUPER`; this said `META`, which is the bit
            // `keyboard_types`' own `meta()` asks for — so every ⌘ chord
            // passed here and none of them worked in the real app. The
            // harness spells a keystroke the way the shell does, or it is
            // not testing the keyboard the reader has.
            "mod" => {
                if crate::keymap::this_machine() {
                    Modifiers::SUPER
                } else {
                    Modifiers::CONTROL
                }
            }
            "ctrl" => Modifiers::CONTROL,
            "alt" => Modifiers::ALT,
            "shift" => Modifiers::SHIFT,
            _ => break,
        };
        modifiers |= flag;
        rest = &after[1..];
    }
    let key = match rest {
        "space" => Key::Character(" ".to_string()),
        "escape" => Key::Escape,
        "enter" => Key::Enter,
        "tab" => Key::Tab,
        "backspace" => Key::Backspace,
        "delete" => Key::Delete,
        "left" => Key::ArrowLeft,
        "right" => Key::ArrowRight,
        "up" => Key::ArrowUp,
        "down" => Key::ArrowDown,
        "pageup" => Key::PageUp,
        "pagedown" => Key::PageDown,
        "home" => Key::Home,
        "end" => Key::End,
        one if one.chars().count() == 1 => {
            // A shifted letter reaches the page as the capital, which is what
            // `chordsOf` reads: `shift+g` is G and not a shifted g.
            if modifiers.shift() && one.chars().all(|c| c.is_ascii_lowercase()) {
                Key::Character(one.to_uppercase())
            } else {
                Key::Character(one.to_string())
            }
        }
        named => named
            .parse()
            .unwrap_or_else(|_| panic!("no key called {named:?}")),
    };
    (key, Code::Unidentified, modifiers)
}

/// The reader's `keys.toml`, written before the reader reads it. Nothing is
/// written when there is nothing to say, so the ordinary test gets the
/// defaults through the same path a fresh install does.
fn write_keys(dir: &std::path::Path, keys: &BTreeMap<String, Vec<String>>) {
    if keys.is_empty() {
        return;
    }
    let mut body = String::new();
    for (action, chords) in keys {
        let quoted: Vec<String> = chords.iter().map(|c| format!("{c:?}")).collect();
        body.push_str(&format!("{action} = [{}]\n", quoted.join(", ")));
    }
    let _ = std::fs::create_dir_all(dir);
    std::fs::write(dir.join(crate::keys::FILE), body).expect("keys.toml");
}

/// The settings a test asked for, written the way the app writes them.
fn write_settings(dir: &std::path::Path, settings: &[(String, serde_json::Value)]) {
    if settings.is_empty() {
        return;
    }
    let _ = std::fs::create_dir_all(dir);
    crate::settings::set_many(dir, settings.to_vec()).expect("settings.toml");
}

/// "ArrowDown" is a named key and "j" is a character. `keyboard_types` parses
/// the named ones and refuses everything else, which is exactly the split.
fn parse_key(key: &str) -> Key {
    if key.chars().count() == 1 {
        return Key::Character(key.to_string());
    }
    key.parse()
        .unwrap_or_else(|_| panic!("no key called {key:?}"))
}

/// The shell, as far as a text field's own ⌘C and ⌘X reach it: what they
/// copy is written down here, where a window would put it on the clipboard.
struct FieldClipboard(Arc<std::sync::Mutex<Vec<String>>>);

impl blitz_traits::shell::ShellProvider for FieldClipboard {
    fn set_clipboard_text(&self, text: String) -> Result<(), blitz_traits::shell::ClipboardError> {
        self.0.lock().unwrap().push(text);
        Ok(())
    }
}
