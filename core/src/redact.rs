//! Redaction done the safe way. A black box drawn over the words leaves
//! the words in the file, under the box, which is how most redactions
//! fail. Here each page with an area to black out is drawn as a picture
//! with the areas filled in black, and the picture takes the place of
//! everything the page drew. The page's own words outside the areas are
//! then written back over the picture as text that is not drawn, as
//! "Recognise text…" writes the words it finds (`crate::ocr`), so the page
//! can still be searched and copied from.
//!
//! The result is always a new file, written whole: an incremental update
//! would keep the page as it was in the earlier version. Annotations in an
//! area are taken out, and a form field in one is refused. The pages lose
//! their thumbnails, and the document its structure tree, which can quote
//! the words taken out (`objects::Work::redacted`). What is not on a page,
//! such as the document's details and its headings, is left as it is.

use crate::ocr::Word;
use crate::render::Rect;
use pdfium_render::prelude::{PdfiumLibraryBindingsAccessor, FS_RECTF};

/// The resolution a redacted page is drawn at.
const DPI: f64 = 300.0;

/// The most pixels a redacted page is drawn at, so that a poster is not
/// billions of them.
const MOST_PIXELS: f64 = 12_000_000.0;

/// Said when the file is not the one the areas were drawn on.
const CHANGED: &str = "The document changed on disk, so no copy was saved. \
     Check the areas and save again.";

/// How many pages are redacted before the copy is saved and read again.
/// pdfium holds a page's picture whole until it saves, about 25MB for a
/// page of A4 at [`DPI`], and compresses it when it saves.
// ponytail: each round saves the whole copy again, so redacting every page
// of a long book writes it pages/8 times; keep the pictures compressed as
// they are made if that is ever slow.
const AT_ONCE: usize = 8;

/// The `/Subtype` pdfium gives a form field's widget.
const WIDGET: i32 = 20;

/// A copy of the document at `from` written to `to`, with each area in
/// `areas` blacked out: a page (one-based) and a box on it in the page's
/// own points, from the top left of the page as it is drawn. `read` is the
/// stamp of the file the areas were drawn on, and a file that has changed
/// since is refused. Answers how many pages were redacted, and whether
/// text that was not drawn on them, such as a scan's recognised text, was
/// left out. `to` is never written over.
pub fn copy(
    from: &str,
    read: Option<crate::render::Stamp>,
    areas: &[(usize, Rect)],
    to: &str,
) -> Result<(usize, bool), String> {
    let bytes = std::fs::read(from).map_err(|e| format!("{from}: {e}"))?;
    // The areas are where the reader drew them on the pages as they were,
    // and lopdf reads the file again for what its redacted pages drew.
    if crate::render::stamp_of(from) != read {
        return Err(CHANGED.into());
    }
    let name = crate::store::file_name(from);
    let mut pages: Vec<usize> = areas.iter().map(|(page, _)| *page).collect();
    pages.sort_unstable();
    pages.dedup();
    let on = |page: usize| -> Vec<Rect> {
        (areas.iter())
            .filter(|(on, _)| *on == page)
            .map(|(_, rect)| *rect)
            .collect()
    };

    let pdfium = crate::pdfium::pdfium()?;
    let held = crate::pdfium::library();
    let mut copy = pdfium
        .load_pdf_from_byte_vec(bytes, None)
        .map_err(|e| format!("{name} could not be read: {e}"))?;
    let count = copy.pages().len() as usize;
    if let Some(index) = crate::pdfium::mistyped(&copy) {
        drop(copy);
        return Err(crate::pdfium::mistyped_refusal(index));
    }
    drop(held);
    // Closing the document is a call into pdfium too, so a copy given up on
    // is closed under the lock.
    let close = |copy| {
        let _held = crate::pdfium::library();
        drop(copy);
    };
    let mut kept: Vec<(usize, Vec<Word>)> = Vec::new();
    let mut hidden = false;
    for (at, &page) in pages.iter().enumerate() {
        if at > 0 && at % AT_ONCE == 0 {
            let _held = crate::pdfium::library();
            let saved = copy.save_to_bytes();
            drop(copy);
            let saved = saved.map_err(|e| format!("the document could not be saved: {e}"))?;
            copy = pdfium
                .load_pdf_from_byte_vec(saved, None)
                .map_err(|e| format!("the redacted copy could not be read again: {e}"))?;
        }
        let held = crate::pdfium::library_when_free();
        let blacked = black_out(&mut copy, page, &on(page));
        drop(held);
        let (words, left_out) = match blacked {
            Ok(blacked) => blacked,
            Err(refused) => {
                close(copy);
                return Err(refused);
            }
        };
        kept.push((page - 1, words));
        hidden |= left_out;
    }
    // The words go back in through the writer "Recognise text…" uses,
    // which takes pdfium's lock itself.
    if let Err(refused) = crate::ocr::put_words(&mut copy, &kept) {
        close(copy);
        return Err(refused);
    }
    let held = crate::pdfium::library();
    let saved = copy.save_to_bytes();
    drop(copy);
    drop(held);
    let saved = saved.map_err(|e| format!("the document could not be saved: {e}"))?;

    // **Nothing that was on a page may stay in the file**: pdfium's save
    // keeps what the pages no longer use, so the copy is only written if
    // lopdf has taken that out.
    let work = crate::objects::Work {
        redacted: Some(crate::objects::Redacted {
            pages: pages.iter().map(|page| page - 1).collect(),
            count,
            from: from.into(),
            read,
        }),
        untag: true,
        unrights: true,
        ..Default::default()
    };
    let unsafe_copy = "The redacted copy could not be made safely, so it was not saved.";
    let (bytes, done) = crate::objects::rework(saved, &work).map_err(|_| unsafe_copy)?;
    if let Some(refused) = done.refused {
        return Err(format!("{refused} No copy was saved."));
    }
    check(&bytes, areas)?;
    crate::config::atomic_write_new(std::path::Path::new(to), &bytes)?;
    Ok((pages.len(), hidden))
}

/// Page `page` (one-based) of `document` drawn as a picture with `areas`
/// filled in black, in place of everything it drew, and without the
/// annotations in the areas. Answers the page's words outside the areas,
/// to be written back as text that is not drawn, and whether text that
/// was not drawn was left out.
fn black_out(
    document: &mut pdfium_render::prelude::PdfDocument<'static>,
    page: usize,
    areas: &[Rect],
) -> Result<(Vec<Word>, bool), String> {
    let failed = |e: &dyn std::fmt::Display| format!("Page {page} could not be redacted: {e}");
    let page_ref = (document.pages().get(page as i32 - 1)).map_err(|e| failed(&e))?;
    let space = crate::markup::Space::of(&page_ref);
    let (across, down) = (
        page_ref.width().value as f64,
        page_ref.height().value as f64,
    );
    if across <= 0.0 || down <= 0.0 {
        return Err(failed(&"it has no size"));
    }
    let words = words_outside(&characters(&page_ref), areas, (across, down));

    let bindings = page_ref.bindings();
    let handle = bindings.get_handle_from_page(&page_ref);
    let into = bindings.get_handle_from_document(document);
    // The areas in the file's space, for the annotations.
    let raised: Vec<(f64, f64, f64, f64)> = (areas.iter())
        .map(|area| {
            let (x0, y0) = space.point_up(area.left, area.top);
            let (x1, y1) = space.point_up(area.left + area.width, area.top + area.height);
            (x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1))
        })
        .collect();
    let scale = (DPI / 72.0).min((MOST_PIXELS / (across * down)).sqrt());
    let (wide, high) = (
        (across * scale).round().max(1.0) as i32,
        (down * scale).round().max(1.0) as i32,
    );
    unsafe {
        // Annotations in an area go, from the last, so the places of those
        // still to look at do not move. A form field's value is kept in
        // the form as well as on the page, so one in an area is refused.
        let count = bindings.FPDFPage_GetAnnotCount(handle);
        for at in (0..count).rev() {
            let annotation = bindings.FPDFPage_GetAnnot(handle, at);
            if annotation.is_null() {
                continue;
            }
            let mut rect = FS_RECTF {
                left: 0.0,
                top: 0.0,
                right: 0.0,
                bottom: 0.0,
            };
            let read = bindings.is_true(bindings.FPDFAnnot_GetRect(annotation, &mut rect));
            let widget = bindings.FPDFAnnot_GetSubtype(annotation) == WIDGET;
            bindings.FPDFPage_CloseAnnot(annotation);
            let (l, r) = (
                rect.left.min(rect.right) as f64,
                rect.left.max(rect.right) as f64,
            );
            let (b, t) = (
                rect.bottom.min(rect.top) as f64,
                rect.bottom.max(rect.top) as f64,
            );
            let meets =
                |(x0, y0, x1, y1): &(f64, f64, f64, f64)| l < *x1 && r > *x0 && b < *y1 && t > *y0;
            if !read || !raised.iter().any(meets) {
                continue;
            }
            if widget {
                return Err(format!(
                    "A form field on page {page} is in an area to black out, and form fields cannot be redacted yet. No copy was saved."
                ));
            }
            if !bindings.is_true(bindings.FPDFPage_RemoveAnnot(handle, at)) {
                return Err(failed(&"an annotation could not be taken out"));
            }
        }

        // The page drawn without its annotations, which stay what they are.
        let bitmap = bindings.FPDFBitmap_Create(wide, high, 0);
        if bitmap.is_null() {
            return Err(failed(&"there was no memory to draw it"));
        }
        bindings.FPDFBitmap_FillRect(bitmap, 0, 0, wide, high, 0xFFFF_FFFF);
        bindings.FPDF_RenderPageBitmap(bitmap, handle, 0, 0, wide, high, 0, 0);
        for area in areas {
            let left = (area.left * scale).floor().max(0.0) as i32;
            let top = (area.top * scale).floor().max(0.0) as i32;
            let right = ((area.left + area.width) * scale).ceil().min(wide as f64) as i32;
            let bottom = ((area.top + area.height) * scale).ceil().min(high as f64) as i32;
            if right > left && bottom > top {
                bindings.FPDFBitmap_FillRect(
                    bitmap,
                    left,
                    top,
                    right - left,
                    bottom - top,
                    0xFF00_0000,
                );
            }
        }

        // Everything the page drew goes, and the picture takes its place.
        for at in (0..bindings.FPDFPage_CountObjects(handle)).rev() {
            let object = bindings.FPDFPage_GetObject(handle, at);
            if bindings.is_true(bindings.FPDFPage_RemoveObject(handle, object)) {
                bindings.FPDFPageObj_Destroy(object);
            }
        }
        let picture = bindings.FPDFPageObj_NewImageObj(into);
        let set = !picture.is_null()
            && bindings.is_true(bindings.FPDFImageObj_SetBitmap(
                std::ptr::null_mut(),
                0,
                picture,
                bitmap,
            ));
        bindings.FPDFBitmap_Destroy(bitmap);
        if !set {
            return Err(failed(&"the picture of it could not be made"));
        }
        // The picture's bottom left on the drawn page's, its width along
        // the drawn bottom, and its height up the drawn left side.
        let origin = space.point_up(0.0, down);
        let (x, y) = (space.point_up(across, down), space.point_up(0.0, 0.0));
        bindings.FPDFPageObj_Transform(
            picture,
            x.0 - origin.0,
            x.1 - origin.1,
            y.0 - origin.0,
            y.1 - origin.1,
            origin.0,
            origin.1,
        );
        bindings.FPDFPage_InsertObject(handle, picture);
        if bindings.FPDFPage_CountObjects(handle) != 1
            || !bindings.is_true(bindings.FPDFPage_GenerateContent(handle))
        {
            return Err(failed(&"its content could not be written"));
        }
    }
    Ok(words)
}

/// A character of a page's text, as redaction weighs it.
struct Character {
    value: char,
    /// Its box on the page as drawn, which may have no size.
    at: Rect,
    /// Where it begins on the page as drawn, if pdfium says.
    origin: Option<(f64, f64)>,
    /// Whether it is drawn: not when it is, for example, a scan's
    /// recognised text.
    drawn: bool,
}

impl Character {
    /// Whether it lies in `area`: its middle, or where it begins if it has
    /// no size.
    fn in_area(&self, area: &Rect) -> bool {
        let inside = |(x, y): (f64, f64)| {
            x > area.left
                && x < area.left + area.width
                && y > area.top
                && y < area.top + area.height
        };
        match self.sized() {
            true => inside((
                self.at.left + self.at.width / 2.0,
                self.at.top + self.at.height / 2.0,
            )),
            false => self.origin.is_none_or(inside),
        }
    }

    fn sized(&self) -> bool {
        self.at.width > 0.0 && self.at.height > 0.0
    }
}

/// The characters of `page`'s text. The same as `pdfium::read_text`, with
/// where each begins and whether it is drawn.
fn characters(page: &pdfium_render::prelude::PdfPage) -> Vec<Character> {
    use pdfium_render::prelude::PdfPageTextRenderMode::{Invisible, InvisibleClipping};
    let space = crate::markup::Space::of(page);
    let Ok(text) = page.text() else {
        return Vec::new();
    };
    let none = Rect {
        left: 0.0,
        top: 0.0,
        width: 0.0,
        height: 0.0,
    };
    (text.chars().iter())
        .filter_map(|character| {
            let value = character.unicode_char()?;
            let at = (character.loose_bounds()).map_or(none, |rect| space.down(&rect));
            let origin = (character.origin().ok())
                .map(|(x, y)| space.point_down(x.value as f64, y.value as f64));
            let drawn = !matches!(
                character.render_mode(),
                Ok(Invisible | InvisibleClipping) | Err(_)
            );
            Some(Character {
                value,
                at,
                origin,
                drawn,
            })
        })
        .collect()
}

/// The words of a page's text that are drawn and wholly outside `areas`
/// on the page, each with its box as fractions of the page, `size` being
/// the page's as drawn. Answers too whether a word was left out because it
/// was not drawn: text that is not drawn, such as a scan's recognised
/// text, may be offset from the picture and say what an area covers.
fn words_outside(text: &[Character], areas: &[Rect], size: (f64, f64)) -> (Vec<Word>, bool) {
    let meets = |glyph: &Rect| {
        areas.iter().any(|area| {
            glyph.left < area.left + area.width
                && glyph.left + glyph.width > area.left
                && glyph.top < area.top + area.height
                && glyph.top + glyph.height > area.top
        })
    };
    // What the crop box hides is not in the picture of the page.
    let on_page = |glyph: &Rect| {
        glyph.left >= 0.0
            && glyph.top >= 0.0
            && glyph.left + glyph.width <= size.0
            && glyph.top + glyph.height <= size.1
    };
    let mut words = Vec::new();
    let mut hidden = false;
    let mut word = String::new();
    let mut bounds: Option<Rect> = None;
    let mut covered = false;
    let mut end = |word: &mut String, bounds: &mut Option<Rect>, covered: &mut bool| {
        if let (false, Some(at)) = (*covered, *bounds) {
            if !word.is_empty() {
                words.push(Word {
                    text: std::mem::take(word),
                    at: Rect {
                        left: at.left / size.0,
                        top: at.top / size.1,
                        width: at.width / size.0,
                        height: at.height / size.1,
                    },
                });
            }
        }
        word.clear();
        *bounds = None;
        *covered = false;
    };
    for character in text {
        if crate::select::blank(character.value) {
            end(&mut word, &mut bounds, &mut covered);
            continue;
        }
        let glyph = character.at;
        hidden |= !character.drawn;
        covered |= !character.drawn;
        if character.sized() {
            covered |= meets(&glyph) || !on_page(&glyph);
            bounds = Some(match bounds {
                None => glyph,
                Some(was) => {
                    let (left, top) = (was.left.min(glyph.left), was.top.min(glyph.top));
                    Rect {
                        left,
                        top,
                        width: (was.left + was.width).max(glyph.left + glyph.width) - left,
                        height: (was.top + was.height).max(glyph.top + glyph.height) - top,
                    }
                }
            });
        } else {
            // A character with no size is placed by where it begins.
            covered |= match character.origin {
                Some((x, y)) => {
                    !on_page(&Rect {
                        left: x,
                        top: y,
                        width: 0.0,
                        height: 0.0,
                    }) || areas.iter().any(|area| character.in_area(area))
                }
                None => true,
            };
        }
        word.push(character.value);
    }
    end(&mut word, &mut bounds, &mut covered);
    (words, hidden)
}

/// The copy read back: no character of any page lies in an area. The words
/// written back are the page's own, outside the areas, so one found inside
/// one means the copy is not what it should be.
fn check(bytes: &[u8], areas: &[(usize, Rect)]) -> Result<(), String> {
    let failed = || "The redacted copy did not read back as it should, so it was not saved.";
    let _held = crate::pdfium::library();
    let document = crate::pdfium::pdfium()?
        .load_pdf_from_byte_slice(bytes, None)
        .map_err(|_| failed())?;
    for (page, area) in areas {
        let page = document
            .pages()
            .get(*page as i32 - 1)
            .map_err(|_| failed())?;
        let mut characters = characters(&page).into_iter();
        if characters.any(|c| !crate::select::blank(c.value) && c.in_area(area)) {
            return Err(failed().into());
        }
    }
    Ok(())
}
