//! Marking a passage in a colour, and taking the mark off again.
//!
//! The reader sweeps a sentence, chooses a colour, and a `/Subtype /Highlight`
//! with `/QuadPoints` and `/C` goes into the PDF itself — the specification's
//! own annotation, the one Preview, Acrobat and Zotero all read. An
//! `/Underline` or a `/StrikeOut` is the same annotation with a line drawn
//! instead, and everything here treats the four text markups alike (see
//! [`Style`]). `markup-assessment.md` is the long form of what a highlight
//! is.
//!
//! An annotation already in the file can be *deleted*: [`remove`] is eleven
//! lines over `FPDFPage_RemoveAnnot`.
//!
//! What pdfium charges for it, and it is a real charge:
//!
//! *The save is a full rewrite.* `save_to_bytes` is `FPDF_SaveAsCopy` with
//! `flags = 0`, and `pdfium-render` does not expose the flags, so this
//! re-serialises the document. Nothing for an ordinary paper; a signed one is
//! appended to instead (`objects::incremental`), which is why [`standing`]
//! asks its questions.
//! Nothing is left beside the document: a reader's folder is theirs, and a
//! stray `.moonowl-original` in it reads as junk.
//!
//! *And the file has to be let go of before it can be written.* See
//! [`crate::render::PageSource::release`].

use pdfium_render::prelude::{
    PdfColor, PdfDocument, PdfPage, PdfPageAnnotation, PdfPageAnnotationCommon, PdfPageAnnotations,
    PdfQuadPoints, PdfRect, PdfiumLibraryBindingsAccessor, FS_POINTF,
};

pub use crate::library::HighlightStyle as Style;

use crate::objects::Update;
use crate::render::{PageText, Rect};

use chrono::{DateTime, FixedOffset, Local, NaiveDate, NaiveDateTime, TimeZone, Utc};

/// One passage marked in a colour, as this reader deals with it.
///
/// **No quote and no id of its own.** The quote is not written into the file: a
/// `/Contents` on a highlight is a *note*, which a reader asks for rather than
/// has invented on their behalf, and Preview would show every mark as a
/// comment. So the words are read back off the page — [`quote_under`] — which
/// has the property that matters: it is right for markup this reader did not
/// make.
///
/// The identity is `page` and `index`, good for as long as the document is the
/// one it was read from. Every write is followed by a reopen and a re-read, so
/// an index never crosses one. The app needs a durable id because its journal is
/// written before the file is; this list is read *from* the file.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    /// One-based, as every page number in this crate is.
    pub page: usize,
    /// Where it sits among the annotations of that page.
    pub index: usize,
    /// One rectangle per line the mark covers, in the page's own points
    /// counting from the top left — the space everything else in this crate
    /// works in, and the flip from pdfium's is done where the page height is
    /// in hand.
    pub quads: Vec<Rect>,
    /// `#rrggbb`, as a theme's colours are, and read the same careful way.
    pub color: String,
    /// The comment on it, `/Contents`, which is where Preview and Acrobat
    /// write theirs. Empty for a plain mark.
    pub note: String,
    /// When it was made: its `/CreationDate`, or `/M` if the file gives no
    /// creation date. Nothing if the file gives neither.
    pub made: Option<PdfDate>,
    /// A highlight, an underline, a strike-out or a squiggly line.
    pub style: Style,
    /// For a drawing, whether it was drawn with the pen or the highlighter.
    pub nib: Option<Nib>,
}

impl Mark {
    /// Where on the page it begins, which is what the sidebar sorts by: the
    /// top of its first line, and its left edge to break a tie between two
    /// marks on the same line.
    pub fn begins(&self) -> (f64, f64) {
        self.quads.iter().fold((f64::MAX, f64::MAX), |best, quad| {
            if (quad.top, quad.left) < best {
                (quad.top, quad.left)
            } else {
                best
            }
        })
    }
}

/// Where markup on this document can go, asked once when it opens rather than
/// found out halfway through the reader's gesture.
///
/// *Encrypted* refuses for a reason of its own — see [`standing`] — and so
/// does *too large*: see [`IN_FILE_LIMIT`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Standing {
    /// Whether a mark can be written into the document at all. When this is
    /// false the mark is kept beside the document instead, and the reader is
    /// told once, in one line.
    pub into_file: bool,
    /// Why not, in a sentence, when it cannot.
    pub refused: String,
    /// Whether the document carries a signature. A highlight or a drawn
    /// signature is appended after the signed bytes without a question. A
    /// page edit asks first, once, because most programs report a signed
    /// document's pages as changed after one.
    pub signed: bool,
    /// Whether the document is over [`IN_FILE_LIMIT`]. No page edit is
    /// written into it; "Save as…" from the organiser still writes its pages
    /// into a new file.
    pub large: bool,
    /// Whether a form can be filled in. As `into_file`, except that a
    /// certification that allows filling in forms but no annotations
    /// allows this and not that.
    pub fills: bool,
}

/// The largest document a mark is written into; past it the mark goes beside
/// the document, like any other that cannot go in.
///
/// A mark is the whole file read, rewritten by `FPDF_SaveAsCopy` and written
/// back: the file in memory three times over — as read, as pdfium holds it,
/// and as saved — and pdfium's one lock held for the length of it. The write
/// is off the thread that draws the window (`Viewer::write_step`), so this
/// limit is not about keeping the window moving; it keeps a highlight from
/// costing a gigabyte.
pub const IN_FILE_LIMIT: u64 = 100 * 1024 * 1024;

/// Ask the disk, rather than finding out from a write that failed.
///
/// **Opening the file for writing and closing it again is the only question
/// whose answer is actually true.** Permission bits, a read-only volume, a
/// file owned by somebody else and a sandbox all come back the same way, and
/// none of them can be worked out by looking at the metadata.
pub fn standing(path: &str, encrypted: bool, sealed: bool, certified: Option<u8>) -> Standing {
    // **Asked before the disk is**, because it is the one refusal that has
    // nothing to do with the file's permissions: an encrypted document may sit
    // in a folder anybody can write to and still be a document this reader
    // will not rewrite. See [`crate::render::PageSource::encrypted`] for why.
    if encrypted {
        return Standing {
            into_file: false,
            refused: "This document is encrypted".to_string(),
            signed: false,
            large: false,
            fills: false,
        };
    }
    // A certification that allows no annotations allows no highlight and no
    // drawn signature, and no certification allows any other change.
    if certified.is_some_and(|allowed| allowed < 3) {
        return Standing {
            into_file: false,
            refused: CERTIFIED_BY.to_string(),
            signed: false,
            large: false,
            fills: certified == Some(2) && standing(path, false, sealed, None).into_file,
        };
    }
    if std::fs::metadata(path).is_ok_and(|file| file.len() > IN_FILE_LIMIT) {
        return Standing {
            into_file: false,
            refused: "This document is very large".to_string(),
            signed: false,
            large: true,
            fills: false,
        };
    }
    // Said as the start of a sentence, which the caller finishes; the
    // system's own words go to the terminal.
    let refused = |why: std::io::Error, what: &str| Standing {
        into_file: false,
        refused: match why.kind() {
            std::io::ErrorKind::PermissionDenied => format!("{what} is read-only"),
            _ => {
                eprintln!("moonowl: {path}: {why}");
                format!("{what} cannot be written to")
            }
        },
        signed: false,
        large: false,
        fills: false,
    };
    if let Err(why) = std::fs::OpenOptions::new().write(true).open(path) {
        return refused(why, "This document");
    }
    match folder_takes_a_file(path) {
        Ok(_) => Standing {
            into_file: true,
            refused: String::new(),
            signed: sealed,
            large: false,
            fills: true,
        },
        Err(why) => refused(why, "The folder this document is in"),
    }
}

/// **The folder has to take a file too**: a write is a new file beside the
/// document renamed over it — see `config::atomic_write_keeping` — so a
/// writable document in a folder that is not passed here and failed at the
/// write. Asked the same way, by doing it. Windows writes in place when the
/// rename is refused, so there the file's answer is the whole answer.
fn folder_takes_a_file(path: &str) -> std::io::Result<()> {
    if cfg!(windows) {
        return Ok(());
    }
    let real = std::fs::canonicalize(path)?;
    let Some(folder) = real.parent() else {
        return Ok(());
    };
    // Per call as well as per process: two windows' documents in one folder
    // are asked at once, and the second `create_new` would find the first's
    // probe.
    static CALLS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let call = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let probe = folder.join(format!(".moonowl-probe-{}-{call}", std::process::id()));
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)?;
    std::fs::remove_file(&probe)
}

/// Put a highlight into the document.
///
/// The quads are in the page's own points from the top left, which is the
/// space [`crate::render::PageText::quads`] answers in and the space the
/// selection is already carrying about.
pub fn add(
    path: &str,
    runs: &[(usize, Vec<Rect>)],
    color: &str,
    author: &str,
) -> Result<(), String> {
    add_noted(path, runs, color, Style::Highlight, author, "")
}

/// [`add`], with a comment on the mark — on each page's mark, where the
/// passage runs over more than one, as a reader writing in the margin
/// would see it beside every part.
pub fn add_noted(
    path: &str,
    runs: &[(usize, Vec<Rect>)],
    color: &str,
    style: Style,
    author: &str,
    note: &str,
) -> Result<(), String> {
    if runs.iter().all(|(_, quads)| quads.is_empty()) {
        return Err("There is nothing there to highlight.".into());
    }
    let [red, green, blue] = written(
        crate::palette::read_colour(color).ok_or("That is not a colour.")?,
        style,
    );
    edit(path, |document| {
        for (page, quads) in runs {
            if quads.is_empty() {
                continue;
            }
            mark_one(
                document,
                *page,
                quads,
                (red, green, blue),
                style,
                author,
                note,
            )?;
        }
        Ok(())
    })
}

/// A mark's colour as it goes into the file. Only a highlight lies under
/// the words, so only a highlight is made light enough to read them through
/// ([`crate::palette::legible`]); a line under or through them, or a box
/// around an area, keeps the colour it was given.
pub fn written(colour: crate::recolor::Rgb, style: Style) -> crate::recolor::Rgb {
    if style == Style::Highlight {
        crate::palette::legible(colour)
    } else {
        colour
    }
}

/// Several highlights, each in its own colour and style and with its own
/// comment, put into the document in one save, so either all of them go in or
/// none does.
pub fn add_each(
    path: &str,
    marks: &[(usize, Vec<Rect>, String, String, Style)],
    author: &str,
) -> Result<(), String> {
    let mut coloured = Vec::with_capacity(marks.len());
    for (page, quads, color, note, style) in marks {
        let [red, green, blue] = written(
            crate::palette::read_colour(color).ok_or("That is not a colour.")?,
            *style,
        );
        coloured.push((*page, quads, (red, green, blue), note, *style));
    }
    edit(path, |document| {
        for (page, quads, colour, note, style) in coloured {
            if !quads.is_empty() {
                mark_one(document, page, quads, colour, style, author, note)?;
            }
        }
        Ok(())
    })
}

/// One page's worth of it, inside the one open the whole gesture costs.
///
/// **A mark belongs to a page**, so a sweep that runs across a page boundary
/// is two annotations rather than one — that is the PDF's own arrangement and
/// not a limitation of this. What is deliberately *not* two is the write: a
/// selection over three pages is one open, three annotations and one save,
/// because the save is the expensive half and a reader who marked one passage
/// did one thing.
fn mark_one(
    document: &mut PdfDocument<'static>,
    page: usize,
    quads: &[Rect],
    (red, green, blue): (u8, u8, u8),
    style: Style,
    author: &str,
    note: &str,
) -> Result<(), String> {
    {
        let mut page = document
            .pages()
            .get(page.saturating_sub(1) as i32)
            .map_err(|e| format!("page {page}: {e}"))?;
        let space = Space::of(&page);
        let mut annotation = create(page.annotations_mut(), style)?;
        // **`set_stroke_color` is the one that writes `/C`.** `set_fill_color`
        // writes `/IC`, the interior colour, which a highlight does not use
        // and which pdfium's own appearance stream ignores — so a mark made
        // with it is written, saved, read back with the colour it was given,
        // and drawn in black. The names come from the two entries meaning
        // outline and fill on a square or a circle; on a markup annotation
        // `/C` is simply the colour of the markup.
        annotation
            .set_stroke_color(PdfColor::new(red, green, blue, 255))
            .map_err(|e| format!("the colour was refused: {e}"))?;
        // Who made it, where somebody is named, and when: what every other
        // reader shows in the margin.
        if !author.is_empty() {
            let _ = annotation.set_creator(author);
        }
        let _ = annotation.set_creation_date(Utc::now());
        let _ = annotation.set_modification_date(Utc::now());
        // Acrobat, and pdfium printing, leave out an annotation that is not
        // marked for printing.
        let _ = annotation.set_is_printed(true);
        if !note.is_empty() {
            annotation
                .set_contents(note)
                .map_err(|e| format!("the comment was refused: {e}"))?;
        }
        // The box around the lot, because an annotation that is not
        // positioned is not drawn — `create_highlight_annotation_over_object`
        // in `pdfium-render` says so in as many words — and then the runs
        // themselves, one per line.
        annotation
            .set_bounds(space.up(&surrounding(quads)))
            .map_err(|e| format!("the highlight could not be placed: {e}"))?;
        // An area is only its box, so it has no runs to add.
        if style != Style::Area {
            for quad in &abutting(style, quads) {
                append(&mut annotation, corners(quad, &space))?;
            }
        } else {
            finish_area(&page);
        }
        appear(&page, page.annotations().len().saturating_sub(1))
    }
}

/// A mark's runs, with each line's run ending where the next line's begins.
///
/// The runs of two lines set close together overlap, because a line's run
/// reaches from the top of its tallest letter to the bottom of its lowest.
/// pdfium draws a highlight one run at a time, multiplied into the page, so
/// where two runs overlap the colour is laid down twice and shows as a darker
/// band between the lines. Here the two runs meet halfway through the
/// overlap instead. Runs on the same line are left as they are. The
/// stand-in painted while a new mark is written uses the same runs, or the
/// part of a line's run that reaches into a line only partly marked would
/// show there until the write lands.
///
/// Only a highlight's runs are changed. A line under or through the words is
/// drawn from its run's edge or middle, and a shorter run would move it.
pub fn abutting(style: Style, quads: &[Rect]) -> Vec<Rect> {
    let mut runs = quads.to_vec();
    if style != Style::Highlight {
        return runs;
    }
    // Where `b`, on the next line down, meets `a`: halfway through their
    // overlap. Both are read as they were given, so a line that meets two
    // runs below it, or above it, meets each at the same height.
    let meet = |a: &Rect, b: &Rect| {
        let shared = (a.top + a.height) - b.top;
        let below = b.top > a.top && b.top + b.height > a.top + a.height;
        let side_by_side = a.left < b.left + b.width && b.left < a.left + a.width;
        // Sharing half the shorter run or more, the two are one line.
        (below && side_by_side && shared > 0.0 && shared < a.height.min(b.height) / 2.0)
            .then_some(b.top + shared / 2.0)
    };
    // Each run ends where it meets the highest run below it.
    for (upper, a) in quads.iter().enumerate() {
        for b in quads {
            if let Some(middle) = meet(a, b) {
                runs[upper].height = runs[upper].height.min(middle - runs[upper].top);
            }
        }
    }
    // Runs above the same run end at the same height, the highest of
    // them, so that the run below meets every one of them: a run that
    // ended lower, as one of larger type does, would be laid over it.
    for b in quads {
        let above: Vec<usize> = (quads.iter().enumerate())
            .filter(|(_, a)| meet(a, b).is_some())
            .map(|(upper, _)| upper)
            .collect();
        let end = (above.iter())
            .map(|&upper| runs[upper].top + runs[upper].height)
            .reduce(f64::min);
        if let Some(end) = end {
            for &upper in &above {
                runs[upper].height = runs[upper].height.min(end - runs[upper].top);
            }
        }
    }
    // Each run then begins where the runs above it now end, so that no
    // stripe of the page is left between two lines.
    for (lower, b) in quads.iter().enumerate() {
        let ends = (quads.iter().enumerate())
            .filter(|(_, a)| meet(a, b).is_some())
            .map(|(upper, _)| runs[upper].top + runs[upper].height);
        if let Some(top) = ends.reduce(f64::min) {
            let bottom = runs[lower].top + runs[lower].height;
            runs[lower].top = top;
            runs[lower].height = bottom - top;
        }
    }
    runs
}

/// The run `run` had before [`abutting`] made it meet the lines next to
/// it: as tall as the words in it, which `text` gives, and as wide as it
/// is. A run that was not cut short, or has no words in it, is `None`.
fn whole_run(text: &crate::render::PageText, run: &Rect) -> Option<Rect> {
    let inside = (0..text.chars.len()).filter(|&at| {
        let glyph = text.glyph(at);
        let (x, y) = (
            glyph.left + glyph.width / 2.0,
            glyph.top + glyph.height / 2.0,
        );
        glyph.width > 0.0
            && (run.left..=run.left + run.width).contains(&x)
            && (run.top..=run.top + run.height).contains(&y)
    });
    let (from, to) = inside.fold(None, |span: Option<(usize, usize)>, at| {
        Some(span.map_or((at, at + 1), |(from, _)| (from, at + 1)))
    })?;
    let words = text.quads(from, to);
    let top = words.iter().map(|w| w.top).fold(f64::MAX, f64::min);
    let bottom = (words.iter())
        .map(|w| w.top + w.height)
        .fold(f64::MIN, f64::max);
    // Only ever taller, and only where the run lies within the words' height.
    let slack = 0.01;
    let cut = run.top >= top - slack && run.top + run.height <= bottom + slack;
    (cut && bottom - top > run.height + slack).then_some(Rect {
        top,
        height: bottom - top,
        ..*run
    })
}

/// The side of a pinned note's icon, in points, about the size Acrobat and
/// Preview draw one.
pub const NOTE_SIDE: f64 = 20.0;

/// A note pinned to a point on page `page` (one-based): a sticky note
/// (`/Text`) saying `text`, whose icon has its top left at `at`, in the
/// page's own points from the top left. For a figure or a scan, which has
/// no words to highlight.
pub fn add_pinned(
    path: &str,
    page: usize,
    at: (f64, f64),
    text: &str,
    author: &str,
) -> Result<(), String> {
    edit(path, |document| {
        let mut page = document
            .pages()
            .get(page.saturating_sub(1) as i32)
            .map_err(|e| format!("page {page}: {e}"))?;
        let space = Space::of(&page);
        let mut note = (page.annotations_mut().create_text_annotation(text))
            .map_err(|e| format!("the note could not be made: {e}"))?;
        if !author.is_empty() {
            let _ = note.set_creator(author);
        }
        let _ = note.set_creation_date(Utc::now());
        let _ = note.set_modification_date(Utc::now());
        let _ = note.set_is_printed(true);
        // An icon stays upright on a turned page, and the same size at any
        // zoom, as the specification asks of a sticky note. Its top left
        // corner is then where the reader asked for it.
        let _ = note.set_is_rotatable(false);
        let _ = note.set_is_zoomable(false);
        // The icon's colour. pdfium draws a note with none as an outline
        // with nothing in it.
        let _ = note.set_stroke_color(PdfColor::new(255, 214, 10, 255));
        let icon = Rect {
            left: at.0,
            top: at.1,
            width: NOTE_SIDE,
            height: NOTE_SIDE,
        };
        note.set_bounds(space.upright_up(&icon))
            .map_err(|e| format!("the note could not be placed: {e}"))?;
        appear(&page, page.annotations().len().saturating_sub(1))
    })
}

/// The words of sticky note `note` on page `page` made `text`, or the note
/// taken out, with its popup, when `text` is empty.
///
/// The note is found by its rectangle and its words, nearest its place
/// among the page's annotations, since the place moves when an annotation
/// before it comes or goes, and a card can be open over a note while that
/// happens. The words must match: a reply usually has the rectangle of the
/// note it answers, and a note taken out by another program must not have
/// its reply written over.
///
/// Answers how many replies were taken out with a note taken out.
pub fn set_pinned(
    path: &str,
    page: usize,
    note: &crate::render::Note,
    text: &str,
    author: &str,
) -> Result<usize, String> {
    let mut replies = 0;
    edit(path, |document| {
        let mut page = document
            .pages()
            .get(page.saturating_sub(1) as i32)
            .map_err(|e| format!("page {page}: {e}"))?;
        let gone = || "That note is no longer there.".to_string();
        let space = Space::of(&page);
        let annotations = page.annotations();
        let same = |at: usize| {
            matches!(annotations.get(at), Ok(ref found @ PdfPageAnnotation::Text(_))
            if {
                let rect = note_place(&space, found);
                [
                    rect.left - note.rect.left,
                    rect.top - note.rect.top,
                    rect.width - note.rect.width,
                    rect.height - note.rect.height,
                ]
                .iter()
                .all(|d| d.abs() < 0.5)
            })
        };
        // `Note::text` is the note's `/Contents`, trimmed, as read.
        let words = |at: usize| {
            (annotations.get(at).ok())
                .and_then(|found| found.contents())
                .unwrap_or_default()
                .trim()
                == note.text
        };
        let index = (0..annotations.len())
            .filter(|&at| same(at) && words(at))
            .min_by_key(|&at| at.abs_diff(note.index))
            .ok_or_else(gone)?;
        if text.is_empty() {
            replies = take_out(&mut page, index, "the note")?;
            return Ok(());
        }
        let annotations = page.annotations_mut();
        let mut note = annotations.get(index).map_err(|_| gone())?;
        note.set_contents(text)
            .map_err(|e| format!("the note was refused: {e}"))?;
        set_rich_text(&page, index, text);
        if !author.is_empty() && note.creator().is_none_or(|by| by.trim().is_empty()) {
            let _ = note.set_creator(author);
        }
        let _ = note.set_modification_date(Utc::now());
        Ok(())
    })?;
    Ok(replies)
}

/// Where a note is on the page as drawn, for listing it and for finding it
/// again. A note with no size is at its corner, as large as a note's icon,
/// since a copy without notes takes it out too.
pub(crate) fn note_place(space: &Space, note: &PdfPageAnnotation) -> Rect {
    match space.drawn(note) {
        Some(rect) if rect.width > 0.0 && rect.height > 0.0 => rect,
        found => {
            let (left, top) = found.map_or((0.0, 0.0), |rect| (rect.left, rect.top));
            Rect {
                left,
                top,
                width: NOTE_SIDE,
                height: NOTE_SIDE,
            }
        }
    }
}

/// The style of mark `annotation` is, if it is one of the marks this reader
/// makes and takes out again.
///
/// A square is a mark only if Moonowl drew it, which its `/NM` says. Other
/// programs use squares for review comments, and those are not listed,
/// recoloured or removed with the reader's highlights.
pub(crate) fn style_of(annotation: &PdfPageAnnotation) -> Option<Style> {
    match annotation {
        PdfPageAnnotation::Highlight(_) => Some(Style::Highlight),
        PdfPageAnnotation::Underline(_) => Some(Style::Underline),
        PdfPageAnnotation::Strikeout(_) => Some(Style::Strikeout),
        PdfPageAnnotation::Squiggly(_) => Some(Style::Squiggly),
        PdfPageAnnotation::Square(_)
            if (annotation.name()).is_some_and(|name| name.starts_with(AREA_NAME)) =>
        {
            Some(Style::Area)
        }
        // A drawing, but not a signature, which is ink too.
        PdfPageAnnotation::Ink(_) if Nib::of(annotation).is_some() => Some(Style::Ink),
        _ => None,
    }
}

/// Whether `annotation` is a note: a sticky note, a text box, or words
/// another program left on a shape (a square, a circle, a line, a polygon
/// or a caret), such as a reviewer's comment. A mark's comment belongs to
/// the mark. Nothing else is a note, whatever words it carries: a link, a
/// file attached, a stamp or a form field says what it is.
/// The listing and the clean copy both go by this, so that what is listed
/// as a note is what a copy without notes leaves out.
pub(crate) fn is_note(annotation: &PdfPageAnnotation) -> bool {
    use pdfium_render::prelude::PdfPageAnnotationType as Kind;
    match annotation.annotation_type() {
        Kind::Text | Kind::FreeText => true,
        Kind::Square | Kind::Circle | Kind::Line | Kind::Polygon | Kind::Polyline | Kind::Caret => {
            style_of(annotation).is_none()
                && !annotation.contents().unwrap_or_default().trim().is_empty()
        }
        _ => false,
    }
}

/// A new, empty mark of this style on the page.
fn create<'a>(
    annotations: &mut PdfPageAnnotations<'a>,
    style: Style,
) -> Result<PdfPageAnnotation<'a>, String> {
    match style {
        Style::Highlight => annotations
            .create_highlight_annotation()
            .map(PdfPageAnnotation::Highlight),
        Style::Underline => annotations
            .create_underline_annotation()
            .map(PdfPageAnnotation::Underline),
        Style::Strikeout => annotations
            .create_strikeout_annotation()
            .map(PdfPageAnnotation::Strikeout),
        Style::Squiggly => annotations
            .create_squiggly_annotation()
            .map(PdfPageAnnotation::Squiggly),
        Style::Area => annotations
            .create_square_annotation()
            .map(PdfPageAnnotation::Square),
        Style::Ink => annotations
            .create_ink_annotation()
            .map(PdfPageAnnotation::Ink),
    }
    .map_err(|e| {
        let mark = match style {
            Style::Highlight => "highlight",
            Style::Underline => "underline",
            Style::Strikeout => "strike-out",
            Style::Squiggly => "squiggly underline",
            Style::Area => "box",
            Style::Ink => "drawing",
        };
        format!("the {mark} could not be made: {e}")
    })
}

/// One more run of a mark, at the end of its `/QuadPoints`. pdfium-render
/// gives each of the four styles its own call for it.
fn append(annotation: &mut PdfPageAnnotation, quad: PdfQuadPoints) -> Result<(), String> {
    match annotation {
        PdfPageAnnotation::Highlight(mark) => mark
            .attachment_points_mut()
            .create_attachment_point_at_end(quad),
        PdfPageAnnotation::Underline(mark) => mark
            .attachment_points_mut()
            .create_attachment_point_at_end(quad),
        PdfPageAnnotation::Strikeout(mark) => mark
            .attachment_points_mut()
            .create_attachment_point_at_end(quad),
        PdfPageAnnotation::Squiggly(mark) => mark
            .attachment_points_mut()
            .create_attachment_point_at_end(quad),
        _ => return Err("a box has no runs".into()),
    }
    .map_err(|e| format!("a run of the mark was refused: {e}"))
}

/// The width of the box around an area, in points.
const AREA_BORDER: f32 = 2.0;

/// How the `/NM` of an area's box begins. See [`style_of`].
const AREA_NAME: &str = "moonowl-area";

/// Give the last annotation on the page, an area's box, a border
/// [`AREA_BORDER`] wide, since pdfium draws one a point wide otherwise, and
/// a name that says Moonowl drew it. This is done through pdfium's own
/// calls, because `pdfium-render` sets neither.
fn finish_area(page: &PdfPage) {
    let bindings = page.bindings();
    let handle = bindings.get_handle_from_page(page);
    unsafe {
        let count = bindings.FPDFPage_GetAnnotCount(handle);
        let annotation = bindings.FPDFPage_GetAnnot(handle, count - 1);
        if annotation.is_null() {
            return;
        }
        bindings.FPDFAnnot_SetBorder(annotation, 0.0, 0.0, AREA_BORDER);
        // `/NM` is meant to be unique on the page.
        let name = format!("{AREA_NAME}-{}", Utc::now().timestamp_micros());
        bindings.FPDFAnnot_SetStringValue_str(annotation, "NM", &name);
        bindings.FPDFPage_CloseAnnot(annotation);
    }
}

/* ------------------------------------------------------------ drawings */

/// How the `/NM` of a drawing begins. The nib follows it, as in
/// `moonowl-ink-pen-…`. See [`Nib::of`].
const INK_NAME: &str = "moonowl-ink";

/// What a drawing is made with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Nib {
    /// A fine line, for writing and circling.
    #[default]
    Pen,
    /// A wide stroke laid under the type, as a highlighter pen marks paper.
    Highlighter,
}

/// The dark inks the pen is offered before the palette's colours, which are
/// made for words to be read through and are too pale to write with. The blue
/// is that of a signature. The pen starts in the first of them.
pub const PEN_INKS: [&str; 3] = [crate::sign::INK, "#1f1f1f", "#c0282d"];

impl Nib {
    /// How wide the stroke is, in points. The pen is as wide as an area's
    /// border, and the highlighter as tall as a line of ordinary type.
    pub fn width(self) -> f64 {
        match self {
            Nib::Pen => AREA_BORDER as f64,
            Nib::Highlighter => 12.0,
        }
    }

    /// The kind of mark whose colours this nib is offered. The
    /// highlighter's stroke lies under the type, as a highlight does, so its
    /// colours are made light enough to read the type through. The pen's
    /// stroke is a line, which keeps its colour.
    pub fn offered_as(self) -> Style {
        match self {
            Nib::Pen => Style::Underline,
            Nib::Highlighter => Style::Highlight,
        }
    }

    /// The word for it in a drawing's `/NM`.
    fn word(self) -> &'static str {
        match self {
            Nib::Pen => "pen",
            Nib::Highlighter => "highlighter",
        }
    }

    /// The nib a drawing was made with, read off its `/NM`, or nothing for
    /// ink that Moonowl did not draw, such as a signature.
    pub(crate) fn of(annotation: &PdfPageAnnotation) -> Option<Nib> {
        let name = annotation.name()?;
        let rest = name.strip_prefix(INK_NAME)?.strip_prefix('-')?;
        [Nib::Pen, Nib::Highlighter]
            .into_iter()
            .find(|nib| rest.starts_with(nib.word()))
    }
}

/// One drawing: its page (one-based), its strokes, each a list of points in
/// the page's own points from the top left, its colour and its nib.
pub type Drawn = (usize, Vec<Vec<[f64; 2]>>, String, Nib);

/// Put drawings into the document, each as one `/Ink` annotation, all of
/// them in one save.
pub fn add_drawing(path: &str, drawings: &[Drawn], author: &str) -> Result<(), String> {
    if drawings.iter().all(|(_, strokes, ..)| strokes.is_empty()) {
        return Err("There is nothing drawn to put on the page.".into());
    }
    let mut coloured = Vec::with_capacity(drawings.len());
    for (page, strokes, color, nib) in drawings {
        let rgb = crate::palette::read_colour(color).ok_or("That is not a colour.")?;
        coloured.push((*page, strokes, rgb, *nib));
    }
    edit(path, |document| {
        for &(page, strokes, [red, green, blue], nib) in &coloured {
            if strokes.is_empty() {
                continue;
            }
            let mut page_ref = document
                .pages()
                .get(page.saturating_sub(1) as i32)
                .map_err(|e| format!("page {page}: {e}"))?;
            let space = Space::of(&page_ref);
            let up: Vec<Vec<FS_POINTF>> = (strokes.iter())
                .map(|stroke| {
                    (stroke.iter())
                        .map(|&[x, y]| {
                            let (x, y) = space.point_up(x, y);
                            FS_POINTF {
                                x: x as f32,
                                y: y as f32,
                            }
                        })
                        .collect()
                })
                .collect();
            let mut annotation = create(page_ref.annotations_mut(), Style::Ink)?;
            annotation
                .set_stroke_color(PdfColor::new(red, green, blue, 255))
                .map_err(|e| format!("the colour was refused: {e}"))?;
            if !author.is_empty() {
                let _ = annotation.set_creator(author);
            }
            let _ = annotation.set_creation_date(Utc::now());
            let _ = annotation.set_modification_date(Utc::now());
            let _ = annotation.set_is_printed(true);
            annotation
                .set_bounds(ink_bounds(&up, nib))
                .map_err(|e| format!("the drawing could not be placed: {e}"))?;
            drop(annotation);
            let name = format!(
                "{INK_NAME}-{}-{}",
                nib.word(),
                Utc::now().timestamp_micros()
            );
            set_string_values(&page_ref, &[("NM", name)]);
            ink_last(&page_ref, &up, (red, green, blue), nib)?;
        }
        Ok(())
    })
}

/// The box around strokes in the page's own space, with half a stroke's
/// width on every side, since a stroke is drawn centred on its points.
fn ink_bounds(strokes: &[Vec<FS_POINTF>], nib: Nib) -> PdfRect {
    let pad = nib.width() as f32 / 2.0 + 1.0;
    let points = || strokes.iter().flatten();
    let least = |f: fn(&FS_POINTF) -> f32| points().map(f).fold(f32::MAX, f32::min);
    let most = |f: fn(&FS_POINTF) -> f32| points().map(f).fold(f32::MIN, f32::max);
    PdfRect::new_from_values(
        least(|p| p.y) - pad,
        least(|p| p.x) - pad,
        most(|p| p.y) + pad,
        most(|p| p.x) + pad,
    )
}

/// Draw `strokes`, in the page's own space, into the last annotation on the
/// page, which is a drawing, and list them in its `/InkList`.
///
/// **The appearance is drawn here, not left to pdfium.** pdfium draws an
/// ink annotation with mitred corners, and a wide stroke that doubles back
/// on itself, as a hand does, then grows spikes many times its width. So
/// each stroke is a path with round ends and corners, and the highlighter's
/// is multiplied into the page, as a highlight is, so that the type under it
/// stays as dark as it was.
fn ink_last(
    page: &PdfPage,
    strokes: &[Vec<FS_POINTF>],
    (red, green, blue): (u8, u8, u8),
    nib: Nib,
) -> Result<(), String> {
    // FPDF_LINEJOIN_ROUND, FPDF_LINECAP_ROUND and FPDF_FILLMODE_NONE.
    const ROUND: i32 = 1;
    const NO_FILL: i32 = 0;
    let width = nib.width() as f32;
    let bindings = page.bindings();
    let handle = bindings.get_handle_from_page(page);
    unsafe {
        let count = bindings.FPDFPage_GetAnnotCount(handle);
        let annotation = bindings.FPDFPage_GetAnnot(handle, count - 1);
        if annotation.is_null() {
            return Err("the drawing could not be made".into());
        }
        // For readers that draw the strokes from the list themselves. Set
        // first, because pdfium takes out the appearance when the border
        // changes, and the appearance is the strokes appended below.
        bindings.FPDFAnnot_SetBorder(annotation, 0.0, 0.0, width);
        let mut drawn = true;
        for stroke in strokes {
            let Some(&first) = stroke.first() else {
                continue;
            };
            // A path of one point draws nothing, so a dot is given a second
            // point a hair away, which the round ends make into a dot. The
            // list has it too, for readers that draw from the list.
            let dot = [
                first,
                FS_POINTF {
                    x: first.x + 0.01,
                    ..first
                },
            ];
            let stroke = match stroke.len() {
                1 => &dot[..],
                _ => &stroke[..],
            };
            let path = bindings.FPDFPageObj_CreateNewPath(first.x, first.y);
            for point in &stroke[1..] {
                bindings.FPDFPath_LineTo(path, point.x, point.y);
            }
            bindings.FPDFPageObj_SetStrokeColor(path, red.into(), green.into(), blue.into(), 255);
            bindings.FPDFPageObj_SetStrokeWidth(path, width);
            bindings.FPDFPath_SetDrawMode(path, NO_FILL, 1);
            bindings.FPDFPageObj_SetLineJoin(path, ROUND);
            bindings.FPDFPageObj_SetLineCap(path, ROUND);
            if nib == Nib::Highlighter {
                bindings.FPDFPageObj_SetBlendMode(path, "Multiply");
            }
            if !bindings.is_true(bindings.FPDFAnnot_AppendObject(annotation, path)) {
                bindings.FPDFPageObj_Destroy(path);
                drawn = false;
                break;
            }
            drawn &=
                bindings.FPDFAnnot_AddInkStroke(annotation, stroke.as_ptr(), stroke.len() as _)
                    >= 0;
        }
        bindings.FPDFPage_CloseAnnot(annotation);
        if !drawn {
            return Err("a stroke of the drawing was refused".into());
        }
    }
    Ok(())
}

/// The strokes of the drawing at `index`, in the page's own space, from its
/// `/InkList`.
fn ink_list(page: &PdfPage, index: usize) -> Vec<Vec<FS_POINTF>> {
    let bindings = page.bindings();
    let handle = bindings.get_handle_from_page(page);
    unsafe {
        let annotation = bindings.FPDFPage_GetAnnot(handle, index as i32);
        if annotation.is_null() {
            return Vec::new();
        }
        let strokes = (0..bindings.FPDFAnnot_GetInkListCount(annotation))
            .map(|at| {
                let length =
                    bindings.FPDFAnnot_GetInkListPath(annotation, at, std::ptr::null_mut(), 0);
                let mut points = vec![FS_POINTF { x: 0.0, y: 0.0 }; length as usize];
                bindings.FPDFAnnot_GetInkListPath(annotation, at, points.as_mut_ptr(), length);
                points
            })
            .collect();
        bindings.FPDFPage_CloseAnnot(annotation);
        strokes
    }
}

/// Where the drawing at `index` is, as small boxes along its strokes, in
/// the page's own points from the top left. A click finds a drawing only
/// near its strokes, so a circle drawn round a paragraph leaves the words
/// inside it to be selected.
pub(crate) fn ink_runs(page: &PdfPage, index: usize, nib: Nib, space: &Space) -> Vec<Rect> {
    // A few points at a time, and never thinner than a finger's aim.
    const POINTS: usize = 6;
    let pad = (nib.width() / 2.0).max(4.0);
    ink_list(page, index)
        .iter()
        .flat_map(|stroke| {
            // Each run shares its last point with the next, so a long
            // segment between them is covered.
            let step = POINTS - 1;
            (0..stroke.len().max(1))
                .step_by(step)
                .filter_map(move |from| {
                    let run = &stroke[from..(from + POINTS).min(stroke.len())];
                    let down: Vec<(f64, f64)> = (run.iter())
                        .map(|p| space.point_down(p.x as f64, p.y as f64))
                        .collect();
                    let least =
                        |f: fn(&(f64, f64)) -> f64| down.iter().map(f).fold(f64::MAX, f64::min);
                    let most =
                        |f: fn(&(f64, f64)) -> f64| down.iter().map(f).fold(f64::MIN, f64::max);
                    (!down.is_empty()).then(|| Rect {
                        left: least(|p| p.0) - pad,
                        top: least(|p| p.1) - pad,
                        width: most(|p| p.0) - least(|p| p.0) + pad * 2.0,
                        height: most(|p| p.1) - least(|p| p.1) + pad * 2.0,
                    })
                })
        })
        .collect()
}

/// Where a mark of this style puts its colour on the page, for the moment
/// before pdfium draws it: the runs themselves for a highlight, a line
/// under or through each run where pdfium draws its own line one point
/// wide, and the four sides of an area's box.
pub fn painted(style: Style, quads: &[Rect]) -> Vec<Rect> {
    let line = |quad: &Rect, top: f64| Rect {
        top,
        height: 1.5,
        ..*quad
    };
    let width = AREA_BORDER as f64;
    quads
        .iter()
        .flat_map(|quad| match style {
            Style::Highlight => vec![*quad],
            Style::Strikeout => vec![line(quad, quad.top + quad.height / 2.0 - 0.75)],
            Style::Underline | Style::Squiggly => vec![line(quad, quad.top + quad.height - 2.0)],
            Style::Area => vec![
                Rect {
                    height: width,
                    ..*quad
                },
                Rect {
                    top: quad.top + quad.height - width,
                    height: width,
                    ..*quad
                },
                Rect { width, ..*quad },
                Rect {
                    left: quad.left + quad.width - width,
                    width,
                    ..*quad
                },
            ],
            // A drawing's boxes hold paper and type as well as its strokes,
            // so there is nothing to paint over them. While a drawing is
            // being written, the app shows the strokes themselves.
            Style::Ink => Vec::new(),
        })
        .collect()
}

/// A PDF date, `D:20260928210958+02'00'`, as the reader's own clock says it:
/// `28 Sep 2026, 21:09`. A date with no time is only a date, and one with no
/// zone is shown as written. Anything else is handed back unchanged — see
/// [`crate::sign::in_words`] for why.
pub fn when(raw: &str) -> String {
    match shown(raw) {
        Some((at, true)) => at.format("%-d %b %Y, %H:%M").to_string(),
        Some((at, false)) => at.format("%-d %b %Y").to_string(),
        None => raw.trim().to_string(),
    }
}

/// **Every PDF date the reader is shown is read here**, so that the marks,
/// the Information window and the Sign window agree. A date that says its
/// zone is shown as the reader's own clock says it, and one with no zone as
/// written, and so is a day with no time, which is not a moment. With it,
/// whether the date has a time. `None` where `raw` does not give at least a
/// day, since a date shown from a year alone would show a day nobody wrote
/// down.
pub(crate) fn shown(raw: &str) -> Option<(NaiveDateTime, bool)> {
    let date = shown_date(raw)?;
    Some((date.local(), date.timed))
}

fn digits_of(raw: &str) -> String {
    let raw = raw.trim();
    raw.strip_prefix("D:")
        .unwrap_or(raw)
        .chars()
        .take_while(char::is_ascii_digit)
        .collect()
}

/// `YYYY[MM[DD[HH[mm[SS]]]]]`, the fields the specification lets a writer
/// leave off defaulting as it says.
fn naive(digits: &str) -> Option<NaiveDateTime> {
    let field = |from: usize, or: u32| {
        digits
            .get(from..from + 2)
            .map_or(Some(or), |d| d.parse().ok())
    };
    NaiveDate::from_ymd_opt(digits.get(0..4)?.parse().ok()?, field(4, 1)?, field(6, 1)?)?
        .and_hms_opt(field(8, 0)?, field(10, 0)?, field(12, 0)?)
}

/// A PDF date that says its zone, as an instant.
pub(crate) fn read_date(raw: &str) -> Option<DateTime<FixedOffset>> {
    let digits = digits_of(raw);
    let at = naive(&digits)?;
    let raw = raw.trim();
    let zone = &raw[raw.find(&digits)? + digits.len()..];
    let offset = match zone.chars().next()? {
        'Z' => FixedOffset::east_opt(0)?,
        sign @ ('+' | '-') => {
            let parts: String = zone[1..].chars().filter(char::is_ascii_digit).collect();
            let hours: i32 = parts.get(0..2)?.parse().ok()?;
            let minutes: i32 = parts.get(2..4).and_then(|m| m.parse().ok()).unwrap_or(0);
            let seconds = (hours * 60 + minutes) * 60;
            FixedOffset::east_opt(if sign == '-' { -seconds } else { seconds })?
        }
        _ => return None,
    };
    offset.from_local_datetime(&at).single()
}

/// A date a PDF gives, for a program to read.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PdfDate {
    /// The moment. A date written with no zone is placed in the reader's own
    /// time, so that it shows the day and hour it says.
    pub at: DateTime<FixedOffset>,
    /// Whether the document wrote the date's zone.
    pub zoned: bool,
    /// Whether the document wrote a time of day, and not only a day.
    pub timed: bool,
}

impl PdfDate {
    /// The date as the reader's own clock shows it, or as written where
    /// the document gave no zone.
    pub fn local(&self) -> NaiveDateTime {
        match self.zoned {
            true => self.at.with_timezone(&Local).naive_local(),
            false => self.at.naive_local(),
        }
    }

    /// The date in RFC 3339, to the second. A date written with no zone is
    /// given without an offset (`2024-01-01T12:00:00`), as the document
    /// wrote it, since its zone is not known, and a day with no time as the
    /// day alone (`2024-01-31`). Neither is strict RFC 3339, which has no
    /// way to say what the document did not.
    pub fn rfc3339(&self) -> String {
        let format = match self.timed {
            true => "%Y-%m-%dT%H:%M:%S",
            false => "%Y-%m-%d",
        };
        match self.zoned {
            true => (self.at).to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            false => self.at.naive_local().format(format).to_string(),
        }
    }
}

/// A PDF date as the reader reads it. One with no zone is taken to be in
/// the reader's own time, so it shows the day and hour it says, and so is
/// a day with no time, whatever its zone. In an hour the reader's clock
/// skips, it is put on UTC, which keeps its digits. Less than a whole day,
/// such as a year alone, is not read as a date.
pub(crate) fn shown_date(raw: &str) -> Option<PdfDate> {
    let digits = digits_of(raw);
    if digits.len() < 8 {
        return None;
    }
    // An hour is enough for a zone to say something.
    let timed = digits.len() >= 10;
    if let Some(at) = read_date(raw).filter(|_| timed) {
        return Some(PdfDate {
            at,
            zoned: true,
            timed,
        });
    }
    let at = naive(&digits)?;
    let at = (Local.from_local_datetime(&at).earliest())
        .map_or_else(|| at.and_utc().fixed_offset(), |at| at.fixed_offset());
    Some(PdfDate {
        at,
        zoned: false,
        timed,
    })
}

/// Take one highlight out of the document, by where it sits.
///
/// **The whole of what the app needed a backup file, a detached document, a
/// replay and a refusal path for.** See this module's own note.
///
/// Answers how many replies to it were taken out with it.
pub fn remove(path: &str, page: usize, index: usize) -> Result<usize, String> {
    let mut replies = 0;
    edit(path, |document| {
        let mut page = document
            .pages()
            .get(page.saturating_sub(1) as i32)
            .map_err(|e| format!("page {page}: {e}"))?;
        // An index is a place in a list, and a list can have moved under
        // whoever is holding one. Only what this reader writes comes out by
        // it: never somebody's link or comment that slid into the place.
        let ours = page.annotations().get(index).is_ok_and(|annotation| {
            style_of(&annotation).is_some()
                || matches!(
                    annotation,
                    PdfPageAnnotation::Ink(_) | PdfPageAnnotation::Stamp(_)
                )
        });
        if !ours {
            return Err("That highlight is no longer there.".to_string());
        }
        replies = take_out(&mut page, index, "the highlight")?;
        Ok(())
    })?;
    Ok(replies)
}

/// Annotation `index` taken out of `page`, with its popup and the replies
/// to it. `what` names it in the error, as "the note". Answers how many
/// replies were taken out.
fn take_out(page: &mut PdfPage, index: usize, what: &str) -> Result<usize, String> {
    let doomed = with_replies(page, [(index, true)].into());
    let replies = doomed
        .iter()
        .filter(|(at, counted)| *counted && *at != index)
        .count();
    delete_from_end(
        page.annotations_mut(),
        doomed.iter().map(|&(at, _)| at),
        what,
    )?;
    Ok(replies)
}

/// Takes the annotations at `doomed`, in order, off the page. They go from
/// the end, so that taking one out moves none still to come.
fn delete_from_end(
    annotations: &mut PdfPageAnnotations,
    doomed: impl DoubleEndedIterator<Item = usize>,
    what: &str,
) -> Result<(), String> {
    for at in doomed.rev() {
        if let Ok(annotation) = annotations.get(at) {
            annotations
                .delete_annotation(annotation)
                .map_err(|e| format!("{what} could not be taken out: {e}"))?;
        }
    }
    Ok(())
}

/// Whether a mark's subject is only the name of its kind, as other readers
/// write one.
fn names_a_kind(subject: &str) -> bool {
    let subject: String = (subject.chars())
        .filter(char::is_ascii_alphabetic)
        .collect::<String>()
        .to_ascii_lowercase();
    matches!(
        subject.as_str(),
        "highlight" | "underline" | "strikeout" | "strikethrough" | "crossout" | "squiggly"
    )
}

/// The text value `key` of annotation `index` on `page`, if it has one.
fn string_value(page: &PdfPage, index: usize, key: &str) -> Option<String> {
    let bindings = page.bindings();
    let handle = bindings.get_handle_from_page(page);
    // SAFETY: pdfium answers the length in bytes, terminator included, and
    // writes no more than the buffer it is given. The annotation is closed
    // before this returns.
    unsafe {
        let annotation = bindings.FPDFPage_GetAnnot(handle, index as i32);
        if annotation.is_null() {
            return None;
        }
        let length = bindings.FPDFAnnot_GetStringValue(annotation, key, std::ptr::null_mut(), 0);
        let mut value = vec![0u16; length as usize / 2];
        if !value.is_empty() {
            bindings.FPDFAnnot_GetStringValue(annotation, key, value.as_mut_ptr(), length);
        }
        bindings.FPDFPage_CloseAnnot(annotation);
        let value = String::from_utf16_lossy(&value);
        let value = value.trim_end_matches('\0');
        (!value.is_empty()).then(|| value.to_string())
    }
}

/// The rich text (`/RC`) of annotation `index` on `page` made to say `text`,
/// where it has one. Acrobat writes it beside `/Contents` and shows it in
/// its place, so words changed only in `/Contents` would not change there.
fn set_rich_text(page: &PdfPage, index: usize, text: &str) {
    let bindings = page.bindings();
    let handle = bindings.get_handle_from_page(page);
    // Without the characters XML does not allow, such as a form feed
    // pasted from a PDF, which would leave the whole of it unreadable.
    let allowed = |c: &char| !matches!(c, '\0'..='\x08' | '\x0b' | '\x0c' | '\x0e'..='\x1f' | '\u{fffe}' | '\u{ffff}');
    let text: String = text.chars().filter(allowed).collect();
    let lines: String = (text.lines())
        .map(|line| {
            let line = (line.replace('&', "&amp;"))
                .replace('<', "&lt;")
                .replace('>', "&gt;");
            format!("<p>{line}</p>")
        })
        .collect();
    let rich = format!(
        "<?xml version=\"1.0\"?><body xmlns=\"http://www.w3.org/1999/xhtml\">{lines}</body>"
    );
    // SAFETY: the annotation is closed again before this returns.
    unsafe {
        let annotation = bindings.FPDFPage_GetAnnot(handle, index as i32);
        if annotation.is_null() {
            return;
        }
        if bindings.is_true(bindings.FPDFAnnot_HasKey(annotation, "RC")) {
            bindings.FPDFAnnot_SetStringValue_str(annotation, "RC", &rich);
        }
        bindings.FPDFPage_CloseAnnot(annotation);
    }
}

/// Each `(key, value)` written as a text value of the last annotation on
/// `page`, which is the one just made.
fn set_string_values(page: &PdfPage, values: &[(&str, String)]) {
    if values.is_empty() {
        return;
    }
    let bindings = page.bindings();
    let handle = bindings.get_handle_from_page(page);
    // SAFETY: the annotation is closed again before this returns.
    unsafe {
        let count = bindings.FPDFPage_GetAnnotCount(handle);
        let annotation = bindings.FPDFPage_GetAnnot(handle, count - 1);
        if annotation.is_null() {
            return;
        }
        for (key, value) in values {
            bindings.FPDFAnnot_SetStringValue_str(annotation, key, value);
        }
        bindings.FPDFPage_CloseAnnot(annotation);
    }
}

/// Where the `/Popup` of annotation `index` on `page` sits in the page's
/// list, if it has one there. Preview and Acrobat give a commented highlight
/// one, and it has to come out with its highlight, or it stays on the page
/// pointing at nothing.
///
/// This asks pdfium directly, because `pdfium-render` does not read an
/// annotation's links. A `/Popup` that names an annotation of another kind,
/// as some programs write, is not followed, and neither is a popup that
/// belongs to another annotation (its `/Parent`), so that nothing but this
/// annotation's own popup is taken out with it.
fn popup_of(page: &PdfPage, index: usize) -> Option<usize> {
    linked(page, index, "Popup")
        .filter(|&at| matches!(page.annotations().get(at), Ok(PdfPageAnnotation::Popup(_))))
        .filter(|&at| linked(page, at, "Parent").is_none_or(|parent| parent == index))
}

/// The place in the page's annotations of the one that annotation `index`
/// names under `key`: its `/Popup`, or with `IRT` the note it replies to.
///
/// ponytail: pdfium follows no link to a dictionary without `/Type /Annot`,
/// which the specification leaves optional, and offers no other way to
/// follow one. A reply to such an annotation stays in the reader's own file
/// when the annotation is taken out. A clean copy, which lopdf finishes,
/// leaves it out (`outline::forget_replies`).
fn linked(page: &PdfPage, index: usize, key: &str) -> Option<usize> {
    let bindings = page.bindings();
    let handle = bindings.get_handle_from_page(page);
    unsafe {
        let annotation = bindings.FPDFPage_GetAnnot(handle, index as i32);
        if annotation.is_null() {
            return None;
        }
        let popup = bindings.FPDFAnnot_GetLinkedAnnot(annotation, key);
        bindings.FPDFPage_CloseAnnot(annotation);
        if popup.is_null() {
            return None;
        }
        let at = bindings.FPDFPage_GetAnnotIndex(handle, popup);
        bindings.FPDFPage_CloseAnnot(popup);
        usize::try_from(at).ok()
    }
}

/// The colour of annotation `index` on `page`: its `/C`, or where it
/// carries an appearance stream, the colour that stream fills with. `None`
/// where it says neither.
///
/// pdfium will not say `/C` for an annotation with an appearance stream,
/// since the stream is what is drawn, so the colour is read off the stream's
/// first filled path instead. That is how Preview, Acrobat and pdfium itself
/// draw a highlight. This asks pdfium directly, on a handle of its own,
/// because `pdfium-render` asks only for `/C`.
pub(crate) fn colour_of(page: &PdfPage, index: usize) -> Option<[u8; 3]> {
    let bindings = page.bindings();
    let handle = bindings.get_handle_from_page(page);
    unsafe {
        let annotation = bindings.FPDFPage_GetAnnot(handle, index as i32);
        if annotation.is_null() {
            return None;
        }
        let (mut red, mut green, mut blue, mut alpha) = (0, 0, 0, 0);
        // FPDFANNOT_COLORTYPE_Color, which is `/C`.
        let mut read = bindings
            .FPDFAnnot_GetColor(annotation, 0, &mut red, &mut green, &mut blue, &mut alpha)
            != 0;
        if !read {
            for at in 0..bindings.FPDFAnnot_GetObjectCount(annotation) {
                let object = bindings.FPDFAnnot_GetObject(annotation, at);
                // FPDF_PAGEOBJ_PATH.
                if object.is_null() || bindings.FPDFPageObj_GetType(object) != 2 {
                    continue;
                }
                // A highlight fills its runs, and an underline or a
                // strike-out strokes a line.
                let (mut fill, mut stroke) = (0, 0);
                bindings.FPDFPath_GetDrawMode(object, &mut fill, &mut stroke);
                let found = if fill != 0 {
                    bindings.FPDFPageObj_GetFillColor(
                        object, &mut red, &mut green, &mut blue, &mut alpha,
                    )
                } else if stroke != 0 {
                    bindings.FPDFPageObj_GetStrokeColor(
                        object, &mut red, &mut green, &mut blue, &mut alpha,
                    )
                } else {
                    0
                };
                if found != 0 {
                    read = true;
                    break;
                }
            }
        }
        bindings.FPDFPage_CloseAnnot(annotation);
        read.then_some([red as u8, green as u8, blue as u8])
    }
}

/// Write a comment on one highlight, by where it sits; an empty one takes
/// the comment off — the mark made again without one, as [`recolour`] makes
/// it, because pdfium has no call that takes a key out, and `/Contents ()`
/// is a mark Preview and Acrobat show with an empty note.
///
/// Answers how many replies were taken out with a comment taken off.
pub fn set_note(
    path: &str,
    page: usize,
    index: usize,
    note: &str,
    author: &str,
) -> Result<usize, String> {
    if note.is_empty() {
        return remake(path, page, index, true, None);
    }
    edit(path, |document| {
        let mut page = document
            .pages()
            .get(page.saturating_sub(1) as i32)
            .map_err(|e| format!("page {page}: {e}"))?;
        let gone = || "That highlight is no longer there.".to_string();
        let mut mark = page.annotations_mut().get(index).map_err(|_| gone())?;
        // By index, so only a highlight: see [`remove`].
        if style_of(&mark).is_none() {
            return Err(gone());
        }
        mark.set_contents(note)
            .map_err(|e| format!("the comment was refused: {e}"))?;
        set_rich_text(&page, index, note);
        // A mark that names nobody is signed by whoever writes on it; one
        // that names somebody keeps them.
        if !author.is_empty() && mark.creator().is_none_or(|by| by.trim().is_empty()) {
            let _ = mark.set_creator(author);
        }
        let _ = mark.set_modification_date(Utc::now());
        Ok(())
    })?;
    Ok(0)
}

/// Give one highlight another colour, by where it sits.
///
/// The mark is changed in place, so its replies, its popup, its opacity and
/// its name stay with it. `FPDFAnnot_SetColor` refuses an annotation that
/// carries an appearance stream, as every highlight another reader wrote
/// does, so the appearance is taken off first and drawn again by
/// [`appear`] in the new colour. A recoloured mark is printed, as every
/// mark the reader makes is.
pub fn recolour(path: &str, page: usize, index: usize, color: &str) -> Result<(), String> {
    let chosen = crate::palette::read_colour(color).ok_or("That is not a colour.")?;
    edit(path, |document| {
        let number = page;
        let page = document
            .pages()
            .get(page.saturating_sub(1) as i32)
            .map_err(|e| format!("page {page}: {e}"))?;
        let gone = || "That highlight is no longer there.".to_string();
        // By index, so only a highlight: see [`remove`].
        let old = page.annotations().get(index).map_err(|_| gone())?;
        let style = style_of(&old).ok_or_else(gone)?;
        drop(old);
        // pdfium would draw a drawing again with mitred corners, so it is
        // made again from its strokes instead. It lies over the type rather
        // than under it, so its colour is taken as chosen.
        if style == Style::Ink {
            drop(page);
            return remake_on(document, number, index, false, None, Some(chosen)).map(drop);
        }
        let [red, green, blue] = written(chosen, style);
        // FPDF_ANNOT_APPEARANCEMODE_NORMAL, FPDFANNOT_COLORTYPE_Color (`/C`)
        // and FPDF_ANNOT_FLAG_PRINT.
        const NORMAL: i32 = 0;
        const COLOUR: u32 = 0;
        const PRINT: i32 = 4;
        let bindings = page.bindings();
        let handle = bindings.get_handle_from_page(&page);
        let painted = unsafe {
            let annotation = bindings.FPDFPage_GetAnnot(handle, index as i32);
            if annotation.is_null() {
                return Err(gone());
            }
            // pdfium writes the alpha it is given as `/CA`, so the mark's
            // own opacity is given back to it.
            let mut opacity = 1.0;
            bindings.FPDFAnnot_GetNumberValue(annotation, "CA", &mut opacity);
            let alpha = (opacity.clamp(0.0, 1.0) * 255.0).round() as u32;
            let painted = bindings.is_true(bindings.FPDFAnnot_SetAP(
                annotation,
                NORMAL as _,
                std::ptr::null(),
            )) && bindings.is_true(bindings.FPDFAnnot_SetColor(
                annotation,
                COLOUR as _,
                red.into(),
                green.into(),
                blue.into(),
                alpha,
            ));
            let flags = bindings.FPDFAnnot_GetFlags(annotation);
            bindings.FPDFAnnot_SetFlags(annotation, flags | PRINT);
            bindings.FPDFPage_CloseAnnot(annotation);
            painted
        };
        if !painted {
            return Err("The highlight's colour could not be changed.".into());
        }
        appear(&page, index)
    })
}

/// Make one mark on a passage another kind of mark: a highlight, an
/// underline or a strike-out. It keeps its colour and its comment. A box is
/// not a mark on a passage, so it cannot become one, and no mark can become
/// a box.
pub fn restyle(path: &str, page: usize, index: usize, style: Style) -> Result<(), String> {
    remake(path, page, index, false, Some(style)).map(drop)
}

/// One highlight made again over the same runs, with or without its
/// comment, and in `style` or its own.
///
/// **Made again rather than changed.** pdfium cannot change an
/// annotation's subtype, so a new mark goes over the same runs, with the
/// old one's colour, author and note, and the old one comes out: one
/// write, as a removal is. pdfium cannot set `/IRT` either, so a mark with
/// replies is not made again with its comment, since the replies would
/// then answer nothing. A popup of the old mark comes out with it, and its
/// opacity (`/CA`) is not carried.
fn remake(
    path: &str,
    page: usize,
    index: usize,
    unnoted: bool,
    style: Option<Style>,
) -> Result<usize, String> {
    let mut replies = 0;
    edit(path, |document| {
        replies = remake_on(document, page, index, unnoted, style, None)?;
        Ok(())
    })?;
    Ok(replies)
}

/// [`remake`], inside a document already open, and in `colour` rather than
/// the mark's own where one is given. Answers how many replies were taken
/// out.
fn remake_on(
    document: &mut PdfDocument<'static>,
    page: usize,
    index: usize,
    unnoted: bool,
    style: Option<Style>,
    colour: Option<[u8; 3]>,
) -> Result<usize, String> {
    let mut replies = 0;
    {
        let mut page = document
            .pages()
            .get(page.saturating_sub(1) as i32)
            .map_err(|e| format!("page {page}: {e}"))?;
        // A comment taken off takes the replies to it too, as a removal
        // does. Otherwise only the mark and its popups go with it.
        let all = with_replies(&page, [(index, true)].into());
        let doomed: std::collections::BTreeSet<usize> = (all.iter())
            .filter(|(at, counted)| unnoted || *at == index || !counted)
            .map(|(at, _)| *at)
            .collect();
        if unnoted {
            replies = (all.iter())
                .filter(|(at, counted)| *counted && *at != index)
                .count();
        }
        if !unnoted && all.len() > doomed.len() {
            return Err(match style {
                Some(_) => {
                    "This highlight has replies, which would be lost if it became \
                            another kind of mark."
                }
                None => {
                    "This drawing has replies, which would be lost if its colour \
                         changed."
                }
            }
            .into());
        }
        let kept_colour = colour_of(&page, index);
        // What other programs name the mark by and file it under, the
        // comment as styled text, as Acrobat shows it, while it stays, and
        // the dates exactly as the document wrote them, since pdfium-render
        // would write a date with no zone back as one in UTC.
        let keys: &[&str] = match unnoted {
            true => &["NM", "Subj", "CreationDate"],
            false => &["NM", "Subj", "RC", "CreationDate", "M"],
        };
        let kept: Vec<(&str, String)> = (keys.iter())
            .filter_map(|&key| Some((key, string_value(&page, index, key)?)))
            .collect();
        // A drawing is made again from its strokes.
        let had = (page.annotations().get(index).ok()).and_then(|old| style_of(&old));
        let strokes = match had {
            Some(Style::Ink) => ink_list(&page, index),
            _ => Vec::new(),
        };
        // A highlight made into a line needs the runs its lines had before
        // they were made to meet, which the page's text gives back.
        let text = (had == Some(Style::Highlight) && style.is_some_and(|s| s != Style::Highlight))
            .then(|| crate::pdfium::read_text(&page));
        let space = Space::of(&page);
        let annotations = page.annotations_mut();
        let gone = || "That highlight is no longer there.".to_string();
        let old = annotations.get(index).map_err(|_| gone())?;
        // By index, so only a highlight: see [`remove`].
        let was = style_of(&old).ok_or_else(gone)?;
        let style = style.unwrap_or(was);
        if (was == Style::Area) != (style == Style::Area) {
            return Err("A boxed area cannot be changed into a highlight on text, or a highlight into a box.".into());
        }
        if (was == Style::Ink) != (style == Style::Ink) {
            return Err("A drawing cannot be changed into another kind of mark.".into());
        }
        // A drawing is made again from its strokes, with the nib it was
        // drawn with.
        let nib = Nib::of(&old).unwrap_or_default();
        let bounds = old
            .bounds()
            .map_err(|e| format!("the highlight could not be read: {e}"))?;
        let quads: Vec<PdfQuadPoints> = old.attachment_points().iter().collect();
        let (creator, note) = (old.creator(), old.contents().filter(|_| !unnoted));
        let (printed, hidden) = (old.is_printed(), old.is_hidden());
        let chosen = colour
            .or(kept_colour)
            .ok_or("the highlight's colour could not be read")?;
        // A line made into a highlight then lies under the words, so it is
        // made light enough to read them through, as a new highlight is. A
        // mark that stays the kind it was keeps its colour.
        let [red, green, blue] = if style != was {
            written(chosen, style)
        } else {
            chosen
        };
        let colour = PdfColor::new(red, green, blue, 255);
        let mut new = create(annotations, style)?;
        // `/C`, as in [`mark_one`].
        new.set_stroke_color(colour)
            .map_err(|e| format!("the colour was refused: {e}"))?;
        // `/F`, as far as pdfium-render reaches. `/NM`, `/Subj` and `/RC` are
        // carried below. ponytail: `/CA` is not, since pdfium-render sets
        // it with the colour; pdfium draws the new mark's appearance itself.
        // A mark given another kind is printed, as every mark the reader
        // makes is, whatever the old one said. A comment taken out changes
        // nothing else about the mark.
        let _ = new.set_is_printed(printed || style != was);
        let _ = new.set_is_hidden(hidden);
        if let Some(creator) = creator {
            let _ = new.set_creator(&creator);
        }
        if let Some(note) = note.filter(|note| !note.is_empty()) {
            let _ = new.set_contents(&note);
        }
        if unnoted || style != was {
            let _ = new.set_modification_date(Utc::now());
        }
        new.set_bounds(bounds)
            .map_err(|e| format!("the highlight could not be placed: {e}"))?;
        // A line made into a highlight has its runs meet, as a new
        // highlight's do, or the colour is laid down twice between the
        // lines. A run that does not change keeps its corners as the file
        // gave them.
        let quads = if style == Style::Highlight && was != Style::Highlight {
            let runs: Vec<Rect> = quads
                .iter()
                .map(|quad| space.down(&quad.to_rect()))
                .collect();
            (quads.iter().zip(abutting(style, &runs)).zip(&runs))
                .map(|((quad, met), run)| {
                    if met == *run {
                        *quad
                    } else {
                        corners(&met, &space)
                    }
                })
                .collect()
        } else if let Some(text) = &text {
            (quads.into_iter())
                .map(|quad| {
                    let run = space.down(&quad.to_rect());
                    match whole_run(text, &run) {
                        Some(whole) if whole != run => corners(&whole, &space),
                        _ => quad,
                    }
                })
                .collect()
        } else {
            quads
        };
        for quad in quads {
            append(&mut new, quad)?;
        }
        drop(old);
        // The new mark is after all of them, so it does not move.
        delete_from_end(annotations, doomed.iter().copied(), "the old highlight")?;
        // A subject that only names the kind, as Acrobat's "Highlight"
        // and "Cross-Out" do, would name the old kind.
        let kept: Vec<(&str, String)> = (kept.into_iter())
            .filter(|(key, value)| match *key {
                "Subj" => style == was || !names_a_kind(value),
                "M" => style == was,
                _ => true,
            })
            .collect();
        // The new mark is still the last on the page. A box is given its
        // border and a name of its own first, and then the name it had.
        if style == Style::Area {
            finish_area(&page);
        }
        set_string_values(&page, &kept);
        if style == Style::Ink {
            ink_last(&page, &strokes, (red, green, blue), nib)?;
        } else {
            appear(&page, page.annotations().len().saturating_sub(1))?;
        }
    }
    Ok(replies)
}

/// **pdfium makes no appearance stream for a highlight it creates.** It
/// makes one when it draws the page, and writes it into the annotation then.
/// Drawing the page at one pixel before the save puts the appearance in the
/// file, where readers that draw only what is stored, and flattening, find
/// it.
///
/// pdfium does that for every annotation on the page that it draws and that
/// has no appearance of its own: comments, their pop-ups, the text markups,
/// squares, circles, ink and form fields. The other annotations of those
/// kinds, which somebody else wrote, are given an empty appearance while the
/// page is drawn and have it taken away afterwards. Only the mark at
/// `index`, the one just made or changed, keeps one. The empty appearances stay in the file as
/// objects that nothing refers to, which is why a link, the commonest
/// annotation by far and one pdfium draws nothing for, is left alone.
fn appear(page: &PdfPage, index: usize) -> Result<(), String> {
    // FPDF_ANNOT_APPEARANCEMODE_NORMAL.
    const NORMAL: i32 = 0;
    // The subtypes pdfium makes an appearance for, by their FPDF_ANNOT_
    // numbers: Text, Square, Circle, Highlight, Underline, Squiggly,
    // StrikeOut, Ink, Popup and Widget.
    const DRAWN: [u32; 10] = [1, 5, 6, 9, 10, 11, 12, 15, 16, 20];
    let bindings = page.bindings();
    let handle = bindings.get_handle_from_page(page);
    let held: Vec<_> = unsafe {
        let count = bindings.FPDFPage_GetAnnotCount(handle);
        (0..count)
            .filter(|&at| at as usize != index)
            .filter_map(|at| {
                let annotation = bindings.FPDFPage_GetAnnot(handle, at);
                if annotation.is_null() {
                    return None;
                }
                let subtype = bindings.FPDFAnnot_GetSubtype(annotation) as u32;
                if !DRAWN.contains(&subtype)
                    || bindings.is_true(bindings.FPDFAnnot_HasKey(annotation, "AP"))
                {
                    bindings.FPDFPage_CloseAnnot(annotation);
                    return None;
                }
                bindings.FPDFAnnot_SetAP_str(annotation, NORMAL as _, "");
                Some(annotation)
            })
            .collect()
    };
    let drawn = page
        .render(1, 1, None)
        .map(drop)
        .map_err(|e| format!("the highlight could not be drawn: {e}"));
    for annotation in held {
        unsafe {
            bindings.FPDFAnnot_SetAP(annotation, NORMAL as _, std::ptr::null());
            bindings.FPDFPage_CloseAnnot(annotation);
        }
    }
    drawn
}

/// Take every highlight on `pages` out of the document, with the replies to
/// them, in one write. Links, other comments and signatures stay.
pub fn remove_all(path: &str, pages: &[usize]) -> Result<(), String> {
    edit(path, |document| {
        for &number in pages {
            let mut page = document
                .pages()
                .get(number.saturating_sub(1) as i32)
                .map_err(|e| format!("page {number}: {e}"))?;
            // Every highlight, with the replies to it and their popups.
            let highlights = (0..page.annotations().len())
                .filter(|&index| {
                    (page.annotations().get(index).ok().as_ref())
                        .is_some_and(|a| style_of(a).is_some())
                })
                .map(|index| (index, true))
                .collect();
            let doomed = with_replies(&page, highlights);
            let doomed = doomed.into_iter().map(|(index, _)| index);
            delete_from_end(page.annotations_mut(), doomed, "a highlight")?;
        }
        Ok(())
    })
}

/// What a copy without annotations leaves out.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Leaving {
    /// The reader's marks: the four text markups, and the areas this app
    /// boxes in and the drawings it makes.
    pub highlights: bool,
    /// Notes: sticky notes, text boxes, and words other programs left on
    /// shapes (see [`is_note`]).
    pub notes: bool,
}

impl Leaving {
    /// The highlights and the notes.
    pub const ALL: Leaving = Leaving {
        highlights: true,
        notes: true,
    };
}

/// A copy of the document at `from`, written to `to`, without the
/// annotations `leaving` names, and without their popups and the replies to
/// them. Links, form fields, drawn and typed signatures and every other kind
/// of annotation stay, and the document itself is not changed. Answers how
/// many annotations were left out, not counting popups. When there are none,
/// nothing is written. With `new`, a file at `to` is never written over.
///
/// The copy is for sharing, so nothing that was left out may remain in the
/// file. A document is usually changed by appending to it, which would keep
/// the earlier version, and the annotations with it. So the copy is always
/// written whole: a signed document is refused, since only appending keeps
/// its signature, and Adobe's usage rights are taken out, since their
/// signature no longer holds. A copy that lopdf cannot write is not made.
/// See [`crate::export::write_copy`] for where it is made, and for `read`.
pub fn copy_without(
    from: &str,
    to: &str,
    leaving: Leaving,
    new: bool,
    read: Option<crate::render::Stamp>,
) -> Result<usize, String> {
    let copy = crate::export::Copy::Clean(leaving);
    let copied = crate::export::write_copy(from, to, &copy, new, read)?;
    Ok(copied.map_or(0, |copied| copied.left_out))
}

/// The bytes of [`copy_without`]'s copy, and how many annotations it left
/// out, made in this process, with lopdf's part on at most `limit` bytes
/// (see [`crate::objects::rework_within`]). `None` when there are none to
/// leave out.
pub(crate) fn without_at(
    from: &str,
    leaving: Leaving,
    limit: usize,
) -> Result<Option<(Vec<u8>, usize)>, String> {
    let bytes = whole_document(from)?;
    let mut count = 0;
    let Saved { bytes, signed } = saved_by_pdfium(from, bytes, |document| {
        for mut page in document.pages().iter() {
            let doomed = leaving_out(&page, leaving);
            count += doomed.iter().filter(|(_, counted)| *counted).count();
            let doomed = doomed.iter().map(|&(index, _)| index);
            delete_from_end(page.annotations_mut(), doomed, "an annotation")?;
        }
        Ok(())
    })?;
    if signed {
        return Err(SIGNED_COPY.into());
    }
    if count == 0 {
        return Ok(None);
    }
    // pdfium's save keeps what was left out as objects nothing refers to,
    // and a tagged document names each annotation in its structure tree.
    // lopdf takes both out, so a copy it cannot write is not made at all.
    // Adobe's usage rights no longer hold in a copy written whole.
    let work = crate::objects::Work {
        untag: true,
        unrights: usage_rights(&bytes),
        ..Default::default()
    };
    match crate::objects::rework_within(bytes, &work, limit) {
        Ok((bytes, done)) => Ok(Some((bytes, count + done.replies))),
        Err(refused) => Err(match refused.why {
            crate::objects::Why::TooLarge => CLEAN_TOO_LARGE.into(),
            _ => CLEAN_NOT_MADE.into(),
        }),
    }
}

/// Said when a clean copy is too large for this process to finish.
const CLEAN_TOO_LARGE: &str = "This document is too large for a copy without \
     its highlights and notes to be made here.";

/// Said when what a clean copy left out could not be taken out of the file.
const CLEAN_NOT_MADE: &str = "A copy without the highlights and notes could not \
     be made, because they could not be taken out of the file completely.";

/// Said when a clean copy of a signed document is asked for.
const SIGNED_COPY: &str = "This document is signed, and the signed part of the file \
     holds the highlights and notes, so a copy without them cannot be made \
     without breaking the signature.";

/// The annotations on `page` that a copy without `leaving` leaves out, in
/// order, each with whether it counts: a popup goes with its annotation and
/// is not counted. A reply goes with the note or mark it replies to.
fn leaving_out(page: &PdfPage, leaving: Leaving) -> Vec<(usize, bool)> {
    let annotations = page.annotations();
    let mut doomed = std::collections::BTreeMap::new();
    for index in 0..annotations.len() {
        let Ok(annotation) = annotations.get(index) else {
            continue;
        };
        let note = is_note(&annotation);
        if (leaving.highlights && style_of(&annotation).is_some()) || (leaving.notes && note) {
            doomed.insert(index, true);
        }
    }
    with_replies(page, doomed)
}

/// The annotations in `doomed`, by their places on `page`, with the replies
/// to them and their popups, in order. Each says whether it counts: a popup
/// does not, and an annotation in `doomed` counts as `doomed` says.
fn with_replies(
    page: &PdfPage,
    mut doomed: std::collections::BTreeMap<usize, bool>,
) -> Vec<(usize, bool)> {
    let annotations = page.annotations();
    // Replies to what goes, and replies to those, until there are no more.
    loop {
        let replies: Vec<usize> = (0..annotations.len())
            .filter(|index| !doomed.contains_key(index))
            .filter(|&index| linked(page, index, "IRT").is_some_and(|to| doomed.contains_key(&to)))
            .collect();
        if replies.is_empty() {
            break;
        }
        doomed.extend(replies.into_iter().map(|index| (index, true)));
    }
    // Each one's popup, and any popup that names one of them as its parent,
    // since a file can link the two in only that direction.
    let parented = (0..annotations.len())
        .filter(|at| !doomed.contains_key(at))
        .filter(|&at| matches!(annotations.get(at), Ok(PdfPageAnnotation::Popup(_))))
        .filter(|&at| {
            linked(page, at, "Parent").is_some_and(|parent| doomed.contains_key(&parent))
        });
    let popups: Vec<usize> = (doomed.keys())
        .filter_map(|&index| popup_of(page, index))
        .chain(parented)
        .collect();
    for popup in popups {
        doomed.entry(popup).or_insert(false);
    }
    doomed.into_iter().collect()
}

/// Open the document, change it, and write it back where it came from.
///
/// The document is loaded **from bytes** rather than from the path, which is
/// deliberate: the file is about to be replaced, and a pdfium document loaded
/// from a path reads from that path for as long as it lives. Loading a copy
/// into memory for the length of one edit is the version of this that cannot
/// read half of one file and half of another.
pub(crate) fn edit(
    path: &str,
    change: impl FnOnce(&mut PdfDocument<'static>) -> Result<(), String>,
) -> Result<(), String> {
    rewrite(path, Update::Annotations, |bytes| {
        saved_by_pdfium(path, bytes, change)
    })
}

/// The document in `bytes`, changed by `change` and saved by pdfium.
pub(crate) fn saved_by_pdfium(
    path: &str,
    bytes: Vec<u8>,
    change: impl FnOnce(&mut PdfDocument<'static>) -> Result<(), String>,
) -> Result<Saved, String> {
    let _library = crate::pdfium::library();
    let pdfium = crate::pdfium::pdfium()?;
    let mut document = pdfium
        .load_pdf_from_byte_vec(bytes, None)
        .map_err(|e| format!("{path}: {e}"))?;
    let signed = signed(
        document.bindings(),
        document.bindings().get_handle_from_document(&document),
    );
    change(&mut document)?;
    let bytes = document
        .save_to_bytes()
        .map_err(|e| format!("the document could not be saved: {e}"))?;
    reads_back(document.bindings(), &bytes, document.pages().len() as usize)?;
    Ok(Saved { bytes, signed })
}

/// Said when what pdfium saved does not read back as the document.
const NOT_WHOLE: &str = "The changed document did not read back as it should, \
     so nothing was written and the file is as it was.";

/// Check the bytes pdfium saved before they replace the reader's document:
/// they must open, with the table of objects as it was written and not
/// rebuilt from what could be found, and have as many `pages` as the
/// document that was saved. pdfium reports a save as done even where it
/// wrote something it cannot read, and the copy for undo goes when the
/// window closes. Opening reads the table alone, so this takes no time that
/// can be noticed, even in a large book.
///
/// The caller holds pdfium's lock.
pub(crate) fn reads_back(
    bindings: &dyn pdfium_render::prelude::PdfiumLibraryBindings,
    bytes: &[u8],
    pages: usize,
) -> Result<(), String> {
    let whole = unsafe {
        let saved = bindings.FPDF_LoadMemDocument64(bytes, None);
        !saved.is_null() && {
            let whole = bindings.is_true(bindings.FPDF_DocumentHasValidCrossReferenceTable(saved))
                && bindings.FPDF_GetPageCount(saved) as usize == pages;
            bindings.FPDF_CloseDocument(saved);
            whole
        }
    };
    whole.then_some(()).ok_or_else(|| NOT_WHOLE.into())
}

/// Whether the document carries a signature with something in it. A blank
/// signature field is not a signature.
pub(crate) fn signed(
    bindings: &dyn pdfium_render::prelude::PdfiumLibraryBindings,
    document: pdfium_render::prelude::FPDF_DOCUMENT,
) -> bool {
    let count = unsafe { bindings.FPDF_GetSignatureCount(document) };
    (0..count).any(|at| unsafe {
        let signature = bindings.FPDF_GetSignatureObject(document, at);
        !signature.is_null()
            && bindings.FPDFSignatureObj_GetContents(signature, std::ptr::null_mut(), 0) > 0
    })
}

/// Whether the document carries Adobe's usage rights (`/Perms /UR3`, or the
/// older `/UR`), which Adobe Reader checks as it checks a signature: written
/// over whole, the document loses the form filling and commenting they allow
/// in Reader. pdfium counts only the signatures in form fields, so this looks
/// for the rights' signature in the bytes. That signature is never inside an
/// object stream, since its `/ByteRange` counts bytes of the file around it.
pub(crate) fn usage_rights(bytes: &[u8]) -> bool {
    const METHOD: &[u8] = b"/TransformMethod";
    (bytes.windows(METHOD.len()).enumerate())
        .filter(|(_, window)| *window == METHOD)
        .any(|(at, _)| {
            let rest = &bytes[at + METHOD.len()..];
            let blank = rest.iter().take_while(|b| b.is_ascii_whitespace()).count();
            rest[blank..].starts_with(b"/UR")
        })
}

/// A document as pdfium saved it, and whether it carries a digital
/// signature, which decides how it is written.
pub(crate) struct Saved {
    pub bytes: Vec<u8>,
    pub signed: bool,
}

/// Said when a signed document cannot be changed without breaking its
/// signature. See [`crate::objects::incremental`].
const KEEPS_ITS_SIGNATURE: &str = "This document carries a digital signature, \
     and the change could not be added to it without breaking the signature.";

/// The start of a sentence that says a document is certified, which the
/// caller finishes, as it does [`Standing::refused`].
pub const CERTIFIED_BY: &str = "The author of this document certified it";

/// Said when a signature locks the field being filled in.
pub const LOCKED: &str = "A signature in this document locks that field, so it was not changed. \
                      Changing it would make the signature invalid.";

/// Said when a signature locks the whole document against the change.
const CLOSED: &str = "A signature in this document allows no such change, \
     which would make the signature invalid.";

/// Said when a document's certification does not allow the change.
const CERTIFIED: &str = "The author of this document certified it, \
     and the certification does not allow this change.";

/// Said when the document changed on disk after it was read, so a write
/// meant for it would go into another draft.
pub const CHANGED: &str = "The document changed on disk. Try again now it has reloaded.";

/// Said when something else is writing the document at the moment of a write.
const BEING_WRITTEN: &str =
    "The document is being written by something else. Try again in a moment.";

/// Said when something else wrote a signed document while it was being changed.
const CHANGED_MEANWHILE: &str =
    "The document was changed by something else. Try again in a moment.";

/// Said when the copy an undo puts back has gone from the disk.
pub const NO_COPY: &str = "The copy to undo to has gone from the disk.";

/// Whether a write was refused only because the document was changing on
/// disk at that moment, so the same change can be made again once it has
/// reloaded.
pub fn refused_for_now(refused: &str) -> bool {
    [CHANGED, BEING_WRITTEN, CHANGED_MEANWHILE].contains(&refused)
}

/// Read the document whole, change its bytes, and write them back.
///
/// A signed document is written as an incremental update, which leaves the
/// signed bytes as they were and appends only what changed; one that cannot
/// be is not written at all.
///
/// Written over the document through [`write_over`], which checks right
/// before the rename that the file is still the draft on screen.
pub(crate) fn rewrite(
    path: &str,
    update: crate::objects::Update,
    change: impl FnOnce(Vec<u8>) -> Result<Saved, String>,
) -> Result<(), String> {
    let written = changed(path, update, change)?;
    write_over(std::path::Path::new(path), &written)
}

/// The document at `path`, read only if it is whole.
///
/// The check on the stamp that `write` makes comes a moment before this
/// read, and a compiler starting in that moment would hand pdfium half a
/// draft, which it repairs, and which would then be renamed over the draft
/// still being written. A file that is still the draft that was opened is
/// not being written, even if it does not read as whole: pdfium opened it as
/// it is, with its end marker missing or out of place.
///
/// If the file is unchanged since it was opened, both just before it is
/// read and just after, then the bytes read are the document on screen, and
/// they are used at once. Only a file that has changed waits for
/// `watch::whole`, which takes 150ms to make sure the file has stopped
/// growing.
pub(crate) fn whole_document(path: &str) -> Result<Vec<u8>, String> {
    let unchanged = || {
        let draft = DRAFT.with(std::cell::Cell::get);
        draft.is_some() && crate::render::stamp_of(path) == draft
    };
    let unread = |e: std::io::Error| format!("{}: {e}", crate::store::file_name(path));
    // A file that is not there is said to be gone, not to be being written.
    std::fs::metadata(path).map_err(unread)?;
    if unchanged() {
        let bytes = std::fs::read(path).map_err(unread)?;
        if unchanged() {
            return Ok(bytes);
        }
    }
    if crate::watch::whole(std::path::Path::new(path)).is_none() && !unchanged() {
        return Err(BEING_WRITTEN.into());
    }
    std::fs::read(path).map_err(unread)
}

/// The document at `path` as [`rewrite`] would write it, without writing
/// it: changed by `change`, and appended to its signed bytes where it is
/// signed.
fn changed(
    path: &str,
    update: crate::objects::Update,
    change: impl FnOnce(Vec<u8>) -> Result<Saved, String>,
) -> Result<Vec<u8>, String> {
    let bytes = whole_document(path)?;
    // What was read, as a hash, since pdfium takes the bytes themselves.
    let digest = |bytes: &[u8]| {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        bytes.hash(&mut hasher);
        hasher.finish()
    };
    let read = digest(&bytes);
    let rights = usage_rights(&bytes);
    let Saved {
        bytes: written,
        signed,
    } = change(bytes)?;
    // A signed document is read again, and must be the bytes that were
    // changed: the update is appended to them, and a copy is not renamed
    // over a file that changed in between.
    let written = match signed || rights {
        true => {
            use crate::objects::Unwritten;
            let original = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
            if digest(&original) != read {
                return Err(CHANGED_MEANWHILE.into());
            }
            match crate::objects::incremental(&original, &written, update) {
                Ok(appended) => appended,
                // Usage rights are not a signature the reader made or
                // relies on. Where the change cannot be appended, the
                // document is written whole without them, and Adobe Reader
                // no longer offers what they allowed. Left in, their broken
                // signature makes Reader say the document was changed. If
                // lopdf cannot read pdfium's save either, they stay in.
                Err(Unwritten::Failed | Unwritten::Stopped) if !signed => {
                    let work = crate::objects::Work {
                        unrights: true,
                        ..Default::default()
                    };
                    match crate::objects::rework(written, &work) {
                        Ok((stripped, _)) => stripped,
                        Err(refused) => refused.bytes,
                    }
                }
                Err(why) => {
                    return Err(match why {
                        Unwritten::Certified => CERTIFIED.to_string(),
                        Unwritten::Locked => LOCKED.to_string(),
                        Unwritten::Closed => CLOSED.to_string(),
                        Unwritten::Failed => KEEPS_ITS_SIGNATURE.to_string(),
                        Unwritten::Stopped => format!(
                            "The change could not be added to this document: {}",
                            crate::objects::STOPPED
                        ),
                    })
                }
            }
        }
        false => written,
    };
    Ok(written)
}

/// **The document as it was before a change, for undo.** A copy in the
/// config directory rather than bytes in memory, because a paper is a few
/// megabytes a step and a scanned volume a hundred; gone when dropped.
/// Taken on the write's own thread, right before the change goes in.
pub struct Before(
    std::path::PathBuf,
    /// How big the copy came out, said by the thread that made it, so the
    /// size is known here without asking the disk on the thread that draws.
    std::sync::Arc<std::sync::atomic::AtomicU64>,
);

/// The half of a [`Before`] that goes to the write's thread: where to copy
/// to, and where to say how big the copy came out.
pub struct Keeper(
    std::path::PathBuf,
    std::sync::Arc<std::sync::atomic::AtomicU64>,
);

impl Keeper {
    /// Copy the document to the place. **Dated now, not when the document
    /// was last saved**: a copy keeps its source's time on Windows and macOS,
    /// and the sweep in [`Before::make`] would take a copy of a paper saved
    /// weeks ago for one a crash left.
    pub fn take(&self, path: &str) -> Result<(), String> {
        let at = &self.0;
        let folder = at.parent().unwrap_or(std::path::Path::new("."));
        std::fs::create_dir_all(folder)
            .and_then(|_| std::fs::copy(path, at))
            // A copy keeps its source's permissions, and the copy of a
            // read-only document has to be dated, and deleted, all the same.
            .and_then(|bytes| writable(at).map(|()| bytes))
            .and_then(|bytes| {
                std::fs::File::options()
                    .write(true)
                    .open(at)
                    .and_then(|copy| copy.set_modified(std::time::SystemTime::now()))
                    .map(|()| bytes)
            })
            .map(|bytes| self.1.store(bytes, std::sync::atomic::Ordering::Relaxed))
            .map_err(|e| format!("The document could not be kept for undo: {e}"))
    }
}

/// Let the owner write a file this process made.
fn writable(path: &std::path::Path) -> std::io::Result<()> {
    #[cfg(unix)]
    let permissions = {
        use std::os::unix::fs::PermissionsExt;
        std::fs::Permissions::from_mode(0o600)
    };
    #[cfg(not(unix))]
    #[allow(clippy::permissions_set_readonly_false)]
    let permissions = {
        let mut permissions = std::fs::metadata(path)?.permissions();
        permissions.set_readonly(false);
        permissions
    };
    std::fs::set_permissions(path, permissions)
}

/// How much the undo copies of every window may come to on the disk.
const UNDO_KEPT: u64 = 2 << 30;

impl Before {
    /// A place for one, in the config directory `config`; nothing is copied
    /// until [`Before::take_to`].
    pub fn make(config: &std::path::Path) -> Before {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        static SWEPT: std::sync::Once = std::sync::Once::new();
        let folder = config.join("undo");
        // What a crash left behind, a day on. Windows runs a process for
        // each launch, and a window left open there may still be holding a
        // copy days old, so there a copy is kept for thirty days. Past
        // `UNDO_KEPT` in all, the oldest copies go first: an undo whose copy
        // has gone says so and is forgotten.
        SWEPT.call_once(|| {
            let days = if cfg!(unix) { 1 } else { 30 };
            let day = std::time::Duration::from_secs(days * 24 * 60 * 60);
            let mut copies: Vec<_> = (std::fs::read_dir(&folder).into_iter().flatten().flatten())
                .filter_map(|entry| {
                    let meta = entry.metadata().ok()?;
                    let age = meta.modified().ok()?.elapsed().unwrap_or_default();
                    Some((age, meta.len(), entry.path()))
                })
                .collect();
            copies.sort_by_key(|(age, ..)| *age);
            let mut kept = 0;
            for (age, length, path) in copies {
                kept += length;
                if age > day || kept > UNDO_KEPT {
                    let _ = std::fs::remove_file(path);
                }
            }
        });
        let next = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Before(
            folder.join(format!("{}-{next}.pdf", std::process::id())),
            std::sync::Arc::default(),
        )
    }

    pub fn keeper(&self) -> Keeper {
        Keeper(self.0.clone(), std::sync::Arc::clone(&self.1))
    }

    /// How much of the disk the copy takes, as [`Keeper::take`] said.
    pub fn bytes(&self) -> u64 {
        self.1.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub fn put_back(&self, path: &str) -> Result<(), String> {
        let body = std::fs::read(&self.0).map_err(|e| {
            eprintln!("moonowl: {}: {e}", self.0.display());
            NO_COPY.to_string()
        })?;
        write_over(std::path::Path::new(path), &body)
    }
}

impl Drop for Before {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

thread_local! {
    /// The draft a write on this thread is into. See [`into_draft`].
    static DRAFT: std::cell::Cell<Option<crate::render::Stamp>> =
        const { std::cell::Cell::new(None) };
}

/// Run `work` with every write it makes refused unless the file is still the
/// draft `expected` stamps, asked right before the rename. **Asked last, not
/// first**: between a check at the start and the rename are a read and a
/// save, and a compiler finishing in that moment puts a mark meant for the
/// draft before into the new one — or, writing in place, renames a stale copy
/// over the draft it is still writing. The rename asks through
/// `config::atomic_write_keeping`, so a 100MB write is checked after its
/// bytes are on the disk, not before.
pub fn into_draft<T>(expected: Option<crate::render::Stamp>, work: impl FnOnce() -> T) -> T {
    DRAFT.with(|draft| draft.set(expected));
    let done = work();
    DRAFT.with(|draft| draft.set(None));
    done
}

/// Replace the document, atomically where the platform allows it.
///
/// `atomic_write` is what everything else in this crate writes through: write
/// beside the target, rename over the top, so there is never a half-written
/// file on disk. It is tried first here for that reason, and it can fail for
/// one that has nothing to do with this write — a document held open by another
/// program on Windows cannot be renamed over, because the handle it is held by
/// does not grant `FILE_SHARE_DELETE`. So the fallback is the ordinary
/// truncate-and-fill, which is not atomic and says so: it is the difference
/// between "this write may leave a broken file if the machine stops in the
/// middle of it" and "this write cannot happen at all".
///
/// **On Windows only.** Anywhere else the atomic write fails for reasons the
/// fallback shares — a full disk above all — and truncating the reader's
/// document to fail the same way a second time is how a paper is lost. On
/// Windows that is still true, which is what [`fill_in_place`] is careful of.
fn write_over(target: &std::path::Path, body: &[u8]) -> Result<(), String> {
    // A rename replaces a link itself, never what it points at — so a paper
    // reached through one is written where it lives, which is also what the
    // watch follows. See `watch::follow`.
    let target = &std::fs::canonicalize(target).unwrap_or_else(|_| target.to_path_buf());
    // Asked right before the rename — see [`into_draft`] — and again before
    // the fallback, which is a rename's worth of time later.
    let mut still_the_draft = || {
        let draft = DRAFT.with(std::cell::Cell::get);
        if draft.is_some() && crate::render::stamp_of(&target.to_string_lossy()) != draft {
            return Err(CHANGED.to_string());
        }
        Ok(())
    };
    let written = crate::config::atomic_write_keeping(target, body, &mut still_the_draft);
    #[cfg(windows)]
    let written = written.or_else(|_| still_the_draft().and_then(|()| fill_in_place(target, body)));
    // The file just written is the draft that any later write in the same
    // `into_draft` goes into.
    // ponytail: a compiler that writes between the rename and this stat is
    // taken for our own write; stamp the staging file if that is ever seen.
    if written.is_ok() {
        DRAFT.with(|draft| {
            if draft.get().is_some() {
                draft.set(crate::render::stamp_of(&target.to_string_lossy()));
            }
        });
    }
    written.map_err(|e| {
        if e == CHANGED {
            e
        } else {
            format!("{}: {e}", target.display())
        }
    })
}

/// Truncate-and-fill, with the document copied aside first: a disk too full
/// for the copy is too full for the write, and the original is not touched;
/// a fill that stops half-way is put back from the copy. The copy goes only
/// once the document is whole again; if it cannot be put back, the copy is
/// the document, and stays where the reader is told it is.
#[cfg_attr(not(windows), allow(dead_code))]
fn fill_in_place(target: &std::path::Path, body: &[u8]) -> Result<(), String> {
    let aside = target.with_extension("moonowl-aside");
    // A copy still there is the document as it was, from a fill that failed
    // and could not be put back: the only good copy, and the next fill must
    // not write the broken document over it.
    if aside.exists() {
        return Err(format!(
            "the document as it was is still {}; put it back before writing again",
            aside.display()
        ));
    }
    // A new file only, as `config::atomic_write` makes its staging file: a
    // name planted between the look above and this is refused, not written
    // through.
    let mut copy = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&aside)
        .map_err(|e| e.to_string())?;
    let copied = std::fs::File::open(target)
        .and_then(|mut from| std::io::copy(&mut from, &mut copy))
        .and_then(|_| copy.sync_all());
    drop(copy);
    if let Err(e) = copied {
        let _ = std::fs::remove_file(&aside);
        return Err(e.to_string());
    }
    if let Err(e) = std::fs::write(target, body) {
        if std::fs::copy(&aside, target).is_err() {
            return Err(format!(
                "{e}; the document as it was is {}",
                aside.display()
            ));
        }
        let _ = std::fs::remove_file(&aside);
        return Err(e.to_string());
    }
    let _ = std::fs::remove_file(&aside);
    Ok(())
}

/// The words `mark` marks, read off `text`, its page's. A drawing marks
/// none: the words its strokes cross are not the words it marks.
pub fn quote_of(text: &PageText, mark: &Mark) -> Option<String> {
    (mark.style != Style::Ink).then(|| quote_under(text, &mark.quads))
}

/// The words under a mark, read off the page rather than out of the file.
///
/// A character belongs to a run when its middle is inside it, which is the
/// test the search already uses to decide what a match covers and the one
/// that survives a box overlapping its neighbour by a hair.
pub fn quote_under(text: &PageText, quads: &[Rect]) -> String {
    let mut out = String::new();
    for (at, cell) in text.boxes.iter().enumerate() {
        if cell.width <= 0.0 && cell.height <= 0.0 {
            // A character pdfium generated rather than one the printer drew —
            // a space, a line break. It has no box, so it cannot be inside
            // one; it is kept for the reason `text_of` keeps it, which is
            // that it is what makes two words two words.
            if !out.is_empty() && !out.ends_with(' ') {
                out.push(' ');
            }
            continue;
        }
        if inside_any(text, quads, at) {
            out.push(text.chars[at]);
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// How a page's text is set, as far as where a comment on it goes: the
/// gutters between its columns, and the lines set across them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Columns {
    /// Where each gutter runs, left to right, in the page's points: across,
    /// and from the top of the first lines it parts to the foot of the last.
    pub gutters: Vec<Gutter>,
    /// Top and bottom of every line that crosses a gutter where it runs: an
    /// equation or a figure's caption set the width of the page between two
    /// stretches of columns.
    pub across: Vec<(f64, f64)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gutter {
    pub at: f64,
    pub top: f64,
    pub bottom: f64,
}

impl Columns {
    /// Whether a passage is in the first column of the part of the page it
    /// is on: short of the first gutter that runs past it, and not on a line
    /// set across the page. So a phrase in a full-width abstract is in no
    /// column, and a box of two columns above the page's own two — an
    /// article's details beside its abstract — has a first column of its own.
    pub fn on_the_left(&self, rect: Rect) -> bool {
        // The middle half of its height, so a line above or below it that a
        // generous highlight grazes does not count.
        let (top, bottom) = (
            rect.top + rect.height / 4.0,
            rect.top + rect.height * 3.0 / 4.0,
        );
        let Some(first) = self
            .gutters
            .iter()
            .filter(|gutter| gutter.top < bottom && top < gutter.bottom)
            .map(|gutter| gutter.at)
            .min_by(f64::total_cmp)
        else {
            return false;
        };
        rect.left + rect.width <= first
            && !self
                .across
                .iter()
                .any(|&(from, to)| from < bottom && top < to)
    }
}

/// A run of characters along a line, with no more than a word space inside it.
#[derive(Clone, Copy)]
struct Run {
    left: f64,
    right: f64,
    top: f64,
    bottom: f64,
    letters: usize,
}

/// **How a page's text is set in columns**, or `None` for a page that is
/// not.
///
/// Read off its lines, not its characters. The characters are joined into
/// runs along a line, split wherever the space between two is wider than a
/// word space — which is what a gutter is. A gutter is then a gap that ten
/// lines at least leave in the same place: the next column starts every
/// line where the last one started, and this one ends every line at its
/// edge, or a little short of it where it is set ragged-right. A table's
/// cells end all over the place, or are too narrow to be a column, so a
/// table is not columns.
///
/// **Only where it runs**: a gutter stops where its lines stop for a while —
/// a table across the page, a figure in one column — so two columns under a
/// table are a stretch of their own, and the table's rows are in no column.
/// Every such gutter, so a page in three columns has two.
pub fn columns(text: &PageText) -> Option<Columns> {
    let mut runs: Vec<Run> = Vec::new();
    for (cell, ch) in text.boxes.iter().zip(&text.chars) {
        if cell.width <= 0.0 || ch.is_whitespace() {
            continue;
        }
        let (left, top) = (cell.left as f64, cell.top as f64);
        let (right, bottom) = (left + cell.width as f64, top + cell.height as f64);
        let size = (bottom - top).max(1.0);
        match runs.last_mut() {
            Some(run)
                if (top - run.top).abs() < size / 2.0
                    && (-size..size * 0.8).contains(&(left - run.right)) =>
            {
                run.right = run.right.max(right);
                run.top = run.top.min(top);
                run.bottom = run.bottom.max(bottom);
                run.letters += 1;
            }
            _ => runs.push(Run {
                left,
                right,
                top,
                bottom,
                letters: 1,
            }),
        }
    }
    // A letter or two on its own is not a line: type set sideways — the
    // "Downloaded from" up a publisher's margin, a turned table — comes a
    // character to a run, and a column of those is not a column.
    runs.retain(|run| run.letters >= 3);
    if runs.len() < 20 {
        return None;
    }
    let from = runs.iter().map(|run| run.left).fold(f64::MAX, f64::min);
    let to = runs.iter().map(|run| run.right).fold(f64::MIN, f64::max);
    // A column is a sixth of the width of the text at least; a table's
    // figures are not columns.
    let narrowest = (to - from) / 6.0;
    // The space between each run and the next one along its line — or
    // level with it at all, since two columns' lines drift apart by half a
    // line down a page.
    let beside = |a: &Run, b: &Run| a.bottom.min(b.bottom) > a.top.max(b.top);
    // With whether what is left of it is wide enough to be a column's line.
    let gaps: Vec<(Run, bool)> = runs
        .iter()
        .filter_map(|a| {
            let b = runs
                .iter()
                .filter(|b| b.left >= a.right && beside(a, b))
                .min_by(|x, y| x.left.total_cmp(&y.left))?;
            let gap = Run {
                left: a.right,
                right: b.left,
                top: a.top.min(b.top),
                bottom: a.bottom.max(b.bottom),
                letters: 0,
            };
            Some((gap, a.right - a.left >= narrowest))
        })
        .collect();
    // Two gaps before the same column: its lines start where they start, to
    // within what a glyph's bearing moves an edge.
    let level = |a: &Run, b: &Run| (a.right - b.right).abs() <= 4.0;
    // Each gap with the most lines level with it first, so a gutter is
    // found from its middle and takes its lines before a neighbour can.
    let mut seeds: Vec<(usize, usize)> = gaps
        .iter()
        .enumerate()
        .filter(|(_, (_, wide))| *wide)
        .map(|(at, (gap, _))| {
            let level = gaps
                .iter()
                .filter(|(other, wide)| *wide && level(gap, other));
            (level.count(), at)
        })
        .filter(|(count, _)| *count >= 10)
        .collect();
    seeds.sort_by(|a, b| b.cmp(a));
    // How far short of the column's edge its lines may end: justified type
    // ends every line on it, type set ragged-right a little short.
    let ragged = (to - from) / 16.0;
    let mut taken = vec![false; gaps.len()];
    let (mut gutters, mut across) = (Vec::new(), Vec::new());
    for (_, seed) in seeds {
        if taken[seed] {
            continue;
        }
        let start = gaps[seed].0.right;
        let mut before: Vec<(Run, bool)> = Vec::new();
        for (at, (gap, wide)) in gaps.iter().enumerate() {
            if !taken[at] && level(&gaps[seed].0, gap) {
                taken[at] = true;
                before.push((*gap, *wide));
            }
        }
        before.sort_by(|a, b| a.0.top.total_cmp(&b.0.top));
        // The column's edge is as far as most of its lines reach.
        let mut ends: Vec<f64> = before
            .iter()
            .filter(|(_, wide)| *wide)
            .map(|(gap, _)| gap.left)
            .collect();
        ends.sort_by(f64::total_cmp);
        let edge = ends[ends.len() * 9 / 10];
        let lines: Vec<Run> = before
            .iter()
            .filter(|(gap, wide)| *wide && gap.left >= edge - ragged)
            .map(|(gap, _)| *gap)
            .collect();
        if lines.len() < 10 {
            continue;
        }
        let at = (edge + start) / 2.0;
        // Cut where the lines stop for more than a few. A stretch is a
        // column only where most of what stands left of the next one is a
        // column's line — a table's first column is ragged all the way
        // across it — and it reaches a line past its last, which is a
        // paragraph's short one.
        for stretch in lines.chunk_by(|a, b| b.top - a.bottom <= 8.0 * (a.bottom - a.top)) {
            let (top, last) = (stretch[0].top, stretch[stretch.len() - 1]);
            let all = before
                .iter()
                .filter(|(gap, _)| top <= gap.top && gap.top <= last.top)
                .count();
            if stretch.len() < 3 || stretch.len() * 5 < all * 3 {
                continue;
            }
            let bottom = last.bottom + 1.5 * (last.bottom - last.top);
            gutters.push(Gutter { at, top, bottom });
            // Across the whole gap, not into it: a reference list's first
            // lines hang out past the rest of the second column.
            across.extend(
                runs.iter()
                    .filter(|run| run.left < edge && start < run.right)
                    .filter(|run| top < run.bottom && run.top < bottom)
                    .map(|run| (run.top, run.bottom)),
            );
        }
    }
    if gutters.is_empty() {
        return None;
    }
    Some(Columns { gutters, across })
}

fn inside_any(text: &PageText, quads: &[Rect], at: usize) -> bool {
    let Some(&cell) = text.boxes.get(at) else {
        return false;
    };
    let cell = Rect::from(cell);
    let (x, y) = (cell.left + cell.width / 2.0, cell.top + cell.height / 2.0);
    quads.iter().any(|quad| {
        x >= quad.left
            && x <= quad.left + quad.width
            && y >= quad.top
            && y <= quad.top + quad.height
    })
}

/// The box around every run of a mark.
pub fn surrounding(quads: &[Rect]) -> Rect {
    let left = quads.iter().map(|quad| quad.left).fold(f64::MAX, f64::min);
    let top = quads.iter().map(|quad| quad.top).fold(f64::MAX, f64::min);
    let right = quads
        .iter()
        .map(|quad| quad.left + quad.width)
        .fold(f64::MIN, f64::max);
    let bottom = quads
        .iter()
        .map(|quad| quad.top + quad.height)
        .fold(f64::MIN, f64::max);
    Rect {
        left,
        top,
        width: (right - left).max(0.0),
        height: (bottom - top).max(0.0),
    }
}

/// One run of a mark, as the four points `/QuadPoints` wants — and **in the
/// order it wants them**, which is the one thing about this feature that a
/// round trip cannot catch.
///
/// The specification (12.5.6.10) numbers the corners upper-left, upper-right,
/// lower-left, lower-right, and `RectFromQuadPointsArray` reads them back that
/// way. `PdfQuadPoints::from_rect` instead *walks* the rectangle —
/// bottom-left, bottom-right, top-right, top-left — so a mark written with it
/// gets an appearance stream whose `/BBox` has no width and **nothing draws
/// it**: in the file, the right colour, invisible.
///
/// And it cannot be seen from inside this crate, because `to_rect` takes the
/// min and max of the four points and undoes `from_rect` exactly. Written
/// wrong, read back right, and only something else opening the document ever
/// finds out — which is why the test beside it renders the page rather than
/// re-reading the annotation.
fn corners(quad: &Rect, space: &Space) -> PdfQuadPoints {
    let rect = space.up(quad);
    PdfQuadPoints::new(
        rect.left(),
        rect.top(),
        rect.right(),
        rect.top(),
        rect.left(),
        rect.bottom(),
        rect.right(),
        rect.bottom(),
    )
}

/// **Between the file's space and the page as it is looked at.**
///
/// Everything pdfium says about what is *on* a page — a character's box, a
/// link, an annotation — is in the page's own user space: origin wherever the
/// file put it, y upwards, and before `/Rotate`. Everything this crate works
/// in is the page as drawn: origin at its top-left corner, y downwards, turned
/// the way the file asks. `height - y` is that conversion only for a page whose
/// box starts at 0,0 and is not turned, which is most pages and not a
/// `pdflscape` table or a journal's cropped offprint — where the page drew
/// right and every search hit, link and mark sat somewhere else.
#[derive(Clone, Copy, Debug)]
pub struct Space {
    /// The page's box in user space, not turned.
    left: f64,
    bottom: f64,
    width: f64,
    height: f64,
    /// `/Rotate`, in clockwise quarter turns.
    turns: u8,
    /// The top left corner of the media box, where SyncTeX counts from.
    media_left: f64,
    media_top: f64,
}

impl Space {
    pub(crate) fn of(page: &pdfium_render::prelude::PdfPage) -> Space {
        let turns = match page.rotation() {
            Ok(pdfium_render::prelude::PdfPageRenderRotation::Degrees90) => 1,
            Ok(pdfium_render::prelude::PdfPageRenderRotation::Degrees180) => 2,
            Ok(pdfium_render::prelude::PdfPageRenderRotation::Degrees270) => 3,
            _ => 0,
        };
        // As drawn, so turned: put back for a quarter turn.
        let (across, down) = (page.width().value as f64, page.height().value as f64);
        let (width, height) = if turns % 2 == 1 {
            (down, across)
        } else {
            (across, down)
        };
        // `FPDF_GetPageBoundingBox`, which despite pdfium-render's name for
        // it is the box the page is drawn from: the crop box within the media
        // box. Only its corner is wanted; the size is the page's own.
        let (left, bottom) = page
            .boundaries()
            .bounding()
            .map(|found| {
                (
                    found.bounds.left().value as f64,
                    found.bounds.bottom().value as f64,
                )
            })
            .unwrap_or((0.0, 0.0));
        let (media_left, media_top) = (page.boundaries().media())
            .map(|found| {
                (
                    found.bounds.left().value as f64,
                    found.bounds.top().value as f64,
                )
            })
            .unwrap_or((left, bottom + height));
        Space {
            left,
            bottom,
            width,
            height,
            turns,
            media_left,
            media_top,
        }
    }

    /// A point of the drawn page in SyncTeX's space: points from the top
    /// left corner of the media box, before `/Rotate`, as TeX placed it.
    pub fn tex_point(&self, x: f64, y: f64) -> (f64, f64) {
        let (x, y) = self.point_up(x, y);
        (x - self.media_left, self.media_top - y)
    }

    /// A point in SyncTeX's space, on the page as drawn.
    pub fn drawn_point(&self, x: f64, y: f64) -> (f64, f64) {
        self.point_down(x + self.media_left, self.media_top - y)
    }

    /// A point of the file's, on the page as drawn.
    pub(crate) fn point_down(&self, x: f64, y: f64) -> (f64, f64) {
        let (x, y) = (x - self.left, y - self.bottom);
        match self.turns {
            1 => (y, x),
            2 => (self.width - x, y),
            3 => (self.height - y, self.width - x),
            _ => (x, self.height - y),
        }
    }

    /// A point of the drawn page, in the file's space.
    pub(crate) fn point_up(&self, x: f64, y: f64) -> (f64, f64) {
        let (x, y) = match self.turns {
            1 => (y, x),
            2 => (self.width - x, y),
            3 => (self.width - y, self.height - x),
            _ => (x, self.height - y),
        };
        (x + self.left, y + self.bottom)
    }

    /// How far down the page as drawn a point of the file's sits, as a
    /// fraction of its height — a link's `/XYZ top`, which on a turned page
    /// is an `x`, and on a cropped one counts from the box. Without an `x`
    /// a turned page's destination is its top.
    pub(crate) fn fraction_down(&self, x: Option<f64>, y: f64) -> f64 {
        // **The height of the page as drawn**, which on a quarter-turned one
        // is the width of its box: `point_down` answers in drawn space, and
        // dividing by the box's height put a link halfway down a landscape
        // page somewhere else entirely.
        let tall = if self.turns % 2 == 1 {
            self.width
        } else {
            self.height
        };
        if tall <= 0.0 {
            return 0.0;
        }
        // Without an x, the top of the page *as drawn* — which on a turned
        // page is an edge of the file's x axis, and which edge depends on the
        // turn. `self.left` is the drawn bottom of a page turned 270°.
        let x = x.unwrap_or(match self.turns {
            3 => self.left + self.width,
            _ => self.left,
        });
        let (_, down) = self.point_down(x, y);
        down / tall
    }

    /// The same page with `quarters` more clockwise quarter turns in its
    /// `/Rotate`. The box is the unturned one, so only the turn changes.
    pub(crate) fn turned_by(self, quarters: i32) -> Space {
        Space {
            turns: (i32::from(self.turns) + quarters).rem_euclid(4) as u8,
            ..self
        }
    }

    /// How far the page as drawn is turned, clockwise, in degrees.
    pub(crate) fn turned(&self) -> f32 {
        self.turns as f32 * 90.0
    }

    /// A rectangle counted from the bottom of the page, said in this crate's.
    pub(crate) fn down(&self, rect: &PdfRect) -> Rect {
        let one = self.point_down(rect.left().value as f64, rect.bottom().value as f64);
        let other = self.point_down(rect.right().value as f64, rect.top().value as f64);
        Rect {
            left: one.0.min(other.0),
            top: one.1.min(other.1),
            width: (one.0 - other.0).abs(),
            height: (one.1 - other.1).abs(),
        }
    }

    /// Where an annotation is on the page as drawn, whether it turns with
    /// the page or not.
    pub(crate) fn drawn(&self, annotation: &PdfPageAnnotation) -> Option<Rect> {
        let bounds = annotation.bounds().ok()?;
        Some(match annotation.is_rotatable() {
            true => self.down(&bounds),
            false => self.upright_down(&bounds),
        })
    }

    /// An annotation that does not turn with its page (`NoRotate`), on the
    /// page as drawn: the specification keeps its top left corner where it
    /// is and draws it upright from there.
    fn upright_down(&self, rect: &PdfRect) -> Rect {
        let (left, top) = self.point_down(rect.left().value as f64, rect.top().value as f64);
        Rect {
            left,
            top,
            width: rect.width().value as f64,
            height: rect.height().value as f64,
        }
    }

    /// [`Space::upright_down`] the other way: the rectangle of an upright
    /// annotation whose top left corner is at `left`, `top` on the page as
    /// drawn.
    pub(crate) fn upright_up(&self, upright: &Rect) -> PdfRect {
        let (left, top) = self.point_up(upright.left, upright.top);
        PdfRect::new_from_values(
            (top - upright.height) as f32,
            left as f32,
            top as f32,
            (left + upright.width) as f32,
        )
    }

    /// A rectangle counted from the top of the page, said in pdfium's terms.
    pub(crate) fn up(&self, quad: &Rect) -> PdfRect {
        let one = self.point_up(quad.left, quad.top);
        let other = self.point_up(quad.left + quad.width, quad.top + quad.height);
        PdfRect::new_from_values(
            one.1.min(other.1) as f32,
            one.0.min(other.0) as f32,
            one.1.max(other.1) as f32,
            one.0.max(other.0) as f32,
        )
    }
}

/// The eight numbers a run is written as in the journal, in the page's own
/// PDF space counting from the bottom and in the specification's order.
///
/// This is the shape the journal in `library.toml` keeps, so that what
/// `library.rs` writes is what this reads.
pub fn flat(quads: &[Rect], height: f64) -> Vec<f64> {
    let mut out = Vec::with_capacity(quads.len() * 8);
    for quad in quads {
        let (left, right) = (quad.left, quad.left + quad.width);
        let (top, bottom) = (height - quad.top, height - quad.top - quad.height);
        out.extend_from_slice(&[left, top, right, top, left, bottom, right, bottom]);
    }
    out
}

/// The runs written by [`flat`], read back as rectangles from the page's
/// top left.
pub fn unflat(quads: &[f64], height: f64) -> Vec<Rect> {
    (quads.as_chunks::<8>().0.iter())
        .map(|q| Rect {
            left: q[0],
            top: height - q[1],
            width: q[2] - q[0],
            height: q[1] - q[5],
        })
        .collect()
}

#[cfg(test)]
mod space {
    use super::*;

    /// A destination is a fraction of the page *as drawn*, and one with no x
    /// of its own is the top of it.
    #[test]
    fn a_destination_is_a_fraction_of_the_page_as_drawn() {
        for turns in 0..4 {
            let space = Space {
                left: 36.0,
                bottom: 48.0,
                width: 540.0,
                height: 708.0,
                turns,
                media_left: 0.0,
                media_top: 792.0,
            };
            // On a turned page the file's y says nothing about how far down
            // the drawn page a point is, so a destination with no x is the
            // top of it.
            if turns % 2 == 1 {
                let top = space.fraction_down(None, 756.0);
                assert!(top.abs() < 1e-9, "{turns}: not the top of the page: {top}");
            }
            // The middle of the page as drawn, whichever axis that is.
            let middle = if turns % 2 == 1 {
                space.fraction_down(Some(36.0 + 270.0), 400.0)
            } else {
                space.fraction_down(Some(100.0), 48.0 + 354.0)
            };
            assert!(
                (middle - 0.5).abs() < 0.01,
                "{turns}: the middle of the page is at {middle}"
            );
        }
    }

    /// Up undoes down, whichever way the page is turned — and a point in the
    /// page's box lands inside the page as drawn.
    #[test]
    fn a_point_comes_back_from_every_turn() {
        for turns in 0..4 {
            let space = Space {
                left: 36.0,
                bottom: 48.0,
                width: 540.0,
                height: 708.0,
                turns,
                media_left: 0.0,
                media_top: 792.0,
            };
            let (across, down) = if turns % 2 == 1 {
                (708.0, 540.0)
            } else {
                (540.0, 708.0)
            };
            let (x, y) = space.point_down(100.0, 600.0);
            assert!(
                (0.0..=across).contains(&x) && (0.0..=down).contains(&y),
                "{turns}: {x},{y}"
            );
            let (back_x, back_y) = space.point_up(x, y);
            assert!(
                (back_x - 100.0).abs() < 1e-9 && (back_y - 600.0).abs() < 1e-9,
                "{turns}"
            );
        }
    }
}

#[cfg(test)]
mod runs {
    use super::*;

    fn run(left: f64, top: f64, width: f64, height: f64) -> Rect {
        Rect {
            left,
            top,
            width,
            height,
        }
    }

    /// Two lines whose runs overlap meet halfway through the overlap, so no
    /// part of the page is coloured twice. Two runs on one line stay as
    /// they were, and so do an underline's.
    #[test]
    fn the_runs_of_two_lines_meet_without_overlapping() {
        let met = abutting(
            Style::Highlight,
            &[run(10.0, 100.0, 200.0, 14.0), run(10.0, 110.0, 200.0, 14.0)],
        );
        assert_eq!(met[0].top, 100.0);
        assert_eq!(met[0].top + met[0].height, 112.0);
        assert_eq!(met[1].top, 112.0);
        assert_eq!(met[1].top + met[1].height, 124.0);

        let line = [run(10.0, 100.0, 50.0, 14.0), run(60.0, 101.0, 50.0, 12.0)];
        assert_eq!(abutting(Style::Highlight, &line), line.to_vec());

        let lines = [run(10.0, 100.0, 200.0, 14.0), run(10.0, 110.0, 200.0, 14.0)];
        assert_eq!(abutting(Style::Underline, &lines), lines.to_vec());
    }

    /// A line that meets two runs on the line below, as a line with a wide
    /// gap in it has, meets both at the same height, so no stripe of the
    /// page shows between the lines.
    #[test]
    fn a_line_over_two_runs_leaves_no_stripe() {
        let met = abutting(
            Style::Highlight,
            &[
                run(10.0, 100.0, 200.0, 14.0),
                run(10.0, 110.0, 90.0, 14.0),
                run(120.0, 110.0, 90.0, 14.0),
            ],
        );
        assert_eq!(met[0].top + met[0].height, 112.0);
        assert_eq!((met[1].top, met[2].top), (112.0, 112.0));
        // And two runs over one line.
        let met = abutting(
            Style::Highlight,
            &[
                run(10.0, 100.0, 90.0, 14.0),
                run(120.0, 100.0, 90.0, 14.0),
                run(10.0, 110.0, 200.0, 14.0),
            ],
        );
        assert_eq!(met[0].top + met[0].height, 112.0);
        assert_eq!(met[1].top + met[1].height, 112.0);
        assert_eq!(met[2].top, 112.0);
    }

    /// Two runs over one line that end at different heights, as runs of
    /// two sizes of type do, both end where the line below begins.
    #[test]
    fn runs_of_two_heights_over_one_line_do_not_overlap_it() {
        let met = abutting(
            Style::Highlight,
            &[
                run(10.0, 100.0, 90.0, 14.0),
                run(120.0, 100.0, 90.0, 16.0),
                run(10.0, 110.0, 200.0, 14.0),
            ],
        );
        let ends = (met[0].top + met[0].height, met[1].top + met[1].height);
        assert_eq!(ends, (met[2].top, met[2].top), "{met:?}");
    }
}

#[cfg(test)]
mod undo {
    use super::*;

    /// A copy for undo is as old as the copy, whatever the document's own
    /// date: the sweep goes by it.
    #[test]
    fn a_copy_for_undo_is_dated_when_it_is_taken() {
        let dir = std::env::temp_dir().join(format!("moonowl-undo-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let paper = dir.join("paper.pdf");
        std::fs::write(&paper, b"%PDF-1.4\n%%EOF\n").unwrap();
        let weeks = std::time::SystemTime::now() - std::time::Duration::from_secs(30 * 24 * 3600);
        std::fs::File::options()
            .write(true)
            .open(&paper)
            .unwrap()
            .set_modified(weeks)
            .unwrap();
        let at = dir.join("undo").join("1-0.pdf");
        Keeper(at.clone(), Default::default())
            .take(&paper.to_string_lossy())
            .unwrap();
        let age = std::fs::metadata(&at)
            .unwrap()
            .modified()
            .unwrap()
            .elapsed()
            .unwrap();
        assert!(age.as_secs() < 60, "the copy is {age:?} old");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod dates {
    use super::*;

    /// A zone is read as the file writes it, a missing time or zone is not
    /// invented, and what is not a date comes back as written.
    #[test]
    fn a_pdf_date_is_read_as_written() {
        let at = read_date("D:20260928210958+02'00'").unwrap();
        assert_eq!(
            at.with_timezone(&Utc).to_rfc3339(),
            "2026-09-28T19:09:58+00:00"
        );
        let west = read_date("D:20260928210958-05'30'").unwrap();
        assert_eq!(west.offset().local_minus_utc(), -(5 * 3600 + 30 * 60));
        assert!(read_date("D:20260928210958Z00'00'").is_some());
        assert_eq!(when("D:202609282109"), "28 Sep 2026, 21:09");
        assert_eq!(when("D:20260928"), "28 Sep 2026");
        assert_eq!(when("last Tuesday"), "last Tuesday");
        let shown = shown_date("D:20240101120000").unwrap();
        assert_eq!(shown.rfc3339(), "2024-01-01T12:00:00");
        assert_eq!(shown_date("D:2024"), None, "a year is not a day");
        assert_eq!(shown_date("D:20240131").unwrap().rfc3339(), "2024-01-31");
        assert_eq!(
            shown_date("D:20240131").unwrap().rfc3339(),
            shown_date("D:20240131Z").unwrap().rfc3339(),
            "a day keeps its digits whatever its zone"
        );
        let hour = shown_date("D:2024013112+01'00'").unwrap();
        assert!(hour.zoned, "an hour keeps its zone");
        assert_eq!(hour.rfc3339(), "2024-01-31T12:00:00+01:00");
        assert_eq!(
            (shown.at)
                .with_timezone(&Local)
                .format("%-d %b %Y %H:%M")
                .to_string(),
            "1 Jan 2024 12:00",
            "and shown as written"
        );
    }
}

#[cfg(test)]
mod columns {
    use super::*;
    use crate::render::Cell;

    /// Lines of characters, each `across` wide, from `left` to `right`.
    fn lines(text: &mut PageText, left: f32, right: f32, from: f32, count: usize) {
        for line in 0..count {
            let mut x = left;
            while x + 5.0 <= right {
                text.chars.push('x');
                text.boxes.push(Cell {
                    left: x,
                    top: from + line as f32 * 12.0,
                    width: 5.0,
                    height: 10.0,
                });
                x += 6.0;
            }
        }
    }

    fn rect(left: f64, top: f64, right: f64) -> Rect {
        Rect {
            left,
            top,
            width: right - left,
            height: 10.0,
        }
    }

    /// Two columns are found under a title across both, and the gutter is
    /// where the gap is. A passage in the first column is on the left; one in
    /// the title, or in the second column, is not.
    #[test]
    fn two_columns_are_found_under_a_title() {
        let mut two = PageText::default();
        lines(&mut two, 72.0, 540.0, 72.0, 3);
        lines(&mut two, 72.0, 296.0, 120.0, 50);
        lines(&mut two, 316.0, 540.0, 120.0, 50);
        let found = columns(&two).expect("two columns");
        assert_eq!(found.gutters.len(), 1, "{found:?}");
        assert!((296.0..=316.0).contains(&found.gutters[0].at), "{found:?}");
        assert!(found.on_the_left(rect(80.0, 240.0, 250.0)));
        assert!(!found.on_the_left(rect(80.0, 72.0, 250.0)), "the title");
        assert!(!found.on_the_left(rect(330.0, 240.0, 500.0)));
    }

    /// **Half of page one across the page** — title, authors, abstract —
    /// still leaves the columns under it found, and a phrase in the left half
    /// of the abstract is in no column.
    #[test]
    fn an_abstract_across_half_the_page_does_not_hide_the_gutter() {
        let mut page = PageText::default();
        lines(&mut page, 72.0, 540.0, 72.0, 30);
        lines(&mut page, 72.0, 296.0, 440.0, 25);
        lines(&mut page, 316.0, 540.0, 440.0, 25);
        let found = columns(&page).expect("two columns");
        assert!(!found.on_the_left(rect(80.0, 72.0 + 12.0 * 10.0, 200.0)));
        assert!(found.on_the_left(rect(80.0, 440.0 + 12.0 * 10.0, 200.0)));
    }

    /// **An abstract indented from both sides** is narrower than the page
    /// and crosses the gutter all the same; the columns under it are found.
    #[test]
    fn an_indented_abstract_does_not_hide_the_gutter() {
        let mut page = PageText::default();
        lines(&mut page, 120.0, 492.0, 72.0, 16);
        lines(&mut page, 72.0, 296.0, 300.0, 20);
        lines(&mut page, 316.0, 540.0, 300.0, 20);
        let found = columns(&page).expect("two columns");
        assert!(found.on_the_left(rect(80.0, 300.0 + 12.0 * 5.0, 200.0)));
        assert!(!found.on_the_left(rect(130.0, 72.0 + 12.0 * 5.0, 200.0)));
    }

    /// **A box of two columns above the page's own two** — an article's
    /// details beside its abstract — has a first column of its own, and the
    /// abstract beside it is not the page's left column.
    #[test]
    fn a_box_of_its_own_above_the_columns() {
        let mut page = PageText::default();
        lines(&mut page, 72.0, 180.0, 72.0, 14);
        lines(&mut page, 200.0, 540.0, 72.0, 14);
        lines(&mut page, 72.0, 296.0, 300.0, 25);
        lines(&mut page, 316.0, 540.0, 300.0, 25);
        let found = columns(&page).expect("columns");
        assert_eq!(found.gutters.len(), 2, "{found:?}");
        assert!(
            !found.on_the_left(rect(210.0, 72.0 + 12.0 * 5.0, 290.0)),
            "the abstract"
        );
        assert!(
            found.on_the_left(rect(80.0, 72.0 + 12.0 * 5.0, 170.0)),
            "the details"
        );
        assert!(
            found.on_the_left(rect(80.0, 300.0 + 12.0 * 5.0, 290.0)),
            "the body"
        );
    }

    /// Three columns have two gutters, and only the first column is left.
    /// Two of different widths are two columns.
    #[test]
    fn three_columns_and_uneven_ones() {
        let mut three = PageText::default();
        lines(&mut three, 72.0, 212.0, 72.0, 50);
        lines(&mut three, 226.0, 386.0, 72.0, 50);
        lines(&mut three, 400.0, 540.0, 72.0, 50);
        let found = columns(&three).expect("three columns");
        assert_eq!(found.gutters.len(), 2, "{found:?}");
        assert!(found.on_the_left(rect(80.0, 200.0, 200.0)));
        assert!(!found.on_the_left(rect(240.0, 200.0, 380.0)), "the middle");

        let mut uneven = PageText::default();
        lines(&mut uneven, 72.0, 222.0, 72.0, 50);
        lines(&mut uneven, 240.0, 540.0, 72.0, 50);
        let found = columns(&uneven).expect("uneven columns");
        assert!((222.0..=240.0).contains(&found.gutters[0].at), "{found:?}");
    }

    /// A table's rows, from `top`: a ragged first column of labels, a
    /// ragged second of names that sometimes reaches past the middle of
    /// the page, and two columns of figures.
    fn table(text: &mut PageText, top: f32, rows: usize) {
        for row in 0..rows {
            let top = top + row as f32 * 12.0;
            let label = 72.0 + 30.0 + (row * 37 % 90) as f32;
            lines(text, 72.0, label, top, 1);
            lines(text, 200.0, 260.0 + (row * 53 % 160) as f32, top, 1);
            lines(text, 440.0, 466.0, top, 1);
            lines(text, 500.0, 526.0, top, 1);
        }
    }

    /// **A table is not columns**: a comment on its first column is not on
    /// the left.
    #[test]
    fn a_table_is_not_columns() {
        let mut page = PageText::default();
        lines(&mut page, 72.0, 540.0, 72.0, 10);
        table(&mut page, 200.0, 30);
        lines(&mut page, 72.0, 540.0, 580.0, 10);
        assert_eq!(columns(&page), None);
    }

    /// **Two columns under a table across the page** are found, however
    /// few of the page's lines they are, and the table beside them is in no
    /// column.
    #[test]
    fn two_columns_under_a_table() {
        let mut page = PageText::default();
        table(&mut page, 72.0, 40);
        lines(&mut page, 72.0, 296.0, 580.0, 12);
        lines(&mut page, 316.0, 540.0, 580.0, 12);
        let found = columns(&page).expect("two columns");
        assert_eq!(found.gutters.len(), 1, "{found:?}");
        assert!(found.on_the_left(rect(80.0, 580.0 + 12.0 * 5.0, 200.0)));
        for row in 0..40 {
            let top = 72.0 + row as f64 * 12.0;
            assert!(!found.on_the_left(rect(72.0, top, 100.0)), "row {row}");
        }
    }

    /// One column is not two: not with ragged last lines, and not with words
    /// spaced as justified type spaces them.
    #[test]
    fn one_column_is_not_two() {
        let mut one = PageText::default();
        lines(&mut one, 72.0, 540.0, 72.0, 60);
        assert_eq!(columns(&one), None);

        let mut ragged = PageText::default();
        for paragraph in 0..12 {
            let top = 72.0 + paragraph as f32 * 60.0;
            lines(&mut ragged, 72.0, 540.0, top, 4);
            let end = 100.0 + (paragraph * 37 % 400) as f32;
            lines(&mut ragged, 72.0, end, top + 48.0, 1);
        }
        assert_eq!(columns(&ragged), None);

        let mut spaced = PageText::default();
        for line in 0..60 {
            let mut x = 72.0;
            while x + 5.0 <= 540.0 {
                spaced.chars.push('x');
                spaced.boxes.push(Cell {
                    left: x,
                    top: 72.0 + line as f32 * 12.0,
                    width: 5.0,
                    height: 10.0,
                });
                // A word of five, then a space that moves along the line.
                x += if (x as usize / 6 + line) % 6 == 5 {
                    12.0
                } else {
                    6.0
                };
            }
        }
        assert_eq!(columns(&spaced), None);
    }
}

#[cfg(test)]
mod fallback {
    /// The copy set aside by a fill that failed is the only good copy, and a
    /// second fill refuses rather than copying the broken document over it.
    #[test]
    fn a_copy_set_aside_is_never_written_over() {
        let dir = std::env::temp_dir().join(format!("moonowl-aside-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a directory");
        let target = dir.join("paper.pdf");
        let aside = dir.join("paper.moonowl-aside");
        std::fs::write(&target, b"broken").expect("the document");
        std::fs::write(&aside, b"the good copy").expect("the copy");
        let refused = super::fill_in_place(&target, b"new").expect_err("refused");
        assert!(refused.contains("paper.moonowl-aside"), "{refused}");
        assert_eq!(
            std::fs::read(&aside).expect("still there"),
            b"the good copy"
        );
        assert_eq!(std::fs::read(&target).expect("untouched"), b"broken");
    }
}

#[cfg(test)]
mod kept {
    /// The size of the copy is said by the copy, not asked of the disk: the
    /// undo stack is trimmed by size on the thread that draws, on every step.
    #[test]
    fn the_copy_says_how_big_it_came_out() {
        let dir = std::env::temp_dir().join(format!("moonowl-kept-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a directory");
        let paper = dir.join("paper.pdf");
        std::fs::write(&paper, vec![b'x'; 1234]).expect("the document");
        let before = super::Before(dir.join("copy.pdf"), Default::default());
        assert_eq!(before.bytes(), 0, "nothing copied yet");
        before
            .keeper()
            .take(paper.to_str().expect("a path"))
            .expect("copied");
        assert_eq!(before.bytes(), 1234);
    }
}

#[cfg(test)]
mod read_back {
    use pdfium_render::prelude::PdfiumLibraryBindingsAccessor;

    /// What pdfium saved is written only if it opens again with every page
    /// and an intact table of objects. pdfium opens a file that was cut
    /// short by rebuilding the table, so opening alone says too little.
    #[test]
    fn a_save_that_is_cut_short_or_lacks_a_page_is_refused() {
        let path = crate::fixture::prose_pdf();
        let bytes = std::fs::read(&path).unwrap();
        let mut pages = 0;
        let saved = super::saved_by_pdfium(&path, bytes, |document| {
            pages = document.pages().len() as usize;
            Ok(())
        })
        .expect("a sound save is accepted")
        .bytes;
        let _library = crate::pdfium::library();
        let bindings = crate::pdfium::pdfium().unwrap().bindings();
        let check = |bytes: &[u8], pages| super::reads_back(bindings, bytes, pages);
        assert_eq!(check(&saved, pages), Ok(()));
        assert!(check(&saved, pages + 1).is_err(), "a page is missing");
        assert!(check(&saved[..saved.len() - 200], pages).is_err(), "cut");
        assert!(check(&saved[..saved.len() / 2], pages).is_err(), "half");
        assert!(check(&[], pages).is_err(), "nothing");
    }
}

#[cfg(test)]
mod changed_meanwhile {
    /// A signed document rewritten while it was being changed is refused,
    /// even when the rewrite keeps its length and its time, as a disk that
    /// keeps times to the second or two lets it.
    #[test]
    fn a_signed_document_rewritten_meanwhile_is_refused() {
        let dir = std::env::temp_dir().join(format!("moonowl-meanwhile-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a directory");
        let path = dir.join("signed.pdf");
        std::fs::copy(crate::fixture::signed_pdf(), &path).expect("a copy");
        let path = path.to_string_lossy().into_owned();
        let refused = super::rewrite(&path, crate::objects::Update::Annotations, |bytes| {
            let when = std::fs::metadata(&path).unwrap().modified().unwrap();
            let mut other = bytes.clone();
            let middle = other.len() / 2;
            other[middle] ^= 1;
            std::fs::write(&path, &other).unwrap();
            let file = std::fs::File::options().write(true).open(&path).unwrap();
            file.set_modified(when).unwrap();
            Ok(super::Saved {
                bytes,
                signed: true,
            })
        })
        .expect_err("refused");
        assert!(refused.contains("changed by something else"), "{refused}");
    }
}
