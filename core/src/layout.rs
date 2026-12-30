//! The layout.
//!
//! This is the part of the app that decides where every page is, which pages
//! are worth having in the document at all, and which page the reader is
//! looking at. It is a plain struct with no renderer, no widget and no window
//! in it, so `cargo test` can ask it every question without opening a window.

use std::collections::HashMap;
use std::sync::Arc;

use crate::flow::Flow;
use crate::render::Rect;

/// A page's size, in PDF points.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size {
    pub width: f64,
    pub height: f64,
}

/// Where a page is, and how big: the layout's whole output.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageBox {
    pub top: f64,
    pub left: f64,
    pub width: f64,
    pub height: f64,
    /// Points to pixels, for this page in this layout.
    pub scale: f64,
    /// The empty space directly above this page — the gap from the row before,
    /// or `PAD_Y` at the start of the document, and they are not the same
    /// number. Landing on a page means landing on that space, and it is
    /// recorded here rather than read back off the page before, which is right
    /// until two pages stand side by side and the box before this one is its
    /// neighbour, sharing its top exactly.
    pub above: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    Width,
    Page,
    Actual,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spread {
    Single,
    Two,
    Cover,
}

/// Continuous scrolling, or one page at a time.
///
/// **The brief calls continuous a strong default that can only ever change if
/// the reader explicitly opts into it**, and that is why there is no action for
/// this in the app's keymap and no chip in the toolbar: it is a line in
/// `settings.toml` and nothing else. A key that turns continuous scrolling off
/// by accident is the failure the brief names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Continuous,
    Paged,
}

/// The part of a page worth showing: an origin and a size, both as fractions
/// of the whole page. `None` is the whole of it.
///
/// **One crop for the whole document rather than one per page**, because a
/// per-page crop changes the scale from page to page, and in continuous
/// scrolling that is a document that breathes as you read it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Crop {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Crop {
    /// The same rectangle on a page turned a quarter clockwise.
    ///
    /// A crop is a rectangle on the page *as the reader sees it*, so it turns
    /// with the page: `(x, y, w, h)` becomes `(1 − y − h, x, h, w)`. Turning
    /// it is exact and free; measuring it again would be eight renders for an
    /// answer already in hand.
    pub fn turned(self) -> Crop {
        Crop {
            x: 1.0 - self.y - self.height,
            y: self.x,
            width: self.height,
            height: self.width,
        }
    }
}

/// How a page is to be drawn: turned by so many degrees, and only this much
/// of it.
///
/// The renderer's whole instruction beyond a size, and it is one value rather
/// than two arguments because the two are decided together and are wrong
/// apart: a crop is a rectangle on a *turned* page, so a renderer handed one
/// without the other draws the wrong corner of the paper.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    /// Clockwise, in degrees, and always one of 0, 90, 180, 270.
    pub rotation: u32,
    pub crop: Option<Crop>,
}

impl View {
    /// The page as the document has it: no turn, no trim. What a thumbnail
    /// gets, and what a renderer with nothing to say about either does.
    pub const WHOLE: View = View {
        rotation: 0,
        crop: None,
    };
}

/// What sets a page off from the window when it is narrower than one. Fit width
/// is the mode whose whole point is that it is not, so it does not get one:
/// charging it for the margin would leave forty pixels of surround either side
/// of a page that is supposed to reach both edges. `PAD_Y` is not conditional,
/// because there is always something above a page.
pub const PAD_X: f64 = 20.0;
pub const PAD_Y: f64 = 20.0;

/// The margin around the text of a page in the text view, on all four sides of
/// its sheet, at a zoom of 1. The number of the page stands in the left one. A
/// page's box is its text alone, and the app draws the sheet around it.
pub const SHEET: f64 = 64.0;

/// The same in a window with no room for more beside the lines, which is
/// enough for the page's number. See [`Layout::sheet`].
pub const SHEET_LEAST: f64 = 36.0;

/// How much beyond the viewport is kept in the document, as a fraction of a
/// screen either way. Blitz paints every widget in the document every frame,
/// whether or not it is on screen, so a page that is not near the viewport must
/// be genuinely absent rather than merely invisible.
pub const OVERSCAN: f64 = 0.6;

/// The most pages mounted at once. Only a document of pages a pixel or less
/// tall, with no gap between them, comes near it.
pub const MOUNTED_MOST: usize = 256;

/// The ceiling on one page's bitmap, because a page drawn at more pixels than
/// the screen can show is bytes nobody reads.
/// Past it the page is stretched, and what is on screen is drawn sharp over
/// it — see `PageWidget::detail` in the app.
pub const MAX_PIXELS: f64 = 12_000_000.0;

/// The largest page that is drawn whole at its full size, past
/// [`MAX_PIXELS`]. A page a little over the ceiling, such as a page fitted to
/// the width of a maximized window on a 14-inch Retina screen at 12.7 million
/// pixels, would otherwise be drawn whole at the ceiling and again, sharp,
/// where it is on screen: 48MB and 27MB, where drawing it whole at full size
/// takes 51MB. Up to this size, drawing the pages whole takes no more memory
/// than the ceiling and the sharp parts do, and it draws each page once. At
/// this size, with three pages mounted, it is about even: 192MB whole, against
/// 144MB at the ceiling and about 45MB for the sharp parts.
pub const WHOLE_MOST: f64 = 16_000_000.0;

/// PDF points to CSS pixels, so that "100%" is the size a browser shows a
/// page at.
pub const PDF_TO_CSS_UNITS: f64 = 96.0 / 72.0;

/// Where the reader is, described so that it survives a change of scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anchor {
    /// One-based, as everything the reader sees is.
    pub page: usize,
    /// How far down that page, as a fraction of its height.
    pub offset: f64,
}

/// A fraction down a whole page turned by `rotation`, said of the page
/// turned back upright, or the other way round: the two are the same sum. A
/// quarter turn has no answer, so it gives the page's top.
fn upright(offset: f64, rotation: u32) -> f64 {
    match rotation {
        _ if offset == 0.0 => 0.0,
        0 => offset,
        180 => 1.0 - offset,
        _ => 0.0,
    }
}

/// A place on a page under one crop, said under another. **Nought stays
/// nought**: the top of a page is landing on the space above it (see
/// [`Layout::scroll_target`]), and turned into the fraction the trimmed-off
/// margin takes up it would go negative, miss that rule, and show the foot of
/// the page before. Anything else is kept on the page.
fn between(anchor: Anchor, from: Option<Crop>, to: Option<Crop>) -> Anchor {
    if anchor.offset == 0.0 {
        return anchor;
    }
    let span = |crop: Option<Crop>| crop.map_or((0.0, 1.0), |c| (c.y, c.height.max(0.01)));
    let ((was_y, was_h), (y, h)) = (span(from), span(to));
    Anchor {
        offset: ((was_y + anchor.offset * was_h - y) / h).clamp(0.0, 1.0),
        ..anchor
    }
}

/// The text view: one column of text, as wide as the reader chose, in place
/// of the pages. The spread, the paged mode, the turn and the trimmed margins
/// are left as they are and count for nothing while there is one.
#[derive(Clone, Debug)]
pub struct Column {
    /// How wide it is at a zoom of 1.
    pub width: f64,
    /// How large the text is shown. The lines are the same at every zoom.
    pub zoom: f64,
    /// The pages that have been set, near the window, at this zoom.
    pub pages: HashMap<usize, Arc<Flow>>,
    /// How tall each page is at a zoom of 1, for every page set since the
    /// column last changed, or 0.
    heights: Vec<f32>,
}

impl Column {
    pub fn new(width: f64, zoom: f64, pages: usize) -> Column {
        Column {
            width,
            zoom,
            pages: HashMap::new(),
            heights: vec![0.0; pages],
        }
    }

    /// Page `index` has been set, and is this tall at a zoom of 1. Answers
    /// whether that is news. `flow` is the page at the zoom in force.
    pub fn set(&mut self, index: usize, tall: f64, flow: Arc<Flow>) -> bool {
        let Some(height) = self.heights.get_mut(index) else {
            return false;
        };
        let news = *height != tall as f32;
        *height = tall as f32;
        self.pages.insert(index, flow);
        news
    }

    /// How tall page `index` is, or probably is: as tall as the pages that
    /// have been set are on average, or as a page of prose is. The same as
    /// [`Flow::scaled`] makes it.
    fn height(&self, index: usize, guess: f64) -> f64 {
        let height = match self.heights[index] {
            0.0 => guess,
            known => f64::from(known),
        };
        (height * self.zoom).round()
    }

    fn guess(&self) -> f64 {
        let known = || self.heights.iter().filter(|height| **height > 0.0);
        match known().count() {
            0 => (900_000.0 / self.width.max(1.0)).round(),
            count => (known().map(|&h| f64::from(h)).sum::<f64>() / count as f64).round(),
        }
    }
}

pub struct Layout {
    /// The text view's column, while the document is shown as text.
    pub column: Option<Column>,
    sizes: Vec<Size>,
    /// Where every page is — and `None` for a page that is not laid out at
    /// all, which is every page but one in paged mode.
    ///
    /// **An `Option` rather than a zeroed box**, so that nothing can read a
    /// box without answering whether it is there. The binary searches,
    /// current-page tracking and mounting all have to. [`Layout::box_of`]
    /// returns an `Option` for the out-of-range case as well.
    boxes: Vec<Option<PageBox>>,
    pub fit: Fit,
    /// The zoom factor, which only `Fit::Actual` reads.
    pub zoom: f64,
    /// The interface's scale: a CSS pixel is this many of the system's. A
    /// fixed zoom is divided by it so that the page stays the size it was
    /// while the chrome around it grows. See `Viewer::scale_ui`.
    pub ui: f64,
    pub spread: Spread,
    /// Continuous or one page at a time. See [`Mode`].
    pub mode: Mode,
    /// The page the reader is on, one-based.
    ///
    /// A *derived* number in continuous mode — [`Layout::page_at`] reads it
    /// off the scroll offset — and an authoritative one in paged mode, where
    /// it decides which page is laid out at all. It lives here rather than in
    /// the viewer because `relayout` is what needs it, and a layout that has
    /// to be told which page to lay out by whoever calls it is a layout with
    /// two sources of truth.
    pub current: usize,
    /// Quarter turns the reader has asked for, clockwise, in degrees.
    ///
    /// A way of looking rather than a property of the file, so it is not
    /// written down and does not survive the run, as in Preview, Acrobat and
    /// Sumatra. Within a run it stays with the *window*, like the fit and the
    /// zoom beside it: a document opened into a turned window is turned. See
    /// `Viewer::open_here` in the app. It is added to the page's own
    /// rotation by the renderer, because a page that says it is printed
    /// sideways has already been turned once and the reader is asking for one
    /// more.
    pub rotation: u32,
    /// What is left of a page once its margins are taken off, or `None` for
    /// all of it. See [`Crop`] and [`crate::crop`].
    pub crop: Option<Crop>,
    /// The distance between two rows, and between two pages of a spread.
    pub gap: f64,
    /// The scroller's own size, in CSS pixels.
    pub viewport: Size,
    content_width: f64,
    content_height: f64,
}

impl Layout {
    /// The zoom a page is drawn at, as the stepper says it: the interface's
    /// scale taken back out. See [`Layout::ui`].
    pub fn zoom_of(&self, index: usize) -> Option<f64> {
        if let Some(column) = &self.column {
            return Some(column.zoom);
        }
        self.box_of(index)
            .map(|page| page.scale * self.ui / PDF_TO_CSS_UNITS)
    }

    pub fn new(sizes: Vec<Size>) -> Self {
        let mut layout = Layout {
            column: None,
            sizes,
            boxes: Vec::new(),
            fit: Fit::Width,
            zoom: 1.0,
            ui: 1.0,
            spread: Spread::Single,
            mode: Mode::Continuous,
            current: 1,
            rotation: 0,
            crop: None,
            gap: 16.0,
            viewport: Size {
                width: 900.0,
                height: 900.0,
            },
            content_width: 0.0,
            content_height: 0.0,
        };
        layout.relayout();
        layout
    }

    pub fn pages(&self) -> usize {
        self.sizes.len()
    }

    /// Page `index` as text, if the document is shown as text and the page
    /// has been set.
    pub fn flow(&self, index: usize) -> Option<&Arc<Flow>> {
        self.column.as_ref()?.pages.get(&index)
    }

    /// How pages stand side by side as they are shown: they do not, as text.
    pub fn spread_now(&self) -> Spread {
        match self.column {
            Some(_) => Spread::Single,
            None => self.spread,
        }
    }

    /// How the document is paged as it is shown: it scrolls, as text.
    pub fn mode_now(&self) -> Mode {
        match self.column {
            Some(_) => Mode::Continuous,
            None => self.mode,
        }
    }

    /// The crop as pages are shown, which text has not.
    fn crop_now(&self) -> Option<Crop> {
        self.crop.filter(|_| self.column.is_none())
    }

    /// The margin around the text of a page in the text view, as large as it
    /// is shown. Pages have none. It gives way to the lines in a narrow window.
    pub fn sheet(&self) -> f64 {
        let Some(column) = &self.column else {
            return 0.0;
        };
        let beside = (self.viewport.width - column.width) / 2.0;
        (beside.clamp(SHEET_LEAST, SHEET) * column.zoom).round()
    }

    /// How wide the text view's column is at a zoom of 1: as wide as the reader chose, or
    /// what a narrower window has room for between the margins.
    pub fn text_width(&self) -> f64 {
        let wanted = self.column.as_ref().map_or(0.0, |column| column.width);
        wanted
            .min(self.viewport.width - SHEET_LEAST * 2.0)
            .max(120.0)
            .round()
    }

    fn rotation_now(&self) -> u32 {
        match self.column {
            Some(_) => 0,
            None => self.rotation,
        }
    }

    /// The same layout over a different document.
    ///
    /// What a recompile leaves behind: the paper has been rewritten and every
    /// page in it may be a different shape or gone altogether, while the fit,
    /// the zoom, the spread, the rotation and the window are the reader's and
    /// have not changed at all. Rebuilding the whole [`Layout`] would take
    /// those with it, so the sizes are replaced and everything else stays.
    ///
    /// `current` is clamped, because a draft that lost its last chapter is
    /// exactly the case this has to survive: paged mode lays out `current`
    /// and nothing else, so a page number past the end is a window with
    /// nothing in it.
    pub fn replace_sizes(&mut self, sizes: Vec<Size>) {
        self.sizes = sizes;
        self.current = self.current.clamp(1, self.sizes.len().max(1));
        if let Some(column) = &mut self.column {
            if column.heights.len() != self.sizes.len() {
                *column = Column::new(column.width, column.zoom, self.sizes.len());
            }
        }
        self.relayout();
    }

    /// A page's size as the document has it, before anything is done to it.
    pub fn size_of(&self, index: usize) -> Size {
        self.sizes[index]
    }

    /// The whole page, turned but not cropped.
    ///
    /// What a rectangle *on* the page is measured against — a link's area, a
    /// match's quad — because those are fractions of a whole page whatever is
    /// being shown of it.
    pub fn whole_size_of(&self, index: usize) -> Size {
        let size = self.sizes[index];
        if self.rotation_now().is_multiple_of(180) {
            size
        } else {
            Size {
                width: size.height,
                height: size.width,
            }
        }
    }

    /// A page's box before it is rounded to whole pixels. pdfium stretches
    /// the page across its texture, so a place on the page is a fraction of
    /// this, and that fraction stays the same while a zoom moves the
    /// rounding.
    pub fn unrounded(&self, index: usize) -> Option<(f64, f64)> {
        let page = self.box_of(index)?;
        if self.column.is_some() {
            return Some((page.width, page.height));
        }
        let size = self.effective(index);
        Some((size.width * page.scale, size.height * page.scale))
    }

    /// The page as the layout has to place it: turned, and then only the part
    /// of it the crop keeps.
    fn effective(&self, index: usize) -> Size {
        let turned = self.whole_size_of(index);
        match self.crop_now() {
            None => turned,
            Some(crop) => Size {
                width: turned.width * crop.width,
                height: turned.height * crop.height,
            },
        }
    }

    /// How every page is to be drawn, which is one value the whole reader
    /// agrees on. See [`View`].
    pub fn view(&self) -> View {
        View {
            rotation: self.rotation_now(),
            crop: self.crop_now(),
        }
    }

    /// Turn the document a quarter at a time, taking the crop with it.
    ///
    /// The crop turns rather than being measured again — see [`Crop::turned`]
    /// — and nothing else has to be told: a link and a match are both kept in
    /// the page's own unturned points here, so what changes is where they are
    /// *put*, which [`Layout::whole_size_of`] already answers.
    pub fn turn(&mut self, quarter_turns: i32) {
        let before = self.rotation;
        self.rotation = (self.rotation as i32 + quarter_turns * 90).rem_euclid(360) as u32;
        if self.rotation == before {
            return;
        }
        let mut turns = quarter_turns.rem_euclid(4);
        while turns > 0 {
            self.crop = self.crop.map(Crop::turned);
            turns -= 1;
        }
    }

    pub fn boxes(&self) -> &[Option<PageBox>] {
        &self.boxes
    }

    /// Where a page is, or `None` for a page outside the document or one this
    /// layout has not placed. See [`Layout::boxes`].
    pub fn box_of(&self, index: usize) -> Option<PageBox> {
        self.boxes.get(index).copied().flatten()
    }

    pub fn content_width(&self) -> f64 {
        self.content_width
    }

    pub fn content_height(&self) -> f64 {
        self.content_height
    }

    /// The pages that stand together, in order.
    ///
    /// One each in single mode. In `Cover`, page one is alone and every pair
    /// after it is (even, odd) — which is how a book falls open, page one
    /// being a right-hand page. In `Two` the pairs start from the first page,
    /// which is what a document of slides or a scan of two-up photocopies
    /// wants.
    pub fn rows(&self) -> Vec<Vec<usize>> {
        let count = self.sizes.len();
        if self.spread_now() == Spread::Single {
            return (0..count).map(|index| vec![index]).collect();
        }
        let mut rows = Vec::new();
        let mut index = 0;
        if self.spread_now() == Spread::Cover && count > 0 {
            rows.push(vec![0]);
            index = 1;
        }
        while index < count {
            if index + 1 < count {
                rows.push(vec![index, index + 1]);
            } else {
                rows.push(vec![index]);
            }
            index += 2;
        }
        rows
    }

    /// The row a page is standing in, and the pages standing with it.
    pub fn row_of(&self, index: usize) -> Vec<usize> {
        let count = self.sizes.len();
        match self.spread_now() {
            Spread::Single => vec![index],
            Spread::Cover => {
                if index == 0 {
                    return vec![0];
                }
                let first = if index % 2 == 1 { index } else { index - 1 };
                if first + 1 < count {
                    vec![first, first + 1]
                } else {
                    vec![first]
                }
            }
            Spread::Two => {
                let first = index - (index % 2);
                if first + 1 < count {
                    vec![first, first + 1]
                } else {
                    vec![first]
                }
            }
        }
    }

    /// Work out where every page is. The one place a page's position is
    /// decided, and the only thing that writes `boxes`.
    pub fn relayout(&mut self) {
        self.boxes.clear();
        if self.sizes.is_empty() {
            self.content_width = 0.0;
            self.content_height = 0.0;
            return;
        }
        if let Some(column) = &self.column {
            let width = (self.text_width() * column.zoom).round();
            let sheet = self.sheet();
            self.content_width = self.viewport.width.max(width + 2.0 * sheet);
            let left = ((self.content_width - width) / 2.0).round();
            let guess = column.guess();
            // Each page is a sheet as tall as its text, with the space
            // between two of them that pages have.
            let mut above = PAD_Y + sheet;
            let mut top = above;
            self.boxes = (0..self.sizes.len())
                .map(|index| {
                    let height = column.height(index, guess);
                    let page = PageBox {
                        top,
                        left,
                        width,
                        height,
                        scale: 1.0,
                        above,
                    };
                    above = self.gap + sheet;
                    top += height + sheet + above;
                    Some(page)
                })
                .collect();
            self.content_height = top - above + PAD_Y;
            return;
        }

        let pad_x = if self.fit == Fit::Width { 0.0 } else { PAD_X };
        let available_width = (self.viewport.width - pad_x * 2.0).max(120.0);
        let available_height = (self.viewport.height - PAD_Y * 2.0).max(120.0);

        // One row in paged mode: the row the reader is on, and nothing else
        // laid out at all. Everything downstream works in rows already, so
        // this is the whole of the difference between the two modes.
        let rows = match self.mode_now() {
            Mode::Continuous => self.rows(),
            Mode::Paged => vec![self.row_of(self.current.clamp(1, self.sizes.len()) - 1)],
        };

        // Turned and trimmed once, here, rather than at every one of the six
        // places below that asks a page how big it is. A crop and a rotation
        // are the same kind of fact as a page's size and this is where the
        // layout is allowed to know about them; everything downstream works
        // in these.
        let sizes: Vec<Size> = (0..self.sizes.len())
            .map(|index| self.effective(index))
            .collect();

        // The gap between two pages of a spread is a distance on the screen,
        // like the gap between rows — it is not part of the page and does not
        // grow with the zoom. So it comes off the room available before the
        // scale is worked out, rather than being scaled along with the paper.
        let gaps_in = |row: &[usize]| (row.len() as f64 - 1.0) * self.gap;
        let paper_width = |row: &[usize]| row.iter().map(|&index| sizes[index].width).sum::<f64>();
        let row_height = |row: &[usize]| {
            row.iter()
                .map(|&index| sizes[index].height)
                .fold(0.0f64, f64::max)
        };
        let scale_for = |size: Size, room: f64| -> f64 {
            match self.fit {
                Fit::Width => room / size.width,
                Fit::Page => (room / size.width).min(available_height / size.height),
                Fit::Actual => PDF_TO_CSS_UNITS * self.zoom / self.ui,
            }
        };
        // A page alone in a row of a spread, the cover or an odd last page,
        // is scaled as one page of a pair: filling the width by itself, it
        // would be twice the size of the pages after it.
        let scale_for_row = |row: &[usize]| {
            let alone = row.len() == 1 && self.spread != Spread::Single;
            let (pages, gaps) = if alone {
                (2.0, self.gap)
            } else {
                (1.0, gaps_in(row))
            };
            scale_for(
                Size {
                    width: paper_width(row) * pages,
                    height: row_height(row),
                },
                (available_width - gaps).max(120.0),
            )
        };
        let row_span = |row: &[usize], scale: f64| {
            row.iter()
                .map(|&index| (sizes[index].width * scale).round())
                .sum::<f64>()
                + gaps_in(row)
        };

        let mut width = 0.0f64;
        for row in &rows {
            width = width.max(row_span(row, scale_for_row(row)));
        }
        self.content_width = width.max(available_width) + pad_x * 2.0;

        let mut boxes: Vec<Option<PageBox>> = vec![None; self.sizes.len()];
        let mut top = PAD_Y;
        let mut above = PAD_Y;
        for row in &rows {
            let scale = scale_for_row(row);
            let across = row_span(row, scale);
            let mut left = ((self.content_width - across) / 2.0).round();
            let mut tallest = 0.0f64;
            for &index in row {
                let size = sizes[index];
                let page_width = (size.width * scale).round();
                let page_height = (size.height * scale).round();
                boxes[index] = Some(PageBox {
                    top,
                    left,
                    width: page_width,
                    height: page_height,
                    scale,
                    above,
                });
                left += page_width + self.gap;
                tallest = tallest.max(page_height);
            }
            top += tallest + self.gap;
            above = self.gap;
        }
        self.boxes = boxes;
        self.content_height = (top - self.gap + PAD_Y).max(0.0);
    }

    /* Both searches below assume `boxes` runs in order down the page and has
    no holes, which is true in continuous mode and is why neither is used
    in paged mode — there, one page is laid out and the rest of the array
    is empty. A hole stops the search, so a caller that reaches one anyway
    gets an answer rather than a panic. */

    /// The first page whose bottom edge is at or below `y`.
    pub fn first_box_ending_after(&self, y: f64) -> usize {
        let mut low = 0isize;
        let mut high = self.boxes.len() as isize - 1;
        let mut found = self.boxes.len();
        while low <= high {
            let middle = ((low + high) / 2) as usize;
            if self.boxes[middle].is_none() {
                break;
            }
            // The *row's* bottom, which is what runs in order: side by side,
            // a short page ends above the tall one before it, and a search on
            // the page's own bottom stepped past a tall page still on screen.
            let bottom = self
                .row_of(middle)
                .into_iter()
                .filter_map(|index| self.boxes.get(index).copied().flatten())
                .map(|page| page.top + page.height)
                .fold(f64::MIN, f64::max);
            if bottom >= y {
                found = middle;
                high = middle as isize - 1;
            } else {
                low = middle as isize + 1;
            }
        }
        found
    }

    /// The last page whose top edge is at or above `y`; page one if none is.
    pub fn last_box_starting_above(&self, y: f64) -> usize {
        let mut low = 0isize;
        let mut high = self.boxes.len() as isize - 1;
        let mut found = 0usize;
        while low <= high {
            let middle = ((low + high) / 2) as usize;
            let Some(page) = self.boxes[middle] else {
                break;
            };
            if page.top <= y {
                found = middle;
                low = middle as isize + 1;
            } else {
                high = middle as isize - 1;
            }
        }
        found
    }

    /// The pages that should be in the document at this scroll position.
    ///
    /// Boxes are in order down the page, so the visible run is found rather
    /// than looked for: scanning all of them cost a pass over the whole
    /// document on every frame of every scroll — nine hundred pages of work to
    /// discover that three of them are on screen.
    pub fn mounted(&self, scroll_top: f64) -> Vec<usize> {
        if self.boxes.is_empty() {
            return Vec::new();
        }
        // One page is laid out and the rest of `boxes` is empty, so there is
        // nothing to search for.
        if self.mode_now() == Mode::Paged {
            let index = self.current.clamp(1, self.sizes.len()) - 1;
            return self
                .row_of(index)
                .into_iter()
                .filter(|&index| self.boxes[index].is_some())
                .collect();
        }
        let height = self.viewport.height;
        let from = scroll_top - height * OVERSCAN;
        let to = scroll_top + height * (1.0 + OVERSCAN);
        let mut wanted = Vec::new();
        let mut index = self.first_box_ending_after(from);
        // From the start of its row: the search answers with any page of it.
        if index < self.boxes.len() {
            index = self.row_of(index)[0];
        }
        while index < self.boxes.len() {
            let Some(page) = self.boxes[index] else { break };
            if page.top > to {
                break;
            }
            wanted.push(index);
            index += 1;
        }
        if wanted.len() > MOUNTED_MOST {
            // Past the cap, the pages kept are those around the top of the
            // window, so what is on screen is mounted before the overscan
            // above it. A row is kept whole or not at all.
            let seen = self.first_box_ending_after(scroll_top);
            let at = wanted.partition_point(|&index| index < seen);
            let mut start = at.saturating_sub(MOUNTED_MOST / 4);
            start = start.min(wanted.len() - MOUNTED_MOST);
            while self.row_of(wanted[start])[0] != wanted[start] {
                start += 1;
            }
            let mut end = (start + MOUNTED_MOST).min(wanted.len());
            while end < wanted.len() && self.row_of(wanted[end])[0] != wanted[end] {
                end -= 1;
            }
            wanted.truncate(end);
            wanted.drain(..start);
        }
        wanted
    }

    /// Which page the reader is on: the row a third of the way down the
    /// window, and then the left-hand page of it — two pages standing side by
    /// side share a top, so the search finds the right-hand one, and a reader
    /// looking at a spread is on the page it opens at. One-based.
    pub fn page_at(&self, scroll_top: f64) -> usize {
        if self.boxes.is_empty() {
            return 1;
        }
        // In paged mode nothing is derived from the scroll offset: the page
        // the reader is on is the page that is laid out, and it changes by
        // being turned.
        if self.mode_now() == Mode::Paged {
            return self.row_of(self.current.clamp(1, self.sizes.len()) - 1)[0] + 1;
        }
        // **The end of the document is on its last page**, however short the
        // last row: a probe a third of the way down stops above a two-up
        // deck's final row, and the count never reached the end.
        let max = self.max_scroll();
        if max >= 1.0 && scroll_top >= max - 1.0 {
            return self.row_of(self.sizes.len() - 1)[0] + 1;
        }
        let probe = match self.column {
            // A page as text may be a few lines, so the first in the window
            // counts, unless only its last line is left. The margins of a
            // sheet zoomed far in are taller than the window.
            Some(_) => {
                let margins = self.gap + self.sheet() * 2.0 + PAD_Y;
                scroll_top + margins.min(self.viewport.height * 0.5)
            }
            None => scroll_top + self.viewport.height * 0.35,
        };
        self.row_of(self.last_box_starting_above(probe))[0] + 1
    }

    /// Where the reader is, in a form that survives a relayout.
    pub fn anchor(&self, scroll_top: f64) -> Anchor {
        if self.boxes.is_empty() {
            return Anchor {
                page: 1,
                offset: 0.0,
            };
        }
        let index = match self.mode_now() {
            Mode::Paged => self.current.clamp(1, self.sizes.len()) - 1,
            // The tallest page of the row, so the offset is a fraction of
            // something the scroll position is actually inside: beside a
            // short page, two thirds down the tall one would clamp to the
            // short one's bottom and come back well above where the reader
            // was.
            Mode::Continuous => {
                let mut found = self.last_box_starting_above(scroll_top);
                // **In the space above a page is on that page**, because that
                // is where landing on it puts the scroll: read as the bottom of
                // the page before, going to page 5 twice would be a jump from
                // 4.
                let next = self.row_of(found).last().map_or(found, |&last| last + 1);
                if let Some(Some(page)) = self.boxes.get(next) {
                    if scroll_top >= page.top - page.above - 0.5 {
                        found = next;
                    }
                }
                // Of two pages of the same height, the first: the one the
                // toolbar names.
                self.row_of(found)
                    .into_iter()
                    .rev()
                    .filter(|&index| self.boxes.get(index).copied().flatten().is_some())
                    .max_by(|&a, &b| {
                        let height = |i: usize| self.boxes[i].map_or(0.0, |p| p.height);
                        height(a).total_cmp(&height(b))
                    })
                    .unwrap_or(found)
            }
        };
        let Some(page) = self.boxes[index] else {
            return Anchor {
                page: index + 1,
                offset: 0.0,
            };
        };
        // Offset 0 is *landing* on the page, which [`Layout::scroll_target`]
        // reads as the space above it too. Anywhere else in that space, or
        // exactly on the page's top edge, is said as it is — negative, or a
        // hair past 0 — or every relayout moved it up by the space.
        let offset = if (scroll_top - (page.top - page.above)).abs() < 0.5 {
            0.0
        } else {
            // The margins of a sheet of text can be taller than its text.
            let height = page.height.max(1.0);
            let (first, last) = (-page.above.max(height), height + self.sheet());
            match (scroll_top - page.top).clamp(first, last) / height {
                0.0 => f64::EPSILON,
                offset => offset,
            }
        };
        Anchor {
            page: index + 1,
            offset,
        }
    }

    /// Where the scroller has to be for a page to be at the top of the window.
    ///
    /// Landing on a page means the space above it starts at the top of the
    /// window and the page follows.
    pub fn scroll_target(&self, anchor: Anchor) -> f64 {
        let index = anchor.page.clamp(1, self.pages().max(1)) - 1;
        let Some(page) = self.box_of(index) else {
            return 0.0;
        };
        let target = page.top + anchor.offset * page.height
            - if anchor.offset == 0.0 {
                page.above
            } else {
                0.0
            };
        target.clamp(0.0, self.max_scroll())
    }

    pub fn max_scroll(&self) -> f64 {
        (self.content_height - self.viewport.height).max(0.0)
    }

    /// How far there is to go across, which is nothing at all unless the
    /// reader has zoomed past the width of the window.
    ///
    /// A page narrower than the window is centred in it, and a page wider
    /// than the window scrolls. The pages are placed absolutely against a box
    /// this file sizes, so both are arithmetic here. See
    /// `Viewer::across` in the app.
    pub fn max_scroll_x(&self) -> f64 {
        (self.content_width - self.viewport.width).max(0.0)
    }

    /// Where a rectangle on a page lands on the screen: CSS pixels, from the
    /// top left of that page's box.
    ///
    /// **The one place a link, a match or a mark meets the rotation and the
    /// crop.** Everything above keeps its rectangles in the page's own
    /// unturned points, which is what the renderer answered in, and they stay
    /// good through a turn and a trim because nothing wrote the turn into
    /// them.
    ///
    /// In the text view it is the rectangle around everything
    /// [`Layout::places_on`] answers, or a place with no width beside the
    /// text if that is nothing.
    pub fn place_on(&self, index: usize, rect: Rect) -> Rect {
        let Some(page) = self.box_of(index) else {
            return rect;
        };
        if self.column.is_some() {
            let places = self.places_on(index, rect);
            let around = places.iter().copied().reduce(|a, b| {
                let (left, top) = (a.left.min(b.left), a.top.min(b.top));
                Rect {
                    left,
                    top,
                    width: (a.left + a.width).max(b.left + b.width) - left,
                    height: (a.top + a.height).max(b.top + b.height) - top,
                }
            });
            return around.unwrap_or_else(|| Rect {
                left: 0.0,
                top: self.flow(index).map_or(0.0, |flow| flow.down(rect.top)),
                width: 0.0,
                height: 0.0,
            });
        }
        let shown = self.shown_points(index, rect);
        Rect {
            left: shown.left * page.scale,
            top: shown.top * page.scale,
            width: shown.width * page.scale,
            height: shown.height * page.scale,
        }
    }

    /// Every part of the screen a rectangle on a page lands on, as
    /// [`Layout::place_on`] says it: one for a page, and in the text view one
    /// for each line its letters are on, or none if they are not shown.
    pub fn places_on(&self, index: usize, rect: Rect) -> Vec<Rect> {
        match (&self.column, self.flow(index)) {
            (None, _) => vec![self.place_on(index, rect)],
            (Some(_), None) => Vec::new(),
            (Some(_), Some(flow)) => flow.places(rect),
        }
    }

    /// A rectangle on a page as fractions of the part of the page the reader
    /// sees, turned and trimmed: left, top, right and bottom. Unlike
    /// [`Layout::place_on`], it does not need the page to have a box, which a
    /// page has not in paged mode unless it is the one on screen.
    pub fn shown_fractions(&self, index: usize, rect: Rect) -> [f32; 4] {
        let shown = self.shown_points(index, rect);
        let size = self.effective(index);
        let (across, down) = (size.width.max(1.0), size.height.max(1.0));
        [
            (shown.left / across) as f32,
            (shown.top / down) as f32,
            ((shown.left + shown.width) / across) as f32,
            ((shown.top + shown.height) / down) as f32,
        ]
    }

    /// A rectangle on a page as a crop of the whole page turned as the
    /// reader has it, which is how a part of the page is drawn by itself.
    pub fn turned_crop(&self, index: usize, rect: Rect) -> Crop {
        let turned = self.turned_points(index, rect);
        let size = self.whole_size_of(index);
        let (across, down) = (size.width.max(1.0), size.height.max(1.0));
        Crop {
            x: turned.left / across,
            y: turned.top / down,
            width: turned.width / across,
            height: turned.height / down,
        }
    }

    /// A rectangle on a page in the page's points, turned and then moved by
    /// whatever the crop takes off the top and the left.
    fn shown_points(&self, index: usize, rect: Rect) -> Rect {
        let turned = self.turned_points(index, rect);
        // Moved by however much of the turned page the crop took off its top
        // and its left.
        let size = self.whole_size_of(index);
        let (offset_x, offset_y) = match self.crop_now() {
            Some(crop) => (crop.x * size.width, crop.y * size.height),
            None => (0.0, 0.0),
        };
        Rect {
            left: turned.left - offset_x,
            top: turned.top - offset_y,
            ..turned
        }
    }

    /// A rectangle on a page in the page's points, turned as the reader has
    /// the page turned.
    fn turned_points(&self, index: usize, rect: Rect) -> Rect {
        let whole = self.sizes[index];
        let Rect {
            left,
            top,
            width,
            height,
        } = rect;
        // A quarter clockwise takes the left edge to the top, which is the
        // same rotation `Crop::turned` does in fractions.
        match self.rotation_now() {
            90 => Rect {
                left: whole.height - top - height,
                top: left,
                width: height,
                height: width,
            },
            180 => Rect {
                left: whole.width - left - width,
                top: whole.height - top - height,
                width,
                height,
            },
            270 => Rect {
                left: top,
                top: whole.width - left - width,
                width: height,
                height: width,
            },
            _ => rect,
        }
    }

    /// The same place on the page under another crop: `anchor` is a fraction
    /// of the page as this layout trims it, and the answer is the fraction
    /// that shows the same line under `crop`. Keeping the fraction instead
    /// would put the reader a margin's height away from where they were
    /// reading.
    pub fn recropped(&self, anchor: Anchor, crop: Option<Crop>) -> Anchor {
        match self.column {
            Some(_) => anchor,
            None => self.page_recropped(anchor, crop),
        }
    }

    /// The same for a place on a page as it is printed, also while the text
    /// view is on.
    pub fn page_recropped(&self, anchor: Anchor, crop: Option<Crop>) -> Anchor {
        between(anchor, self.crop, crop)
    }

    /// A place on the page as this layout shows it, said of the whole page
    /// standing upright — which is how a place is kept, because a document
    /// is opened untrimmed and its margins are measured afterwards, and a
    /// turn is not kept at all. Kept trimmed, every reopen would be trimmed
    /// twice and land a margin's height off.
    ///
    /// A quarter turn puts the page's height across the screen, so a place
    /// down a page turned on its side is kept as the page's top.
    ///
    /// In the text view it is where the line at that place is printed.
    pub fn kept(&self, anchor: Anchor) -> Anchor {
        if self.column.is_some() {
            let index = anchor.page.saturating_sub(1);
            let printed = (self.flow(index).filter(|_| anchor.offset != 0.0)).and_then(|flow| {
                let (_, y) = flow.unplace(0.0, anchor.offset * flow.height)?;
                Some(y / self.sizes[index].height.max(1.0))
            });
            return Anchor {
                offset: printed.unwrap_or(0.0),
                ..anchor
            };
        }
        self.page_kept(anchor)
    }

    /// The same for a place on a page as it is printed, also while the text
    /// view is on.
    pub fn page_kept(&self, anchor: Anchor) -> Anchor {
        let whole = between(anchor, self.crop, None);
        Anchor {
            offset: upright(whole.offset, self.rotation),
            ..whole
        }
    }

    /// [`Layout::kept`] backwards: a kept place, said of this layout.
    pub fn from_kept(&self, anchor: Anchor) -> Anchor {
        if self.column.is_some() {
            let offset = self.flowed(anchor.page.saturating_sub(1), anchor.offset);
            return Anchor { offset, ..anchor };
        }
        self.page_from_kept(anchor)
    }

    /// [`Layout::page_kept`] backwards.
    pub fn page_from_kept(&self, anchor: Anchor) -> Anchor {
        let turned = Anchor {
            offset: upright(anchor.offset, self.rotation),
            ..anchor
        };
        between(turned, None, self.crop)
    }

    /// A place down a page as the document states it — a fraction of the
    /// page's own unturned height, which is what a link or a contents entry
    /// carries — as a fraction of the box the reader sees, turned and
    /// trimmed. Applied as it comes, a heading 12% down a page with 9% trimmed
    /// off its top would land above the window.
    ///
    /// In the text view it is the fraction of the page as text, which is why
    /// it takes the page, one-based.
    ///
    /// A quarter turn puts the page's height across the screen, and a
    /// destination says nothing about where across it lands, so that is the
    /// top of the page. Nought stays nought: landing on the space above a
    /// page is what [`Layout::scroll_target`] does with it.
    pub fn shown_down(&self, page: usize, down: f64) -> f64 {
        if down == 0.0 {
            return 0.0;
        }
        if self.column.is_some() {
            return self.flowed(page.saturating_sub(1), down);
        }
        let turned = match self.rotation_now() {
            0 => down,
            180 => 1.0 - down,
            _ => return 0.0,
        };
        let shown = match self.crop_now() {
            Some(crop) => (turned - crop.y) / crop.height.max(0.01),
            None => turned,
        };
        shown.clamp(0.0, 0.95)
    }

    /// A fraction of a page's height as it is printed, as the fraction of its
    /// height as text where the line printed there is. The page's top is its
    /// top, and so is everything on a page that has not been set yet.
    fn flowed(&self, index: usize, down: f64) -> f64 {
        match self.flow(index).filter(|_| down != 0.0) {
            Some(flow) => flow.down(down * self.sizes[index].height) / flow.height.max(1.0),
            None => 0.0,
        }
    }

    /// [`Layout::place_on`] backwards: a point on the screen, in CSS pixels
    /// from the top left of a page's box, said in the page's own unturned
    /// points.
    ///
    /// The pointer is the one thing that arrives in the wrong space. Everything
    /// else starts in the page's own points and goes *out* through `place_on`
    /// once; a click starts on the screen and has to come back through the same
    /// crop and rotation, or a page turned on its side selects the words that
    /// were under the pointer before it was turned.
    ///
    /// The inverse rather than a search for the rectangle containing the point:
    /// a character's box is eight points wide, so a point in the gap between
    /// words or the leading between lines is in none of them. Inverting gives
    /// every point an answer and leaves *which character* to
    /// [`crate::select::caret_at`], which has the whole page in hand.
    pub fn unplace_on(&self, index: usize, x: f64, y: f64) -> (f64, f64) {
        let Some(page) = self.box_of(index) else {
            return (x, y);
        };
        if self.column.is_some() {
            return (self.flow(index))
                .and_then(|flow| flow.unplace(x, y))
                .unwrap_or_default();
        }
        // Out of the crop first, because it was applied last.
        let size = self.whole_size_of(index);
        let (offset_x, offset_y) = match self.crop_now() {
            Some(crop) => (crop.x * size.width, crop.y * size.height),
            None => (0.0, 0.0),
        };
        let scale = if page.scale == 0.0 { 1.0 } else { page.scale };
        let turned_x = x / scale + offset_x;
        let turned_y = y / scale + offset_y;
        // And then back the other way round the turn.
        let whole = self.sizes[index];
        match self.rotation_now() {
            90 => (turned_y, whole.height - turned_x),
            180 => (whole.width - turned_x, whole.height - turned_y),
            270 => (whole.width - turned_y, turned_x),
            _ => (turned_x, turned_y),
        }
    }

    /// Which page a point in the content is on, and where on it — CSS pixels
    /// from the top left of that page's box.
    ///
    /// **The point is never outside a page.** A sweep that leaves the paper —
    /// into the gutter between two pages of a spread, into the grey either
    /// side, past the last page of the document — is still a sweep, and a
    /// reader dragging down the margin means "carry on down the text". So the
    /// nearest page is chosen and the point is clamped into it, which is what
    /// makes dragging into the space below a page select to the end of it.
    ///
    /// `None` only when there is nothing laid out at all.
    pub fn page_at_point(&self, x: f64, y: f64) -> Option<(usize, f64, f64)> {
        let mut nearest: Option<(f64, usize, PageBox)> = None;
        for (index, page) in self.boxes.iter().enumerate() {
            // A hole, which is every page but one in paged mode.
            let Some(page) = page else { continue };
            let dx = if x < page.left {
                page.left - x
            } else if x > page.left + page.width {
                x - page.left - page.width
            } else {
                0.0
            };
            let dy = if y < page.top {
                page.top - y
            } else if y > page.top + page.height {
                y - page.top - page.height
            } else {
                0.0
            };
            // Vertical first, as it is in `caret_at` and for the same reason:
            // two pages side by side are one line of the document, and a
            // point between them belongs to the one it is level with rather
            // than to the row above.
            let distance = dy * 1000.0 + dx;
            if nearest.is_none_or(|(best, _, _)| distance < best) {
                nearest = Some((distance, index, *page));
            }
        }
        let (_, index, page) = nearest?;
        Some((
            index,
            (x - page.left).clamp(0.0, page.width),
            (y - page.top).clamp(0.0, page.height),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The text view lays out what has been set, guesses the rest, and
    /// changes none of the reader's settings for pages.
    #[test]
    fn a_document_as_text_is_one_column() {
        let mut layout = reader(10);
        layout.spread = Spread::Two;
        layout.mode = Mode::Paged;
        layout.rotation = 90;
        layout.crop = Some(Crop {
            x: 0.1,
            y: 0.1,
            width: 0.8,
            height: 0.8,
        });
        layout.relayout();
        layout.column = Some(Column::new(600.0, 1.0, 10));
        let small = crate::flow::tests::small();
        assert!((layout.column.as_mut().unwrap()).set(3, 200.0, Arc::new(small)));
        layout.relayout();
        assert!(layout.boxes().iter().all(|page| page.is_some()));
        let page = layout.box_of(3).unwrap();
        assert_eq!((page.left, page.width, page.height), (150.0, 600.0, 200.0));
        // The others are taken to be as tall as the one that has been set.
        let sheet = 200.0 + 2.0 * SHEET + layout.gap;
        assert_eq!(layout.box_of(9).unwrap().top, PAD_Y + SHEET + 9.0 * sheet);
        // A place in the margin under the text is that place, also when the
        // pages before it have found their sizes.
        let under = layout.box_of(3).unwrap().top + 230.0;
        assert_eq!(layout.scroll_target(layout.anchor(under)), under);
        // The second line of text is printed on the first line of the page,
        // and what is printed there is on the first of its lines.
        let kept = layout.kept(Anchor {
            page: 4,
            offset: 0.2,
        });
        assert!((kept.offset - 205.0 / 792.0).abs() < 0.01, "{kept:?}");
        assert_eq!(layout.shown_down(4, 298.0 / 792.0), 0.5);
        // A page that has not been set has no place for a rectangle.
        let rect = Rect {
            left: 0.0,
            top: 0.0,
            width: 600.0,
            height: 700.0,
        };
        assert!(layout.places_on(2, rect).is_empty());
        assert_eq!(layout.places_on(3, rect).len(), 4);

        // In a narrow window the margins give way to the lines.
        let wide = layout.viewport.width;
        assert_eq!((layout.sheet(), layout.text_width()), (SHEET, 600.0));
        layout.viewport.width = 690.0;
        assert_eq!((layout.sheet(), layout.text_width()), (45.0, 600.0));
        layout.viewport.width = 480.0;
        assert_eq!((layout.sheet(), layout.text_width()), (SHEET_LEAST, 408.0));
        layout.viewport.width = wide;

        // Zoomed, everything on a sheet is as much larger, and a sheet wider
        // than the window can be moved across under it.
        let small = crate::flow::tests::small().scaled(2.0);
        let column = layout.column.as_mut().unwrap();
        column.zoom = 2.0;
        assert!(!column.set(3, 200.0, Arc::new(small)));
        layout.relayout();
        let page = layout.box_of(3).unwrap();
        assert_eq!((page.width, page.height), (1200.0, 400.0));
        assert_eq!(page.left, 2.0 * SHEET);
        assert_eq!(layout.max_scroll_x(), 1200.0 + 4.0 * SHEET - 900.0);
        assert_eq!(layout.shown_down(4, 298.0 / 792.0), 0.5);

        layout.column = None;
        assert_eq!(layout.spread_now(), Spread::Two);
        assert_eq!(layout.view().rotation, 90);
    }

    fn letter(count: usize) -> Vec<Size> {
        (0..count)
            .map(|_| Size {
                width: 612.0,
                height: 792.0,
            })
            .collect()
    }

    fn reader(count: usize) -> Layout {
        let mut layout = Layout::new(letter(count));
        layout.viewport = Size {
            width: 900.0,
            height: 700.0,
        };
        layout.relayout();
        layout
    }

    #[test]
    fn a_page_alone_in_a_spread_is_the_size_of_a_page_in_a_pair() {
        // The last page is alone: with a cover, the rows are one, two and
        // three, and four; without one, one and two, three and four, and five.
        for (spread, count) in [(Spread::Cover, 4), (Spread::Two, 5)] {
            let mut layout = reader(count);
            layout.spread = spread;
            layout.relayout();
            let paired = layout.box_of(1).unwrap().width;
            let last = layout.box_of(count - 1).unwrap().width;
            assert_eq!(last, paired, "{spread:?}");
            assert_eq!(layout.box_of(0).unwrap().width, paired, "{spread:?}");
        }
    }

    #[test]
    fn fit_width_uses_the_whole_window() {
        let layout = reader(3);
        // No side margin in fit width: the content is exactly as wide as the
        // viewport, which is the fault the `padX` conditional exists to fix.
        assert_eq!(layout.content_width(), 900.0);
        assert_eq!(layout.box_of(0).unwrap().width, 900.0);
        assert_eq!(layout.box_of(0).unwrap().left, 0.0);
    }

    #[test]
    fn fit_page_keeps_the_margin_and_fits_the_height() {
        let mut layout = reader(3);
        layout.fit = Fit::Page;
        layout.relayout();
        let page = layout.box_of(0).unwrap();
        assert!(page.height <= 700.0 - PAD_Y * 2.0 + 0.5, "{page:?}");
        assert!(
            page.left >= PAD_X,
            "a fitted page keeps its margin: {page:?}"
        );
    }

    #[test]
    fn the_first_page_starts_below_the_top_margin() {
        let layout = reader(3);
        assert_eq!(layout.box_of(0).unwrap().top, PAD_Y);
        assert_eq!(layout.box_of(0).unwrap().above, PAD_Y);
        // And every page after it is a gap below the one before, which is the
        // other number `above` has to hold.
        assert_eq!(layout.box_of(1).unwrap().above, layout.gap);
    }

    #[test]
    fn landing_on_a_page_lands_on_the_space_above_it() {
        let layout = reader(5);
        for page in 1..=5 {
            let top = layout.scroll_target(Anchor { page, offset: 0.0 });
            let index = page - 1;
            let want = (layout.box_of(index).unwrap().top - layout.box_of(index).unwrap().above)
                .min(layout.max_scroll());
            assert!((top - want).abs() < 0.001, "page {page}: {top} vs {want}");
        }
    }

    #[test]
    fn the_searches_agree_with_a_scan() {
        let layout = reader(40);
        for y in (0..40_000).step_by(137).map(|y| y as f64) {
            let first = layout.first_box_ending_after(y);
            let scanned = layout
                .boxes()
                .iter()
                .position(|page| page.is_some_and(|page| page.top + page.height >= y))
                .unwrap_or(layout.pages());
            assert_eq!(first, scanned, "first ending after {y}");

            let last = layout.last_box_starting_above(y);
            let scanned = layout
                .boxes()
                .iter()
                .rposition(|page| page.is_some_and(|page| page.top <= y))
                .unwrap_or(0);
            assert_eq!(last, scanned, "last starting above {y}");
        }
    }

    /// Side by side, a tall page beside a short one: the short one ends far
    /// above the tall one, and the tall one is still what is on screen.
    #[test]
    fn a_tall_page_beside_a_short_one_stays_mounted() {
        let size = |width, height| Size { width, height };
        let mut layout = Layout::new(vec![
            size(300.0, 3000.0),
            size(300.0, 300.0),
            size(300.0, 300.0),
            size(300.0, 300.0),
        ]);
        layout.viewport = size(900.0, 700.0);
        layout.spread = Spread::Two;
        layout.relayout();
        let tall = layout.box_of(0).unwrap();
        let mounted = layout.mounted(tall.top + tall.height * 0.6);
        assert!(mounted.contains(&0), "{mounted:?}");
    }

    #[test]
    fn a_place_down_the_tall_page_of_a_spread_survives_a_relayout() {
        let size = |width, height| Size { width, height };
        // The tall page on the left: the last box starting above the scroll
        // position is the short one beside it.
        let mut layout = Layout::new(vec![size(300.0, 3000.0), size(300.0, 300.0)]);
        layout.viewport = size(900.0, 700.0);
        layout.spread = Spread::Two;
        layout.relayout();
        let tall = layout.box_of(0).unwrap();
        let at = tall.top + tall.height * 0.6;
        let anchor = layout.anchor(at);
        assert!(
            (layout.scroll_target(anchor) - at).abs() < 1.0,
            "{anchor:?}"
        );
    }

    /// Pages too short to see, with no gap between them, all sit at the
    /// same place, and only so many of them are mounted.
    #[test]
    fn pages_too_short_to_see_are_not_all_mounted() {
        // A pixel tall, so the overscan above the window alone holds more
        // pages than the cap.
        let page = Size {
            width: 612.0,
            height: 0.7,
        };
        let mut layout = Layout::new(vec![page; 5000]);
        layout.viewport = Size {
            width: 900.0,
            height: 700.0,
        };
        layout.gap = 0.0;
        layout.relayout();
        assert_eq!(layout.mounted(0.0).len(), MOUNTED_MOST);
        // Further down, what is on screen is mounted, not only the overscan
        // above it.
        let top = layout.boxes[2000].unwrap().top;
        let mounted = layout.mounted(top);
        assert_eq!(mounted.len(), MOUNTED_MOST);
        assert!(mounted.contains(&2000), "{:?}", mounted.first());
    }

    #[test]
    fn only_the_pages_near_the_viewport_are_mounted() {
        let layout = reader(400);
        let mounted = layout.mounted(0.0);
        // A four-hundred page book is a handful of pages in the document, and
        // the number is bounded by the screen rather than by the book.
        assert!(mounted.len() < 8, "{} pages mounted", mounted.len());
        assert_eq!(mounted[0], 0);

        let deep = layout.scroll_target(Anchor {
            page: 200,
            offset: 0.0,
        });
        let mounted = layout.mounted(deep);
        assert!(mounted.contains(&199), "{mounted:?}");
        assert!(mounted.len() < 8, "{} pages mounted", mounted.len());

        // Every mounted page is within the overscan band, and no page outside
        // it is mounted: the two halves of the same claim.
        let from = deep - layout.viewport.height * OVERSCAN;
        let to = deep + layout.viewport.height * (1.0 + OVERSCAN);
        for (index, page) in layout.boxes().iter().flatten().enumerate() {
            let near = page.top + page.height >= from && page.top <= to;
            assert_eq!(near, mounted.contains(&index), "page {index}");
        }
    }

    #[test]
    fn the_page_being_read_is_the_one_a_third_down() {
        let layout = reader(10);
        assert_eq!(layout.page_at(0.0), 1);
        let at = layout.scroll_target(Anchor {
            page: 4,
            offset: 0.0,
        });
        assert_eq!(layout.page_at(at), 4);
    }

    #[test]
    fn a_destination_is_placed_on_the_page_as_it_is_shown() {
        let mut layout = reader(3);
        assert_eq!(layout.shown_down(1, 0.3), 0.3);
        layout.crop = Some(Crop {
            x: 0.1,
            y: 0.1,
            width: 0.8,
            height: 0.8,
        });
        assert!((layout.shown_down(1, 0.3) - 0.25).abs() < 1e-9);
        assert_eq!(layout.shown_down(1, 0.05), 0.0, "in the trimmed margin");
        assert_eq!(layout.shown_down(1, 0.0), 0.0);
        layout.crop = None;
        layout.rotation = 180;
        assert!((layout.shown_down(1, 0.3) - 0.7).abs() < 1e-9);
    }

    /// Trimming keeps the line the reader was on, not the fraction of the box.
    #[test]
    fn trimming_keeps_the_line_being_read() {
        let layout = reader(3);
        let crop = Some(Crop {
            x: 0.1,
            y: 0.2,
            width: 0.8,
            height: 0.6,
        });
        let at = Anchor {
            page: 2,
            offset: 0.5,
        };
        let trimmed = layout.recropped(at, crop);
        assert_eq!(trimmed.page, 2);
        assert!(
            (trimmed.offset - 0.5).abs() < 1e-9,
            "the middle stays the middle"
        );
        let at = Anchor {
            page: 2,
            offset: 0.35,
        };
        assert!((layout.recropped(at, crop).offset - 0.25).abs() < 1e-9);
    }

    /// The top of a page stays the top of it when the margins are trimmed,
    /// and a place in the margin that goes is the top of what is left.
    #[test]
    fn trimming_at_the_top_of_a_page_stays_on_it() {
        let layout = reader(3);
        let crop = Some(Crop {
            x: 0.1,
            y: 0.2,
            width: 0.8,
            height: 0.6,
        });
        let top = Anchor {
            page: 2,
            offset: 0.0,
        };
        assert_eq!(layout.recropped(top, crop), top);
        let margin = Anchor {
            page: 2,
            offset: 0.1,
        };
        assert_eq!(layout.recropped(margin, crop).offset, 0.0);
    }

    /// Two-up at a small zoom: the last row is short, and the probe a third
    /// down stopped above it with the reader scrolled to the very end.
    #[test]
    fn the_end_of_the_document_is_its_last_page() {
        let mut layout = reader(40);
        layout.spread = Spread::Two;
        layout.fit = Fit::Actual;
        layout.zoom = 0.4;
        layout.relayout();
        assert_eq!(layout.page_at(layout.max_scroll()), 39);
    }

    /// Landing on a page is being on it, not at the bottom of the one before.
    #[test]
    fn landing_on_a_page_is_on_that_page() {
        let mut layout = reader(20);
        for spread in [Spread::Single, Spread::Cover] {
            layout.spread = spread;
            layout.relayout();
            for page in [2, 5, 7] {
                let landed = layout.anchor(layout.scroll_target(Anchor { page, offset: 0.0 }));
                let row = layout.row_of(page - 1);
                assert!(
                    row.contains(&(landed.page - 1)),
                    "{spread:?} {page} {landed:?}"
                );
                assert_eq!(landed.offset, 0.0, "{spread:?} {page}");
            }
        }
    }

    #[test]
    fn an_anchor_survives_a_change_of_scale() {
        let mut layout = reader(20);
        let before = layout.anchor(layout.scroll_target(Anchor {
            page: 7,
            offset: 0.25,
        }));
        assert_eq!(before.page, 7);
        layout.fit = Fit::Actual;
        layout.zoom = 2.0;
        layout.relayout();
        let after = layout.anchor(layout.scroll_target(before));
        assert_eq!(after.page, 7);
        assert!((after.offset - before.offset).abs() < 0.01, "{after:?}");
    }

    #[test]
    fn a_place_on_a_page_top_or_in_the_gap_does_not_creep_up() {
        let layout = reader(20);
        let top = layout.box_of(6).unwrap().top;
        for at in [top, top - 2.0] {
            let there = layout.scroll_target(layout.anchor(at));
            assert!((there - at).abs() < 0.01, "{at} came back as {there}");
        }
    }

    #[test]
    fn a_cover_spread_opens_the_way_a_book_does() {
        let mut layout = reader(6);
        layout.spread = Spread::Cover;
        layout.relayout();
        assert_eq!(
            layout.rows(),
            vec![vec![0], vec![1, 2], vec![3, 4], vec![5]]
        );
        // Two pages side by side share a top exactly, which is the case
        // `above` and `page_at` are both careful about.
        assert_eq!(layout.box_of(1).unwrap().top, layout.box_of(2).unwrap().top);
        assert_eq!(layout.row_of(2), vec![1, 2]);
        // The gap between them is a distance on the screen: the pair spans
        // both pages and one gap, and no more.
        let left = layout.box_of(1).unwrap();
        let right = layout.box_of(2).unwrap();
        assert_eq!(right.left - (left.left + left.width), layout.gap);
    }

    #[test]
    fn turning_the_document_turns_every_page() {
        let mut layout = reader(3);
        let upright = layout.box_of(0).unwrap();
        layout.turn(1);
        layout.relayout();
        let sideways = layout.box_of(0).unwrap();
        assert_eq!(layout.rotation, 90);
        // Fit width, so both are as wide as the window and the height is
        // what says the page turned: a letter page on its side is shorter
        // than it is wide by exactly the ratio it was taller.
        assert_eq!(sideways.width, upright.width);
        assert!(
            (sideways.height / sideways.width - 612.0 / 792.0).abs() < 0.01,
            "{sideways:?}"
        );
        // Four quarters is where it started, and the page's own size is never
        // touched: it is the document's, not the reader's.
        layout.turn(3);
        layout.relayout();
        assert_eq!(layout.rotation, 0);
        assert_eq!(layout.box_of(0).unwrap(), upright);
        assert_eq!(
            layout.size_of(0),
            Size {
                width: 612.0,
                height: 792.0
            }
        );
    }

    #[test]
    fn a_crop_takes_the_margins_off_the_layout() {
        let mut layout = reader(3);
        let whole = layout.box_of(0).unwrap();
        layout.crop = Some(Crop {
            x: 0.1,
            y: 0.2,
            width: 0.8,
            height: 0.6,
        });
        layout.relayout();
        let trimmed = layout.box_of(0).unwrap();
        // Fit width again, so the width is the window either way and the
        // shape is what moved: 612 × 0.8 by 792 × 0.6.
        assert_eq!(trimmed.width, whole.width);
        let want = (792.0 * 0.6) / (612.0 * 0.8);
        assert!(
            (trimmed.height / trimmed.width - want).abs() < 0.01,
            "{trimmed:?}"
        );
    }

    #[test]
    fn a_rectangle_on_the_page_goes_where_the_page_went() {
        let mut layout = reader(2);
        // A rectangle in the page's own points: 100 wide and 20 tall, 72 in
        // from the left and 72 down from the top. A link, in other words.
        let link = Rect {
            left: 72.0,
            top: 72.0,
            width: 100.0,
            height: 20.0,
        };

        let upright = layout.place_on(0, link);
        let scale = layout.box_of(0).unwrap().scale;
        assert!((upright.left - 72.0 * scale).abs() < 0.001, "{upright:?}");
        assert!((upright.width - 100.0 * scale).abs() < 0.001, "{upright:?}");

        // A quarter clockwise takes the left edge to the top, so what was 72
        // from the top is now 72 from the left, and the rectangle lies the
        // other way round.
        layout.turn(1);
        layout.relayout();
        let turned = layout.place_on(0, link);
        let scale = layout.box_of(0).unwrap().scale;
        assert!((turned.top - 72.0 * scale).abs() < 0.001, "{turned:?}");
        assert!((turned.width - 20.0 * scale).abs() < 0.001, "{turned:?}");
        assert!((turned.height - 100.0 * scale).abs() < 0.001, "{turned:?}");
        // And its distance from the left of the page it is now on is what its
        // distance from the *bottom* was: the page is 792 tall upright, the
        // rectangle ended 72 + 20 down it, and the turn brings the bottom
        // edge to the left.
        let page = layout.box_of(0).unwrap();
        assert!(
            (turned.left - (792.0 - 72.0 - 20.0) * scale).abs() < 0.001,
            "{turned:?} on {page:?}"
        );

        // Four quarters is where it started, to the pixel.
        layout.turn(3);
        layout.relayout();
        let back = layout.place_on(0, link);
        assert!((back.left - upright.left).abs() < 0.001, "{back:?}");
        assert!((back.top - upright.top).abs() < 0.001, "{back:?}");

        // And a crop moves it by however much came off the top and the left,
        // and by nothing else: a rectangle is not scaled by being cropped.
        layout.crop = Some(Crop {
            x: 0.1,
            y: 0.2,
            width: 0.8,
            height: 0.6,
        });
        layout.relayout();
        let cropped = layout.place_on(0, link);
        let scale = layout.box_of(0).unwrap().scale;
        assert!(
            (cropped.left - (72.0 - 0.1 * 612.0) * scale).abs() < 0.001,
            "{cropped:?}"
        );
        assert!(
            (cropped.top - (72.0 - 0.2 * 792.0) * scale).abs() < 0.001,
            "{cropped:?}"
        );
        assert!((cropped.width - 100.0 * scale).abs() < 0.001, "{cropped:?}");
    }
}
