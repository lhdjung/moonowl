//! One page, drawn by the renderer and handed to Vello as a texture.
//!
//! The lifecycle has three moments — the renderer came up, the renderer went
//! away, draw yourself — and a fourth question, `requires_redraw`, which says
//! whether the document has to keep painting on this widget's account. A page
//! is not an animation, so it says no, and a document sitting still costs no
//! frames.
//!
//! The component key is the page and which document it is — not its size, its
//! view, its colours or the draft of the document, all of which are drawn in
//! place over the old texture (see `ensure`, and `Viewer::opened`). A change to
//! the key is a new node and a fresh render. What the key buys is that the old
//! texture is given back by Blitz, between frames, where it is safe; a widget
//! replacing its own texture cannot do that (see below).

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use anyrender::{PaintScene, RenderContext, Scene};
use blitz_dom::node::ComputedStyles;
use blitz_dom::Widget;
use dioxus_native::DeviceHandle;
use peniko::kurbo::{Affine, Rect};
use peniko::{Blob, Fill, ImageAlphaType, ImageBrush, ImageData, ImageFormat, ImageSampler};

use blitz_traits::shell::ShellProvider;

use crate::gpu::{PageTexture, Recolorer};
use crate::layout::{Crop, View, MAX_PIXELS, WHOLE_MOST};

/// The longest side a page is drawn at when there is no device to ask: wgpu's
/// default `max_texture_dimension_2d`. With a device, [`PageWidget::max_side`]
/// asks it, because an adapter that offers less than this would refuse the
/// texture, and a refused texture is a panic that takes the window.
const MAX_SIDE: f64 = 8192.0;
use crate::palette::Palette;
use crate::recolor::Region;
use crate::render::{Bitmap, PageSource, Rendered};
use crate::stats;

/// What a page has painted *into* it rather than drawn over it.
///
/// **Two things here are the colour of the page rather than a rectangle on top
/// of it.** A link, because a tinted box blended into the ink below is at the
/// mercy of the compositor and a dropped blend is a solid band across the line.
/// A selected passage, because a translucent rectangle leaves the words the
/// colour they were printed in — it says *something is selected here* rather
/// than *these words are selected*.
///
/// **In fractions of the page's box**, the one space both ends agree about: a
/// texture is drawn at the box's size times the density, held under a ceiling
/// and frozen mid-pinch, and a fraction survives all three.
/// What is under a mark's words, as [`Ramped::marking`] paints it: a
/// mark's colour, or `None` for the page's own paper.
pub type Ground = Option<Inked>;

/// A mark's colour, and whether it is a highlight, which lies under the
/// words, rather than a line or a box, which does not. The two are shown in
/// different colours: see [`crate::palette::Palette::style_on_page`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Inked {
    pub colour: crate::recolor::Rgb,
    pub highlight: bool,
}

impl Inked {
    pub fn new(style: crate::markup::Style, colour: crate::recolor::Rgb) -> Self {
        Inked {
            colour,
            highlight: style == crate::markup::Style::Highlight,
        }
    }

    /// The mark in style `style` and colour `colour`, if `colour` is one.
    pub fn read(style: crate::markup::Style, colour: &str) -> Ground {
        crate::palette::read_colour(colour).map(|colour| Inked::new(style, colour))
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ramped {
    /// Left, top, right, bottom. The document's own links.
    pub links: Vec<[f32; 4]>,
    /// The same, for what the reader has swept over.
    pub selection: Vec<[f32; 4]>,
    /// **A highlight on its way into the file**, in the colour it was
    /// chosen in. Writing it is a rewrite, a reopen and a redraw — half a
    /// second on a paper — and the passage would go back to plain for all
    /// of it. Painted here it is on the page the frame the swatch is pressed,
    /// and it stays in the texture until the next draft's pixels, which
    /// carry the real one, replace them: see [`PageWidget::ensure`].
    ///
    /// Each is *from* a colour *to* a colour, `None` being plain page: a mark
    /// going in is from nothing, one on its way *out* is painted back to plain
    /// page over the mark pdfium drew until the redraw without it, and one
    /// changing colour is from the old to the new. A mark already in the
    /// file is from its colour to its colour: see [`Palette::on_page`].
    pub marking: Vec<([f32; 4], Ground, Ground)>,
    /// The reading line, if it is on this page: a band under the line being
    /// read, in a colour halfway between the paper and the selection's.
    /// See `Viewer::step_reading_line`.
    pub band: Option<[f32; 4]>,
    /// What of the page is inside the window, in the same fractions: what a
    /// detail widget draws. Nothing (all zeros) is none of it. See
    /// [`PageWidget::detail`].
    pub shown: [f32; 4],
}

/// Part of a page, in device pixels of the whole page's box at `of` — what a
/// detail widget draws, and where.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Part {
    left: u32,
    top: u32,
    right: u32,
    bottom: u32,
    of: (u32, u32),
}

impl Part {
    fn size(&self) -> (u32, u32) {
        (self.right - self.left, self.bottom - self.top)
    }

    /// A rectangle in fractions of the whole page, as fractions of this part.
    fn within(&self, area: [f32; 4]) -> [f32; 4] {
        let (across, down) = (self.of.0 as f32, self.of.1 as f32);
        let (width, height) = self.size();
        [
            (area[0] * across - self.left as f32) / width as f32,
            (area[1] * down - self.top as f32) / height as f32,
            (area[2] * across - self.left as f32) / width as f32,
            (area[3] * down - self.top as f32) / height as f32,
        ]
    }

    /// Whether this part, drawn for a box this size, has all of `shown` in it.
    fn covers(&self, shown: [f32; 4], width: u32, height: u32) -> bool {
        let (across, down) = (width as f32, height as f32);
        self.of == (width, height)
            && (shown[0] * across).floor() >= self.left as f32
            && (shown[1] * down).floor() >= self.top as f32
            && (shown[2] * across).ceil() <= self.right as f32
            && (shown[3] * down).ceil() <= self.bottom as f32
    }

    /// What is on screen of a page whose box is `width`×`height` device
    /// pixels, and a margin round it so that a short scroll stays sharp —
    /// more down than across, because down is where reading goes. The margin
    /// goes before the part is more than [`MAX_PIXELS`]; what is on screen
    /// never does, short of a side wgpu will not make.
    fn around(max_side: f64, shown: [f32; 4], width: u32, height: u32) -> Option<Part> {
        let axis = |from: f32, to: f32, room: u32, margin: f64| {
            let (from, to, room) = (
                from as f64 * room as f64,
                to as f64 * room as f64,
                room as f64,
            );
            let length = ((to - from) * (1.0 + 2.0 * margin))
                .min(max_side - 2.0)
                .min(room);
            let start = ((from + to - length) / 2.0).clamp(0.0, room - length);
            (
                start.floor() as u32,
                ((start + length).ceil() as u32).min(room as u32),
            )
        };
        if shown[2] <= shown[0] || shown[3] <= shown[1] {
            return None;
        }
        let part = |across: f64, down: f64| {
            let (left, right) = axis(shown[0], shown[2], width, across);
            let (top, bottom) = axis(shown[1], shown[3], height, down);
            Part {
                left,
                top,
                right,
                bottom,
                of: (width, height),
            }
        };
        let wide = part(0.1, 0.25);
        let (w, h) = wide.size();
        let part = if w as f64 * h as f64 > MAX_PIXELS {
            part(0.0, 0.0)
        } else {
            wide
        };
        let (w, h) = part.size();
        (w > 0 && h > 0).then_some(part)
    }
}

/// What every page needs to know and none of them owns: which theme is on, and
/// what it has to paint into itself.
///
/// A widget is handed to Blitz once, by a write-once attribute, so it cannot be
/// given new props the way a component can. This is the shared cell the app
/// writes and every mounted page reads on its next paint — which is the frame
/// the theme change causes anyway.
#[derive(Clone)]
pub struct Chosen {
    theme: Rc<Cell<Palette>>,
    /// The document as it stands. **Here rather than in the page's key**, so
    /// that a mark written into the file — a reload of the same document —
    /// redraws each mounted page in place, the old texture staying on screen
    /// until the new one lands. In the key, a reload would be a fresh widget
    /// with nothing to show for as long as pdfium took: every page would go
    /// blank and come back, once per highlight.
    document: Rc<RefCell<Arc<dyn PageSource>>>,
    /// What each mounted page has to paint into itself, by page index.
    ///
    /// A shared cell for the reason the theme is one: a widget is handed to
    /// Blitz once and cannot be given new props, and a selection changes on
    /// every frame of a drag — putting it in the component's key would redraw
    /// the page from pdfium for every pixel the pointer moves.
    ramped: Rc<RefCell<HashMap<usize, Ramped>>>,
    /// Whether a zoom gesture is under way, in which case a page keeps the
    /// texture it has and is stretched to whatever size the layout is asking
    /// for this frame. See [`Chosen::holding`].
    holding: Rc<Cell<bool>>,
    /// The page the reader is on, zero-based, which the render thread draws
    /// nearest to first. Shared with that thread, hence atomic.
    middle: Arc<AtomicUsize>,
    /// The pages on screen with the document as it stands: each page's index,
    /// and whether it is the widget that draws the page whole (`false`) or
    /// its detail (`true`). Emptied when another document is shown. See
    /// [`Chosen::landed`].
    landed: Rc<RefCell<HashSet<(usize, bool)>>>,
    /// Where to send news each time a page lands, while the reader waits
    /// for one to. See [`Chosen::tell_landing`].
    told: Rc<RefCell<Option<(crate::emit::Post, crate::emit::Event)>>>,
}

impl PartialEq for Chosen {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.theme, &other.theme)
    }
}

impl Chosen {
    pub fn new(theme: Palette) -> Self {
        Chosen {
            theme: Rc::new(Cell::new(theme)),
            document: Rc::new(RefCell::new(crate::render::nothing())),
            ramped: Rc::new(RefCell::new(HashMap::new())),
            holding: Rc::new(Cell::new(false)),
            middle: Arc::new(AtomicUsize::new(0)),
            landed: Rc::new(RefCell::new(HashSet::new())),
            told: Rc::new(RefCell::new(None)),
        }
    }

    /// What every mounted page has to paint into itself, all of it at once.
    ///
    /// The whole map rather than an entry, because the caller has the whole
    /// answer — it is building the pages — and because replacing it is what
    /// keeps this from growing by a page for every page ever scrolled past.
    pub fn place(&self, ramped: HashMap<usize, Ramped>) {
        *self.ramped.borrow_mut() = ramped;
    }

    pub fn ramped(&self, index: usize) -> Ramped {
        self.ramped
            .borrow()
            .get(&index)
            .cloned()
            .unwrap_or_default()
    }

    pub fn get(&self) -> Palette {
        self.theme.get()
    }

    /// The document every page draws from, replaced on open and on reload.
    pub fn show(&self, document: Arc<dyn PageSource>) {
        let mut shown = self.document.borrow_mut();
        if !Arc::ptr_eq(&shown, &document) {
            self.landed.borrow_mut().clear();
        }
        *shown = document;
    }

    /// Whether page `index` is on screen as the document now stands, both
    /// drawn whole and in detail. The reader takes what it shows over a page
    /// while a change is written (a drawing) off once it is.
    pub fn landed(&self, index: usize) -> bool {
        let landed = self.landed.borrow();
        landed.contains(&(index, false)) && landed.contains(&(index, true))
    }

    /// Send `event` to `post` each time a page lands, until this is called
    /// with `None`.
    pub fn tell_landing(&self, told: Option<(crate::emit::Post, crate::emit::Event)>) {
        *self.told.borrow_mut() = told;
    }

    /// Page `index` is on screen as the document now stands, drawn whole
    /// (`detail` false) or in detail.
    pub fn land(&self, index: usize, detail: bool) {
        if !self.landed.borrow_mut().insert((index, detail)) || !self.landed(index) {
            return;
        }
        if let Some((post, event)) = self.told.borrow().as_ref() {
            post.send(crate::emit::News {
                event: event.clone(),
                target: None,
            });
        }
    }

    pub fn document(&self) -> Arc<dyn PageSource> {
        self.document.borrow().clone()
    }

    pub fn set(&self, theme: Palette) {
        self.theme.set(theme);
    }

    /// **A pinch is not a hundred zoom steps to be drawn one at a time.**
    ///
    /// A trackpad sends a magnification event a frame, each changing the size
    /// every page is laid out at. Redrawing on each asks pdfium for a page sixty
    /// times a second — and because a texture registered on one frame must not
    /// be drawn until the next (see `fresh`), every one of those frames paints
    /// nothing, so the document goes blank until the fingers stop.
    ///
    /// While this is on, a page keeps the texture it has and is stretched to the
    /// box the layout asks for: the words grow under the fingers, a little soft,
    /// and come back sharp when the gesture settles. The frozen size is in the
    /// component key too, so nothing is re-keyed on the way.
    pub fn holding(&self) -> bool {
        self.holding.get()
    }

    pub fn hold(&self, holding: bool) {
        self.holding.set(holding);
    }

    /// The page the reader is on, zero-based: what the render thread draws
    /// outwards from. See [`render_thread`].
    pub fn set_middle(&self, index: usize) {
        self.middle.store(index, Ordering::Relaxed);
    }
}

/// A page's texture is replaced in place, and the old one goes
/// [`RETIRES_IN`] frames later.
///
/// A widget outlives its texture, so a page is never blank while pdfium draws
/// it again after a mark is written in, a zoom settles or the theme changes. A
/// new draft of the same document at the same size is drawn *into* the texture
/// already registered ([`Recolorer::repaint`]), and nothing on the GPU changes
/// hands at all. A new size is a new texture, registered on one frame and drawn
/// from the next (see `fresh`), with the old texture painted, stretched, until
/// then — and then retired: unregistered by the widget itself a couple of
/// frames on, once no scene in flight can still be naming it. Unregistering in
/// the frame that registered its replacement would panic Vello ("tried to draw
/// an invalid empty image"); a frame or two later, it is a hash-map removal.
///
/// The theme is not in the key either: a page in the wrong colours is redrawn
/// in place at the same size, like a new draft.
pub struct PageWidget {
    index: usize,
    /// How the page is turned and how much of it is drawn, as the component
    /// last said. It is not in the component's key: a turn or a trim draws the
    /// page again into this widget, and until it arrives the old texture is
    /// shown, turned to match. Re-keying every page at once would blank them
    /// all, and is the collision `fresh` describes.
    view: Rc<Cell<View>>,
    /// The view the texture was drawn under.
    drawn_view: View,
    chosen: Chosen,
    /// Whether the selection and the links are painted into this page.
    ///
    /// Off for a thumbnail: the ramp is fractions of the page *as the reader
    /// has it*, turned and trimmed, and a thumbnail is the whole page — so
    /// the selection and the link tint landed somewhere else on it, and only
    /// on the pages the document happened to have mounted.
    plain: bool,
    /// The links a plain page tints all the same, in fractions of the part
    /// of the page it shows. The link preview has them; a thumbnail does not.
    own_links: Option<Rc<RefCell<Vec<[f32; 4]>>>>,
    /// See [`PageWidget::paint_into`].
    own: Option<Ramped>,
    /// Whether this widget draws only what is on screen of the page, at the
    /// page's full size, over the whole page drawn at [`MAX_PIXELS`]. It does
    /// so only for a page larger than [`WHOLE_MOST`]. See
    /// [`PageWidget::detail`].
    detail: bool,
    /// The part of the page the texture holds; `None` is all of it.
    part: Option<Part>,
    /// How a widget asks for another frame. The `fresh` dance below needs the
    /// frame after the one that registered the texture, and
    /// `requires_redraw()` cannot ask for it: `is_animating()` is read at the
    /// start of a frame, before the paint that would set the flag. So the
    /// widget asks the shell directly, which is what the shell provider is
    /// for.
    shell: Option<Arc<dyn ShellProvider>>,
    device: Option<DeviceHandle>,
    recolorer: Option<Rc<Recolorer>>,
    texture: Option<PageTexture>,
    /// The document the texture was drawn from. See [`Chosen::show`]: a
    /// texture from another draft is shown, stretched if need be, while this
    /// draft is drawn.
    drawn_from: Option<Arc<dyn PageSource>>,
    /// The links tinted into the texture. A page is often drawn before its
    /// links have been read, and links that arrive later need a redraw.
    drawn_links: Vec<[f32; 4]>,
    /// Textures replaced and not yet released, each with the frames left
    /// before it is, and the part it holds. See the note above the struct.
    retired: Vec<(PageTexture, u8, Option<Part>, View)>,
    /// Whether the texture was registered during the frame being painted.
    ///
    /// Registering a texture and drawing it in the same frame works until
    /// something else is unregistered in that frame too — which is what happens
    /// when every page is replaced at once. The new texture's override is
    /// missing at submit and Vello panics with "tried to draw an invalid empty
    /// image", from a stack naming neither cause.
    ///
    /// So a page is registered on one frame and drawn from the next.
    /// `requires_redraw` asks for that frame and then stops: a page is not an
    /// animation, but a page that has just arrived is one frame's worth of one.
    ///
    /// **And that only moves the collision a frame along.** The frame where
    /// every page is replaced at once is the whole of the problem. A viewer
    /// laid out at a default viewport and corrected on mount would cause it on
    /// every launch, so `Reader` sizes it from the window before the first
    /// frame. **Anything that re-keys every page at once brings this back.**
    fresh: bool,
    /// The same page, for a renderer that is not wgpu. See [`Software`].
    software: Option<Software>,
    /// A render of this page on its way from the render thread. See
    /// [`PageWidget::draw_on_thread`].
    pending: Option<Pending>,
    /// The draft the render thread said no to. Remembered, because the answer
    /// to a page that will not draw is a blank page and not a page asked for
    /// again on every frame the last attempt requested — and remembered *by
    /// draft*, because the next one may well draw.
    failed: Option<Arc<dyn PageSource>>,
}

/// How many frames a replaced texture is kept before it is unregistered:
/// the frame that registered its replacement and drew it instead, the frame
/// that first drew the replacement, and one more for a scene still in
/// flight. See the note above [`PageWidget`].
const RETIRES_IN: u8 = 3;

/// A page being drawn on the render thread, and how to tell it not to bother.
struct Pending {
    width: u32,
    height: u32,
    part: Option<Part>,
    view: View,
    document: Arc<dyn PageSource>,
    done: Receiver<Result<Rendered, String>>,
    cancelled: Arc<AtomicBool>,
}

impl Pending {
    fn is(
        &self,
        width: u32,
        height: u32,
        part: Option<Part>,
        view: View,
        document: &Arc<dyn PageSource>,
    ) -> bool {
        self.width == width
            && self.height == height
            && self.part == part
            && self.view == view
            && Arc::ptr_eq(&self.document, document)
    }
}

type Job = Box<dyn FnOnce() + Send>;

/// A render waiting its turn: which page, and where the reader is in the
/// window that asked for it, read when the turn comes rather than when it
/// was asked.
struct Queued {
    index: usize,
    middle: Arc<AtomicUsize>,
    /// A detail waits behind every whole page: a page coming into view blank
    /// is worse than one on screen a little soft.
    detail: bool,
    job: Job,
}

impl Queued {
    fn distance(&self) -> (bool, usize) {
        (
            self.detail,
            self.index.abs_diff(self.middle.load(Ordering::Relaxed)),
        )
    }
}

/// Hand a render to the one thread that draws pages.
///
/// One thread rather than a pool, because every render takes the process's
/// pdfium lock and a second thread would only queue on it. **Nearest the
/// reader first**, rather than in the order the pages were mounted: the
/// mounting window starts above the viewport, so after a jump the first page
/// mounted is one nobody can see, and in mounting order the page on screen
/// would wait behind it.
///
/// Warning: nothing in `cargo test` reaches this thread. The harness has no
/// device, so its pages go through `ensure_software`, which draws synchronously
/// — the pending/cancel/redraw dance below is checked only by running the app.
fn render_thread(index: usize, middle: Arc<AtomicUsize>, detail: bool, job: Job) {
    static QUEUE: OnceLock<Arc<(Mutex<Vec<Queued>>, Condvar)>> = OnceLock::new();
    let queue = QUEUE.get_or_init(|| {
        let queue = Arc::new((Mutex::new(Vec::<Queued>::new()), Condvar::new()));
        let serving = Arc::clone(&queue);
        std::thread::Builder::new()
            .name("render".into())
            .spawn(move || loop {
                let job = {
                    let (jobs, ready) = &*serving;
                    let mut jobs = jobs.lock().unwrap_or_else(|e| e.into_inner());
                    while jobs.is_empty() {
                        jobs = ready.wait(jobs).unwrap_or_else(|e| e.into_inner());
                    }
                    let nearest = (0..jobs.len())
                        .min_by_key(|&at| jobs[at].distance())
                        .unwrap_or(0);
                    jobs.swap_remove(nearest).job
                };
                // One page that panics is one page not drawn. Uncaught, it
                // would take the thread and every page after it for the rest
                // of the process.
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
            })
            .expect("a render thread");
        queue
    });
    let (jobs, ready) = &**queue;
    jobs.lock().unwrap_or_else(|e| e.into_inner()).push(Queued {
        index,
        middle,
        detail,
        job,
    });
    ready.notify_one();
}

/// Drops a page's pixels on a thread of their own. Giving 50MB of drawn
/// pixels back to the system takes about 2ms on an M3 Mac, and up to 6ms,
/// which is a third of a frame on the thread that paints.
fn let_go(pixels: impl Send + 'static) {
    type Dropped = Box<dyn Send>;
    static BIN: OnceLock<std::sync::mpsc::Sender<Dropped>> = OnceLock::new();
    let bin = BIN.get_or_init(|| {
        let (sender, dropped) = channel::<Dropped>();
        std::thread::Builder::new()
            .name("let go".into())
            .spawn(move || dropped.into_iter().for_each(drop))
            .expect("a thread to let pixels go on");
        sender
    });
    let _ = bin.send(Box::new(pixels));
}

/// A page drawn for a renderer with no GPU behind it.
///
/// Two things want this. The harness builds its scene for `vello_cpu`, where
/// `renderer_specific_context()` has no `DeviceHandle` and every page would
/// otherwise come out blank — a screenshot test passing because it photographed
/// nothing. And `vello_cpu` is the fallback for hardware Vello's compute path
/// will not run on, where a reader whose pages are the one thing it cannot draw
/// is not a fallback.
///
/// It costs a copy the GPU path does not pay: a `peniko::ImageData` owns its
/// bytes and the recolouring reference works in RGBA, so the page is swizzled
/// and recoloured into a buffer of its own, one per mounted page.
struct Software {
    image: ImageData,
    width: u32,
    height: u32,
    /// What `PageTexture::wears` answers on the other path.
    theme: Palette,
    /// And what `drawn_from` answers.
    document: Arc<dyn PageSource>,
    /// And what `drawn_view` answers.
    view: View,
    /// The page with its links tinted and nothing selected on it, kept so that
    /// a selection can be taken up again without going back to pdfium.
    ///
    /// **The same allocation as `image` until something is selected**, which is
    /// what an `Arc` is for: while there is no selection the two point at one
    /// buffer and this costs a word, and a selection makes the second copy that
    /// the ramp is written into. The GPU path keeps only what is under the
    /// runs, because there a copy of the page is 25MB of texture.
    plain: Arc<crate::render::Pixels>,
    /// And what `drawn_links` answers.
    links: Vec<[f32; 4]>,
    /// What is painted through the selection ramp on top of it.
    selected: Vec<([f32; 4], crate::recolor::End, crate::recolor::End)>,
    /// The copy the selection is painted into, kept so that the next change
    /// of the selection paints into it again rather than into a new one.
    painted: Option<Arc<crate::render::Pixels>>,
}

impl PageWidget {
    /// The page with nothing painted into it: a thumbnail. See
    /// [`PageWidget::plain`].
    pub fn plain(mut self) -> Self {
        self.plain = true;
        self
    }

    /// A plain page that tints these links, which its owner keeps up to
    /// date. See [`PageWidget::own_links`].
    pub fn with_links(mut self, links: Rc<RefCell<Vec<[f32; 4]>>>) -> Self {
        self.own_links = Some(links);
        self
    }

    /// **Only what is on screen, at the page's full size**, laid over the
    /// page drawn whole. A page is drawn whole up to [`WHOLE_MOST`], and past
    /// that — fit width on a large display, any real zoom — it is drawn at
    /// [`MAX_PIXELS`] and stretched and soft. This widget draws nothing until
    /// then, and from then on the part of the page in the window and a
    /// margin, at the pixels the box has: sharp at any zoom, and as much
    /// memory as the window, not the page. Scrolled past its part, it keeps it until the next one lands,
    /// and the page drawn whole shows at the edges meanwhile.
    ///
    /// Not a page to the counters: it is the same page, and [`stats::MOUNTED`]
    /// counts pages.
    pub fn detail(mut self) -> Self {
        stats::sub(&stats::MOUNTED, 1);
        self.detail = true;
        self
    }

    /// Say that this page is on screen as the document now stands, if what
    /// it shows was `drawn` from it. A thumbnail says nothing. See
    /// [`Chosen::landed`].
    fn land(&self, drawn: Option<&Arc<dyn PageSource>>) {
        if !self.plain && drawn.is_some_and(|drawn| Arc::ptr_eq(drawn, &self.chosen.document())) {
            self.chosen.land(self.index, self.detail);
        }
    }

    /// The view this part of the page is drawn under: a tighter crop, which
    /// the renderer already draws as a window onto the page drawn whole.
    fn view_for(&self, part: Option<Part>) -> View {
        let view = self.view.get();
        let Some(part) = part else {
            return view;
        };
        let crop = view.crop.unwrap_or(Crop {
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
        });
        let (across, down) = (part.of.0 as f64, part.of.1 as f64);
        View {
            crop: Some(Crop {
                x: crop.x + part.left as f64 / across * crop.width,
                y: crop.y + part.top as f64 / down * crop.height,
                width: (part.right - part.left) as f64 / across * crop.width,
                height: (part.bottom - part.top) as f64 / down * crop.height,
            }),
            ..view
        }
    }

    /// The part a detail widget wants drawn now, or `None` for nothing: the
    /// page is drawn whole at full size already, or none of it is on screen.
    /// What is drawn, or on its way, is kept while it covers the window.
    fn wanted(&self, width: u32, height: u32) -> Option<Part> {
        let drawn = self
            .part
            .filter(|_| self.texture.is_some() || self.software.is_some());
        // Under a pinch, stretched like the page under it. See
        // [`Chosen::holding`].
        if self.chosen.holding() {
            return drawn;
        }
        let max_side = self.max_side();
        if Self::drawn_size(max_side, width, height) == (width, height) {
            return None;
        }
        let shown = self.chosen.ramped(self.index).shown;
        let coming = self.pending.as_ref().and_then(|pending| pending.part);
        coming
            .into_iter()
            .chain(drawn)
            .find(|part| part.covers(shown, width, height))
            .or_else(|| Part::around(max_side, shown, width, height))
    }

    /// Where a drawing `drawn_width`×`drawn_height` of `part` of the page
    /// goes in a box `width`×`height`: stretched over the part's place in it,
    /// which is the whole box for the whole page.
    fn placing(
        part: Option<Part>,
        width: u32,
        height: u32,
        drawn_width: u32,
        drawn_height: u32,
    ) -> Affine {
        let (left, top, across, down) = match part {
            None => (0.0, 0.0, width as f64, height as f64),
            Some(part) => {
                // `of` is the box the part was cut from, which under a pinch
                // is not this one.
                let along = width as f64 / part.of.0 as f64;
                let below = height as f64 / part.of.1 as f64;
                let (w, h) = part.size();
                (
                    part.left as f64 * along,
                    part.top as f64 * below,
                    w as f64 * along,
                    h as f64 * below,
                )
            }
        };
        Affine::translate((left, top))
            * Affine::scale_non_uniform(across / drawn_width as f64, down / drawn_height as f64)
    }

    /// Where a drawing made under `drawn_view` goes in a box `width`×`height`.
    /// A whole page drawn before a turn is turned to match, so that the page
    /// keeps its pixels until the turned drawing arrives. A part drawn before
    /// a turn is not drawn at all, because the whole page under it shows the
    /// same place.
    fn placing_from(
        &self,
        drawn_view: View,
        part: Option<Part>,
        width: u32,
        height: u32,
        drawn_width: u32,
        drawn_height: u32,
    ) -> Option<Affine> {
        let turn = (self.view.get().rotation + 360 - drawn_view.rotation % 360) % 360;
        if turn == 0 {
            return Some(Self::placing(
                part,
                width,
                height,
                drawn_width,
                drawn_height,
            ));
        }
        if part.is_some() {
            return None;
        }
        let (width, height) = (width as f64, height as f64);
        let (across, down) = if turn.is_multiple_of(180) {
            (width, height)
        } else {
            (height, width)
        };
        Some(
            Affine::translate((width / 2.0, height / 2.0))
                * Affine::rotate(f64::from(turn).to_radians())
                * Affine::scale_non_uniform(
                    across / drawn_width as f64,
                    down / drawn_height as f64,
                )
                * Affine::translate((-(drawn_width as f64) / 2.0, -(drawn_height as f64) / 2.0)),
        )
    }

    /// Nothing wanted of a detail widget: whatever it holds goes.
    fn let_go(&mut self) {
        if let Some(pending) = self.pending.take() {
            pending.cancelled.store(true, Ordering::Relaxed);
        }
        if let Some(texture) = self.texture.take() {
            self.retired
                .push((texture, RETIRES_IN, self.part, self.drawn_view));
        }
        if let Some(page) = self.software.take() {
            stats::sub(
                &stats::RESIDENT,
                (page.width as u64) * (page.height as u64) * 4,
            );
            let_go(page);
        }
        self.fresh = false;
        self.drawn_from = None;
    }

    pub fn new(
        index: usize,
        view: Rc<Cell<View>>,
        chosen: Chosen,
        shell: Option<Arc<dyn ShellProvider>>,
    ) -> Self {
        stats::add(&stats::MOUNTED, 1);
        let drawn_view = view.get();
        PageWidget {
            index,
            view,
            drawn_view,
            chosen,
            plain: false,
            own_links: None,
            own: None,
            detail: false,
            part: None,
            shell,
            device: None,
            recolorer: None,
            texture: None,
            drawn_from: None,
            drawn_links: Vec::new(),
            retired: Vec::new(),
            fresh: false,
            software: None,
            pending: None,
            failed: None,
        }
    }

    /// Paint these into the page rather than what the reader has placed on
    /// it, which in the text view is placed on the text.
    pub fn paint_into(&mut self, own: Ramped) {
        self.own = Some(own);
    }

    /// The theme the page is drawn in. See [`Palette::as_text`] for the text
    /// view's.
    fn theme(&self) -> Palette {
        match self.own {
            Some(_) => self.chosen.get().as_text(),
            None => self.chosen.get(),
        }
    }

    /// Ask the render thread for this page at this size. It answers through
    /// the channel and then asks the shell for a frame, which is the frame
    /// [`PageWidget::ensure`] uploads on.
    fn draw_on_thread(&self, width: u32, height: u32, part: Option<Part>) -> Pending {
        let (sender, done) = channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let cancelled_yet = Arc::clone(&cancelled);
        let document = self.chosen.document();
        let drawn_from = Arc::clone(&document);
        let (index, view, shell) = (self.index, self.view_for(part), self.shell.clone());
        let middle = Arc::clone(&self.chosen.middle);
        render_thread(
            index,
            middle,
            self.detail,
            Box::new(move || {
                // Scrolled past before its turn came: nothing to draw for.
                if cancelled_yet.load(Ordering::Relaxed) {
                    return;
                }
                let answer = document.render_owned(index, width, height, view);
                if sender.send(answer).is_ok() {
                    if let Some(shell) = shell {
                        shell.request_redraw();
                    }
                }
            }),
        );
        Pending {
            width,
            height,
            part,
            view: self.view.get(),
            document: drawn_from,
            done,
            cancelled,
        }
    }

    /// The longest side the device will make a texture with. [`MAX_SIDE`]
    /// without a device, which is the CPU path and the harness.
    fn max_side(&self) -> f64 {
        self.device.as_ref().map_or(MAX_SIDE, |device| {
            f64::from(device.device.limits().max_texture_dimension_2d)
        })
    }

    /// How many pixels this page is drawn at: what the layout asked for, up
    /// to [`WHOLE_MOST`], and past that held at [`MAX_PIXELS`]. A page drawn
    /// at more pixels than the screen can show is bytes nobody reads, and at
    /// high zoom on a large page it is a great many of them.
    ///
    /// **And neither side past `max_side`**: the area says nothing about a
    /// receipt or a web page saved as one sheet, and a texture wgpu will not
    /// make is a validation error, which is a panic.
    fn drawn_size(max_side: f64, width: u32, height: u32) -> (u32, u32) {
        let pixels = width as f64 * height as f64;
        let ceiling = if pixels <= WHOLE_MOST {
            1.0
        } else {
            (MAX_PIXELS / pixels).sqrt()
        };
        let shrink = ceiling.min(max_side / width.max(height) as f64);
        if shrink >= 1.0 {
            return (width.max(1), height.max(1));
        }
        (
            ((width as f64 * shrink).round() as u32).max(1),
            ((height as f64 * shrink).round() as u32).max(1),
        )
    }

    /// The links on this page, as regions of the drawn page.
    ///
    /// **Links are tinted only where the page is recoloured.** A theme with
    /// `recolor = false` leaves the page exactly as printed, links included.
    /// Tinting them anyway would make "Off leaves every page exactly as it was
    /// printed" untrue of Moonowl Light.
    fn links(&self, theme: &Palette, width: u32, height: u32, part: Option<Part>) -> Vec<Region> {
        let paper = theme.background;
        self.link_areas(theme, part)
            .iter()
            .map(|area| Region {
                area: [
                    area[0] * width as f32,
                    area[1] * height as f32,
                    area[2] * width as f32,
                    area[3] * height as f32,
                ],
                ink: crate::recolor::end(theme.link),
                paper: crate::recolor::end(paper),
                colour_is_ink: true,
            })
            .collect()
    }

    /// The areas [`PageWidget::links`] tints, in fractions of `part`.
    fn link_areas(&self, theme: &Palette, part: Option<Part>) -> Vec<[f32; 4]> {
        if !theme.recolor {
            return Vec::new();
        }
        self.ramped(part).links
    }

    /// What is painted into this page, in fractions of `part` of it. See
    /// [`PageWidget::plain`].
    fn ramped(&self, part: Option<Part>) -> Ramped {
        if self.plain {
            return Ramped {
                links: self
                    .own_links
                    .as_ref()
                    .map(|links| links.borrow().clone())
                    .unwrap_or_default(),
                ..Ramped::default()
            };
        }
        let ramped = match &self.own {
            Some(own) => own.clone(),
            None => self.chosen.ramped(self.index),
        };
        let Some(part) = part else {
            return ramped;
        };
        Ramped {
            links: ramped.links.iter().map(|&area| part.within(area)).collect(),
            selection: ramped
                .selection
                .iter()
                .map(|&area| part.within(area))
                .collect(),
            marking: ramped
                .marking
                .iter()
                .map(|&(area, from, to)| (part.within(area), from, to))
                .collect(),
            band: ramped.band.map(|area| part.within(area)),
            ..ramped
        }
    }

    /// The two colours a selection is painted between: the page's paper as
    /// shown to the theme's selection area, its ink as shown to the selected
    /// text. See `regions.wgsl`.
    ///
    /// **Solved, as [`PageWidget::mark_ramp`] is**, not named. Named ends
    /// would run from black to white, and a recoloured page is neither:
    /// Solarized Light's selected words would come out at 2.6:1 on their
    /// ground where the theme asks for 8.8:1, and most other themes would lose
    /// half of theirs.
    fn selection_ramp(theme: &Palette) -> (crate::recolor::End, crate::recolor::End) {
        let (paper, ink) = Self::shown(theme);
        Self::through(paper, ink, theme.selection_area, theme.selection_text)
    }

    /// The paper and the ink as this page shows them.
    fn shown(theme: &Palette) -> (crate::recolor::Rgb, crate::recolor::Rgb) {
        if theme.recolor {
            (theme.background, theme.text)
        } else {
            ([255; 3], [0; 3])
        }
    }

    /// A highlight's ramp: the ground the colour comes out as on this page,
    /// under words in whichever of the page's ink and paper reads on it. See
    /// [`Palette::marked`] and [`Ramped::marking`].
    ///
    /// **The ends are solved for, not named.** A ramp runs from what black
    /// becomes to what white becomes, and a recoloured page's paper is not
    /// white: named ends would put a dark theme's paper a sixth of the way to
    /// the ink, and the stand-in would be a paler blue than the mark that
    /// replaces it. So the line is drawn through the two points that matter —
    /// the paper as shown to the ground, the ink as shown to the ink — and read
    /// off at either end, **unclamped**: on a dark theme it runs past a byte (a
    /// blue ground's red end is below nothing), and clamped there it would miss
    /// the ground by a third. Only the pixel is clamped. See
    /// [`crate::recolor::End`].
    ///
    /// `from` and `to` are the mark's colour before and after, `None` being
    /// the page's own paper: from nothing is a highlight going in, to nothing
    /// one being taken out, and both one changing colour.
    fn mark_ramp(
        theme: &Palette,
        from: Ground,
        to: Ground,
    ) -> (crate::recolor::End, crate::recolor::End) {
        let (paper, ink) = Self::shown(theme);
        // What is under the run now — pdfium's mark as recoloured — and what
        // it is to become: the mark lifted off the ink, so a mark already in
        // the file is a run of its own, from its colour to its colour.
        let now = from.map_or(paper, |c| theme.drawn(c.colour));
        let (then, words) = to.map_or((paper, ink), |c| Self::shown_mark(theme, c));
        Self::through(now, ink, then, words)
    }

    /// A mark as the page shows it, and the words on it: a highlight lifted
    /// off the ink ([`Palette::marked`]), and a line or a box in its own
    /// colour over words left as they are.
    fn shown_mark(theme: &Palette, mark: Inked) -> (crate::recolor::Rgb, crate::recolor::Rgb) {
        if mark.highlight {
            theme.marked(mark.colour)
        } else {
            (theme.line_on_page(mark.colour), Self::shown(theme).1)
        }
    }

    /// The ramp that takes `paper` as shown to `paper_to` and `ink` as shown
    /// to `ink_to`, read off at black and white. See [`PageWidget::mark_ramp`].
    fn through(
        paper: crate::recolor::Rgb,
        ink: crate::recolor::Rgb,
        paper_to: crate::recolor::Rgb,
        ink_to: crate::recolor::Rgb,
    ) -> (crate::recolor::End, crate::recolor::End) {
        // Where a pixel of this colour sits on a ramp: `Tables::new`'s own
        // arithmetic, white point and all.
        let along = |c: crate::recolor::Rgb| {
            let level = (c[0] as u32 * 77 + c[1] as u32 * 151 + c[2] as u32 * 28 + 128) >> 8;
            (level as f32 * 255.0 / crate::recolor::WHITE_POINT as f32)
                .round()
                .min(255.0)
                / 255.0
        };
        let (on_paper, on_ink) = (along(paper), along(ink));
        if (on_ink - on_paper).abs() < 0.05 {
            return (crate::recolor::end(ink_to), crate::recolor::end(paper_to));
        }
        let end = |t: f32| -> crate::recolor::End {
            std::array::from_fn(|c| {
                let slope = (ink_to[c] as f32 - paper_to[c] as f32) / (on_ink - on_paper);
                paper_to[c] as f32 + slope * (t - on_paper)
            })
        };
        (end(0.0), end(1.0))
    }

    /// Everything ramped over the page, each with its two colours: the
    /// highlights on their way, then the selection, which wins where the two
    /// meet.
    fn runs(
        &self,
        theme: &Palette,
        part: Option<Part>,
    ) -> Vec<([f32; 4], crate::recolor::End, crate::recolor::End)> {
        let ramped = self.ramped(part);
        let (ink, paper) = Self::selection_ramp(theme);
        // First, so that a selection or a mark on the same line is painted
        // over it.
        let band = ramped.band.map(|area| {
            let (paper, ink) = Self::shown(theme);
            let ground = crate::palette::mix(paper, theme.selection_area, 0.5);
            let (ink, paper) = Self::through(paper, ink, ground, ink);
            (area, ink, paper)
        });
        let marks = ramped
            .marking
            .iter()
            // A mark pdfium drew as it is to be shown needs no run.
            .filter(|&&(_, from, to)| {
                from != to
                    || from.is_none_or(|c| {
                        Self::shown_mark(theme, c) != (theme.drawn(c.colour), Self::shown(theme).1)
                    })
            })
            .map(|&(area, from, to)| {
                let (ink, paper) = Self::mark_ramp(theme, from, to);
                (area, ink, paper)
            });
        band.into_iter()
            .chain(marks)
            .chain(ramped.selection.iter().map(|&area| (area, ink, paper)))
            .collect()
    }

    /// The same two questions, answered on the CPU. See [`Software`].
    ///
    /// The one difference that matters is where the theme goes on: there is no
    /// pass to re-run over a copy already uploaded, so a theme change is a
    /// re-render here. That is what makes this path a fallback rather than a
    /// design.
    fn ensure_software(&mut self, width: u32, height: u32, part: Option<Part>) -> Option<()> {
        let theme = self.theme();
        let document = self.chosen.document();
        // Asked here as [`PageWidget::ensure`] asks it, or a page pdfium
        // refused would go back to pdfium, under its one lock, on every frame.
        if self
            .failed
            .as_ref()
            .is_some_and(|failed| Arc::ptr_eq(failed, &document))
        {
            return None;
        }
        if let Some(page) = self.software.as_ref() {
            if page.theme == theme
                && Arc::ptr_eq(&page.document, &document)
                && page.view == self.view.get()
                && same_links(&page.links, &self.link_areas(&theme, self.part))
                && (self.chosen.holding()
                    || (page.width == width && page.height == height && self.part == part))
            {
                let selection = self.runs(&theme, self.part);
                if page.selected != selection {
                    self.paint_selection_software(selection);
                }
                return Some(());
            }
        }

        // Into a buffer of the page's own, and recoloured after pdfium's lock
        // is let go of: copied out of `render` instead, the page existed twice.
        let view = self.view_for(part);
        let mut pixels = match document.render_owned(self.index, width, height, view) {
            Ok(drawn) => drawn.bgra,
            // The draft's failure, remembered as the GPU path remembers it,
            // or the page is asked of pdfium again on every frame.
            Err(err) => return self.refused(err, document),
        };
        // BGRA as pdfium wrote it, in RGBA order because that is what the
        // reference ramp reads — the swizzle the GPU path gets for free by
        // uploading as `Bgra8Unorm`.
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        let links = self.links(&theme, width, height, part);
        let drawn = crate::recolor::under(&pixels, width, height, &links);
        if theme.recolor {
            crate::recolor::recolor_cpu(
                &mut pixels,
                theme.text,
                theme.background,
                theme.keep_colour,
            );
        }
        crate::recolor::duotone_under(&mut pixels, &drawn, width, height, &links);

        if let Some(old) = self.software.take() {
            stats::sub(
                &stats::RESIDENT,
                (old.width as u64) * (old.height as u64) * 4,
            );
            let_go(old);
        }
        stats::add(&stats::DRAWN, 1);
        stats::add(&stats::RESIDENT, (width as u64) * (height as u64) * 4);
        let pixels = Arc::new(pixels);
        self.software = Some(Software {
            image: ImageData {
                data: Blob::new(pixels.clone()),
                format: ImageFormat::Rgba8,
                alpha_type: ImageAlphaType::AlphaPremultiplied,
                width,
                height,
            },
            width,
            height,
            theme,
            document,
            view: self.view.get(),
            plain: pixels,
            links: self.link_areas(&theme, part),
            selected: Vec::new(),
            painted: None,
        });
        self.part = part;
        let selection = self.runs(&theme, part);
        if !selection.is_empty() {
            self.paint_selection_software(selection);
        }
        Some(())
    }

    /// The selection ramp over the page the CPU path has already drawn, and off
    /// again — from the copy kept beside it. See [`Software::plain`].
    fn paint_selection_software(
        &mut self,
        runs: Vec<([f32; 4], crate::recolor::End, crate::recolor::End)>,
    ) {
        let Some(page) = self.software.as_mut() else {
            return;
        };
        let (width, height) = (page.width, page.height);
        let regions: Vec<Region> = runs
            .iter()
            .map(|&(area, ink, paper)| Region {
                area: [
                    (area[0] * width as f32).floor(),
                    (area[1] * height as f32).floor(),
                    (area[2] * width as f32).ceil(),
                    (area[3] * height as f32).ceil(),
                ],
                ink,
                paper,
                colour_is_ink: false,
            })
            .collect();
        // The image on screen lets go of the copy first, so that it can be
        // painted into again if nothing else holds it.
        page.image.data = Blob::new(page.plain.clone());
        let painted = page.painted.take().and_then(Arc::into_inner);
        // Nothing selected is the page as it was drawn, which is the buffer
        // already in hand — no copy at all rather than a second identical page.
        // See [`Software::plain`].
        let data = if regions.is_empty() {
            if let Some(painted) = painted {
                let_go(painted);
            }
            Blob::new(page.plain.clone())
        } else {
            // Not a `Vec`: see `Pixels`.
            let mut pixels =
                painted.unwrap_or_else(|| crate::render::Pixels::zeroed(page.plain.len()));
            pixels.copy_from_slice(&page.plain);
            crate::recolor::duotone_cpu(&mut pixels, width, height, &regions);
            let pixels = Arc::new(pixels);
            page.painted = Some(pixels.clone());
            Blob::new(pixels)
        };
        page.image = ImageData {
            data,
            format: ImageFormat::Rgba8,
            alpha_type: ImageAlphaType::AlphaPremultiplied,
            width,
            height,
        };
        page.selected = runs;
    }

    /// The page would not draw — and what that means depends on the document.
    ///
    /// **A document let go of for a write refuses every page, and none of them
    /// has failed**: it is the same page a moment later, when the write lands.
    /// Remembered as a failure it would stay blank for the rest of the draft,
    /// so instead the pixels in hand are kept — stretched to whatever size is
    /// asked for, exactly as they are through a zoom gesture — and the page is
    /// asked again on the next frame. See [`crate::render::PageSource::released`].
    fn refused(&mut self, err: String, document: Arc<dyn PageSource>) -> Option<()> {
        if document.released() {
            return (self.texture.is_some() || self.software.is_some()).then_some(());
        }
        eprintln!("{err}");
        self.failed = Some(document);
        None
    }

    /// Draw the page if it is not already drawn at this size, and put the
    /// theme on it if it is not already wearing it.
    fn ensure(
        &mut self,
        ctx: &mut dyn RenderContext,
        width: u32,
        height: u32,
        part: Option<Part>,
    ) -> Option<()> {
        let document = self.chosen.document();
        // A failure is the draft's, not the page's: a new draft of the same
        // document keeps this widget, and gets another go.
        if self
            .failed
            .as_ref()
            .is_some_and(|failed| Arc::ptr_eq(failed, &document))
        {
            return None;
        }
        let theme = self.theme();
        let recolorer = Rc::clone(self.recolorer.as_ref()?);
        let same_draft = self
            .drawn_from
            .as_ref()
            .is_some_and(|drawn| Arc::ptr_eq(drawn, &document));
        let view = self.view.get();

        if let Some(texture) = self.texture.as_ref() {
            // A page that matches both the size and the theme is the page
            // already on the screen.
            //
            // …except under a zoom gesture, where the size is the one thing
            // deliberately allowed to differ: the texture is kept and
            // stretched rather than redrawn. See [`Chosen::holding`]. The
            // theme is still asked, because a theme changed mid-gesture is a
            // page that is the wrong colour rather than the wrong sharpness.
            if texture.wears(&theme)
                && same_draft
                && self.drawn_view == view
                && same_links(&self.drawn_links, &self.link_areas(&theme, self.part))
                && (self.chosen.holding() || (texture.is(width, height) && self.part == part))
            {
                // The selection is the one thing that moves without the page
                // being redrawn, and it is asked here rather than in the key
                // for exactly that reason.
                let selection = self.runs(&theme, self.part);
                let texture = self.texture.as_mut()?;
                recolorer.select(texture, &selection);
                // A draw still out for another size — a zoom that went and
                // came back — is not wanted, and left alone it would sit in
                // pdfium's queue ahead of every page that is.
                if let Some(pending) = self.pending.take() {
                    if pending.is(width, height, part, view, &document) {
                        self.pending = Some(pending);
                    } else {
                        pending.cancelled.store(true, Ordering::Relaxed);
                    }
                }
                return Some(());
            }
        }

        // **Drawn off the thread that paints.** pdfium takes 10-80ms on a scan
        // or a page of figures, and drawing inside `paint` would be that long a
        // stall in the frame — three pages mounted on a fast scroll would be a
        // quarter of a second in one. So the page is drawn on the render thread
        // and this frame draws what it has: the old texture stretched, if there
        // is one, or nothing. The thread asks for a frame when it is done, and
        // that frame uploads.
        // Under a pinch, a page with nothing to stretch yet keeps the draw it
        // has out at whatever size it was asked at: the box moves every frame,
        // and re-asking per frame is a blank page for the whole gesture and a
        // render thread that never catches up. What arrives is stretched like
        // any other, and the settled size is asked for when the hold ends.
        let (rendered, drawn_part, drawn_view) = match self.pending.take() {
            Some(pending)
                if pending.is(width, height, part, view, &document)
                    || (self.chosen.holding()
                        && pending.view == view
                        && Arc::ptr_eq(&pending.document, &document)) =>
            {
                match pending.done.try_recv() {
                    Ok(Ok(rendered)) => (rendered, pending.part, pending.view),
                    Ok(Err(err)) => {
                        return self.refused(err, document);
                    }
                    Err(TryRecvError::Empty) => {
                        self.pending = Some(pending);
                        return Some(());
                    }
                    Err(TryRecvError::Disconnected) => {
                        return self.refused(
                            "the page was drawn by a thread that went away".into(),
                            document,
                        );
                    }
                }
            }
            stale => {
                // Asked at another size — a zoom that settled — so that one
                // is told not to bother and this size is asked for.
                if let Some(stale) = stale {
                    stale.cancelled.store(true, Ordering::Relaxed);
                }
                // **Not while the document is let go of for a write.** The
                // draw would fail at once and ask for a frame, in which the
                // next page's would — the window and the render thread
                // turning at frame rate for the write's half second. The
                // reopen after it renders the window, and this asks then.
                if document.released() {
                    return self.texture.is_some().then_some(());
                }
                self.pending = Some(self.draw_on_thread(width, height, part));
                return Some(());
            }
        };
        let bitmap = Bitmap {
            width: rendered.width,
            height: rendered.height,
            bgra: &rendered.bgra,
            drew_in: rendered.drew_in,
        };
        // At the bitmap's size, which under a pinch is not the box's.
        let links = self.links(&theme, rendered.width, rendered.height, drawn_part);
        stats::add(&stats::DRAWN, 1);
        match self.texture.as_mut() {
            // The same size: drawn into the texture on screen, which changes
            // nothing the renderer holds and costs no frame.
            Some(texture) if texture.is(rendered.width, rendered.height) => {
                recolorer.repaint(texture, &bitmap, &theme, &links);
            }
            // A new size is a new texture, and the old one is shown for the
            // frame the new one cannot be, then released.
            _ => {
                let texture = recolorer.upload(ctx, &bitmap, &theme, &links)?;
                stats::add(&stats::RESIDENT, texture.bytes());
                if let Some(old) = self.texture.replace(texture) {
                    self.retired
                        .push((old, RETIRES_IN, self.part, self.drawn_view));
                }
                self.fresh = true;
                // And a frame to draw it in.
                if let Some(shell) = &self.shell {
                    shell.request_redraw();
                }
            }
        }
        let_go(rendered);
        self.drawn_from = Some(document);
        self.drawn_links = self.link_areas(&theme, drawn_part);
        self.part = drawn_part;
        self.drawn_view = drawn_view;
        let selection = self.runs(&theme, drawn_part);
        if !selection.is_empty() {
            let texture = self.texture.as_mut()?;
            recolorer.select(texture, &selection);
        }
        Some(())
    }
}

/// Whether two sets of link areas are the same links. The areas are
/// fractions of the page's box, worked out again at every zoom, so they are
/// compared to well under a pixel rather than exactly.
fn same_links(a: &[[f32; 4]], b: &[[f32; 4]]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(a, b)| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-4))
}

/// Part of a drawn page, in fractions of it, and where it goes in the
/// widget's box, in device pixels. The text view shows a page's figures and
/// symbols this way, all of them out of one drawing of the page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cut {
    pub from: Rect,
    pub to: Rect,
    /// How far it is turned to the right there, in degrees.
    pub turned: u32,
}

/// Paint `fill`, which draws the whole page into a box `width`×`height`
/// under the transform it is given: once in its place, or once for each of
/// the `cuts`, with only that part of it showing.
fn cut_out(
    scene: &mut Scene,
    cuts: Option<&[Cut]>,
    (width, height): (u32, u32),
    fill: impl Fn(&mut Scene, Affine),
) {
    let Some(cuts) = cuts else {
        return fill(scene, Affine::IDENTITY);
    };
    let (width, height) = (f64::from(width), f64::from(height));
    for cut in cuts {
        // Its middle goes to the middle of its place, and is turned there.
        let from = Affine::scale_non_uniform(width, height).transform_rect_bbox(cut.from);
        let (wide, tall) = match cut.turned % 180 {
            0 => (cut.to.width(), cut.to.height()),
            _ => (cut.to.height(), cut.to.width()),
        };
        scene.push_clip_layer(Affine::IDENTITY, &cut.to);
        fill(
            scene,
            Affine::translate(cut.to.center().to_vec2())
                * Affine::rotate(f64::from(cut.turned).to_radians())
                * Affine::scale_non_uniform(
                    wide / from.width().max(0.01),
                    tall / from.height().max(0.01),
                )
                * Affine::translate(-from.center().to_vec2()),
        );
        scene.pop_layer();
    }
}

impl Widget for PageWidget {
    /// The renderer came up. Anything held from before it did belongs to a
    /// renderer that no longer exists — `WindowRenderer::suspend` drains every
    /// registered texture, and an id that outlives that is what Vello reports
    /// as "tried to draw an invalid empty image", from inside the next frame's
    /// atlas upload rather than from the call that orphaned it.
    fn can_create_surfaces(&mut self, render_ctx: &mut dyn RenderContext) {
        if let Some(texture) = self.texture.take() {
            stats::sub(&stats::RESIDENT, texture.bytes());
        }
        for (texture, _, _, _) in self.retired.drain(..) {
            stats::sub(&stats::RESIDENT, texture.bytes());
        }
        // The pipelines are *not* forgotten here: `destroy_surfaces` did that
        // when the renderer went, and `paint` comes through here for every
        // page mounted after startup, so forgetting them here would rebuild
        // two shader modules and two compute pipelines per page scrolled into
        // view.
        // No device means this is not wgpu — a headless test or the CPU
        // fallback — and the page is drawn into a `peniko::ImageData` instead.
        // See [`Software`].
        if let Some(device) = render_ctx
            .renderer_specific_context()
            .and_then(|ctx| ctx.downcast::<DeviceHandle>().ok())
        {
            self.recolorer = Some(Recolorer::shared(&device));
            self.device = Some(*device);
        }
    }

    /// The renderer is going away, and with it every resource registered
    /// against it. Whatever is kept across this moment is a texture belonging
    /// to a renderer that no longer exists — which is not a blank page but a
    /// dead one: "tried to draw an invalid empty image".
    fn destroy_surfaces(&mut self) {
        if let Some(texture) = self.texture.take() {
            stats::sub(&stats::RESIDENT, texture.bytes());
        }
        for (texture, _, _, _) in self.retired.drain(..) {
            stats::sub(&stats::RESIDENT, texture.bytes());
        }
        if let Some(page) = self.software.take() {
            stats::sub(
                &stats::RESIDENT,
                (page.width as u64) * (page.height as u64) * 4,
            );
            let_go(page);
        }
        if let Some(device) = self.device.take() {
            Recolorer::forget(&device);
        }
        self.recolorer = None;
    }

    /// A page is not an animation — except for the single frame between
    /// registering its texture and drawing it. See `fresh`.
    fn requires_redraw(&self) -> bool {
        self.fresh || !self.retired.is_empty()
    }

    fn paint(
        &mut self,
        render_ctx: &mut dyn RenderContext,
        _styles: &ComputedStyles,
        width: u32,
        height: u32,
        _scale: f64,
    ) -> Scene {
        self.paint_page(render_ctx, width, height, None)
    }
}

impl PageWidget {
    /// Draw the page for a box `width`×`height`, in device pixels, and show
    /// all of it there, or only these `cuts` of it, each in its own place.
    pub fn paint_page(
        &mut self,
        render_ctx: &mut dyn RenderContext,
        width: u32,
        height: u32,
        cuts: Option<&[Cut]>,
    ) -> Scene {
        let mut scene = Scene::new();
        if self.device.is_none() && self.software.is_none() {
            // `complete_resume` calls this for every widget in the document
            // when the renderer comes up; a page mounted later is caught here.
            self.can_create_surfaces(render_ctx);
        }
        // `width` and `height` arrive in *device* pixels — blitz-paint takes
        // them off the content box, which is already scaled — and `scale` is
        // passed alongside for whatever wants to know. Multiplying by it again
        // draws every page at twice the size it is shown at.
        // Textures replaced earlier, released once no scene in flight can
        // still name them. Before `ensure`, so that a release and a
        // registration never share a frame.
        for (_, left, _, _) in &mut self.retired {
            *left = left.saturating_sub(1);
        }
        let mut retired = std::mem::take(&mut self.retired);
        retired.retain(|(texture, left, _, _)| {
            if *left > 0 {
                return true;
            }
            render_ctx.unregister_resource(texture.id());
            stats::sub(&stats::RESIDENT, texture.bytes());
            false
        });
        self.retired = retired;

        let part = if self.detail {
            match self.wanted(width, height) {
                Some(part) => Some(part),
                None => {
                    self.let_go();
                    // Nothing in detail: the page drawn whole is all of it.
                    self.chosen.land(self.index, true);
                    return scene;
                }
            }
        } else {
            None
        };
        let (drawn_width, drawn_height) = part.map_or_else(
            || Self::drawn_size(self.max_side(), width, height),
            |part| part.size(),
        );

        // No device means no wgpu behind the scene being built — a headless
        // test, or the CPU fallback. Everything below the size is the same
        // question asked of a `peniko::ImageData` instead of a texture, and
        // none of the frame-ordering dance applies: there is nothing to
        // register, so there is nothing to register too early.
        if self.device.is_none() {
            if self
                .ensure_software(drawn_width, drawn_height, part)
                .is_none()
            {
                return scene;
            }
            self.land(self.software.as_ref().map(|page| &page.document));
            let Some(page) = self.software.as_ref() else {
                return scene;
            };
            let Some(placing) =
                self.placing_from(page.view, self.part, width, height, page.width, page.height)
            else {
                return scene;
            };
            cut_out(&mut scene, cuts, (width, height), |scene, moved| {
                scene.fill(
                    Fill::NonZero,
                    moved,
                    ImageBrush {
                        image: &page.image,
                        sampler: ImageSampler::default(),
                    },
                    Some(placing),
                    &placing.transform_rect_bbox(Rect::new(
                        0.0,
                        0.0,
                        page.width as f64,
                        page.height as f64,
                    )),
                )
            });
            return scene;
        }

        if self
            .ensure(render_ctx, drawn_width, drawn_height, part)
            .is_none()
        {
            return scene;
        }
        // A texture registered during this frame must not be drawn during it.
        // See `fresh` on the struct: this is the frame that registers, and
        // `requires_redraw` asks for the one that draws. What is drawn instead
        // is the texture being replaced, if there is one — stretched to the
        // box, which is what the zoom gesture has been showing all along.
        let (texture, part, drawn_view) = if self.fresh {
            self.fresh = false;
            match self.retired.last() {
                Some((old, _, part, view)) => (old, *part, *view),
                None => return scene,
            }
        } else {
            self.land(self.drawn_from.as_ref());
            match self.texture.as_ref() {
                Some(texture) => (texture, self.part, self.drawn_view),
                None => return scene,
            }
        };

        // A page drawn at a different size from its box — held under the
        // ceiling, or frozen for the length of a zoom gesture — is scaled to
        // fill it. Everything else lands at 1:1.
        //
        // **The scale goes in the scene transform, not the brush transform.**
        // `fill` in `anyrender_vello_hybrid` has two arms and the one for a
        // `PaintRef::Resource` ignores `brush_transform` completely: it takes
        // the shape's *origin*, draws the texture there at its own size, and
        // stops. Only the other arm reads it, which is why the software path
        // below is written the ordinary way and passes. So the destination
        // rectangle is the *texture's* and the scene transform stretches it,
        // which `draw_texture_rects` composes.
        //
        // Invisible until a page's texture is not the size of its box, and then
        // it is a page whose border grows under the reader's fingers while the
        // print inside stays where it was.
        let Some(placing) = self.placing_from(
            drawn_view,
            part,
            width,
            height,
            texture.width,
            texture.height,
        ) else {
            return scene;
        };
        // A page of the document, and not a thumbnail or a link's preview,
        // told only when a launch is being timed.
        if !self.plain && stats::TIMING_FROM.get().is_some() {
            stats::PAGE_SHOWN.store(true, Ordering::Relaxed);
        }
        cut_out(&mut scene, cuts, (width, height), |scene, moved| {
            scene.fill(
                Fill::NonZero,
                moved * placing,
                anyrender::PaintRef::Resource(ImageBrush {
                    image: texture.id(),
                    sampler: ImageSampler::default(),
                }),
                None,
                &Rect::from_origin_size((0.0, 0.0), (texture.width as f64, texture.height as f64)),
            )
        });
        scene
    }
}

impl Drop for PageWidget {
    fn drop(&mut self) {
        // A render still queued for a page nobody is looking at any more.
        if let Some(pending) = &self.pending {
            pending.cancelled.store(true, Ordering::Relaxed);
        }
        // Unmounting is where the memory actually goes back, so this is the
        // half of `mount()`/`OVERSCAN` that the accounting can see.
        if let Some(texture) = self.texture.take() {
            stats::sub(&stats::RESIDENT, texture.bytes());
        }
        for (texture, _, _, _) in self.retired.drain(..) {
            stats::sub(&stats::RESIDENT, texture.bytes());
        }
        if let Some(page) = self.software.take() {
            stats::sub(
                &stats::RESIDENT,
                (page.width as u64) * (page.height as u64) * 4,
            );
            let_go(page);
        }
        if !self.detail {
            stats::sub(&stats::MOUNTED, 1);
        }
    }
}

#[cfg(test)]
mod drawn {
    use super::*;

    #[test]
    fn a_long_thin_page_stays_a_texture_the_device_can_make() {
        let (width, height) = PageWidget::drawn_size(MAX_SIDE, 2800, 27451);
        assert!(height <= 8192 && width < 2800, "{width}x{height}");
        assert_eq!(PageWidget::drawn_size(MAX_SIDE, 1200, 1600), (1200, 1600));
        // A page a little past the ceiling is drawn whole at full size, and
        // one well past it at the ceiling.
        assert_eq!(PageWidget::drawn_size(MAX_SIDE, 3000, 4250), (3000, 4250));
        let (width, height) = PageWidget::drawn_size(MAX_SIDE, 4000, 5600);
        assert!((width as f64 * height as f64) <= MAX_PIXELS * 1.001);
        // A smaller device gets a smaller texture.
        let (_, height) = PageWidget::drawn_size(4096.0, 2800, 27451);
        assert!(height <= 4096, "{height}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// **A highlight on its way is the colour of the one that replaces it**,
    /// and one on its way out is the page it leaves.
    /// Its ramp is solved through the page's paper and ink as shown, on
    /// every shipped theme — dark ones included, where the ends lie past a
    /// byte and clamping them missed the ground by a third.
    #[test]
    fn a_stand_in_mark_is_the_colour_of_the_real_one() {
        for (_, source) in crate::theme::BUILT_IN.iter() {
            let theme: crate::theme::Theme = toml::from_str(source).expect("a shipped theme");
            let palette = crate::palette::resolve(&theme, false);
            let colour = [0x74, 0xc0, 0xfc];
            let (dark, light) = PageWidget::mark_ramp(
                &palette,
                None,
                Some(Inked::new(crate::markup::Style::Highlight, colour)),
            );
            let (paper, ink) = if palette.recolor {
                (palette.background, palette.text)
            } else {
                ([255; 3], [0; 3])
            };
            let mut pixels = vec![
                paper[0], paper[1], paper[2], 255, ink[0], ink[1], ink[2], 255,
            ];
            let region = Region {
                area: [0.0, 0.0, 2.0, 1.0],
                ink: dark,
                paper: light,
                colour_is_ink: false,
            };
            crate::recolor::duotone_cpu(&mut pixels, 2, 1, &[region]);
            let near = |a: &[u8], b: [u8; 3]| a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 2);
            assert!(
                near(&pixels[0..3], palette.on_page(colour)),
                "{}: the ground is {:?}, not {:?}",
                theme.name,
                &pixels[0..3],
                palette.on_page(colour)
            );
            let words = palette.marked(colour).1;
            assert!(
                near(&pixels[4..7], words),
                "{}: the ink is {:?}, not {:?}",
                theme.name,
                &pixels[4..7],
                words
            );
            // And back: the mark as pdfium drew it, painted off, is plain page.
            let ground = palette.drawn(colour);
            let (dark, light) = PageWidget::mark_ramp(
                &palette,
                Some(Inked::new(crate::markup::Style::Highlight, colour)),
                None,
            );
            let mut pixels = vec![
                ground[0], ground[1], ground[2], 255, ink[0], ink[1], ink[2], 255,
            ];
            let region = Region {
                area: [0.0, 0.0, 2.0, 1.0],
                ink: dark,
                paper: light,
                colour_is_ink: false,
            };
            crate::recolor::duotone_cpu(&mut pixels, 2, 1, &[region]);
            assert!(
                near(&pixels[0..3], paper) && near(&pixels[4..7], ink),
                "{}: taken off, {:?} is not the page",
                theme.name,
                pixels
            );
        }
    }

    /// **A selection is the theme's own two colours** on every shipped theme:
    /// the paper under it becomes the selection area and the ink the selected
    /// text, whatever the page was recoloured to.
    #[test]
    fn a_selection_is_the_colours_its_theme_names() {
        for (_, source) in crate::theme::BUILT_IN.iter() {
            let theme: crate::theme::Theme = toml::from_str(source).expect("a shipped theme");
            let palette = crate::palette::resolve(&theme, false);
            let (paper, ink) = PageWidget::shown(&palette);
            let (dark, light) = PageWidget::selection_ramp(&palette);
            let mut pixels = vec![
                paper[0], paper[1], paper[2], 255, ink[0], ink[1], ink[2], 255,
            ];
            let region = Region {
                area: [0.0, 0.0, 2.0, 1.0],
                ink: dark,
                paper: light,
                colour_is_ink: false,
            };
            crate::recolor::duotone_cpu(&mut pixels, 2, 1, &[region]);
            let near = |a: &[u8], b: [u8; 3]| a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 2);
            assert!(
                near(&pixels[0..3], palette.selection_area),
                "{}: the ground is {:?}, not {:?}",
                theme.name,
                &pixels[0..3],
                palette.selection_area
            );
            assert!(
                near(&pixels[4..7], palette.selection_text),
                "{}: the words are {:?}, not {:?}",
                theme.name,
                &pixels[4..7],
                palette.selection_text
            );
        }
    }
}
