//! The renderer, behind the one door it will always be behind.
//!
//! One trait — draw a page, ask how big it is, and later its text, its
//! outline, its links, its labels and its title — so that pdfium is a decision
//! that can be remade rather than a dependency spread through the viewer. It
//! is what would make `hayro` a swap rather than a rewrite.
//!
//! Each question was added when something asked, because a trait method with
//! no caller is a guess about what the caller will want, and every one but the
//! first two has a default answering "nothing" — a renderer that cannot say is
//! not a renderer this reader refuses to run over.

use std::sync::Arc;

use crate::layout::{Size, View};

/// One page's pixels, as pdfium hands them over: BGRA, top row first.
///
/// BGRA rather than RGBA on purpose: the swizzle is free on the GPU, the
/// texture being uploaded as `Bgra8Unorm` and read by the recolouring shader
/// anyway. On the CPU it was 1.6ms a page at 3.3 megapixels and 5.1ms at 10.1.
///
/// **Borrowed, not owned, and that is the whole point.** A page is 24MB, and
/// returning a `Vec` would mean three copies alive at once — pdfium's own
/// buffer, the `Vec` `as_raw_bytes()` copies it into, and the `to_vec()` on
/// top — allocated and freed per page. macOS's allocator does not hand large
/// freed blocks back, so they would stay as `MALLOC_LARGE (empty)`.
pub struct Bitmap<'a> {
    pub width: u32,
    pub height: u32,
    pub bgra: &'a [u8],
    /// What the renderer spent drawing it, in milliseconds.
    pub drew_in: f64,
}

/// How light a pixel of blue, green, red and alpha is.
pub(crate) fn shade([b, g, r, _]: &[u8; 4]) -> u8 {
    ((*r as u32 * 299 + *g as u32 * 587 + *b as u32 * 114) / 1000) as u8
}

/// A [`Bitmap`] with a buffer of its own. See [`PageSource::render_owned`].
pub struct Rendered {
    pub width: u32,
    pub height: u32,
    pub bgra: Pixels,
    pub drew_in: f64,
}

/// A page's pixels, in memory that goes back to the system when they are
/// dropped.
///
/// **Not a `Vec`, because of macOS.** Its allocator keeps a freed block the
/// size of a page as dirty memory that counts against the app, and asking it
/// to let go (`malloc_zone_pressure_relief`) frees nothing. Every page drawn
/// left one behind: after a page or two, 80 to 140MB of the app was pages
/// already on the GPU. So on Unix the pixels are mapped from the system for
/// themselves alone, and unmapped when dropped. The pages arrive zeroed,
/// which is what pdfium wants anyway, since it clears the bitmap itself.
/// On Windows a `Vec` already does this, since Windows hands a block this
/// large straight back.
pub struct Pixels {
    #[cfg(unix)]
    start: std::ptr::NonNull<u8>,
    #[cfg(unix)]
    len: usize,
    #[cfg(not(unix))]
    bytes: Vec<u8>,
}

// The mapping belongs to this value alone, as a `Vec`'s memory does.
#[cfg(unix)]
unsafe impl Send for Pixels {}
#[cfg(unix)]
unsafe impl Sync for Pixels {}

impl Pixels {
    /// `len` bytes, all zero.
    #[cfg(unix)]
    pub fn zeroed(len: usize) -> Pixels {
        if len == 0 {
            return Pixels {
                start: std::ptr::NonNull::dangling(),
                len,
            };
        }
        // SAFETY: a new private mapping, at an address the system chooses,
        // of memory nothing else refers to.
        let mapped = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANON,
                -1,
                0,
            )
        };
        match std::ptr::NonNull::new(mapped.cast::<u8>()) {
            Some(start) if mapped != libc::MAP_FAILED => Pixels { start, len },
            _ => std::alloc::handle_alloc_error(
                std::alloc::Layout::array::<u8>(len).expect("a page's size"),
            ),
        }
    }

    /// `len` bytes, all zero.
    #[cfg(not(unix))]
    pub fn zeroed(len: usize) -> Pixels {
        Pixels {
            bytes: vec![0; len],
        }
    }
}

#[cfg(unix)]
impl Drop for Pixels {
    fn drop(&mut self) {
        if self.len > 0 {
            // SAFETY: the mapping `zeroed` made, unmapped once.
            unsafe { libc::munmap(self.start.as_ptr().cast(), self.len) };
        }
    }
}

impl std::ops::Deref for Pixels {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        #[cfg(unix)]
        // SAFETY: `len` bytes mapped readable and writable, or none.
        return unsafe { std::slice::from_raw_parts(self.start.as_ptr(), self.len) };
        #[cfg(not(unix))]
        return &self.bytes;
    }
}

impl std::ops::DerefMut for Pixels {
    fn deref_mut(&mut self) -> &mut [u8] {
        #[cfg(unix)]
        // SAFETY: as in `deref`, and borrowed mutably through `self`.
        return unsafe { std::slice::from_raw_parts_mut(self.start.as_ptr(), self.len) };
        #[cfg(not(unix))]
        return &mut self.bytes;
    }
}

impl AsRef<[u8]> for Pixels {
    fn as_ref(&self) -> &[u8] {
        self
    }
}

/// One line of a document's own table of contents.
///
/// Flat, with a depth, rather than a tree of children, because what the
/// sidebar shows is a row, indented by its depth, that goes to a page. Nothing
/// above this ever asks an entry for its children, so the tree is flattened
/// where it is read rather than carried up to be flattened again.
///
/// `page` is one-based, and `None` for an entry whose destination the
/// document does not actually resolve — a broken outline is common enough
/// that it is a row you cannot click rather than a row that is not there.
#[derive(Clone, Debug, PartialEq)]
pub struct Heading {
    pub title: String,
    pub depth: usize,
    pub page: Option<usize>,
    /// How far down that page, as a fraction of its height, and 0 for the
    /// top — or for a page whose space is not yet known: see `spot`.
    pub offset: f64,
    /// Where on the page the heading points, in the page's own space, or
    /// `None` for the top. Kept beside `offset` because placing it needs the
    /// page's space, which only a loaded page can say: see
    /// [`PageSource::place`].
    pub spot: Option<Pin>,
}

/// Where on a page a destination points, in the page's own PDF space:
/// `/XYZ`'s left and top, or a fit's top. Placed on the page by
/// [`PageSource::place`] once the page's space is known.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Pin {
    pub left: Option<f64>,
    pub top: f64,
}

/// A rectangle on a page, in the space everything above the renderer works in.
///
/// **One rectangle type, three things that are rectangles**: a character's
/// cell, a match's quad, and the area a link is clicked in.
///
/// In **PDF points with the origin at the top left**, which is
/// [`crate::layout`]'s space rather than the PDF's own — multiply by a
/// [`crate::layout::PageBox`]'s `scale` and it is where the thing goes on
/// screen. pdfium counts from the bottom, and the conversion belongs on the
/// side that knows the page height rather than in every caller.
///
/// pdfium answers per character (`FPDFText_GetLooseCharBox`), so a match is a
/// range of characters and that is already a list of rectangles.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    /// The smallest rectangle that both are in.
    pub fn around(self, other: Rect) -> Rect {
        let (left, top) = (self.left.min(other.left), self.top.min(other.top));
        Rect {
            left,
            top,
            width: (self.left + self.width).max(other.left + other.width) - left,
            height: (self.top + self.height).max(other.top + other.height) - top,
        }
    }
}

/// Where one of the document's own links goes.
///
/// Two cases and no third, because opening a link is either a thing
/// this window does or a thing the system does, and nothing else in a PDF is
/// worth following. A `/Launch` action naming a program to run, which the
/// format also allows, is neither — it is not carried here at all, so it
/// cannot be followed by accident.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// Out of the document: an address for the system to open.
    Away(String),
    /// Somewhere in this document: a page, one-based, and where on it, or
    /// `None` for the top, which is what a destination naming no position
    /// means. Placed when followed: see [`PageSource::place`].
    Place { page: usize, spot: Option<Pin> },
}

/// A file attached to a page by a `/FileAttachment` annotation, which a
/// reader shows as a paper clip or a pin on the page.
#[derive(Clone, Debug, PartialEq)]
pub struct Attached {
    /// The page the file is attached to, counted from 1.
    pub page: usize,
    /// Where its annotation sits among the annotations of that page.
    pub index: usize,
    pub name: String,
}

/// One of the document's own links: an area on the page, and where it goes.
///
/// The area is in the page's own points ([`Rect`]) rather than in fractions
/// of it. The overlay is rebuilt from the layout on every frame anyway — the
/// page's box *is* the render — so points are one multiplication away from
/// pixels and a fraction would be two.
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    /// Where it is clicked: what the file says, and all of its words.
    pub rect: Rect,
    /// What a theme tints: the same, but only as tall as its words.
    pub tint: Rect,
    pub target: Target,
}

/// A note somebody left in the document: an area on the page, and what it
/// says.
///
/// Any annotation with words in it, whatever its subtype, because a comment on
/// a highlight and a sticky note are the same thing to a reader. Links are the
/// exception, their text being where they go, and a Popup is the box another
/// annotation's words are shown in.
///
/// The area is in the page's own points, like a [`Link`]'s and for its
/// reason. `icon` is the app's own judgement: a note that is small in both
/// directions is a marker and can be pressed anywhere on it, and one that is
/// a passage of text is a comment on a highlighted sentence — pressing that
/// would put the sentence underneath out of reach of a pointer that wants to
/// select it, so it is underlined and only the line answers. A highlight is
/// never a marker, however short.
#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub rect: Rect,
    pub icon: bool,
    /// Who left it, or empty where the document does not say.
    pub by: String,
    /// When, in words — see [`crate::markup::when`] — or empty.
    pub when: String,
    /// When it was made and last changed, as dates for an export that a
    /// program reads: its `/CreationDate` and its `/M`.
    pub dates: Dates,
    /// The colour of the highlight it is on, as written; `None` for any
    /// other kind of note, and for a highlight whose colour cannot be read.
    pub colour: Option<[u8; 3]>,
    /// Whether it is the comment of one of the reader's marks, which a list
    /// of the marks shows with its mark.
    pub marked: bool,
    pub text: String,
    /// Where its annotation sits among the annotations of its page.
    pub index: usize,
    /// Whether it is a sticky note (`/Text`), which the reader can edit and
    /// remove. See [`crate::markup::set_pinned`].
    pub pinned: bool,
    /// Whether it is a text box (`/FreeText`), whose words are on the page
    /// already, so that the reader shows no card for it. A list of what a
    /// clean copy leaves out names it.
    pub boxed: bool,
}

/// A field of a form, which the reader can fill in.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub rect: Rect,
    pub spot: Spot,
    pub kind: FieldKind,
    /// What a text field holds, or the choices made in a list, as
    /// [`chosen`] writes them.
    pub value: String,
    /// What a list offers, in its order. Empty for any other field.
    pub choices: Vec<Choice>,
}

/// One line of a list in a form.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub label: String,
    /// Whether it is chosen in the document.
    pub on: bool,
}

/// The labels of the choices at `picked`, as one line of words.
pub fn chosen(choices: &[Choice], picked: &[usize]) -> String {
    let labels = picked.iter().filter_map(|&at| choices.get(at));
    let labels: Vec<&str> = labels.map(|choice| choice.label.as_str()).collect();
    labels.join(", ")
}

/// Which annotation of its page a field is: its place in the order the page
/// lists them, and its `/Rect` in the page's own space, as left, bottom,
/// right and top. The place changes when an annotation before it is taken
/// out, and the rectangle does not. `field` tells the widgets of one field
/// apart from the rest: a hash of the field's name, or 0 for none.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub index: usize,
    pub bounds: [f32; 4],
    pub field: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FieldKind {
    Text {
        multiline: bool,
    },
    /// A check box, and whether it is ticked.
    Check(bool),
    /// A radio button, and whether it is the one chosen in its group.
    Radio(bool),
    /// A drop-down list or a list box: whether several choices can be made
    /// in it, and whether words that are not in the list can be typed.
    List {
        several: bool,
        typed: bool,
    },
}

/// A page's text, and where every character of it is.
///
/// `chars` and `boxes` are the same length and are indexed together — which is
/// the whole of the data structure, and is why `search.rs` can be about
/// searching.
#[derive(Clone, Debug, Default)]
pub struct PageText {
    pub chars: Vec<char>,
    pub boxes: Vec<Cell>,
}

/// How one character is set, beside its box in [`PageText`]. See
/// [`PageSource::set_aside`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Set {
    /// The type size, in points as the page shows it.
    pub size: f32,
    /// How far down the page its baseline is.
    pub base: f32,
    /// Any of the flags below.
    pub flags: u8,
}

impl Set {
    pub const BOLD: u8 = 1;
    pub const ITALIC: u8 = 2;
    pub const MONO: u8 = 4;
    /// It is in a font made for mathematics.
    pub const MATH: u8 = 8;
    /// The font does not say which character it is, so what pdfium answers
    /// is a guess.
    pub const UNSURE: u8 = 16;
    /// It does not stand upright on the page as shown.
    pub const TURNED: u8 = 32;

    pub fn is(&self, flag: u8) -> bool {
        self.flags & flag != 0
    }
}

/// A character's box as [`PageText`] keeps it: a [`Rect`] in `f32`.
///
/// Half the size of a `Rect`, and there is one per character of every page
/// the search has read — in `f64` the boxes would be three quarters of its
/// index. An `f32` is a thousandth of a point at the edge of the largest page PDF allows
/// (14,400pt), far finer than a glyph. The lesson is Cloudflare's, from a DNS
/// cache: what is stored millions of times is worth storing narrowly
/// (<https://blog.cloudflare.com/dns-cache-memory-optimization-1111/>).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Cell {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

impl From<Rect> for Cell {
    fn from(rect: Rect) -> Cell {
        Cell {
            left: rect.left as f32,
            top: rect.top as f32,
            width: rect.width as f32,
            height: rect.height as f32,
        }
    }
}

impl From<Cell> for Rect {
    fn from(cell: Cell) -> Rect {
        Rect {
            left: cell.left as f64,
            top: cell.top as f64,
            width: cell.width as f64,
            height: cell.height as f64,
        }
    }
}

impl PageText {
    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }

    /// The box of character `at`, in the [`Rect`] everything else works in.
    pub fn glyph(&self, at: usize) -> Rect {
        self.boxes[at].into()
    }

    /// What this page holds on the heap.
    pub fn bytes(&self) -> usize {
        self.chars.capacity() * size_of::<char>() + self.boxes.capacity() * size_of::<Cell>()
    }

    /// The characters `from..to` as rectangles, one per line rather than one
    /// per character.
    ///
    /// A match is drawn as a few boxes and not as ninety, because characters
    /// do not quite abut, and the gaps between their boxes would show as white
    /// rules through a highlighted sentence. A run is extended while the next
    /// character sits on the same line, and a new one begins when it does not.
    pub fn quads(&self, from: usize, to: usize) -> Vec<Rect> {
        let mut quads: Vec<Rect> = Vec::new();
        for index in from..to.min(self.boxes.len()) {
            let glyph = self.glyph(index);
            // A character with no size is a space pdfium generated rather than
            // one the printer drew, and it would otherwise stretch a run to
            // the far edge of the page.
            if glyph.width <= 0.0 || glyph.height <= 0.0 {
                continue;
            }
            match quads.last_mut() {
                // The same line, if the two overlap vertically by most of
                // their height — which is a looser test than "the same top",
                // because a line of type is full of characters that sit a
                // fraction high or low.
                Some(run)
                    if overlap(run.top, run.height, glyph.top, glyph.height) > 0.5
                        && glyph.left + glyph.width > run.left
                        && glyph.left < run.left + run.width + glyph.height =>
                {
                    let right = (run.left + run.width).max(glyph.left + glyph.width);
                    let bottom = (run.top + run.height).max(glyph.top + glyph.height);
                    run.left = run.left.min(glyph.left);
                    run.top = run.top.min(glyph.top);
                    run.width = right - run.left;
                    run.height = bottom - run.top;
                }
                _ => quads.push(glyph),
            }
        }
        quads
    }
}

/// How much of the shorter of two vertical spans the two share, as a fraction.
fn overlap(top: f64, height: f64, other_top: f64, other_height: f64) -> f64 {
    let shared = (top + height).min(other_top + other_height) - top.max(other_top);
    let shortest = height.min(other_height);
    if shortest <= 0.0 {
        0.0
    } else {
        (shared / shortest).max(0.0)
    }
}

/// What a document is, to everything above it.
pub trait PageSource: Send + Sync {
    fn pages(&self) -> usize;
    /// A page's size in PDF points, which is what the layout works in.
    fn size_of(&self, index: usize) -> Size;
    /// Draw one page at exactly this many pixels, and lend the pixels to
    /// `take` for as long as it wants them.
    ///
    /// A callback rather than a return value because the buffer is the
    /// renderer's and is reused — see [`Bitmap`].
    ///
    /// `view` says how the page is to be turned and how much of it to draw,
    /// and the pixels handed over are `width`×`height` of *that*. A renderer
    /// that cannot turn or crop is not a renderer this reader can use, so it
    /// is an argument rather than something with a default: a page drawn
    /// whole into a box shaped for a cropped one is a picture that is subtly
    /// and permanently wrong, which is the failure a default would buy.
    fn render(
        &self,
        index: usize,
        width: u32,
        height: u32,
        view: View,
        take: &mut dyn FnMut(Bitmap),
    ) -> Result<(), String>;
    /// [`PageSource::render`] into a buffer the caller keeps: what a page
    /// drawn on one thread and uploaded on another needs.
    ///
    /// The default copies what `render` lends. A renderer that can draw into
    /// a buffer of the caller's should, because the copy is not free even
    /// once it is freed: a page is up to 48MB, macOS's allocator keeps a freed
    /// block that size, and pdfium's buffer plus this copy would be two of
    /// them held for the life of the process.
    fn render_owned(
        &self,
        index: usize,
        width: u32,
        height: u32,
        view: View,
    ) -> Result<Rendered, String> {
        let mut drawn = None;
        self.render(index, width, height, view, &mut |bitmap| {
            let mut bgra = Pixels::zeroed(bitmap.bgra.len());
            bgra.copy_from_slice(bitmap.bgra);
            drawn = Some(Rendered {
                width: bitmap.width,
                height: bitmap.height,
                bgra,
                drew_in: bitmap.drew_in,
            });
        })?;
        drawn.ok_or_else(|| "the page was not drawn".to_string())
    }

    /// [`Self::render_owned`] for work nobody is looking at yet, as
    /// [`Self::text_aside`] is.
    fn render_aside(
        &self,
        index: usize,
        width: u32,
        height: u32,
        view: View,
    ) -> Result<Rendered, String> {
        self.render_owned(index, width, height, view)
    }

    /// Page `index`, or the part of it `crop` says, drawn upright for work
    /// nobody is looking at yet, as [`Self::render_aside`] is, with one byte
    /// of grey for each pixel and no padding between the rows. pdfium draws
    /// it without the page's annotations and form fields.
    fn grey_aside(
        &self,
        index: usize,
        width: u32,
        height: u32,
        crop: Option<crate::layout::Crop>,
    ) -> Result<Pixels, String> {
        let view = View { rotation: 0, crop };
        let drawn = self.render_aside(index, width, height, view)?;
        let colour = drawn.bgra.as_chunks::<4>().0;
        let mut grey = Pixels::zeroed(colour.len());
        for (grey, pixel) in grey.iter_mut().zip(colour) {
            *grey = shade(pixel);
        }
        Ok(grey)
    }

    /// The whole of page `index` as [`PageSource::grey_aside`] draws it, but
    /// with none of its text: what lies behind the letters and over them.
    fn bare_aside(&self, _index: usize, _width: u32, _height: u32) -> Result<Pixels, String> {
        Err("This document cannot be drawn without its text.".into())
    }

    /// Where page `index` has something on it that is neither its own content
    /// nor a mark of the reader's: what is filled into its form, words and
    /// pictures added to it, and signatures.
    fn added_to(&self, _index: usize) -> Vec<Rect> {
        Vec::new()
    }

    /// Where the document was opened from.
    ///
    /// Not a rendering question, and it is here because it is the only thing
    /// that identifies one document from another for anything that has to
    /// write it down — the library keys its entries by path, and the reader
    /// asks the document rather than being told twice. Empty for a document
    /// that came from nowhere in particular, which nothing here produces yet
    /// and a document handed over as bytes one day would.
    fn path(&self) -> &str {
        ""
    }

    /// The names of the files the document carries in it, in its own order.
    /// Files attached to a page are found with the marks
    /// ([`Self::walk`]), since finding them loads every page.
    fn attachments(&self) -> &[String] {
        &[]
    }

    /// The bytes of the file at `index` in [`Self::attachments`].
    fn attachment(&self, _index: usize) -> Result<Vec<u8>, String> {
        Err("This document carries no files.".into())
    }

    /// The document's own table of contents, in reading order, flattened.
    ///
    /// Empty when there is none, which is most documents — and the sidebar
    /// says so in as many words rather than showing an empty column.
    ///
    /// Each heading as far down its page as is known without loading a page,
    /// and at the top of it otherwise: see [`PageSource::place`].
    fn outline(&self) -> Vec<Heading> {
        Vec::new()
    }

    /// How far down `page` (one-based) `spot` is, as a fraction of its
    /// height, if the page's space is known — and `None` if nothing has
    /// loaded the page yet.
    ///
    /// **Never loads a page**: a page's space is measured off a loaded page,
    /// and loading one parses all of it. Placing every heading at open would
    /// take seconds on an encyclopedia, and placing one on a click would stall
    /// the window behind the page being drawn. A spot on a page not yet known is
    /// landed on once the page has been read (`Viewer::annotations_read`).
    fn place(&self, page: usize, spot: Pin) -> Option<f64> {
        let _ = (page, spot);
        None
    }

    /// Each page's space as far as it is known, for a reopen of the same
    /// file to take over through [`Self::learn_spaces`]: a write of this
    /// reader's own moves no page, and relearning them is the walk opening
    /// just paid for.
    fn spaces(&self) -> Vec<Option<crate::markup::Space>> {
        Vec::new()
    }

    /// Take over what [`Self::spaces`] answered for the same file.
    fn learn_spaces(&self, spaces: &[Option<crate::markup::Space>]) {
        let _ = spaces;
    }

    /// A page's text, and where every character of it sits.
    ///
    /// Empty for a page with nothing on it, and empty for a *renderer* that
    /// cannot answer — which is not hypothetical: hayro, the pure-Rust
    /// renderer the assessment names as the one to watch, has no text
    /// extraction at all. So this has a default, and a reader over a renderer
    /// with no text in it finds nothing rather than failing to build. What
    /// says so on the screen is [`crate::search::State::textless`], which the
    /// app already needed for a scan nobody put through OCR.
    fn text_of(&self, _index: usize) -> PageText {
        PageText::default()
    }

    /// The same, or nothing when reading it now would mean waiting for the
    /// renderer: the search reads on the thread that draws the window, which
    /// must not stand in line behind a page being rasterised.
    fn try_text_of(&self, index: usize) -> Option<PageText> {
        Some(self.text_of(index))
    }

    /// The same, for work nobody is looking at yet, such as a file the
    /// reader asked for: every page being drawn for the window goes first.
    /// `None` when the document has been let go of, which a document read
    /// again afterwards cannot hide.
    fn text_aside(&self, index: usize) -> Option<PageText> {
        Some(self.text_of(index))
    }

    /// A page's text with how each character is set, one [`Set`] for each
    /// character, waiting its turn as [`PageSource::text_aside`] does.
    fn set_aside(&self, index: usize) -> Option<(PageText, Vec<Set>)> {
        let text = self.text_aside(index)?;
        let set = vec![Set::default(); text.chars.len()];
        Some((text, set))
    }

    /// The pictures on page `index`: where each is on the page as drawn,
    /// and how many square points of that the picture covers. A scanned
    /// page is one picture over the whole of it.
    fn pictures_of(&self, _index: usize) -> Vec<(Rect, f64)> {
        Vec::new()
    }

    /// The same, or nothing when reading it now would mean waiting for the
    /// renderer, as [`PageSource::try_text_of`].
    fn try_pictures_of(&self, index: usize) -> Option<Vec<(Rect, f64)>> {
        Some(self.pictures_of(index))
    }

    /// [`PageSource::pictures_of`], read as [`PageSource::text_aside`]
    /// reads the text.
    fn pictures_aside(&self, index: usize) -> Vec<(Rect, f64)> {
        self.pictures_of(index)
    }

    /// Picture `at` of [`PageSource::pictures_of`] on page `index`, at
    /// its own resolution, with its mask and its turn: RGBA, its width and
    /// its height.
    fn picture_aside(&self, _index: usize, _at: usize) -> Result<(Vec<u8>, u32, u32), String> {
        Err("This document's pictures cannot be read.".into())
    }

    /// The links on one page, in the order the document lists them.
    ///
    /// Asked per page and asked late, like the text: a document of typeset
    /// mathematics has hundreds of cross-references on a page and there is no
    /// reason to resolve any of them until the page is on screen.
    ///
    /// Empty for a renderer that cannot answer, for the reason [`Self::text_of`]
    /// has a default: a reader over one still reads.
    fn links_of(&self, _index: usize) -> Vec<Link> {
        Vec::new()
    }

    /// The notes on one page, in the order the document lists them.
    ///
    /// Asked per page and asked late, exactly as the links are — and empty
    /// for a renderer that cannot answer, for the reason [`Self::text_of`]
    /// has a default.
    fn notes_of(&self, _index: usize) -> Vec<Note> {
        Vec::new()
    }

    /// The form fields on one page that can be filled in: text fields, check
    /// boxes and radio buttons that are not read-only. Asked as the notes
    /// are.
    fn fields_of(&self, _index: usize) -> Vec<Field> {
        Vec::new()
    }

    /// What the document calls its own pages, one per page, or empty.
    ///
    /// A book's front matter is numbered i, ii, iii and its body starts again
    /// at 1, so the twelfth page of the file is page xii and page 314 of the
    /// index is not the 314th thing in the file. A reader typing a number off
    /// a citation means the printed one.
    ///
    /// **Empty means "this document numbers its pages 1 to n"**, which is what
    /// the great majority do, so a list that merely restates the position is
    /// dropped. A list
    /// that says nothing is worse than no list: everything above would carry
    /// it, look every page up in it, and get back the number it started with.
    fn labels(&self) -> Vec<String> {
        Vec::new()
    }

    /// What the document calls itself, or empty when it says nothing.
    ///
    /// `2310.06825v3.pdf` is not a name and a shelf of them is unreadable, but
    /// whatever produced the file usually wrote a title into it. This is that
    /// string exactly as the document gives it — whether it is *worth* calling
    /// the document is a judgement rather than a rendering question, and it is
    /// made once in [`crate::store::worth_calling`] where the file name it has
    /// to be weighed against is also known.
    ///
    /// Empty for a renderer that cannot answer, for the reason
    /// [`Self::labels`] has a default: the file name is what the library
    /// falls back to.
    fn title(&self) -> String {
        String::new()
    }

    /// What the document says about itself: the fields its metadata carries,
    /// in the order the Information window lists them, and the size of its
    /// first page. Anything the document does not name is left out rather
    /// than shown empty.
    ///
    /// Empty for a renderer that cannot answer — the window then has only the
    /// name, the page count and the path, which are the reader's own.
    fn details(&self) -> Vec<(String, String)> {
        Vec::new()
    }

    /// When the document says it was created and when it was last changed,
    /// where it says so in a form that can be read, for a program to read.
    fn dates(&self) -> Dates {
        [None, None]
    }

    /// Every highlight in the document, in reading order.
    ///
    /// The whole document rather than a page at a time, unlike the links and
    /// the text beside it, and for the reason the outline is read at open:
    /// what this answers is a *list* — the panel shows every mark in the book
    /// — and a list assembled page by page is a list that cannot be shown
    /// until the last page has been asked. It is a page load each, which is
    /// what the sizes and the labels already cost at open.
    ///
    /// Empty for a renderer that cannot answer, which is the default here for
    /// the reason [`Self::text_of`] has one — and a reader over one still
    /// reads, it simply cannot mark.
    fn markup(&self) -> Vec<crate::markup::Mark> {
        Vec::new()
    }

    /// [`Self::markup`] of every page, or of `pages` (one-based) alone, and
    /// the files attached to those pages, from one walk over them.
    fn walk(&self, pages: Option<&[usize]>) -> (Vec<crate::markup::Mark>, Vec<Attached>) {
        let marks = match pages {
            Some(pages) => self.markup_on(pages),
            None => self.markup(),
        };
        (marks, Vec::new())
    }

    /// The bytes of the file attached to page `page` (one-based) by its
    /// annotation at `index`, named `name`.
    fn attached_file(&self, _page: usize, _index: usize, _name: &str) -> Result<Vec<u8>, String> {
        Err("This document carries no files.".into())
    }

    /// [`Self::markup`] over `pages` (one-based) alone: after a write of this
    /// reader's own, the pages that held a mark before it and the one it
    /// wrote on are the only ones that can hold one, and walking the rest is
    /// the whole of a book for nothing.
    fn markup_on(&self, pages: &[usize]) -> Vec<crate::markup::Mark> {
        self.markup()
            .into_iter()
            .filter(|mark| pages.contains(&mark.page))
            .collect()
    }

    /// Every signature in the document, in reading order.
    ///
    /// The neighbour of [`Self::markup`] and read the same way, for the same
    /// reason: a list has to be assembled before it can be shown. What it
    /// answers is where each one sits and how big it is, which is all the
    /// interface needs — the strokes themselves are the document's business
    /// once they are in it, and this reader draws none of them.
    ///
    /// Empty for a renderer that cannot answer, and a reader over one still
    /// reads.
    fn signatures(&self) -> Vec<crate::sign::Placed> {
        Vec::new()
    }

    /// The digital signatures the document carries — somebody else's seals,
    /// not this reader's ink. Asked of the document already open: loading the
    /// file a second time to read them held pdfium's one lock for as long as
    /// the open took, which on a scanned volume is seconds of a window that
    /// will not move.
    fn seals(&self) -> Vec<crate::sign::Seal> {
        Vec::new()
    }

    /// Let go of the file, because something is about to write to it.
    ///
    /// **This exists because pdfium reads a page when the page is asked
    /// for**, not when the document is loaded, so the file stays open for as
    /// long as the document does. That is the right arrangement for reading —
    /// it is the same lazy read the app gets out of `read_range`, arrived at
    /// from the other end — and it is the one thing standing between this
    /// reader and writing a highlight into the document it is showing.
    /// Renaming a file over one that is held open is refused on Windows, and
    /// truncating it is refused there too, because the handle pdfium opens
    /// does not grant either.
    ///
    /// So the write path lets go first and reopens immediately afterwards:
    /// `Viewer::mark_selection` in the app releases, writes, and reloads
    /// the document through the path a recompile already uses. A released
    /// document renders nothing and answers nothing, which is safe rather
    /// than merely tolerable — every caller of every method here already
    /// handles a page it cannot have.
    ///
    /// The app needs none of this: the file it holds open is held open by
    /// Rust's own `File`, which shares deletion and writing with anybody
    /// else, and the bytes it writes came from the worker rather than from
    /// the handle.
    fn release(&self) {}

    /// Whether this document is encrypted — behind a password, or under an
    /// owner password alone, which opens without one.
    ///
    /// Asked for one reason: **markup must not go into an encrypted file**.
    /// pdfium's only way to write a document back is `FPDF_SaveAsCopy`, which
    /// is a full rewrite, and what comes out of it for an encrypted document
    /// is not a question worth guessing at over somebody's file.
    /// The app refuses the same case for its own reason, and the mark goes
    /// beside the document instead — which is what the journal is for. See
    /// [`crate::markup::Standing`].
    fn encrypted(&self) -> bool {
        false
    }

    /// The password it was opened with, so that a reload can open it again.
    fn password(&self) -> Option<&str> {
        None
    }

    /// The file as it was when this was opened. See [`stamp_of`].
    fn stamp(&self) -> Option<Stamp> {
        None
    }

    /// Whether the document is digitally signed — a signature with bytes in
    /// it, which is what a rewrite breaks. See `markup::standing`.
    fn sealed(&self) -> bool {
        false
    }

    /// The `/P` of the document's certification, if its author certified
    /// it: 1 allows no change, 2 only forms and signatures, 3 annotations
    /// too. No certification allows anything else. See `objects::Update`.
    fn certified(&self) -> Option<u8> {
        None
    }

    /// The first page (zero-based) whose `/Type` in the file is not
    /// `/Page`, if one is. pdfium shows no such page, and cannot write the
    /// content of any page in a document that has one. See
    /// `pdfium::mistyped`.
    fn mistyped(&self) -> Option<usize> {
        None
    }

    /// Take the file up again after [`PageSource::release`], for a write
    /// that failed and left nothing new to reopen.
    fn retake(&self) {}

    /// Whether the document is let go of right now — between
    /// [`Self::release`] and the reopen after it. A page refused while this
    /// is true was not refused: it is the same page a moment later, and the
    /// widget keeps what it has rather than remembering a failure. See
    /// `PageWidget` in the app.
    fn released(&self) -> bool {
        false
    }

    /// What opening the document cost, in milliseconds.
    fn opened_in(&self) -> f64;
}

/// Why a document would not open.
///
/// **Two arms, and the whole point is the first one.** Everything a reader can
/// do about a document that will not open is nothing — the file is missing,
/// the bytes are not a PDF, the library did not load — and for all of those a
/// sentence in the notice line is the whole of the answer. A document that is
/// *locked* is the one case where there is something for them to do, so it is
/// the one case the type distinguishes. Matching on English in an error
/// message would work today and stop working the day pdfium rewords one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// It wants a password — or the one it was given was not right, which
    /// pdfium reports identically and the caller tells apart by knowing
    /// whether it supplied one.
    Locked,
    /// Anything else, already said in a sentence.
    Said(String),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            // Said in full here because this is what the terminal prints at
            // launch, where there is no window to ask in.
            Refusal::Locked => write!(f, "That document is locked. It needs a password."),
            Refusal::Said(said) => write!(f, "{said}"),
        }
    }
}

/// A document, opened by whichever renderer this build carries.
pub fn open(path: &str) -> Result<Arc<dyn PageSource>, Refusal> {
    open_with(path, None)
}

/// A file's length and modification time, and on Unix its inode: enough to
/// tell that a write into it would land in a different draft from the one on
/// screen. The inode tells apart two drafts of one length written within one
/// tick of a coarse clock, as FAT's two seconds are, whenever the second
/// replaced the first. The time the inode last changed is left out, because
/// a new permission, a Finder tag or a sync client's attribute changes it
/// while the document stays the same.
// ponytail: on Windows, two rewrites in place of one length inside one tick
// look the same; hash the bytes if that is ever seen.
pub type Stamp = (u64, std::time::SystemTime, u64);

/// When a document says it was created and when it was last changed. See
/// [`PageSource::dates`].
pub type Dates = [Option<crate::markup::PdfDate>; 2];

pub fn stamp_of(path: &str) -> Option<Stamp> {
    let meta = std::fs::metadata(path).ok()?;
    #[cfg(unix)]
    let inode = std::os::unix::fs::MetadataExt::ino(&meta);
    #[cfg(not(unix))]
    let inode = 0;
    Some((meta.len(), meta.modified().ok()?, inode))
}

/// The same, with the password for a document that wants one.
pub fn open_with(path: &str, password: Option<&str>) -> Result<Arc<dyn PageSource>, Refusal> {
    Ok(Arc::new(crate::pdfium::Document::open_with(
        path, password,
    )?))
}

/// A window with nothing in it.
///
/// **The start screen is the reason this exists**, and it is the cheaper of
/// the two ways to have one. The other is `Option<Arc<dyn PageSource>>`
/// threaded through the viewer, the layout, the search, the sidebar and every
/// component under them — several hundred `if let` arms whose every branch is
/// "there is no document, do nothing", which is what a document of no pages
/// already says. Here `pages()` is 0, the layout has no boxes, the mounting
/// window holds nothing, `page()` is 0, the search finds nothing and the
/// sidebar has nothing to draw. Everything above carries on being written for
/// a document, and one predicate — `Viewer::empty` in the app — decides
/// what is on the screen.
///
/// It is also the honest shape. A window that is showing nothing is not a
/// window whose renderer is absent; the renderer is right there and the answer
/// to every question is that there is nothing to say.
pub struct Nothing;

impl PageSource for Nothing {
    fn pages(&self) -> usize {
        0
    }

    /// Never asked, there being no page to ask about — and US Letter rather
    /// than zero because a size of nothing is the shape that divides by zero
    /// somewhere downstream if the first half of that sentence ever stops
    /// being true.
    fn size_of(&self, _index: usize) -> Size {
        Size {
            width: 612.0,
            height: 792.0,
        }
    }

    fn render(
        &self,
        _index: usize,
        _width: u32,
        _height: u32,
        _view: View,
        _take: &mut dyn FnMut(Bitmap),
    ) -> Result<(), String> {
        Err("there is no document open".to_string())
    }

    fn opened_in(&self) -> f64 {
        0.0
    }
}

/// The document a window shows when it is showing none.
pub fn nothing() -> Arc<dyn PageSource> {
    Arc::new(Nothing)
}
