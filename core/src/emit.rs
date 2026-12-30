//! Where news waits for the window it is about.
//!
//! The watcher is a thread and each window's reader is a Dioxus task, so what
//! is needed between them is not a channel but a way for a thread to say
//! "poll me" to a task it cannot see. [`Post`] is one window's mailbox with a
//! waker in it, [`Exchange`] is every window's by name, and [`News`] is what
//! travels: an event, and either a target or everybody.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

/// What a window is told, and by whom.
///
/// An event, and either a target or everybody. The target is the whole
/// difference between one window and several: a recompiled paper reaches the
/// window reading it, and a saved theme reaches all of them.
#[derive(Clone, Debug, PartialEq)]
pub struct News {
    pub event: Event,
    pub target: Option<String>,
}

/// Everything a window can be told, each with what comes with it.
///
/// One enum rather than a name and a payload, so that a misspelt event or an
/// event sent with the wrong payload is a compile error, and an event nobody
/// answers is a `match` that does not compile. `Reader`'s mailbox answers
/// every one of these.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// Four seconds after the notice line said something, for the timer
    /// armed with this token.
    NoticeTimeout(u64),
    /// The page (one-based) that a thread recognising text has come to.
    Recognising(usize),
    /// A few seconds after a link raised the way back, for the raising with
    /// this number.
    BackTimeout(u64),
    /// The pointer has rested on a link for long enough to show where it
    /// leads, for the rest with this number. See `Viewer::rest_on_link`.
    GlanceDue(u64),
    /// A moment after the pointer left a link or its card, for the time it
    /// left with this number. See `Viewer::leave_link`.
    GlanceLeft(u64),
    /// An editor asked to be shown a line of the source in the document this
    /// window shows. See `synctex::wait` and `Viewer::take_forward`.
    SyncTexForward,
    /// A second after a scroll, for the pill armed with this token.
    PillTimeout(u64),
    /// A few seconds after it, for the bar armed with this token.
    BarTimeout(u64),
    /// The pointer may have rested long enough to hide.
    CursorTimeout,
    /// One step of the stationary scroll with this token.
    StillTick(u64),
    /// One step of a sweep held at the document's edge.
    SweepTick(u64),
    /// One step of pages dragged and held at the organiser's edge.
    SheetTick(u64),
    /// The fingers stopped moving, for the zoom with this token.
    ZoomSettled(u64),
    /// A page has been drawn again since the drawing with this token was
    /// written into the file, or it was written long enough ago that its
    /// strokes go from every page. See `Viewer::ink_drawn`.
    InkDrawn(u64),
    /// A difference was clicked on its page long enough ago that the click is
    /// not the first of two. See `Viewer::show_change`.
    ChangeClicked,
    /// The voice has finished the sentence with this token: read it, or
    /// failed, with why for the notice where the voice can say better than
    /// the window, and nothing where it cannot. See `Viewer::read_aloud`.
    Spoken(u64, Result<(), String>),
    /// A screen reader has asked what is in the window, so the pages are to
    /// say their words. See `Viewer::words_on`.
    ReadOut,
    /// A screen reader is on something on this page, at this place in the
    /// page's box, and wants it in sight.
    ShowOnPage(usize, crate::render::Rect),
    /// The margins a thread measured off the document, and which asking this
    /// answers — see `Viewer::measure_crop`.
    CropMeasured(Option<crate::layout::Crop>, u64),
    /// The themes as they now stand — the whole set, which is cheaper to send
    /// than to ask for.
    ThemesChanged(Vec<crate::theme::Theme>),
    /// The highlight palettes as they now stand, for the same reason.
    PalettesChanged(Vec<crate::palettes::HighlightPalette>),
    ThemeWorn,
    SettingsChanged,
    NamesChanged,
    KeysReloaded,
    UiScaled,
    /// A settings or library write the disk would not take, and why.
    DiskRefused(String),
    /// The document at this path changed on the disk.
    DocumentChanged(String),
    MarkupRead,
    SignedRead,
    /// The line a ⌘-clicked reference leads to. See
    /// `Viewer::follow_reference`.
    ReferenceFound,
    /// The line a reference the pointer rests on leads to. See
    /// `Viewer::hover_reference`.
    ReferenceGlanced,
    /// The source line a ⇧⌘-click asked for. See `Viewer::source_at`.
    SourceFound,
    /// A theme or palette written or deleted on the scribe. See
    /// `Viewer::on_disk`.
    Shelved,
    DocumentWritten,
    /// A document asked for by ⌘O, the recent list, a drop or a password,
    /// opened on its thread. See `Viewer::opened`.
    DocumentOpened,
    AnnotationsRead,
    /// Pages have been read and set for the text view.
    /// See `Viewer::text_read`.
    TextRead,
    /// A document is over the window, and whether it is one this reader would
    /// open.
    DragOver(bool),
    DragLeft,
    DragRefused,
    /// A document handed to this window by the process: a second launch,
    /// "Open with", a double-click, a drop of a document.
    HandedOver(String),
    /// Files let go on this window together, all of which go into the
    /// organiser when it is open or when one of them is a picture.
    Dropped(Vec<String>),
    /// A document chosen in this window's picker, for here, beside it, or in
    /// a tab beside it.
    OpenDocument(String),
    OpenDocumentBeside(String),
    OpenDocumentInTab(String),
    /// A file chosen for a page edit, and what for. See `app::Choose`.
    Chosen(Choosing, Vec<String>),
    /// A theme file chosen under Appearance.
    ImportTheme(String),
    ExportTheme(String),
    /// The window changed size, and whether it is now in full screen when the
    /// shell knows — the green button asks nobody.
    WindowResized(Option<bool>),
    /// How far a pinch moved, as a fraction.
    Pinched(f64),
    PinchEnded,
    AppearanceChanged,
    /// The window came forward, which is when its tabs may have changed,
    /// or, with `false`, lost the keyboard to another window or app.
    Focused(bool),
    /// The window can be seen again, or, with `false`, cannot: it is
    /// minimised, covered, or a tab that is not chosen. Windows says only
    /// when a window is minimised, and Wayland says nothing. See
    /// `Viewer::hide`.
    Seen(bool),
    /// A window that could not be seen for [`HIDDEN_FOR`] gives its pages
    /// back, for the time it was hidden with this number.
    PutAway(u64),
    /// The system asked this window to close (its close button), or, with
    /// `true`, asked the app to end through it (the application menu's
    /// Quit). The window answers with `Ask::Close` or `Ask::QuitAnswered` when it
    /// may go.
    CloseAsked(bool),
}

/// Where news waits until somebody reads it.
///
/// **A mailbox with a waker in it, and the waker is the load-bearing half.**
/// The watcher is a thread and the reader is a Dioxus task, so what is needed
/// between them is not a channel but a way for the thread to say "poll me" to a
/// task it cannot see. The chain is already built: waking the task marks it
/// ready, which wakes the virtual DOM, which puts an event on the winit loop,
/// which polls the document. Nothing anywhere polls a clock.
///
/// In the harness the same wake makes the next `pump()` run it, which is why a
/// test can drive this with no window and no thread.
#[derive(Clone, Default)]
pub struct Post(Arc<Mutex<Mailbox>>);

#[derive(Default)]
struct Mailbox {
    waiting: VecDeque<News>,
    waker: Option<Waker>,
    /// The news the harness keeps back as it arrives, and which news that
    /// is. See [`Post::hold`].
    #[cfg(feature = "harness")]
    kept: Option<(Which, Vec<News>)>,
}

/// Which news the harness keeps back. See [`Post::hold`].
#[cfg(feature = "harness")]
type Which = fn(&Event) -> bool;

impl Post {
    pub fn new() -> Post {
        Post::default()
    }

    /// Whether anybody but the caller still holds this mailbox — a window
    /// that closed has let go of its own.
    pub fn read_by_anyone(&self) -> bool {
        Arc::strong_count(&self.0) > 1
    }

    /// Leave news, and wake whoever is waiting for it.
    pub fn send(&self, news: News) {
        let waker = {
            let mut held = self.0.lock().unwrap_or_else(|e| e.into_inner());
            #[cfg(feature = "harness")]
            if let Some((which, kept)) = &mut held.kept {
                if which(&news.event) {
                    kept.push(news);
                    return;
                }
            }
            held.waiting.push_back(news);
            held.waker.take()
        };
        // Outside the lock: a waker may run the task inline, and a task that
        // reads the mailbox while the lock is held is a deadlock.
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    /// The next piece of news, whenever it comes.
    pub fn next(&self) -> Next {
        Next(self.clone())
    }

    /// Whatever is waiting, without waiting. What a test reads when it would
    /// rather assert on the news than on what the reader did with it.
    /// Keep back, from now until [`Post::release`], the news `which`
    /// picks out, both what is waiting and what arrives. The harness does
    /// this to land a write or an answer late, as a slow disk would. News
    /// is kept back as it arrives because a thread can end at any moment,
    /// even while the window is reading its mail.
    #[cfg(feature = "harness")]
    pub fn hold(&self, which: Which) {
        let mut held = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let (kept, waiting): (VecDeque<News>, VecDeque<News>) =
            held.waiting.drain(..).partition(|news| which(&news.event));
        held.waiting = waiting;
        held.kept = Some((which, kept.into()));
    }

    /// Stop keeping news back, and give back what was kept, in the order it
    /// came.
    #[cfg(feature = "harness")]
    pub fn release(&self) -> Vec<News> {
        let mut held = self.0.lock().unwrap_or_else(|e| e.into_inner());
        held.kept.take().map(|(_, kept)| kept).unwrap_or_default()
    }

    pub fn take(&self) -> Option<News> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .waiting
            .pop_front()
    }
}

pub struct Next(Post);

impl std::future::Future for Next {
    type Output = News;

    fn poll(self: std::pin::Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<News> {
        let mut held = self.0 .0.lock().unwrap_or_else(|e| e.into_inner());
        match held.waiting.pop_front() {
            Some(news) => Poll::Ready(news),
            None => {
                // Replaced rather than kept: a task can be polled by a
                // different waker than the one it registered last time, and
                // waking the stale one wakes nothing.
                held.waker = Some(cx.waker().clone());
                Poll::Pending
            }
        }
    }
}

/// Every window's mailbox, by the name the window is known to `watch.rs` by.
///
/// One process watches one themes directory and any number of documents, so
/// there is one watcher and it has to reach a particular window: `watch.rs`
/// reports a rewritten document to the window reading it and the themes to
/// everybody. That is what makes this a switchboard rather than a mailbox.
///
/// A window joins when it is made and leaves when it is destroyed. Leaving
/// matters: news for a window that has gone would otherwise pile up in a
/// mailbox nobody is reading, and the window's `Post` holds a `Waker` into a
/// virtual DOM that no longer exists.
#[derive(Clone, Default)]
pub struct Exchange(Arc<Mutex<BTreeMap<String, Post>>>);

impl Exchange {
    pub fn new() -> Exchange {
        Exchange::default()
    }

    /// A window, and the mailbox it reads.
    pub fn join(&self, label: &str, post: Post) {
        let mut held = self.0.lock().unwrap_or_else(|e| e.into_inner());
        held.insert(label.to_string(), post);
    }

    pub fn leave(&self, label: &str) {
        let mut held = self.0.lock().unwrap_or_else(|e| e.into_inner());
        held.remove(label);
    }

    /// Deliver: to the window named, or to every window when none is.
    pub fn post(&self, news: News) {
        let boxes: Vec<Post> = {
            let held = self.0.lock().unwrap_or_else(|e| e.into_inner());
            match news.target.as_deref() {
                Some(target) => held.get(target).cloned().into_iter().collect(),
                None => held.values().cloned().collect(),
            }
        };
        // Outside the lock, for the reason `Post::send` is: a waker can run a
        // task inline, and that task may be joining or leaving.
        for post in boxes {
            post.send(news.clone());
        }
    }
}

/* ----------------------------------------------------------------- later */

/// The clock the harness keeps on a test's thread: time moves only when the
/// test moves it, and what [`after`] arms waits for that. A test then says
/// "a second later" instead of sleeping for one.
struct Stopped {
    started: std::time::Instant,
    now: std::time::Duration,
    due: Vec<(std::time::Duration, Post, News)>,
}

thread_local! {
    static STOPPED: std::cell::RefCell<Option<Stopped>> = const { std::cell::RefCell::new(None) };
}

/// How long a window that cannot be seen keeps its pages. Each page is
/// tens of megabytes of the graphics card's memory, and drawing them again
/// takes a moment when the window is shown, so a window looked away from
/// for a moment keeps them.
pub const HIDDEN_FOR: std::time::Duration = std::time::Duration::from_secs(60);

/// The time now, as the reader's timers count it: the harness's clock on a
/// thread that has stopped one, and the real one everywhere else.
pub fn now() -> std::time::Instant {
    STOPPED
        .with(|clock| {
            clock
                .borrow()
                .as_ref()
                .map(|clock| clock.started + clock.now)
        })
        .unwrap_or_else(std::time::Instant::now)
}

/// Stop the clock on this thread. See [`Stopped`].
pub fn stop_clock() {
    STOPPED.with(|clock| {
        clock.borrow_mut().get_or_insert_with(|| Stopped {
            started: std::time::Instant::now(),
            now: std::time::Duration::ZERO,
            due: Vec::new(),
        });
    });
}

/// Move the stopped clock on to the next thing due, if it is due by `until`
/// (counted from when the clock stopped), and hand it over. With nothing due
/// by then, the clock moves to `until` and nothing comes back.
pub fn tick_until(until: std::time::Duration) -> Option<(Post, News)> {
    STOPPED.with(|clock| {
        let mut clock = clock.borrow_mut();
        let clock = clock.as_mut()?;
        let next = (0..clock.due.len())
            .filter(|&at| clock.due[at].0 <= until)
            .min_by_key(|&at| clock.due[at].0);
        let Some(next) = next else {
            clock.now = clock.now.max(until);
            return None;
        };
        let (at, post, news) = clock.due.remove(next);
        clock.now = clock.now.max(at);
        Some((post, news))
    })
}

/// How far the stopped clock has moved since it stopped.
pub fn stopped_at() -> Option<std::time::Duration> {
    STOPPED.with(|clock| clock.borrow().as_ref().map(|clock| clock.now))
}

/// An event, sent to `post` after a delay, on **one** thread for the whole
/// process.
///
/// **Not a thread apiece.** The page pill's timer is armed by every change in
/// the scroll offset, which is one per frame of a gesture, so a minute of
/// reading would be a few thousand threads that exist only to sleep. On macOS
/// the process runs out and `spawn` returns `EAGAIN`, which `std` reports by
/// panicking.
///
/// One thread, a heap of deadlines and a condvar. It is started on first use
/// and never stopped, like the library's scribe: asleep except when something
/// is due. Arming the same thing again is cheap, which is what lets the pill
/// keep its "restarted by every scroll" shape — the stale ones still fire, and
/// both `unflash_pill` and the notice already ignore an answer that is no
/// longer about anything.
pub fn after(delay: std::time::Duration, post: Post, event: Event) {
    let news = News {
        event,
        target: None,
    };
    use std::sync::Condvar;
    let stopped = STOPPED.with(|clock| {
        let mut clock = clock.borrow_mut();
        let clock = clock.as_mut()?;
        clock
            .due
            .push((clock.now + delay, post.clone(), news.clone()));
        Some(())
    });
    if stopped.is_some() {
        return;
    }
    use std::time::Instant;

    struct Clock {
        due: Mutex<Vec<(Instant, Post, News)>>,
        ring: Condvar,
    }

    static CLOCK: std::sync::OnceLock<Arc<Clock>> = std::sync::OnceLock::new();
    let clock = CLOCK.get_or_init(|| {
        let clock = Arc::new(Clock {
            due: Mutex::new(Vec::new()),
            ring: Condvar::new(),
        });
        let ticking = clock.clone();
        let started = std::thread::Builder::new()
            .name("moonowl-clock".into())
            .spawn(move || loop {
                let mut due = ticking.due.lock().unwrap_or_else(|e| e.into_inner());
                // Nothing waiting: sleep until something is left here.
                while due.is_empty() {
                    due = ticking.ring.wait(due).unwrap_or_else(|e| e.into_inner());
                }
                let soonest = due
                    .iter()
                    .map(|(at, _, _)| *at)
                    .min()
                    .unwrap_or_else(Instant::now);
                let now = Instant::now();
                if soonest > now {
                    let (waited, _) = ticking
                        .ring
                        .wait_timeout(due, soonest - now)
                        .unwrap_or_else(|e| e.into_inner());
                    due = waited;
                }
                let now = Instant::now();
                let mut ready = Vec::new();
                due.retain(|(at, post, news)| {
                    if *at <= now {
                        ready.push((post.clone(), news.clone()));
                        false
                    } else {
                        true
                    }
                });
                // Outside the lock: sending wakes a task, and a task that
                // arms another timer would deadlock against it.
                drop(due);
                for (post, news) in ready {
                    post.send(news);
                }
            });
        // A machine that will not give this app one thread is a machine it
        // cannot run on, and there is nothing useful to do about it here —
        // but it is still not worth dying for, so the timer simply never
        // fires and the notice stays up.
        if started.is_err() {
            eprintln!("no thread to keep time on; notices will not clear themselves");
        }
        clock
    });

    let mut due = clock.due.lock().unwrap_or_else(|e| e.into_inner());
    due.push((std::time::Instant::now() + delay, post, news));
    drop(due);
    clock.ring.notify_one();
}

/// A password carried through a save dialog. It is never printed, so a
/// failed test or a log does not show it.
#[derive(Clone, PartialEq)]
pub struct Password(pub String);

impl std::fmt::Debug for Password {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Password(..)")
    }
}

/// What a file is chosen for, carried through the dialog so the answer knows
/// what to do with it.
#[derive(Clone, Debug, PartialEq)]
pub enum Choosing {
    /// Where the highlights and their comments are written. The extension
    /// chosen decides the format. See `Viewer::export_highlights` in the app.
    ExportHighlights,
    /// Where this page (one-based) is saved as a picture.
    SavePicture(usize),
    /// Where picture `at` on this page (one-based) is saved, from the file
    /// as it was when the dialog was opened. See
    /// `PageSource::pictures_of`.
    SaveFigure(usize, usize, Option<crate::render::Stamp>),
    /// Where the text of every page is saved.
    SaveText,
    /// Where a copy with the annotations drawn into the pages is saved.
    SaveFlattened,
    /// Where a copy without highlights, notes and comments is saved.
    SaveClean,
    /// Where a copy of an encrypted document without its password is saved.
    SaveUnlocked,
    /// Where a copy with its large pictures scaled down is saved.
    SaveSmaller,
    /// Where a copy that opens only with this password is saved. The
    /// password goes with the dialog, so a dialog the reader cancels takes
    /// it away with it.
    SaveProtected(Password),
    /// Where a copy with the text of its scanned pages recognised is saved.
    SaveRecognised,
    /// Where the file the document carries in this place, with this name,
    /// is saved.
    SaveAttachment(crate::objects::Carried, String),
    /// Which files the organiser takes pages from.
    AddFiles,
    /// Where the organiser's pages are saved as one new file.
    SaveArranged,
    /// Which folder the organiser's files go into, when there are several.
    SaveParts,
    /// Where the comparison is saved as a report. See
    /// `Viewer::save_report` in the app.
    SaveReport,
    /// A file for A (0) or B (1) in the comparison window. See
    /// `Viewer::choose_report_side` in the app.
    ReportFile(usize),
    /// A picture to put on this page (one-based), with its top left at this
    /// point in the page's own points, in the document with this stamp.
    /// See `Viewer::add_picture_at`.
    PlacePicture(usize, (f64, f64), Option<crate::render::Stamp>),
    /// A picture of a signature, to be placed as a drawn one is, in the
    /// document with this stamp. See `Viewer::sign_with_picture`.
    SignaturePicture(Option<crate::render::Stamp>),
    /// Where a copy with these areas blacked out is saved: a page
    /// (one-based) and a box on it in the page's own points, and the stamp
    /// of the file they were drawn on. See `crate::redact`.
    SaveRedacted(
        Vec<(usize, crate::render::Rect)>,
        Option<crate::render::Stamp>,
    ),
}

impl Choosing {
    /// Whether the dialog asks for several files rather than one.
    pub fn several(&self) -> bool {
        matches!(self, Choosing::AddFiles)
    }

    /// What the dialog asks, where it says more than which file.
    pub fn title(&self) -> Option<&'static str> {
        match self {
            Choosing::ReportFile(0) => Some("Choose the document to compare as A"),
            Choosing::ReportFile(_) => Some("Choose the document to compare as B"),
            _ => None,
        }
    }

    /// Whether the dialog asks for a folder rather than a file.
    pub fn folder(&self) -> bool {
        matches!(self, Choosing::SaveParts)
    }

    /// The kinds of file the dialog offers, each a name and its extensions.
    pub fn filters(&self) -> &'static [(&'static str, &'static [&'static str])] {
        match self {
            Choosing::ExportHighlights => &[
                ("Markdown", &["md"]),
                ("Plain text", &["txt"]),
                ("JSON", &["json"]),
            ],
            Choosing::SavePicture(_) | Choosing::SaveFigure(..) => &[("PNG picture", &["png"])],
            Choosing::SaveText => &[("Plain text", &["txt"])],
            Choosing::SaveAttachment(..) => &[],
            Choosing::AddFiles => &[("PDF or picture", &["pdf", "jpg", "jpeg", "png"])],
            Choosing::PlacePicture(..) | Choosing::SignaturePicture(_) => {
                &[("Picture", &["jpg", "jpeg", "png"])]
            }
            _ => &[("PDF", &["pdf"])],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn news(event: Event, target: Option<&str>) -> News {
        News {
            event,
            target: target.map(str::to_string),
        }
    }

    /// What `emit_to` is for: a recompiled paper reaches the window reading
    /// it.
    #[test]
    fn news_for_one_window_reaches_that_window_alone() {
        let exchange = Exchange::new();
        let (main, other) = (Post::new(), Post::new());
        exchange.join("main", main.clone());
        exchange.join("reader-1", other.clone());

        exchange.post(news(
            Event::DocumentChanged("a.pdf".into()),
            Some("reader-1"),
        ));
        assert_eq!(main.take(), None);
        assert_eq!(
            other.take(),
            Some(news(
                Event::DocumentChanged("a.pdf".into()),
                Some("reader-1")
            ))
        );
    }

    /// And `emit` with no target is a theme somebody saved, which every window
    /// is wearing.
    #[test]
    fn news_for_nobody_in_particular_reaches_everybody() {
        let exchange = Exchange::new();
        let (main, other) = (Post::new(), Post::new());
        exchange.join("main", main.clone());
        exchange.join("reader-1", other.clone());

        exchange.post(news(Event::ThemesChanged(Vec::new()), None));
        assert!(main.take().is_some());
        assert!(other.take().is_some());
    }

    /// A window that has gone hears nothing. Its mailbox holds a `Waker` into
    /// a virtual DOM that no longer exists, and news nobody reads is a queue
    /// that only grows.
    #[test]
    fn a_window_that_left_hears_nothing() {
        let exchange = Exchange::new();
        let post = Post::new();
        exchange.join("reader-1", post.clone());
        exchange.leave("reader-1");
        exchange.post(news(Event::ThemesChanged(Vec::new()), None));
        assert_eq!(post.take(), None);
    }

    /// Nothing is delivered twice to a window that reported in twice, which is
    /// what a window remade under the same name would be.
    #[test]
    fn a_name_belongs_to_one_mailbox() {
        let exchange = Exchange::new();
        let (first, second) = (Post::new(), Post::new());
        exchange.join("main", first.clone());
        exchange.join("main", second.clone());
        exchange.post(news(Event::ThemesChanged(Vec::new()), None));
        assert_eq!(first.take(), None);
        assert!(second.take().is_some());
    }
}
