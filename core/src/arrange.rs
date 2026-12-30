//! Page edits: removing pages, turning them in the file, moving them, putting
//! another file's pages in, and writing pages of several files into a new
//! file. `plans/page-edits.md` is the plan these follow.
//!
//! An edit of the open document goes through `markup::rewrite`, as a
//! highlight does, and is written into the document itself. Every edit says
//! where each old page went ([`Moved`]), because the reader's place, their
//! bookmarks, their way back and the pages' spaces all have to follow the
//! pages.
//!
//! pdfium cannot write the outline or `/PageLabels`, so `outline.rs` and
//! `labels.rs` write them through lopdf, after pdfium has saved.

use crate::objects::Update;
use crate::render::{Cell, PageText, Pin};
use pdfium_render::prelude::{
    PdfDocument, PdfDocumentMetadataTagType, PdfPageAnnotation, PdfPageObjectsCommon,
    PdfPageRenderRotation, PdfiumError, PdfiumInternalError, PdfiumLibraryBindingsAccessor,
    FPDF_FILEWRITE, FS_RECTF,
};

/// More pages than this removed at once from the document are asked about
/// first.
pub const ASK_BEYOND: usize = 5;

/// A page edit on the open document. Every page here is one-based.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Edit {
    /// The pages from this page on numbered as this first label begins, up
    /// to the next page the document starts a new numbering on. The number
    /// is what the first page is shown as when the document gives no labels
    /// and Moonowl reads the numbers printed on its pages, so that the pages
    /// before keep them.
    Number(usize, String, Option<usize>),
    /// The document made into these pages, in this order: what the page
    /// organiser saves. A page of the document that is not here is removed.
    Arrange(Vec<Sheet>),
}

/// A page of an arrangement.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Sheet {
    /// The file the page comes from, or `None` for the document itself.
    pub from: Option<String>,
    /// Which page of that file, one-based.
    pub page: usize,
    /// How many clockwise quarter turns are added to the turn it has.
    pub turn: i32,
}

/// What a page edit did beyond moving pages, for the notice to say.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Wrote {
    /// Pages put in from another file had links between them, which could
    /// not be written again, because lopdf does not read the document.
    pub links_lost: bool,
    /// A link on a page put in from another file led to a page of that
    /// file that did not come along, and leads nowhere now.
    pub links_left_behind: bool,
    /// The form fields on pages put in from another file could not be
    /// brought along, and what was filled in is not shown.
    pub fields_lost: bool,
    /// How many headings that led to removed pages were taken out of the
    /// document, with the links and named destinations that led there. None
    /// are for a document lopdf does not read (`objects::rework`); those
    /// headings lead nowhere instead.
    pub forgot: usize,
    /// Every page kept its label. Not so for a document lopdf does not
    /// read, whose labels stay with the places.
    pub labels_kept: bool,
}

/// Number the pages of the document at `path` from `page` (one-based) on
/// as `typed` begins, and write it back. pdfium has no part in it.
fn number(path: &str, page: usize, typed: &str, printed: Option<usize>) -> Result<(), String> {
    let work = crate::objects::Work {
        number: Some((page, typed.to_string(), printed)),
        ..Default::default()
    };
    crate::markup::rewrite(path, Update::Other, |bytes| {
        match crate::objects::rework(bytes, &work) {
            Ok((
                _,
                crate::objects::Done {
                    refused: Some(refused),
                    ..
                },
            )) => Err(refused),
            Ok((bytes, done)) => Ok(crate::markup::Saved {
                bytes,
                signed: done.signed,
            }),
            Err(refused) => Err(match refused.why {
                crate::objects::Why::TooLarge => format!(
                    "The pages of this document cannot be numbered: {}",
                    crate::objects::TOO_LARGE
                ),
                crate::objects::Why::Stopped => format!(
                    "The pages of this document could not be numbered: {}",
                    crate::objects::STOPPED
                ),
                crate::objects::Why::Unreadable => NOT_NUMBERED.into(),
            }),
        }
    })
}

/// Said when lopdf does not read a document whose pages are to be numbered.
const NOT_NUMBERED: &str = "The pages of this document cannot be numbered here: \
     its file is written in a way that cannot be changed safely.";

/// Where each page of the document before an edit is after it, by zero-based
/// index: `None` for a page that was removed.
#[derive(Clone, Debug, PartialEq)]
pub struct Moved(pub Vec<Option<usize>>);

impl Moved {
    /// Where one-based `page` went, one-based, or `None` if it was removed.
    pub fn page(&self, page: usize) -> Option<usize> {
        let to = *self.0.get(page.checked_sub(1)?)?;
        to.map(|index| index + 1)
    }

    /// Where a reader on one-based `page` lands: the page itself, or for a
    /// removed page the first page after it that is still there, or the last
    /// page that is.
    pub fn landing(&self, page: usize) -> usize {
        let from = page.saturating_sub(1).min(self.0.len().saturating_sub(1));
        let after = self.0.iter().skip(from).flatten().next();
        let before = self.0.iter().take(from).flatten().next_back();
        after.or(before).map_or(1, |index| index + 1)
    }

    /// The way back: where each page of the document after the edit was
    /// before it. `after` is the number of pages after the edit. A page
    /// that came in from another file was nowhere.
    pub fn inverse(&self, after: usize) -> Moved {
        let mut back = vec![None; after];
        for (from, to) in self.0.iter().enumerate() {
            if let Some(to) = to.filter(|&to| to < after) {
                back[to] = Some(from);
            }
        }
        Moved(back)
    }
}

impl Edit {
    /// Where every page went, for a document of `before` pages.
    pub fn moved(&self, before: usize) -> Moved {
        Moved(match self {
            Edit::Number(..) => (0..before).map(Some).collect(),
            Edit::Arrange(sheets) => {
                let mut map = vec![None; before];
                for (at, sheet) in sheets.iter().enumerate() {
                    if sheet.from.is_none() {
                        if let Some(slot) = map.get_mut(sheet.page.wrapping_sub(1)) {
                            slot.get_or_insert(at);
                        }
                    }
                }
                map
            }
        })
    }

    /// Whether the edit would leave every page where it is, in a document of
    /// `count` pages: the same pages in the same order, none turned.
    pub fn moves_nothing(&self, count: usize) -> bool {
        let Edit::Arrange(sheets) = self else {
            return false;
        };
        sheets.len() == count
            && (sheets.iter().enumerate()).all(|(at, sheet)| {
                sheet.from.is_none() && sheet.page == at + 1 && sheet.turn % 4 == 0
            })
    }

    /// The pages' spaces as they are after the edit, from what was known of
    /// them before. A page that came in from another file is not known yet.
    pub fn spaces(
        &self,
        old: &[Option<crate::markup::Space>],
        after: usize,
    ) -> Vec<Option<crate::markup::Space>> {
        let moved = self.moved(old.len());
        let mut new = vec![None; after];
        for (index, space) in old.iter().enumerate() {
            let Some(to) = moved.0[index].filter(|&to| to < after) else {
                continue;
            };
            new[to] = match (self, space) {
                (Edit::Arrange(sheets), Some(space)) => {
                    Some(space.turned_by(sheets.get(to).map_or(0, |sheet| sheet.turn)))
                }
                _ => *space,
            };
        }
        new
    }

    /// Write the edit: read the document at `path`, change it, and write it
    /// back. After pdfium has saved, every page keeps its label
    /// (`labels::follow`), and a removal takes out what led to the removed
    /// pages (`outline::forget_gone`).
    pub fn write(&self, path: &str) -> Result<Wrote, String> {
        self.write_drafted(path, &[])
    }

    /// [`Edit::write`], from other files that are still those of `drafted`.
    pub fn write_drafted(&self, path: &str, drafted: &Drafted) -> Result<Wrote, String> {
        let wrote = std::cell::Cell::new(Wrote::default());
        // The number of pages before the edit, and the links between pages
        // put in from another file, with the headings of those pages.
        let had = std::cell::Cell::new(0);
        let links = std::cell::RefCell::new(Vec::new());
        let headings = std::cell::RefCell::new(Vec::new());
        let forms = std::cell::RefCell::new(Vec::new());
        let behind = std::cell::Cell::new(false);
        // `forget` is whether to look for what led to removed pages.
        // The pages are put in order by lopdf, or by pdfium where lopdf
        // cannot read the file.
        let rework = |bytes, forget: bool, order: Vec<usize>| {
            let moves = order.iter().enumerate().any(|(at, &page)| at != page);
            let work = crate::objects::Work {
                order: if moves { order.clone() } else { Vec::new() },
                // Only the pages that came in: the document's own pages are
                // as they always were, and a wrong decision about one would
                // be written into the reader's file.
                slim: match self {
                    Edit::Arrange(sheets) => (sheets.iter().enumerate())
                        .filter(|(_, sheet)| sheet.from.is_some())
                        .map(|(at, _)| at)
                        .collect(),
                    Edit::Number(..) => Vec::new(),
                },
                // Pages put in from the document itself find their names
                // in it.
                unnamed: match self {
                    Edit::Arrange(sheets) => (sheets.iter().enumerate())
                        .filter(|(_, sheet)| {
                            sheet
                                .from
                                .as_deref()
                                .is_some_and(|from| !same_file(from, path))
                        })
                        .map(|(at, _)| at)
                        .collect(),
                    Edit::Number(..) => Vec::new(),
                },
                follow: Some((self.clone(), had.get())),
                forget,
                relink: links.borrow().clone(),
                headings: headings.borrow().clone(),
                forms: forms.borrow().clone(),
                ..Default::default()
            };
            let reworked = crate::objects::rework(bytes, &work);
            wrote.set(Wrote {
                forgot: reworked.as_ref().map_or(0, |(_, done)| done.forgot),
                labels_kept: reworked.is_ok(),
                // Where lopdf could not do its part, a link on a page from
                // another file may lead to a page of this one by name.
                links_lost: match &reworked {
                    Ok((_, done)) => done.links_lost,
                    Err(_) => !links.borrow().is_empty() || !work.unnamed.is_empty(),
                },
                links_left_behind: behind.get(),
                fields_lost: match &reworked {
                    Ok((_, done)) => done.fields_lost,
                    Err(_) => !forms.borrow().is_empty(),
                },
            });
            // A document whose pages lopdf could not put in order comes
            // back as it was (`objects::rework`). pdfium could put them in
            // order, but a page it moves loses the fonts and pictures it
            // takes from its branch of the page tree, so nothing is saved.
            match reworked {
                Ok((bytes, _)) => Ok::<_, String>(bytes),
                Err(refused) if moves => Err(match refused.why {
                    crate::objects::Why::Stopped => {
                        "Putting the pages in their new order took too long or stopped \
                         partway, so nothing was saved."
                    }
                    crate::objects::Why::TooLarge => {
                        "The document is too large to put its pages in a new order here, \
                         so nothing was saved."
                    }
                    crate::objects::Why::Unreadable => {
                        "The pages could not be put in their new order, so nothing was saved."
                    }
                }
                .into()),
                Err(refused) => Ok(refused.bytes),
            }
        };
        match self {
            Edit::Number(page, typed, printed) => number(path, *page, typed, *printed)?,
            // The other files are read before pdfium's lock is taken, so that
            // pages go on being drawn while they are read. pdfium-render
            // keeps a document's handle to itself, so the pages are put in
            // order by a second pass over the bytes.
            Edit::Arrange(sheets) => {
                let others = read_others(sheets, drafted)?;
                crate::markup::rewrite(path, Update::Other, |bytes| {
                    let order = std::cell::RefCell::new(Vec::new());
                    let sources = std::cell::RefCell::new(Vec::new());
                    let saved = crate::markup::saved_by_pdfium(path, bytes, |document| {
                        had.set(document.pages().len() as usize);
                        let arranged = arrange_in(document, sheets, others)?;
                        *order.borrow_mut() = arranged.order;
                        *links.borrow_mut() = arranged.links;
                        *headings.borrow_mut() = arranged.headings;
                        *forms.borrow_mut() = arranged.forms;
                        behind.set(arranged.behind);
                        *sources.borrow_mut() = arranged.sources;
                        Ok(())
                    });
                    // Closing them is a call into pdfium.
                    let held = crate::pdfium::library();
                    drop(sources);
                    drop(held);
                    let mut saved = saved?;
                    let removed = (1..=had.get()).any(|page| {
                        !(sheets.iter()).any(|sheet| sheet.from.is_none() && sheet.page == page)
                    });
                    let bytes = std::mem::take(&mut saved.bytes);
                    Ok(crate::markup::Saved {
                        bytes: rework(bytes, removed, order.take())?,
                        ..saved
                    })
                })?
            }
        }
        Ok(wrote.get())
    }
}

/// Whether two paths name the same file.
fn same_file(one: &str, other: &str) -> bool {
    let real = |path: &str| std::fs::canonicalize(path).unwrap_or_else(|_| path.into());
    one == other || real(one) == real(other)
}

/// Page `page` (one-based) of `document` turned by this many clockwise
/// quarter turns, added to the turn it has.
fn turn(document: &PdfDocument<'static>, page: usize, quarters: i32) -> Result<(), String> {
    let mut turned = page_of(document, page)?;
    let now = match turned.rotation() {
        Ok(PdfPageRenderRotation::Degrees90) => 1,
        Ok(PdfPageRenderRotation::Degrees180) => 2,
        Ok(PdfPageRenderRotation::Degrees270) => 3,
        _ => 0,
    };
    turned.set_rotation(match (now + quarters).rem_euclid(4) {
        1 => PdfPageRenderRotation::Degrees90,
        2 => PdfPageRenderRotation::Degrees180,
        3 => PdfPageRenderRotation::Degrees270,
        _ => PdfPageRenderRotation::None,
    });
    Ok(())
}

/// Every other file the sheets take pages from, read whole, in the order
/// they are first used. A file that is not as `drafted` has it is refused.
fn read_others(sheets: &[Sheet], drafted: &Drafted) -> Result<Vec<(String, Source)>, String> {
    let mut paths: Vec<&String> = Vec::new();
    for path in sheets.iter().filter_map(|sheet| sheet.from.as_ref()) {
        if !paths.contains(&path) {
            paths.push(path);
        }
    }
    // One wait for all of them, not one per file.
    let whole = crate::watch::all_whole(
        &paths
            .iter()
            .map(|path| std::path::Path::new(path.as_str()))
            .collect::<Vec<_>>(),
    );
    (paths.into_iter().zip(whole))
        .map(|(path, whole)| {
            let source = read_whole_as(path, whole)?;
            unchanged(drafted, path)?;
            Ok((path.clone(), source))
        })
        .collect()
}

/// Whether the file at `path` is still as `drafted` has it. It is asked
/// after the file is read, so that the pages read are those the draft was
/// made from.
fn unchanged(drafted: &Drafted, path: &str) -> Result<(), String> {
    match drafted.iter().find(|(file, _)| file == path) {
        Some((_, Some(stamp))) if crate::render::stamp_of(path) != Some(*stamp) => Err(format!(
            "{} changed on disk after the pages were arranged, so nothing was saved.",
            crate::store::file_name(path)
        )),
        _ => Ok(()),
    }
}

/// What [`arrange_in`] leaves to be done once pdfium has saved.
struct Arranged {
    /// Where each sheet's page is now, for `put_in_order`.
    order: Vec<usize>,
    /// The links between copied pages.
    links: Vec<crate::outline::Relink>,
    /// The headings of the copied pages.
    headings: Vec<crate::outline::Entry>,
    /// The pages copied from files with a form.
    forms: Vec<crate::forms::Copied>,
    /// Whether a copied link led to a page that did not come along.
    behind: bool,
    /// The other files, to be closed once the document is saved and not
    /// before. pdfium leaves the `/Parent` of a copied annotation pointing
    /// into the file it came from, and follows it as it saves.
    sources: Vec<PdfDocument<'static>>,
}

/// The pages of every file in `others` that `sheets` use, copied in at the
/// end of `document`, one import call per file; every sheet turned as it
/// says; and every page of the document no sheet uses taken out.
fn arrange_in(
    document: &mut PdfDocument<'static>,
    sheets: &[Sheet],
    others: Vec<(String, Source)>,
) -> Result<Arranged, String> {
    if sheets.is_empty() {
        return Err("A document needs at least one page.".into());
    }
    let count = document.pages().len() as usize;
    let mut used = std::collections::BTreeSet::new();
    let mut at = vec![0; sheets.len()];
    for (index, sheet) in sheets.iter().enumerate() {
        if sheet.from.is_none() {
            if sheet.page == 0 || sheet.page > count {
                return Err(format!("There is no page {} in this document.", sheet.page));
            }
            if !used.insert(sheet.page - 1) {
                return Err("A page of the document can be in it only once.".into());
            }
            at[index] = sheet.page - 1;
        }
    }
    let pdfium = crate::pdfium::pdfium()?;
    let (mut links, mut headings, mut behind) = (Vec::new(), Vec::new(), false);
    let mut sources = Vec::new();
    let mut forms = Vec::new();
    for (path, source) in others {
        let read = crate::render::stamp_of(&path);
        let source = load_source(pdfium, &path, source, None)?;
        let mine: Vec<usize> = (0..sheets.len())
            .filter(|&index| sheets[index].from.as_deref() == Some(path.as_str()))
            .collect();
        let start = document.pages().len() as usize;
        let listed: Vec<String> = mine.iter().map(|&i| sheets[i].page.to_string()).collect();
        document
            .pages_mut()
            .copy_pages_from_document(&source, &listed.join(","), start as i32)
            .map_err(|e| {
                format!(
                    "the pages of {} could not be put in: {e}",
                    crate::store::file_name(&path)
                )
            })?;
        for (copied, &index) in mine.iter().enumerate() {
            at[index] = start + copied;
            // pdfium copies a page's turn and CropBox only where the other
            // file gives one, and a page without them takes this document's
            // from the branch of the page tree it is put under.
            let turn = page_of(&source, sheets[index].page)?
                .rotation()
                .unwrap_or(PdfPageRenderRotation::None);
            let mut page = page_of(document, start + copied + 1)?;
            page.set_rotation(turn);
            if page.boundaries().crop().is_err() {
                if let Ok(media) = page.boundaries().media() {
                    let _ = page.boundaries_mut().set_crop(media.bounds);
                }
            }
        }
        let copies = |index: usize| {
            let page = index + 1;
            (mine.iter().copied())
                .filter(|&i| sheets[i].page == page)
                .collect()
        };
        let (kept, unkept) = links_kept(&source, copies);
        links.extend(kept);
        behind |= unkept;
        if has_form(&source) {
            forms.push(crate::forms::Copied {
                from: path.clone(),
                password: None,
                read,
                pages: mine.iter().map(|&i| (sheets[i].page - 1, i)).collect(),
            });
        }
        let place = |page: usize| mine.iter().copied().find(|&i| sheets[i].page == page);
        let (read, _) = crate::pdfium::read_outline(&source);
        headings.extend(crate::outline::entries(&read, place));
        sources.push(source);
    }
    for (index, sheet) in sheets.iter().enumerate() {
        if sheet.turn.rem_euclid(4) != 0 {
            turn(document, at[index] + 1, sheet.turn)?;
        }
    }
    // From the end, so that taking one out moves none still to come.
    let gone: Vec<usize> = (0..count).filter(|index| !used.contains(index)).collect();
    for &index in gone.iter().rev() {
        page_of(document, index + 1)?
            .delete()
            .map_err(|e| format!("page {} could not be removed: {e}", index + 1))?;
    }
    let order = (at.iter())
        .map(|&index| index - gone.iter().filter(|&&g| g < index).count())
        .collect();
    Ok(Arranged {
        order,
        links,
        headings: crate::outline::in_page_order(headings),
        forms,
        behind,
        sources,
    })
}

/// Whether `document` has a form.
fn has_form(document: &PdfDocument<'static>) -> bool {
    let bindings = document.bindings();
    // `FORMTYPE_NONE` is 0.
    unsafe { bindings.FPDF_GetFormType(bindings.get_handle_from_document(document)) > 0 }
}

/// What did not come along into a new file.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Lost {
    /// Some page had a link to a page that is not in the new file, and the
    /// link leads nowhere there.
    pub links: bool,
    /// The form fields on its pages could not be brought along.
    pub fields: bool,
    /// A document its pages come from has files attached. They belong to
    /// the document and not to a page, so they are left out, and said to be.
    pub files: bool,
}

impl std::ops::BitOrAssign for Lost {
    fn bitor_assign(&mut self, other: Lost) {
        self.links |= other.links;
        self.fields |= other.fields;
        self.files |= other.files;
    }
}

/// The document in `bytes` with its pages put in `order`: the page now at
/// `order[0]` first, and so on, for a new file, whose pages pdfium puts
/// straight under the root of its page tree. `FPDF_MovePages` keeps each
/// page the same object, so headings and links that point at a page still
/// find it, but a page moved under another node of the page tree takes
/// what that node gives.
fn reorder(bytes: Vec<u8>, order: &[usize]) -> Result<Vec<u8>, String> {
    if order.iter().enumerate().all(|(at, &page)| at == page) {
        return Ok(bytes);
    }
    let _library = crate::pdfium::library();
    let bindings = crate::pdfium::pdfium()?.bindings();
    let document = unsafe { bindings.FPDF_LoadMemDocument64(&bytes, None) };
    if document.is_null() {
        return Err("The document could not be read.".into());
    }
    // pdfium moves a page without what it takes from its branch of the page
    // tree, so each page is first given its own turn and boxes, as
    // `put_in_order` does. pdfium answers a page's turn and its bounding box
    // with what it inherits, but its MediaBox and CropBox only as the page
    // itself says them.
    // ponytail: inherited resources cannot be given to a page through
    // pdfium, so a page whose fonts are named by its branch loses them here.
    for index in 0..order.len() {
        let page = unsafe { bindings.FPDF_LoadPage(document, index as i32) };
        if page.is_null() {
            continue;
        }
        unsafe {
            let turn = bindings.FPDFPage_GetRotation(page);
            if turn >= 0 {
                bindings.FPDFPage_SetRotation(page, turn);
            }
            let mut shown = FS_RECTF {
                left: 0.0,
                top: 0.0,
                right: 0.0,
                bottom: 0.0,
            };
            if bindings.is_true(bindings.FPDF_GetPageBoundingBox(page, &mut shown)) {
                let (mut left, mut bottom, mut right, mut top) = (0.0, 0.0, 0.0, 0.0);
                let (l, b, r, t) = (shown.left, shown.bottom, shown.right, shown.top);
                if !bindings.is_true(bindings.FPDFPage_GetMediaBox(
                    page,
                    &mut left,
                    &mut bottom,
                    &mut right,
                    &mut top,
                )) {
                    bindings.FPDFPage_SetMediaBox(page, l, b, r, t);
                }
                if !bindings.is_true(bindings.FPDFPage_GetCropBox(
                    page,
                    &mut left,
                    &mut bottom,
                    &mut right,
                    &mut top,
                )) {
                    bindings.FPDFPage_SetCropBox(page, l, b, r, t);
                }
            }
            bindings.FPDF_ClosePage(page);
        }
    }
    // Where each page is as they are moved, by where it was before.
    let mut now: Vec<usize> = (0..order.len()).collect();
    let mut moved = true;
    for (to, &page) in order.iter().enumerate() {
        let Some(from) = now.iter().position(|&was| was == page) else {
            moved = false;
            break;
        };
        if from == to {
            continue;
        }
        let index = from as i32;
        if !bindings.is_true(unsafe { bindings.FPDF_MovePages(document, &index, 1, to as i32) }) {
            moved = false;
            break;
        }
        now.remove(from);
        now.insert(to, page);
    }
    let saved = match moved {
        true => save_raw(bindings, document, 0),
        false => Err("The pages could not be put in order.".into()),
    };
    unsafe { bindings.FPDF_CloseDocument(document) };
    saved
}

fn page_of(
    document: &PdfDocument<'static>,
    page: usize,
) -> Result<pdfium_render::prelude::PdfPage<'static>, String> {
    document
        .pages()
        .get(page.saturating_sub(1) as i32)
        .map_err(|e| format!("page {page}: {e}"))
}

/// Another file whose pages are copied: a PDF, or a JPEG that becomes one
/// page. A PNG arrives as a PDF, since it is made into one in another
/// process.
enum Source {
    Pdf(Vec<u8>),
    /// A JPEG as it is in its file, its width and height in pixels as
    /// stored, and how it is turned to be shown upright.
    Jpeg(Vec<u8>, u32, u32, image::metadata::Orientation),
}

/// Another file, read whole, for its pages. A PNG is made into a PDF here,
/// and not under pdfium's lock, because a large picture takes a while.
fn read_whole(path: &str) -> Result<Source, String> {
    let whole = crate::watch::whole(std::path::Path::new(path)).is_some();
    read_whole_as(path, whole)
}

/// [`read_whole`], told whether the file is a whole PDF.
fn read_whole_as(path: &str, whole: bool) -> Result<Source, String> {
    let name = crate::store::file_name(path);
    if whole {
        return std::fs::read(path)
            .map(Source::Pdf)
            .map_err(|e| format!("{name}: {e}"));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("{name}: {e}"))?;
    let unread = |e: image::ImageError| format!("{name} could not be read as a picture: {e}");
    match image::guess_format(&bytes) {
        Ok(image::ImageFormat::Jpeg) => {
            use image::ImageDecoder;
            // This reads only the JPEG's headers, not its pixels.
            let mut decoder = image::codecs::jpeg::JpegDecoder::new(std::io::Cursor::new(&bytes))
                .map_err(unread)?;
            let orientation = decoder
                .orientation()
                .unwrap_or(image::metadata::Orientation::NoTransforms);
            let (width, height) = decoder.dimensions();
            drop(decoder);
            Ok(Source::Jpeg(bytes, width, height, orientation))
        }
        Ok(image::ImageFormat::Png) => {
            let (width, height) = image::ImageReader::with_format(
                std::io::Cursor::new(&bytes),
                image::ImageFormat::Png,
            )
            .into_dimensions()
            .map_err(unread)?;
            crate::objects::picture(&bytes, u64::from(width) * u64::from(height), u32::MAX)
                .map(Source::Pdf)
                .map_err(|why| unmade(&name, why))
        }
        _ => Err(format!("{name} is not a whole PDF or a picture.")),
    }
}

/// Why the picture called `name` could not be made into a page.
fn unmade(name: &str, why: crate::objects::Why) -> String {
    match why {
        crate::objects::Why::TooLarge => {
            format!("{name} is too large a picture to be made into a page here.")
        }
        crate::objects::Why::Stopped => format!(
            "{name} could not be made into a page: it took too long, or the picture is too large."
        ),
        crate::objects::Why::Unreadable => format!("{name} could not be made into a page."),
    }
}

/// A PNG's or a JPEG's width and height in pixels, as it is shown once its
/// EXIF has turned it upright. Only the file's headers are read.
pub fn picture_pixels(path: &str) -> Result<(u32, u32), String> {
    use image::ImageDecoder;
    let name = crate::store::file_name(path);
    let unread = |e: &dyn std::fmt::Display| format!("{name} could not be read as a picture: {e}");
    let mut decoder = image::ImageReader::open(path)
        .map_err(|e| unread(&e))?
        .with_guessed_format()
        .map_err(|e| unread(&e))?
        .into_decoder()
        .map_err(|e| unread(&e))?;
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    Ok(shown_size(decoder.dimensions(), orientation))
}

/// A picture's width and height as it is shown once `orientation` has
/// turned it upright.
fn shown_size(
    (width, height): (u32, u32),
    orientation: image::metadata::Orientation,
) -> (u32, u32) {
    use image::metadata::Orientation::{Rotate270, Rotate270FlipH, Rotate90, Rotate90FlipH};
    match orientation {
        Rotate90 | Rotate270 | Rotate90FlipH | Rotate270FlipH => (height, width),
        _ => (width, height),
    }
}

/// A picture as a PDF of one page, for the organiser to draw and copy. A
/// PDF is answered as it is.
pub fn as_pdf(path: &str) -> Result<Vec<u8>, String> {
    match read_whole(path)? {
        Source::Pdf(bytes) => Ok(bytes),
        jpeg => {
            let _library = crate::pdfium::library();
            let document = load_source(crate::pdfium::pdfium()?, path, jpeg, None)?;
            document
                .save_to_bytes()
                .map_err(|e| format!("the picture could not be made into a page: {e}"))
        }
    }
}

/// A PDF of one empty page, `width` by `height` points, for the
/// organiser's "Add a blank page after".
pub fn blank_pdf(width: f64, height: f64) -> Result<Vec<u8>, String> {
    use lopdf::{dictionary, Document, Object};
    let mut document = Document::with_version("1.7");
    let pages = document.new_object_id();
    let page = document.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages,
        "MediaBox" => vec![0.into(), 0.into(), (width as f32).into(), (height as f32).into()],
        // The specification asks every page for resources, even none.
        "Resources" => dictionary! {},
    });
    document.objects.insert(
        pages,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![page.into()],
            "Count" => 1,
        }),
    );
    let catalog = document.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages });
    document.trailer.set("Root", catalog);
    let mut out = Vec::new();
    (document.save_to(&mut out)).map_err(|e| format!("a blank page could not be made: {e}"))?;
    Ok(out)
}

/// [`as_pdf`] of a PNG or a JPEG, made smaller to at most `longest`
/// pixels along its longer side. A picture already that small is answered
/// as [`as_pdf`] makes it, and so is a JPEG that cannot be made smaller
/// here, since that goes in as it is. A PNG that cannot is refused: making
/// it into a page whole would decode it again, and fail as this did.
pub fn picture_as_pdf(path: &str, longest: u32) -> Result<Vec<u8>, String> {
    let (width, height) = picture_pixels(path)?;
    if width.max(height) <= longest {
        return as_pdf(path);
    }
    let name = crate::store::file_name(path);
    let bytes = std::fs::read(path).map_err(|e| format!("{name}: {e}"))?;
    let pixels = u64::from(width) * u64::from(height);
    match crate::objects::picture(&bytes, pixels, longest) {
        Ok(smaller) => Ok(smaller),
        Err(_) if image::guess_format(&bytes).ok() == Some(image::ImageFormat::Jpeg) => {
            as_pdf(path)
        }
        Err(why) => Err(unmade(&name, why)),
    }
}

/// A PNG or a JPEG as a PDF of one page, the size [`picture_page`] gives
/// it, and at most `longest` pixels along its longer side. The picture is
/// upright, as its EXIF says, if it has any, and where it is transparent
/// its alpha is a soft mask, so that what is under it shows: the paper on
/// a page of its own, and the page under a stamp. A JPEG made smaller is
/// written as a JPEG again. An RGB colour profile the picture carries goes
/// with it, so that a photograph in Display P3 keeps its colours. This
/// decodes every pixel, so
/// [`crate::objects::picture`] runs it in another process.
pub fn picture_pdf(bytes: &[u8], longest: u32) -> Option<Vec<u8>> {
    use image::ImageDecoder;
    use lopdf::{dictionary, Document, Object, Stream};
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let jpeg = reader.format() == Some(image::ImageFormat::Jpeg);
    let mut decoder = reader.into_decoder().ok()?;
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    // A profile says what its colour space is at bytes 16 to 20. The
    // pixels are written as RGB, so only an RGB profile describes them.
    let profile = (decoder.icc_profile().ok().flatten())
        .filter(|profile| profile.get(16..20) == Some(b"RGB "));
    let mut picture = image::DynamicImage::from_decoder(decoder).ok()?;
    picture.apply_orientation(orientation);
    if picture.width().max(picture.height()) > longest {
        picture = picture.resize(longest, longest, image::imageops::FilterType::Triangle);
    }
    let (width, height) = (picture.width(), picture.height());
    let alpha = picture.color().has_alpha().then(|| {
        let alpha: Vec<u8> = picture
            .to_rgba8()
            .pixels()
            .map(|pixel| pixel.0[3])
            .collect();
        alpha
    });
    let alpha = alpha.filter(|alpha| alpha.iter().any(|&a| a < 255));
    let rgb = image::DynamicImage::ImageRgb8(picture.into_rgb8());
    let (rgb, filter) = match jpeg.then(|| crate::objects::as_jpeg(&rgb)).flatten() {
        Some(jpeg) => (jpeg, Some("DCTDecode")),
        None => (rgb.into_bytes(), None),
    };
    let (across, down) = picture_page(width, height);
    let mut document = Document::with_version("1.7");
    let mut image = dictionary! {
        "Type" => "XObject",
        "Subtype" => "Image",
        "Width" => i64::from(width),
        "Height" => i64::from(height),
        "ColorSpace" => "DeviceRGB",
        "BitsPerComponent" => 8,
    };
    if let Some(profile) = profile {
        let profile = document.add_object(
            Stream::new(
                dictionary! { "N" => 3, "Alternate" => "DeviceRGB" },
                profile,
            )
            .with_compression(true),
        );
        image.set(
            "ColorSpace",
            vec![Object::Name(b"ICCBased".to_vec()), profile.into()],
        );
    }
    if let Some(alpha) = alpha {
        let mask = document.add_object(Stream::new(
            dictionary! {
                "Type" => "XObject",
                "Subtype" => "Image",
                "Width" => i64::from(width),
                "Height" => i64::from(height),
                "ColorSpace" => "DeviceGray",
                "BitsPerComponent" => 8,
            },
            alpha,
        ));
        image.set("SMask", mask);
    }
    let image = match filter {
        Some(filter) => {
            image.set("Filter", filter);
            Stream::new(image, rgb).with_compression(false)
        }
        None => Stream::new(image, rgb),
    };
    let image = document.add_object(image);
    let content = format!("q {across} 0 0 {down} 0 0 cm /Picture Do Q");
    let content = document.add_object(Stream::new(dictionary! {}, content.into_bytes()));
    let pages = document.new_object_id();
    let page = document.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages,
        "MediaBox" => vec![0.into(), 0.into(), across.into(), down.into()],
        "Contents" => content,
        "Resources" => dictionary! { "XObject" => dictionary! { "Picture" => image } },
    });
    document.objects.insert(
        pages,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![page.into()],
            "Count" => 1,
        }),
    );
    let catalog = document.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages });
    document.trailer.set("Root", catalog);
    document.compress();
    let mut out = Vec::new();
    document.save_to(&mut out).ok()?;
    Some(out)
}

/// The size of a picture's page, in points: the picture's own shape, as
/// large as fits on an A4 page, which is turned for a picture wider than it
/// is tall.
pub fn picture_page(width: u32, height: u32) -> (f32, f32) {
    let (width, height) = (width.max(1) as f32, height.max(1) as f32);
    let (across, down) = if width > height {
        (841.89, 595.28)
    } else {
        (595.28, 841.89)
    };
    let scale = (across / width).min(down / height);
    (width * scale, height * scale)
}

/// Where the corners of a picture's unit square go so that a picture stored
/// turned is shown upright, as `[a, b, c, d, e, f]` of a PDF matrix. The
/// square is then stretched to the page.
fn upright(orientation: image::metadata::Orientation) -> [f32; 6] {
    use image::metadata::Orientation::*;
    match orientation {
        NoTransforms => [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        Rotate90 => [0.0, -1.0, 1.0, 0.0, 0.0, 1.0],
        Rotate180 => [-1.0, 0.0, 0.0, -1.0, 1.0, 1.0],
        Rotate270 => [0.0, 1.0, -1.0, 0.0, 1.0, 0.0],
        FlipHorizontal => [-1.0, 0.0, 0.0, 1.0, 1.0, 0.0],
        FlipVertical => [1.0, 0.0, 0.0, -1.0, 0.0, 1.0],
        Rotate90FlipH => [0.0, -1.0, -1.0, 0.0, 1.0, 1.0],
        Rotate270FlipH => [0.0, 1.0, 1.0, 0.0, 0.0, 0.0],
    }
}

/// That file opened in pdfium, or a JPEG made into a document of one page.
/// The JPEG goes into the file as it is, and a JPEG whose EXIF says it is
/// turned is turned by the way it is drawn, since pdfium does not read
/// EXIF. An encrypted PDF is refused, because its password is not known
/// here.
fn load_source(
    pdfium: &'static pdfium_render::prelude::Pdfium,
    path: &str,
    source: Source,
    password: Option<&str>,
) -> Result<PdfDocument<'static>, String> {
    let name = crate::store::file_name(path);
    let (bytes, width, height, orientation) = match source {
        Source::Pdf(bytes) => {
            return pdfium
                .load_pdf_from_byte_vec(bytes, password)
                .map_err(|e| match e {
                    PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError) => {
                        format!("{name} is encrypted, so its pages cannot be copied.")
                    }
                    e => format!("{name} could not be read: {e}"),
                });
        }
        Source::Jpeg(bytes, width, height, orientation) => (bytes, width, height, orientation),
    };
    let made = || -> Result<PdfDocument<'static>, PdfiumError> {
        use pdfium_render::prelude::*;
        let mut document = pdfium.create_new_pdf()?;
        let (shown_width, shown_height) = shown_size((width, height), orientation);
        let (across, down) = picture_page(shown_width, shown_height);
        let mut object =
            PdfPageImageObject::new_from_jpeg_reader(&document, std::io::Cursor::new(bytes))?;
        let [a, b, c, d, e, f] = upright(orientation);
        object.transform(
            a * across,
            b * down,
            c * across,
            d * down,
            e * across,
            f * down,
        )?;
        let size = PdfPagePaperSize::Custom(PdfPoints::new(across), PdfPoints::new(down));
        let mut page = document.pages_mut().create_page_at_end(size)?;
        page.objects_mut().add_image_object(object)?;
        drop(page);
        Ok(document)
    };
    made().map_err(|e| format!("{name} could not be made into a page: {e}"))
}

/// `FPDF_SaveAsCopy` into memory. With `flags` 0 this is what
/// `save_to_bytes` does.
pub(crate) fn save_raw(
    bindings: &dyn pdfium_render::prelude::PdfiumLibraryBindings,
    document: pdfium_render::prelude::FPDF_DOCUMENT,
    flags: u32,
) -> Result<Vec<u8>, String> {
    #[repr(C)]
    struct Sink {
        write: FPDF_FILEWRITE,
        bytes: Vec<u8>,
    }
    unsafe extern "C" fn block(
        this: *mut FPDF_FILEWRITE,
        data: *const std::os::raw::c_void,
        size: std::os::raw::c_ulong,
    ) -> std::os::raw::c_int {
        // `write` is the first field of a `repr(C)` `Sink`, so the pointer
        // pdfium hands back is the sink's.
        let sink = unsafe { &mut *(this as *mut Sink) };
        let data = unsafe { std::slice::from_raw_parts(data as *const u8, size as usize) };
        sink.bytes.extend_from_slice(data);
        1
    }
    let mut sink = Sink {
        write: FPDF_FILEWRITE {
            version: 1,
            WriteBlock: Some(block),
        },
        bytes: Vec::new(),
    };
    let saved = unsafe { bindings.FPDF_SaveAsCopy(document, &mut sink.write, flags as _) };
    if bindings.is_true(saved) {
        Ok(sink.bytes)
    } else {
        Err("the document could not be saved".into())
    }
}

/// Every link on a page of `document` that `places` keeps to another page
/// of `document`. `places` says where each copy of a page (zero-based)
/// goes in the file being written, which is nowhere for a page that does
/// not go. A link is answered for every copy of its page, to be written
/// again there (pdfium copies a link without its destination), and leads
/// to the first copy of its target; `true` beside them says some link
/// leads to a page that does not go, and so leads nowhere.
fn links_kept(
    document: &PdfDocument,
    places: impl Fn(usize) -> Vec<usize>,
) -> (Vec<crate::outline::Relink>, bool) {
    let mut kept = Vec::new();
    let mut lost = false;
    // By index, since loading a page parses it, and a chapter of a long
    // book needs only a few of its pages.
    let pages = document.pages();
    for index in 0..pages.len() as usize {
        let copies = places(index);
        if copies.is_empty() {
            continue;
        }
        let Ok(page) = pages.get(index as i32) else {
            continue;
        };
        // By index too, since the iterator stops at the first annotation
        // that does not load, and the links after it would go unsaid.
        let annotations = page.annotations();
        for annotation in 0..annotations.len() {
            let Ok(PdfPageAnnotation::Link(link)) = &annotations.get(annotation) else {
                continue;
            };
            let Ok(link) = link.link() else {
                continue;
            };
            let action = link.action();
            let destination = link.destination().or_else(|| {
                action
                    .as_ref()?
                    .as_local_destination_action()?
                    .destination()
                    .ok()
            });
            let Some(destination) = destination else {
                continue;
            };
            let Ok(target) = destination.page_index() else {
                continue;
            };
            let Some(&to) = places(target as usize).first() else {
                lost = true;
                continue;
            };
            let spot = crate::pdfium::spot_of(&destination);
            kept.extend(copies.iter().map(|&page| crate::outline::Relink {
                page,
                annotation,
                to,
                spot,
            }));
        }
    }
    (kept, lost)
}

/// Write the pages `sheets` name, in that order and each turned as it
/// says, to a new file at `to`. A sheet from no other file is a page of
/// `document`, the path and password of the document open. No file is
/// changed. Answers what did not come along. With a [`Layout`] of two pages
/// to a sheet, the sheets are written instead of the pages.
// ponytail: no size ceiling. The files are held in memory several times
// over while this runs (as read, as pdfium holds them, as saved, loaded
// again by `reorder`, and copied to the helper), so a 400MB scan wants
// about 2GB. "Save" refuses past `markup::IN_FILE_LIMIT`; refuse here
// too if that is ever too much.
pub fn assemble(
    document: Option<(&str, Option<&str>)>,
    sheets: &[Sheet],
    layout: Layout,
    to: &str,
) -> Result<Lost, String> {
    let write = crate::atomic_write;
    assemble_with(document, sheets, layout, to, &[], None, write)
}

/// The files a draft was made from, each with its length and time on disk
/// when the draft was made. A file that is not the same when its pages are
/// read is not saved from.
pub type Drafted = [(String, Option<crate::render::Stamp>)];

/// [`assemble`], from files that are still those of `drafted`.
pub fn assemble_drafted(
    document: Option<(&str, Option<&str>)>,
    sheets: &[Sheet],
    layout: Layout,
    to: &str,
    drafted: &Drafted,
) -> Result<Lost, String> {
    let write = crate::atomic_write;
    assemble_with(document, sheets, layout, to, drafted, None, write)
}

/// [`assemble_drafted`], but never over a file, even one that appears at
/// `to` while the new one is being made. One file of several has a `title`
/// of its own, such as its chapter's. Without one, or with an empty one, it
/// keeps the document's.
pub fn assemble_new(
    document: Option<(&str, Option<&str>)>,
    sheets: &[Sheet],
    layout: Layout,
    to: &str,
    drafted: &Drafted,
    title: Option<&str>,
) -> Result<Lost, String> {
    let write = crate::config::atomic_write_new;
    assemble_with(document, sheets, layout, to, drafted, title, write)
}

fn assemble_with(
    document: Option<(&str, Option<&str>)>,
    sheets: &[Sheet],
    layout: Layout,
    to: &str,
    drafted: &Drafted,
    title: Option<&str>,
    write: fn(&std::path::Path, &[u8]) -> Result<(), String>,
) -> Result<Lost, String> {
    if sheets.is_empty() {
        return Err("A document needs at least one page.".into());
    }
    let mut files: Vec<Option<&str>> = Vec::new();
    for sheet in sheets {
        if !files.contains(&sheet.from.as_deref()) {
            files.push(sheet.from.as_deref());
        }
    }
    // The files are read before pdfium's lock is taken, so that no window
    // waits on the disk to draw a page, and with one wait for all of them.
    let whole = crate::watch::all_whole(
        &(files.iter().flatten())
            .map(std::path::Path::new)
            .collect::<Vec<_>>(),
    );
    let mut whole = whole.into_iter();
    type Read<'a> = (
        &'a str,
        Option<&'a str>,
        Option<crate::render::Stamp>,
        Source,
    );
    let read: Vec<Read> = (files.iter())
        .map(|file| match file {
            Some(path) => {
                let whole = whole.next().unwrap_or(false);
                let source = read_whole_as(path, whole)?;
                unchanged(drafted, path)?;
                Ok((*path, None, crate::render::stamp_of(path), source))
            }
            None => {
                let (path, password) =
                    document.ok_or("There is no document to take pages from.")?;
                let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
                unchanged(drafted, path)?;
                let stamp = crate::render::stamp_of(path);
                Ok((path, password, stamp, Source::Pdf(bytes)))
            }
        })
        .collect::<Result<_, String>>()?;
    let mut entries = Vec::new();
    let mut links = Vec::new();
    let mut forms = Vec::new();
    let mut labels = vec![String::new(); sheets.len()];
    let mut lost = false;
    let mut files_left = false;
    let mut told = Vec::new();
    let mut at = vec![0; sheets.len()];
    // Closed only once the new file is saved. See `Arranged::sources`.
    let mut sources = Vec::new();
    let pdfium = crate::pdfium::pdfium()?;
    let held = crate::pdfium::library();
    let made = pdfium.create_new_pdf();
    drop(held);
    let mut made = made.map_err(|e| format!("a new document could not be made: {e}"))?;
    // pdfium's lock is taken for one file at a time, so the pages being
    // drawn for the window go between them. Nothing else knows the new
    // document, so it cannot change between them.
    let copy = || -> Result<Vec<u8>, String> {
        for ((path, password, stamp, bytes), file) in read.into_iter().zip(&files) {
            let _held = crate::pdfium::library_when_free();
            let source = load_source(pdfium, path, bytes, password)?;
            let mine: Vec<usize> = (0..sheets.len())
                .filter(|&index| sheets[index].from.as_deref() == *file)
                .collect();
            let start = made.pages().len() as usize;
            // **Every page of a file in one call.** pdfium copies what the
            // pages share — fonts, pictures, often one resource dictionary
            // for the whole document — once per call, so a call per run of
            // pages put a copy of all of it into the new file for every run.
            let listed: Vec<String> = mine.iter().map(|&i| sheets[i].page.to_string()).collect();
            made.pages_mut()
                .copy_pages_from_document(&source, &listed.join(","), start as i32)
                .map_err(|e| {
                    format!(
                        "the pages of {} could not be copied: {e}",
                        crate::store::file_name(path)
                    )
                })?;
            for (copied, &index) in mine.iter().enumerate() {
                at[index] = start + copied;
            }
            // Where a page of this file (one-based) is in the new file.
            let place = |page: usize| mine.iter().copied().find(|&i| sheets[i].page == page);
            let copies = |index: usize| {
                let page = index + 1;
                (mine.iter().copied())
                    .filter(|&i| sheets[i].page == page)
                    .collect()
            };
            let (kept, unkept) = links_kept(&source, copies);
            links.extend(kept);
            lost |= unkept;
            if has_form(&source) {
                forms.push(crate::forms::Copied {
                    from: path.into(),
                    password: password.map(str::to_string),
                    read: stamp,
                    pages: mine.iter().map(|&i| (sheets[i].page - 1, i)).collect(),
                });
            }
            files_left |= !source.attachments().is_empty();
            told.extend(details_of(&source));
            let (headings, _) = crate::pdfium::read_outline(&source);
            entries.extend(crate::outline::entries(&headings, place));
            let had = crate::pdfium::own_labels(pdfium, &source);
            for &index in &mine {
                if let Some(label) = had.get(sheets[index].page.wrapping_sub(1)) {
                    labels[index].clone_from(label);
                }
            }
            sources.push(source);
        }
        let _held = crate::pdfium::library();
        for (index, sheet) in sheets.iter().enumerate() {
            if sheet.turn.rem_euclid(4) != 0 {
                turn(&made, at[index] + 1, sheet.turn)?;
            }
        }
        made.save_to_bytes()
            .map_err(|e| format!("the new document could not be saved: {e}"))
    };
    let written = copy();
    // Closing the documents is a call into pdfium too.
    let held = crate::pdfium::library();
    drop(made);
    drop(sources);
    drop(held);
    let written = written?;
    let written = reorder(written, &at)?;
    let entries = crate::outline::in_page_order(entries);
    // A file made from one document is by the same author and on the same
    // subject. One made from several is a document of its own.
    let mut details = match told.len() {
        1 => told.remove(0),
        _ => crate::objects::Details::default(),
    };
    if let Some(title) = title.filter(|title| !title.is_empty()) {
        details.title = title.to_string();
    }
    let details = Some(details).filter(|details| *details != Default::default());
    if layout == Layout::One {
        let work = crate::objects::Work {
            outline: entries,
            relink: links,
            forms,
            details,
            ..slimming(labels)
        };
        let (written, mut left) = slim_with(written, &work);
        write(std::path::Path::new(to), &written)?;
        left.links |= lost;
        left.files = files_left;
        return Ok(left);
    }
    // The sheets carry no links, headings or form fields, so none is written
    // before the pages are laid out, and none is said to be lost. What was
    // filled in is drawn into its page. The pages are
    // slimmed first, since a page drawn onto a sheet takes its resources
    // with it.
    let (written, _) = slim_with(written, &slimming(labels));
    let work = crate::objects::Work {
        merge: true,
        details,
        ..Default::default()
    };
    let laid = lay_out(written, layout)?;
    let laid =
        crate::objects::rework(laid, &work).map_or_else(|refused| refused.bytes, |(laid, _)| laid);
    write(std::path::Path::new(to), &laid)?;
    Ok(Lost {
        files: files_left,
        ..Lost::default()
    })
}

/// What a document says about itself, for a new file made from its pages.
/// A file of one empty page has nothing to say, as the one behind "Add a
/// blank page after" is.
fn details_of(document: &PdfDocument<'_>) -> Option<crate::objects::Details> {
    let pages = document.pages();
    if pages.len() == 1 && pages.get(0).is_ok_and(|page| page.objects().len() == 0) {
        return None;
    }
    let tag = |which| {
        (document.metadata().get(which)).map_or_else(String::new, |tag| tag.value().trim().into())
    };
    Some(crate::objects::Details {
        title: tag(PdfDocumentMetadataTagType::Title),
        author: tag(PdfDocumentMetadataTagType::Author),
        subject: tag(PdfDocumentMetadataTagType::Subject),
        made_with: None,
    })
}

/// How the pages of a new file are put on its sheets of paper.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Layout {
    /// Each page on a sheet of its own.
    #[default]
    One,
    /// Two pages side by side on each sheet, in order.
    Two,
    /// Two pages side by side on each sheet, in the order that makes a
    /// booklet when the sheets are printed on both sides and folded in the
    /// middle.
    Booklet,
}

impl Layout {
    /// Which of `count` pages (zero-based) go on each sheet, left and
    /// right. `None` is a half left blank.
    pub fn sheets(self, count: usize) -> Vec<[Option<usize>; 2]> {
        let page = |index: usize| (index < count).then_some(index);
        match self {
            Layout::One => (0..count).map(|index| [Some(index), None]).collect(),
            Layout::Two => (0..count.div_ceil(2))
                .map(|sheet| [page(2 * sheet), page(2 * sheet + 1)])
                .collect(),
            // Each sheet of paper is two sides: the outside holds the last
            // page and the first, and the inside the second and the one
            // before the last. A booklet's pages are a multiple of four, so
            // the pages missing at the end are left blank.
            Layout::Booklet => {
                let all = count.div_ceil(4) * 4;
                (0..all / 4)
                    .flat_map(|paper| {
                        let (front, back) = (2 * paper, all - 1 - 2 * paper);
                        [[page(back), page(front)], [page(front + 1), page(back - 1)]]
                    })
                    .collect()
            }
        }
    }
}

/// The size most of `sizes` are, to the nearest point, and the first of
/// them where two sizes are as common.
fn most_common(sizes: &[(f64, f64)]) -> (f64, f64) {
    let point = |&(w, h): &(f64, f64)| (w.round() as i64, h.round() as i64);
    let count = |size: &(f64, f64)| {
        sizes
            .iter()
            .filter(|other| point(other) == point(size))
            .count()
    };
    // ponytail: quadratic in the pages, a map of sizes if a book of
    // thousands of pages is ever laid out.
    (sizes.iter())
        .rev()
        .max_by_key(|size| count(size))
        .copied()
        .unwrap_or((612.0, 792.0))
}

/// The pages of `bytes` put two to a sheet as `layout` orders them. Each
/// page is drawn onto its half as a form XObject, scaled to fit the half and
/// centred in it. A half is the size most of the pages are, as they are
/// shown, so that one fold-out page does not make every sheet larger.
/// A page's annotations are drawn into it first, since a form XObject
/// carries only the page's content. pdfium's lock is taken for a page or a
/// sheet at a time, so the pages being drawn for the window go between them.
fn lay_out(bytes: Vec<u8>, layout: Layout) -> Result<Vec<u8>, String> {
    let pdfium = crate::pdfium::pdfium()?;
    let held = crate::pdfium::library();
    let source = (pdfium.load_pdf_from_byte_vec(bytes, None))
        .map_err(|e| format!("the new document could not be read: {e}"))?;
    let made =
        (pdfium.create_new_pdf()).map_err(|e| format!("a new document could not be made: {e}"))?;
    let count = source.pages().len() as usize;
    drop(held);
    let bindings = pdfium.bindings();
    let lay = || -> Result<Vec<u8>, String> {
        let mut sizes = Vec::with_capacity(count);
        for index in 0..count {
            let _held = crate::pdfium::library_when_free();
            let page = (source.pages().get(index as i32))
                .map_err(|e| format!("page {} could not be read: {e}", index + 1))?;
            sizes.push((page.width().value as f64, page.height().value as f64));
            drop(page);
            crate::export::flatten(&source, index)?;
        }
        let (width, height) = most_common(&sizes);
        let into = bindings.get_handle_from_document(&made);
        let from = bindings.get_handle_from_document(&source);
        for (at, halves) in layout.sheets(sizes.len()).into_iter().enumerate() {
            let _held = crate::pdfium::library_when_free();
            let sheet = unsafe { bindings.FPDFPage_New(into, at as i32, 2.0 * width, height) };
            if sheet.is_null() {
                return Err("a sheet could not be made".into());
            }
            let mut drawn = true;
            for (half, index) in halves.into_iter().enumerate() {
                let Some(index) = index else {
                    continue;
                };
                let (w, h) = sizes[index];
                let scale = (width / w).min(height / h);
                let x = half as f64 * width + (width - w * scale) / 2.0;
                let y = (height - h * scale) / 2.0;
                unsafe {
                    let xobject = bindings.FPDF_NewXObjectFromPage(into, from, index as i32);
                    let object = bindings.FPDF_NewFormObjectFromXObject(xobject);
                    bindings.FPDF_CloseXObject(xobject);
                    if object.is_null() {
                        drawn = false;
                        break;
                    }
                    bindings.FPDFPageObj_Transform(object, scale, 0.0, 0.0, scale, x, y);
                    bindings.FPDFPage_InsertObject(sheet, object);
                }
            }
            drawn &= bindings.is_true(unsafe { bindings.FPDFPage_GenerateContent(sheet) });
            unsafe { bindings.FPDF_ClosePage(sheet) };
            if !drawn {
                return Err(format!("sheet {} could not be drawn", at + 1));
            }
        }
        let _held = crate::pdfium::library();
        (made.save_to_bytes()).map_err(|e| format!("the new document could not be saved: {e}"))
    };
    let laid = lay();
    // Closing the documents is a call into pdfium too.
    let held = crate::pdfium::library();
    drop(made);
    drop(source);
    drop(held);
    laid
}

/// The work on every new file: each page slimmed, and with its label in
/// `labels`.
fn slimming(labels: Vec<String>) -> crate::objects::Work {
    crate::objects::Work {
        slim: (0..labels.len()).collect(),
        unnamed: (0..labels.len()).collect(),
        labels,
        ..Default::default()
    }
}

/// `work` done on a new file. Answers which of its links and form fields
/// could not be written.
fn slim_with(bytes: Vec<u8>, work: &crate::objects::Work) -> (Vec<u8>, Lost) {
    let (bytes, links, fields) = match crate::objects::rework(bytes, work) {
        Ok((bytes, done)) => (bytes, done.links_lost, done.fields_lost),
        Err(refused) => {
            let (links, fields) = (!work.relink.is_empty(), !work.forms.is_empty());
            (refused.bytes, links, fields)
        }
    };
    let lost = Lost {
        links,
        fields,
        files: false,
    };
    (bytes, lost)
}

/// Every page with annotations of its own. pdfium gives the copies of a
/// page that is in a new file twice the same annotation objects, so a
/// comment changed on one copy would change on the other, and each
/// annotation's `/P` would name only one of the pages. Each annotation a
/// page shares with a page before it is copied, with its popup, except a
/// form field's widget, which the field names among its kids. Answers
/// whether any was copied.
pub(crate) fn own_annotations(document: &mut lopdf::Document) -> bool {
    use lopdf::{Object, ObjectId};
    let mut seen = std::collections::HashSet::new();
    let mut copied = false;
    for page in document
        .get_pages()
        .into_values()
        .collect::<Vec<ObjectId>>()
    {
        let Ok(annots) = (document.get_dictionary(page)).and_then(|d| d.get(b"Annots")) else {
            continue;
        };
        let list = match annots {
            Object::Reference(id) => document.get_object(*id).and_then(Object::as_array),
            other => other.as_array(),
        };
        let Ok(list) = list.cloned() else {
            continue;
        };
        let ids: Vec<ObjectId> = list.iter().filter_map(|o| o.as_reference().ok()).collect();
        let widget = |id: &ObjectId| {
            (document.get_dictionary(*id))
                .and_then(|d| d.get(b"Subtype"))
                .and_then(Object::as_name)
                .is_ok_and(|subtype| subtype == b"Widget")
        };
        let shared: Vec<ObjectId> = ids
            .iter()
            .filter(|id| seen.contains(*id) && !widget(id))
            .copied()
            .collect();
        seen.extend(ids);
        if shared.is_empty() {
            continue;
        }
        let mut copies = std::collections::HashMap::new();
        for &id in &shared {
            if let Ok(dictionary) = document.get_dictionary(id).cloned() {
                copies.insert(id, document.add_object(dictionary));
            }
        }
        // The copies lead to each other, and to their page.
        let point = |object: &mut Object| {
            if let Object::Reference(id) = object {
                if let Some(&copy) = copies.get(id) {
                    *id = copy;
                }
            }
        };
        for &copy in copies.values() {
            if let Ok(dictionary) = document.get_object_mut(copy).and_then(Object::as_dict_mut) {
                for key in [&b"Popup"[..], b"Parent", b"IRT"] {
                    if let Ok(object) = dictionary.get_mut(key) {
                        point(object);
                    }
                }
                dictionary.set("P", page);
            }
        }
        let mut list = list;
        list.iter_mut().for_each(point);
        if let Ok(dictionary) = document.get_object_mut(page).and_then(Object::as_dict_mut) {
            dictionary.set("Annots", list);
        }
        copied = true;
    }
    copied
}

/// The popup of every comment on the pages at `indices`, which were copied
/// from another file, names that comment as its own. pdfium leaves the
/// number the comment had in the file it came from, which is something else
/// in this one. A popup that no comment names loses the number. Answers
/// whether anything was changed.
pub(crate) fn own_popups(document: &mut lopdf::Document, indices: &[usize]) -> bool {
    use lopdf::{Object, ObjectId};
    let pages: Vec<ObjectId> = document.get_pages().into_values().collect();
    let mut parents: Vec<(ObjectId, Option<ObjectId>)> = Vec::new();
    for &page in indices.iter().filter_map(|&index| pages.get(index)) {
        let listed = (document.get_dictionary(page))
            .and_then(|page| page.get(b"Annots"))
            .and_then(|annots| document.dereference(annots))
            .and_then(|(_, annots)| annots.as_array());
        let Ok(listed) = listed else {
            continue;
        };
        let ids = listed.iter().filter_map(|entry| entry.as_reference().ok());
        let (mut popups, mut named) = (Vec::new(), std::collections::HashMap::new());
        for id in ids {
            let Ok(entries) = document.get_dictionary(id) else {
                continue;
            };
            if let Ok(popup) = entries.get(b"Popup").and_then(Object::as_reference) {
                named.insert(popup, id);
            }
            if (entries.get(b"Subtype").and_then(Object::as_name)).is_ok_and(|s| s == b"Popup") {
                popups.push(id);
            }
        }
        parents.extend(popups.iter().map(|id| (*id, named.remove(id))));
        // A popup the page does not list is still the comment's.
        parents.extend(named.into_iter().map(|(popup, id)| (popup, Some(id))));
    }
    let mut changed = false;
    for (popup, parent) in parents {
        let Ok(entries) = document.get_object_mut(popup).and_then(Object::as_dict_mut) else {
            continue;
        };
        let had = entries.get(b"Parent").and_then(Object::as_reference).ok();
        if had == parent {
            continue;
        }
        match parent {
            Some(parent) => entries.set("Parent", parent),
            None => drop(entries.remove(b"Parent")),
        }
        changed = true;
    }
    changed
}

/// The pages put in `order`, where `order[at]` is the page (zero-based)
/// that goes at `at`. Every page is put straight under the root of the
/// page tree, with the resources, boxes and turn it took from the nodes
/// above it, because a page that pdfium moves under another node takes
/// that node's instead. Answers whether the pages were put in order.
pub(crate) fn put_in_order(document: &mut lopdf::Document, order: &[usize]) -> bool {
    use lopdf::{Object, ObjectId};
    const INHERITED: [&[u8]; 4] = [b"Resources", b"MediaBox", b"CropBox", b"Rotate"];
    let pages: Vec<ObjectId> = document.get_pages().into_values().collect();
    let mut sorted = order.to_vec();
    sorted.sort_unstable();
    if sorted != (0..pages.len()).collect::<Vec<_>>() {
        return false;
    }
    let root = (document.catalog())
        .and_then(|catalog| catalog.get(b"Pages"))
        .and_then(Object::as_reference);
    let Ok(root) = root else {
        return false;
    };
    for &page in &pages {
        // The nearest node that says a thing is the one the page takes it
        // from. The walk is bounded, since a broken tree can lead round.
        let mut inherited: Vec<(&[u8], Object)> = Vec::new();
        let mut node = page;
        for _ in 0..64 {
            let parent = (document.get_dictionary(node))
                .and_then(|dictionary| dictionary.get(b"Parent"))
                .and_then(Object::as_reference);
            let Ok(parent) = parent else {
                break;
            };
            let Ok(dictionary) = document.get_dictionary(parent) else {
                break;
            };
            for key in INHERITED {
                if !inherited.iter().any(|(had, _)| *had == key) {
                    if let Ok(value) = dictionary.get(key) {
                        inherited.push((key, value.clone()));
                    }
                }
            }
            node = parent;
        }
        let Ok(dictionary) = document.get_dictionary_mut(page) else {
            return false;
        };
        for (key, value) in inherited {
            if !dictionary.has(key) {
                dictionary.set(key, value);
            }
        }
        dictionary.set("Parent", root);
    }
    let kids = order.iter().map(|&page| Object::Reference(pages[page]));
    let Ok(tree) = document.get_dictionary_mut(root) else {
        return false;
    };
    tree.set("Kids", Object::Array(kids.collect()));
    tree.set("Count", pages.len() as i64);
    true
}

/// The pages at `indices` (zero-based) made to keep only the resources
/// their content uses. The file is then compacted (`objects::rework`).
///
/// **Why it is needed.** Many producers give every page of a document one
/// shared resource dictionary that names every font and picture in it, and
/// pdfium copies a page with everything its dictionary names. Four pages of
/// a 68-page paper with fifteen figures come out at nearly the size of the
/// whole paper. pdfium cannot change a resource dictionary; lopdf can.
///
/// **Anything unsure is left as pdfium wrote it.** A page whose content
/// cannot be read keeps its dictionary whole. So does a page that draws a
/// form, a Type3 font or an annotation's appearance without resources of
/// its own, since each of those takes its names from the page. A file lopdf
/// cannot read, or that comes out no smaller, is written as it was.
///
/// A new file has every page slimmed. The open document has only the pages
/// put in from another file slimmed: its own pages are only as wasteful as
/// they always were, reading every page's content of a long book is slow,
/// and a wrong decision about one would be written into the reader's file.
pub(crate) fn slim_pages(document: &mut lopdf::Document, indices: &[usize]) {
    let pages: Vec<lopdf::ObjectId> = document.get_pages().into_values().collect();
    let mut every_page = indices.len() >= pages.len();
    let chosen = (pages.iter().enumerate()).filter(|(at, _)| indices.contains(at));
    for (_, &page) in chosen {
        match slimmed(document, page) {
            Some(resources) => {
                if let Ok(dictionary) = document.get_object_mut(page).and_then(|o| o.as_dict_mut())
                {
                    dictionary.set("Resources", lopdf::Object::Dictionary(resources));
                }
            }
            None => every_page = false,
        }
    }
    // Every page has its own now, so what the page tree hands down is used
    // by nobody, and would keep everything it names in the file.
    if every_page {
        hand_nothing_down(document);
    }
}

/// The resources taken out of every node of the page tree, once every page
/// has its own.
pub(crate) fn hand_nothing_down(document: &mut lopdf::Document) {
    let nodes: Vec<lopdf::ObjectId> = (document.objects.iter())
        .filter(|(_, object)| {
            object.as_dict().is_ok_and(|d| {
                d.get(b"Type")
                    .and_then(|t| t.as_name())
                    .is_ok_and(|t| t == b"Pages")
            })
        })
        .map(|(id, _)| *id)
        .collect();
    for node in nodes {
        if let Ok(dictionary) = document.get_object_mut(node).and_then(|o| o.as_dict_mut()) {
            dictionary.remove(b"Resources");
        }
    }
}

/// The resource categories a page's content names its resources from, and
/// the operators that name them. Everything else in a resource dictionary
/// (`/ProcSet`) is kept as it is.
const NAMED: [&[u8]; 7] = [
    b"XObject",
    b"Font",
    b"ExtGState",
    b"Shading",
    b"ColorSpace",
    b"Pattern",
    b"Properties",
];

/// The resource names a content stream uses, by the category each is looked
/// up in. `None` when the stream cannot be read to its end.
fn names_in(mut bytes: Vec<u8>) -> Option<Named> {
    use lopdf::Object;
    // lopdf stops reading at the first token it cannot parse and returns what
    // came before it, where pdfium reads on. A marker added at the end shows
    // whether lopdf read the whole stream; if it did not, the names after the
    // stop are unknown and the page keeps its dictionary.
    bytes.extend_from_slice(b"\n/MoonowlEnd MP\n");
    let mut content = lopdf::content::Content::decode(&bytes).ok()?;
    let end = content.operations.pop()?;
    if end.operator != "MP"
        || end.operands.first().and_then(|o| o.as_name().ok()) != Some(b"MoonowlEnd")
    {
        return None;
    }
    let mut used = Named::new();
    let mut name = |category: &'static [u8], operand: Option<&Object>| {
        if let Some(Ok(name)) = operand.map(Object::as_name) {
            used.entry(category).or_default().insert(name.to_vec());
        }
    };
    for operation in &content.operations {
        let operands = &operation.operands;
        match operation.operator.as_str() {
            "Do" => name(b"XObject", operands.first()),
            "Tf" => name(b"Font", operands.first()),
            "gs" => name(b"ExtGState", operands.first()),
            "sh" => name(b"Shading", operands.first()),
            "cs" | "CS" => name(b"ColorSpace", operands.first()),
            "scn" | "SCN" => name(b"Pattern", operands.last()),
            "BDC" | "DP" => name(b"Properties", operands.get(1)),
            // An inline image names its colour space in its own dictionary,
            // and one lopdf could not read is a reason to keep everything.
            "BI" => {
                let image = operands.first().and_then(|o| o.as_stream().ok())?;
                let space = image
                    .dict
                    .get(b"CS")
                    .or_else(|_| image.dict.get(b"ColorSpace"));
                name(b"ColorSpace", space.ok());
            }
            _ => {}
        }
    }
    Some(used)
}

/// Resource names by category, as [`names_in`] finds them.
type Named = std::collections::BTreeMap<&'static [u8], std::collections::BTreeSet<Vec<u8>>>;

/// The resource dictionary `page` needs: its own, or the one its page tree
/// hands down, with only the names its content uses. `None` when that cannot
/// be said for certain.
pub(crate) fn slimmed(
    document: &lopdf::Document,
    page: lopdf::ObjectId,
) -> Option<lopdf::Dictionary> {
    use lopdf::Object;
    let resources = resources_of(document, page)?;
    // Every content stream has to decode: a filter lopdf does not know hands
    // back the raw bytes, which would read as content that names nothing.
    for stream in document.get_page_contents(page) {
        let stream = document
            .get_object(stream)
            .and_then(Object::as_stream)
            .ok()?;
        crate::objects::content_of(stream)?;
    }
    let content = document.get_page_content_with_limit(page, crate::objects::COMPARED);
    let used = names_in(content.ok()?)?;
    let slim = keep_named(document, resources, &used)?;
    // pdfium also draws an annotation's appearance that has no resources of
    // its own with the page's.
    let annotations = document.get_dictionary(page).ok()?.get(b"Annots");
    if let Ok(annotations) = annotations {
        for annotation in document.dereference(annotations).ok()?.1.as_array().ok()? {
            let appearances = (document.dereference(annotation))
                .and_then(|(_, annotation)| annotation.as_dict())
                .and_then(|annotation| annotation.get(b"AP"));
            let Ok(appearances) = appearances else {
                continue;
            };
            for (_, appearance) in document
                .dereference(appearances)
                .ok()?
                .1
                .as_dict()
                .ok()?
                .iter()
            {
                // One appearance, or one for each state of the annotation.
                let streams: Vec<&Object> = match document.dereference(appearance).ok()?.1 {
                    Object::Dictionary(states) => states.iter().map(|(_, stream)| stream).collect(),
                    stream => vec![stream],
                };
                for stream in streams {
                    let stream = document.dereference(stream).ok()?.1.as_stream().ok()?;
                    if takes_from_page(document, stream.dict.get(b"Resources").ok(), stream)? {
                        return None;
                    }
                }
            }
        }
    }
    Some(slim)
}

/// The resources `resources` with only the names in `used`. `None` when
/// what is kept would draw something that looks a name up outside its own
/// resources: a form, a soft mask's group or a Type3 font's glyph with no
/// resources of its own, which takes the names of whatever draws it.
fn keep_named(
    document: &lopdf::Document,
    resources: &lopdf::Dictionary,
    used: &Named,
) -> Option<lopdf::Dictionary> {
    use lopdf::Object;
    let mut slim = lopdf::Dictionary::new();
    for (key, value) in resources.iter() {
        if !NAMED.contains(&key.as_slice()) {
            slim.set(key.clone(), value.clone());
            continue;
        }
        let entries = document.dereference(value).ok()?.1.as_dict().ok()?;
        let mut kept = lopdf::Dictionary::new();
        for (entry, value) in entries.iter() {
            // `/DefaultRGB` and its kind are used without being named: they
            // stand in for the device colour spaces wherever those are.
            let default = key == b"ColorSpace" && entry.starts_with(b"Default");
            if default
                || used
                    .get(key.as_slice())
                    .is_some_and(|names| names.contains(entry))
            {
                kept.set(entry.clone(), value.clone());
            }
        }
        if !kept.is_empty() {
            slim.set(key.clone(), Object::Dictionary(kept));
        }
    }
    // A form drawn here that has no resources of its own takes these, so
    // they must stay whole.
    if let Ok(forms) = slim.get(b"XObject").and_then(Object::as_dict) {
        for (_, form) in forms.iter() {
            let form = document.dereference(form).ok()?.1.as_stream().ok()?;
            let is_form = form
                .dict
                .get(b"Subtype")
                .and_then(Object::as_name)
                .is_ok_and(|s| s == b"Form");
            if !is_form {
                continue;
            }
            // ponytail: a form drawn by this form is not looked into. If one
            // turns up that takes names from the page, walk the forms.
            if takes_from_page(document, form.dict.get(b"Resources").ok(), form)? {
                return None;
            }
        }
    }
    // So does a soft mask's group with no resources of its own.
    if let Ok(states) = slim.get(b"ExtGState").and_then(Object::as_dict) {
        for (_, state) in states.iter() {
            let state = document.dereference(state).ok()?.1.as_dict().ok()?;
            let Ok(mask) = state.get(b"SMask") else {
                continue;
            };
            let Ok(mask) = document
                .dereference(mask)
                .and_then(|(_, mask)| mask.as_dict())
            else {
                continue;
            };
            let Ok(group) = mask.get(b"G") else {
                continue;
            };
            let group = document.dereference(group).ok()?.1.as_stream().ok()?;
            if takes_from_page(document, group.dict.get(b"Resources").ok(), group)? {
                return None;
            }
        }
    }
    // So does a Type3 font with no resources of its own, for its glyphs.
    if let Ok(fonts) = slim.get(b"Font").and_then(Object::as_dict) {
        for (_, font) in fonts.iter() {
            let font = document.dereference(font).ok()?.1.as_dict().ok()?;
            let type3 =
                (font.get(b"Subtype").and_then(Object::as_name)).is_ok_and(|s| s == b"Type3");
            if !type3 {
                continue;
            }
            let Ok(own) = font.get(b"Resources") else {
                return None;
            };
            let procedures = font.get(b"CharProcs").and_then(|p| document.dereference(p));
            if let Ok((_, Object::Dictionary(procedures))) = procedures {
                for (_, glyph) in procedures.iter() {
                    let glyph = document.dereference(glyph).ok()?.1.as_stream().ok()?;
                    if takes_from_page(document, Some(own), glyph)? {
                        return None;
                    }
                }
            }
        }
    }
    Some(slim)
}

/// The resources of a form, a pattern, a soft mask's group or a Type3
/// font, `own`, with only the names its content streams use. `None` when
/// that cannot be said for certain.
pub(crate) fn named_by(
    document: &lopdf::Document,
    own: &lopdf::Dictionary,
    contents: &[&lopdf::Stream],
) -> Option<lopdf::Dictionary> {
    let mut used = Named::new();
    for stream in contents {
        for (category, names) in names_in(crate::objects::content_of(stream)?)? {
            // A category the stream's own resources do not have is looked
            // up in whatever draws it.
            if !own.has(category) {
                return None;
            }
            used.entry(category).or_default().extend(names);
        }
    }
    keep_named(document, own, &used)
}

/// The resource dictionary `page` draws with: its own, or the nearest one
/// up the page tree. `None` when there is none, or it cannot be read. The
/// walk is bounded, since a broken tree can lead round.
pub(crate) fn resources_of(
    document: &lopdf::Document,
    page: lopdf::ObjectId,
) -> Option<&lopdf::Dictionary> {
    let mut node = document.get_dictionary(page).ok()?;
    for _ in 0..64 {
        if let Ok(found) = node.get(b"Resources") {
            return document.dereference(found).ok()?.1.as_dict().ok();
        }
        let parent = node
            .get(b"Parent")
            .and_then(lopdf::Object::as_reference)
            .ok()?;
        node = document.get_dictionary(parent).ok()?;
    }
    None
}

/// Whether drawing `stream`, whose resources are `own`, may look a name up
/// in the page's resources. pdfium does so for a stream with no resources
/// of its own, and for a whole category that its own do not have, such as
/// its fonts. A stream that draws nothing, such as a check box's empty
/// "Off" appearance, takes nothing. `None` when that cannot be said for
/// certain.
fn takes_from_page(
    document: &lopdf::Document,
    own: Option<&lopdf::Object>,
    stream: &lopdf::Stream,
) -> Option<bool> {
    let content = crate::objects::content_of(stream)?;
    let Some(own) = own else {
        return Some(!content.iter().all(u8::is_ascii_whitespace));
    };
    let own = document.dereference(own).ok()?.1.as_dict().ok()?;
    Some(names_in(content)?.keys().any(|category| !own.has(category)))
}

/// The name a new file is offered under: `paper-edited.pdf` beside
/// `paper.pdf`, or whatever `how` says instead of "edited". What the name
/// adds to the file's own has a dash where `how` has a space, so that a
/// name has no space the file's own name did not have.
pub fn beside(path: &str, how: &str) -> String {
    let path = std::path::Path::new(path);
    let stem = path
        .file_stem()
        .map_or_else(|| "document".into(), |stem| stem.to_string_lossy());
    let how = how.split_whitespace().collect::<Vec<_>>().join("-");
    let name = format!("{stem}-{how}.pdf");
    match path.parent() {
        Some(folder) => folder.join(name).to_string_lossy().into_owned(),
        None => name,
    }
}

/// One chapter of a document, to be saved as a file of its own.
#[derive(Clone, Debug, PartialEq)]
pub struct Chapter {
    pub title: String,
    /// Its pages, one-based, up to the page before the next chapter's.
    pub pages: Vec<usize>,
    /// The page where the next chapter begins, and where on it, when its
    /// heading points to a place on the page. The page holds the end of
    /// this chapter too if [`ends_there`] says so.
    pub next: Option<(usize, Pin)>,
}

/// The chapters of a document with `pages` pages, read off its contents
/// (`headings`): each heading at the top level, with the pages from its own
/// to the page before the next one's. Where the top level has one heading,
/// usually the document's title, the headings under it are the chapters.
/// Pages before the first chapter are one more, "Front matter". Whether a
/// chapter also takes the page where the next one begins is decided by
/// [`cuts`].
pub fn chapters(headings: &[crate::render::Heading], pages: usize) -> Vec<Chapter> {
    // A heading at the top level counts only if it leads into the
    // document: a web link, a folder of them, or a heading past the last
    // page beside the title does not make the title one chapter of two. A
    // heading that only groups others leads where the first of them does
    // (`read_outline`), so a part that holds chapters counts.
    let counts = |heading: &crate::render::Heading| {
        heading.page.is_some_and(|page| (1..=pages).contains(&page))
    };
    // The top level is the shallowest that counts. Where only one heading
    // counts there, usually the document's title, the chapters are the
    // headings a level down.
    let shallowest = (headings.iter())
        .filter(|heading| counts(heading))
        .map(|heading| heading.depth)
        .min()
        .unwrap_or(0);
    let top = match (headings.iter())
        .filter(|heading| heading.depth == shallowest && counts(heading))
        .count()
    {
        1 => shallowest + 1,
        _ => shallowest,
    };
    // pdfium answers a destination written as a page number without
    // checking it, so a heading can lead past the last page.
    let mut starts: Vec<(usize, &str, Option<Pin>)> = (headings.iter())
        .filter(|heading| heading.depth == top && counts(heading))
        .filter_map(|heading| Some((heading.page?, heading.title.as_str(), heading.spot)))
        .collect();
    // In page order, and one chapter to a page: two headings on one
    // page are one chapter, under the first one's name.
    starts.sort_by_key(|(page, _, _)| *page);
    starts.dedup_by_key(|(page, _, _)| *page);
    if starts.first().is_some_and(|(page, _, _)| *page > 1) {
        starts.insert(0, (1, "Front matter", None));
    }
    let end = pages + 1;
    (starts.iter().enumerate())
        .map(|(at, (from, title, _))| {
            let next = starts.get(at + 1);
            Chapter {
                title: title.to_string(),
                pages: (*from..next.map_or(end, |(next, _, _)| *next)).collect(),
                next: next.and_then(|(page, _, spot)| Some((*page, (*spot)?))),
            }
        })
        .collect()
}

/// Where a new file begins for each of `chapters`: its title, its first
/// page (one-based), and whether that page is also the last page of the
/// chapter before, which then goes into both files. It reads the pages'
/// text, so it is called off the window's thread.
pub fn cuts(
    document: &dyn crate::render::PageSource,
    chapters: Vec<Chapter>,
) -> Vec<(String, usize, bool)> {
    let mut shared = false;
    (chapters.into_iter())
        .map(|chapter| {
            let starts = (chapter.title, chapter.pages[0], shared);
            shared = chapter
                .next
                .is_some_and(|(page, spot)| ends_there(document, page, spot));
            starts
        })
        .collect()
}

/// A heading as part of a file name: without the characters some systems
/// do not allow in one, with a dash for each run of spaces, and not too
/// long. A name may have at most 255 bytes on most systems, so 80
/// characters are also held to 200 bytes, which leaves room for the rest of
/// the name.
pub fn file_safe(title: &str) -> String {
    let kept: String = (title.chars())
        .map(|c| {
            if c.is_control() || "/\\:*?\"<>|".contains(c) {
                ' '
            } else {
                c
            }
        })
        .collect();
    let words: Vec<&str> = kept.split_whitespace().collect();
    let mut name = words.join("-");
    if let Some((cut, _)) = name.char_indices().nth(80) {
        name.truncate(cut);
    }
    while name.len() > 200 {
        name.pop();
    }
    name.trim_end_matches(['.', '-']).to_string()
}

/// Whether `page` (one-based) holds the end of a chapter as well as the
/// start of the next, whose heading points to `spot` on it. It does when
/// there is text above the heading. Lines that the pages around it repeat
/// at the same height, such as running heads, do not count, and neither
/// do lines with only a page number on them.
///
/// A page whose place for the heading is not known yet counts as holding
/// both, since a page saved twice loses nothing and a page left out does.
/// A page with no text, such as a scan, holds both when its heading is
/// further down than [`CHAPTER_AT_TOP`].
pub fn ends_there(document: &dyn crate::render::PageSource, page: usize, spot: Pin) -> bool {
    let text = document.text_of(page - 1);
    let Some(fraction) = document.place(page, spot) else {
        return true;
    };
    if lines(&text).is_empty() {
        return fraction > CHAPTER_AT_TOP;
    }
    let height = document.size_of(page - 1).height;
    let down = fraction * height;
    let around: Vec<PageText> = (page.saturating_sub(2)..=page + 2)
        .filter(|&near| near != page && near >= 1 && near <= document.pages())
        .map(|near| document.text_of(near - 1))
        .collect();
    text_above(&text, &around, down, height)
}

/// How far down its page, as a fraction of the page's height, a chapter's
/// heading may point on a page with no text and still begin the page.
const CHAPTER_AT_TOP: f64 = 0.15;

/// Whether `text` has a line above `down` points from the top of the page
/// that is not repeated at the same height on one of the pages `around` it
/// and that has more than a page number on it.
fn text_above(text: &PageText, around: &[PageText], down: f64, height: f64) -> bool {
    let near: Vec<Line> = around.iter().flat_map(lines).collect();
    let level = |line: &Line, other: &Line| (other.middle - line.middle).abs() <= SAME_HEIGHT;
    // A page number is one number written in digits and set as one, such
    // as "– 12 –" or "Page 12", or a bare "12" in the top or bottom
    // `MARGIN_BAND` of the page, or one the pages around have a page number
    // level with. The last line of a reference, "45–67.", is two numbers,
    // "mix" is a word, and a bare "12" or "1999." further down may end a
    // sentence.
    let page_number = |line: &Line| {
        let numbers = (line.exact.split(|c: char| !c.is_ascii_digit()))
            .filter(|run| !run.is_empty())
            .count();
        let bare = (line.exact.trim().trim_end_matches('.').chars()).all(|c| c.is_ascii_digit());
        let edge = line.middle < MARGIN_BAND * height || line.middle > (1.0 - MARGIN_BAND) * height;
        line.page_number
            && (numbers == 1 && (!bare || edge)
                || near
                    .iter()
                    .any(|other| other.page_number && level(line, other)))
    };
    // A line counts when its middle is above the place the heading points
    // to, which the heading's own line is not. A line that ends just below
    // that place still counts, since a page saved twice loses nothing.
    (lines(text).into_iter())
        .filter(|line| line.middle <= down && !page_number(line))
        .any(|line| {
            !near
                .iter()
                .any(|other| other.words == line.words && level(&line, other))
        })
}

/// One line of a page's text.
pub(crate) struct Line {
    /// The height of its middle, in points from the top of the page.
    pub(crate) middle: f64,
    /// Whether it holds only a page number: "12", "xii", "– 12 –" or
    /// "Page 12".
    pub(crate) page_number: bool,
    /// Its characters from left to right, without spaces and digits, so
    /// that a running head with a page number in it reads the same on
    /// every page.
    words: String,
    /// The same with its digits.
    pub(crate) exact: String,
    /// Where its characters are in the page's text.
    pub(crate) at: Vec<usize>,
    /// How tall its letters are, or 0 if it has none.
    tall: f32,
}

/// How tall a line's letters have to be for it to be a heading, which is
/// never a running head, although "Problem 1" at the top of one page and
/// "Problem 2" at the top of the next are alike: clearly taller than the
/// text in the middle of the page and of the pages `around` it, each
/// `height` points tall. The tallest type that a sixth of the letters there
/// are in counts, since a page of small type may have a head of the size the
/// text has on the page before.
pub(crate) fn heading_height(lines: &[Line], around: &[&[Line]], height: f64) -> f32 {
    let text = |lines: &[Line]| -> f32 {
        let mut tall: Vec<f32> = (lines.iter())
            .filter(|line| (0.18 * height..0.82 * height).contains(&line.middle))
            .flat_map(|line| std::iter::repeat_n(line.tall, line.words.len()))
            .filter(|&tall| tall > 0.0)
            .collect();
        tall.sort_by(|one, other| other.total_cmp(one));
        tall.get(tall.len() / 6).copied().unwrap_or_default()
    };
    let most = around
        .iter()
        .map(|lines| text(lines))
        .fold(text(lines), f32::max);
    match most > 0.0 {
        true => 1.15 * most,
        false => f32::MAX,
    }
}

impl Line {
    /// Whether it is words in type of [`heading_height`] or taller. No
    /// heading stands at the foot of a page, `height` points tall.
    pub(crate) fn is_heading(&self, tall: f32, height: f64) -> bool {
        !self.page_number && self.tall >= tall && self.middle < 0.5 * height
    }

    /// Whether two lines of numbers alone can be the page numbers of two
    /// pages. A page number may have a second number beside it, which is the
    /// same on both: "3/12" and "4/12", or "2-7" and "2-8". Where more of
    /// them differ, as in "987–991." and "79–94.", they end two references.
    fn counts_with(&self, other: &Line) -> bool {
        let numbers = |line: &Line| -> Vec<String> {
            (line.exact.split(|c: char| !c.is_ascii_digit()))
                .filter(|run| !run.is_empty())
                .map(str::to_string)
                .collect()
        };
        let (here, there) = (numbers(self), numbers(other));
        here.len().max(there.len()) <= 1
            || here.len() == there.len()
                && here.iter().zip(&there).filter(|(a, b)| a != b).count() <= 1
    }
}

/// Which characters of a page's text are a running head or a page number:
/// lines in the top or bottom [`MARGIN_BAND`] of the page, `height` points
/// tall, that one of the pages `around` it repeats at the same height, or
/// that hold only a page number where one of them has a page number at the
/// same height. A line longer than [`HEAD_AT_MOST`] characters has to be
/// repeated with its digits too: the first lines of the captions "Figure
/// 1. …" and "Figure 2. …" at the foot of two pages are not running heads.
#[cfg(test)]
pub(crate) fn furniture(text: &PageText, around: &[&PageText], height: f64) -> Vec<bool> {
    let around: Vec<Vec<Line>> = around.iter().map(|text| lines(text)).collect();
    let around: Vec<&[Line]> = around.iter().map(Vec::as_slice).collect();
    furniture_of(&lines(text), text.chars.len(), &around, height, false)
}

/// [`furniture`], of a page with `count` characters whose lines are
/// `lines`, among pages whose lines are `around`: each page's lines are
/// worked out once, though five pages ask for them.
///
/// With `ends`, the first and the last line of a full page may be furniture
/// wherever they are, since a small page set on a large sheet has them
/// further in. Without the page's own look they cannot be told from its
/// text, such as a total that is another one on each page, so a comparison
/// does not ask for them.
pub(crate) fn furniture_of(
    lines: &[Line],
    count: usize,
    around: &[&[Line]],
    height: f64,
    ends: bool,
) -> Vec<bool> {
    let near = || around.iter().flat_map(|lines| lines.iter());
    let mut out = vec![false; count];
    for (nth, line) in lines.iter().enumerate() {
        // On a page with little on it the first and the last are its text.
        let ends = ends && lines.len() >= 8 && (nth == 0 || nth + 1 == lines.len());
        let in_margin = line.middle < height * MARGIN_BAND
            || line.middle > height * (1.0 - MARGIN_BAND)
            || ends;
        let level = |other: &Line| (other.middle - line.middle).abs() <= SAME_HEIGHT;
        let repeated = || {
            let short = line.words.chars().count() <= HEAD_AT_MOST;
            near().any(|other| {
                other.words == line.words
                    && (short || other.exact == line.exact)
                    && level(other)
                    && (!line.page_number || line.counts_with(other))
            })
        };
        // A number alone, such as the last line of a reference "45–67.",
        // is a page number only where the pages around have one there too.
        let numbered = || {
            line.page_number
                && line.exact.chars().any(char::is_alphanumeric)
                && near().any(|other| other.page_number && level(other) && line.counts_with(other))
        };
        if in_margin && (numbered() || repeated()) {
            for &at in &line.at {
                out[at] = true;
            }
        }
    }
    out
}

/// The longest a running head can be whose digits change from page to
/// page, in characters other than spaces and digits.
const HEAD_AT_MOST: usize = 60;

/// How much of a page, from the top and from the bottom, may hold its
/// running heads and page numbers.
const MARGIN_BAND: f64 = 0.12;

/// Two lines are at the same height on two pages when their middles are
/// within this many points.
const SAME_HEIGHT: f64 = 2.0;

/// The lines of a page's text, from the top of the page down.
pub(crate) fn lines(text: &PageText) -> Vec<Line> {
    let middle = |cell: &Cell| f64::from(cell.top + cell.height / 2.0);
    let mut glyphs: Vec<(char, Cell, usize)> = (text.chars.iter().copied())
        .zip(text.boxes.iter().copied())
        .enumerate()
        .map(|(at, (character, cell))| (character, cell, at))
        .filter(|(_, cell, _)| cell.height > 0.0)
        .collect();
    glyphs.sort_by(|(_, one, _), (_, other, _)| middle(one).total_cmp(&middle(other)));
    // A character joins the line above when its middle is within half the
    // height of that line's first character.
    let mut grouped: Vec<Vec<(char, Cell, usize)>> = Vec::new();
    for glyph in glyphs {
        match grouped.last_mut() {
            Some(line)
                if middle(&glyph.1) - middle(&line[0].1) <= f64::from(line[0].1.height) / 2.0 =>
            {
                line.push(glyph)
            }
            _ => grouped.push(vec![glyph]),
        }
    }
    (grouped.into_iter())
        .map(|mut line| {
            line.sort_by(|(_, one, _), (_, other, _)| one.left.total_cmp(&other.left));
            let kept: String = (line.iter())
                .map(|(character, _, _)| character.to_ascii_lowercase())
                .filter(|character| character.is_alphanumeric())
                .collect();
            let mut tall: Vec<f32> = (line.iter())
                .filter(|(character, ..)| character.is_alphabetic())
                .map(|(_, cell, _)| cell.height)
                .collect();
            tall.sort_by(f32::total_cmp);
            let number = (kept.strip_prefix("page"))
                .or_else(|| kept.strip_prefix('p'))
                .filter(|rest| !rest.is_empty())
                .unwrap_or(&kept);
            Line {
                middle: middle(&line[0].1),
                page_number: number.chars().all(|c| c.is_ascii_digit())
                    || crate::labels::Style::RomanLower.read(number).is_some(),
                words: (line.iter())
                    .map(|(character, _, _)| *character)
                    .filter(|character| !character.is_whitespace() && !character.is_ascii_digit())
                    .collect(),
                exact: (line.iter())
                    .map(|(character, _, _)| *character)
                    .filter(|character| !character.is_whitespace())
                    .collect(),
                at: line.iter().map(|&(_, _, at)| at).collect(),
                tall: tall.get(tall.len() / 2).copied().unwrap_or_default(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_file_name_is_held_to_its_length_in_bytes() {
        let emoji = "\u{1f989}".repeat(80);
        let name = super::file_safe(&emoji);
        assert!(
            name.len() <= 200 && name.len().is_multiple_of(4),
            "{}",
            name.len()
        );
        assert_eq!(super::file_safe("A/B: c"), "A-B-c");
    }

    /// An untitled entry in the outline hides no chapters: its headings
    /// stand in its place.
    #[test]
    fn chapters_under_an_untitled_entry_are_found() {
        let document = crate::render::open(&crate::fixture::untitled_outline_pdf()).unwrap();
        let found = super::chapters(&document.outline(), document.pages());
        let titles: Vec<_> = found.iter().map(|chapter| chapter.title.as_str()).collect();
        assert_eq!(titles, ["Front matter", "One", "Two"]);
    }

    /// A heading that leads past the last page begins no chapter.
    #[test]
    fn a_heading_past_the_last_page_begins_no_chapter() {
        let heading = |title: &str, page| crate::render::Heading {
            title: title.into(),
            depth: 0,
            page: Some(page),
            offset: 0.0,
            spot: None,
        };
        let found = super::chapters(
            &[heading("One", 1), heading("Two", 5), heading("Lost", 501)],
            10,
        );
        let pages: Vec<_> = found.iter().map(|chapter| chapter.pages.clone()).collect();
        assert_eq!(pages, [(1..5).collect::<Vec<_>>(), (5..11).collect()]);
        // Nor does it make the title beside it a chapter of its own.
        let under = |title: &str, page| crate::render::Heading {
            depth: 1,
            ..heading(title, page)
        };
        let found = super::chapters(
            &[
                heading("Title", 1),
                under("One", 2),
                under("Two", 6),
                heading("Lost", 501),
            ],
            10,
        );
        let titles: Vec<_> = found.iter().map(|chapter| chapter.title.as_str()).collect();
        assert_eq!(titles, ["Front matter", "One", "Two"]);
        // Nor does a folder of web links, which leads nowhere either.
        let found = super::chapters(
            &[
                heading("Title", 1),
                under("One", 2),
                under("Two", 6),
                crate::render::Heading {
                    page: None,
                    ..heading("Links", 1)
                },
                crate::render::Heading {
                    page: None,
                    ..under("Website", 1)
                },
            ],
            10,
        );
        let titles: Vec<_> = found.iter().map(|chapter| chapter.title.as_str()).collect();
        assert_eq!(titles, ["Front matter", "One", "Two"]);
    }

    use super::*;

    /// A picture's RGB colour profile goes with it onto its page, and a
    /// grey one, which no longer describes pixels written as RGB, does not.
    #[test]
    fn a_picture_keeps_its_colour_profile() {
        use image::ImageEncoder;
        let colour_space = |kind: &[u8; 4]| {
            let mut profile = vec![0u8; 128];
            profile[16..20].copy_from_slice(kind);
            let mut png = Vec::new();
            let mut encoder = image::codecs::png::PngEncoder::new(&mut png);
            encoder.set_icc_profile(profile).expect("a profile");
            let pixels = vec![200u8; 40 * 20 * 3];
            (encoder.write_image(&pixels, 40, 20, image::ExtendedColorType::Rgb8)).expect("a PNG");
            let pdf = picture_pdf(&png, 10).expect("a page");
            let document = lopdf::Document::load_mem(&pdf).expect("read");
            let picture = (document.objects.values())
                .filter_map(|object| object.as_stream().ok())
                .find(|stream| {
                    stream.dict.get(b"Subtype").and_then(|s| s.as_name()).ok() == Some(b"Image")
                })
                .expect("a picture");
            match picture.dict.get(b"ColorSpace").expect("a colour space") {
                lopdf::Object::Array(space) => space[0].as_name().unwrap().to_vec(),
                other => other.as_name().unwrap().to_vec(),
            }
        };
        assert_eq!(colour_space(b"RGB "), b"ICCBased");
        assert_eq!(colour_space(b"GRAY"), b"DeviceRGB");
    }

    /// Pages put in order by pdfium keep the box and the turn they took
    /// from their branch of the page tree.
    #[test]
    fn pages_pdfium_puts_in_order_keep_their_boxes_and_turns() {
        let shown = |bytes: &[u8]| {
            let _library = crate::pdfium::library();
            let pdfium = crate::pdfium::pdfium().unwrap();
            let document = pdfium.load_pdf_from_byte_slice(bytes, None).unwrap();
            (document.pages().iter())
                .map(|page| {
                    let bounds = page.boundaries().bounding().unwrap().bounds;
                    (format!("{bounds:?}"), page.rotation().unwrap() as i32)
                })
                .collect::<Vec<_>>()
        };
        let bytes = std::fs::read(crate::fixture::inherited_pdf()).unwrap();
        let before = shown(&bytes);
        let order = [3, 0, 1, 2];
        let after = shown(&reorder(bytes, &order).unwrap());
        for (at, &page) in order.iter().enumerate() {
            assert_eq!(after[at], before[page], "page {}", page + 1);
        }
    }

    /// A page's text, from lines of words at a height each.
    fn page_of(lines: &[(&str, f32)]) -> PageText {
        let mut text = PageText::default();
        for (words, top) in lines {
            for (at, character) in words.chars().enumerate() {
                text.chars.push(character);
                text.boxes.push(Cell {
                    left: 72.0 + 6.0 * at as f32,
                    top: *top,
                    width: 6.0,
                    height: 10.0,
                });
            }
        }
        text
    }

    /// A running head and a page number in the margin are furniture, and
    /// the same words in the body, or a number alone there, are not.
    #[test]
    fn running_heads_and_page_numbers_in_the_margin_are_furniture() {
        let head = |number: &str| format!("{number}   A Paper by Some Authors");
        let before = page_of(&[(&head("11"), 40.0), ("Body.", 300.0), ("11", 760.0)]);
        let page = page_of(&[
            (&head("12"), 40.0),
            ("A Paper by Some Authors", 300.0),
            ("2023", 400.0),
            ("12", 760.0),
        ]);
        let skip = furniture(&page, &[&before], 792.0);
        let lines: Vec<String> = [&head("12"), "A Paper by Some Authors", "2023", "12"]
            .iter()
            .scan(0, |at, line| {
                let length = line.chars().count();
                let kept = (*at..*at + length).filter(|&i| !skip[i]).count();
                *at += length;
                Some(format!("{kept}/{length}"))
            })
            .collect();
        assert_eq!(lines, ["0/28", "23/23", "4/4", "0/2"]);
        // The first line of a caption at the foot of each page is not a
        // running foot, though the two differ only in their numbers.
        let caption = |number: &str| {
            format!("Figure {number}. Observed counts of values with smoothing (upper panel) and residuals (lower")
        };
        let before = page_of(&[(&caption("1"), 740.0)]);
        let page = page_of(&[(&caption("2"), 740.0)]);
        assert!(furniture(&page, &[&before], 792.0).iter().all(|skip| !skip));
        // A number alone at the foot, where the page before has none, is the
        // last line of a reference rather than a page number.
        let before = page_of(&[("Body.", 300.0)]);
        let page = page_of(&[("Body.", 300.0), ("45-67.", 760.0)]);
        assert!(furniture(&page, &[&before], 792.0).iter().all(|skip| !skip));
        // Nor where the page before ends in a reference as well, however alike
        // the two are.
        for last in ["987-991.", "14(1), 79-94."] {
            let before = page_of(&[("Body.", 300.0), (last, 760.0)]);
            let skip = furniture(&page, &[&before], 792.0);
            assert!(skip.iter().all(|skip| !skip), "{last}");
        }
        // A page number may say how many pages there are.
        let (before, page) = (page_of(&[("3/12", 760.0)]), page_of(&[("4/12", 760.0)]));
        assert!(furniture(&page, &[&before], 792.0).iter().all(|&skip| skip));
    }

    #[test]
    fn only_text_the_pages_around_do_not_repeat_ends_a_chapter_above_a_heading() {
        let head = |number: &str| format!("{number}   A Paper by Some Authors");
        let around = [
            page_of(&[(&head("11"), 40.0), ("Body text of page 11.", 100.0)]),
            page_of(&[(&head("13"), 40.0), ("Body text of page 13.", 100.0)]),
        ];
        // Under a running head and a page number, a heading far down the
        // page begins it.
        let opening = page_of(&[(&head("12"), 40.0), ("12", 20.0), ("Chapter", 300.0)]);
        assert!(!text_above(&opening, &around, 295.0, 792.0));
        // The end of the chapter before, above the heading, is shared.
        let shared = page_of(&[(&head("12"), 40.0), ("The end of it.", 200.0)]);
        assert!(text_above(&shared, &around, 295.0, 792.0));
        // Text below the heading does not count.
        assert!(!text_above(&shared, &around, 150.0, 792.0));
        // Nor does a page number, however it is written. One in roman
        // numerals is a page number where the pages around have one level
        // with it.
        for number in ["– 12 –", "Page 12", "p. 12"] {
            let opening = page_of(&[(number, 20.0), ("Chapter", 300.0)]);
            assert!(!text_above(&opening, &around, 295.0, 792.0), "{number}");
        }
        let numbered = [page_of(&[("xi", 20.0)]), page_of(&[("xiii", 20.0)])];
        let opening = page_of(&[("xii", 20.0), ("Chapter", 300.0)]);
        assert!(!text_above(&opening, &numbered, 295.0, 792.0));
        let numbered = [page_of(&[("11", 20.0)]), page_of(&[("13", 20.0)])];
        let opening = page_of(&[("12", 20.0), ("Chapter", 300.0)]);
        assert!(!text_above(&opening, &numbered, 295.0, 792.0));
        // The end of a reference, or a word that reads as a roman numeral,
        // is the chapter's last line.
        for last in ["xii", "45–67.", "mix", "12", "1999."] {
            let shared = page_of(&[(last, 200.0), ("Chapter", 300.0)]);
            assert!(text_above(&shared, &around, 295.0, 792.0), "{last}");
        }
        // A last line that reaches a little below the place the heading
        // points to still counts.
        let low = page_of(&[("The end of it.", 290.0), ("Chapter", 310.0)]);
        assert!(text_above(&low, &around, 297.0, 792.0));
    }

    /// The document's own pages, one-based, in this order.
    fn arranged(pages: &[usize]) -> Edit {
        let sheet = |page| Sheet {
            from: None,
            page,
            turn: 0,
        };
        Edit::Arrange(pages.iter().map(|&page| sheet(page)).collect())
    }

    #[test]
    fn a_removed_page_lands_on_the_one_after_it() {
        let moved = arranged(&[1, 4]).moved(4);
        assert_eq!(moved.0, vec![Some(0), None, None, Some(1)]);
        assert_eq!(moved.page(4), Some(2));
        assert_eq!(moved.landing(2), 2);
        // The last page gone, a reader on it lands on the last left.
        let moved = arranged(&[1, 2]).moved(3);
        assert_eq!(moved.landing(3), 2);
    }

    /// A page tree whose node is its own parent, with no resources on the
    /// way, is not walked for ever.
    #[test]
    fn a_page_tree_that_leads_round_has_no_resources() {
        let mut document = lopdf::Document::with_version("1.7");
        let tree = document.new_object_id();
        let page = document.add_object(lopdf::dictionary! { "Type" => "Page", "Parent" => tree });
        let node = lopdf::dictionary! { "Type" => "Pages", "Parent" => tree };
        document.objects.insert(tree, node.into());
        assert!(resources_of(&document, page).is_none());
    }

    #[test]
    fn moved_pages_are_followed_and_the_same_order_moves_nothing() {
        let moved = arranged(&[3, 1, 2]).moved(3);
        assert_eq!(moved.0, vec![Some(1), Some(2), Some(0)]);
        assert!(arranged(&[1, 2, 3, 4]).moves_nothing(4));
        assert!(!arranged(&[1, 3, 2, 4]).moves_nothing(4));
        assert!(!arranged(&[1, 2, 3]).moves_nothing(4));
    }

    #[test]
    fn added_pages_push_the_rest_along_and_undo_takes_them_out() {
        let mut edit = arranged(&[1, 2, 3]);
        if let Edit::Arrange(sheets) = &mut edit {
            let other = |page| Sheet {
                from: Some("other.pdf".into()),
                page,
                turn: 0,
            };
            sheets.splice(1..1, [other(1), other(2)]);
        }
        let moved = edit.moved(3);
        assert_eq!(moved.0, vec![Some(0), Some(3), Some(4)]);
        // Undone, the pages put in go nowhere, and the way back again is
        // the edit itself.
        let back = moved.inverse(5);
        assert_eq!(back.0, vec![Some(0), None, None, Some(1), Some(2)]);
        assert_eq!(back.inverse(3), moved);
    }

    #[test]
    fn a_removal_undone_puts_each_page_back() {
        let moved = arranged(&[1, 3, 5]).moved(5);
        assert_eq!(moved.inverse(3).0, vec![Some(0), Some(2), Some(4)]);
        assert_eq!(moved.inverse(3).inverse(5), moved);
    }

    /// A page that draws one font, `font`.
    fn page_with(font: lopdf::Dictionary) -> (lopdf::Document, lopdf::ObjectId) {
        use lopdf::{dictionary, Object, Stream};
        let mut document = lopdf::Document::with_version("1.7");
        let font = document.add_object(font);
        let content = b"BT /F1 12 Tf (a) Tj ET".to_vec();
        let content = document.add_object(Stream::new(dictionary! {}, content));
        let tree = document.new_object_id();
        let page = dictionary! {
            "Type" => "Page",
            "Parent" => tree,
            "Contents" => content,
            "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } },
        };
        let page = document.add_object(page);
        let kids = vec![Object::from(page)];
        let tree_dictionary = dictionary! { "Type" => "Pages", "Kids" => kids, "Count" => 1 };
        document
            .objects
            .insert(tree, Object::Dictionary(tree_dictionary));
        (document, page)
    }

    /// An annotation's appearance with resources of its own, but no fonts
    /// among them, takes a font from the page, so the page keeps its
    /// dictionary.
    #[test]
    fn an_appearance_that_names_what_its_own_resources_lack_keeps_the_page_whole() {
        use lopdf::{dictionary, Object, Stream};
        let plain =
            || dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" };
        for (resources, keeps) in [
            (dictionary! { "ProcSet" => vec![] }, true),
            (
                dictionary! { "Font" => dictionary! { "F1" => plain() } },
                false,
            ),
        ] {
            let (mut document, page) = page_with(plain());
            let appearance = Stream::new(
                dictionary! { "Subtype" => "Form", "Resources" => resources },
                b"BT /F1 9 Tf (a) Tj ET".to_vec(),
            );
            let appearance = document.add_object(appearance);
            let widget = document.add_object(dictionary! {
                "Subtype" => "Widget",
                "AP" => dictionary! { "N" => appearance },
            });
            document
                .get_object_mut(page)
                .and_then(Object::as_dict_mut)
                .unwrap()
                .set("Annots", vec![Object::from(widget)]);
            assert_eq!(slimmed(&document, page).is_none(), keeps);
        }
    }

    #[test]
    fn what_takes_its_names_from_the_page_keeps_the_page_whole() {
        use lopdf::{dictionary, Stream};
        let plain =
            || dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" };
        let (document, page) = page_with(plain());
        assert!(slimmed(&document, page).is_some());

        let type3 = dictionary! { "Type" => "Font", "Subtype" => "Type3" };
        let (document, page) = page_with(type3.clone());
        assert!(
            slimmed(&document, page).is_none(),
            "a Type3 font with no resources"
        );
        let mut own = type3;
        own.set("Resources", dictionary! {});
        let (document, page) = page_with(own);
        assert!(
            slimmed(&document, page).is_some(),
            "a Type3 font with its own"
        );

        let (mut document, page) = page_with(plain());
        let bare = document.add_object(Stream::new(dictionary! {}, b"0 0 m".to_vec()));
        let annotation =
            dictionary! { "Subtype" => "Highlight", "AP" => dictionary! { "N" => bare } };
        let annotation = document.add_object(annotation);
        let dictionary = document
            .get_object_mut(page)
            .and_then(|o| o.as_dict_mut())
            .unwrap();
        dictionary.set("Annots", vec![lopdf::Object::from(annotation)]);
        assert!(
            slimmed(&document, page).is_none(),
            "an appearance with no resources"
        );
        let stream = document
            .get_object_mut(bare)
            .and_then(|o| o.as_stream_mut())
            .unwrap();
        stream.set_content(b" \n".to_vec());
        assert!(
            slimmed(&document, page).is_some(),
            "an empty appearance takes nothing"
        );
    }

    /// A form with resources of its own, but no fonts among them, takes a
    /// font it names from the page, so the page keeps its dictionary. A
    /// form that names nothing its own resources lack does not.
    #[test]
    fn a_form_that_names_what_its_own_resources_lack_keeps_the_page_whole() {
        use lopdf::{dictionary, Object, Stream};
        let plain =
            || dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" };
        let with_form = |resources: lopdf::Dictionary, content: &[u8]| {
            let (mut document, page) = page_with(plain());
            let form = dictionary! { "Subtype" => "Form", "Resources" => resources };
            let form = document.add_object(Stream::new(form, content.to_vec()));
            let drawn = document.add_object(Stream::new(dictionary! {}, b"/Fm1 Do".to_vec()));
            let page_dictionary = document
                .get_object_mut(page)
                .and_then(|o| o.as_dict_mut())
                .unwrap();
            page_dictionary.set("Contents", drawn);
            let resources = page_dictionary
                .get_mut(b"Resources")
                .and_then(Object::as_dict_mut)
                .unwrap();
            resources.set("XObject", dictionary! { "Fm1" => form });
            (document, page)
        };
        let fonts = b"BT /F1 12 Tf (a) Tj ET";
        let (document, page) = with_form(dictionary! { "ProcSet" => vec![] }, fonts);
        assert!(slimmed(&document, page).is_none(), "a font from the page");
        let own = dictionary! { "Font" => dictionary! { "F1" => plain() } };
        let (document, page) = with_form(own, fonts);
        assert!(slimmed(&document, page).is_some(), "a font of its own");
        let (document, page) = with_form(dictionary! {}, b"0 0 m 1 1 l S");
        assert!(slimmed(&document, page).is_some(), "no names at all");
    }

    #[test]
    fn a_default_colour_space_and_a_soft_mask_are_kept() {
        use lopdf::{dictionary, Object, Stream};
        let plain =
            || dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" };
        let (mut document, page) = page_with(plain());
        let group = document.add_object(Stream::new(
            dictionary! { "Subtype" => "Form" },
            b"0 0 1 1 re f".to_vec(),
        ));
        let mask = dictionary! { "S" => "Luminosity", "G" => group };
        let resources = document
            .get_object_mut(page)
            .and_then(Object::as_dict_mut)
            .unwrap()
            .get_mut(b"Resources")
            .and_then(Object::as_dict_mut)
            .unwrap();
        resources.set("ColorSpace", dictionary! { "DefaultRGB" => "DeviceRGB" });
        let slim = slimmed(&document, page).unwrap();
        assert!(slim
            .get(b"ColorSpace")
            .unwrap()
            .as_dict()
            .unwrap()
            .has(b"DefaultRGB"));
        let resources = document
            .get_object_mut(page)
            .and_then(Object::as_dict_mut)
            .unwrap()
            .get_mut(b"Resources")
            .and_then(Object::as_dict_mut)
            .unwrap();
        resources.set(
            "ExtGState",
            dictionary! { "G1" => dictionary! { "SMask" => mask } },
        );
        let contents = document.get_page_contents(page)[0];
        let stream = document
            .get_object_mut(contents)
            .and_then(Object::as_stream_mut)
            .unwrap();
        stream.set_content(b"/G1 gs BT /F1 12 Tf (a) Tj ET".to_vec());
        assert!(
            slimmed(&document, page).is_none(),
            "a mask with no resources"
        );
    }

    #[test]
    fn content_lopdf_cannot_read_to_the_end_keeps_the_page_whole() {
        use lopdf::{dictionary, Object};
        let plain =
            || dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" };
        let (mut document, page) = page_with(plain());
        let contents = document.get_page_contents(page)[0];
        let stream = document
            .get_object_mut(contents)
            .and_then(Object::as_stream_mut)
            .unwrap();
        stream.set_content(b"BT /F1 12 Tf (a) Tj ET ] /F2 12 Tf".to_vec());
        assert!(slimmed(&document, page).is_none());
    }

    #[test]
    fn a_new_file_is_offered_beside_the_old() {
        // The folder is joined with the platform's own separator.
        let papers = |name: &str| {
            std::path::Path::new("/papers")
                .join(name)
                .to_string_lossy()
                .into_owned()
        };
        assert_eq!(
            beside("/papers/paper.pdf", "edited"),
            papers("paper-edited.pdf")
        );
        assert_eq!(
            beside("/papers/my paper.pdf", "compared with draft 2"),
            papers("my paper-compared-with-draft-2.pdf")
        );
    }
}
