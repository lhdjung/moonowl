//! Filling in a form: a value typed into a text field, a box or a radio
//! button clicked, or lines chosen in a list, written into the document.
//!
//! The change goes through pdfium's form-fill environment, as if the reader
//! had typed or clicked in a program built on pdfium. pdfium then writes
//! the field's value, draws the field's appearance again, and turns off the
//! other buttons of a radio group, which setting `/V` by hand does not do.

use crate::objects::Update;
use crate::render::Spot;
use lopdf::{Dictionary, Document, Object, ObjectId};
use pdfium_render::prelude::{
    PdfiumLibraryBindings, PdfiumLibraryBindingsAccessor, FPDF_ANNOTATION, FPDF_DOCUMENT,
    FPDF_FORMFILLINFO, FPDF_FORMHANDLE, FPDF_PAGE, FS_RECTF,
};

use std::collections::{BTreeMap, HashMap, HashSet};

/// What is done to a field.
#[derive(Clone, Debug, PartialEq)]
pub enum Fill {
    /// The text field's words replaced by these.
    Text(String),
    /// The check box or radio button clicked.
    Click,
    /// These lines of the list chosen and no others, each by its place and
    /// its label. A list that has another label at that place, as a newer
    /// draft of the document may, is left as it is.
    Choose(Vec<(usize, String)>),
}

/// Fill in the field at `spot` on `page` (one-based), and write the
/// document back. A signed document is written
/// as an incremental update, which a certification that allows form filling
/// accepts.
pub fn fill(path: &str, page: usize, spot: Spot, fill: Fill) -> Result<(), String> {
    crate::markup::rewrite(path, Update::Fields, |bytes| {
        let _library = crate::pdfium::library();
        let bindings = crate::pdfium::pdfium()?.bindings();
        let document = unsafe { bindings.FPDF_LoadMemDocument64(&bytes, None) };
        if document.is_null() {
            return Err(format!("{path} could not be read."));
        }
        let signed = crate::markup::signed(bindings, document);
        let filled = fill_in(bindings, document, page, spot, &fill)
            .and_then(|()| crate::arrange::save_raw(bindings, document, 0))
            .and_then(|bytes| {
                let pages = unsafe { bindings.FPDF_GetPageCount(document) } as usize;
                crate::markup::reads_back(bindings, &bytes, pages).map(|()| bytes)
            });
        unsafe { bindings.FPDF_CloseDocument(document) };
        Ok(crate::markup::Saved {
            bytes: filled?,
            signed,
        })
    })
}

fn fill_in(
    bindings: &dyn PdfiumLibraryBindings,
    document: FPDF_DOCUMENT,
    page: usize,
    spot: Spot,
    fill: &Fill,
) -> Result<(), String> {
    // pdfium keeps a pointer to this for as long as the environment lasts,
    // so it is boxed and outlives it. No callback is needed: nothing is
    // drawn or shown. pdfium-render makes an environment of its own for a
    // document it loads, but keeps its handle private, and its fields are
    // filled by writing `/V`, so this one is made here.
    // Every callback is left out, which pdfium allows: the struct is
    // pointers and function pointers, for which zero is none.
    let mut info = Box::new(FPDF_FORMFILLINFO {
        version: 2,
        xfa_disabled: 1,
        ..unsafe { std::mem::zeroed() }
    });
    let gone = || GONE.to_string();
    let form = unsafe { bindings.FPDFDOC_InitFormFillEnvironment(document, &mut *info) };
    if form.is_null() {
        return Err(gone());
    }
    let sheet = unsafe { bindings.FPDF_LoadPage(document, page.saturating_sub(1) as i32) };
    let done = match sheet.is_null() {
        true => Err(gone()),
        false => unsafe { fill_page(bindings, form, sheet, spot, fill) }.map_err(|e| e.to_string()),
    };
    unsafe {
        if !sheet.is_null() {
            bindings.FORM_OnBeforeClosePage(sheet, form);
            bindings.FPDF_ClosePage(sheet);
        }
        bindings.FPDFDOC_ExitFormFillEnvironment(form);
    }
    drop(info);
    done
}

/// The fill itself, on a page loaded into the form-fill environment.
/// Answers why not, if the field was not there or did not change.
unsafe fn fill_page(
    bindings: &dyn PdfiumLibraryBindings,
    form: FPDF_FORMHANDLE,
    sheet: FPDF_PAGE,
    spot: Spot,
    fill: &Fill,
) -> Result<(), &'static str> {
    unsafe {
        bindings.FORM_OnAfterLoadPage(sheet, form);
        let annotation = annotation_at(bindings, form, sheet, spot);
        if annotation.is_null() {
            return Err(GONE);
        }
        let done = match fill {
            Fill::Text(text) => {
                let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
                let focused = bindings.is_true(bindings.FORM_SetFocusedAnnot(form, annotation));
                if focused {
                    bindings.FORM_SelectAllText(form, sheet);
                    bindings.FORM_ReplaceSelection(form, sheet, wide.as_ptr());
                    bindings.FORM_ForceToKillFocus(form);
                    if !holds(bindings, form, annotation, text) {
                        bindings.FPDFPage_CloseAnnot(annotation);
                        return Err(TOO_LONG);
                    }
                }
                focused
            }
            Fill::Choose(chosen) => {
                let count = bindings.FPDFAnnot_GetOptionCount(form, annotation).max(0);
                let label = |at: i32| {
                    said(|buffer, length| {
                        bindings.FPDFAnnot_GetOptionLabel(form, annotation, at, buffer, length)
                    })
                };
                let wanted = |at: i32| chosen.iter().any(|(place, _)| *place == at as usize);
                let same = (chosen.iter())
                    .all(|(at, name)| *at < count as usize && label(*at as i32) == *name);
                if !same {
                    bindings.FPDFPage_CloseAnnot(annotation);
                    return Err(OTHER_LIST);
                }
                let focused = bindings.is_true(bindings.FORM_SetFocusedAnnot(form, annotation));
                for at in (0..count).filter(|_| focused) {
                    let on = bindings.is_true(bindings.FORM_IsIndexSelected(form, sheet, at));
                    // A drop-down list keeps its last choice until another is
                    // made, so taking that choice out first does nothing.
                    if on != wanted(at) {
                        bindings.FORM_SetIndexSelected(form, sheet, at, wanted(at).into());
                    }
                }
                bindings.FORM_ForceToKillFocus(form);
                let made = (0..count).filter(|&at| wanted(at)).all(|at| {
                    bindings.is_true(bindings.FPDFAnnot_IsOptionSelected(form, annotation, at))
                });
                if focused && !made {
                    bindings.FPDFPage_CloseAnnot(annotation);
                    return Err(NOT_CHOSEN);
                }
                focused
            }
            Fill::Click => {
                let mut rect = FS_RECTF {
                    left: 0.0,
                    top: 0.0,
                    right: 0.0,
                    bottom: 0.0,
                };
                let placed = bindings.is_true(bindings.FPDFAnnot_GetRect(annotation, &mut rect));
                // pdfium clicks whatever is at the point, which may be
                // another widget over this one, so the click counts only if
                // this box changed.
                let on = || bindings.is_true(bindings.FPDFAnnot_IsChecked(form, annotation));
                let was = on();
                if placed {
                    let x = f64::from(rect.left + rect.right) / 2.0;
                    let y = f64::from(rect.top + rect.bottom) / 2.0;
                    bindings.FORM_OnLButtonDown(form, sheet, 0, x, y);
                    bindings.FORM_OnLButtonUp(form, sheet, 0, x, y);
                }
                match placed {
                    false => false,
                    true if on() == was => {
                        bindings.FORM_ForceToKillFocus(form);
                        bindings.FPDFPage_CloseAnnot(annotation);
                        return Err(UNMOVED);
                    }
                    true => true,
                }
            }
        };
        // Leaving the field is what makes pdfium keep its value and
        // draw its appearance.
        bindings.FORM_ForceToKillFocus(form);
        bindings.FPDFPage_CloseAnnot(annotation);
        done.then_some(()).ok_or(GONE)
    }
}

const GONE: &str = "That field is no longer there.";
const UNMOVED: &str = "That box did not change.";
const OTHER_LIST: &str = "That list has changed. Choose from it again.";
const TOO_LONG: &str =
    "This field does not have room for all of that text, so nothing was written.";
const NOT_CHOSEN: &str = "That choice could not be made in this list.";

/// A string pdfium writes into a buffer, by `ask`, which answers its length
/// in bytes with the zero at its end.
fn said(ask: impl Fn(*mut u16, std::os::raw::c_ulong) -> std::os::raw::c_ulong) -> String {
    let length = ask(std::ptr::null_mut(), 0);
    let mut wide = vec![0u16; (length as usize).div_ceil(2)];
    if length > 0 {
        ask(wide.as_mut_ptr(), length);
    }
    let said = String::from_utf16_lossy(&wide);
    said.trim_end_matches('\0').to_string()
}

/// Whether the field keeps all of `typed`. pdfium cuts words longer than the
/// field's `/MaxLen` without a word. Spaces and line breaks are left out of
/// the count, since a field may write a line break in its own way.
unsafe fn holds(
    bindings: &dyn PdfiumLibraryBindings,
    form: FPDF_FORMHANDLE,
    annotation: FPDF_ANNOTATION,
    typed: &str,
) -> bool {
    let kept = said(|buffer, length| unsafe {
        bindings.FPDFAnnot_GetFormFieldValue(form, annotation, buffer, length)
    });
    let count = |words: &str| {
        (words.chars())
            .filter(|c| !c.is_whitespace() && !c.is_control())
            .count()
    };
    count(&kept) >= count(typed)
}

/// pdfium's `FPDF_ANNOT_WIDGET`, the subtype of a form field's annotation.
const WIDGET: i32 = 20;

/// pdfium's `FPDF_ANNOT_FLAG_HIDDEN` and `FPDF_ANNOT_FLAG_NOVIEW`: a widget
/// that is not shown, which is not offered as a field.
const UNSEEN: i32 = (1 << 1) | (1 << 5);

/// How far apart two rectangles' edges may be, in points, and still be one
/// widget's. pdfium writes numbers with fewer digits than some producers
/// do, so a rectangle read again after a full rewrite is a little off.
const SAME_PLACE: f32 = 0.01;

/// The field's annotation, found by its rectangle. It is usually still at
/// its place in the page's list, but a write that took out an annotation
/// before it, such as a highlight, has moved it up. A rectangle written
/// right to left or top to bottom is put in order first, as pdfium-render
/// puts the one in `spot` in order. Two widgets can share a rectangle, so
/// a widget of another field is passed over.
unsafe fn annotation_at(
    bindings: &dyn PdfiumLibraryBindings,
    form: FPDF_FORMHANDLE,
    sheet: FPDF_PAGE,
    spot: Spot,
) -> FPDF_ANNOTATION {
    unsafe {
        let field = |annotation: FPDF_ANNOTATION| {
            let name = said(|buffer, length| {
                bindings.FPDFAnnot_GetFormFieldName(form, annotation, buffer, length)
            });
            crate::pdfium::field_named(Some(&name))
        };
        let bounds = |annotation: FPDF_ANNOTATION| {
            let mut rect = FS_RECTF {
                left: 0.0,
                top: 0.0,
                right: 0.0,
                bottom: 0.0,
            };
            bindings
                .is_true(bindings.FPDFAnnot_GetRect(annotation, &mut rect))
                .then_some([
                    rect.left.min(rect.right),
                    rect.bottom.min(rect.top),
                    rect.left.max(rect.right),
                    rect.bottom.max(rect.top),
                ])
        };
        let same = |found: [f32; 4]| {
            (found.iter().zip(spot.bounds)).all(|(one, other)| (one - other).abs() <= SAME_PLACE)
        };
        let count = bindings.FPDFPage_GetAnnotCount(sheet).max(0) as usize;
        // Outward from its old place, nearest first, since a removal moves a
        // field by only a step or two.
        let mut order: Vec<usize> = (0..count).collect();
        order.sort_by_key(|&at| at.abs_diff(spot.index));
        for at in order {
            let annotation = bindings.FPDFPage_GetAnnot(sheet, at as i32);
            if annotation.is_null() {
                continue;
            }
            let widget = bindings.FPDFAnnot_GetSubtype(annotation) == WIDGET
                && bindings.FPDFAnnot_GetFlags(annotation) & UNSEEN == 0;
            if widget && bounds(annotation).is_some_and(same) && field(annotation) == spot.field {
                return annotation;
            }
            bindings.FPDFPage_CloseAnnot(annotation);
        }
        std::ptr::null_mut()
    }
}

/// The pages of a file with a form that were copied into another file, for
/// [`carry`].
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Copied {
    pub from: String,
    pub password: Option<String>,
    /// The stamp of the file as the pages were copied from it. A file that
    /// has changed since is not read.
    pub read: Option<crate::render::Stamp>,
    /// Each page as it is in the file and in the document, zero-based.
    pub pages: Vec<(usize, usize)>,
}

/// Give `document` the form fields of the pages `copied` into it. pdfium
/// copies the boxes on a page, but neither the form that lists them nor the
/// field a box belongs to, and without those a field can neither be filled
/// in nor is what was filled in drawn. Answers whether every field came
/// along.
pub(crate) fn carry(document: &mut Document, copied: &[Copied]) -> bool {
    let mut all = true;
    // Every file is tried, whatever became of the one before it.
    for file in copied {
        all &= carry_from(document, file).is_some();
    }
    all
}

fn carry_from(document: &mut Document, file: &Copied) -> Option<()> {
    let source = crate::objects::read_file(&file.from, file.password.as_deref()).ok()?;
    if crate::render::stamp_of(&file.from) != file.read {
        return None;
    }
    let form = source.catalog().ok()?.get(b"AcroForm").ok()?;
    let form = source.dereference(form).ok()?.1.as_dict().ok()?;
    let (theirs, ours) = (source.get_pages(), document.get_pages());
    // Where each object of the file is in the document.
    let mut made = HashMap::new();
    let mut fields = Vec::new();
    for &(from, to) in &file.pages {
        let page =
            |pages: &BTreeMap<u32, ObjectId>, at: usize| pages.get(&(at as u32 + 1)).copied();
        let boxes = annotations(&source, page(&theirs, from)?);
        let copies = annotations(document, page(&ours, to)?);
        // A box is known by its place in the page's list, which pdfium keeps.
        if boxes.len() != copies.len() {
            return None;
        }
        for (their, our) in boxes.iter().zip(&copies) {
            let (Ok(their), Ok(our)) = (their.as_reference(), our.as_reference()) else {
                continue;
            };
            let is_field = (source.get_dictionary(their))
                .and_then(|widget| widget.get(b"Subtype"))
                .and_then(Object::as_name)
                .is_ok_and(|kind| kind == b"Widget");
            // A signature does not hold in another file, so its field stays
            // behind. A page copied twice has the same boxes on both.
            if !is_field || is_signature(&source, their) || made.contains_key(&their) {
                continue;
            }
            made.insert(their, our);
            fields.extend(belongs(document, &source, (their, our), &mut made));
        }
    }
    // What a field takes from the form it is in, it is given itself.
    for &field in &fields {
        for key in [&b"DA"[..], b"Q"] {
            if let (Ok(given), Ok(field)) = (form.get(key), document.get_dictionary_mut(field)) {
                if !field.has(key) {
                    let given = source.dereference(given).map(|(_, given)| given.clone());
                    field.set(key, given.unwrap_or(Object::Null));
                }
            }
        }
    }
    let resources = brought(document, &source, form.get(b"DR").ok(), &mut made);
    let asks = (form.get(b"NeedAppearances").and_then(Object::as_bool)).unwrap_or(false);
    list(document, fields, resources, asks)
}

/// The annotations of `page`, as its list has them.
fn annotations(document: &Document, page: ObjectId) -> Vec<Object> {
    (document.get_dictionary(page))
        .and_then(|page| page.get(b"Annots"))
        .and_then(|list| document.dereference(list))
        .and_then(|(_, list)| list.as_array())
        .cloned()
        .unwrap_or_default()
}

/// Whether the field of `widget` is a signature's, which the widget or a
/// field above it says.
fn is_signature(source: &Document, widget: ObjectId) -> bool {
    let mut at = Some(widget);
    // No form is this deep, and one that leads round in a circle ends here.
    for _ in 0..32 {
        let Some(field) = at.and_then(|id| source.get_dictionary(id).ok()) else {
            return false;
        };
        if let Ok(kind) = field.get(b"FT").and_then(Object::as_name) {
            return kind == b"Sig";
        }
        at = field.get(b"Parent").and_then(Object::as_reference).ok();
    }
    false
}

/// The fields above the box `their`, whose copy is `our`, brought into the
/// document, each with the kids that came along. Answers the topmost, unless
/// it is there already.
fn belongs(
    document: &mut Document,
    source: &Document,
    (mut their, mut our): (ObjectId, ObjectId),
    made: &mut HashMap<ObjectId, ObjectId>,
) -> Option<ObjectId> {
    loop {
        let parent = (source.get_dictionary(their))
            .and_then(|field| field.get(b"Parent"))
            .and_then(Object::as_reference);
        let above = (parent.ok()).and_then(|id| Some((id, source.get_dictionary(id).ok()?)));
        let Some((parent, field)) = above else {
            document.get_dictionary_mut(our).ok()?.remove(b"Parent");
            return Some(our);
        };
        let known = made.get(&parent).copied();
        let copy = known.unwrap_or_else(|| document.add_object(Dictionary::new()));
        if known.is_none() {
            made.insert(parent, copy);
            let mut entries = Dictionary::new();
            for (key, value) in field.iter() {
                if key != b"Kids" && key != b"Parent" {
                    let value = brought(document, source, Some(value), made);
                    entries.set(key.clone(), value);
                }
            }
            entries.set("Kids", Vec::<Object>::new());
            document.objects.insert(copy, entries.into());
        }
        document.get_dictionary_mut(our).ok()?.set("Parent", copy);
        let kids = document.get_dictionary_mut(copy).ok()?.get_mut(b"Kids");
        kids.and_then(Object::as_array_mut).ok()?.push(our.into());
        if known.is_some() {
            return None;
        }
        (their, our) = (parent, copy);
    }
}

/// `object` of `source` with all it leads to, for the document. A page is
/// not brought along, and what names one names nothing.
fn brought(
    document: &mut Document,
    source: &Document,
    object: Option<&Object>,
    made: &mut HashMap<ObjectId, ObjectId>,
) -> Object {
    let mut entries = |entries: &Dictionary, document: &mut Document| {
        (entries.iter())
            .map(|(key, value)| (key.clone(), brought(document, source, Some(value), made)))
            .collect::<Dictionary>()
    };
    match object {
        Some(Object::Dictionary(dictionary)) => entries(dictionary, document).into(),
        Some(Object::Stream(stream)) => {
            let mut stream = stream.clone();
            stream.dict = entries(&stream.dict, document);
            stream.into()
        }
        Some(Object::Array(items)) => (items.iter())
            .map(|item| brought(document, source, Some(item), made))
            .collect::<Vec<_>>()
            .into(),
        Some(Object::Reference(id)) => {
            if let Some(&known) = made.get(id) {
                return known.into();
            }
            let Ok(there) = source.get_object(*id) else {
                return Object::Null;
            };
            let kind = there.as_dict().and_then(|there| there.get(b"Type"));
            if matches!(kind.and_then(Object::as_name), Ok(b"Page" | b"Pages")) {
                return Object::Null;
            }
            // Its place is taken first, since it can lead back to itself.
            let copy = document.add_object(Object::Null);
            made.insert(*id, copy);
            let there = brought(document, source, Some(there), made);
            document.objects.insert(copy, there);
            copy.into()
        }
        Some(other) => other.clone(),
        None => Object::Null,
    }
}

/// `fields` put into the document's form, which is made if there is none. A
/// name the form has already is numbered, since two fields of one name are
/// one field to a reader.
fn list(
    document: &mut Document,
    fields: Vec<ObjectId>,
    resources: Object,
    asks: bool,
) -> Option<()> {
    if fields.is_empty() {
        return Some(());
    }
    let form = document.catalog().ok()?.get(b"AcroForm").ok();
    let form = form.and_then(|form| document.dereference(form).ok()?.1.as_dict().ok());
    let mut form = form.cloned().unwrap_or_default();
    let resolved = |document: &Document, object: Option<&Object>| {
        object.and_then(|object| Some(document.dereference(object).ok()?.1.clone()))
    };
    let named = |document: &Document, field: ObjectId| {
        let name = document.get_dictionary(field).ok()?.get(b"T").ok()?;
        lopdf::decode_text_string(document.dereference(name).ok()?.1).ok()
    };
    let mut listed = match resolved(document, form.get(b"Fields").ok()) {
        Some(Object::Array(listed)) => listed,
        _ => Vec::new(),
    };
    let mut names: HashSet<String> = (listed.iter())
        .filter_map(|field| named(document, field.as_reference().ok()?))
        .collect();
    for field in fields {
        if let Some(name) = named(document, field) {
            let free = std::iter::once(name.clone())
                .chain((2..).map(|n| format!("{name} {n}")))
                .find(|name| !names.contains(name))?;
            if free != name {
                let field = document.get_dictionary_mut(field).ok()?;
                field.set("T", lopdf::text_string(&free));
            }
            names.insert(free);
        }
        listed.push(field.into());
    }
    form.set("Fields", listed);
    // The fonts a field is written in, by the kind of resource and its name.
    // ponytail: a name both forms use stays the document's, so a field that
    // came along is written in that font when it is next filled in.
    let mut ours = match resolved(document, form.get(b"DR").ok()) {
        Some(Object::Dictionary(ours)) => ours,
        _ => Dictionary::new(),
    };
    if let Some(Object::Dictionary(theirs)) = resolved(document, Some(&resources)) {
        for (kind, theirs) in theirs.iter() {
            let theirs = resolved(document, Some(theirs))?;
            match (resolved(document, ours.get(kind).ok()), theirs) {
                (Some(Object::Dictionary(mut held)), Object::Dictionary(theirs)) => {
                    for (name, resource) in theirs.iter() {
                        if !held.has(name) {
                            held.set(name.clone(), resource.clone());
                        }
                    }
                    ours.set(kind.clone(), held);
                }
                (None, theirs) => ours.set(kind.clone(), theirs),
                _ => {}
            }
        }
        form.set("DR", ours);
    }
    if asks {
        form.set("NeedAppearances", true);
    }
    document.catalog_mut().ok()?.set("AcroForm", form);
    Some(())
}

#[cfg(test)]
mod lists {
    use super::{fill, Fill};
    use crate::render::{Field, FieldKind};

    fn lists_in(name: &str) -> String {
        let dir = std::env::temp_dir().join(format!("moonowl-lists-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("lists.pdf");
        std::fs::copy(crate::fixture::form_lists_pdf(), &path).unwrap();
        path.to_string_lossy().into_owned()
    }

    fn read(path: &str) -> Vec<Field> {
        crate::render::open(path).unwrap().fields_of(0)
    }

    fn choose(path: &str, at: usize, labels: &[&str]) -> Result<(), String> {
        let field = &read(path)[at];
        let chosen = (field.choices.iter().enumerate())
            .filter(|(_, choice)| labels.contains(&choice.label.as_str()))
            .map(|(at, choice)| (at, choice.label.clone()))
            .collect();
        fill(path, 1, field.spot, Fill::Choose(chosen))
    }

    #[test]
    fn lists_are_read_with_what_is_chosen() {
        let list = |several, typed| FieldKind::List { several, typed };
        let read: Vec<_> = (read(&lists_in("read")).into_iter())
            .map(|field| (field.kind, field.value, field.choices.len()))
            .collect();
        assert_eq!(
            read,
            [
                (list(false, false), "Germany".to_string(), 3),
                (list(false, true), String::new(), 2),
                (list(false, false), "Green".to_string(), 3),
                (list(true, false), "English".to_string(), 3),
            ],
            "the read-only list is left out"
        );
    }

    #[test]
    fn what_is_chosen_in_a_list_is_written() {
        let path = lists_in("chosen");
        for (at, labels) in [
            (0, &["Poland"][..]),
            (0, &["France"]),
            (1, &["Prof."]),
            (2, &["Red"]),
            (2, &["Blue"]),
            (3, &["German", "Polish"]),
            (3, &["English", "Polish"]),
            (3, &[]),
        ] {
            choose(&path, at, labels).unwrap_or_else(|e| panic!("{labels:?}: {e}"));
            assert_eq!(read(&path)[at].value, labels.join(", "));
        }
        // The value of its own is what the file holds, not the label.
        let file = lopdf::Document::load(&path).unwrap();
        let held = file.objects.values().any(|object| {
            object.as_dict().is_ok_and(|field| {
                field.get(b"T").and_then(|t| t.as_str()).ok() == Some(b"Country")
                    && field.get(b"V").and_then(|v| v.as_str()).ok() == Some(b"fr")
            })
        });
        assert!(held);
    }

    #[test]
    fn words_not_in_the_list_go_into_one_that_takes_them() {
        let path = lists_in("typed");
        let spot = read(&path)[1].spot;
        fill(&path, 1, spot, Fill::Text("Dame".into())).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert!(String::from_utf8_lossy(&bytes).contains("(Dame)"));
    }

    /// A choice made in one draft is not made in another whose list has
    /// other lines in it.
    #[test]
    fn a_list_with_other_lines_is_left_as_it_is() {
        let path = lists_in("other");
        let spot = read(&path)[0].spot;
        let before = std::fs::read(&path).unwrap();
        for (at, label) in [(2, "Peru"), (9, "Poland")] {
            let refused = fill(&path, 1, spot, Fill::Choose(vec![(at, label.into())]));
            assert_eq!(refused, Err(super::OTHER_LIST.into()));
        }
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
}
