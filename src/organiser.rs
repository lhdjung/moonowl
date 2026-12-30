//! The page organiser: pages from one file or several, laid out in a grid,
//! arranged, and written out as one file or several. `plans/page-edits.md`
//! is the plan it follows.
//!
//! This module holds the draft and the grid. `app/organise.rs` is the
//! Viewer's half: opening it, the keys, the drag, and saving.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use dioxus::html::geometry::WheelDelta;
use dioxus::prelude::*;
use dioxus_native::CustomWidgetAttr;

use crate::app::{Icon, Tick, Viewer};
use crate::arrange::Layout;
use crate::layout::{Size, View};
use crate::page::{Chosen, PageWidget};
use crate::render::PageSource;

/// How tall the organiser's bar is.
pub const BAR: f64 = 52.0;
/// The space around the grid.
const PAD: f64 = 24.0;
/// The space between two pages in a row.
const GAP: f64 = 20.0;
/// The line under each page that says what it is.
const LABEL: f64 = 26.0;
/// The space between two rows.
const ROW_GAP: f64 = 10.0;
/// The heading over each file that will be written.
const HEAD: f64 = 44.0;
/// How much of a screen of rows is kept drawn above and below the screen.
const OVERSCAN: f64 = 0.4;
/// The smallest and largest pages, and the step between them.
pub const SMALLEST: f64 = 80.0;
pub const LARGEST: f64 = 480.0;
const STEP: f64 = 40.0;
/// How many steps of the draft are kept for undo.
const STEPS: usize = 100;

/// A draft to go back to, the pages to select there, and the pages to select
/// when the step is taken again.
type Step = (Vec<Sheet>, BTreeSet<usize>, BTreeSet<usize>);

/// The chapters of a source: each its title, its first page (one-based), and
/// whether that page is also the last page of the chapter before, which then
/// goes into both files.
pub type Cuts = Vec<(String, usize, bool)>;

/// What a blank page's source says it comes from.
pub const BLANK: &str = "blank";

/// A file the organiser takes pages from.
pub struct Source {
    /// The file that was added.
    pub file: String,
    /// Where its pages are read from: the file itself, or for a picture, a
    /// PDF of one page made from it.
    pub path: String,
    /// What it is called: the file's own name.
    pub name: String,
    /// Whether it is the document the window has open, whose pages are
    /// written into it by "Save".
    pub own: bool,
    pub password: Option<String>,
    pub document: Arc<dyn PageSource>,
    /// The widget's view of it: its pages are drawn by the widget the
    /// thumbnails use.
    pub chosen: Chosen,
    labels: Vec<String>,
    /// Its chapters, for "At each chapter": fewer than two if there is
    /// nothing to split it by.
    pub chapters: Vec<crate::arrange::Chapter>,
    /// The PDF made from a picture, which goes when the organiser does.
    made: bool,
}

impl Source {
    pub fn new(
        file: String,
        path: String,
        own: bool,
        password: Option<String>,
        document: Arc<dyn PageSource>,
        chosen: Chosen,
        made: bool,
    ) -> Source {
        chosen.show(document.clone());
        let labels = document.labels();
        let chapters = crate::arrange::chapters(&document.outline(), document.pages());
        Source {
            name: crate::store::file_name(&file),
            file,
            path,
            own,
            password,
            document,
            chosen,
            labels,
            chapters,
            made,
        }
    }

    /// What page `index` (zero-based) is called in its file.
    pub fn label(&self, index: usize) -> String {
        (self.labels.get(index))
            .filter(|label| !label.is_empty())
            .cloned()
            .unwrap_or_else(|| (index + 1).to_string())
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        // The window's document goes on being read. A file added here is put
        // down, so that a thread still drawing its pages stops loading them.
        if !self.own {
            self.document.release();
        }
        if self.made {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// A page of the draft.
#[derive(Clone, Debug, PartialEq)]
pub struct Sheet {
    /// Which source, by index.
    pub source: usize,
    /// Which page of it, zero-based.
    pub page: usize,
    /// How many clockwise quarter turns are added to it, from 0 to 3.
    pub turn: i32,
    /// Whether a new file begins with this page, and what that file is
    /// called. An empty name is a file numbered after the first. The first
    /// page always begins a file; its name is used and nothing else.
    pub begins: Option<String>,
    /// Whether this is the second copy of a page that two chapters share,
    /// which Split at each chapter put in and takes out again before it
    /// splits once more.
    pub shared: bool,
}

/// Where a page is drawn in the grid, from the top of the grid.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Place {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// A heading over the pages of one file that will be written.
#[derive(Clone, Debug, PartialEq)]
pub struct Head {
    /// The first page of the file, by index into the sheets.
    pub first: usize,
    pub pages: usize,
    pub top: f64,
}

/// A row of pages: its top, its bottom, and its pages.
#[derive(Clone, Debug, PartialEq)]
struct Row {
    top: f64,
    bottom: f64,
    pages: std::ops::Range<usize>,
}

/// Where every page sits, laid out once per change and searched while
/// scrolling, as the thumbnail column is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Grid {
    pub places: Vec<Place>,
    pub heads: Vec<Head>,
    rows: Vec<Row>,
    pub total: f64,
    /// The size of the square each page is fitted into.
    pub size: f64,
}

impl Grid {
    /// Lay `shapes` (each page's width and height as shown) out for a grid
    /// this wide, with pages fitted into squares of `size`. A file begins
    /// at every page `begins` says.
    pub fn new(shapes: &[Size], begins: &[bool], width: f64, size: f64) -> Grid {
        let across = (((width - PAD * 2.0 + GAP) / (size + GAP)).floor() as usize).max(1);
        let mut grid = Grid {
            size,
            ..Grid::default()
        };
        let mut y = PAD;
        let mut index = 0;
        while index < shapes.len() {
            let end = (index + 1..shapes.len())
                .find(|&at| begins[at])
                .unwrap_or(shapes.len());
            grid.heads.push(Head {
                first: index,
                pages: end - index,
                top: y,
            });
            y += HEAD;
            for row in (index..end).step_by(across) {
                let pages = row..(row + across).min(end);
                for (column, at) in pages.clone().enumerate() {
                    let shape = shapes[at];
                    let ratio = if shape.width > 0.0 {
                        shape.height / shape.width
                    } else {
                        1.414
                    };
                    let (w, h) = if ratio >= 1.0 {
                        (size / ratio, size)
                    } else {
                        (size, size * ratio)
                    };
                    grid.places.push(Place {
                        x: PAD + column as f64 * (size + GAP) + (size - w) / 2.0,
                        y: y + size - h,
                        width: w.max(1.0),
                        height: h.max(1.0),
                    });
                }
                grid.rows.push(Row {
                    top: y,
                    bottom: y + size + LABEL,
                    pages,
                });
                y += size + LABEL + ROW_GAP;
            }
            index = end;
        }
        grid.total = y + PAD;
        grid
    }

    /// The pages drawn for a grid scrolled to `scroll` and `height` tall:
    /// those in view and some way either side, by index, in order.
    pub fn mounted(&self, scroll: f64, height: f64) -> Vec<usize> {
        let margin = height * OVERSCAN;
        let (top, bottom) = (scroll - margin, scroll + height + margin);
        let first = self.rows.partition_point(|row| row.bottom < top);
        (self.rows[first..].iter())
            .take_while(|row| row.top <= bottom)
            .flat_map(|row| row.pages.clone())
            .collect()
    }

    /// Where pages let go of at `(x, y)` in the grid would land: before the
    /// page at the index answered, which is one past the last page for the
    /// end. `true` beside it says they would begin the file whose first page
    /// that is, rather than end the file before it.
    pub fn landing(&self, x: f64, y: f64) -> (usize, bool) {
        let count = self.places.len();
        // A heading, or the space above a file's first row: the start of
        // that file.
        if let Some(head) = (self.heads.iter()).rfind(|head| y >= head.top) {
            let first_row = self.rows.iter().find(|row| row.pages.start == head.first);
            if first_row.is_some_and(|row| y < row.top) {
                return (head.first, head.first > 0);
            }
        }
        let Some(row) = (self.rows.iter())
            .rfind(|row| y >= row.top - ROW_GAP)
            .or(self.rows.first())
        else {
            return (count, false);
        };
        let at = (row.pages.clone())
            .find(|&at| x < self.places[at].x + self.places[at].width / 2.0)
            .unwrap_or(row.pages.end);
        let starts = (self.heads.iter()).any(|head| head.first == at && at == row.pages.start);
        (at, starts && at > 0)
    }

    /// Where the line that shows a landing ([`Self::landing`]) is drawn:
    /// its left, top and height, in the grid. Pages that end a file have
    /// the line after that file's last page, not before the next file's
    /// first, and so do pages let go of at the end of a row: `y` is where
    /// the pointer is in the grid, and the line is in the row under it.
    pub fn line(&self, before: usize, leads: bool, y: f64) -> Option<(f64, f64, f64)> {
        let under = (self.rows.iter()).rfind(|row| y >= row.top - ROW_GAP);
        let ends = !leads
            && before > 0
            && (self.heads.iter().any(|head| head.first == before)
                || under.is_some_and(|row| row.pages.end == before));
        let row = match ends {
            true => None,
            false => self.rows.iter().find(|row| row.pages.contains(&before)),
        }
        .or_else(|| self.rows.iter().rfind(|row| row.pages.end == before))?;
        let x = match row.pages.contains(&before) {
            true => PAD + (before - row.pages.start) as f64 * (self.size + GAP) - GAP / 2.0,
            false => PAD + row.pages.len() as f64 * (self.size + GAP) - GAP / 2.0,
        };
        Some((x - 1.5, row.top, self.size))
    }

    /// The row page `index` is in.
    fn row_of(&self, index: usize) -> Option<&Row> {
        self.rows.iter().find(|row| row.pages.contains(&index))
    }

    /// The scroll that brings page `index` into a view `height` tall, or
    /// `None` when it is in view already.
    pub fn reveal(&self, index: usize, scroll: f64, height: f64) -> Option<f64> {
        let row = self.row_of(index)?;
        if row.top >= scroll && row.bottom <= scroll + height {
            return None;
        }
        Some((row.top - HEAD).max(0.0))
    }
}

/// The draft and everything about it that the window shows.
pub struct Organiser {
    pub sources: Vec<Source>,
    pub sheets: Vec<Sheet>,
    /// The pages selected, by index into the sheets.
    pub picked: BTreeSet<usize>,
    /// The page a ⇧-click selects from.
    picked_from: Option<usize>,
    /// The page that was selected for the reader as the organiser opened,
    /// since it was being read. Files added do not go after it unless the
    /// reader selects it.
    given: Option<usize>,
    /// Each step of the draft to go back to, with the pages that were
    /// selected then, so that a step undone shows what it changed, and the
    /// pages selected once the step was made, for redoing it.
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// The sheets as the organiser opened, to tell whether anything changed.
    opened: Vec<Sheet>,
    /// Whether pages are called by their printed numbers, as the reading
    /// view calls them, and not by their places in the file.
    printed: bool,
    /// What each page is typed as in "Pages" and "Move to page". It is
    /// always the number shown under it, and empty for a page without one.
    numbers: Vec<String>,
    /// What is shown under each page.
    captions: Vec<String>,
    pub scroll: f64,
    pub grid: Grid,
    /// How wide and tall the grid is.
    pub width: f64,
    pub height: f64,
    /// A press on a page, which becomes a drag once it has moved: the page,
    /// and where the press was in the window.
    pub press: Option<(usize, (f64, f64))>,
    pub drag: Option<Drag>,
    /// A drag just ended, so the click that comes with its release is not a
    /// click on a page.
    pub dragged: bool,
    /// The clock that scrolls the grid under a drag held at its edge.
    pub roll: Option<u64>,
    /// What is open over the grid, if anything.
    pub popup: Option<Popup>,
    /// What is typed in "Every … pages".
    pub every: String,
    /// What is typed in the Select menu's field.
    pub typed: String,
    /// What is typed as a file's name.
    pub naming: String,
    /// What is typed in a page's menu as the page to move the selection to.
    pub moving_to: String,
    /// The files are being written: the draft does not change until they
    /// are, and the organiser stays until they are.
    pub busy: bool,
    /// The chapters' text is being read for "At each chapter". The draft
    /// waits for it; closing the organiser does not, and the cuts are then
    /// not made.
    pub reading: bool,
    /// Files or a blank page are being opened on a thread for this
    /// organiser. A later organiser in the window does not take them.
    pub adding: bool,
    /// How "Save as…" puts the pages on the sheets of the new file.
    pub layout: crate::arrange::Layout,
}

/// What is open over the grid: the Split menu, the Select menu, the Layout
/// menu, the menu
/// of a page (that page, and where the menu is in the window), or the
/// field that names the file beginning at a page.
#[derive(Clone, Debug, PartialEq)]
pub enum Popup {
    Split,
    Select,
    Layout,
    Sheet(usize, (f64, f64)),
    Name(usize),
}

/// `typed` with every kind of dash a hyphen, and no spaces around it.
fn one_dash(typed: &str) -> String {
    (typed.split([
        '-', '\u{2010}', '\u{2011}', '\u{2012}', '\u{2013}', '\u{2014}', '\u{2212}',
    ]))
    .map(str::trim)
    .collect::<Vec<_>>()
    .join("-")
}

/// What a page is called, for comparing it with what is typed.
fn plain(called: &str) -> String {
    one_dash(called).to_lowercase()
}

/// Pages being dragged to a new place.
#[derive(Clone, Debug, PartialEq)]
pub struct Drag {
    /// Where the pointer is, in the window.
    pub at: (f64, f64),
    /// Where they would land ([`Grid::landing`]), or `None` with the pointer
    /// outside the grid.
    pub landing: Option<(usize, bool)>,
}

impl Organiser {
    pub fn new(sources: Vec<Source>, width: f64, height: f64, size: f64) -> Organiser {
        let sheets: Vec<Sheet> = (sources.iter().enumerate())
            .flat_map(|(source, file)| {
                (0..file.document.pages()).map(move |page| Sheet {
                    source,
                    page,
                    turn: 0,
                    begins: None,
                    shared: false,
                })
            })
            .collect();
        let mut organiser = Organiser {
            sources,
            opened: sheets.clone(),
            sheets,
            picked: BTreeSet::new(),
            picked_from: None,
            given: None,
            undo: Vec::new(),
            redo: Vec::new(),
            printed: true,
            numbers: Vec::new(),
            captions: Vec::new(),
            scroll: 0.0,
            grid: Grid::default(),
            width,
            height,
            press: None,
            drag: None,
            dragged: false,
            roll: None,
            popup: None,
            every: String::new(),
            typed: String::new(),
            naming: String::new(),
            moving_to: String::new(),
            busy: false,
            reading: false,
            adding: false,
            layout: crate::arrange::Layout::One,
        };
        organiser.relayout(size);
        organiser
    }

    /// Lay the grid out again, for pages fitted into squares of `size`.
    pub fn relayout(&mut self, size: f64) {
        let shapes: Vec<Size> = (self.sheets.iter())
            .map(|sheet| {
                let size = self.sources[sheet.source].document.size_of(sheet.page);
                match sheet.turn % 2 {
                    0 => size,
                    _ => Size {
                        width: size.height,
                        height: size.width,
                    },
                }
            })
            .collect();
        let begins: Vec<bool> = (self.sheets.iter().enumerate())
            .map(|(at, sheet)| at > 0 && sheet.begins.is_some())
            .collect();
        self.grid = Grid::new(&shapes, &begins, self.width, size);
        self.scroll = self.scroll.clamp(0.0, self.max_scroll());
        self.call_pages();
    }

    /// Call pages by their printed numbers, or by their places in the file.
    pub fn call_by(&mut self, printed: bool) {
        self.printed = printed;
        self.call_pages();
    }

    /// What each page is called. While the pages are those of one file in
    /// their order, each has the number it has there. Pages moved, put in
    /// twice or taken from several files are numbered from 1 instead, or a
    /// number typed could mean two pages, and what a page is called in its
    /// file is said beside the number.
    fn call_pages(&mut self) {
        let blank = |sheet: &Sheet| self.sources[sheet.source].file == BLANK;
        let own = |sheet: &Sheet| match self.printed {
            true => self.sources[sheet.source].label(sheet.page),
            false => (sheet.page + 1).to_string(),
        };
        let pages: Vec<&Sheet> = self.sheets.iter().filter(|sheet| !blank(sheet)).collect();
        let mut seen = BTreeSet::new();
        let as_in_file = (pages.windows(2))
            .all(|two| two[0].source == two[1].source && two[0].page < two[1].page)
            && pages.iter().all(|sheet| seen.insert(plain(&own(sheet))));
        let file = |sheet: &Sheet| &self.sources[sheet.source].file;
        let one_file = pages.windows(2).all(|two| file(two[0]) == file(two[1]));
        let called = |(at, sheet): (usize, &Sheet)| {
            let number = (at + 1).to_string();
            let own = own(sheet);
            match (as_in_file, blank(sheet)) {
                (true, true) => (String::new(), "Blank page".to_string()),
                (true, false) => (own.clone(), own),
                (false, true) => (number.clone(), format!("{number} (blank page)")),
                (false, false) if one_file && own == number => (number.clone(), number),
                (false, false) if one_file => (number.clone(), format!("{number} (page {own})")),
                // The page first: a long name is cut off at its end.
                (false, false) => {
                    let name = &self.sources[sheet.source].name;
                    (number.clone(), format!("{number} (page {own}, {name})"))
                }
            }
        };
        let called: Vec<(String, String)> = self.sheets.iter().enumerate().map(called).collect();
        (self.numbers, self.captions) = called.into_iter().unzip();
    }

    pub fn resize(&mut self, width: f64, height: f64) {
        self.refit(width, height, self.grid.size);
    }

    /// Lay the grid out for a window or for pages of another size, and keep
    /// what is on screen there: the first selected page in view, or else the
    /// first page in view, stays as far down the window as it was.
    fn refit(&mut self, width: f64, height: f64, size: f64) {
        let (top, bottom) = (self.scroll, self.scroll + self.height);
        let mut shown = (self.grid.rows.iter()).filter(|row| row.top < bottom && row.bottom > top);
        let held = (shown.clone())
            .find_map(|row| self.picked.range(row.pages.clone()).next())
            .copied()
            .or_else(|| shown.next().map(|row| row.pages.start));
        let down = held.and_then(|at| Some(self.grid.row_of(at)?.top - top));
        (self.width, self.height) = (width, height);
        self.relayout(size);
        if let (Some(at), Some(down)) = (held, down) {
            if let Some(row) = self.grid.row_of(at) {
                self.scroll = (row.top - down).clamp(0.0, self.max_scroll());
            }
            self.reveal(at);
        }
    }

    pub fn max_scroll(&self) -> f64 {
        (self.grid.total - self.height).max(0.0)
    }

    pub fn scroll_by(&mut self, delta: f64) {
        self.scroll = (self.scroll + delta).clamp(0.0, self.max_scroll());
    }

    /// Bring page `index` into view.
    pub fn reveal(&mut self, index: usize) {
        if let Some(to) = self.grid.reveal(index, self.scroll, self.height) {
            self.scroll = to.clamp(0.0, self.max_scroll());
        }
    }

    /// Whether the draft differs from what the organiser opened with, or a
    /// booklet or two pages to a sheet were chosen for its pages and not saved.
    pub fn changed(&self) -> bool {
        self.sheets != self.opened || self.layout != Layout::One && !self.sheets.is_empty()
    }

    /// The files that will be written: each a run of sheets.
    pub fn parts(&self) -> Vec<std::ops::Range<usize>> {
        (self.grid.heads.iter())
            .map(|head| head.first..head.first + head.pages)
            .collect()
    }

    /// The window's document, opened again as it was, in place of the one
    /// the draft's pages of it were read from.
    pub fn reopened(&mut self, document: Arc<dyn PageSource>) {
        if let Some(own) = self.own() {
            let source = &mut self.sources[own];
            source.document = document.clone();
            source.chosen.show(document);
        }
    }

    /// The source that is the window's document, if one is.
    pub fn own(&self) -> Option<usize> {
        self.sources.iter().position(|source| source.own)
    }

    /// Why only "Save as…" can write the draft, and not "Save", which
    /// writes one file, one page to a sheet and each page of the document
    /// once. `None` when "Save" can.
    pub fn only_new_files(&self) -> Option<&'static str> {
        let mut seen = BTreeSet::new();
        if self.layout != Layout::One {
            return Some("The pages are laid out two to a sheet");
        }
        if self.parts().len() > 1 {
            return Some("The pages are split into several files");
        }
        let twice = (self.sheets.iter())
            .filter(|sheet| self.sources[sheet.source].own)
            .any(|sheet| !seen.insert(sheet.page));
        twice.then_some("A page of the document is in here twice")
    }

    /// The draft as `arrange` writes it.
    pub fn arranged(&self, range: std::ops::Range<usize>) -> Vec<crate::arrange::Sheet> {
        self.sheets[range]
            .iter()
            .map(|sheet| {
                let source = &self.sources[sheet.source];
                crate::arrange::Sheet {
                    from: (!source.own).then(|| source.path.clone()),
                    page: sheet.page + 1,
                    turn: sheet.turn,
                }
            })
            .collect()
    }

    /// What page `index` of the draft is called under its picture.
    pub fn label(&self, index: usize) -> String {
        self.captions[index].clone()
    }

    /// The page called `typed` under its picture, in capitals or not.
    pub fn page_called(&self, typed: &str) -> Option<usize> {
        let typed = plain(typed);
        (self.numbers.iter()).position(|number| !typed.is_empty() && plain(number) == typed)
    }

    /// The first and the last page the selection can be moved to
    /// ([`Self::move_to_page`]), as they are called.
    pub fn moves_between(&self) -> Option<(&str, &str)> {
        let places = self.numbers.get(..=self.sheets.len() - self.picked.len())?;
        let mut called = (places.iter()).filter(|number| !number.is_empty());
        let first = called.next()?;
        Some((first, called.next_back().unwrap_or(first)))
    }

    /* ------------------------------------------------------------ steps */

    /// Keep the draft as it is for undo, before it changes.
    fn step(&mut self) {
        (self.undo).push((
            self.sheets.clone(),
            self.picked.clone(),
            self.picked.clone(),
        ));
        if self.undo.len() > STEPS {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// A step changed the sheets and selected `picked`, which redoing the
    /// step selects again.
    fn changed_to(&mut self, picked: BTreeSet<usize>) {
        self.reselect(picked);
        if let Some(step) = self.undo.last_mut() {
            step.2 = self.picked.clone();
        }
    }

    /// The sheets changed: the selection is checked against them and the
    /// grid laid out again. A press or drag held meanwhile names pages by
    /// where they were, so it is let go of.
    fn reselect(&mut self, picked: BTreeSet<usize>) {
        self.press = None;
        // A drag the change ended is let go of as Escape lets go of one, so
        // the click that comes with the release selects nothing.
        if self.drag.take().is_some() {
            self.dragged = true;
            self.roll = None;
        }
        // A page's menu, or a file's name being typed, names a page by its
        // place, which may now hold another page.
        if matches!(self.popup, Some(Popup::Sheet(..) | Popup::Name(_))) {
            self.popup = None;
        }
        self.picked = picked
            .into_iter()
            .filter(|&at| at < self.sheets.len())
            .collect();
        // With nothing selected now, the place the selection was at stays,
        // for the arrows to go on from.
        self.picked_from = (self.picked.first().copied()).or(self.picked_from);
        self.relayout(self.grid.size);
    }

    pub fn undo(&mut self) -> bool {
        let Some((sheets, picked, then)) = self.undo.pop() else {
            return false;
        };
        let was = std::mem::replace(&mut self.sheets, sheets);
        self.redo.push((was, then, picked.clone()));
        self.reselect(picked);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some((sheets, picked, then)) = self.redo.pop() else {
            return false;
        };
        let was = std::mem::replace(&mut self.sheets, sheets);
        self.undo.push((was, then, picked.clone()));
        self.reselect(picked);
        true
    }

    /* -------------------------------------------------------- selecting */

    /// A click on a page: alone, added or taken away (⌘), or every page
    /// from the last one clicked (⇧).
    pub fn click(&mut self, index: usize, adding: bool, extending: bool) {
        self.given = None;
        if extending {
            let from = self.picked_from.unwrap_or(index);
            self.picked = (from.min(index)..=from.max(index)).collect();
            return;
        }
        if adding {
            if !self.picked.remove(&index) {
                self.picked.insert(index);
            }
        } else {
            self.picked = std::iter::once(index).collect();
        }
        self.picked_from = Some(index);
    }

    /// These pages selected, and no others.
    pub fn pick(&mut self, range: std::ops::Range<usize>) {
        self.picked = range.filter(|&at| at < self.sheets.len()).collect();
        self.picked_from = self.picked.first().copied();
    }

    pub fn pick_all(&mut self) {
        self.picked = (0..self.sheets.len()).collect();
        self.picked_from = self.picked.first().copied();
    }

    /// Every page with an odd number under it selected, or every page with
    /// an even one. A page without a number counts by its place.
    pub fn pick_parity(&mut self, odd: bool) {
        self.given = None;
        self.picked = (self.numbers.iter().enumerate())
            .filter(|(at, number)| {
                let number = crate::labels::number_in(number).unwrap_or(*at as u32 + 1);
                (number % 2 == 1) == odd
            })
            .map(|(at, _)| at)
            .collect();
        self.picked_from = self.picked.first().copied();
    }

    /// The pages `typed` names selected, by the numbers under them, as "3",
    /// "5-8" or "10-" (to the end), separated by commas or spaces. When some
    /// of it names no page here, nothing is selected and that part is the
    /// answer, or nothing where nothing was typed.
    pub fn pick_typed(&mut self, typed: &str) -> Result<(), String> {
        let typed = one_dash(typed);
        let mut picked = BTreeSet::new();
        for part in typed.split(',').map(str::trim) {
            // The whole of it first, since a page can be called "Plate 2".
            if let Some(run) = self.run_called(part) {
                picked.extend(run);
                continue;
            }
            for word in part.split_whitespace() {
                picked.extend(self.run_called(word).ok_or(word)?);
            }
        }
        if picked.is_empty() {
            return Err(String::new());
        }
        self.picked = picked;
        self.picked_from = self.picked.first().copied();
        self.given = None;
        Ok(())
    }

    /// The pages `typed` names: one page, or a range from either end. A page
    /// may have a dash in its own number, as "A-1" has.
    fn run_called(&self, typed: &str) -> Option<std::ops::RangeInclusive<usize>> {
        if let Some(at) = self.page_called(typed) {
            return Some(at..=at);
        }
        typed.match_indices('-').find_map(|(dash, _)| {
            let from = self.page_called(&typed[..dash])?;
            let to = match &typed[dash + 1..] {
                "" => self.sheets.len() - 1,
                to => self.page_called(to)?,
            };
            Some(from.min(to)..=from.max(to))
        })
    }

    /// An arrow key: the selection moves one page along, or one row up or
    /// down, from the page last clicked; with `extending`, the end of the
    /// selection away from that page moves instead, so the selection grows
    /// or shrinks. Answers the page arrived at.
    pub fn step_to(&mut self, dx: i32, dy: i32, extending: bool) -> Option<usize> {
        if self.sheets.is_empty() {
            return None;
        }
        // With nothing selected, as after a removal, the arrows go on from
        // the place the selection was at: forwards to the page that is there
        // now, and backwards to the page before it.
        if let (true, Some(at)) = (self.picked.is_empty(), self.picked_from) {
            let at = at.min(self.sheets.len() - 1);
            let to = match dx < 0 || dy < 0 {
                true => at.saturating_sub(1),
                false => at,
            };
            self.click(to, false, false);
            return Some(to);
        }
        let anchor = self.picked_from.or_else(|| self.picked.first().copied());
        let from = match extending {
            true => match (self.picked.first(), anchor) {
                (Some(&first), Some(anchor)) if first < anchor => Some(first),
                _ => self.picked.last().copied(),
            },
            false => anchor,
        };
        let Some(from) = from else {
            self.click(0, false, false);
            return Some(0);
        };
        let last = self.sheets.len() - 1;
        let to = match (dx, dy) {
            (dx, 0) => (from as i64 + dx as i64).clamp(0, last as i64) as usize,
            (_, dy) => {
                let rows = &self.grid.rows;
                let row = rows.iter().position(|row| row.pages.contains(&from))?;
                let column = from - rows[row].pages.start;
                let next = (row as i64 + dy as i64).clamp(0, rows.len() as i64 - 1) as usize;
                let pages = &rows[next].pages;
                (pages.start + column).min(pages.end - 1)
            }
        };
        if extending {
            let anchor = self.picked_from.unwrap_or(from);
            self.picked = (anchor.min(to)..=anchor.max(to)).collect();
        } else {
            self.click(to, false, false);
        }
        Some(to)
    }

    /* ---------------------------------------------------------- editing */

    /// The selected pages taken out. A file that began with one of them
    /// begins with the next page left, unless that page begins one itself;
    /// when several files lose their first pages, it is the last of them
    /// that the next page left goes on. Answers `false` when that would
    /// leave no page.
    pub fn remove(&mut self) -> bool {
        if self.picked.is_empty() {
            return true;
        }
        if self.picked.len() >= self.sheets.len() {
            return false;
        }
        self.step();
        self.take_out();
        true
    }

    /// The selected pages taken out, as [`Self::remove`] says, with no step
    /// of undo.
    fn take_out(&mut self) {
        self.picked_from = self.picked.first().copied();
        let mut kept = Vec::new();
        let mut owed: Option<Option<String>> = None;
        for (at, sheet) in std::mem::take(&mut self.sheets).into_iter().enumerate() {
            if self.picked.contains(&at) {
                if sheet.begins.is_some() {
                    owed = Some(sheet.begins);
                }
                continue;
            }
            let mut sheet = sheet;
            if let Some(begins) = owed.take() {
                if sheet.begins.is_none() {
                    sheet.begins = begins;
                }
            }
            kept.push(sheet);
        }
        self.sheets = kept;
        self.changed_to(BTreeSet::new());
    }

    /// Every page but the selected ones taken out. Undone, the pages that
    /// were kept are selected again.
    pub fn keep_only(&mut self) {
        if self.picked.is_empty() || self.picked.len() == self.sheets.len() {
            return;
        }
        self.step();
        self.picked = (0..self.sheets.len())
            .filter(|at| !self.picked.contains(at))
            .collect();
        self.take_out();
    }

    /// Each selected page followed by a copy of itself, and the copies
    /// selected.
    pub fn duplicate(&mut self) {
        if self.picked.is_empty() {
            return;
        }
        self.step();
        let mut sheets = Vec::with_capacity(self.sheets.len() + self.picked.len());
        let mut copies = BTreeSet::new();
        for (at, sheet) in self.sheets.iter().enumerate() {
            sheets.push(sheet.clone());
            if self.picked.contains(&at) {
                copies.insert(sheets.len());
                sheets.push(Sheet {
                    begins: None,
                    shared: false,
                    ..sheet.clone()
                });
            }
        }
        self.sheets = sheets;
        self.changed_to(copies);
    }

    /// The selected pages in the opposite order, in the places they have;
    /// with fewer than two selected, the whole draft. Where each file
    /// begins stays where it is.
    pub fn reverse(&mut self) {
        let places: Vec<usize> = match self.picked.len() {
            0 | 1 => (0..self.sheets.len()).collect(),
            _ => self.picked.iter().copied().collect(),
        };
        if places.len() < 2 {
            return;
        }
        self.step();
        let mut turned: Vec<Sheet> = places
            .iter()
            .rev()
            .map(|&at| self.sheets[at].clone())
            .collect();
        for (&at, sheet) in places.iter().zip(turned.iter_mut()) {
            sheet.begins = self.sheets[at].begins.clone();
            self.sheets[at] = sheet.clone();
        }
        self.changed_to(places.into_iter().collect());
    }

    /// The selected pages slotted in between the other pages, one after
    /// each, in the order both have; with none or all selected, the second
    /// half of the draft is slotted into the first. This is how the backs
    /// of a two-sided scan go in behind the fronts: the backs are selected
    /// as the file added, reversed if the stack was flipped, and
    /// interleaved. Where each file begins stays where it is, and the pages
    /// slotted in are selected afterwards.
    pub fn interleave(&mut self) {
        let count = self.sheets.len();
        if count < 2 {
            return;
        }
        let halves = self.picked.is_empty() || self.picked.len() == count;
        let (fronts, backs): (Vec<usize>, Vec<usize>) = if halves {
            let half = count.div_ceil(2);
            ((0..half).collect(), (half..count).collect())
        } else {
            (0..count).partition(|at| !self.picked.contains(at))
        };
        let mut order = Vec::with_capacity(count);
        let mut slotted = BTreeSet::new();
        for at in 0..fronts.len().max(backs.len()) {
            if let Some(&front) = fronts.get(at) {
                order.push(front);
            }
            if let Some(&back) = backs.get(at) {
                slotted.insert(order.len());
                order.push(back);
            }
        }
        let sheets: Vec<Sheet> = (order.iter().enumerate())
            .map(|(place, &from)| Sheet {
                begins: self.sheets[place].begins.clone(),
                ..self.sheets[from].clone()
            })
            .collect();
        if sheets == self.sheets {
            return;
        }
        self.step();
        self.sheets = sheets;
        self.changed_to(slotted);
    }

    /// The file that begins at page `first` called `name`.
    pub fn name(&mut self, first: usize, name: &str) {
        let name = name.trim();
        let Some(sheet) = self.sheets.get(first) else {
            return;
        };
        if first > 0 && sheet.begins.is_none() {
            return;
        }
        if sheet.begins.as_deref().unwrap_or_default() == name {
            return;
        }
        self.step();
        self.sheets[first].begins = Some(name.to_string());
        self.relayout(self.grid.size);
    }

    /// The selected pages turned by `quarters` clockwise quarter turns.
    pub fn turn(&mut self, quarters: i32) {
        if self.picked.is_empty() {
            return;
        }
        self.step();
        for &at in &self.picked {
            let sheet = &mut self.sheets[at];
            sheet.turn = (sheet.turn + quarters).rem_euclid(4);
        }
        self.relayout(self.grid.size);
    }

    /// The selected pages moved so that the first of them is page `page`
    /// (one-based) of the draft. Answers `false` for a page there cannot be.
    pub fn move_to_page(&mut self, page: usize) -> bool {
        let staying: Vec<usize> = (0..self.sheets.len())
            .filter(|index| !self.picked.contains(index))
            .collect();
        if self.picked.is_empty() || page == 0 || page > staying.len() + 1 {
            return false;
        }
        let before = staying.get(page - 1).copied().unwrap_or(self.sheets.len());
        self.move_to(before, false);
        true
    }

    /// The selected pages moved to just before page `before`; with `leads`,
    /// they begin the file that page begins. A moved page carries no
    /// beginning of its own: a file that began with one begins with the
    /// next page that stays, as after a removal, unless the pages are put
    /// back just where they were.
    pub fn move_to(&mut self, before: usize, leads: bool) {
        let moving: Vec<usize> = self.picked.iter().copied().collect();
        let (Some(&first), Some(&last)) = (moving.first(), moving.last()) else {
            return;
        };
        // Let go of just after themselves, or on their own first page as the
        // start of its file or of the draft, the pages are put back. Just
        // after themselves but at the start of the next file, they join it.
        let in_place = (!leads && before > 0 && self.picked.contains(&(before - 1)))
            || (self.picked.contains(&before) && (leads || before == 0));
        // Pages next to each other that are put back stay as they were, even
        // when they are a whole file or every page.
        if in_place && last - first + 1 == moving.len() {
            return;
        }
        let at = (0..before.min(self.sheets.len()))
            .filter(|index| !self.picked.contains(index))
            .count();
        let mut staying = Vec::new();
        let mut carried = Vec::new();
        let mut owed = None;
        // The pages that stay and now begin a file a moved page began.
        let mut heirs = BTreeSet::new();
        // The files that every page moved out of, by where they began among
        // the pages that stay.
        let mut emptied = BTreeMap::new();
        for (index, sheet) in self.sheets.iter().cloned().enumerate() {
            if self.picked.contains(&index) {
                if sheet.begins.is_some() {
                    owed = sheet.begins.clone();
                }
                carried.push(Sheet {
                    begins: None,
                    ..sheet
                });
                continue;
            }
            let mut sheet = sheet;
            if let Some(begins) = owed.take() {
                match sheet.begins {
                    None => {
                        sheet.begins = Some(begins);
                        heirs.insert(staying.len());
                    }
                    Some(_) => {
                        emptied.insert(staying.len(), begins);
                    }
                }
            }
            staying.push(sheet);
        }
        if let Some(begins) = owed {
            emptied.insert(staying.len(), begins);
        }
        // Put back, the pages take back the file they began. Otherwise, at
        // the very front they begin the first file, which is the only file
        // there can be there.
        match emptied.remove(&at).filter(|_| in_place) {
            Some(begins) => carried[0].begins = Some(begins),
            None if leads || at == 0 || (in_place && heirs.contains(&at)) => {
                if let Some(next) = staying.get_mut(at) {
                    carried[0].begins = next.begins.take();
                }
            }
            None => {}
        }
        let mut sheets = staying[..at].to_vec();
        sheets.extend(carried);
        sheets.extend_from_slice(&staying[at..]);
        if sheets == self.sheets {
            return;
        }
        self.step();
        self.sheets = sheets;
        let count = moving.len();
        self.changed_to((at..at + count).collect());
    }

    /// Every page of every source in `sources`, in that order, put in after
    /// the last selected page, or at the end, and selected. One step of
    /// undo, however many files were chosen together.
    pub fn add(&mut self, sources: Vec<Source>) {
        if sources.is_empty() {
            return;
        }
        let mut added = Vec::new();
        for source in sources {
            added.extend(Self::pages_of(self.sources.len(), &source));
            self.sources.push(source);
        }
        self.put_in(added);
    }

    /// Every page of the source at `index`, which is in the draft already,
    /// put in again after the last selected page, or at the end, and
    /// selected.
    pub fn add_from(&mut self, index: usize) {
        let added = Self::pages_of(index, &self.sources[index]);
        self.put_in(added);
    }

    /// A sheet for each page of `source`, which is source number `index`.
    fn pages_of(index: usize, source: &Source) -> Vec<Sheet> {
        (0..source.document.pages())
            .map(|page| Sheet {
                source: index,
                page,
                turn: 0,
                begins: None,
                shared: false,
            })
            .collect()
    }

    /// The page being read, selected and in view as the organiser opens.
    pub fn open_at(&mut self, page: usize) {
        self.click(page, false, false);
        self.reveal(page);
        self.given = Some(page);
    }

    /// The reader asked for something of the pages selected, so that the
    /// selection is their own.
    pub fn own_selection(&mut self) {
        self.given = None;
    }

    /// `added` put in after the last page the reader selected, or at the
    /// end, and selected, as one step of undo.
    fn put_in(&mut self, added: Vec<Sheet>) {
        self.step();
        let given = self.picked.len() == 1 && self.picked.first() == self.given.as_ref();
        let at = (self.picked.last())
            .filter(|_| !given)
            .map_or(self.sheets.len(), |last| last + 1);
        let count = added.len();
        self.sheets.splice(at..at, added);
        self.changed_to((at..at + count).collect());
    }

    /// The page "New file here" acts on. A file always begins at the first
    /// page, so the selected pages that run on from it are passed over: the
    /// cut goes at the next selected page, or after those pages when no
    /// other page is selected.
    pub fn cut_at(&self) -> Option<usize> {
        let run = (0..).take_while(|at| self.picked.contains(at)).count();
        let at = self.picked.range(run..).next().copied().unwrap_or(run);
        (at > 0 && at < self.sheets.len()).then_some(at)
    }

    /// Whether "New file here" would take a cut away rather than make one,
    /// so that it is offered as "Join with the file above".
    pub fn cut_joins(&self) -> bool {
        self.cut_at()
            .is_some_and(|at| self.sheets[at].begins.is_some())
    }

    /// A new file begins at `cut_at`, or that page no longer begins one.
    pub fn cut(&mut self) {
        let Some(at) = self.cut_at() else {
            return;
        };
        if self.sheets[at].begins.is_some() {
            return self.join(at);
        }
        self.step();
        self.sheets[at].begins = Some(String::new());
        self.relayout(self.grid.size);
    }

    /// The file that begins at page `first` joined to the one before it. A
    /// page that Split at each chapter put into both is one page again.
    pub fn join(&mut self, first: usize) {
        if first == 0
            || self
                .sheets
                .get(first)
                .is_none_or(|sheet| sheet.begins.is_none())
        {
            return;
        }
        self.step();
        self.sheets[first].begins = None;
        let (above, page) = (&self.sheets[first - 1], &self.sheets[first]);
        if above.shared && (above.source, above.page) == (page.source, page.page) {
            let copy = self.sheets.remove(first - 1);
            // The copy may be all there is of the file above.
            self.sheets[first - 1].begins = copy.begins;
            let moved = |&at: &usize| if at < first { at } else { at - 1 };
            return self.changed_to(self.picked.iter().map(moved).collect());
        }
        self.relayout(self.grid.size);
    }

    /// How many pages the draft has, with one that ends a chapter and begins
    /// the next counted once.
    pub fn pages(&self) -> usize {
        self.sheets.iter().filter(|sheet| !sheet.shared).count()
    }

    /// A new file every `every` pages, in place of the files there were.
    /// The first file keeps its name.
    pub fn split_every(&mut self, every: usize) {
        if every == 0 {
            return;
        }
        let (sheets, picked) = (self.sheets.clone(), self.picked.clone());
        self.unshare();
        for (at, sheet) in self.sheets.iter_mut().enumerate().skip(1) {
            sheet.begins = (at % every == 0).then(String::new);
        }
        if self.sheets == sheets {
            return;
        }
        // The undo step keeps the draft and selection from before, and
        // redoing it selects what `unshare` moved the selection to.
        let moved = std::mem::replace(&mut self.picked, picked);
        let split = std::mem::replace(&mut self.sheets, sheets);
        self.step();
        self.sheets = split;
        self.changed_to(moved);
    }

    /// A page put in twice by an earlier split at each chapter is one page
    /// again, or every split would add another copy of it. A copy whose
    /// other page was taken out is the page itself now, and stays. The
    /// selection moves with the pages that are left.
    fn unshare(&mut self) {
        let kept: BTreeSet<(usize, usize)> = (self.sheets.iter())
            .filter(|sheet| !sheet.shared)
            .map(|sheet| (sheet.source, sheet.page))
            .collect();
        let goes: Vec<bool> = (self.sheets.iter())
            .map(|sheet| sheet.shared && kept.contains(&(sheet.source, sheet.page)))
            .collect();
        // Where each sheet is once the copies are out, if it stays.
        let mut left = 0;
        let place: Vec<Option<usize>> = (goes.iter())
            .map(|&goes| {
                left += usize::from(!goes);
                (!goes).then(|| left - 1)
            })
            .collect();
        self.picked = (self.picked.iter())
            .filter_map(|&at| place.get(at).copied().flatten())
            .collect();
        let mut goes = goes.into_iter();
        self.sheets.retain(|_| !goes.next().unwrap_or(false));
        for sheet in &mut self.sheets {
            sheet.shared = false;
        }
    }

    /// The sources with pages in the draft that have chapters to split at.
    pub fn with_chapters(&self) -> Vec<usize> {
        (0..self.sources.len())
            .filter(|&at| self.sources[at].chapters.len() > 1)
            .filter(|&at| self.sheets.iter().any(|sheet| sheet.source == at))
            .collect()
    }

    /// A new file at each chapter of the sources that have some, in place
    /// of the files there were. The pages of a source with none stay in the
    /// file of the page before them.
    pub fn split_at(&mut self, sources: &[(usize, Cuts)]) {
        self.step();
        for sheet in &mut self.sheets {
            sheet.begins = None;
        }
        self.unshare();
        for (source, chapters) in sources {
            self.cut_source(*source, chapters);
        }
        self.changed_to(BTreeSet::new());
    }

    /// A new file at each of the `chapters` of source `own`.
    fn cut_source(&mut self, own: usize, chapters: &Cuts) {
        // A chapter whose first page is not in the draft begins at the
        // first of its other pages that is.
        for (index, (title, first, _)) in chapters.iter().enumerate() {
            let end = chapters.get(index + 1).map_or(usize::MAX, |next| next.1);
            let page_of = |sheet: &Sheet| (sheet.source == own).then_some(sheet.page + 1);
            let found = (self.sheets.iter())
                .position(|sheet| page_of(sheet) == Some(*first))
                .or_else(|| {
                    (self.sheets.iter()).position(|sheet| {
                        page_of(sheet).is_some_and(|page| (*first..end).contains(&page))
                    })
                });
            if let Some(at) = found {
                self.sheets[at].begins = Some(title.clone());
            }
        }
        // A page shared by two chapters goes into the first one too, as a
        // second copy at its end.
        for (_, first, shared) in chapters.iter().rev() {
            if !shared {
                continue;
            }
            let Some(at) = (self.sheets.iter())
                .position(|sheet| sheet.source == own && sheet.page + 1 == *first)
            else {
                continue;
            };
            if at > 0 {
                let copy = Sheet {
                    begins: None,
                    shared: true,
                    ..self.sheets[at].clone()
                };
                self.sheets.insert(at, copy);
            }
        }
    }

    /// A step towards larger or smaller pages. Answers the new size.
    pub fn grow(&mut self, larger: bool) -> f64 {
        let size = match larger {
            true => self.grid.size + STEP,
            false => self.grid.size - STEP,
        };
        self.refit(self.width, self.height, size.clamp(SMALLEST, LARGEST));
        self.grid.size
    }

    /// What the first file is called when it is saved as one of several,
    /// and what each part is called: its chapter, or "part n".
    /// The numbers have as many digits as the last one, so that the files
    /// sort in order.
    pub fn part_names(&self) -> Vec<String> {
        let parts = self.parts();
        let digits = parts.len().to_string().len();
        (parts.iter())
            .enumerate()
            .map(|(at, range)| {
                let named = self.sheets[range.start].begins.clone().unwrap_or_default();
                match named.is_empty() {
                    true => format!("part {:0digits$}", at + 1),
                    false => named,
                }
            })
            .collect()
    }
}

/// The organiser, over the whole window.
#[component]
pub fn OrganiserView(mut viewer: Signal<Viewer>) -> Element {
    let held = viewer.read();
    let Some(organiser) = held.organiser.as_ref() else {
        return rsx! {};
    };
    let palette = held.palette();
    for source in &organiser.sources {
        if source.chosen.get() != palette {
            source.chosen.set(palette);
        }
    }
    let ink = crate::palette::hex(palette.muted());
    let danger = crate::palette::hex(palette.negative());
    let on_accent = crate::palette::hex(palette.accent_contrast());
    let surround_ink = crate::palette::hex(palette.on_surround().muted());
    let picked = organiser.picked.len();
    let count = organiser.sheets.len();
    let parts = organiser.parts().len();
    let scroll = organiser.scroll;
    let grid = organiser.grid.clone();
    // A window put away holds no pages in its grid, as it holds none in
    // the reader.
    let mounted = match held.put_away {
        true => Vec::new(),
        false => grid.mounted(scroll, organiser.height),
    };
    let heads: Vec<(usize, usize, f64, String)> = (grid.heads.iter().enumerate())
        .filter(|(_, head)| {
            head.top + HEAD >= scroll - organiser.height
                && head.top <= scroll + organiser.height * 2.0
        })
        .map(|(at, head)| {
            let pages = match head.pages {
                1 => "1 page".to_string(),
                n => format!("{n} pages"),
            };
            let name = organiser.sheets[head.first]
                .begins
                .clone()
                .unwrap_or_default();
            let said = match (parts, name.is_empty()) {
                (1, _) => pages,
                (_, true) => format!("File {} · {pages}", at + 1),
                (_, false) => format!("{name} · {pages}"),
            };
            (at, head.first, head.top, said)
        })
        .collect();
    // Each page drawn: where it is in the draft, which page of which file,
    // where it goes, what it is called, whether it is selected, its key,
    // and how it is turned.
    #[allow(clippy::type_complexity)]
    let pages: Vec<(usize, usize, Place, String, bool, String, usize, View)> = mounted
        .iter()
        .map(|&at| {
            let sheet = &organiser.sheets[at];
            // Keyed by the page and how often it came before, so that a
            // page that moves keeps its picture.
            let copy = (organiser.sheets[..at].iter())
                .filter(|other| other.source == sheet.source && other.page == sheet.page)
                .count();
            (
                at,
                sheet.page,
                grid.places[at],
                organiser.label(at),
                organiser.picked.contains(&at),
                format!("{}:{}:{copy}", sheet.source, sheet.page),
                sheet.source,
                View {
                    rotation: (sheet.turn.rem_euclid(4) * 90) as u32,
                    crop: None,
                },
            )
        })
        .collect();
    let chosen: Vec<Chosen> = organiser.sources.iter().map(|s| s.chosen.clone()).collect();
    let line = (organiser.drag.as_ref()).and_then(|drag| {
        let (before, leads) = drag.landing?;
        grid.line(before, leads, drag.at.1 - BAR + scroll)
    });
    let lifted = (organiser.drag.as_ref()).map(|drag| (drag.at, picked.max(1)));
    let into = organiser.own().is_some();
    let kept_from = held.why_not_into();
    let popup = organiser.popup.clone();
    let splitting = popup == Some(Popup::Split);
    let selecting = popup == Some(Popup::Select);
    let laying = popup == Some(Popup::Layout);
    let layout = organiser.layout;
    let naming = match popup {
        Some(Popup::Name(first)) => Some(first),
        _ => None,
    };
    // A page's menu, kept inside the window.
    let sheet_menu = match popup {
        Some(Popup::Sheet(at, (x, y))) => {
            // Nine items, the "Move to page" row, the rule, and the menu's
            // own padding and border.
            let tall = 9.0 * 35.0 + 44.0 + 11.0 + 14.0;
            let room = organiser.height - 16.0;
            let left = (x + 2.0).min(organiser.width - 304.0 - 8.0).max(8.0);
            let top = match y + 2.0 + tall > organiser.height + BAR - 8.0 {
                true => (y - tall - 4.0).max(BAR + 8.0),
                false => y + 2.0,
            };
            Some((at, left, top, room, tall > room))
        }
        _ => None,
    };
    let every = organiser.every.clone();
    let typed = organiser.typed.clone();
    let named = organiser.naming.clone();
    let moving_to = organiser.moving_to.clone();
    let can_keep = picked > 0 && picked < count;
    let can_reverse = count > 1;
    let joins = organiser.cut_joins();
    let chapters = !organiser.with_chapters().is_empty();
    let busy = organiser.busy;
    let reading = organiser.reading;
    let empty = count == 0;
    let total = grid.total;
    let thumb = held.bar_thumb();
    let on_bar = held.dragging_bar();
    let save_label = match parts {
        // None is a draft with no pages left, which cannot be saved.
        0 | 1 => "Save as…".to_string(),
        n => format!("Save as {n} files…"),
    };
    let none = picked == 0;
    let uncut = organiser.cut_at().is_none();
    let counted = match (picked, count) {
        _ if reading => "Reading the chapters\u{2026}".to_string(),
        (0, 1) => "1 page".to_string(),
        (0, n) => format!("{n} pages"),
        (p, n) => format!("{p} of {n} selected"),
    };
    drop(held);

    rsx! {
        div {
            class: "organiser",
            role: "dialog",
            "aria-modal": "true",
            "aria-label": "Arrange pages",
            onmousedown: move |event| {
                event.stop_propagation();
                viewer.write().close_popup();
            },
            div { class: "organiser-bar",
                span { class: "organiser-title", "Arrange pages" }
                span { class: "organiser-count", "{counted}" }
                div { class: "organiser-tools",
                    button {
                        "aria-label": "Add files…",
                        class: "chip",
                        "data-item": "add-files",
                        onclick: move |_| viewer.write().add_files(),
                        Icon { name: "plusCircle", stroke: ink.clone() }
                        span { class: "chip-label", "Add files…" }
                        {tip("Add files…")}
                    }
                    button {
                        class: "chip",
                        "data-item": "turn-left",
                        "aria-label": "Turn left",
                        disabled: none.then_some("true"),
                        onclick: move |_| viewer.write().turn_sheets(-1),
                        Icon { name: "rotateLeft", stroke: ink.clone() }
                        span { class: "chip-label", "Left" }
                        {tip("Turn left")}
                    }
                    button {
                        class: "chip",
                        "data-item": "turn-right",
                        "aria-label": "Turn right",
                        disabled: none.then_some("true"),
                        onclick: move |_| viewer.write().turn_sheets(1),
                        Icon { name: "rotateRight", stroke: ink.clone() }
                        span { class: "chip-label", "Right" }
                        {tip("Turn right")}
                    }
                    button {
                        class: "chip organiser-remove",
                        "data-item": "remove-pages",
                        "aria-label": "Remove",
                        disabled: none.then_some("true"),
                        onclick: move |_| viewer.write().remove_sheets(),
                        Icon { name: "trash", stroke: ink.clone(), class: "rest" }
                        Icon { name: "trash", stroke: danger.clone(), class: "hot" }
                        span { class: "chip-label", "Remove" }
                        {tip("Remove")}
                    }
                    button {
                        class: "chip",
                        "data-item": "cut",
                        "aria-label": if joins { "Join with the file above" } else { "New file here" },
                        disabled: uncut.then_some("true"),
                        onclick: move |_| viewer.write().cut_sheets(),
                        Icon { name: "pages", stroke: ink.clone() }
                        span { class: "chip-label", if joins { "Join files" } else { "New file here" } }
                        {tip(if joins { "Join with the file above" } else { "New file here" })}
                    }
                    div { class: "organiser-split",
                        onmousedown: move |event| event.stop_propagation(),
                        button {
                            "aria-label": "Split",
                            class: if splitting { "chip on" } else { "chip" },
                            "data-item": "split",
                            disabled: empty.then_some("true"),
                            onclick: move |_| viewer.write().toggle_popup(Popup::Split),
                            Icon { name: "split", stroke: ink.clone() }
                            span { class: "chip-label", "Split" }
                            {tip("Split into files")}
                        }
                        if splitting {
                            div { class: "menu organiser-split-menu", role: "menu",
                                if chapters {
                                    button {
                                        class: "menu-item",
                                        "data-item": "split-chapters",
                                        onclick: move |_| viewer.write().split_at_chapters(),
                                        span { class: "menu-label", "At each chapter" }
                                    }
                                }
                                div { class: "menu-row menu-pages",
                                    span { class: "menu-row-label", "Every" }
                                    input {
                                        class: "menu-pages-field organiser-every",
                                        r#type: "text",
                                        value: "{every}",
                                        "aria-label": "Pages in each file",
                                        "data-keyboard": "pages",
                                        oninput: move |event| {
                                            if let Some(organiser) = viewer.write().organiser.as_mut() {
                                                organiser.every = event.value();
                                            }
                                        },
                                        onkeydown: move |event| match event.key() {
                                            Key::Enter => {
                                                event.stop_propagation();
                                                viewer.write().split_every();
                                            }
                                            Key::Escape => {
                                                event.stop_propagation();
                                                viewer.write().close_popup();
                                            }
                                            _ => crate::app::field_keeps(&event),
                                        },
                                    }
                                    span { class: "menu-row-label", "pages" }
                                    button {
                                        class: "chip action menu-pages-save",
                                        "data-item": "split-every",
                                        onclick: move |_| viewer.write().split_every(),
                                        "Split"
                                    }
                                }
                            }
                        }
                    }
                    div { class: "organiser-split",
                        onmousedown: move |event| event.stop_propagation(),
                        button {
                            "aria-label": "Select",
                            class: if selecting { "chip on" } else { "chip" },
                            "data-item": "select",
                            disabled: empty.then_some("true"),
                            onclick: move |_| viewer.write().toggle_popup(Popup::Select),
                            Icon { name: "check", stroke: ink.clone() }
                            span { class: "chip-label", "Select" }
                            {tip("Select pages")}
                        }
                        if selecting {
                            div { class: "menu organiser-split-menu", role: "menu",
                                button {
                                    class: "menu-item",
                                    "data-item": "select-all",
                                    onclick: move |_| viewer.write().pick_sheets(None),
                                    span { class: "menu-label", "All pages" }
                                }
                                button {
                                    class: "menu-item",
                                    "data-item": "select-odd",
                                    onclick: move |_| viewer.write().pick_sheets(Some(true)),
                                    span { class: "menu-label", "Odd pages" }
                                }
                                button {
                                    class: "menu-item",
                                    "data-item": "select-even",
                                    onclick: move |_| viewer.write().pick_sheets(Some(false)),
                                    span { class: "menu-label", "Even pages" }
                                }
                                div { class: "menu-row menu-pages",
                                    span { class: "menu-row-label", "Pages" }
                                    input {
                                        class: "menu-pages-field organiser-typed",
                                        r#type: "text",
                                        value: "{typed}",
                                        "aria-label": "Pages to select",
                                        "data-keyboard": "pages",
                                        onmounted: move |event| {
                                            let task = event.data().set_focus(true);
                                            spawn(async move { let _ = task.await; });
                                        },
                                        oninput: move |event| {
                                            if let Some(organiser) = viewer.write().organiser.as_mut() {
                                                organiser.typed = event.value();
                                            }
                                        },
                                        onkeydown: move |event| match event.key() {
                                            Key::Enter => {
                                                event.stop_propagation();
                                                viewer.write().pick_typed_sheets();
                                            }
                                            Key::Escape => {
                                                event.stop_propagation();
                                                viewer.write().close_popup();
                                            }
                                            _ => crate::app::field_keeps(&event),
                                        },
                                    }
                                    button {
                                        class: "chip action menu-pages-save",
                                        "data-item": "select-typed",
                                        onclick: move |_| viewer.write().pick_typed_sheets(),
                                        "Select"
                                    }
                                    // The short way to a few pages of a
                                    // document: type them, keep them, save.
                                    button {
                                        class: "chip action menu-pages-save",
                                        "data-item": "keep-typed",
                                        onclick: move |_| viewer.write().keep_typed_sheets(),
                                        "Keep only"
                                    }
                                }
                                div { class: "menu-pages-hint", "For example 3, 5-8, 10-" }
                            }
                        }
                    }
                    div { class: "organiser-split",
                        onmousedown: move |event| event.stop_propagation(),
                        button {
                            "aria-label": "Layout",
                            class: if laying { "chip on" } else { "chip" },
                            "data-item": "layout",
                            disabled: empty.then_some("true"),
                            onclick: move |_| viewer.write().toggle_popup(Popup::Layout),
                            Icon { name: "book", stroke: ink.clone() }
                            span { class: "chip-label", "Layout" }
                            {tip("Pages on each sheet")}
                        }
                        if laying {
                            div { class: "menu organiser-split-menu", role: "menu",
                                for (each, item, label) in [
                                    (Layout::One, "layout-one", "One page on each sheet"),
                                    (Layout::Two, "layout-two", "Two pages on each sheet"),
                                    (Layout::Booklet, "layout-booklet", "A booklet, to fold in the middle"),
                                ] {
                                    button {
                                        class: if layout == each { "menu-item on" } else { "menu-item" },
                                        "data-item": item,
                                        onclick: move |_| viewer.write().lay_out_sheets(each),
                                        Tick { on: layout == each, stroke: ink.clone() }
                                        span { class: "menu-label", "{label}" }
                                    }
                                }
                            }
                        }
                    }
                    div { class: "zoom-group organiser-size",
                        button {
                            class: "chip",
                            "data-item": "smaller",
                            "aria-label": "Smaller pages",
                            onclick: move |_| viewer.write().grow_sheets(false),
                            "−"
                            {tip("Smaller pages")}
                        }
                        button {
                            class: "chip",
                            "data-item": "larger",
                            "aria-label": "Larger pages",
                            onclick: move |_| viewer.write().grow_sheets(true),
                            "+"
                            {tip("Larger pages")}
                        }
                    }
                }
                div { class: "organiser-ends",
                    // "Cancel", beside the two ways of saving: it puts the
                    // draft away unsaved.
                    button {
                        class: "chip action",
                        "data-item": "cancel",
                        disabled: busy.then_some("true"),
                        onclick: move |_| viewer.write().close_organiser(),
                        "Cancel"
                    }
                    if into {
                        // Always there, so that it does not come and go
                        // with the draft. Where it cannot write the draft, it
                        // is grey, and a click says why.
                        button {
                            class: if kept_from.is_some() { "chip action off" } else { "chip action" },
                            "data-item": "save-into",
                            "aria-label": "Save",
                            "aria-disabled": kept_from.is_some().then_some("true"),
                            disabled: (busy || reading).then_some("true"),
                            onclick: move |_| viewer.write().save_into_document(),
                            "Save"
                            if let Some(why) = &kept_from {
                                {tip(why)}
                            }
                        }
                    }
                    button {
                        class: "chip action primary",
                        "data-item": "save-as",
                        disabled: (busy || reading || empty).then_some("true"),
                        onclick: move |_| viewer.write().save_arranged(),
                        "{save_label}"
                    }
                }
            }
            div {
                class: "organiser-grid",
                "data-scroll": "{scroll}",
                onwheel: move |event| {
                    let height = viewer.read().organiser.as_ref().map_or(0.0, |o| o.height);
                    let delta = -match event.delta() {
                        WheelDelta::Pixels(delta) => delta.y,
                        WheelDelta::Lines(delta) => delta.y * 60.0,
                        WheelDelta::Pages(delta) => delta.y * height,
                    };
                    viewer.write().scroll_organiser(delta);
                },
                div {
                    class: "organiser-sheets",
                    style: "height: {total}px; top: {-scroll}px;",
                    if empty {
                        p { class: "organiser-empty", "Add files to combine their pages into one." }
                    }
                    for (at, first, top, said) in heads {
                        div {
                            key: "h{at}",
                            class: "organiser-head",
                            style: "top: {top}px;",
                            if naming == Some(first) {
                                input {
                                    class: "menu-pages-field organiser-name",
                                    r#type: "text",
                                    value: "{named}",
                                    "aria-label": "Name of this file",
                                    "data-keyboard": "name",
                                    onmounted: move |event| {
                                        let task = event.data().set_focus(true);
                                        spawn(async move { let _ = task.await; });
                                    },
                                    onmousedown: move |event| event.stop_propagation(),
                                    oninput: move |event| {
                                        if let Some(organiser) = viewer.write().organiser.as_mut() {
                                            organiser.naming = event.value();
                                        }
                                    },
                                    onkeydown: move |event| match event.key() {
                                        Key::Enter => {
                                            event.stop_propagation();
                                            viewer.write().name_section();
                                        }
                                        Key::Escape => {
                                            event.stop_propagation();
                                            viewer.write().organiser_escape();
                                        }
                                        _ => crate::app::field_keeps(&event),
                                    },
                                }
                            } else if parts > 1 {
                                // The name is a button: a click types a new one.
                                button {
                                    class: "organiser-head-name nameable",
                                    "data-item": "name",
                                    title: "Name this file",
                                    onmousedown: move |event| event.stop_propagation(),
                                    onclick: move |_| viewer.write().open_name_field(first),
                                    "{said}"
                                }
                            } else {
                                span { class: "organiser-head-name", "{said}" }
                            }
                            if first > 0 {
                                button {
                                    class: "chip organiser-join",
                                    "data-item": "join",
                                    onmousedown: move |event| event.stop_propagation(),
                                    onclick: move |_| viewer.write().join_sheets(first),
                                    Icon { name: "pages", stroke: surround_ink.clone() }
                                    span { "Join with the file above" }
                                }
                            }
                        }
                    }
                    for (at, page, place, label, is_picked, key, source, view) in pages {
                        Leaf {
                            key: "{key}",
                            viewer,
                            chosen: chosen[source].clone(),
                            at,
                            page,
                            place,
                            label,
                            picked: is_picked,
                            view,
                            on_accent: on_accent.clone(),
                        }
                    }
                    if let Some((x, y, height)) = line {
                        div { class: "organiser-drop", style: "left: {x}px; top: {y}px; height: {height}px;" }
                    }
                }
                // The document's scrollbar, for the grid. It stays while
                // there is more than fits, since nothing else here says how
                // far down a long document the grid is.
                if let Some((top, height)) = thumb {
                    div {
                        class: "scrollbar",
                        onmousedown: move |event| {
                            viewer.write().press_bar(event.client_coordinates().y);
                        },
                        div {
                            class: if on_bar { "bar-thumb held" } else { "bar-thumb" },
                            style: "top: {top}px; height: {height}px;",
                        }
                    }
                }
            }
            if let Some((at, left, top, room, cut)) = sheet_menu {
                div { class: "menu context sheet-menu", role: "menu", "aria-label": "Page",
                    onmousedown: move |event| event.stop_propagation(),
                    style: "top: {top}px; left: {left}px; max-height: {room}px;",
                    onwheel: move |event| if cut { crate::app::keep_wheel(viewer, &event) },
                    // In a window too short for all of it, the menu scrolls.
                    div { class: if cut { "menu-rows cut" } else { "menu-rows" },
                        button {
                            class: "menu-item",
                            "data-item": "menu-turn-left",
                            onclick: move |_| viewer.write().turn_sheets(-1),
                            Icon { name: "rotateLeft", stroke: ink.clone() }
                            span { class: "menu-label", "Turn left" }
                        }
                        button {
                            class: "menu-item",
                            "data-item": "menu-turn-right",
                            onclick: move |_| viewer.write().turn_sheets(1),
                            Icon { name: "rotateRight", stroke: ink.clone() }
                            span { class: "menu-label", "Turn right" }
                        }
                        button {
                            class: "menu-item",
                            "data-item": "duplicate",
                            onclick: move |_| viewer.write().duplicate_sheets(),
                            Icon { name: "copy", stroke: ink.clone() }
                            span { class: "menu-label", "Duplicate" }
                        }
                        button {
                            class: "menu-item",
                            "data-item": "blank",
                            onclick: move |_| viewer.write().add_blank(at),
                            Icon { name: "document", stroke: ink.clone() }
                            span { class: "menu-label", "Add a blank page after" }
                        }
                        button {
                            class: "menu-item",
                            "data-item": "reverse",
                            disabled: (!can_reverse).then_some("true"),
                            onclick: move |_| viewer.write().reverse_sheets(),
                            Icon { name: "pages", stroke: ink.clone() }
                            span { class: "menu-label", if picked > 1 { "Reverse these pages" } else { "Reverse all pages" } }
                        }
                        button {
                            class: "menu-item",
                            "data-item": "interleave",
                            disabled: (!can_reverse).then_some("true"),
                            onclick: move |_| viewer.write().interleave_sheets(),
                            Icon { name: "pages", stroke: ink.clone() }
                            span { class: "menu-label", if can_keep { "Interleave with the other pages" } else { "Interleave the two halves" } }
                        }
                        button {
                            class: "menu-item",
                            "data-item": "menu-cut",
                            disabled: uncut.then_some("true"),
                            onclick: move |_| viewer.write().cut_sheets(),
                            Icon { name: "pages", stroke: ink.clone() }
                            span { class: "menu-label", if joins { "Join with the file above" } else { "New file here" } }
                        }
                        // For a long document, where dragging across hundreds
                        // of pages is slow.
                        div { class: "menu-row menu-pages",
                            span { class: "menu-row-label", "Move to page" }
                            input {
                                class: "menu-pages-field organiser-move",
                                r#type: "text",
                                value: "{moving_to}",
                                "aria-label": "Page to move to",
                                oninput: move |event| {
                                    if let Some(organiser) = viewer.write().organiser.as_mut() {
                                        organiser.moving_to = event.value();
                                    }
                                },
                                onkeydown: move |event| match event.key() {
                                    Key::Enter => {
                                        event.stop_propagation();
                                        viewer.write().move_typed_sheets();
                                    }
                                    Key::Escape => {
                                        event.stop_propagation();
                                        viewer.write().close_popup();
                                    }
                                    _ => crate::app::field_keeps(&event),
                                },
                            }
                            button {
                                class: "chip action menu-pages-save",
                                "data-item": "move-typed",
                                onclick: move |_| viewer.write().move_typed_sheets(),
                                "Move"
                            }
                        }
                        div { class: "menu-rule" }
                        button {
                            class: "menu-item",
                            "data-item": "keep-only",
                            disabled: (!can_keep).then_some("true"),
                            onclick: move |_| viewer.write().keep_sheets(),
                            Icon { name: "check", stroke: ink.clone() }
                            span { class: "menu-label", if picked > 1 { "Keep only these pages" } else { "Keep only this page" } }
                        }
                        button {
                            class: "menu-item",
                            "data-item": "menu-remove",
                            onclick: move |_| viewer.write().remove_sheets(),
                            Icon { name: "trash", stroke: danger.clone() }
                            span { class: "menu-label", "Remove" }
                        }
                        if cut {
                            div { class: "menu-rows-end" }
                        }
                    }
                }
            }
            if let Some(((x, y), many)) = lifted {
                div {
                    class: "organiser-lift",
                    style: "left: {x + 12.0}px; top: {y + 12.0}px;",
                    if many == 1 { "1 page" } else { "{many} pages" }
                }
            }
        }
    }
}

/// What a button of the bar says while the pointer is on it. A screen
/// reader has the button's own name.
fn tip(says: &str) -> Element {
    rsx! {
        span { class: "organiser-tip", "aria-hidden": "true", "{says}" }
    }
}

/// One page in the grid.
#[component]
fn Leaf(
    mut viewer: Signal<Viewer>,
    chosen: Chosen,
    at: usize,
    page: usize,
    place: Place,
    label: String,
    picked: bool,
    view: View,
    on_accent: String,
) -> Element {
    // A widget is handed to Blitz once, so the turn is a cell it reads.
    let turned = use_hook(|| std::rc::Rc::new(std::cell::Cell::new(view)));
    turned.set(view);
    let widget = use_hook(|| {
        let shell = dioxus_core::try_consume_context::<
            std::sync::Arc<dyn blitz_traits::shell::ShellProvider>,
        >();
        CustomWidgetAttr::new(PageWidget::new(page, turned.clone(), chosen.clone(), shell).plain())
    });
    let Place {
        x,
        y,
        width,
        height,
    } = place;
    rsx! {
        button {
            class: if picked { "sheet picked" } else { "sheet" },
            "data-sheet": "{at}",
            style: "left: {x}px; top: {y}px; width: {width}px;",
            onclick: move |event| {
                // ⌘ on a Mac and Ctrl elsewhere adds a page to the selection.
                // On a Mac, Ctrl with a click asks for the menu instead.
                let held = event.modifiers();
                let adds = crate::keymap::command(held) || (!cfg!(target_os = "macos") && held.ctrl());
                viewer.write().click_sheet(at, adds, held.shift());
            },
            onmousedown: move |event| {
                event.stop_propagation();
                let at_pointer = event.client_coordinates();
                if crate::app::asks_for_context(&event) {
                    event.prevent_default();
                    viewer.write().open_sheet_menu(at, (at_pointer.x, at_pointer.y));
                } else if event.trigger_button() == Some(dioxus::html::input_data::MouseButton::Primary) {
                    viewer.write().close_popup();
                    viewer.write().press_sheet(at, (at_pointer.x, at_pointer.y));
                }
            },
            ondoubleclick: move |_| viewer.write().read_sheet(at),
            div {
                class: "sheet-picture",
                style: "width: {width}px; height: {height}px;",
                object {
                    "data": widget,
                    // See `Thumb` in `sidebar.rs`: the click has to reach
                    // the button around the picture.
                    style: "display: block; pointer-events: none; width: {width}px; height: {height}px;",
                }
                if picked {
                    span { class: "thumb-tick", "aria-label": "Chosen", Icon { name: "check", stroke: on_accent } }
                }
            }
            span { class: "sheet-label", "{label}" }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A document of US Letter pages, which is all the draft asks of one.
    struct Pages(usize);

    impl PageSource for Pages {
        fn pages(&self) -> usize {
            self.0
        }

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
            _take: &mut dyn FnMut(crate::render::Bitmap),
        ) -> Result<(), String> {
            Err("these pages are never drawn".to_string())
        }

        fn opened_in(&self) -> f64 {
            0.0
        }
    }

    /// A draft of `count` pages, with a file beginning at each page that
    /// `begins` names, three pages to a row.
    fn draft(count: usize, begins: &[(usize, &str)]) -> Organiser {
        let source = source("draft.pdf", count, true);
        let width = 2.0 * PAD + 3.0 * 100.0 + 2.0 * GAP;
        let mut organiser = Organiser::new(vec![source], width, 800.0, 100.0);
        for &(at, name) in begins {
            organiser.sheets[at].begins = Some(name.to_string());
        }
        organiser.relayout(100.0);
        organiser
    }

    /// A file of `count` pages; `own` when it is the window's document.
    fn source(file: &str, count: usize, own: bool) -> Source {
        let (_, theme) = crate::theme::BUILT_IN[0];
        let theme: crate::theme::Theme = toml::from_str(theme).expect("a shipped theme");
        Source::new(
            file.into(),
            file.into(),
            own,
            None,
            Arc::new(Pages(count)),
            Chosen::new(crate::palette::resolve(&theme, false)),
            false,
        )
    }

    #[test]
    fn a_source_added_again_is_the_same_source() {
        let mut organiser = draft(2, &[]);
        organiser.add(vec![source("blank.pdf", 1, false)]);
        pick(&mut organiser, &[0]);
        organiser.add_from(1);
        assert_eq!(organiser.sources.len(), 2);
        let pages: Vec<(usize, usize)> = organiser
            .sheets
            .iter()
            .map(|s| (s.source, s.page))
            .collect();
        assert_eq!(pages, [(0, 0), (1, 0), (0, 1), (1, 0)]);
        assert_eq!(organiser.picked, BTreeSet::from([1]));
    }

    #[test]
    fn a_page_is_called_by_its_file_only_while_the_draft_has_two() {
        let mut organiser = draft(2, &[]);
        assert_eq!(organiser.label(0), "1");
        organiser.add(vec![source("other.pdf", 1, false)]);
        assert_eq!(organiser.label(0), "1 (page 1, draft.pdf)");
        assert_eq!(organiser.label(2), "3 (page 1, other.pdf)");
        organiser.undo();
        assert_eq!(organiser.label(0), "1");
    }

    /// Each file of the draft: its name and its pages.
    fn files(organiser: &Organiser) -> Vec<(String, Vec<usize>)> {
        (organiser.parts().into_iter())
            .map(|range| {
                let name = organiser.sheets[range.start].begins.clone();
                let pages = organiser.sheets[range]
                    .iter()
                    .map(|sheet| sheet.page)
                    .collect();
                (name.unwrap_or_default(), pages)
            })
            .collect()
    }

    fn pick(organiser: &mut Organiser, pages: &[usize]) {
        organiser.picked = pages.iter().copied().collect();
        organiser.picked_from = pages.first().copied();
    }

    #[test]
    fn a_file_whose_first_page_is_moved_begins_with_the_next() {
        let named = |name: &str, pages: &[usize]| (name.to_string(), pages.to_vec());
        let mut organiser = draft(5, &[(2, "B")]);
        pick(&mut organiser, &[2]);
        organiser.move_to(5, false);
        assert_eq!(
            files(&organiser),
            [named("", &[0, 1]), named("B", &[3, 4, 2])]
        );
        // To the end of the file before, it leaves its own file behind.
        let mut organiser = draft(5, &[(2, "B")]);
        pick(&mut organiser, &[2]);
        organiser.move_to(2, false);
        assert_eq!(
            files(&organiser),
            [named("", &[0, 1, 2]), named("B", &[3, 4])]
        );
        // Let go of where it was, nothing changes.
        let mut organiser = draft(5, &[(2, "B")]);
        pick(&mut organiser, &[2]);
        organiser.move_to(3, false);
        assert_eq!(
            files(&organiser),
            [named("", &[0, 1]), named("B", &[2, 3, 4])]
        );
        assert!(organiser.undo.is_empty(), "and no step is kept");
    }

    #[test]
    fn a_whole_file_put_back_is_still_its_own_file() {
        let named = |name: &str, pages: &[usize]| (name.to_string(), pages.to_vec());
        let before = [named("A", &[0, 1]), named("B", &[2, 3])];
        for (to, leads) in [(0, false), (1, false), (2, false)] {
            let mut organiser = draft(4, &[(0, "A"), (2, "B")]);
            pick(&mut organiser, &[0, 1]);
            organiser.move_to(to, leads);
            assert_eq!(files(&organiser), before, "let go of before page {to}");
            assert!(organiser.undo.is_empty(), "and no step is kept");
        }
        // A file of one page, let go of on its own heading or just after it.
        for (to, leads) in [(2, true), (3, false)] {
            let mut organiser = draft(5, &[(2, "B"), (3, "C")]);
            pick(&mut organiser, &[2]);
            organiser.move_to(to, leads);
            assert_eq!(
                files(&organiser),
                [named("", &[0, 1]), named("B", &[2]), named("C", &[3, 4])]
            );
        }
        // At the end of the file before, it joins that file.
        let mut organiser = draft(5, &[(2, "B"), (3, "C")]);
        pick(&mut organiser, &[2]);
        organiser.move_to(2, false);
        assert_eq!(
            files(&organiser),
            [named("", &[0, 1, 2]), named("C", &[3, 4])]
        );
        // The last page of a file, let go of at the start of the next file,
        // begins it.
        let mut organiser = draft(4, &[(0, "A"), (2, "B")]);
        pick(&mut organiser, &[1]);
        organiser.move_to(2, true);
        assert_eq!(
            files(&organiser),
            [named("A", &[0]), named("B", &[1, 2, 3])]
        );
        // Pages gathered just after a whole file keep its name.
        let mut organiser = draft(6, &[(0, "A"), (2, "B")]);
        pick(&mut organiser, &[0, 1, 5]);
        organiser.move_to(2, false);
        assert_eq!(
            files(&organiser),
            [named("A", &[0, 1, 5]), named("B", &[2, 3, 4])]
        );
    }

    #[test]
    fn pages_moved_to_a_page_typed_begin_there() {
        let pages = |organiser: &Organiser| -> Vec<usize> {
            organiser.sheets.iter().map(|sheet| sheet.page).collect()
        };
        let mut organiser = draft(6, &[]);
        pick(&mut organiser, &[1, 2]);
        assert!(organiser.move_to_page(4));
        assert_eq!(pages(&organiser), [0, 3, 4, 1, 2, 5]);
        assert!(organiser.move_to_page(5), "the last place there is");
        assert_eq!(pages(&organiser), [0, 3, 4, 5, 1, 2]);
        assert!(organiser.move_to_page(1));
        assert_eq!(pages(&organiser), [1, 2, 0, 3, 4, 5]);
        assert!(!organiser.move_to_page(0));
        assert!(!organiser.move_to_page(6));
    }

    /// Undone under a held drag or an open page's menu, neither is left
    /// naming a place that may now hold another page.
    #[test]
    fn an_undo_lets_go_of_a_drag_and_closes_a_page_menu() {
        let mut organiser = draft(4, &[]);
        pick(&mut organiser, &[0]);
        organiser.remove();
        organiser.drag = Some(Drag {
            at: (0.0, 0.0),
            landing: None,
        });
        organiser.popup = Some(Popup::Sheet(2, (0.0, 0.0)));
        assert!(organiser.undo());
        assert!(organiser.drag.is_none() && organiser.popup.is_none());
        assert!(organiser.dragged, "the release is not a click on a page");
    }

    #[test]
    fn every_page_dragged_changes_nothing() {
        let mut organiser = draft(4, &[(0, "A"), (2, "B")]);
        organiser.pick_all();
        for to in 0..=4 {
            organiser.move_to(to, false);
        }
        organiser.move_to(2, true);
        assert_eq!(
            files(&organiser),
            [("A".to_string(), vec![0, 1]), ("B".to_string(), vec![2, 3])]
        );
        assert!(organiser.undo.is_empty());
    }

    #[test]
    fn pages_moved_to_the_front_begin_the_first_file() {
        let mut organiser = draft(4, &[(0, "Front matter"), (2, "One")]);
        pick(&mut organiser, &[3]);
        organiser.move_to(0, false);
        assert_eq!(
            files(&organiser),
            [
                ("Front matter".to_string(), vec![3, 0, 1]),
                ("One".to_string(), vec![2])
            ]
        );
    }

    /// Files numbered 1 to 12 sort in order in a folder.
    #[test]
    fn ten_parts_or_more_are_numbered_with_two_digits() {
        let mut organiser = draft(12, &[]);
        organiser.split_every(1);
        let names = organiser.part_names();
        assert!(names.is_sorted(), "{names:?}");
        assert_eq!((&*names[0], &*names[11]), ("part 01", "part 12"));
        organiser.split_every(6);
        assert_eq!(organiser.part_names(), ["part 1", "part 2"]);
    }

    /// The pages on screen stay on screen when their size or the window's
    /// changes, and the selected page before the others.
    #[test]
    fn pages_of_another_size_are_the_same_pages() {
        let mut organiser = draft(200, &[]);
        let shown = |organiser: &Organiser, at: usize| {
            let row = organiser.grid.row_of(at).unwrap();
            row.top >= organiser.scroll && row.bottom <= organiser.scroll + organiser.height
        };
        organiser.click(120, false, false);
        organiser.reveal(120);
        for larger in [false, true, true, true, false] {
            organiser.grow(larger);
            assert!(shown(&organiser, 120), "at {}", organiser.grid.size);
        }
        organiser.resize(organiser.width * 2.0, organiser.height);
        assert!(shown(&organiser, 120), "in a wider window");
        // With no page selected, the first page in view is.
        organiser.picked.clear();
        for larger in [false, true, true] {
            let first = (0..200).find(|&at| shown(&organiser, at)).unwrap();
            assert!(first > 80, "far from the top");
            organiser.grow(larger);
            assert!(shown(&organiser, first), "at {}", organiser.grid.size);
        }
        // At the top, it stays the top.
        let mut organiser = draft(200, &[]);
        organiser.grow(true);
        organiser.grow(false);
        assert_eq!(organiser.scroll, 0.0);
    }

    /// Going through a scan page by page and removing some of them, the
    /// arrows go on from the pages removed, not from the first page.
    #[test]
    fn an_arrow_after_a_removal_goes_on_from_there() {
        let mut organiser = draft(9, &[]);
        organiser.click(5, false, false);
        organiser.remove();
        assert!(organiser.picked.is_empty());
        assert_eq!(organiser.step_to(1, 0, false), Some(5), "the page after");
        organiser.remove();
        assert_eq!(organiser.step_to(-1, 0, false), Some(4), "the page before");
        // The last page removed leaves the page before it.
        organiser.click(6, false, false);
        organiser.remove();
        assert_eq!(organiser.step_to(0, 1, false), Some(5));
        // Undone and redone, it is the same place.
        organiser.click(2, false, false);
        organiser.remove();
        organiser.click(0, false, false);
        organiser.undo();
        organiser.redo();
        assert_eq!(organiser.step_to(1, 0, true), Some(2));
        assert_eq!(organiser.picked, BTreeSet::from([2]));
    }

    #[test]
    fn shift_with_an_arrow_after_selecting_every_page_shrinks_it_from_the_end() {
        let mut organiser = draft(9, &[]);
        organiser.click(5, false, false);
        organiser.pick_all();
        organiser.step_to(-1, 0, true);
        assert_eq!(organiser.picked, (0..=7).collect());
    }

    #[test]
    fn shift_with_an_arrow_moves_the_far_end_of_the_selection() {
        let mut organiser = draft(9, &[]);
        organiser.click(5, false, false);
        organiser.step_to(-1, 0, true);
        organiser.step_to(-1, 0, true);
        assert_eq!(organiser.picked, BTreeSet::from([3, 4, 5]));
        organiser.step_to(1, 0, true);
        assert_eq!(organiser.picked, BTreeSet::from([4, 5]));
        organiser.step_to(1, 0, true);
        organiser.step_to(1, 0, true);
        assert_eq!(organiser.picked, BTreeSet::from([5, 6]));
        // Up a row of three, then another, as far as the first page.
        organiser.step_to(0, -1, true);
        assert_eq!(organiser.picked, BTreeSet::from([3, 4, 5]));
        organiser.step_to(0, -1, true);
        assert_eq!(organiser.picked, BTreeSet::from([0, 1, 2, 3, 4, 5]));
    }

    #[test]
    fn splitting_again_keeps_the_readers_own_copies() {
        let chapters = [("One".to_string(), 1, false), ("Two".to_string(), 3, true)];
        let mut organiser = draft(4, &[]);
        pick(&mut organiser, &[1]);
        organiser.duplicate();
        organiser.split_at(&[(0, chapters.to_vec())]);
        let split = files(&organiser);
        assert_eq!(
            split,
            [
                ("One".to_string(), vec![0, 1, 1, 2]),
                ("Two".to_string(), vec![2, 3])
            ]
        );
        organiser.split_at(&[(0, chapters.to_vec())]);
        assert_eq!(files(&organiser), split);
    }

    /// Each file added is split at its own chapters.
    #[test]
    fn every_source_is_split_at_its_own_chapters() {
        let mut organiser = draft(3, &[]);
        organiser.add(vec![source("other.pdf", 3, false)]);
        let one = vec![("One".to_string(), 1, false), ("Two".to_string(), 3, true)];
        let other = vec![("A".to_string(), 1, false), ("B".to_string(), 2, false)];
        organiser.split_at(&[(0, one), (1, other)]);
        assert_eq!(
            files(&organiser),
            [
                ("One".to_string(), vec![0, 1, 2]),
                ("Two".to_string(), vec![2]),
                ("A".to_string(), vec![0]),
                ("B".to_string(), vec![1, 2])
            ]
        );
    }

    #[test]
    fn splitting_again_keeps_a_shared_page_whose_other_copy_was_taken_out() {
        let chapters = [("One".to_string(), 1, false), ("Two".to_string(), 3, true)];
        let mut organiser = draft(4, &[]);
        organiser.split_at(&[(0, chapters.to_vec())]);
        assert_eq!(
            files(&organiser),
            [
                ("One".to_string(), vec![0, 1, 2]),
                ("Two".to_string(), vec![2, 3])
            ]
        );
        pick(&mut organiser, &[3, 4]);
        organiser.remove();
        organiser.split_at(&[(0, chapters.to_vec())]);
        let pages: Vec<usize> = organiser.sheets.iter().map(|sheet| sheet.page).collect();
        assert!(
            pages.contains(&2),
            "page 3 is still in the draft: {pages:?}"
        );
    }

    #[test]
    fn splitting_every_few_pages_takes_out_a_chapters_second_copy() {
        let chapters = [("One".to_string(), 1, false), ("Two".to_string(), 3, true)];
        let mut organiser = draft(4, &[]);
        organiser.split_at(&[(0, chapters.to_vec())]);
        assert_eq!(organiser.sheets.len(), 5);
        organiser.split_every(2);
        let pages: Vec<usize> = organiser.sheets.iter().map(|sheet| sheet.page).collect();
        assert_eq!(pages, [0, 1, 2, 3]);
        assert_eq!(files(&organiser).len(), 2);
    }

    #[test]
    fn only_pages_from_several_files_are_named_after_their_file() {
        let mut organiser = draft(2, &[]);
        organiser.add(vec![source(BLANK, 1, false)]);
        assert_eq!(called(&organiser), ["1", "2", "Blank page"]);
        organiser.add(vec![source("draft.pdf", 2, false)]);
        assert_eq!(
            called(&organiser),
            ["1", "2", "3 (blank page)", "4 (page 1)", "5 (page 2)"]
        );
        organiser.add(vec![source("other.pdf", 1, false)]);
        assert_eq!(organiser.label(0), "1 (page 1, draft.pdf)");
    }

    fn called(organiser: &Organiser) -> Vec<String> {
        (0..organiser.sheets.len())
            .map(|at| organiser.label(at))
            .collect()
    }

    /// A page is typed as it is called under its picture, whether that is
    /// its number in the file or its place in the draft.
    #[test]
    fn a_page_is_typed_as_it_is_called() {
        let mut organiser = draft(6, &[]);
        organiser.sources[0].labels = ["i", "ii", "A-1", "A-2", "1", "2"]
            .map(String::from)
            .to_vec();
        organiser.relayout(100.0);
        let typed = |organiser: &mut Organiser, typed: &str| {
            let answer = organiser.pick_typed(typed);
            answer.map(|()| organiser.picked.iter().copied().collect::<Vec<_>>())
        };
        assert_eq!(typed(&mut organiser, "1-2"), Ok(vec![4, 5]));
        assert_eq!(typed(&mut organiser, "II, a-1"), Ok(vec![1, 2]));
        assert_eq!(typed(&mut organiser, "A-1-A-2 1-"), Ok(vec![2, 3, 4, 5]));
        assert_eq!(typed(&mut organiser, "3"), Err("3".into()));
        organiser.pick_parity(true);
        assert_eq!(organiser.picked, BTreeSet::from([0, 2, 4]));
        // By their places, if that is how the reading view calls them.
        organiser.printed = false;
        organiser.relayout(100.0);
        assert_eq!(typed(&mut organiser, "3"), Ok(vec![2]));
        organiser.printed = true;
        // A page taken out leaves the others their numbers.
        pick(&mut organiser, &[1]);
        organiser.remove();
        assert_eq!(called(&organiser), ["i", "A-1", "A-2", "1", "2"]);
        // Moved, the pages are numbered from 1.
        pick(&mut organiser, &[4]);
        organiser.move_to(0, false);
        assert_eq!(
            called(&organiser),
            [
                "1 (page 2)",
                "2 (page i)",
                "3 (page A-1)",
                "4 (page A-2)",
                "5 (page 1)"
            ]
        );
        assert_eq!(typed(&mut organiser, "5"), Ok(vec![4]));
        assert_eq!(typed(&mut organiser, "i"), Err("i".into()));
        organiser.pick_parity(false);
        assert_eq!(organiser.picked, BTreeSet::from([1, 3]));
        // Two pages of one name are told apart by their places.
        let mut organiser = draft(2, &[]);
        organiser.sources[0].labels = vec!["1".into(), "1".into()];
        organiser.relayout(100.0);
        assert_eq!(called(&organiser), ["1", "2 (page 1)"]);
    }

    #[test]
    fn a_range_is_typed_either_way_round_and_with_any_dash() {
        let mut organiser = draft(8, &[]);
        for typed in ["4-6", "6-4", "4 - 6", "4\u{2013}6", "4 5 6", "4,5, 6"] {
            organiser.picked.clear();
            assert_eq!(organiser.pick_typed(typed), Ok(()), "{typed}");
            assert_eq!(organiser.picked, BTreeSet::from([3, 4, 5]), "{typed}");
        }
        // What is not here is said, and nothing else is selected without it.
        for (typed, missing) in [
            ("2, 40", "40"),
            ("2, 5-40", "5-40"),
            ("x", "x"),
            (" , ", ""),
        ] {
            assert_eq!(organiser.pick_typed(typed), Err(missing.into()), "{typed}");
            assert_eq!(organiser.picked, BTreeSet::from([3, 4, 5]), "{typed}");
        }
    }

    #[test]
    fn a_chapter_whose_first_page_is_gone_begins_at_its_next() {
        let chapters = [
            ("One".to_string(), 1, false),
            ("Two".to_string(), 3, false),
            ("Three".to_string(), 5, false),
        ];
        let mut organiser = draft(6, &[]);
        pick(&mut organiser, &[2]);
        organiser.remove();
        organiser.split_at(&[(0, chapters.to_vec())]);
        let names: Vec<String> = files(&organiser)
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert_eq!(names, ["One", "Two", "Three"]);
        assert_eq!(files(&organiser)[1].1, [3]);
    }

    #[test]
    fn splitting_every_few_pages_keeps_the_first_files_name() {
        let mut organiser = draft(4, &[(0, "Notes"), (1, "B")]);
        organiser.split_every(2);
        assert_eq!(
            files(&organiser),
            [
                ("Notes".to_string(), vec![0, 1]),
                (String::new(), vec![2, 3])
            ]
        );
    }

    #[test]
    fn a_new_file_begins_at_the_next_selected_page_past_the_first() {
        let mut organiser = draft(8, &[]);
        pick(&mut organiser, &[0, 5]);
        assert_eq!(organiser.cut_at(), Some(5));
        pick(&mut organiser, &[0, 1, 2]);
        assert_eq!(organiser.cut_at(), Some(3));
        pick(&mut organiser, &[0, 1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(organiser.cut_at(), None);
        pick(&mut organiser, &[0, 5]);
        organiser.cut();
        assert!(organiser.cut_joins());
        organiser.cut();
        assert_eq!(files(&organiser), [(String::new(), (0..8).collect())]);
    }

    #[test]
    fn splitting_every_few_pages_as_it_is_split_keeps_no_step() {
        let mut organiser = draft(4, &[(2, "")]);
        organiser.split_every(2);
        assert!(organiser.undo.is_empty());
    }

    #[test]
    fn interleaving_that_changes_nothing_keeps_no_step() {
        let mut organiser = draft(2, &[]);
        pick(&mut organiser, &[1]);
        organiser.interleave();
        assert!(organiser.undo.is_empty());
        assert_eq!(files(&organiser), [(String::new(), vec![0, 1])]);
    }

    #[test]
    fn undoing_keep_only_selects_the_pages_that_were_kept() {
        let mut organiser = draft(5, &[]);
        pick(&mut organiser, &[1, 2]);
        organiser.keep_only();
        assert_eq!(organiser.sheets.len(), 2);
        organiser.undo();
        assert_eq!(organiser.sheets.len(), 5);
        assert_eq!(organiser.picked, BTreeSet::from([1, 2]));
    }

    #[test]
    fn redoing_a_step_selects_what_the_step_selected() {
        let mut organiser = draft(6, &[]);
        pick(&mut organiser, &[1, 2]);
        organiser.remove();
        pick(&mut organiser, &[0]);
        organiser.undo();
        assert_eq!(organiser.picked, BTreeSet::from([1, 2]));
        organiser.redo();
        assert!(organiser.picked.is_empty(), "the removed pages are gone");
        pick(&mut organiser, &[3]);
        organiser.duplicate();
        pick(&mut organiser, &[0]);
        organiser.undo();
        organiser.redo();
        assert_eq!(organiser.picked, BTreeSet::from([4]), "the copy");
        organiser.undo();
        assert_eq!(organiser.picked, BTreeSet::from([3]));
    }

    #[test]
    fn pages_left_after_a_removal_keep_the_name_of_their_own_file() {
        let mut organiser = draft(5, &[(0, "A"), (2, "B")]);
        pick(&mut organiser, &[0, 1, 2]);
        organiser.remove();
        assert_eq!(files(&organiser), [("B".to_string(), vec![3, 4])]);
    }

    fn letters(count: usize) -> Vec<Size> {
        vec![
            Size {
                width: 612.0,
                height: 792.0,
            };
            count
        ]
    }

    #[test]
    fn a_new_file_starts_a_new_section_on_a_new_row() {
        let mut begins = vec![false; 7];
        begins[5] = true;
        let grid = Grid::new(
            &letters(7),
            &begins,
            2.0 * PAD + 3.0 * 100.0 + 2.0 * GAP,
            100.0,
        );
        assert_eq!(grid.heads.len(), 2);
        assert_eq!((grid.heads[1].first, grid.heads[1].pages), (5, 2));
        // Three to a row: 0–2, 3–4, then the second file's 5–6.
        assert_eq!(grid.places[3].y, grid.places[4].y);
        assert!(grid.places[5].y > grid.places[3].y + HEAD);
        assert_eq!(grid.places[5].x, grid.places[0].x);
    }

    #[test]
    fn a_landing_is_before_the_page_under_the_pointer_or_after_the_row() {
        let begins = vec![false; 5];
        let grid = Grid::new(
            &letters(5),
            &begins,
            2.0 * PAD + 3.0 * 100.0 + 2.0 * GAP,
            100.0,
        );
        let one = grid.places[1];
        assert_eq!(grid.landing(one.x + 1.0, one.y + 10.0), (1, false));
        assert_eq!(
            grid.landing(one.x + one.width - 1.0, one.y + 10.0),
            (2, false)
        );
        // Past the last page of the first row: before the first of the next.
        assert_eq!(grid.landing(1000.0, one.y + 10.0), (3, false));
        // The line is at the end of the row the pointer is in, or before the
        // first page of the next row with the pointer there.
        let (end, start) = (one.y + 10.0, grid.places[3].y + 10.0);
        let (x, top, _) = grid.line(3, false, end).expect("a line");
        assert!(x > grid.places[2].x && top == grid.rows[0].top);
        let (x, top, _) = grid.line(3, false, start).expect("a line");
        assert!(x < grid.places[3].x && top == grid.rows[1].top);
        let last = grid.places[4];
        assert_eq!(grid.landing(1000.0, last.y + 10.0), (5, false));
    }

    #[test]
    fn the_line_shows_which_file_the_pages_land_in() {
        let organiser = draft(5, &[(2, "B")]);
        let grid = &organiser.grid;
        let (one, two) = (grid.places[1], grid.places[2]);
        let end_of_first = grid.landing(1000.0, one.y + 10.0);
        assert_eq!(end_of_first, (2, false));
        let (x, top, _) = grid.line(2, false, one.y + 10.0).expect("a line");
        assert!(
            x > one.x + one.width && top < two.y,
            "after page 2: {x}, {top}"
        );
        let (x, top, _) = grid.line(2, true, one.y + 10.0).expect("a line");
        assert!(x < two.x && top > one.y, "before page 3: {x}, {top}");
    }

    #[test]
    fn only_the_rows_near_the_view_are_drawn() {
        let begins = vec![false; 300];
        let grid = Grid::new(&letters(300), &begins, 2.0 * PAD + 100.0, 100.0);
        let drawn = grid.mounted(5000.0, 500.0);
        assert!(drawn.len() < 12, "{}", drawn.len());
        assert!(drawn.contains(&(((5000.0 - PAD - HEAD) / (100.0 + LABEL + ROW_GAP)) as usize + 1)));
    }

    #[test]
    fn a_press_is_let_go_of_when_the_pages_change() {
        let mut organiser = draft(4, &[]);
        pick(&mut organiser, &[3]);
        organiser.duplicate();
        organiser.press = Some((4, (0.0, 0.0)));
        organiser.undo();
        assert_eq!(organiser.press, None);
    }
}
