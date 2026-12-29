//! pdfium behind `PageSource`.
//!
//! Two properties of the library shape this module: it has one global
//! initialiser and no thread safety, so there is one instance for the
//! process and a lock around it; and a page
//! costs nothing once dropped, so there is no page cache to keep here — what
//! is cached is the texture, one layer up, where the memory actually is.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use pdfium_render::prelude::*;

use crate::layout::{Crop, Size, View};
use crate::render::{
    Bitmap, Heading, Link, PageSource, PageText, Pin, Pixels, Rect, Rendered, Target,
};

/// The lock every call into pdfium is taken behind.
///
/// **`pdfium-render`'s `thread_safe` feature does not make pdfium thread
/// safe.** It is two `unsafe impl`s and a bound on the bindings accessor;
/// nothing in the crate serialises a call. pdfium has process-wide state and no
/// locking, and two threads inside it abort the process — `SIGABRT`, no panic,
/// no message, no stack.
///
/// Invisible with one document on one thread, and certain under `cargo
/// test`, which runs its tests in parallel. The lock is the **library's**,
/// not the document's: a per-document lock does not help.
static LIBRARY: Mutex<()> = Mutex::new(());

/// How many threads are waiting for [`LIBRARY`] through [`library`].
static WAITING: AtomicUsize = AtomicUsize::new(0);

pub fn library() -> Held {
    WAITING.fetch_add(1, Ordering::SeqCst);
    let held = LIBRARY.lock().unwrap_or_else(|e| e.into_inner());
    WAITING.fetch_sub(1, Ordering::SeqCst);
    Held(Some(held))
}

/// [`LIBRARY`], held. Letting go of it wakes [`library_when_free`].
pub struct Held(Option<std::sync::MutexGuard<'static, ()>>);

impl Drop for Held {
    fn drop(&mut self) {
        self.0.take();
        // Under `FREEING`, so a thread between looking and waiting cannot
        // miss it.
        let _freeing = FREEING.lock().unwrap_or_else(|e| e.into_inner());
        FREED.notify_all();
    }
}

static FREEING: Mutex<()> = Mutex::new(());
static FREED: std::sync::Condvar = std::sync::Condvar::new();

/// [`library`] if nobody holds it, or nothing: for the thread that draws
/// the window, which must not wait behind a page being drawn or a save.
fn try_library() -> Option<Held> {
    match LIBRARY.try_lock() {
        Ok(held) => Some(Held(Some(held))),
        Err(std::sync::TryLockError::Poisoned(held)) => Some(Held(Some(held.into_inner()))),
        Err(std::sync::TryLockError::WouldBlock) => None,
    }
}

/// [`library`] for work nobody is looking at yet: taken only while nobody
/// else is waiting for it. Work done a page at a time on a thread, such as
/// writing a copy, takes it this way for each page.
///
/// **The lock is not fair.** A thread loading page after page lets it go and
/// takes it straight back before the thread woken for it runs, so a page
/// being drawn would wait behind every page a contents page links to.
pub(crate) fn library_when_free() -> Held {
    let mut freeing = FREEING.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        if WAITING.load(Ordering::SeqCst) == 0 {
            match LIBRARY.try_lock() {
                Ok(held) => return Held(Some(held)),
                Err(std::sync::TryLockError::Poisoned(held)) => {
                    return Held(Some(held.into_inner()))
                }
                Err(std::sync::TryLockError::WouldBlock) => {}
            }
        }
        freeing = FREED.wait(freeing).unwrap_or_else(|e| e.into_inner());
    }
}

/// The one pdfium instance, created on first use and kept for the life of the
/// process. Leaked deliberately: every document and page borrows from it.
pub fn pdfium() -> Result<&'static Pdfium, String> {
    static INSTANCE: Mutex<Option<&'static Pdfium>> = Mutex::new(None);
    let mut held = INSTANCE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(instance) = *held {
        return Ok(instance);
    }
    let bindings =
        Pdfium::bind_to_library(Pdfium::pdfium_platform_library_name_at_path(&library_dir()))
            .map_err(|e| format!("pdfium could not be loaded: {e}"))?;
    let instance: &'static Pdfium = Box::leak(Box::new(Pdfium::new(bindings)));
    *held = Some(instance);
    Ok(instance)
}

/// Where `libpdfium` is: wherever the bundle this binary was installed from
/// put it, then `MOONOWL_PDFIUM` (which `.cargo/config.toml` points at the
/// checkout's `pdfium/lib`, where `scripts/pdfium.sh` puts it). Nothing is
/// fetched at runtime.
///
/// **The bundle comes first** so an installed app never asks the environment:
/// with `disable-library-validation` on, a variable that is read first would
/// load any library a process of the same user names, with the app's access
/// to Documents and Downloads. The checkout's own path is a debug build's
/// alone; baked into a release, it is a directory on the build machine that
/// somebody else's could have.
///
/// Three places rather than one because the four bundle formats disagree: a
/// `.app` keeps a signed dylib in `Contents/Frameworks`, an `.msi` keeps the
/// DLL beside the `.exe`, and a `.deb` splits them — `/usr/bin/Moonowl` and
/// `/usr/lib/Moonowl/`. They are stat'd in order rather than picked by `cfg`,
/// because the ones that are not there cost nothing.
fn library_dir() -> String {
    let name = Pdfium::pdfium_platform_library_name();
    // The executable itself, not a link to it, which on macOS is what
    // `current_exe` names when the program was started through one: the
    // library is beside the program, not beside the link. Where the path
    // cannot be resolved, the path as `current_exe` gives it is used, so
    // that the library is still looked for beside the program before the
    // environment is asked.
    let exe = std::env::current_exe()
        .map(|exe| exe.canonicalize().unwrap_or(exe))
        .ok();
    let exe = exe.and_then(|exe| exe.parent().map(Path::to_path_buf));
    if let Some(dir) = &exe {
        let beside = [
            dir.join("../Frameworks"),
            dir.join("../lib/Moonowl"),
            dir.clone(),
        ];
        if let Some(found) = beside.iter().find(|dir| dir.join(&name).exists()) {
            return found.to_string_lossy().into_owned();
        }
    }
    if let Ok(dir) = std::env::var("MOONOWL_PDFIUM") {
        return dir;
    }
    if cfg!(debug_assertions) {
        return format!("{}/../pdfium/lib", env!("CARGO_MANIFEST_DIR"));
    }
    exe.map(|dir| dir.to_string_lossy().into_owned())
        .unwrap_or_default()
}

pub struct Document {
    inner: Mutex<Open>,
    /// Whether `inner` holds no document, kept beside it so that asking does
    /// not wait on a render holding the lock: a widget asks while it paints.
    let_go: AtomicBool,
    path: String,
    sizes: Vec<Size>,
    /// Each page's space: what a link's destination is measured in, and the
    /// one thing about a page a link on another page needs. See
    /// [`crate::markup::Space`].
    ///
    /// **Learned, not read at open**, because only a loaded page can say it
    /// and loading a page parses all of it, so loading every page at open
    /// would be nearly the whole of opening. A
    /// page's space is kept whenever something loads that page — the markup
    /// walk after open loads every one, a page at a time behind the lock, and
    /// a page's links and text are read as it comes into view — and
    /// [`Document::space`] loads the ones still wanted before then.
    spaces: Vec<OnceLock<crate::markup::Space>>,
    /// The document's own table of contents, read once when it is opened.
    ///
    /// Read at open rather than on demand, unlike everything else here,
    /// because it is the one question
    /// whose answer decides what the sidebar *is* — a column of chapters or a
    /// sentence saying there are none. What it costs is a walk of the
    /// bookmark tree behind the same lock every other call takes; what it
    /// saves is the sidebar having to be an async component to ask.
    ///
    /// **How far down its page each heading is waits for the page's space**,
    /// which `spots` holds the other half of: see
    /// [`PageSource::place`].
    outline: Vec<Heading>,
    /// The names of the files embedded in the document, read at open with
    /// the outline. See [`PageSource::attachments`].
    attachments: Vec<String>,
    /// Where on its page each heading of `outline` points, in the page's own
    /// space, or `None` for the top.
    spots: Vec<Option<Pin>>,
    /// What the document calls its own pages, read once beside their sizes,
    /// and empty when it calls them 1 to n. See [`PageSource::labels`].
    labels: Vec<String>,
    /// What the document calls *itself*, as written, or empty. Read at open
    /// like the outline and for the same reason: it decides what the toolbar
    /// and the window say, and a name that arrives late is a name that was
    /// wrong. See [`PageSource::title`].
    title: String,
    /// What the document says about itself, read at open with everything else
    /// that costs a page load. See [`PageSource::details`].
    details: Vec<(String, String)>,
    /// When the document says it was created and last changed. See
    /// [`PageSource::dates`].
    dates: crate::render::Dates,
    /// Whether the file is encrypted, password or no password. See
    /// [`PageSource::encrypted`], which is the one thing that asks.
    encrypted: bool,
    /// The password itself, for opening the same file again after a reload.
    password: Option<String>,
    /// Whether the document carries a signature with bytes in it. Read at
    /// open, with everything else that costs a file load; see
    /// [`PageSource::sealed`].
    sealed: bool,
    /// What the signature that certifies the document allows, if one does.
    /// See [`PageSource::certified`].
    certified: Option<u8>,
    /// The first page whose `/Type` is wrong, if one is. See
    /// [`PageSource::mistyped`].
    mistyped: Option<usize>,
    /// Taken before the file is read, so a draft that lands during the read
    /// makes it disagree rather than agree. See [`PageSource::stamp`].
    stamp: Option<crate::render::Stamp>,
    opened_in: f64,
}

struct Open {
    /// `None` between [`Document::release`] and the reopen that follows it.
    ///
    /// **The file is held open for as long as the document is**, which is the
    /// whole of why this is an `Option`. pdfium reads a page's objects when
    /// the page is asked for, not when the file is loaded, so
    /// `FPDF_LoadDocument` keeps the file open for the life of the document.
    /// It costs nothing until something wants to *write*
    /// that file, and then it costs everything: see [`Document::release`].
    document: Option<PdfDocument<'static>>,
    /// The buffer a lent page is drawn into — the margin probes, mostly.
    /// A page for the screen is drawn into a buffer of its own; see
    /// [`PageSource::render_owned`].
    ///
    /// pdfium will make its own if asked, and `as_raw_bytes()` then copies it
    /// into a `Vec` — two 24MB allocations a page, freed immediately and *not*
    /// handed back by macOS's allocator. `PdfBitmap::from_bytes` renders into a
    /// buffer we own, so a document scrolled end to end allocates once.
    ///
    /// Behind the same lock as the document, because every render is already
    /// serialised through it: "one buffer" and "one page at a time" are the
    /// same statement.
    scratch: Vec<u8>,
}

// pdfium is not thread safe and everything here is behind the lock; the
// `PdfDocument` borrows from the leaked instance, which lives forever.
unsafe impl Send for Open {}

/// **Closing a document is a call into pdfium like any other, and is taken
/// behind the lock like any other.**
///
/// Nothing here calls `FPDF_CloseDocument`: `PdfDocument`'s own `Drop` does,
/// whenever the last `Arc<dyn PageSource>` goes, on whatever thread that
/// happens to be. What it corrupts is not this document — pdfium keeps a
/// **process-wide** map of stock fonts keyed by `CPDF_Document*`, and
/// `~CPDF_Document` erases its own entry from it. Erase a node from a red-black
/// tree while another thread inserts one and any thread that later walks it
/// dies, even one that is only *opening* a document.
///
/// So the close is brought inside the lock, and the `Open` that drops
/// afterwards has nothing left to close. The rule to watch: a `Document` must
/// never be dropped by a thread already holding [`library()`], because `Mutex`
/// is not reentrant.
///
/// The general form is worth carrying to anything wrapping a C library behind a
/// lock: **a `Drop` is a call site, and it is the one call site that does not
/// appear at the place it happens.**
impl Drop for Document {
    fn drop(&mut self) {
        let _library = library();
        let mut held = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        held.document = None;
    }
}

impl Document {
    /// A page's space, kept: whatever loaded the page has it for nothing.
    fn learn(&self, index: usize, space: crate::markup::Space) {
        if let Some(slot) = self.spaces.get(index) {
            let _ = slot.set(space);
        }
    }

    /// The outline, each heading placed on its page if the page's space is
    /// known. See [`PageSource::place`].
    fn headings(&self) -> Vec<Heading> {
        self.outline
            .iter()
            .zip(&self.spots)
            .map(|(heading, spot)| Heading {
                offset: heading
                    .page
                    .zip(*spot)
                    .and_then(|(page, spot)| self.place(page, spot))
                    .unwrap_or(0.0),
                spot: *spot,
                ..heading.clone()
            })
            .collect()
    }

    /// The highlights on `pages` (zero-based), and the files attached to
    /// them, each page loaded behind pdfium's lock, a page at a time and
    /// only while nobody is waiting for it. See [`PageSource::walk`].
    fn marks_on(
        &self,
        pages: impl Iterator<Item = usize>,
    ) -> (Vec<crate::markup::Mark>, Vec<crate::render::Attached>) {
        let (mut marks, mut files) = (Vec::new(), Vec::new());
        for number in pages {
            let _library = library_when_free();
            let held = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            // Let go of mid-walk: the document is being put down, and what
            // it carried is nobody's to read any more.
            let Some(document) = held.document.as_ref() else {
                return (Vec::new(), Vec::new());
            };
            let Ok(page) = document.pages().get(number as PdfPageIndex) else {
                continue;
            };
            let space = crate::markup::Space::of(&page);
            self.learn(number, space);
            for (index, annotation) in annotations_of(&page) {
                if annotation.annotation_type() == PdfPageAnnotationType::FileAttachment {
                    let name = with_attached(&page, index, |bindings, file| {
                        Some(attached_name(bindings, file))
                    });
                    files.extend(name.map(|name| crate::render::Attached {
                        page: number + 1,
                        index,
                        name,
                    }));
                    continue;
                }
                let Some(style) = crate::markup::style_of(&annotation) else {
                    continue;
                };
                // An area has no runs, so its box is what it marks.
                let runs: Vec<_> = match style {
                    crate::markup::Style::Area => annotation.bounds().ok().into_iter().collect(),
                    crate::markup::Style::Ink => Vec::new(),
                    _ => (annotation.attachment_points().iter())
                        .map(|quad| quad.to_rect())
                        .collect(),
                };
                let mut quads: Vec<Rect> = runs
                    .iter()
                    .map(|rect| space.down(rect))
                    .filter(|quad| quad.width > 0.0 && quad.height > 0.0)
                    .collect();
                // A drawing is where its strokes go, in small boxes.
                let nib = crate::markup::Nib::of(&annotation);
                if let Some(nib) = nib {
                    quads = crate::markup::ink_runs(&page, index, nib, &space);
                }
                if quads.is_empty() {
                    continue;
                }
                let colour = crate::markup::colour_of(&page, index)
                    .map_or_else(|| "#ffd60a".to_string(), crate::palette::hex);
                marks.push(crate::markup::Mark {
                    page: number + 1,
                    index,
                    quads,
                    color: colour,
                    note: annotation.contents().unwrap_or_default().trim().to_string(),
                    // The modification date where the creation date is
                    // missing or cannot be read.
                    made: [annotation.creation_date(), annotation.modification_date()]
                        .into_iter()
                        .flatten()
                        .find_map(|raw| crate::markup::shown_date(&raw)),
                    style,
                    nib,
                });
            }
        }
        (marks, files)
    }

    /// [`PageSource::pictures_of`], with pdfium's lock already held.
    fn pictures_held(&self, index: usize) -> Vec<(Rect, f64)> {
        let held = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(page) = (held.document.as_ref()).and_then(|d| d.pages().get(index as i32).ok())
        else {
            return Vec::new();
        };
        let space = crate::markup::Space::of(&page);
        let objects = page.objects();
        let objects = (0..objects.len()).filter_map(|at| objects.get(at).ok());
        let mut found = Vec::new();
        for object in objects {
            pictures_of(&object, None, 0, &mut |_, rect, _| found.push(rect));
        }
        (found.into_iter())
            .map(|rect| {
                let area = (rect.width().value * rect.height().value) as f64;
                (space.down(&rect), area)
            })
            .filter(|(_, area)| *area > 0.0)
            .collect()
    }

    /// [`PageSource::render_owned`], with pdfium's lock already held.
    fn owned_held(
        &self,
        index: usize,
        width: u32,
        height: u32,
        view: View,
    ) -> Result<Rendered, String> {
        let held = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let mut bgra = Pixels::zeroed(bytes_for(width, height, BGRA));
        let drew_in = draw(
            &held,
            index,
            (width, height),
            view,
            BGRA,
            Shown::Everything,
            &mut bgra,
        )?;
        Ok(Rendered {
            width,
            height,
            bgra,
            drew_in,
        })
    }

    /// A page's text, with pdfium's lock already held, or `None` when the
    /// document has been let go of.
    fn text_held(&self, index: usize) -> Option<PageText> {
        let held = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let document = held.document.as_ref()?;
        let Ok(page) = document.pages().get(index as i32) else {
            return Some(PageText::default());
        };
        self.learn(index, crate::markup::Space::of(&page));
        Some(read_text(&page))
    }

    /// A document with no password, which is nearly all of them.
    pub fn open(path: &str) -> Result<Self, String> {
        Self::open_with(path, None).map_err(|refused| refused.to_string())
    }

    /// A document, with the password if it needs one.
    ///
    /// **The error type is the whole reason this is not one function with an
    /// `Option` on it.** Everything else that can go wrong here is a sentence
    /// to show the reader and nothing more; a locked document is a *question*,
    /// and the caller has to be able to tell the two apart without reading
    /// English out of a string. See [`crate::render::Refusal`].
    pub fn open_with(path: &str, password: Option<&str>) -> Result<Self, crate::render::Refusal> {
        Self::load(path, password, false)
    }

    /// [`Document::open_with`], with the file read into memory first, so
    /// that no handle on it stays open. On Windows an open handle stops the
    /// file from being replaced, so a thread that reads the document beside
    /// the window would hold up a highlight being written into it.
    pub fn open_in_memory(
        path: &str,
        password: Option<&str>,
    ) -> Result<Self, crate::render::Refusal> {
        Self::load(path, password, true)
    }

    fn load(
        path: &str,
        password: Option<&str>,
        in_memory: bool,
    ) -> Result<Self, crate::render::Refusal> {
        let began = Instant::now();
        // Asked before pdfium is, because pdfium answers it badly: a missing
        // file comes back as `IoError(Os { code: 2, kind: NotFound, … })`,
        // which is a Rust type name and a struct in front of the one fact
        // worth saying. It is also much the commonest way to fail here.
        let name = std::path::Path::new(path)
            .file_name()
            .map_or(path.into(), |name| name.to_string_lossy());
        if !std::path::Path::new(path).is_file() {
            return Err(crate::render::Refusal::Said(format!(
                "There is no file called {name} there any more."
            )));
        }
        let stamp = crate::render::stamp_of(path);
        // Read before the lock, which a slow disk would otherwise hold.
        let bytes = in_memory.then(|| std::fs::read(path));
        let _library = library();
        let pdfium = pdfium().map_err(crate::render::Refusal::Said)?;
        // **The one error worth telling apart from the rest**, and pdfium is
        // the reason it can be: `FPDF_ERR_PASSWORD` is a different answer from
        // `FPDF_ERR_FORMAT`, so a locked document and a corrupt one do not
        // arrive here looking the same. Which of the two questions it is —
        // "this needs a password" or "that password was not right" — is the
        // caller's to know, because the caller is the one who did or did not
        // supply one.
        let loaded = match bytes {
            Some(bytes) => bytes
                .map_err(PdfiumError::IoError)
                .and_then(|bytes| pdfium.load_pdf_from_byte_vec(bytes, password)),
            None => pdfium.load_pdf_from_file(path, password),
        };
        let document = loaded.map_err(|e| {
            if matches!(
                e,
                PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError)
            ) {
                crate::render::Refusal::Locked
            } else {
                // pdfium's own wording is a Rust type name; this is a reader.
                use PdfiumInternalError::*;
                crate::render::Refusal::Said(match e {
                    PdfiumError::PdfiumLibraryInternalError(FormatError) => {
                        format!("{name} is not a PDF, or it is damaged.")
                    }
                    PdfiumError::PdfiumLibraryInternalError(FileError)
                    | PdfiumError::IoError(_) => format!("{name} could not be read."),
                    PdfiumError::PdfiumLibraryInternalError(SecurityError) => {
                        format!("{name} is protected in a way this reader cannot open.")
                    }
                    _ => {
                        eprintln!("moonowl: {name}: {e:?}");
                        format!("{name} could not be opened.")
                    }
                })
            }
        })?;
        // **By index, without loading a page**: loading one parses all of
        // it, and a pass that loaded every page would be nearly the whole of
        // opening. The size is the loaded page's own,
        // turned by `/Rotate` and cut by the crop box.
        let pages = document.pages().len() as usize;
        // A side of nothing — a crop box outside the media box does it — is
        // a scale of infinity and a scroll position of NaN, after which the
        // window neither mounts nor scrolls. Such a page is laid out as a
        // letter-sized blank instead.
        let side = |value: f32, instead: f64| {
            let value = value as f64;
            if value.is_finite() && value > 0.0 {
                value
            } else {
                instead
            }
        };
        let measured: Vec<Option<PdfRect>> = (0..pages)
            .map(|index| document.pages().page_size(index as PdfPageIndex).ok())
            .collect();
        // Only a page that cannot be measured can be one whose `/Type` is
        // wrong, so the others are not asked.
        let mistyped =
            (0..pages).find(|&index| measured[index].is_none() && mistyped_at(&document, index));
        let sizes: Vec<Size> = (measured.iter())
            .map(|size| Size {
                width: side(size.map_or(0.0, |size| size.width().value), 612.0),
                height: side(size.map_or(0.0, |size| size.height().value), 792.0),
            })
            .collect();
        let (outline, spots) = read_outline(&document);
        // Only the names are read here, because pdfium can tell a file's
        // size only by decoding the whole file.
        let attachments = (document.attachments().iter())
            .map(|file| file.name())
            .collect();
        // `/Info /Title`, trimmed. Whether it is worth showing is not asked
        // here: that needs the file name to weigh it against, and the one
        // place that has both is `store::worth_calling`.
        let title = document
            .metadata()
            .get(PdfDocumentMetadataTagType::Title)
            .map(|tag| tag.value().trim().to_string())
            .unwrap_or_default();
        let (details, dates) = read_details(&document, sizes.first(), path, password);
        // **A signature field is not a signature.** `FPDF_GetSignatureCount`
        // counts every `/FT /Sig` field in the `/AcroForm`, signed or not, and
        // a great many documents ship with a blank one — the line at the foot
        // of a contract nobody has signed. Warning that ink would break a
        // signature that does not exist is a warning a reader learns to
        // ignore. `/Contents` is what tells the two apart, and `bytes()` is
        // that entry.
        let sealed = document
            .signatures()
            .iter()
            .any(|signature| !signature.bytes().is_empty());
        let certified = (document.signatures().iter())
            .filter(|signature| !signature.bytes().is_empty())
            .find_map(|signature| {
                use pdfium_render::prelude::PdfSignatureModificationDetectionPermission as Mdp;
                match signature.modification_detection_permission().ok()? {
                    Mdp::Mdp1 => Some(1),
                    Mdp::Mdp2 => Some(2),
                    Mdp::Mdp3 => Some(3),
                }
            });
        // **Asked of pdfium rather than inferred from the password**: a great
        // many documents are encrypted under an owner password alone — no
        // printing, no copying — and open with none, and rewriting one of
        // those is rewriting an encrypted file. Anything but a plain
        // "unprotected" counts, an AES-256 revision pdfium-render has no name
        // for included.
        let encrypted = !matches!(
            document.permissions().security_handler_revision(),
            Ok(PdfSecurityHandlerRevision::Unprotected)
        );
        let labels = own_labels(pdfium, &document);
        let labels = if labels.is_empty() {
            printed_numbering(&document, sizes.len())
        } else {
            labels
        };
        Ok(Document {
            path: path.to_string(),
            labels,
            sizes,
            spaces: (0..pages).map(|_| OnceLock::new()).collect(),
            outline,
            attachments,
            spots,
            title,
            details,
            dates,
            encrypted,
            password: password.map(str::to_string),
            sealed,
            certified,
            mistyped,
            stamp,
            opened_in: began.elapsed().as_secs_f64() * 1000.0,
            inner: Mutex::new(Open {
                document: Some(document),
                scratch: Vec::new(),
            }),
            let_go: AtomicBool::new(false),
        })
    }
}

impl PageSource for Document {
    fn pages(&self) -> usize {
        self.sizes.len()
    }

    fn size_of(&self, index: usize) -> Size {
        self.sizes[index]
    }

    fn path(&self) -> &str {
        &self.path
    }

    fn outline(&self) -> Vec<Heading> {
        self.headings()
    }

    fn attachments(&self) -> &[String] {
        &self.attachments
    }

    fn attachment(&self, index: usize) -> Result<Vec<u8>, String> {
        let _library = library();
        let held = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let document = held.document.as_ref().ok_or("The document was put down.")?;
        (document.attachments().get(index as _))
            .and_then(|file| file.save_to_bytes())
            .map_err(|e| format!("The file could not be read: {e}"))
    }

    fn place(&self, page: usize, spot: Pin) -> Option<f64> {
        let space = self.spaces.get(page.checked_sub(1)?)?.get()?;
        // pdfium counts from the bottom of the page's box, before `/Rotate`,
        // as it does everywhere else here; `Space` is the one conversion.
        // Clamped at 0.95: a destination at the very bottom of a page
        // scrolls that page out of the window, and the reader lands looking
        // at the next one.
        Some(space.fraction_down(spot.left, spot.top).clamp(0.0, 0.95))
    }

    fn spaces(&self) -> Vec<Option<crate::markup::Space>> {
        self.spaces.iter().map(|slot| slot.get().copied()).collect()
    }

    fn learn_spaces(&self, spaces: &[Option<crate::markup::Space>]) {
        // The same file, or nothing: a page count that differs is a
        // different document, whose spaces say nothing about this one.
        if spaces.len() != self.spaces.len() {
            return;
        }
        for (index, space) in spaces.iter().enumerate() {
            if let Some(space) = space {
                self.learn(index, *space);
            }
        }
    }

    fn labels(&self) -> Vec<String> {
        self.labels.clone()
    }

    fn title(&self) -> String {
        self.title.clone()
    }

    fn details(&self) -> Vec<(String, String)> {
        self.details.clone()
    }

    fn dates(&self) -> crate::render::Dates {
        self.dates
    }

    /// The links on one page. Three things about pdfium's answer:
    ///
    /// *A link's area comes from the annotation, not the action.*
    /// `FPDFLink_GetAnnotRect` is the `/Rect` of the `/Link`, counting from the
    /// bottom — the same flip [`PageSource::text_of`] does.
    ///
    /// *A destination arrives two ways and a document uses either*: a `/Dest`
    /// on the annotation, or one under `/A` in a `/GoTo` action. The bookmark
    /// walk below has the same shape for the same reason.
    ///
    /// *And a link with neither is dropped* rather than kept as a dead
    /// rectangle: a `/Launch`, a `/JavaScript`, a `/Dest` resolving to no page
    /// is a hit area over printed words that does nothing, which reads as the
    /// app being broken.
    ///
    /// *A link into the document is not placed here*: that needs the space
    /// of the page it points at, which only a loaded page can say, and a
    /// contents page links to hundreds. Each carries its spot and is placed
    /// when followed: see [`PageSource::place`].
    fn links_of(&self, index: usize) -> Vec<Link> {
        let _library = library();
        let held = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(document) = held.document.as_ref() else {
            return Vec::new();
        };
        let Ok(page) = document.pages().get(index as i32) else {
            return Vec::new();
        };
        let space = crate::markup::Space::of(&page);
        self.learn(index, space);
        let mut links = Vec::new();
        for link in page.links().iter() {
            let Ok(rect) = link.rect() else { continue };
            let area = space.down(&rect);
            // A link with no area is not a link anybody can click, whatever
            // it points at.
            if area.width <= 0.0 || area.height <= 0.0 {
                continue;
            }
            let action = link.action();
            let away = action
                .as_ref()
                .and_then(|action| action.as_uri_action())
                .and_then(|uri| uri.uri().ok())
                .filter(|uri| !uri.is_empty());
            let target = match away {
                Some(uri) => Target::Away(uri),
                None => {
                    let place = link.destination().or_else(|| {
                        action
                            .as_ref()?
                            .as_local_destination_action()?
                            .destination()
                            .ok()
                    });
                    let Some(place) = place else { continue };
                    let Ok(page) = place.page_index() else {
                        continue;
                    };
                    // Measured in the space of the page it points *at*,
                    // which is what `/XYZ top` is measured in, and placed
                    // when followed: see [`PageSource::place`].
                    Target::Place {
                        page: page as usize + 1,
                        spot: spot_of(&place),
                    }
                }
            };
            links.push(Link {
                rect: area,
                tint: area,
                target,
            });
        }
        // **A link is tinted over its words, top to bottom, and nothing above
        // or below them.** Word draws a `/Rect` from the ascender to the
        // baseline, so a tint inside it would leave every p, g and j its
        // printed blue below the line. LaTeX draws one as tall as the line
        // and a point more, which reaches the descenders of the line above,
        // and the tint would colour them. So a link that has characters
        // centred inside it is tinted exactly as tall as their glyphs, and half a
        // point more for the edges the type is smoothed into; its width is
        // the file's. A link over no text, such as a figure, is tinted whole.
        // So is one taller than its words by more than a line, such as a
        // figure with a caption, or a button.
        // It is clicked anywhere in the file's rectangle and on its words,
        // since the ink of a dash alone is too low to hit.
        // The glyphs are measured by their ink, since the boxes pdfium gives
        // the selection are as tall as the font says it is, and Latin
        // Modern says 1.4 em, taller than the lines it is set in.
        // How tall the font says it is comes with each, as the line's height.
        let glyphs: Vec<(Rect, f64)> = match page.text() {
            Ok(text) if !links.is_empty() => text
                .chars()
                .iter()
                .filter_map(|character| {
                    let glyph = space.down(&character.tight_bounds().ok()?);
                    let line = space.down(&character.loose_bounds().ok()?).height;
                    Some((glyph, line))
                })
                .filter(|(glyph, _)| glyph.width > 0.0 && glyph.height > 0.0)
                .collect(),
            _ => Vec::new(),
        };
        for link in &mut links {
            let r = link.rect;
            let mut span: Option<(f64, f64)> = None;
            let mut tallest = 0.0_f64;
            for (glyph, line) in &glyphs {
                let x = glyph.left + glyph.width / 2.0;
                let y = glyph.top + glyph.height / 2.0;
                if x >= r.left && x <= r.left + r.width && y >= r.top && y <= r.top + r.height {
                    let (top, bottom) = (glyph.top - 0.5, glyph.top + glyph.height + 0.5);
                    span = Some(span.map_or((top, bottom), |(t, b)| (t.min(top), b.max(bottom))));
                    tallest = tallest.max(*line);
                }
            }
            if let Some((top, bottom)) = span {
                link.rect.top = top.min(r.top);
                link.rect.height = bottom.max(r.top + r.height) - link.rect.top;
                link.tint = link.rect;
                if r.height - (bottom - top) <= tallest {
                    link.tint.top = top;
                    link.tint.height = bottom - top;
                }
            }
        }
        links
    }

    /// The notes on one page: any annotation with words in it, and every
    /// sticky note and text box, even one with no words, since a clean copy
    /// takes those out too.
    ///
    /// **By whether there is anything to read rather than by subtype**: a
    /// sticky note and a comment on a highlighted sentence are the same thing
    /// to a reader.
    /// Links are the exception — their text is where they go, and that is
    /// already on the link — and so is a Popup, which is the box another
    /// annotation's words are shown *in* rather than an annotation with words
    /// of its own.
    fn notes_of(&self, index: usize) -> Vec<crate::render::Note> {
        let _library = library();
        let held = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(document) = held.document.as_ref() else {
            return Vec::new();
        };
        let Ok(page) = document.pages().get(index as i32) else {
            return Vec::new();
        };
        let (width, height) = (page.width().value as f64, page.height().value as f64);
        let space = crate::markup::Space::of(&page);
        self.learn(index, space);
        let mut notes = Vec::new();
        for (at, annotation) in annotations_of(&page) {
            // A mark's comment, and every note.
            if !crate::markup::is_note(&annotation)
                && crate::markup::style_of(&annotation).is_none()
            {
                continue;
            }
            let text = annotation.contents().unwrap_or_default().trim().to_string();
            if text.is_empty() && !crate::markup::is_note(&annotation) {
                continue;
            }
            let rect = match space.drawn(&annotation) {
                _ if crate::markup::is_note(&annotation) => {
                    crate::markup::note_place(&space, &annotation)
                }
                Some(rect) if rect.width > 0.0 && rect.height > 0.0 => rect,
                _ => continue,
            };
            notes.push(crate::render::Note {
                // A sticky note is always drawn as an icon, whatever the
                // size of the page. Anything else is a marker when it is
                // small in both directions. A bigger one is a comment over
                // words somebody may want to select, and so is a highlight
                // on one short word.
                icon: matches!(annotation, PdfPageAnnotation::Text(_))
                    || (crate::markup::style_of(&annotation).is_none()
                        && rect.width < width * 0.06
                        && rect.height < height * 0.06),
                rect,
                by: annotation.creator().unwrap_or_default().trim().to_string(),
                when: annotation
                    .modification_date()
                    .or_else(|| annotation.creation_date())
                    .map(|date| crate::markup::when(&date))
                    .unwrap_or_default(),
                dates: [annotation.creation_date(), annotation.modification_date()]
                    .map(|raw| crate::markup::shown_date(&raw?)),
                colour: crate::markup::style_of(&annotation)
                    .and_then(|_| crate::markup::colour_of(&page, at)),
                marked: crate::markup::style_of(&annotation).is_some(),
                text,
                index: at,
                pinned: matches!(annotation, PdfPageAnnotation::Text(_)),
                boxed: matches!(annotation, PdfPageAnnotation::FreeText(_)),
            });
        }
        notes
    }

    fn added_to(&self, index: usize) -> Vec<crate::render::Rect> {
        use pdfium_render::prelude::PdfPageAnnotationType as Kind;
        let _library = library_when_free();
        let held = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(document) = held.document.as_ref() else {
            return Vec::new();
        };
        let Ok(page) = document.pages().get(index as i32) else {
            return Vec::new();
        };
        let space = crate::markup::Space::of(&page);
        annotations_of(&page)
            .filter(|(_, annotation)| match annotation.annotation_type() {
                Kind::Widget | Kind::FreeText | Kind::Stamp => true,
                // A signature, and not a drawing.
                Kind::Ink => crate::markup::style_of(annotation).is_none(),
                _ => false,
            })
            .filter_map(|(_, annotation)| space.drawn(&annotation))
            .collect()
    }

    fn fields_of(&self, index: usize) -> Vec<crate::render::Field> {
        use crate::render::{Choice, Field, FieldKind};
        use pdfium_render::prelude::{PdfFormField, PdfFormFieldCommon, PdfPageAnnotationCommon};
        let _library = library();
        let held = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        // Most documents have no form, and are not asked for a page.
        let Some(document) = held.document.as_ref().filter(|d| d.form().is_some()) else {
            return Vec::new();
        };
        let Ok(page) = document.pages().get(index as i32) else {
            return Vec::new();
        };
        let space = crate::markup::Space::of(&page);
        let mut fields = Vec::new();
        for (at, annotation) in annotations_of(&page) {
            // A widget that is not shown takes no clicks.
            if annotation.is_hidden() || annotation.is_printable_but_not_viewable() {
                continue;
            }
            let Some(field) = annotation.as_form_field() else {
                continue;
            };
            let choices: Vec<Choice> = match field {
                PdfFormField::ComboBox(combo) => Some(combo.options()),
                PdfFormField::ListBox(list) => Some(list.options()),
                _ => None,
            }
            .into_iter()
            .flat_map(|options| options.iter())
            .map(|option| Choice {
                label: option.label().cloned().unwrap_or_default(),
                on: option.is_set(),
            })
            .collect();
            let picked: Vec<usize> = (0..choices.len()).filter(|&at| choices[at].on).collect();
            let (kind, value) = match field {
                PdfFormField::Text(text) if !text.is_read_only() && !text.is_password() => (
                    FieldKind::Text {
                        multiline: text.is_multiline(),
                    },
                    text.value().unwrap_or_default(),
                ),
                // A button shows which of its appearances is worn, and any
                // but "Off" is on. pdfium-render calls a radio button with
                // "Off" worn chosen when its group's value is "Off" too, and
                // a check box off whose "on" appearance is not named "Yes".
                PdfFormField::Checkbox(check) if !check.is_read_only() => {
                    let on = (check.appearance_stream()).map_or_else(
                        || check.is_checked().unwrap_or(false),
                        |worn| worn.trim_start_matches('/') != "Off",
                    );
                    (FieldKind::Check(on), String::new())
                }
                PdfFormField::RadioButton(radio) if !radio.is_read_only() => {
                    let on = (radio.appearance_stream()).map_or_else(
                        || radio.is_checked().unwrap_or(false),
                        |worn| worn.trim_start_matches('/') != "Off",
                    );
                    (FieldKind::Radio(on), String::new())
                }
                PdfFormField::ComboBox(combo) if !combo.is_read_only() => {
                    let typed = combo.has_editable_text_box();
                    // With nothing to choose, it is a field to type in.
                    let kind = match (choices.is_empty(), typed) {
                        (true, false) => continue,
                        (true, true) => FieldKind::Text { multiline: false },
                        (false, typed) => FieldKind::List {
                            several: false,
                            typed,
                        },
                    };
                    (kind, crate::render::chosen(&choices, &picked))
                }
                PdfFormField::ListBox(list) if !list.is_read_only() && !choices.is_empty() => (
                    FieldKind::List {
                        several: list.is_multiselect(),
                        typed: false,
                    },
                    crate::render::chosen(&choices, &picked),
                ),
                _ => continue,
            };
            let Ok(bounds) = annotation.bounds() else {
                continue;
            };
            let rect = space.down(&bounds);
            if rect.width <= 0.0 || rect.height <= 0.0 {
                continue;
            }
            let bounds = [
                bounds.left().value,
                bounds.bottom().value,
                bounds.right().value,
                bounds.top().value,
            ];
            let field = field_named(field.name().as_deref());
            fields.push(Field {
                rect,
                spot: crate::render::Spot {
                    index: at,
                    bounds,
                    field,
                },
                kind,
                value,
                choices,
            });
        }
        fields
    }

    /// Every highlight in the document, in reading order. Three things pdfium
    /// decides here:
    ///
    /// *A highlight is any of the four text markups*, `/Highlight`,
    /// `/Underline`, `/StrikeOut` and `/Squiggly`, or a square this reader
    /// drew, which it can all make again and take out.
    ///
    /// *The colour is `/C`, or, where there is none, the colour the
    /// appearance stream paints with.* See [`crate::markup::colour_of`].
    ///
    /// *And a highlight with no `/QuadPoints` is dropped*: a row that scrolls
    /// to a page and points at nothing is worse than no row.
    ///
    /// **Pdfium's lock is taken a page at a time, and only while nobody is
    /// waiting for it**: reading a page's annotations loads the page, which
    /// parses all of it, and the walk is seconds on a book of 1,700 pages.
    /// Held for the whole walk, it would keep the first page drawn after
    /// open waiting behind every page of the book. Each page's space is kept as it goes,
    /// so once the walk is done every heading and link is placed for free —
    /// and a reopen after a write of this reader's own takes them over
    /// ([`PageSource::learn_spaces`]) and walks only the pages that can hold
    /// a mark ([`PageSource::markup_on`]).
    fn markup(&self) -> Vec<crate::markup::Mark> {
        self.walk(None).0
    }

    fn markup_on(&self, pages: &[usize]) -> Vec<crate::markup::Mark> {
        self.walk(Some(pages)).0
    }

    fn walk(
        &self,
        pages: Option<&[usize]>,
    ) -> (Vec<crate::markup::Mark>, Vec<crate::render::Attached>) {
        match pages {
            Some(pages) => self.marks_on(pages.iter().filter_map(|page| page.checked_sub(1))),
            None => self.marks_on(0..self.sizes.len()),
        }
    }

    /// Read through pdfium under its lock, which unpacks the file there. The
    /// app reads it so only where there is no other process
    /// (`objects::save_attachment`), or where lopdf cannot read it.
    fn attached_file(&self, page: usize, index: usize, name: &str) -> Result<Vec<u8>, String> {
        let _library = library();
        let held = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let document = held.document.as_ref().ok_or("The document was put down.")?;
        let page = (page.checked_sub(1))
            .and_then(|page| document.pages().get(page as PdfPageIndex).ok())
            .ok_or("The file is gone.")?;
        with_attached(&page, index, |bindings, file| {
            if attached_name(bindings, file) != name {
                return None;
            }
            let mut length = 0;
            // SAFETY: `file` is the annotation's attachment, which is open
            // for the length of this call, and the buffer is `length` bytes.
            unsafe {
                let has =
                    bindings.FPDFAttachment_GetFile(file, std::ptr::null_mut(), 0, &mut length);
                if !bindings.is_true(has) {
                    return None;
                }
                if length as usize > crate::objects::ATTACHMENT_MOST {
                    return Some(Err(format!(
                        "{name} unpacks to more than {} GB, so it was not saved.",
                        crate::objects::ATTACHMENT_MOST >> 30
                    )));
                }
                let mut bytes = vec![0u8; length as usize];
                let read = bindings.FPDFAttachment_GetFile(
                    file,
                    bytes.as_mut_ptr().cast(),
                    length,
                    &mut length,
                );
                bindings.is_true(read).then(|| {
                    bytes.truncate(length as usize);
                    Ok(bytes)
                })
            }
        })
        .unwrap_or_else(|| Err("The file is gone.".to_string()))
    }

    fn seals(&self) -> Vec<crate::sign::Seal> {
        let _library = library();
        let held = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(document) = held.document.as_ref() else {
            return Vec::new();
        };
        crate::sign::seals_of(document)
    }

    /// Every signature in the document, read the way the highlights are.
    ///
    /// **An `/Ink` annotation is not necessarily a signature**, and this does
    /// not pretend otherwise: what it reads is every ink annotation, whoever
    /// put it there and whatever they meant by it. That is the honest answer
    /// and it is also the useful one — a reader who wants their signature off
    /// a page can take it off, and so can they with a scribble somebody else
    /// left, which is a thing they would also like to be able to do.
    fn signatures(&self) -> Vec<crate::sign::Placed> {
        let mut found = Vec::new();
        for number in 0..self.sizes.len() {
            let _library = library_when_free();
            let held = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let Some(document) = held.document.as_ref() else {
                return Vec::new();
            };
            let Ok(page) = document.pages().get(number as PdfPageIndex) else {
                continue;
            };
            let space = crate::markup::Space::of(&page);
            self.learn(number, space);
            for (index, annotation) in annotations_of(&page) {
                // Ink is a hand and a stamp is a line of type — the two things
                // this reader writes, listed together because they come off the
                // page the same way and a reader taking one off does not think
                // of them as two features.
                // A drawing of the reader's own is one of their marks, and is
                // listed with them.
                let (kind, bounds, by) = match &annotation {
                    PdfPageAnnotation::Ink(_) if crate::markup::Nib::of(&annotation).is_some() => {
                        continue
                    }
                    PdfPageAnnotation::Ink(ink) => (
                        crate::sign::Written::Hand,
                        ink.bounds(),
                        ink.creator().unwrap_or_default(),
                    ),
                    PdfPageAnnotation::Stamp(stamp)
                        if (stamp.name())
                            .is_some_and(|name| name.starts_with(crate::sign::PICTURE_NAME)) =>
                    {
                        (
                            crate::sign::Written::Picture,
                            stamp.bounds(),
                            stamp.contents().unwrap_or_default(),
                        )
                    }
                    PdfPageAnnotation::Stamp(stamp) => (
                        crate::sign::Written::Line,
                        stamp.bounds(),
                        stamp.contents().unwrap_or_default(),
                    ),
                    _ => continue,
                };
                let at = space.down(&bounds.unwrap_or(PdfRect::ZERO));
                if at.width <= 0.0 || at.height <= 0.0 {
                    continue;
                }
                found.push(crate::sign::Placed {
                    kind,
                    page: number + 1,
                    index,
                    at,
                    by,
                });
            }
        }
        found
    }

    /// Close the file, keeping everything else. See
    /// [`PageSource::release`] for why this exists at all.
    ///
    /// What is left behind is a `Document` that knows its own path, its
    /// pages' sizes, its outline, its labels and its title — everything read
    /// at open — and cannot draw or read a page. That is deliberate: the
    /// layout is built from those sizes, and a release that took them with it
    /// would take the reader's place in the document with them.
    fn release(&self) {
        let _library = library();
        let mut held = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        held.document = None;
        self.let_go.store(true, Ordering::Release);
    }

    /// Open the file again after [`Document::release`], if it is still
    /// released. For a write that failed and left nothing to reopen, so the
    /// reader is not left with a document that draws nothing.
    fn retake(&self) {
        let _library = library();
        let mut held = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if held.document.is_some() {
            return;
        }
        if let Ok(pdfium) = pdfium() {
            held.document = pdfium
                .load_pdf_from_file(&self.path, self.password.as_deref())
                .ok();
        }
        self.let_go
            .store(held.document.is_none(), Ordering::Release);
    }

    fn released(&self) -> bool {
        self.let_go.load(Ordering::Acquire)
    }

    fn encrypted(&self) -> bool {
        self.encrypted
    }

    fn password(&self) -> Option<&str> {
        self.password.as_deref()
    }

    fn stamp(&self) -> Option<crate::render::Stamp> {
        self.stamp
    }

    fn sealed(&self) -> bool {
        self.sealed
    }

    fn certified(&self) -> Option<u8> {
        self.certified
    }

    fn mistyped(&self) -> Option<usize> {
        self.mistyped
    }

    fn opened_in(&self) -> f64 {
        self.opened_in
    }

    /// One page's characters and where each of them sits. Three things about
    /// pdfium's answer:
    ///
    /// *`loose_bounds`, not `tight_bounds`.* The tight box is the glyph's own
    /// outline, so a highlight drawn from it clips ascenders and descenders and
    /// a lower-case run comes out half the height of its line. The loose box is
    /// the character's cell, which is what a reader means by "highlight this".
    ///
    /// *A character can have no box at all.* pdfium generates spaces and line
    /// breaks the printer never drew, and asking one for its bounds fails. They
    /// are kept — they are what makes two words two words — with a box of no
    /// size, and [`PageText::quads`] skips them.
    ///
    /// *And this is one FFI call per character*, which at a couple of thousand
    /// a page is the cost of the whole feature.
    fn text_of(&self, index: usize) -> PageText {
        let _library = library();
        self.text_held(index).unwrap_or_default()
    }

    fn text_aside(&self, index: usize) -> Option<PageText> {
        let _library = library_when_free();
        self.text_held(index)
    }

    fn set_aside(&self, index: usize) -> Option<(PageText, Vec<crate::render::Set>)> {
        let _library = library_when_free();
        let held = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(page) = held.document.as_ref()?.pages().get(index as i32) else {
            return Some(Default::default());
        };
        self.learn(index, crate::markup::Space::of(&page));
        let text = read_text(&page);
        let set = read_set(&page);
        // The two are read by the same rule, so they are as long.
        (set.len() == text.chars.len()).then_some((text, set))
    }

    fn pictures_of(&self, index: usize) -> Vec<(Rect, f64)> {
        let _library = library();
        self.pictures_held(index)
    }

    fn pictures_aside(&self, index: usize) -> Vec<(Rect, f64)> {
        let _library = library_when_free();
        self.pictures_held(index)
    }

    fn picture_aside(&self, index: usize, at: usize) -> Result<(Vec<u8>, u32, u32), String> {
        let _library = library_when_free();
        let held = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let document = held
            .document
            .as_ref()
            .ok_or("That document has been closed.")?;
        let mut page = (document.pages().get(index as i32)).map_err(|e| e.to_string())?;
        // pdfium-render reads a picture by changing where it sits on the page
        // and putting it back. Left automatic, each change would rewrite the
        // page's content in the document being read.
        page.set_content_regeneration_strategy(PdfPageContentRegenerationStrategy::Manual);
        let page_turn = Turn::clockwise(match page.rotation() {
            Ok(PdfPageRenderRotation::Degrees90) => 1,
            Ok(PdfPageRenderRotation::Degrees180) => 2,
            Ok(PdfPageRenderRotation::Degrees270) => 3,
            _ => 0,
        });
        let objects = page.objects();
        let mut seen = 0;
        let mut taken = None;
        for object in (0..objects.len()).filter_map(|n| objects.get(n).ok()) {
            pictures_of(&object, None, 0, &mut |object, rect, around| {
                // Counted as `pictures_held` counts them, which leaves out
                // a picture with no area.
                if rect.width().value * rect.height().value <= 0.0 {
                    return;
                }
                if seen == at {
                    taken = object.as_image_object().map(|picture| {
                        // pdfium draws the picture turned as it is on the
                        // page, and pdfium-render scales what it drew to
                        // the size asked for along the page's axes. A
                        // picture turned a quarter is asked for turned, or
                        // it would come out stretched.
                        let (width, height) = (picture.width()?, picture.height()?);
                        // A huge scan would exhaust memory.
                        if width as f64 * height as f64 > crate::export::FIGURE_PIXELS {
                            return Ok(None);
                        }
                        let matrix = picture.matrix()?;
                        let (a, b, c, d) = (matrix.a(), matrix.b(), matrix.c(), matrix.d());
                        let turned = b.abs() + c.abs() > a.abs() + d.abs();
                        let (width, height) = match turned {
                            true => (height, width),
                            false => (width, height),
                        };
                        // pdfium draws the picture first at the size it has
                        // on the page, one pixel a point, before pdfium-render
                        // draws it again at the size asked for. A small
                        // picture stretched over a poster would take far
                        // more memory than its pixels in that first drawing,
                        // and one smaller than a point none at all. Either is
                        // read at its own pixels, without its mask.
                        let drawn = f64::from((a.abs() + c.abs()) * (b.abs() + d.abs()));
                        let whole = (1.0..=crate::export::FIGURE_PIXELS).contains(&drawn);
                        let processed = match whole {
                            true => picture.get_processed_bitmap_with_size(document, width, height),
                            false => picture.get_raw_bitmap(),
                        };
                        // pdfium draws the picture as it sits in the form
                        // around it, or on the page, but pdfium-render
                        // makes `a` and `d` positive first, since pdfium
                        // draws nothing otherwise. A picture read at its
                        // own pixels is not turned at all. What is left of
                        // its own turn is done here, then the turns of the
                        // forms around it and the page's `/Rotate`.
                        let own = match whole && turned {
                            true => Turn::NONE,
                            false => Turn::of(a, b, c, d),
                        };
                        let outer =
                            around.map_or(Turn::NONE, |m| Turn::of(m.a(), m.b(), m.c(), m.d()));
                        let seen = page_turn.after(outer.after(own));
                        processed.and_then(|bitmap| {
                            let (width, height) = (bitmap.width() as u32, bitmap.height() as u32);
                            // pdfium hands back no bitmap at all for a
                            // picture whose pixels it cannot decode.
                            if width == 0 || height == 0 {
                                return Err(PdfiumError::PdfiumLibraryInternalError(
                                    PdfiumInternalError::Unknown,
                                ));
                            }
                            // A grey picture read at its own pixels is one
                            // byte a pixel, which pdfium-render hands back
                            // as it is.
                            let rgba = match bitmap.format() {
                                Ok(PdfBitmapFormat::Gray) => {
                                    grey_to_rgba(&bitmap.as_raw_bytes(), width, height)
                                }
                                _ => bitmap.as_rgba_bytes(),
                            };
                            Ok(Some(seen.apply(rgba, width, height)))
                        })
                    });
                }
                seen += 1;
            });
        }
        match taken {
            Some(Ok(Some(picture))) => Ok(picture),
            Some(Ok(None)) => Err("That picture is too large to be saved.".into()),
            Some(Err(e)) => Err(format!("The picture could not be read: {e}")),
            None => Err("That picture is no longer on the page.".into()),
        }
    }

    fn try_text_of(&self, index: usize) -> Option<PageText> {
        let _library = try_library()?;
        Some(self.text_held(index).unwrap_or_default())
    }

    fn try_pictures_of(&self, index: usize) -> Option<Vec<(Rect, f64)>> {
        let _library = try_library()?;
        Some(self.pictures_held(index))
    }

    fn render(
        &self,
        index: usize,
        width: u32,
        height: u32,
        view: View,
        take: &mut dyn FnMut(Bitmap),
    ) -> Result<(), String> {
        // The library first, then the document — always in that order, which
        // is what keeps two documents from deadlocking each other.
        let _library = library();
        let mut held = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let mut scratch = std::mem::take(&mut held.scratch);
        let wanted = bytes_for(width, height, BGRA);
        // Grown, never shrunk: the margin sample's eight small probes run
        // between full-size pages on another thread, and a buffer cut to fit
        // each would free the 24MB block and take it back sixteen times an open.
        //
        // Grown as a new zeroed block rather than resized, because pdfium clears
        // the bitmap itself: `resize` would write every byte of a page that pdfium
        // then writes again, and a large zeroed block comes from the system already
        // zeroed, without that write.
        if scratch.len() < wanted {
            scratch = vec![0; wanted];
        }
        let drawn = draw(
            &held,
            index,
            (width, height),
            view,
            BGRA,
            Shown::Everything,
            &mut scratch[..wanted],
        );
        if let Ok(drew_in) = drawn {
            take(Bitmap {
                width,
                height,
                bgra: &scratch[..wanted],
                drew_in,
            });
        }
        held.scratch = scratch;
        drawn.map(|_| ())
    }

    /// Drawn straight into a buffer of the page's own, rather than into
    /// [`Open::scratch`] and copied out. The scratch buffer then only ever
    /// holds the margin probes, and the page's pixels exist once.
    fn render_owned(
        &self,
        index: usize,
        width: u32,
        height: u32,
        view: View,
    ) -> Result<Rendered, String> {
        let _library = library();
        self.owned_held(index, width, height, view)
    }

    fn render_aside(
        &self,
        index: usize,
        width: u32,
        height: u32,
        view: View,
    ) -> Result<Rendered, String> {
        let _library = library_when_free();
        self.owned_held(index, width, height, view)
    }

    fn grey_aside(
        &self,
        index: usize,
        width: u32,
        height: u32,
        crop: Option<Crop>,
    ) -> Result<Pixels, String> {
        self.grey_held(index, (width, height), crop, Shown::Content)
    }

    fn bare_aside(&self, index: usize, width: u32, height: u32) -> Result<Pixels, String> {
        self.grey_held(index, (width, height), None, Shown::Bare)
    }
}

/// What of a page [`draw`] draws.
#[derive(Clone, Copy, PartialEq)]
enum Shown {
    /// All of it.
    Everything,
    /// Its own content, without its annotations and the values in its form
    /// fields.
    Content,
    /// Its own content without the text.
    Bare,
}

impl Document {
    /// A page drawn by pdfium straight into a byte a pixel, a quarter of the
    /// colour page.
    fn grey_held(
        &self,
        index: usize,
        (width, height): (u32, u32),
        crop: Option<Crop>,
        shown: Shown,
    ) -> Result<Pixels, String> {
        let library = library_when_free();
        let held = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let format = PdfBitmapFormat::Gray;
        let mut grey = Pixels::zeroed(bytes_for(width, height, format));
        let view = View { rotation: 0, crop };
        // The words recognised go into the page as its own text, so what an
        // annotation or a form field shows over the page is not read.
        draw(
            &held,
            index,
            (width, height),
            view,
            format,
            shown,
            &mut grey,
        )?;
        drop(held);
        drop(library);
        // pdfium pads each row to four bytes; the rows are closed up here.
        let (width, stride) = (width as usize, grey.len() / height.max(1) as usize);
        if stride == width {
            return Ok(grey);
        }
        let mut rows = Pixels::zeroed(width * height as usize);
        for (row, padded) in rows.chunks_exact_mut(width).zip(grey.chunks_exact(stride)) {
            row.copy_from_slice(&padded[..width]);
        }
        Ok(rows)
    }
}

const BGRA: PdfBitmapFormat = PdfBitmapFormat::BGRA;

/// Every annotation of `page` that pdfium can load, with its place in the
/// page's `/Annots`. pdfium-render's own iterator stops at the first one
/// it cannot load, such as a reference to nothing, and would miss every
/// annotation after it.
pub(crate) fn annotations_of<'b>(
    page: &'b PdfPage,
) -> impl Iterator<Item = (usize, PdfPageAnnotation<'b>)> + 'b {
    let annotations = page.annotations();
    (0..annotations.len()).filter_map(move |at| Some((at, annotations.get(at).ok()?)))
}

/// The first page (zero-based) of `document` whose `/Type` in the file is
/// something other than `/Page`. pdfium counts such a page but will not
/// load it, and when it writes the content of any page in that document it
/// stops the whole process, so no page's content is written into one. The
/// caller holds pdfium's lock.
pub(crate) fn mistyped(document: &PdfDocument) -> Option<usize> {
    let pages = document.pages();
    (0..pages.len() as usize).find(|&index| {
        pages.page_size(index as PdfPageIndex).is_err() && mistyped_at(document, index)
    })
}

/// Why nothing can be written on the pages of a document whose page
/// `index` (zero-based) has the wrong `/Type`.
pub fn mistyped_refusal(index: usize) -> String {
    format!(
        "Page {} is not marked as a page in the file, so nothing can be written \
         on the pages of this document.",
        index + 1
    )
}

/// Whether page `index` of `document`, which pdfium could not measure, is
/// a page with the wrong `/Type`. pdfium can copy such a page into another
/// document, where it is given the right one, but it cannot copy a page that
/// is missing from the file.
fn mistyped_at(document: &PdfDocument, index: usize) -> bool {
    let bindings = document.bindings();
    let index = index as i32;
    unsafe {
        let scratch = bindings.FPDF_CreateNewDocument();
        if scratch.is_null() {
            return false;
        }
        let from = bindings.get_handle_from_document(document);
        let copied = bindings.FPDF_ImportPagesByIndex(scratch, from, &index, 1, 0);
        bindings.FPDF_CloseDocument(scratch);
        bindings.is_true(copied)
    }
}

/// A grey bitmap of `width` by `height` pixels, whose rows may be padded,
/// as RGBA.
fn grey_to_rgba(grey: &[u8], width: u32, height: u32) -> Vec<u8> {
    let stride = grey.len() / (height as usize).max(1);
    (grey.chunks(stride.max(1)))
        .take(height as usize)
        .flat_map(|row| row.iter().take(width as usize))
        .flat_map(|&value| [value, value, value, 255])
        .collect()
}

/// A turn by quarters, mirrored or not, as a matrix of -1, 0 and 1. It
/// takes a point `(x, y)`, with y upwards as PDF has it, to
/// `(m[0][0] x + m[0][1] y, m[1][0] x + m[1][1] y)`.
#[derive(Clone, Copy, PartialEq)]
struct Turn([[i64; 2]; 2]);

impl Turn {
    const NONE: Turn = Turn([[1, 0], [0, 1]]);

    /// The turn nearest a PDF matrix `[a b c d]`, which takes `(x, y)` to
    /// `(a x + c y, b x + d y)`.
    fn of(a: f32, b: f32, c: f32, d: f32) -> Turn {
        let sign = |value: f32| if value < 0.0 { -1 } else { 1 };
        match b.abs() + c.abs() > a.abs() + d.abs() {
            true => Turn([[0, sign(c)], [sign(b), 0]]),
            false => Turn([[sign(a), 0], [0, sign(d)]]),
        }
    }

    /// A page's `/Rotate`: `quarters` quarter turns clockwise.
    fn clockwise(quarters: u32) -> Turn {
        (0..quarters).fold(Turn::NONE, |turn, _| Turn([[0, 1], [-1, 0]]).after(turn))
    }

    /// `first`, and then this turn.
    fn after(self, first: Turn) -> Turn {
        let (m, n) = (self.0, first.0);
        Turn(std::array::from_fn(|i| {
            std::array::from_fn(|j| m[i][0] * n[0][j] + m[i][1] * n[1][j])
        }))
    }

    /// `rgba`, `width` by `height` pixels in rows from the top, turned, with
    /// its new width and height.
    fn apply(self, rgba: Vec<u8>, width: u32, height: u32) -> (Vec<u8>, u32, u32) {
        if self == Turn::NONE {
            return (rgba, width, height);
        }
        let (w, h) = (i64::from(width), i64::from(height));
        let m = self.0;
        let (across, down) = match m[0][0] == 0 {
            true => (h, w),
            false => (w, h),
        };
        // The least each coordinate becomes, taken off so that every pixel
        // lands inside the picture.
        let least = |row: [i64; 2]| row[0].min(0) * (w - 1) + row[1].min(0) * (h - 1);
        let (left, bottom) = (least(m[0]), least(m[1]));
        let mut turned = vec![0; (w * h * 4) as usize];
        for (at, pixel) in rgba
            .as_chunks::<4>()
            .0
            .iter()
            .take((w * h) as usize)
            .enumerate()
        {
            let (x, y) = (at as i64 % w, h - 1 - at as i64 / w);
            let to_x = m[0][0] * x + m[0][1] * y - left;
            let to_y = m[1][0] * x + m[1][1] * y - bottom;
            let to = ((down - 1 - to_y) * across + to_x) as usize * 4;
            turned[to..to + 4].copy_from_slice(pixel);
        }
        (turned, across as u32, down as u32)
    }
}

/// The pictures `object` draws, each as its box in the page's space: a
/// picture's own box, or the box of every picture inside a form (a Form
/// XObject). pdfium measures what is inside a form in the form's own space,
/// so those boxes are carried out through the matrix of each form around
/// them, `around`. A page of type with a figure, drawn through one form
/// as `\includepdf` draws it, is then only its figure. Forms nested deeper
/// than eight are not looked into. Each picture is handed to `found` with
/// its box and the matrix of the forms around it, in the order the page
/// draws them.
fn pictures_of(
    object: &PdfPageObject,
    around: Option<PdfMatrix>,
    depth: usize,
    found: &mut dyn FnMut(&PdfPageObject, PdfRect, Option<PdfMatrix>),
) {
    if object.object_type() == PdfPageObjectType::Image {
        let Ok(quad) = object.bounds() else {
            return;
        };
        let corners = [
            (quad.x1(), quad.y1()),
            (quad.x2(), quad.y2()),
            (quad.x3(), quad.y3()),
            (quad.x4(), quad.y4()),
        ];
        let corners = corners.map(|(x, y)| match around {
            Some(matrix) => matrix.apply_to_points(x, y),
            None => (x, y),
        });
        let xs = corners.map(|(x, _)| x.value);
        let ys = corners.map(|(_, y)| y.value);
        let least = |values: [f32; 4]| values.into_iter().fold(f32::INFINITY, f32::min);
        let most = |values: [f32; 4]| values.into_iter().fold(f32::NEG_INFINITY, f32::max);
        let rect = PdfRect::new_from_values(least(ys), least(xs), most(ys), most(xs));
        found(object, rect, around);
        return;
    }
    let Some(form) = object.as_x_object_form_object().filter(|_| depth < 8) else {
        return;
    };
    let Ok(own) = form.matrix() else {
        return;
    };
    // A point inside the form goes through the form's matrix first, then
    // through those of the forms around it.
    let through = match around {
        Some(outer) => own.multiply(outer),
        None => own,
    };
    for at in 0..form.len() {
        if let Ok(inside) = form.get(at) {
            pictures_of(&inside, Some(through), depth + 1, found);
        }
    }
}

/// The bytes a bitmap takes. A row can be wider than the pixels in it, so
/// pdfium is asked rather than assumed. (For BGRA it works out at exactly four
/// bytes a pixel, because the stride is rounded up to a multiple of four and
/// it is already one.)
fn bytes_for(width: u32, height: u32, format: PdfBitmapFormat) -> usize {
    PdfBitmap::bytes_required_for_size_and_format(width as i32, height as i32, format)
}

/// Draws one page into `into`, which is [`bytes_for`] the size and format,
/// and answers how long pdfium took. See [`PageSource::render`].
fn draw(
    held: &Open,
    index: usize,
    (width, height): (u32, u32),
    view: View,
    format: PdfBitmapFormat,
    shown: Shown,
    into: &mut [u8],
) -> Result<f64, String> {
    let page = held
        .document
        .as_ref()
        .ok_or("That document has been closed.")?
        .pages()
        .get(index as i32)
        .map_err(|e| format!("page {index}: {e}"))?;

    if shown == Shown::Bare {
        // The page was loaded for this drawing alone, so the document keeps
        // its text.
        let bindings = page.bindings();
        unsafe { crate::redact::hide_text(bindings, bindings.get_handle_from_page(&page), None) };
    }

    let mut bitmap = PdfBitmap::from_bytes(width as i32, height as i32, format, into)
        .map_err(|e| format!("page {index}: {e}"))?;

    // **The crop is a window onto a page drawn whole, not a page drawn
    // small.** `start_x`/`start_y` are where the page's top-left corner goes
    // in the bitmap and everything outside it is not drawn — so a page is
    // asked for at the size it *would* be uncropped and slid up and left.
    // That is why a trimmed document costs *less* to draw than an untrimmed
    // one: nothing is rendered that will be clipped.
    //
    // The rotation is a quarter turn on top of whatever `/Rotate` the file
    // asks for.
    // **`set_reverse_byte_order(false)`, and it is not a nicety.**
    // `PdfRenderConfig::new()` turns `FPDF_REVERSE_BYTE_ORDER` *on* for
    // `image`'s `DynamicImage`, so a bitmap asked for as BGRA is not BGRA.
    // Both paths above take pdfium at its word — the GPU uploads as
    // `Bgra8Unorm` and lets the sampler swizzle, and `ensure_software` swaps
    // by hand — so with the flag on, both would swap an order that had
    // already been swapped.
    //
    // Invisible on almost everything: a page of black type is the same
    // picture either way, and so is every scan. What shows it is a *known*
    // colour, and the first thing to put one on a page is markup — a
    // passage marked `#ff0000` would come back `#0000ff`.
    // What the whole page would be, at the scale that makes the crop
    // exactly the pixels asked for. Rounded once, here, so that the origin
    // is an offset into the same grid.
    // A part of a very long page can be well under a thousandth of it, so
    // the fraction is only kept off zero, and the size off overflow.
    let ((whole_width, whole_height), (left, top)) = match view.crop {
        Some(crop) => {
            let whole = |side: u32, fraction: f64| {
                (side as f64 / fraction.max(1e-9))
                    .round()
                    .clamp(1.0, i32::MAX as f64)
            };
            let (whole_width, whole_height) =
                (whole(width, crop.width), whole(height, crop.height));
            let origin = (
                -(crop.x * whole_width).round(),
                -(crop.y * whole_height).round(),
            );
            ((whole_width, whole_height), origin)
        }
        None => ((width as f64, height as f64), (0.0, 0.0)),
    };
    let config = PdfRenderConfig::new().set_reverse_byte_order(false);
    let config = match shown {
        Shown::Everything => config
            .set_target_size(whole_width as i32, whole_height as i32)
            .set_origin(left as i32, top as i32)
            .rotate(
                match view.rotation {
                    90 => PdfPageRenderRotation::Degrees90,
                    180 => PdfPageRenderRotation::Degrees180,
                    270 => PdfPageRenderRotation::Degrees270,
                    _ => PdfPageRenderRotation::None,
                },
                false,
            ),
        // pdfium-render draws the form's fields whenever it places the page
        // itself, so the page is placed by a matrix instead, which draws
        // only the page's own content. This is drawn upright, and
        // `view.rotation` is not used.
        Shown::Content | Shown::Bare => {
            let (across, down) = (page.width().value as f64, page.height().value as f64);
            config
                .render_annotations(false)
                .set_fixed_size(width as i32, height as i32)
                .transform(
                    (whole_width / across) as f32,
                    0.0,
                    0.0,
                    (whole_height / down) as f32,
                    left as f32,
                    top as f32,
                )
                .map_err(|e| format!("page {index}: {e}"))?
        }
    };
    let began = Instant::now();
    page.render_into_bitmap_with_config(&mut bitmap, &config)
        .map_err(|e| format!("page {index}: {e}"))?;
    let drew_in = began.elapsed().as_secs_f64() * 1000.0;
    drop(bitmap);
    Ok(drew_in)
}

/// How far down its page a destination sits, as a fraction of the page's
/// height.
///
/// `/XYZ` and the `Fit*` forms that name a top edge say where on the page they
/// mean; everything else means the top. pdfium answers all of them through one
/// call, so the six view settings collapse to "is there a y, and is a y what
/// this form means".
pub(crate) fn spot_of(destination: &PdfDestination) -> Option<Pin> {
    use PdfDestinationViewSettings as View;
    let (left, top) = match destination.view_settings() {
        Ok(View::SpecificCoordinatesAndZoom(x, Some(y), _)) => (x, y),
        Ok(View::FitPageHorizontallyToWindow(Some(y))) => (None, y),
        Ok(View::FitBoundsHorizontallyToWindow(Some(y))) => (None, y),
        _ => return None,
    };
    // A number that is not finite cannot be written into a file, nor sent
    // to the process that writes one.
    let finite = |at: f64| Some(at).filter(|at| at.is_finite());
    Some(Pin {
        left: left.and_then(|x| finite(x.value as f64)),
        top: finite(top.value as f64)?,
    })
}

/// What the document calls one page, by index: `FPDF_GetPageLabel` needs no
/// page loaded, where `PdfPage::label` is read off a loaded one.
fn label_of(pdfium: &Pdfium, document: &PdfDocument, index: usize) -> String {
    let bindings = pdfium.bindings();
    let handle = bindings.get_handle_from_document(document);
    // In bytes of UTF-16LE with a closing zero, and 0 when there is none.
    let length = unsafe { bindings.FPDF_GetPageLabel(handle, index as _, std::ptr::null_mut(), 0) };
    if length == 0 {
        return String::new();
    }
    let mut buffer = vec![0u8; length as usize];
    unsafe { bindings.FPDF_GetPageLabel(handle, index as _, buffer.as_mut_ptr().cast(), length) };
    let units: Vec<u16> = buffer
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    String::from_utf16_lossy(&units)
        .trim_end_matches('\0')
        .to_string()
}

/// A page's characters and their boxes. See [`PageSource::text_of`].
pub(crate) fn read_text(page: &PdfPage) -> PageText {
    // pdfium counts from the bottom of the page — before `/Rotate`, from
    // wherever its box begins — and the layout counts from the top of the
    // page as drawn. See [`crate::markup::Space`].
    let space = crate::markup::Space::of(page);
    let Ok(text) = page.text() else {
        return PageText::default();
    };
    let chars = text.chars();
    let mut out = PageText {
        chars: Vec::with_capacity(chars.len()),
        boxes: Vec::with_capacity(chars.len()),
    };
    let mut high = None;
    // The last cell's height and its type size. The letters of a run have the
    // same height, so the size is asked for once for each run.
    let mut run = (0.0, 0.0);
    for character in chars.iter() {
        let Some(value) = whole(character.unicode_value(), &mut high) else {
            continue;
        };
        let glyph = character
            .loose_bounds()
            .map(|cell| {
                let height = cell.height().value;
                if height != run.0 {
                    run = (height, character.scaled_font_size().value);
                }
                // TeX's tall brackets and roots have the numbers of control
                // characters, and hang out of the cells their fonts give them.
                let doubtful = height > OUT_OF_PROPORTION * run.1 || value.is_control();
                match run.1 > 1.0 && doubtful {
                    true => cut_down(&character, cell, run.1),
                    false => cell,
                }
            })
            .map(|cell| space.down(&cell))
            .unwrap_or(Rect {
                left: 0.0,
                top: 0.0,
                width: 0.0,
                height: 0.0,
            });
        out.chars.push(value);
        out.boxes.push(glyph.into());
    }
    out
}

/// How many type sizes tall a letter's cell is when its font is wrong about
/// it. Most fonts say something between 1 and 1.5.
const OUT_OF_PROPORTION: f32 = 1.9;

/// The cell of a letter whose font says it is far taller than it is, as tall
/// as other fonts have theirs, and no smaller than what is drawn. A selection
/// or a highlight would otherwise cover the lines above and below as well.
fn cut_down(character: &PdfPageTextChar, cell: PdfRect, size: f32) -> PdfRect {
    let Ok(base) = character.origin_y() else {
        return cell;
    };
    // Nothing is drawn for a space.
    let drawn = (character.tight_bounds().ok()).filter(|drawn| drawn.height().value > 0.0);
    let (mut top, mut bottom) = (base.value + 0.95 * size, base.value - 0.25 * size);
    match drawn {
        // The brackets around a fraction are as tall as that, and may hang
        // from their baseline.
        Some(drawn) if drawn.height().value > size => {
            (top, bottom) = (drawn.top().value, drawn.bottom().value);
        }
        _ if cell.height().value <= OUT_OF_PROPORTION * size => return cell,
        _ => {}
    }
    if let Some(drawn) = drawn {
        top = top.max(drawn.top().value);
        bottom = bottom.min(drawn.bottom().value);
    }
    PdfRect::new_from_values(bottom, cell.left().value, top, cell.right().value)
}

/// The character pdfium names by `value`. One past the first 65,536, such as
/// the "𝑛" of a formula, comes in two halves, and the first is kept in `high`
/// until the second is here.
pub(crate) fn whole(value: u32, high: &mut Option<u16>) -> Option<char> {
    let half = value as u16;
    match (value, high.take()) {
        (0xd800..=0xdbff, _) => {
            *high = Some(half);
            None
        }
        (0xdc00..=0xdfff, Some(first)) => char::decode_utf16([first, half])
            .next()
            .and_then(Result::ok),
        _ => char::from_u32(value),
    }
}

/// How each of the characters [`read_text`] reads is set. The font is asked
/// once for each run of characters the file draws together.
fn read_set(page: &PdfPage) -> Vec<crate::render::Set> {
    use crate::render::Set;
    let space = crate::markup::Space::of(page);
    let bindings = page.bindings();
    let text = unsafe { bindings.FPDFText_LoadPage(bindings.get_handle_from_page(page)) };
    if text.is_null() {
        return Vec::new();
    }
    let count = unsafe { bindings.FPDFText_CountChars(text) };
    let mut out = Vec::with_capacity(count.max(0) as usize);
    let mut high = None;
    let mut run = (std::ptr::null_mut(), 0u8, 0u8);
    // Whether the name of the run's font says that it is bold, and not only
    // its weight, and which characters are in such a font.
    let mut by_name = false;
    let mut named = Vec::with_capacity(out.capacity());
    let mut last_box = [0.0f64; 4];
    // The characters whose shape is not theirs, and how many were asked.
    let (mut wrong, mut asked) = (Vec::new(), 0);
    for at in 0..count {
        let value = unsafe { bindings.FPDFText_GetUnicode(text, at) };
        let Some(c) = whole(value, &mut high) else {
            continue;
        };
        let object = unsafe { bindings.FPDFText_GetTextObject(text, at) };
        if object != run.0 || object.is_null() {
            let (mut name, mut flags) = ([0u8; 128], 0);
            let length = unsafe {
                bindings.FPDFText_GetFontInfo(
                    text,
                    at,
                    name.as_mut_ptr().cast(),
                    name.len() as _,
                    &mut flags,
                )
            };
            let name = &name[..(length as usize).saturating_sub(1).min(name.len())];
            let weight = unsafe { bindings.FPDFText_GetFontWeight(text, at) };
            let name = String::from_utf8_lossy(name);
            // Fonts one publisher makes, which draw "=" and call it "¼".
            // Fonts of symbols alone, which have no letters. And fonts with no
            // name, whose glyphs dvips calls "a136" after their codes, as Zapf
            // Dingbats calls its own.
            let own = name
                .split('+')
                .next_back()
                .unwrap_or_default()
                .to_ascii_lowercase();
            let symbols = [
                "cmsy",
                "cmex",
                "cmbsy",
                "msam",
                "mtsy",
                "mtex",
                "mathematicalpi",
                "symbol",
            ];
            let borrowed = match own.starts_with("adv") {
                true => 1,
                false if symbols.iter().any(|font| own.starts_with(font)) => 2,
                false if own.is_empty() => 3,
                false => 0,
            };
            run = (object, font_flags(&name, flags, weight), borrowed);
            by_name = font_flags(&name, flags, 0) & Set::BOLD != 0;
        }
        let mut flags = run.1;
        let borrowed = run.2 == 1 && matches!(c, '\u{a1}'..='\u{bf}' | 'Æ' | 'ð' | 'þ' | 'Þ' | 'ł' | 'Ł')
            // A brace that calls itself an "f".
            || run.2 == 2 && (c.is_ascii_lowercase() || c.is_ascii_digit())
            || run.2 == 3 && crate::blocks::dingbat(c);
        if borrowed || unsafe { bindings.FPDFText_HasUnicodeMapError(text, at) } == 1 {
            flags |= Set::UNSURE;
        }
        let mut matrix = pdfium_render::prelude::FS_MATRIX {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            e: 0.0,
            f: 0.0,
        };
        unsafe { bindings.FPDFText_GetMatrix(text, at, &mut matrix) };
        // Where the text's own right goes on the page as drawn.
        let (from, to) = (
            space.point_down(0.0, 0.0),
            space.point_down(matrix.a as f64, matrix.b as f64),
        );
        let (across, down) = (to.0 - from.0, to.1 - from.1);
        if down.abs() > 0.1 * across.abs() || across < 0.0 {
            flags |= Set::TURNED;
        }
        let size =
            unsafe { bindings.FPDFText_GetFontSize(text, at) } as f32 * matrix.c.hypot(matrix.d);
        let [mut left, mut right, mut bottom, mut top] = [0.0f64; 4];
        let boxed = unsafe {
            bindings.FPDFText_GetCharBox(text, at, &mut left, &mut right, &mut bottom, &mut top)
        };
        let (width, height) = ((right - left) as f32 / size, (top - bottom) as f32 / size);
        // Type set sideways has the two the other way round, and no size is a
        // character pdfium put in.
        let (width, height) = match space.point_down(1.0, 0.0).1 != space.point_down(0.0, 0.0).1 {
            true => (height, width),
            false => (width, height),
        };
        if boxed != 0 && width > 0.0 && height > 0.0 && flags & Set::TURNED == 0 {
            asked += 1;
            // Each letter of a ligature has the whole ligature's box, and no
            // "i" is as wide as an "ffi".
            let ligature = c.is_alphabetic() && last_box == [left, right, bottom, top];
            if !ligature && misshapen(c, width, height) {
                wrong.push(out.len());
            }
        }
        last_box = [left, right, bottom, top];
        let (mut x, mut y) = (0.0, 0.0);
        unsafe { bindings.FPDFText_GetCharOrigin(text, at, &mut x, &mut y) };
        named.push(by_name);
        out.push(Set {
            size,
            base: space.point_down(x, y).1 as f32,
            flags,
        });
    }
    unsafe { bindings.FPDFText_ClosePage(text) };
    // Where a good part of them fail, the boxes are what is wrong: text
    // recognised on a scan is often in a font with no shapes.
    if wrong.len() * 5 < asked {
        wrong.iter().for_each(|&at| out[at].flags |= Set::UNSURE);
    }
    unbolden(&mut out, &named);
    out
}

/// A page that is mostly bold is in a font whose weight is not told rightly,
/// so there only the characters in a font `named` as bold are: its headings.
/// Where those are most of the page, bold says nothing.
fn unbolden(set: &mut [crate::render::Set], named: &[bool]) {
    use crate::render::Set;
    for by_name in [true, false] {
        let bold = set.iter().filter(|how| how.is(Set::BOLD)).count();
        if bold * 2 > set.len() {
            (set.iter_mut().zip(named))
                .filter(|(_, &named)| !(named && by_name))
                .for_each(|(how, _)| how.flags &= !Set::BOLD);
        }
    }
}

/// Whether a character cannot be the one pdfium says it is, since it is drawn
/// `width` by `height` ems large. A font with no table of its characters has
/// its codes taken for characters: a dash comes out as a "3", a bracket as
/// an "Œ", and nothing in the file says that this is wrong.
fn misshapen(c: char, width: f32, height: f32) -> bool {
    match c {
        '-' | '\u{2010}'..='\u{2015}' | '\u{2212}' | '_' => height > 0.3,
        '.' | ',' | '\u{b7}' | '\'' | '\u{2019}' => height > 0.5 || width > 0.45,
        ':' | ';' | '|' | '[' | ']' | '(' | ')' | '!' => width > 0.6 || height < 0.25,
        '\u{af}' | '\u{b0}' | '\u{b4}' | '\u{a8}' | '`' => height > 0.5,
        '\u{b1}' | '\u{ae}' | '\u{a9}' => height < 0.3 || width < 0.3,
        'i' | 'j' | 'l' | 'I' => width > 0.75 || height < 0.3,
        'm' | 'w' | 'M' | 'W' | '\u{152}' | '\u{153}' | '\u{c6}' | '%' => {
            width < 0.35 || height < 0.3
        }
        'J' | '1' => height < 0.3 || width > 1.3,
        c if c.is_ascii_digit() => height < 0.3 || width > 1.3 || width < 0.12,
        c if c.is_uppercase() && c < '\u{250}' && !matches!(c, '\u{cc}'..='\u{cf}') => {
            height < 0.3 || width > 1.3 || width < 0.2
        }
        c if c.is_alphabetic() && c < '\u{250}' => height < 0.25 || width > 1.3,
        _ => false,
    }
}

/// What a font's name, its flags in the file and its weight say about it.
fn font_flags(name: &str, flags: i32, weight: i32) -> u8 {
    use crate::render::Set;
    let name = name.to_ascii_lowercase();
    // The six letters before the name of a font that is only partly in the
    // file.
    let name = name.split_once('+').map_or(name.as_str(), |(_, name)| name);
    // Monotype is a maker, whose Corsiva is not a font for code.
    let name = &name.replace("monotype", "");
    let any = |parts: &[&str]| parts.iter().any(|part| name.contains(part));
    let starts = |parts: &[&str]| parts.iter().any(|part| name.starts_with(part));
    let mut out = 0;
    // Computer Modern's bold and its text italic are named by letters.
    if weight >= 600
        || any(&["bold", "black", "heavy", "semibold", "demi"])
        || starts(&["cmb1", "cmbx", "cmssbx", "sfbx", "sfbi", "sfbl", "sfsx"])
    {
        out |= Set::BOLD;
    }
    if flags & (1 << 6) != 0
        || any(&["italic", "oblique", "slanted"])
        || starts(&[
            "cmti", "cmsl", "cmbxti", "cmbxsl", "cmssi", "sfti", "sfsl", "sfbi", "sfbl",
        ])
    {
        out |= Set::ITALIC;
    }
    if flags & 1 != 0 || any(&["mono", "courier", "consolas", "menlo"]) || starts(&["cmtt", "sftt"])
    {
        out |= Set::MONO;
    }
    if any(&["math", "symbol", "mtsy", "mtmi", "mtex", "rmtmi"])
        || starts(&[
            "cmmi", "cmsy", "cmex", "cmbsy", "cmmib", "msam", "msbm", "eufm", "eusm", "rsfs",
            "stmary", "wasy", "txsy", "txmi", "txex", "pxsy", "pxmi", "pxex", "esint", "bbm",
            "lmsy", "lmmi", "lmex",
        ])
    {
        out |= Set::MATH;
    }
    out
}

/// The numbers printed on the pages, when the file does not say what they are.
///
/// A journal offprint is numbered 407 to 425 on the paper and carries no
/// `/PageLabels` at all, so every viewer calls its first page 1 — and a reader
/// with a citation in hand types 412 and lands nowhere. The number is on the
/// page, so it is read off the page: a sample of them (the crop's sample, for
/// the crop's reason), a whole number standing alone in the top or bottom
/// band of each, and the offset from the position that most of them agree on.
///
/// Cautious, because a wrong answer here renames every page: at least three
/// pages and more than half the sample have to agree, the first page has to
/// come out at 0 or more, and an offset that says "1 to n" is the file's own
/// silence again. 0 is a preprint's title page, unnumbered before the page
/// printed 1 — called 0 so that the count still runs straight ("0 of 40").
/// A book whose body starts again at 1 after pages of front matter fails the
/// second test, and rightly — its front matter has no number here to give it.
fn printed_numbering(document: &PdfDocument, pages: usize) -> Vec<String> {
    let samples: Vec<(usize, Vec<usize>)> = crate::crop::sample(pages)
        .into_iter()
        .filter_map(|index| {
            let page = document.pages().get(index as i32).ok()?;
            let height = page.height().value as f64;
            Some((index, numbers_in_margins(&read_text(&page), height)))
        })
        .collect();
    match agreed_first_number(&samples, pages) {
        Some(first) => (0..pages)
            .map(|index| (first + index).to_string())
            .collect(),
        None => Vec::new(),
    }
}

/// How much of a page, top and bottom, a running number lives in.
const MARGIN_BAND: f64 = 0.12;

/// Every whole number standing alone — whitespace either side — in the top
/// or bottom band of a page.
fn numbers_in_margins(text: &PageText, height: f64) -> Vec<usize> {
    let mut found = Vec::new();
    let mut at = 0;
    while at < text.chars.len() {
        if text.chars[at].is_whitespace() {
            at += 1;
            continue;
        }
        let from = at;
        while at < text.chars.len() && !text.chars[at].is_whitespace() {
            at += 1;
        }
        let word: String = text.chars[from..at].iter().collect();
        let Ok(number) = word.parse::<usize>() else {
            continue;
        };
        let glyph = text.glyph(from);
        if glyph.height <= 0.0 {
            continue;
        }
        let middle = glyph.top + glyph.height / 2.0;
        if middle < height * MARGIN_BAND || middle > height * (1.0 - MARGIN_BAND) {
            found.push(number);
        }
    }
    found
}

/// The number the first page is printed with, if enough of the sample says
/// the same thing — see [`printed_numbering`] for the rules.
fn agreed_first_number(samples: &[(usize, Vec<usize>)], pages: usize) -> Option<usize> {
    let mut votes: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    for (index, numbers) in samples {
        // One vote per page, whatever else is printed in its margins.
        let mut said: Vec<usize> = numbers
            .iter()
            .filter_map(|number| number.checked_sub(*index))
            .collect();
        said.sort_unstable();
        said.dedup();
        for first in said {
            *votes.entry(first).or_default() += 1;
        }
    }
    let (first, count) = votes
        .into_iter()
        .max_by_key(|(first, count)| (*count, std::cmp::Reverse(*first)))?;
    (count >= 3
        && count * 2 > samples.len()
        && first != 1
        && first.checked_add(pages).is_some_and(|end| end < 100_000))
    .then_some(first)
}

/// The labels, unless they say nothing.
///
/// See [`PageSource::labels`]: a document that labels its pages 1 to n has
/// said exactly what the position already said, and a list of those is a list
/// every lookup above would run for no reason. A document with no labels at
/// all comes back from pdfium as a list of empty strings and is the same case.
pub(crate) fn own_labels(pdfium: &Pdfium, document: &PdfDocument) -> Vec<String> {
    let labels: Vec<String> = (0..document.pages().len() as usize)
        .map(|index| label_of(pdfium, document, index))
        .collect();
    let says_nothing = labels
        .iter()
        .enumerate()
        .all(|(index, label)| label.is_empty() || label == &(index + 1).to_string());
    if says_nothing {
        Vec::new()
    } else {
        labels
    }
}

/// What the Information window lists, in order and under its labels. A field
/// the document does not name is left out rather than shown empty.
///
/// Dates are PDF date strings (`D:20240131120000+01'00'`), which nobody reads
/// as written, so this turns them into a date. They are also answered as
/// dates, created and then changed, for a program to read.
fn read_details(
    document: &PdfDocument<'_>,
    first: Option<&Size>,
    path: &str,
    password: Option<&str>,
) -> (Vec<(String, String)>, crate::render::Dates) {
    let metadata = document.metadata();
    let tag = |which: PdfDocumentMetadataTagType| {
        metadata
            .get(which)
            .map(|tag| tag.value().trim().to_string())
            .filter(|value| !value.is_empty())
    };
    let mut out = Vec::new();
    let mut put = |label: &str, value: Option<String>| {
        if let Some(value) = value {
            out.push((label.to_string(), value));
        }
    };
    put("Author", tag(PdfDocumentMetadataTagType::Author));
    put("Subject", tag(PdfDocumentMetadataTagType::Subject));
    put("Keywords", tag(PdfDocumentMetadataTagType::Keywords));
    put("Pages", Some(document.pages().len().to_string()));
    put("Page size", first.map(page_size));
    put("Made with", tag(PdfDocumentMetadataTagType::Creator));
    put("Written by", tag(PdfDocumentMetadataTagType::Producer));
    // `Pdf1_7` is the variant's name and not a version anybody writes down.
    put(
        "PDF version",
        format!("{:?}", document.version())
            .strip_prefix("Pdf")
            .map(|number| number.replace('_', ".")),
    );
    let created = tag(PdfDocumentMetadataTagType::CreationDate);
    let changed =
        tag(PdfDocumentMetadataTagType::ModificationDate).or_else(|| mod_date(path, password));
    put("Created", created.as_deref().map(readable_date));
    put("Changed", changed.as_deref().map(readable_date));
    let dates = [created, changed].map(|raw| crate::markup::shown_date(&raw?));
    (out, dates)
}

/// `/ModDate`, asked of pdfium by its own name.
///
/// **`pdfium-render` asks pdfium for the wrong key.** `PdfMetadata::get` spells
/// it `"ModificationDate"` (0.9.3, `src/pdf/document/metadata.rs`) where the
/// specification's `/Info` key is `ModDate`, so the call returns a length of
/// zero and the tag reads as absent. `PdfDocument::handle()` is
/// `pub(crate)`, so the file is opened once more through the raw calls,
/// which read only its table of objects and the `/Info` it names: the
/// newest one, decrypted, wherever in the file it is.
fn mod_date(path: &str, password: Option<&str>) -> Option<String> {
    let bindings = pdfium().ok()?.bindings();
    let document = unsafe { bindings.FPDF_LoadDocument(path, password) };
    if document.is_null() {
        return None;
    }
    // The length in bytes of UTF-16, with the two of its ending.
    let length = unsafe { bindings.FPDF_GetMetaText(document, "ModDate", std::ptr::null_mut(), 0) };
    let mut buffer = vec![0u8; length as usize];
    if length > 2 {
        unsafe {
            bindings.FPDF_GetMetaText(document, "ModDate", buffer.as_mut_ptr().cast(), length)
        };
    }
    unsafe { bindings.FPDF_CloseDocument(document) };
    let units: Vec<u16> = (buffer.as_chunks::<2>().0.iter())
        .map(|&pair| u16::from_le_bytes(pair))
        .take_while(|&unit| unit != 0)
        .collect();
    Some(String::from_utf16_lossy(&units)).filter(|date| !date.trim().is_empty())
}

/// A page's size, which is what the app shows: PDF points are 1/72 inch, and
/// nobody thinks in points.
///
/// **In both, because a reader knows their paper in one or the other.** A4 is
/// 210 × 297 mm to one reader and Letter is 8.5 × 11 in to another, and a
/// window that answers in millimetres alone makes the second of them do
/// arithmetic.
fn page_size(size: &Size) -> String {
    let mm = |points: f64| points * 25.4 / 72.0;
    let inches = |points: f64| points / 72.0;
    format!(
        "{:.0} × {:.0} mm ({:.2} × {:.2} in)",
        mm(size.width),
        mm(size.height),
        inches(size.width),
        inches(size.height)
    )
}

/// `D:20240131120000+01'00'` → `31 January 2024, 12:00`, on the reader's
/// own clock (see [`crate::markup::shown`]). Anything that is not a PDF
/// date string is passed through as written: a value nobody can parse is
/// still a value somebody put there.
///
/// **And the time, where the document wrote one**, and the difference is not
/// cosmetic: two drafts of a paper compiled the same afternoon are one row
/// and the same row without it. The month is named in English, as every
/// other date in this crate is, and the clock is 24-hour.
fn readable_date(raw: &str) -> String {
    match crate::markup::shown(raw) {
        Some((at, true)) => at.format("%-d %B %Y, %H:%M").to_string(),
        Some((at, false)) => at.format("%-d %B %Y").to_string(),
        None => raw.to_string(),
    }
}

/// `with` the file that the annotation at `index` on `page` attaches, if
/// it attaches one. The caller holds pdfium's lock.
fn with_attached<T>(
    page: &PdfPage,
    index: usize,
    with: impl FnOnce(&dyn PdfiumLibraryBindings, FPDF_ATTACHMENT) -> Option<T>,
) -> Option<T> {
    let bindings = page.bindings();
    let handle = bindings.get_handle_from_page(page);
    // SAFETY: the annotation is closed again before this returns, and the
    // attachment is the annotation's, so it is not used after that.
    unsafe {
        let annotation = bindings.FPDFPage_GetAnnot(handle, index as i32);
        if annotation.is_null() {
            return None;
        }
        let file = bindings.FPDFAnnot_GetFileAttachment(annotation);
        let answer = (!file.is_null()).then(|| with(bindings, file)).flatten();
        bindings.FPDFPage_CloseAnnot(annotation);
        answer
    }
}

/// The name of an attached `file`, as pdfium reads it from its file
/// specification.
fn attached_name(bindings: &dyn PdfiumLibraryBindings, file: FPDF_ATTACHMENT) -> String {
    // SAFETY: pdfium answers the length in bytes, terminator included, and
    // writes no more than the buffer it is given.
    unsafe {
        let length = bindings.FPDFAttachment_GetName(file, std::ptr::null_mut(), 0);
        let mut name = vec![0u16; length as usize / 2];
        bindings.FPDFAttachment_GetName(file, name.as_mut_ptr(), length);
        String::from_utf16_lossy(&name)
            .trim_end_matches('\0')
            .to_string()
    }
}

/// The bookmark tree, flattened into the rows the sidebar draws.
///
/// Walked by hand rather than through `iter_all_descendants`, because a row
/// needs its depth and an iterator that flattens the tree has thrown it away.
///
/// Three refusals: a bookmark with no title is skipped, being a row nobody can
/// aim at; a destination that does not resolve leaves `page` at `None` rather
/// than dropping the row, the heading still being the document's own account of
/// itself; and the walk stops at `LIMIT` entries and `DEPTH` levels, because a
/// malformed document can point a bookmark at its own ancestor.
pub(crate) fn read_outline(document: &PdfDocument) -> (Vec<Heading>, Vec<Option<Pin>>) {
    /// As many rows as anybody will ever scroll through, and few enough that
    /// a cycle cannot cost anything.
    const LIMIT: usize = 20_000;
    /// The PDF specification sets no limit on nesting and no real document
    /// goes past a handful.
    const DEPTH: usize = 16;

    let bookmarks = document.bookmarks();
    // `root()` is the *first top-level bookmark*, not a node above them all,
    // so the top level of the outline is that bookmark and its siblings.
    // `iter_siblings` leaves out the bookmark it starts from, and keeps a
    // set of the bookmarks it has visited, so a top level whose entries name
    // each other as the next is read once.
    let top: Vec<_> = (bookmarks.root().into_iter())
        .flat_map(|root| std::iter::once(root.clone()).chain(root.iter_siblings()))
        .take(LIMIT)
        .collect();

    let mut headings = Vec::new();
    let mut spots = Vec::new();
    // Depth-first. Children are pushed in reverse so that popping them comes
    // back to reading order, and the level above is pushed in reverse for the
    // same reason.
    // Each entry carries its depth in the list and how deeply it is nested
    // in the file. An untitled entry is left out of the list, so its
    // children take its depth there, as if they stood in its place.
    let mut stack: Vec<_> = (top.into_iter().rev())
        .map(|node| (node, 0usize, 0usize))
        .collect();
    // Every entry read counts, titled or not: untitled entries whose
    // children lead back up their own chain are read again at every level.
    let mut read = 0;
    while let Some((bookmark, depth, nested)) = stack.pop() {
        read += 1;
        if read > LIMIT {
            break;
        }
        let title = bookmark.title().unwrap_or_default().trim().to_string();
        // A destination of its own first, then the one its action carries:
        // most bookmarks have the first, and a bookmark written as a GoTo
        // action has only the second.
        let action = bookmark.action();
        let place = bookmark.destination().or_else(|| {
            action
                .as_ref()?
                .as_local_destination_action()?
                .destination()
                .ok()
        });
        // Where on its page, too: a paper puts a dozen subsections on one
        // page, and a bookmark that only knew the page would send every one
        // of them to its top.
        // Placed once that page's space is known: see `spots`.
        let (page, spot) = place
            .and_then(|place| Some((Some(place.page_index().ok()? as usize + 1), spot_of(&place))))
            .unwrap_or((None, None));
        let titled = !title.is_empty();
        if titled {
            headings.push(Heading {
                title,
                depth,
                page,
                offset: 0.0,
                spot,
            });
            spots.push(spot);
        }
        // Only children, never siblings: `iter_direct_children` already walks
        // the sibling chain under a node, so following a sibling here as well
        // is how every entry but the first of its level gets listed twice.
        if nested + 1 < DEPTH {
            let children: Vec<_> = bookmark.iter_direct_children().collect();
            let below = depth + usize::from(titled);
            for child in children.into_iter().rev() {
                stack.push((child, below, nested + 1));
            }
        }
    }
    // An entry with no page of its own, such as a "Part I" that only groups
    // chapters, leads to the first entry under it that has one. It is greyed
    // out only if none of them has a page, because only then is its section
    // missing from the file.
    // A page past the last, which pdfium answers for a destination written
    // as a page number, is not one to lead to.
    let pages = document.pages().len() as usize;
    for at in (0..headings.len()).rev() {
        if headings[at].page.is_some() {
            continue;
        }
        let depth = headings[at].depth;
        let first = headings[at + 1..]
            .iter()
            .take_while(|below| below.depth > depth)
            .position(|below| below.page.is_some_and(|page| (1..=pages).contains(&page)));
        if let Some(first) = first.map(|first| at + 1 + first) {
            headings[at].page = headings[first].page;
            headings[at].spot = headings[first].spot;
            spots[at] = spots[first];
        }
    }
    (headings, spots)
}

/// What tells the widgets of one field apart from the rest (`Spot::field`):
/// a hash of the field's name, or 0 for none.
pub fn field_named(name: Option<&str>) -> u64 {
    use std::hash::{Hash, Hasher};
    name.filter(|name| !name.is_empty()).map_or(0, |name| {
        let mut hasher = std::hash::DefaultHasher::new();
        name.hash(&mut hasher);
        hasher.finish()
    })
}

#[cfg(test)]
mod tests {
    /// Some files say that Computer Modern's upright letters are as heavy as
    /// its bold ones, and the headings are still in bold.
    #[test]
    fn a_wrong_weight_does_not_hide_the_bold_fonts() {
        use crate::render::Set;
        let page = |fonts: &[(&str, usize)]| {
            let (mut set, mut named) = (Vec::new(), Vec::new());
            for &(font, letters) in fonts {
                let flags = super::font_flags(font, 0, 744);
                let bold = super::font_flags(font, 0, 0) & Set::BOLD != 0;
                let how = Set {
                    size: 10.0,
                    base: 0.0,
                    flags,
                };
                set.extend(std::iter::repeat_n(how, letters));
                named.extend(std::iter::repeat_n(bold, letters));
            }
            super::unbolden(&mut set, &named);
            let bold = |at: usize| set[at].is(Set::BOLD);
            (bold(0), bold(set.len() - 1))
        };
        assert_eq!(page(&[("CMR10", 90), ("ABCDEF+CMB10", 10)]), (false, true));
        assert_eq!(page(&[("CMR10", 90), ("CMBX12", 10)]), (false, true));
        assert_eq!(page(&[("CMR10", 10), ("CMBX12", 90)]), (false, false));
    }

    /// A character that comes in two halves is one, and half of one is none.
    #[test]
    fn two_halves_are_one_character() {
        let mut high = None;
        let read: Vec<char> = [0x41, 0xd835, 0xdc5b, 0xd835, 0x42, 0xdc5b, 0x43]
            .into_iter()
            .filter_map(|value| super::whole(value, &mut high))
            .collect();
        assert_eq!(read, ['A', '\u{1d45b}', 'B', 'C']);
    }

    #[test]
    fn a_font_for_code_is_not_known_by_its_maker() {
        use crate::render::Set;
        let mono = |name: &str| super::font_flags(name, 0, 400) & Set::MONO != 0;
        assert!(!mono("ABCDEF+MonotypeCorsiva"));
        assert!(mono("AndaleMono") && mono("ABCDEF+DejaVuSansMono"));
    }

    /// A line selected is that line alone, although its font says its letters
    /// reach far over and under it.
    #[test]
    fn a_letters_cell_is_no_taller_than_its_line() {
        let document = crate::render::open(&crate::fixture::tall_font_pdf()).unwrap();
        let text = document.text_of(0);
        let said: String = text.chars.iter().collect();
        let from = said.find("The second").expect("the second line");
        let quads = text.quads(from, from + "The second of three lines".len());
        assert_eq!(quads.len(), 1);
        assert!((10.0..14.0).contains(&quads[0].height), "{quads:?}");
        assert_eq!(
            crate::markup::quote_under(&text, &quads),
            "The second of three lines"
        );
    }

    use super::{agreed_first_number, readable_date};

    /// **A heading that only groups others leads to the first of them that
    /// is in the document**, and not to one past the last page.
    #[test]
    fn a_grouping_heading_leads_to_a_page_the_document_has() {
        use lopdf::Object;
        let mut file = lopdf::Document::load(crate::fixture::untitled_outline_pdf()).unwrap();
        let title = |dict: &lopdf::Dictionary, of: &[u8]| {
            dict.get(b"Title").and_then(Object::as_str).ok() == Some(of)
        };
        for dict in (file.objects.values_mut()).filter_map(|object| object.as_dict_mut().ok()) {
            if title(dict, b"Book") {
                dict.remove(b"Dest");
            } else if title(dict, b"One") {
                dict.set(
                    "Dest",
                    vec![Object::Integer(8), Object::Name(b"Fit".to_vec())],
                );
            }
        }
        let path =
            std::env::temp_dir().join(format!("moonowl-grouping-{}.pdf", std::process::id()));
        file.save(&path).unwrap();
        let outline = crate::render::open(path.to_str().unwrap())
            .unwrap()
            .outline();
        assert_eq!(outline[0].title, "Book");
        assert_eq!(outline[0].page, Some(3), "{outline:?}");
    }

    /// **What is read by index is what a loaded page says**: the size turned
    /// and cropped, and the label. Opening reads both without loading a page.
    #[test]
    fn a_page_read_by_index_is_the_page_loaded() {
        use crate::render::PageSource;
        let paths = [
            crate::fixture::turned_pdf(0),
            crate::fixture::turned_pdf(90),
            crate::fixture::turned_pdf(180),
            crate::fixture::turned_pdf(270),
            crate::fixture::links_pdf(),
            crate::fixture::contents_pdf(),
        ];
        for path in paths {
            let document = super::Document::open(&path).expect("opens");
            let labels = document.labels();
            let _library = super::library();
            let pdfium = super::pdfium().expect("pdfium");
            let loaded = pdfium.load_pdf_from_file(&path, None).expect("loads");
            let mut said = Vec::new();
            for (index, page) in loaded.pages().iter().enumerate() {
                let size = document.size_of(index);
                assert_eq!(
                    (size.width, size.height),
                    (page.width().value as f64, page.height().value as f64),
                    "{path}, page {index}"
                );
                said.push(page.label().unwrap_or_default().to_string());
            }
            if said.iter().any(|label| !label.is_empty()) {
                assert_eq!(labels, said, "{path}");
            }
        }
    }

    /// **A heading is placed on its page once that page has been loaded**,
    /// not at open: until then it is at the page's top and cannot be placed,
    /// and reading the page's links is enough to place it.
    #[test]
    fn a_heading_is_placed_when_its_page_is_loaded() {
        use crate::render::PageSource;
        let document = super::Document::open(&crate::fixture::contents_pdf()).expect("opens");
        let heading = document
            .outline()
            .into_iter()
            .find(|heading| heading.title == "Under a section")
            .expect("the heading");
        let (page, spot) = (heading.page.expect("a page"), heading.spot.expect("a spot"));
        assert_eq!(heading.offset, 0.0, "not placed at open");
        assert_eq!(document.place(page, spot), None, "and not placeable");
        document.links_of(page - 1);
        let placed = document.place(page, spot).expect("placed once loaded");
        assert!((placed - 392.0 / 792.0).abs() < 1e-3, "{placed}");
        let again = document
            .outline()
            .into_iter()
            .find(|h| h.title == heading.title);
        assert_eq!(
            again.map(|h| h.offset),
            Some(placed),
            "and the outline says so"
        );
        // A reopen of the same file takes the spaces over without loading.
        let reopened = super::Document::open(&crate::fixture::contents_pdf()).expect("opens");
        assert_eq!(reopened.place(page, spot), None);
        reopened.learn_spaces(&document.spaces());
        assert_eq!(reopened.place(page, spot), Some(placed));
    }

    #[test]
    fn a_number_the_sample_agrees_on_names_the_first_page() {
        // An offprint: pages 0, 5, 10 and 18 printed 407, 412, 417 and 425,
        // with the year in the running head of each.
        let offprint = vec![
            (0, vec![2011, 407]),
            (5, vec![2011, 412]),
            (10, vec![2011, 417]),
            (18, vec![2011, 425]),
        ];
        assert_eq!(agreed_first_number(&offprint, 19), Some(407));
        // The year alone agrees on nothing, because the offset moves.
        let heads = vec![(0, vec![2011]), (5, vec![2011]), (10, vec![2011])];
        assert_eq!(agreed_first_number(&heads, 19), None);
        // Numbered 1 to n on the paper: the file's own silence again.
        let plain = vec![(0, vec![1]), (5, vec![6]), (10, vec![11])];
        assert_eq!(agreed_first_number(&plain, 19), None);
        // A preprint: an unnumbered title page, then 1 — the title page is 0.
        let preprint = vec![(0, vec![]), (5, vec![5]), (10, vec![10]), (18, vec![18])];
        assert_eq!(agreed_first_number(&preprint, 19), Some(0));
        // Front matter, then a body that starts at 1: the first page would
        // come out below 0, so nothing is said.
        let book = vec![(0, vec![]), (5, vec![2]), (10, vec![7]), (15, vec![12])];
        assert_eq!(agreed_first_number(&book, 19), None);
        // Two pages agreeing is a coincidence, not a numbering.
        let thin = vec![(0, vec![407]), (5, vec![412]), (10, vec![]), (18, vec![])];
        assert_eq!(agreed_first_number(&thin, 19), None);
        // Numbers at the very top of the range agree, and are not a page
        // numbering: adding the page count to them overflowed.
        let huge = usize::MAX - 2;
        let crafted = vec![(0, vec![huge]), (1, vec![huge + 1]), (2, vec![huge + 2])];
        assert_eq!(agreed_first_number(&crafted, 19), None);
    }

    #[test]
    fn a_date_that_is_not_ascii_is_passed_through_rather_than_panicking() {
        assert_eq!(readable_date("D:2024０131120000"), "D:2024０131120000");
        assert_eq!(readable_date("D:20240131é0"), "31 January 2024");
        assert_eq!(readable_date("D:20240131120000"), "31 January 2024, 12:00");
    }

    /// **A date that says its zone is shown on the reader's own clock**,
    /// as the marks show theirs, and a day that does not exist is not a
    /// date.
    #[test]
    fn a_date_with_a_zone_is_shown_on_the_readers_clock() {
        use chrono::{Local, TimeZone, Utc};
        let local = Utc
            .with_ymd_and_hms(2024, 1, 31, 23, 30, 0)
            .unwrap()
            .with_timezone(&Local);
        assert_eq!(
            readable_date("D:20240131233000Z"),
            local.format("%-d %B %Y, %H:%M").to_string()
        );
        assert_eq!(readable_date("D:20240231120000"), "D:20240231120000");
        assert_eq!(readable_date("D:2024"), "D:2024");
    }
}
