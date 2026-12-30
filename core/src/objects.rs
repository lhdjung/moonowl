//! The document's own objects, read and written through lopdf, for what
//! pdfium cannot write: an incremental update, a smaller file, a copy with
//! a password, and the document's details. A PNG is made into a page here
//! too, because decoding it takes as much memory as lopdf does. This is
//! also the app's second process ([`APART`]), which makes the copies
//! Export writes whole and saves pictures and attached files.
//!
//! pdfium does the editing and saves the whole document. What happens here
//! comes after, on pdfium's bytes, and every function falls back to those
//! bytes when lopdf cannot read them or the result does not check out:
//! lopdf is less forgiving of a broken file than pdfium is.
//!
//! **The work is done in a process of its own.** The memory lopdf uses
//! stays with the process that used it, even once it is freed: a 34MB scan
//! leaves the process 120MB larger, and handing the memory back to the
//! system (`malloc_zone_pressure_relief`) frees none of it. So the app runs
//! its own executable with [`APART`] as its argument, sends it a [`Work`]
//! and the document, and reads back the result; the memory goes when that
//! process ends. Where that process cannot be started, and under
//! `cargo test`, the work is done here, up to [`LIMIT`].

use lopdf::{Document, Object, ObjectId};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::path::PathBuf;

/// The largest document lopdf works on inside the app's own process. A
/// larger one is written as pdfium saved it. An incremental update, which
/// is how a signed document is changed, is made whatever the size, since
/// the other way to change the document breaks its signature. See the
/// module's comment for why the size matters.
pub const LIMIT: usize = 10 * 1024 * 1024;

/// The argument that makes the app's executable do one piece of lopdf work
/// and end. See [`serve`].
pub const APART: &str = "--lopdf-work";

/// The executable that does the work, once the app has named it. Until then
/// the work is done in this process. Beside it, when the executable was
/// last changed, as it was at start.
static HELPER: std::sync::OnceLock<(PathBuf, Option<std::time::SystemTime>)> =
    std::sync::OnceLock::new();

/// When `executable` was last changed, if the disk says.
fn changed_at(executable: &std::path::Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(executable)
        .and_then(|file| file.modified())
        .ok()
}

/// The most that one stream of objects may unpack to as a document is read.
/// Programs put a few hundred objects into each, so a real one is far
/// smaller, while a file of two kilobytes can hold one that unpacks to
/// gigabytes.
const PACKED_MOST: usize = 64 << 20;

/// How every document is read: with no stream of objects larger than
/// [`PACKED_MOST`]. lopdf leaves out one that is, which [`read_whole`]
/// notices.
fn bounded(password: Option<&str>) -> lopdf::LoadOptions {
    let mut options = lopdf::LoadOptions::with_max_decompressed_size(PACKED_MOST);
    options.password = password.map(str::to_string);
    options
}

fn read_bytes(bytes: &[u8]) -> lopdf::Result<Document> {
    Document::load_mem_with_options(bytes, bounded(None))
}

pub(crate) fn read_file(path: &str, password: Option<&str>) -> lopdf::Result<Document> {
    Document::load_with_options(path, bounded(password))
}

/// Do lopdf's work in a process of its own, by running `executable` with
/// [`APART`]. The app names itself at start; a test names the binary cargo
/// built.
pub fn work_apart(executable: PathBuf) {
    let changed = changed_at(&executable);
    let _ = HELPER.set((executable, changed));
}

/// What is done to a document through lopdf, written out so that another
/// process can do it. Everything here is optional, and is done in this
/// order.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Work {
    /// The pages put in this order, by where each was
    /// (`arrange::put_in_order`). Empty leaves them as they are.
    pub order: Vec<usize>,
    /// These pages (zero-based, in their order after `order`) keep only the
    /// resources their content uses (`arrange::slim_pages`): every page of a
    /// new file, and only the pages put in from another file when the
    /// document itself is written.
    pub slim: Vec<usize>,
    /// The form fields of these pages, copied from other files, are given to
    /// the document (`forms::carry`).
    pub forms: Vec<crate::forms::Copied>,
    /// Every page keeps the label it had before this edit
    /// (`labels::follow`). The number is how many pages the document had
    /// before it, which an arrangement does not say for itself.
    pub follow: Option<(crate::arrange::Edit, usize)>,
    /// The label of each page of a new file, empty for a page that had none
    /// in the file it came from (`labels::give`).
    pub labels: Vec<String>,
    /// What led to removed pages is taken out (`outline::forget_gone`).
    pub forget: bool,
    /// These headings are written as the outline (`outline::write`).
    pub outline: Vec<crate::outline::Entry>,
    /// These headings, of pages put in from other files, go among the
    /// headings the document has (`outline::add`).
    pub headings: Vec<crate::outline::Entry>,
    /// These links are pointed at their pages again (`outline::relink`).
    pub relink: Vec<crate::outline::Relink>,
    /// Every other link on these pages (zero-based, as `slim`) loses a
    /// destination within the file, which would be looked up in this
    /// file's names and not in those of the file the page came from.
    pub unnamed: Vec<usize>,
    /// The pages from this one (one-based) on numbered as this label begins
    /// (`labels::number_from`).
    pub number: Option<(usize, String, Option<usize>)>,
    /// The title, author and subject written into `/Info`.
    pub details: Option<Details>,
    /// The form and any certification are taken out of the catalog, for a
    /// copy whose fields are drawn into its pages.
    pub unform: bool,
    /// Adobe's usage rights are taken out of the catalog, for a document
    /// written whole, where their signature no longer holds and Adobe
    /// Reader would say the document was changed.
    pub unrights: bool,
    /// Objects that are the same are written once (`merge_twins`).
    pub merge: bool,
    /// Annotations that no page has any more leave the structure tree
    /// (`outline::forget_annotations`) and the file, for a copy that leaves
    /// them out. The document is then always written.
    pub untag: bool,
    /// Pictures larger than a page this long, in points, at
    /// [`SMALLER_DPI`] are scaled down and written as JPEG
    /// ([`shrink_pictures`]).
    pub shrink: Option<f64>,
    /// Pages were redacted (`crate::redact`): each loses its thumbnail and
    /// anything else it says about what was on it, and every page keeps
    /// only the resources its content uses ([`redacted`]). The structure
    /// tree goes, since it can quote the words taken out. A copy that could
    /// still hold what a redacted page drew is refused in
    /// [`Done::refused`].
    pub redacted: Option<Redacted>,
}

/// The pages of a redacted copy, and the document it was made from. See
/// [`Work::redacted`].
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Redacted {
    /// The redacted pages, zero-based.
    pub pages: Vec<usize>,
    /// How many pages pdfium counts. lopdf leaves out a page the page tree
    /// counts but the file does not have, and would then take one page for
    /// another, so a document it counts differently is refused.
    pub count: usize,
    /// The document the copy was made from, read again for the pictures
    /// its redacted pages could draw. pdfium keeps every object's number
    /// when it saves, so these are found in the copy by their numbers.
    pub from: String,
    /// The stamp of the file at `from` as the copy was made from it. A
    /// file that has changed since is not read.
    pub read: Option<crate::render::Stamp>,
}

/// What the work found, beside the document it wrote.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Done {
    /// Whether the document carries a digital signature ([`signed`]).
    pub signed: bool,
    /// How many headings were taken out by `forget`.
    pub forgot: usize,
    /// Whether some link of `relink` was not where it should be, and so
    /// was not written.
    pub links_lost: bool,
    /// Whether some form field of `forms` could not be brought along.
    pub fields_lost: bool,
    /// Whether the pages were put in `order`.
    pub ordered: bool,
    /// Why the pages could not be numbered as asked, if they could not.
    pub refused: Option<String>,
    /// How many replies to annotations taken out before were taken out
    /// too, where pdfium could not follow them ([`Work::untag`]).
    pub replies: usize,
    /// What a redacted copy still carries outside its pages' content, in
    /// words ([`Work::redacted`]).
    pub kept: Vec<String>,
}

impl Work {
    /// Do the work on `document`. Answers whether anything was changed.
    /// `limit` is the most bytes a picture may take decoded, as it is for
    /// the document in [`rework_here`].
    fn apply(&self, document: &mut Document, done: &mut Done, limit: usize) -> bool {
        done.signed = signed(document);
        let mut changed = false;
        // First, since everything after it counts pages in their new order.
        // Nothing after it can run on pages still in the old order, so an
        // order that could not be applied ends the work here, and the
        // caller hands the document back as it was.
        if !self.order.is_empty() {
            done.ordered = crate::arrange::put_in_order(document, &self.order);
            if !done.ordered {
                return false;
            }
            changed = true;
        }
        if !self.slim.is_empty() {
            crate::arrange::slim_pages(document, &self.slim);
            changed |= crate::arrange::own_annotations(document);
            changed |= crate::arrange::own_popups(document, &self.slim);
        }
        // By the places of the annotations too, as `relink` is.
        if !self.forms.is_empty() {
            done.fields_lost = !crate::forms::carry(document, &self.forms);
            changed = true;
        }
        if let Some((edit, had)) = &self.follow {
            changed |= crate::labels::follow(document, &edit.moved(*had));
        }
        changed |= crate::labels::give(document, &self.labels);
        // Before `forget`, which takes links off pages and so moves the
        // links after them, while `relink` finds a link by its place.
        let written = crate::outline::relink(document, &self.relink, &self.unnamed);
        done.links_lost = written < self.relink.len();
        changed |= written > 0;
        if self.forget {
            done.forgot = crate::outline::forget_gone(document);
            changed |= done.forgot > 0;
        }
        changed |= crate::outline::write(document, &self.outline);
        changed |= crate::outline::add(document, &self.headings);
        if let Some((page, typed, printed)) = &self.number {
            match crate::labels::number_from(document, page.saturating_sub(1), typed, *printed) {
                Ok(()) => changed = true,
                Err(refused) => done.refused = Some(refused),
            }
        }
        if let Some(details) = &self.details {
            set_details(document, details);
            changed = true;
        }
        if let Ok(catalog) = document.catalog_mut() {
            if self.unform {
                changed |= catalog.remove(b"AcroForm").is_some();
            }
            if self.unform || self.unrights {
                changed |= catalog.remove(b"Perms").is_some();
            }
        }
        if self.merge {
            changed |= merge_twins(document);
        }
        if let Some(asked) = &self.redacted {
            redacted(document, asked, done);
            changed = true;
        }
        // pdfium's save keeps the annotations a copy left out, as objects
        // that nothing refers to. Only this write drops them, so the
        // document counts as changed and is always written.
        if self.untag {
            done.replies = crate::outline::forget_annotations(document);
            changed = true;
        }
        if let Some(longest) = self.shrink {
            changed |= shrink_pictures(document, longest, limit);
        }
        changed
    }
}

/// The pages `asked` names left with nothing that says what was on them
/// before they were redacted. See [`Work::redacted`].
///
/// Every page of the copy keeps only the resources its content uses, as a
/// new file's pages do (`arrange::slim_pages`), and the page tree hands
/// none down. Otherwise a resource dictionary that a redacted page shares
/// with other pages, as scans often do, would keep its picture in the file.
/// For the same reason, every form, pattern, soft mask and Type3 font that
/// is drawn keeps only the resources its own content uses.
/// A content stream of the original that is still on a redacted page keeps
/// only the operators the picture is placed by ([`only_state_kept`]).
/// A page whose content cannot be read keeps a copy of all its resources,
/// and the copy is refused if they still reach a picture, a form or a
/// tiling pattern that a redacted page could draw in the document it was
/// made from.
fn redacted(document: &mut Document, asked: &Redacted, done: &mut Done) {
    let unsafe_copy = |done: &mut Done| {
        done.refused = Some("The redacted copy could not be made safely.".into());
    };
    // Read first and compared after, so that a file replaced while it is
    // read is not taken for the one the areas were drawn on.
    let original = read_file(&asked.from, None).ok();
    if crate::render::stamp_of(&asked.from) != asked.read {
        done.refused = Some("The document changed on disk. Check the areas and save again.".into());
        return;
    }
    let Some(original) = original else {
        return unsafe_copy(done);
    };
    if original.get_pages().len() != asked.count || document.get_pages().len() != asked.count {
        return unsafe_copy(done);
    }
    // A table rebuilt by scanning the file can give a number to another
    // object than pdfium does, and the checks below go by numbers.
    if original.xref_recovery == Some(lopdf::xref::XrefRecovery::Reconstructed) {
        return unsafe_copy(done);
    }
    // An object left out could be what names a redacted page's picture.
    if !read_whole(&original) {
        return unsafe_copy(done);
    }
    // What the redacted pages name for their marked content, which can
    // hold their words as alternate text.
    let marked: Vec<Object> = {
        let pages: Vec<ObjectId> = original.get_pages().into_values().collect();
        (asked.pages.iter())
            .filter_map(|&at| crate::arrange::resources_of(&original, *pages.get(at)?))
            .flat_map(|resources| properties_of(&original, resources))
            .map(|mut named| {
                // pdfium writes every generation as 0.
                each_reference(&mut named, &mut |(_, generation)| *generation = 0);
                named
            })
            .collect()
    };
    let before: std::collections::HashSet<u32> = {
        let pages: Vec<ObjectId> = original.get_pages().into_values().collect();
        let roots: Vec<Object> = (asked.pages.iter())
            .filter_map(|&at| crate::arrange::resources_of(&original, *pages.get(at)?))
            .flat_map(|resources| drawable(&original, resources))
            .collect();
        let pictures = reached_from(&original, roots.iter().collect());
        (pictures.into_iter())
            .filter(|id| {
                let Ok(stream) = original.get_object(*id).and_then(Object::as_stream) else {
                    return false;
                };
                // A picture, a form, or a tiling pattern, which draws as a
                // form does.
                let subtype = stream.dict.get(b"Subtype").and_then(Object::as_name);
                let tiled = stream.dict.get(b"PatternType").and_then(Object::as_i64);
                matches!(subtype, Ok(b"Image" | b"Form")) || matches!(tiled, Ok(1))
            })
            .map(|(number, _)| number)
            .collect()
    };
    // pdfium rewrites only the content streams it took page objects out
    // of, so any other stays on a redacted page as it was, only compressed.
    // By number alone, since pdfium writes every generation as 0, and page
    // by page, since a number it no longer uses may go to a new stream.
    let as_they_were: std::collections::HashMap<usize, Streams> = {
        let pages: Vec<ObjectId> = original.get_pages().into_values().collect();
        (asked.pages.iter())
            .filter_map(|&at| {
                let streams = original.get_page_contents(*pages.get(at)?).into_iter();
                let streams = streams.filter_map(|id| {
                    let stream = original.get_object(id).ok()?.as_stream().ok()?;
                    Some((id.0, content_of(stream)))
                });
                Some((at, streams.collect()))
            })
            .collect()
    };
    drop(original);

    let pages: Vec<ObjectId> = document.get_pages().into_values().collect();
    let mut used = Vec::new();
    for (at, &page) in pages.iter().enumerate() {
        let redacted = asked.pages.contains(&at);
        if (as_they_were.get(&at)).is_some_and(|were| !only_state_kept(document, page, were)) {
            done.refused = Some(format!("Page {} could not be redacted safely.", at + 1));
            return;
        }
        let resources = match crate::arrange::slimmed(document, page) {
            Some(resources) => {
                used.extend(drawable(document, &resources));
                resources
            }
            None if redacted => {
                done.refused = Some(format!("Page {} could not be redacted safely.", at + 1));
                return;
            }
            None => match crate::arrange::resources_of(document, page) {
                Some(resources) => {
                    if properties_of(document, resources).any(|named| marked.contains(&named)) {
                        done.refused = Some(
                            "A page that could not be read still names marked content \
                             from a redacted page, so the copy could not be made safely."
                                .into(),
                        );
                        return;
                    }
                    resources.clone()
                }
                None => continue,
            },
        };
        if let Ok(page) = document.get_dictionary_mut(page) {
            page.set("Resources", Object::Dictionary(resources));
            // A page's associated files and its actions can carry what was
            // on it as well as its thumbnail can.
            if redacted {
                for key in [&b"Thumb"[..], b"Metadata", b"StructParents", b"AF", b"AA"] {
                    page.remove(key);
                }
            }
        }
    }
    crate::arrange::hand_nothing_down(document);
    // The document's XMP can hold a picture of its first page.
    if let Ok(catalog) = document.catalog_mut() {
        catalog.remove(b"StructTreeRoot");
        catalog.remove(b"MarkInfo");
        catalog.remove(b"Metadata");
    }
    // A bookmark's `/SE` and a PDF 2.0 action's `/SD` also lead into the
    // structure tree, whose alternate text can repeat what was blacked out.
    // A program's private data, such as Illustrator's, can hold every page
    // as it was drawn, wherever it is kept, so it goes from the document,
    // from every page and from every form.
    for object in document.objects.values_mut() {
        forget_structure(object);
    }
    // Every annotation's appearance is drawn too, and may draw a picture.
    for &page in &pages {
        let annotations = (document.get_dictionary(page))
            .and_then(|page| page.get(b"Annots"))
            .and_then(|annotations| document.dereference(annotations))
            .and_then(|(_, annotations)| annotations.as_array());
        for annotation in annotations.into_iter().flatten() {
            let appearance = (document.dereference(annotation))
                .and_then(|(_, annotation)| annotation.as_dict())
                .and_then(|annotation| annotation.get(b"AP"));
            used.extend(appearance.ok().cloned());
        }
    }
    let used = drawn_from(document, used);
    let kept = reached_from(document, document.trailer.iter().map(|(_, v)| v).collect());
    let structure = |id: &ObjectId| {
        document.get_dictionary(*id).is_ok_and(|dictionary| {
            let kind = dictionary.get(b"Type").and_then(Object::as_name);
            let element = dictionary.get(b"S").and_then(Object::as_name).is_ok()
                && dictionary.get(b"P").and_then(Object::as_reference).is_ok();
            matches!(kind, Ok(b"StructTreeRoot" | b"StructElem")) || (kind.is_err() && element)
        })
    };
    if kept.iter().any(structure) {
        done.refused = Some(
            "Something in the document still leads to its tagged structure, \
             so the copy could not be made safely."
                .into(),
        );
        return;
    }
    if (kept.iter()).any(|id| !used.contains(id) && before.contains(&id.0)) {
        done.refused = Some(
            "A page that could not be read still names a picture from a redacted page, \
             so the copy could not be made safely."
                .into(),
        );
        return;
    }
    done.kept = kept_outside(document, &kept);
}

/// What a redacted copy still carries outside its pages' content, as it
/// was, that can repeat what was blacked out, in words. The headings and
/// the words of annotations are said by `redact::still_in`.
fn kept_outside(document: &Document, kept: &std::collections::HashSet<ObjectId>) -> Vec<String> {
    fn resolved<'a>(document: &'a Document, object: &'a Object) -> Option<&'a Object> {
        document.dereference(object).ok().map(|(_, object)| object)
    }
    fn entry<'a>(
        document: &'a Document,
        dictionary: Option<&'a lopdf::Dictionary>,
        key: &[u8],
    ) -> Option<&'a Object> {
        resolved(document, dictionary?.get(key).ok()?)
    }
    let mut said = Vec::new();
    // Every detail but the dates and the program that wrote the file, which
    // the copy's saving changes anyway. A custom key, such as Word's
    // /Company, counts too.
    let info = (document.trailer.get(b"Info").ok())
        .and_then(|info| resolved(document, info))
        .and_then(|info| info.as_dict().ok());
    let written = |(key, value): (&Vec<u8>, &Object)| {
        !matches!(
            key.as_slice(),
            b"Producer" | b"CreationDate" | b"ModDate" | b"Trapped"
        ) && (resolved(document, value).and_then(|value| value.as_str().ok()))
            .is_some_and(|value| !value.iter().all(|b| b.is_ascii_whitespace() || *b == 0))
    };
    if info.is_some_and(|info| info.iter().any(written)) {
        said.push("its details, such as its title".to_string());
    }
    let catalog = document.catalog().ok();
    let fields = entry(
        document,
        entry(document, catalog, b"AcroForm").and_then(|f| f.as_dict().ok()),
        b"Fields",
    );
    if fields
        .and_then(|fields| fields.as_array().ok())
        .is_some_and(|f| !f.is_empty())
    {
        said.push("its form fields".to_string());
    }
    // Any of these can be written straight into the dictionary that names
    // it, with no number of its own.
    let (mut carried, mut scripted, mut linked, mut signed) = (0, false, false, false);
    let words = |dictionary: &lopdf::Dictionary, key: &[u8]| {
        (entry(document, Some(dictionary), key).and_then(|value| value.as_str().ok()))
            .is_some_and(|value| !value.iter().all(|b| b.is_ascii_whitespace() || *b == 0))
    };
    for object in kept.iter().filter_map(|id| document.get_object(*id).ok()) {
        each_dictionary(object, &mut |dictionary| {
            carried += usize::from(dictionary.has(b"EF"));
            let action = dictionary.get(b"S").and_then(Object::as_name).ok();
            scripted |= action == Some(&b"JavaScript"[..]);
            linked |= action == Some(&b"URI"[..]) && words(dictionary, b"URI");
            // A mark's `/T` is who made it, and a form field's is its name.
            let kind = dictionary.get(b"Subtype").and_then(Object::as_name);
            signed |= dictionary.has(b"Rect")
                && kind.is_ok_and(|kind| kind != b"Widget")
                && words(dictionary, b"T");
        });
    }
    if linked {
        said.push("the addresses of its links".to_string());
    }
    if signed {
        said.push("the names on its marks".to_string());
    }
    match carried {
        0 => {}
        1 => said.push("1 attached file".to_string()),
        carried => said.push(format!("{carried} attached files")),
    }
    let names = entry(document, catalog, b"Names").and_then(|names| names.as_dict().ok());
    if scripted || entry(document, names, b"JavaScript").is_some() {
        said.push("its scripts".to_string());
    }
    if entry(document, catalog, b"OCProperties").is_some() {
        said.push("the names of its layers".to_string());
    }
    if entry(document, names, b"Dests").is_some() || entry(document, catalog, b"Dests").is_some() {
        said.push("the names of places in it".to_string());
    }
    if entry(document, catalog, b"PageLabels").is_some() {
        said.push("its page labels".to_string());
    }
    // Pages that no reader shows until a script adds them.
    if entry(document, names, b"Templates").is_some() {
        said.push("its hidden pages".to_string());
    }
    if entry(document, catalog, b"Threads").is_some() {
        said.push("the titles of its articles".to_string());
    }
    said
}

/// The entries of the `/Properties` in `resources`, as they are written.
fn properties_of<'a>(
    document: &'a Document,
    resources: &'a lopdf::Dictionary,
) -> impl Iterator<Item = Object> + 'a {
    (resources.get(b"Properties"))
        .and_then(|entries| document.dereference(entries))
        .and_then(|(_, entries)| entries.as_dict())
        .into_iter()
        .flat_map(|entries| entries.iter().map(|(_, value)| value.clone()))
}

/// `object` without what leads into the structure tree, a bookmark's
/// `/SE` and an action's `/SD`, and without any program's private data. Only
/// a dictionary with a `/Title` is taken for a bookmark, and only one that
/// names its kind in `/S` for an action, since a font, a picture or a check
/// box's state can be called `/SE` or `/SD` too.
fn forget_structure(object: &mut Object) {
    let dictionary = match object {
        Object::Dictionary(dictionary) => dictionary,
        Object::Stream(stream) => &mut stream.dict,
        Object::Array(items) => return items.iter_mut().for_each(forget_structure),
        _ => return,
    };
    if dictionary.has(b"Title") {
        dictionary.remove(b"SE");
    }
    if matches!(dictionary.get(b"S"), Ok(Object::Name(_))) {
        dictionary.remove(b"SD");
    }
    dictionary.remove(b"PieceInfo");
    (dictionary.iter_mut()).for_each(|(_, value)| forget_structure(value));
}

/// Every object `roots` reach, with the resources of a form, a pattern, a
/// soft mask's group or a Type3 font cut down in `document` to the names
/// its content uses, and only those reached. Otherwise a form that names
/// the resource dictionary its pages share would keep every picture in it.
/// One whose names cannot be said for certain keeps its resources, but
/// reaches none of them.
fn drawn_from(document: &mut Document, roots: Vec<Object>) -> std::collections::HashSet<ObjectId> {
    let mut reached = std::collections::HashSet::new();
    let mut slimmed = Vec::new();
    let mut waiting = roots;
    while let Some(object) = waiting.pop() {
        match object {
            Object::Reference(id) => {
                if !reached.insert(id) {
                    continue;
                }
                let Some(object) = document.objects.get(&id) else {
                    continue;
                };
                let (dictionary, contents) = match object {
                    Object::Stream(stream) => (&stream.dict, vec![stream]),
                    Object::Dictionary(font) if is_type3(font) => (font, glyphs(document, font)),
                    other => {
                        waiting.push(other.clone());
                        continue;
                    }
                };
                let own = (dictionary.get(b"Resources"))
                    .and_then(|own| document.dereference(own))
                    .and_then(|(_, own)| own.as_dict());
                waiting.extend(
                    (dictionary.iter())
                        .filter(|(key, _)| key.as_slice() != b"Resources")
                        .map(|(_, value)| value.clone()),
                );
                let Ok(own) = own else {
                    continue;
                };
                if let Some(named) = crate::arrange::named_by(document, own, &contents) {
                    waiting.push(Object::Dictionary(named.clone()));
                    slimmed.push((id, named));
                }
            }
            Object::Array(items) => waiting.extend(items),
            // Only a stream or a Type3 font that has a number of its own is
            // cut down. Any other resources reached here, such as a Type3
            // font's written into the dictionary that names it, or a
            // page's, are not counted as drawn.
            Object::Dictionary(dictionary) => waiting.extend(
                (dictionary.into_iter())
                    .filter(|(key, _)| key.as_slice() != b"Resources")
                    .map(|(_, value)| value),
            ),
            _ => {}
        }
    }
    for (id, named) in slimmed {
        if let Some(object) = document.objects.get_mut(&id) {
            let dictionary = match object {
                Object::Stream(stream) => &mut stream.dict,
                Object::Dictionary(dictionary) => dictionary,
                _ => continue,
            };
            dictionary.set("Resources", Object::Dictionary(named));
        }
    }
    reached
}

/// Whether page content can draw anything: whether it shows text, draws
/// a picture, a form, a shading or an inline picture, or paints a path.
/// Content lopdf cannot read is taken to draw.
fn draws(content: &[u8]) -> bool {
    let Ok(content) = lopdf::content::Content::decode(content) else {
        return true;
    };
    (content.operations.iter()).any(|operation| {
        matches!(
            operation.operator.as_str(),
            "Tj" | "TJ"
                | "'"
                | "\""
                | "Do"
                | "sh"
                | "BI"
                | "ID"
                | "EI"
                | "S"
                | "s"
                | "f"
                | "F"
                | "f*"
                | "B"
                | "B*"
                | "b"
                | "b*"
        )
    })
}

/// The content streams of a page, by their numbers, with what each holds if
/// that can be said.
type Streams = std::collections::HashMap<u32, Option<Vec<u8>>>;

/// Every content stream on `page` that is one of `as_they_were`, the
/// streams its page had in the original, put in its place
/// as a new stream with only the operators the page's picture is placed by
/// (`q`, `Q` and `cm`). The rest can hold the words blacked out without
/// drawing them: text whose operator begins the next stream, a marked
/// content's `/ActualText`, or a comment. The new stream is one of the
/// page's own, since another page may draw with the old one.
///
/// Answers whether it could be done. It cannot when a stream does not read
/// to its end, or when it is as it was and draws: pdfium made nothing of
/// it, so what it draws is not in the picture either.
fn only_state_kept(document: &mut Document, page: ObjectId, as_they_were: &Streams) -> bool {
    let mut contents: Vec<Object> = Vec::new();
    for id in document.get_page_contents(page) {
        let Some(was) = as_they_were.get(&id.0) else {
            contents.push(id.into());
            continue;
        };
        let now =
            (document.get_object(id).ok()).and_then(|stream| content_of(stream.as_stream().ok()?));
        let (Some(was), Some(now)) = (was, now) else {
            return false;
        };
        if now == *was && draws(&now) {
            return false;
        }
        let Some(state) = state_in(now) else {
            return false;
        };
        let state = lopdf::Stream::new(lopdf::Dictionary::new(), state);
        contents.push(document.add_object(state).into());
    }
    (document.get_dictionary_mut(page).map(|page| {
        page.set("Contents", contents);
    }))
    .is_ok()
}

/// The `q`, `Q` and `cm` operators of page content, or `None` if lopdf does
/// not read it to its end, which a marker added there shows.
fn state_in(mut content: Vec<u8>) -> Option<Vec<u8>> {
    content.extend_from_slice(b"\n/MoonowlEnd MP\n");
    let mut content = lopdf::content::Content::decode(&content).ok()?;
    let end = content.operations.pop()?;
    if end.operator != "MP"
        || end.operands.last().and_then(|o| o.as_name().ok()) != Some(b"MoonowlEnd")
    {
        return None;
    }
    let number = |operand: &Object| matches!(operand, Object::Integer(_) | Object::Real(_));
    (content.operations).retain_mut(|operation| match operation.operator.as_str() {
        "q" | "Q" => {
            operation.operands.clear();
            true
        }
        "cm" => operation.operands.len() == 6 && operation.operands.iter().all(number),
        _ => false,
    });
    content.encode().ok()
}

fn is_type3(font: &lopdf::Dictionary) -> bool {
    (font.get(b"Subtype").and_then(Object::as_name)).is_ok_and(|s| s == b"Type3")
}

/// The glyphs of a Type3 font, which draw with its resources.
fn glyphs<'a>(document: &'a Document, font: &'a lopdf::Dictionary) -> Vec<&'a lopdf::Stream> {
    let procedures = (font.get(b"CharProcs"))
        .and_then(|procedures| document.dereference(procedures))
        .and_then(|(_, procedures)| procedures.as_dict());
    (procedures
        .into_iter()
        .flat_map(|procedures| procedures.iter()))
    .filter_map(|(_, glyph)| document.dereference(glyph).ok()?.1.as_stream().ok())
    .collect()
}

/// The entries of `resources` that can draw a picture: its forms and
/// pictures, its patterns, its graphics states, which can carry a soft
/// mask, and its fonts, since a Type3 font's glyphs can draw one.
fn drawable(document: &Document, resources: &lopdf::Dictionary) -> Vec<Object> {
    let mut found = Vec::new();
    for category in [&b"XObject"[..], b"Pattern", b"ExtGState", b"Font"] {
        let entries = (resources.get(category))
            .and_then(|entries| document.dereference(entries))
            .and_then(|(_, entries)| entries.as_dict());
        if let Ok(entries) = entries {
            found.extend(entries.iter().map(|(_, value)| value.clone()));
        }
    }
    found
}

/// Whether lopdf reads the `/DecodeParms` of `stream`, if it has any. lopdf
/// undoes a predictor only where the parameters are written in place, in
/// the stream's dictionary or in an array there, with every value written
/// out rather than kept in an object of its own. Otherwise it hands back
/// rows still under the predictor, or undoes it with the wrong number of
/// colours. A TIFF predictor leaves the rows as long as the picture's, so
/// they cannot be told from its pixels.
fn params_read(stream: &lopdf::Stream) -> bool {
    let in_place = |params: &Object| match params {
        Object::Dictionary(params) => {
            (params.iter()).all(|(_, value)| !matches!(value, Object::Reference(_)))
        }
        Object::Null => true,
        _ => false,
    };
    match stream.dict.get(b"DecodeParms") {
        Err(_) => true,
        Ok(Object::Array(params)) => params.iter().all(in_place),
        Ok(params) => in_place(params),
    }
}

/// The resolution "Save a smaller copy…" brings a picture down to, which
/// is enough to read a scan on screen and to print it plainly.
pub const SMALLER_DPI: f64 = 150.0;

/// Every picture in `document` whose longer side has more pixels than a
/// page `longest` points long at [`SMALLER_DPI`], scaled down to that and
/// written as a JPEG, where that makes it smaller. Answers whether any
/// picture was changed.
///
/// Only 8-bit grey and colour pictures without a mask are changed, stored
/// as JPEG or with Flate. Anything else, such as a black-and-white scan, a
/// picture with transparency or one in CMYK, is left as it is.
// ponytail: the cap is the longest page, not the size each picture is
// drawn at, so a large figure drawn small keeps its pixels. Read the
// content streams' matrices if that leaves files too large.
fn shrink_pictures(document: &mut Document, longest: f64, limit: usize) -> bool {
    use image::{DynamicImage, GrayImage, RgbImage};
    let most = (longest * SMALLER_DPI / 72.0).round().max(1.0) as u32;
    // The colour spaces each picture is in, read before the pictures are
    // borrowed for writing.
    let channels: std::collections::HashMap<ObjectId, u8> = (document.objects.iter())
        .filter_map(|(id, object)| {
            let dict = &object.as_stream().ok()?.dict;
            (dict.get(b"Subtype").and_then(Object::as_name).ok()? == b"Image").then_some(())?;
            let space = match dict.get(b"ColorSpace").ok()? {
                Object::Reference(id) => document.get_object(*id).ok()?,
                space => space,
            };
            let channels = match space {
                Object::Name(name) if name == b"DeviceGray" => 1,
                Object::Name(name) if name == b"DeviceRGB" => 3,
                Object::Array(items) if items.first()?.as_name().ok()? == b"ICCBased" => {
                    let profile = document.dereference(items.get(1)?).ok()?.1;
                    match profile
                        .as_stream()
                        .ok()?
                        .dict
                        .get(b"N")
                        .ok()?
                        .as_i64()
                        .ok()?
                    {
                        1 => 1,
                        3 => 3,
                        _ => return None,
                    }
                }
                _ => return None,
            };
            Some((*id, channels))
        })
        .collect();
    // A picture that is another's mask stays as it is: a soft mask must keep
    // its picture's size where the picture has a `/Matte`, and JPEG would
    // blur the edge of what it lets through.
    let masks: std::collections::HashSet<ObjectId> = (document.objects.values())
        .filter_map(|object| object.as_stream().ok())
        .flat_map(|stream| [b"SMask".as_slice(), b"Mask"].map(|key| stream.dict.get(key)))
        .filter_map(|mask| mask.ok()?.as_reference().ok())
        .collect();
    let mut changed = false;
    for (id, channels) in channels {
        if masks.contains(&id) {
            continue;
        }
        let Some(Object::Stream(stream)) = document.objects.get_mut(&id) else {
            continue;
        };
        let number = |key: &[u8]| stream.dict.get(key).and_then(Object::as_i64).ok();
        let masked = [b"SMask".as_slice(), b"Mask", b"Decode"]
            .iter()
            .any(|key| stream.dict.has(key))
            || stream.dict.get(b"ImageMask").and_then(Object::as_bool).ok() == Some(true);
        let (Some(width), Some(height), Some(8)) = (
            number(b"Width"),
            number(b"Height"),
            number(b"BitsPerComponent"),
        ) else {
            continue;
        };
        let (Ok(width), Ok(height)) = (u32::try_from(width), u32::try_from(height)) else {
            continue;
        };
        // Decoded whole, a picture past this would take gigabytes. In the
        // app's own process, which keeps the memory it has used, a picture
        // is decoded only up to `limit` bytes.
        let bytes = u64::from(width) * u64::from(height) * u64::from(channels);
        if masked
            || width.max(height) <= most
            || u64::from(width) * u64::from(height) > 100_000_000
            || bytes > limit as u64
        {
            continue;
        }
        let filters: Vec<Vec<u8>> = match stream.dict.get(b"Filter") {
            Ok(Object::Name(name)) => vec![name.clone()],
            Ok(Object::Array(names)) => (names.iter())
                .filter_map(|name| name.as_name().ok().map(<[u8]>::to_vec))
                .collect(),
            _ => Vec::new(),
        };
        // A JPEG's `/DecodeParms` can say its colours are not to be
        // converted as usual, which would be lost with them.
        let picture = if filters == [b"DCTDecode".to_vec()] && !stream.dict.has(b"DecodeParms") {
            jpeg_sized(&stream.content, width, height, limit)
        } else if filters.iter().all(|filter| filter == b"FlateDecode") && params_read(stream) {
            let raw = match filters.is_empty() {
                true => Some(stream.content.clone()),
                // A small stream can inflate to far more than the picture
                // says it holds. The extra byte a row is for a predictor.
                false => (stream.decompressed_content_with_limit(
                    height as usize * (width as usize * channels as usize + 1),
                ))
                .ok(),
            };
            // Rows still under a PNG predictor are longer than the picture,
            // and such a picture is left alone too.
            let size = height as usize * width as usize * channels as usize;
            raw.filter(|raw| raw.len() == size)
                .and_then(|raw| match channels {
                    1 => GrayImage::from_raw(width, height, raw).map(DynamicImage::ImageLuma8),
                    _ => RgbImage::from_raw(width, height, raw).map(DynamicImage::ImageRgb8),
                })
        } else {
            None
        };
        // A JPEG in CMYK, one whose channels do not match its colour space,
        // or one of another size than the picture says, is left alone.
        let picture =
            picture.filter(|picture| (picture.width(), picture.height()) == (width, height));
        let picture = match picture {
            Some(picture @ DynamicImage::ImageLuma8(_)) if channels == 1 => picture,
            Some(picture @ DynamicImage::ImageRgb8(_)) if channels == 3 => picture,
            _ => continue,
        };
        let scale = f64::from(most) / f64::from(width.max(height));
        let across = (f64::from(width) * scale).round().max(1.0) as u32;
        let down = (f64::from(height) * scale).round().max(1.0) as u32;
        let picture = picture.resize_exact(across, down, image::imageops::FilterType::Triangle);
        let Some(jpeg) = as_jpeg(&picture).filter(|jpeg| jpeg.len() < stream.content.len()) else {
            continue;
        };
        stream
            .dict
            .set("Filter", Object::Name(b"DCTDecode".to_vec()));
        stream.dict.remove(b"DecodeParms");
        stream.dict.set("Width", i64::from(across));
        stream.dict.set("Height", i64::from(down));
        stream.set_content(jpeg);
        stream.allows_compression = false;
        changed = true;
    }
    changed
}

/// Every object that is the same as another, such as a font or a picture,
/// made one object, which everything that named either names. pdfium copies
/// a page onto a sheet with everything it uses, one page at a time, so
/// pages that shared a font each carry a copy of it. Pages, the page tree,
/// the catalog, annotations, optional content groups and the structure
/// tree are never merged, since each of them is one thing in one place.
/// Answers whether any objects were merged.
fn merge_twins(document: &mut Document) -> bool {
    use std::hash::{Hash, Hasher};
    // A dictionary that names another can be merged only once that one has
    // been, so this goes on while it finds any, up to a depth that fonts
    // and pictures do not reach.
    let mut merged = false;
    for _ in 0..8 {
        let mut seen: std::collections::HashMap<u64, Vec<ObjectId>> = Default::default();
        let mut same: std::collections::HashMap<ObjectId, ObjectId> = Default::default();
        let placed = |object: &Object| {
            let kind = match object {
                Object::Dictionary(dictionary) => dictionary.get(b"Type").ok(),
                _ => None,
            };
            // An annotation need not say its `/Type`, but it always has a
            // `/Subtype` and a `/Rect`, which a font or a picture does not.
            let annotation = matches!(object, Object::Dictionary(dictionary)
                if dictionary.has(b"Subtype") && dictionary.has(b"Rect"));
            annotation
                || matches!(
                    kind.and_then(|kind| kind.as_name().ok()),
                    Some(
                        b"Page"
                            | b"Pages"
                            | b"Catalog"
                            | b"Annot"
                            | b"OCG"
                            | b"StructElem"
                            | b"StructTreeRoot"
                    )
                )
        };
        // The text an object prints as is only a first sort: lopdf prints
        // names and strings with every byte that is not UTF-8 replaced, so
        // two palettes can print alike. Objects are the same only if they
        // compare equal. A stream also records where it was read from,
        // which is not part of what it is.
        fn hash_of(object: &Object) -> u64 {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            match object {
                Object::Stream(stream) => {
                    format!("{:?}", stream.dict).hash(&mut hasher);
                    stream.content.hash(&mut hasher);
                }
                other => format!("{other:?}").hash(&mut hasher),
            }
            hasher.finish()
        }
        fn same_as(a: &Object, b: &Object) -> bool {
            match (a, b) {
                (Object::Stream(a), Object::Stream(b)) => {
                    a.dict == b.dict && a.content == b.content
                }
                (Object::Stream(_), _) | (_, Object::Stream(_)) => false,
                (a, b) => a == b,
            }
        }
        for (id, object) in &document.objects {
            if placed(object) {
                continue;
            }
            let twins = seen.entry(hash_of(object)).or_default();
            match (twins.iter()).find(|twin| same_as(&document.objects[*twin], object)) {
                Some(twin) => {
                    same.insert(*id, *twin);
                }
                None => twins.push(*id),
            }
        }
        if same.is_empty() {
            break;
        }
        merged = true;
        fn rename(object: &mut Object, same: &std::collections::HashMap<ObjectId, ObjectId>) {
            match object {
                Object::Reference(id) => {
                    if let Some(twin) = same.get(id) {
                        *id = *twin;
                    }
                }
                Object::Array(items) => items.iter_mut().for_each(|item| rename(item, same)),
                Object::Dictionary(dictionary) => dictionary
                    .iter_mut()
                    .for_each(|(_, value)| rename(value, same)),
                Object::Stream(stream) => stream
                    .dict
                    .iter_mut()
                    .for_each(|(_, value)| rename(value, same)),
                _ => {}
            }
        }
        for object in document.objects.values_mut() {
            rename(object, &same);
        }
        for (_, value) in document.trailer.iter_mut() {
            rename(value, &same);
        }
        document.objects.retain(|id, _| !same.contains_key(id));
    }
    merged
}

/// What an incremental update adds to a signed document, which decides
/// whether a certification allows it. See [`certification_allows`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Update {
    /// Highlights and drawn signatures, which are annotations.
    Annotations,
    /// A form filled in.
    Fields,
    /// Anything else: pages, page labels, the document's details.
    Other,
}

impl Update {
    /// Whether a certification or a signature's lock allows this, by its
    /// `/P`: 1 allows nothing, 2 only forms and signatures, 3 annotations
    /// too. None allows anything else.
    fn allowed_by(self, permission: i64) -> bool {
        match self {
            Update::Fields => permission >= 2,
            Update::Annotations => permission >= 3,
            Update::Other => false,
        }
    }
}

/// Why [`incremental`] did not make an update.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Unwritten {
    /// The document is certified, and its certification does not allow
    /// the change.
    Certified,
    /// A signature locks a form field the change fills in.
    Locked,
    /// A signature locks the whole document against such a change.
    Closed,
    /// The update could not be made or did not check out.
    Failed,
    /// The other process that makes it took too long or ended partway.
    Stopped,
}

/// One piece of work sent to the other process.
#[derive(Serialize, Deserialize)]
enum Ask {
    /// [`rework`], followed by the document.
    Rework(Box<Work>),
    /// [`incremental`], followed by the original and the written document.
    Incremental(Update),
    /// [`picture`], followed by the picture. The first number is how many
    /// pixels it has, which bounds the document that comes back, and the
    /// second the most pixels it keeps along its longer side.
    Picture(u64, u32),
    /// [`save_attachment`]. Nothing follows, since the other process reads
    /// the document from the disk itself.
    Attachment(Attachment),
    /// [`flatten`] of the document at `from`, which the other process
    /// reads from the disk itself, and writes to `to`.
    Flatten {
        from: String,
        to: String,
        read: Option<crate::render::Stamp>,
    },
    /// [`report`], which the other process reads both files for and writes
    /// itself.
    Report(Box<crate::report::Asked>),
    /// [`copy`] of the document at `from`, which the other process reads
    /// from the disk itself, and writes to `to`, over nothing with `new`.
    Copy {
        from: String,
        to: String,
        copy: crate::export::Copy,
        new: bool,
        read: Option<crate::render::Stamp>,
    },
    /// [`figure`]: picture `at` on page `index` of the document at `from`,
    /// which the other process reads from the disk itself if it is still
    /// the draft `stamp` names, and writes to `to` as a PNG.
    Figure(Figure),
}

/// A picture on a page, to be saved as a PNG. See [`figure`].
#[derive(Serialize, Deserialize)]
struct Figure {
    from: String,
    password: Option<String>,
    stamp: Option<crate::render::Stamp>,
    index: usize,
    at: usize,
    to: String,
}

impl Ask {
    /// The file the other process writes itself, if it writes one.
    fn writes_to(&self) -> Option<&str> {
        match self {
            Ask::Attachment(asked) => Some(&asked.to),
            Ask::Flatten { to, .. } => Some(to),
            Ask::Report(asked) => Some(&asked.to),
            Ask::Copy { to, .. } => Some(to),
            Ask::Figure(asked) => Some(&asked.to),
            Ask::Rework(_) | Ask::Incremental(_) | Ask::Picture(..) => None,
        }
    }
}

/// A file the document carries, to be written to `to`. See
/// [`save_attachment`].
#[derive(Serialize, Deserialize)]
struct Attachment {
    from: String,
    password: Option<String>,
    carried: Carried,
    name: String,
    to: String,
}

/// Where a file the document carries is kept.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Carried {
    /// In the document's own list, at this place in
    /// `PageSource::attachments`.
    Own(usize),
    /// On a page, one-based, by the annotation at this place in the page's
    /// `/Annots`.
    OnPage { page: usize, index: usize },
}

/// The other process's answer, followed by the document it wrote, if any.
#[derive(Serialize, Deserialize)]
enum Answer {
    Reworked(Done),
    Updated,
    Made,
    Saved,
    Declined,
    Certified,
    Locked,
    Closed,
    /// An attachment that unpacks to more than [`ATTACHMENT_MOST`].
    TooLarge,
    /// An attachment lopdf read the document for and could not find or
    /// unpack as pdfium names it.
    Missing,
    /// An attachment that could not be written where it was asked to go,
    /// or a flattened copy that could not be made, and why.
    Unwritten(String),
    /// A flattened copy, written where it was asked to go.
    Flattened(crate::export::Flat),
    /// A comparison report, written where it was asked to go, and what it
    /// came out without.
    Reported(crate::report::Lacking),
    /// A copy, written where it was asked to go, or `None` when there was
    /// nothing to write.
    Copied(Option<crate::export::Copied>),
}

/// Write `bytes` with their length before them.
fn send(to: &mut impl Write, bytes: &[u8]) -> std::io::Result<()> {
    to.write_all(&(bytes.len() as u64).to_le_bytes())?;
    to.write_all(bytes)
}

/// Read what [`send`] wrote, if it is at most `most` bytes long. A length
/// past that is an error rather than an allocation, since a failed
/// allocation ends the whole app.
fn receive(from: &mut impl Read, most: usize) -> std::io::Result<Vec<u8>> {
    let mut length = [0; 8];
    from.read_exact(&mut length)?;
    let length = usize::try_from(u64::from_le_bytes(length))
        .ok()
        .filter(|&length| length <= most)
        .ok_or(std::io::ErrorKind::InvalidData)?;
    let mut bytes = vec![0; length];
    from.read_exact(&mut bytes)?;
    Ok(bytes)
}

/// The longest answer the other process may give, apart from a document.
const ANSWER_MOST: usize = 1 << 20;

/// Run `ask` in the other process, with `documents`. Answers `None` when no
/// process was named or it could not be started, so that the work is done
/// here instead, and `Some(None)` when it started but did not finish.
fn apart(ask: &Ask, documents: &[&[u8]]) -> Option<Option<(Answer, Vec<u8>)>> {
    apart_until(ask, documents, false)
}

/// [`apart`], given up on when the app is ending if `quits`, for work whose
/// document is whole without it.
fn apart_until(ask: &Ask, documents: &[&[u8]], quits: bool) -> Option<Option<(Answer, Vec<u8>)>> {
    let (helper, changed) = HELPER.get()?;
    // An app updated while it runs would start the new executable, which
    // may not read what this one sends, so the work is done here instead.
    if changed_at(helper) != *changed {
        return None;
    }
    // An attachment's document is read from the disk by the other process,
    // not sent to it, and is given the same second for every megabyte. The
    // file it unpacks may be far larger than the document, and is given
    // the time to write the largest one allowed to a slow disk. A report is
    // also given time for every page it draws, since how long it takes
    // depends on how many pages it shows rather than on how large the
    // files are.
    let size = |path: &str| std::fs::metadata(path).map_or(0, |file| file.len());
    let (read, more) = match ask {
        Ask::Attachment(asked) => (size(&asked.from), UNPACKING),
        // A smaller copy decodes, scales and writes again most of what is
        // in the file, which is mostly pictures.
        Ask::Copy {
            from,
            copy: crate::export::Copy::Smaller(_),
            ..
        } => {
            let read = size(from);
            (
                read,
                SHRINKING_MB * u32::try_from(read >> 20).unwrap_or(u32::MAX),
            )
        }
        Ask::Flatten { from, .. } | Ask::Copy { from, .. } => {
            (size(from), std::time::Duration::ZERO)
        }
        Ask::Report(asked) => {
            let pages: std::collections::HashSet<(bool, usize)> = (asked.changes.iter())
                .flat_map(|change| {
                    let there = change
                        .places_there
                        .iter()
                        .map(|&(page, _, _)| (false, page));
                    there.chain(change.places.iter().map(|&(page, _, _)| (true, page)))
                })
                .collect();
            (
                size(&asked.there.path) + size(&asked.here.path),
                REPORT_PAGE * u32::try_from(pages.len()).unwrap_or(u32::MAX),
            )
        }
        _ => (0, std::time::Duration::ZERO),
    };
    apart_with(
        helper,
        ask,
        documents,
        PATIENCE + more + std::time::Duration::from_secs(read >> 20),
        quits,
    )
}

/// How long the other process is given before it is ended, beside a second
/// for every megabyte it is sent.
const PATIENCE: std::time::Duration = std::time::Duration::from_secs(30);

/// How long an attachment of [`ATTACHMENT_MOST`] takes to write to a disk
/// that writes 20MB a second.
const UNPACKING: std::time::Duration = std::time::Duration::from_secs(50);

/// How long a smaller copy is given for each megabyte of the document,
/// beside the second every megabyte gets. A scan's pictures of 100KB each
/// take about 120ms apiece to decode, scale and write as JPEG on a laptop,
/// so this leaves room for a machine three times slower.
const SHRINKING_MB: std::time::Duration = std::time::Duration::from_secs(3);

/// How long a report is given for each page it draws. A page of plain
/// text takes about 5ms in a release build, so this leaves room for pages
/// with many pictures and for a slower machine.
const REPORT_PAGE: std::time::Duration = std::time::Duration::from_millis(50);

/// [`apart_until`], with `helper` as the other process, given `patience`.
fn apart_with(
    helper: &std::path::Path,
    ask: &Ask,
    documents: &[&[u8]],
    patience: std::time::Duration,
    quits: bool,
) -> Option<Option<(Answer, Vec<u8>)>> {
    let mut command = std::process::Command::new(helper);
    command
        .arg(APART)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // No console window for a debug build's helper.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command.spawn().ok()?;
    let (mut input, mut output) = (child.stdin.take()?, child.stdout.take()?);
    // ponytail: a fixed allowance per megabyte; lopdf's speed on a machine
    // much slower than a laptop would want it measured.
    let size: usize = documents.iter().map(|document| document.len()).sum();
    let deadline = patience + std::time::Duration::from_secs((size >> 20) as u64);
    // The work makes a document smaller, or appends a little to one, so
    // a document twice what was sent is nonsense. A picture's page holds
    // at most its pixels, three bytes each and one for its mask.
    let most = match ask {
        Ask::Picture(pixels, _) => (*pixels as usize).saturating_mul(4),
        _ => 2 * size,
    } + (16 << 20);
    let (answered, heard) = std::sync::mpsc::channel();
    let answer = std::thread::scope(|scope| {
        // Written beside the reading, since a pipe holds only so much.
        scope.spawn(move || {
            let asked = serde_json::to_vec(ask).unwrap_or_default();
            let _ = send(&mut input, &asked);
            for document in documents {
                let _ = send(&mut input, document);
            }
        });
        scope.spawn(move || {
            let mut read = || {
                let answer = receive(&mut output, ANSWER_MOST).ok()?;
                let answer: Answer = serde_json::from_slice(&answer).ok()?;
                let bytes = match answer {
                    Answer::Reworked(_) | Answer::Updated | Answer::Made => {
                        receive(&mut output, most).ok()?
                    }
                    Answer::Flattened(_)
                    | Answer::Reported(_)
                    | Answer::Copied(_)
                    | Answer::Saved
                    | Answer::Declined
                    | Answer::Certified
                    | Answer::Locked
                    | Answer::Closed
                    | Answer::TooLarge
                    | Answer::Missing
                    | Answer::Unwritten(_) => Vec::new(),
                };
                Some((answer, bytes))
            };
            let _ = answered.send(read());
        });
        // A process that answers nonsense or takes too long is ended, which
        // closes its pipes, so that both threads above end too.
        let until = std::time::Instant::now() + deadline;
        let answer = loop {
            let left = until.saturating_duration_since(std::time::Instant::now());
            match heard.recv_timeout(left.min(std::time::Duration::from_millis(50))) {
                Ok(answer) => break answer,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                    if !left.is_zero()
                        && !(quits
                            && crate::export::GIVE_UP
                                .load(std::sync::atomic::Ordering::Relaxed)) => {}
                Err(_) => break None,
            }
        };
        if answer.is_none() {
            let _ = child.kill();
        }
        answer
    });
    // A process that has answered is given a moment to end, and is ended
    // if it hangs on the way out.
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let ended = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if std::time::Instant::now() < until => {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    // A process ended partway through writing a file leaves the file it
    // was writing beside the one asked for.
    if !ended {
        if let Some(to) = ask.writes_to() {
            crate::config::remove_unfinished(std::path::Path::new(to), child.id());
        }
    }
    // The process answers that it wrote a file only after the file is in
    // place, so that answer stands even if the process then fails to end.
    // Otherwise the file would stay on the disk while the reader is told
    // that it could not be written.
    let wrote = |answer: &(Answer, Vec<u8>)| {
        matches!(
            answer.0,
            Answer::Flattened(_) | Answer::Reported(_) | Answer::Copied(Some(_)) | Answer::Saved
        )
    };
    Some(answer.filter(|answer| ended || wrote(answer)))
}

/// The other process's side: read one [`Ask`] from stdin, do it, and write
/// the [`Answer`] to stdout. The app's `main` calls this when it is run with
/// [`APART`], before anything else.
pub fn serve() -> std::io::Result<()> {
    let (mut input, mut output) = (std::io::stdin().lock(), std::io::stdout().lock());
    let ask: Ask = serde_json::from_slice(&receive(&mut input, usize::MAX)?)?;
    let (answer, bytes) = match ask {
        Ask::Rework(work) => match rework_here(receive(&mut input, usize::MAX)?, &work, usize::MAX)
        {
            Ok((bytes, done)) => (Answer::Reworked(done), bytes),
            Err(_) => (Answer::Declined, Vec::new()),
        },
        Ask::Incremental(update) => {
            let original = receive(&mut input, usize::MAX)?;
            match incremental_here(&original, &receive(&mut input, usize::MAX)?, update) {
                Ok(bytes) => (Answer::Updated, bytes),
                Err(Unwritten::Certified) => (Answer::Certified, Vec::new()),
                Err(Unwritten::Locked) => (Answer::Locked, Vec::new()),
                Err(Unwritten::Closed) => (Answer::Closed, Vec::new()),
                Err(Unwritten::Failed | Unwritten::Stopped) => (Answer::Declined, Vec::new()),
            }
        }
        Ask::Picture(_, longest) => {
            match crate::arrange::picture_pdf(&receive(&mut input, usize::MAX)?, longest) {
                Some(bytes) => (Answer::Made, bytes),
                None => (Answer::Declined, Vec::new()),
            }
        }
        Ask::Attachment(asked) => (attachment_here(&asked), Vec::new()),
        Ask::Flatten { from, to, read } => {
            let made = crate::export::flatten_at(&from, read, |bytes, work| {
                rework_here(bytes, work, usize::MAX)
            });
            match made.and_then(|(bytes, flat)| {
                crate::atomic_write(std::path::Path::new(&to), &bytes).map(|()| flat)
            }) {
                Ok(flat) => (Answer::Flattened(flat), Vec::new()),
                Err(why) => (Answer::Unwritten(why), Vec::new()),
            }
        }
        Ask::Copy {
            from,
            to,
            copy,
            new,
            read,
        } => match crate::export::copy_here(&from, &to, &copy, new, read, usize::MAX) {
            Ok(copied) => (Answer::Copied(copied), Vec::new()),
            Err(why) => (Answer::Unwritten(why), Vec::new()),
        },
        Ask::Figure(asked) => {
            let document = crate::render::open_with(&asked.from, asked.password.as_deref());
            let saved = match document {
                Err(_) => Err("The picture could not be read.".to_string()),
                Ok(_) if crate::render::stamp_of(&asked.from) != asked.stamp => {
                    Err(crate::export::FIGURE_CHANGED.to_string())
                }
                Ok(document) => {
                    crate::export::save_figure_here(&*document, asked.index, asked.at, &asked.to)
                }
            };
            match saved {
                Ok(()) => (Answer::Saved, Vec::new()),
                Err(why) => (Answer::Unwritten(why), Vec::new()),
            }
        }
        Ask::Report(asked) => {
            match crate::report::save_with(&asked, |bytes, work| {
                rework_here(bytes, work, usize::MAX)
            }) {
                Ok(lacking) => (Answer::Reported(lacking), Vec::new()),
                Err(why) => (Answer::Unwritten(why), Vec::new()),
            }
        }
    };
    send(&mut output, &serde_json::to_vec(&answer)?)?;
    if matches!(answer, Answer::Reworked(_) | Answer::Updated | Answer::Made) {
        send(&mut output, &bytes)?;
    }
    output.flush()
}

/// A PNG or a JPEG of `pixels` pixels as a PDF of one page, at most
/// `longest` pixels along its longer side ([`crate::arrange::picture_pdf`]).
/// Decoding the picture takes memory the app would keep, so it is done in
/// the other process. Done in this process, a picture is refused as too
/// large when its pixels take more than [`LIMIT`].
pub fn picture(bytes: &[u8], pixels: u64, longest: u32) -> Result<Vec<u8>, Why> {
    match apart(&Ask::Picture(pixels, longest), &[bytes]) {
        Some(Some((Answer::Made, bytes))) => Ok(bytes),
        Some(Some(_)) => Err(Why::Unreadable),
        Some(None) => Err(Why::Stopped),
        None if pixels.saturating_mul(4) > LIMIT as u64 => Err(Why::TooLarge),
        None => crate::arrange::picture_pdf(bytes, longest).ok_or(Why::Unreadable),
    }
}

/// A picture as a JPEG, at the quality "Smaller copy" writes.
pub(crate) fn as_jpeg(picture: &image::DynamicImage) -> Option<Vec<u8>> {
    let mut jpeg = Vec::new();
    let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 75);
    picture.write_with_encoder(encoder).ok()?;
    Some(jpeg)
}

/// The document in `bytes` encrypted under `password` with AES-256, as
/// the standard security handler's revision 6 does it. The password opens
/// it and allows everything.
fn encrypt_here(bytes: &[u8], password: &str) -> Option<Vec<u8>> {
    use lopdf::encryption::crypt_filters::{Aes256CryptFilter, CryptFilter};
    use lopdf::{EncryptionState, EncryptionVersion, Permissions};
    let mut document = read_bytes(bytes).ok()?;
    // lopdf leaves out an object it cannot read, and the copy would be
    // written without it.
    if document.is_encrypted() || !read_whole(&document) {
        return None;
    }
    let was = Shape::of(&document);
    // The copy is written whole, so Adobe's usage rights no longer hold in
    // it. A signed or certified document is refused before this.
    if let Ok(catalog) = document.catalog_mut() {
        catalog.remove(b"Perms");
    }
    // AES-256 is Adobe's extension level 8 to PDF 1.7, as ISO 32000-1's
    // readers are told in the catalog.
    // The document's other extensions are kept, and so is a higher level
    // of Adobe's.
    let adbe = lopdf::dictionary! { "BaseVersion" => Object::Name(b"1.7".to_vec()), "ExtensionLevel" => 8 };
    let deref = |object: &Object| -> Option<lopdf::Dictionary> {
        document.dereference(object).ok()?.1.as_dict().ok().cloned()
    };
    let mut extensions = (document.catalog().ok())
        .and_then(|catalog| catalog.get(b"Extensions").ok())
        .and_then(deref)
        .unwrap_or_default();
    let level = (extensions.get(b"ADBE").ok())
        .and_then(deref)
        .and_then(|adbe| adbe.get(b"ExtensionLevel").and_then(Object::as_i64).ok());
    if level.is_none_or(|level| level < 8) {
        extensions.set("ADBE", adbe);
    }
    if let Ok(catalog) = document.catalog_mut() {
        catalog.set("Extensions", extensions);
    }
    if document.version.as_str() < "1.7" {
        document.version = "1.7".into();
    }
    let mut key = [0; 32];
    getrandom::fill(&mut key).ok()?;
    // A file has an identifier of its own, which a reader may ask for once
    // it is encrypted.
    if !document.trailer.has(b"ID") {
        let mut id = [0; 16];
        getrandom::fill(&mut id).ok()?;
        let id = Object::String(id.to_vec(), lopdf::StringFormat::Hexadecimal);
        document.trailer.set("ID", vec![id.clone(), id]);
    }
    let filter: std::sync::Arc<dyn CryptFilter> = std::sync::Arc::new(Aes256CryptFilter);
    let state = EncryptionState::try_from(EncryptionVersion::V5 {
        encrypt_metadata: true,
        crypt_filters: [(b"StdCF".to_vec(), filter)].into(),
        file_encryption_key: &key,
        stream_filter: b"StdCF".to_vec(),
        string_filter: b"StdCF".to_vec(),
        owner_password: password,
        user_password: password,
        permissions: Permissions::all(),
    })
    .ok()?;
    // What the copy must read back as once decrypted.
    let plain = document.objects.clone();
    document.encrypt(&state).ok()?;
    // Without object streams, whose objects are encrypted once each before
    // they are packed.
    let mut written = Vec::new();
    document.save_to(&mut written).ok()?;
    reads_back(&written, password, &plain, &was).then_some(written)
}

/// Whether the encrypted `written`, read back with `password` as every
/// result of lopdf's is, decrypts to the objects in `plain`, in the shape
/// `was`.
fn reads_back(
    written: &[u8],
    password: &str,
    plain: &std::collections::BTreeMap<lopdf::ObjectId, Object>,
    was: &Shape,
) -> bool {
    let Ok(read) = Document::load_mem_with_options(written, bounded(Some(password))) else {
        return false;
    };
    read.xref_recovery.is_none()
        && Shape::of(&read).holds(was)
        && (plain.iter())
            .filter(|(_, object)| !layout(object))
            .all(|(id, object)| read.objects.get(id).is_some_and(|got| same(got, object)))
}

/// Write the file the document at `from` carries at `index`, named `name`,
/// to `to`, in the other process. pdfium decodes such a file twice under its
/// lock, which stops pages being drawn in every window for that long, and
/// keeps the whole file in the app's memory. The other process reads the
/// document from the disk, so nothing is sent to it.
///
/// Answers `Ok(false)` when there is no other process, or lopdf could not
/// read the document at all, and then the caller writes it through pdfium,
/// which is more forgiving. A process that took too long, failed, found a
/// file too large to unpack, or could not find or unpack the file in a
/// document it read answers why, and the caller does not try again: doing
/// that work in the app is what the other process is for.
pub fn save_attachment(
    from: &str,
    password: Option<&str>,
    carried: Carried,
    name: &str,
    to: &str,
) -> Result<bool, String> {
    let asked = Ask::Attachment(Attachment {
        from: from.into(),
        password: password.map(str::to_string),
        carried,
        name: name.into(),
        to: to.into(),
    });
    match apart(&asked, &[]) {
        None | Some(Some((Answer::Declined, _))) => Ok(false),
        Some(Some((Answer::Saved, _))) => Ok(true),
        Some(Some((Answer::TooLarge, _))) => Err(format!(
            "{name} unpacks to more than {} GB, so it was not saved.",
            ATTACHMENT_MOST >> 30
        )),
        Some(Some((Answer::Unwritten(why), _))) => Err(format!("{name} could not be saved: {why}")),
        // ponytail: a document lopdf cannot read at all, or a file packed
        // in a way lopdf cannot unpack, is still unpacked through pdfium,
        // without the limit on its size.
        Some(_) => Err(format!("{name} could not be saved.")),
    }
}

/// [`crate::export::flattened`] of the document at `from`, made in the
/// other process, which reads the document from the disk and writes the
/// copy to `to`, so that the app never holds it. Answers `None` when there
/// is no other process, so that the copy is made here instead. A process
/// that failed or took too long is not tried again here, since a document
/// that ended pdfium in the other process would end the app.
pub fn flatten(
    from: &str,
    to: &str,
    read: Option<crate::render::Stamp>,
) -> Option<Result<crate::export::Flat, String>> {
    let asked = Ask::Flatten {
        from: from.into(),
        to: to.into(),
        read,
    };
    Some(match apart_until(&asked, &[], true)? {
        Some((Answer::Flattened(flat), _)) => Ok(flat),
        Some((Answer::Unwritten(why), _)) => Err(why),
        _ => Err("The flattened copy could not be made.".into()),
    })
}

/// [`crate::export::save_figure`] in the other process, which reads the
/// document from the disk and writes the PNG, so that the memory a large
/// picture takes is not kept by this one. Answers `None` when there is no
/// other process, so that the picture is saved here instead.
pub fn figure(
    document: &dyn crate::render::PageSource,
    index: usize,
    at: usize,
    to: &str,
) -> Option<Result<(), String>> {
    let asked = Ask::Figure(Figure {
        from: document.path().into(),
        password: document.password().map(str::to_string),
        stamp: document.stamp(),
        index,
        at,
        to: to.into(),
    });
    Some(match apart_until(&asked, &[], true)? {
        Some((Answer::Saved, _)) => Ok(()),
        Some((Answer::Unwritten(why), _)) => Err(why),
        _ => Err("The picture could not be saved.".into()),
    })
}

/// [`crate::export::write_copy`] in the other process, which reads the
/// document from the disk and writes the copy. Answers `None` when there
/// is no other process, so that the copy is made here instead. A process
/// that failed or took too long is not tried again here.
pub fn copy(
    from: &str,
    to: &str,
    copy: &crate::export::Copy,
    new: bool,
    read: Option<crate::render::Stamp>,
) -> Option<Result<Option<crate::export::Copied>, String>> {
    let asked = Ask::Copy {
        from: from.into(),
        to: to.into(),
        copy: copy.clone(),
        new,
        read,
    };
    Some(match apart_until(&asked, &[], true)? {
        Some((Answer::Copied(copied), _)) => Ok(copied),
        Some((Answer::Unwritten(why), _)) => Err(why),
        _ => Err("The copy could not be made.".into()),
    })
}

/// [`rework`] in this process, on a document of at most `limit` bytes, for
/// a copy that [`crate::export::copy_here`] makes. In the other process
/// there is no limit; in the app's own, it is [`LIMIT`].
pub(crate) fn rework_within(
    bytes: Vec<u8>,
    work: &Work,
    limit: usize,
) -> Result<(Vec<u8>, Done), Refused> {
    rework_here(bytes, work, limit).map_err(|bytes| Refused {
        why: match bytes.len() > limit {
            true => Why::TooLarge,
            false => Why::Unreadable,
        },
        bytes,
    })
}

/// A copy of a document of at most `limit` bytes with `password`, made in
/// this process. See [`rework_within`].
pub(crate) fn encrypt_within(bytes: &[u8], password: &str, limit: usize) -> Result<Vec<u8>, Why> {
    match bytes.len() > limit {
        true => Err(Why::TooLarge),
        false => encrypt_here(bytes, password).ok_or(Why::Unreadable),
    }
}

/// [`crate::report::save`] in the other process, which reads both files
/// from the disk and writes the report. Gives `asked` back when there is
/// no other process, so that the report is made here instead. A process
/// that failed or took too long is not tried again here.
pub fn report(
    asked: crate::report::Asked,
) -> Result<Result<crate::report::Lacking, String>, Box<crate::report::Asked>> {
    let ask = Ask::Report(Box::new(asked));
    let Some(answer) = apart_until(&ask, &[], true) else {
        let Ask::Report(asked) = ask else {
            unreachable!()
        };
        return Err(asked);
    };
    Ok(match answer {
        Some((Answer::Reported(lacking), _)) => Ok(lacking),
        Some((Answer::Unwritten(why), _)) => Err(why),
        _ => Err("The report could not be made.".into()),
    })
}

/// The most an attachment may unpack to. A file that unpacks to more is
/// taken to be made to fill the memory of whatever opens it.
pub const ATTACHMENT_MOST: usize = 1 << 30;

/// [`save_attachment`], done here. The document's own files are the leaves
/// of the `/EmbeddedFiles` name tree in the order pdfium counts them, and a
/// file on a page is its annotation's `/FS`. The name must be the one pdfium
/// gave, or nothing is written.
fn attachment_here(asked: &Attachment) -> Answer {
    match read_file(&asked.from, asked.password.as_deref()) {
        Ok(document) => found_attachment(&document, asked).unwrap_or(Answer::Missing),
        // pdfium may read what lopdf cannot.
        Err(_) => Answer::Declined,
    }
}

fn found_attachment(document: &Document, asked: &Attachment) -> Option<Answer> {
    let spec = match asked.carried {
        Carried::Own(index) => {
            let names = document.catalog().ok()?.get(b"Names").ok()?;
            let tree = document.dereference(names).ok()?.1.as_dict().ok()?;
            let mut files = Vec::new();
            let mut seen = Default::default();
            // A tree that names a node twice is counted twice by pdfium and
            // once here, so the places would not agree.
            let whole = leaves(
                document,
                tree.get(b"EmbeddedFiles").ok()?,
                &mut files,
                0,
                &mut seen,
            );
            files.get(index).filter(|_| whole)?.1
        }
        Carried::OnPage { page, index } => {
            let page = *document.get_pages().get(&u32::try_from(page).ok()?)?;
            let annotations = document.get_dictionary(page).ok()?.get(b"Annots").ok()?;
            let annotations = document.dereference(annotations).ok()?.1.as_array().ok()?;
            let annotation = document.dereference(annotations.get(index)?).ok()?.1;
            annotation.as_dict().ok()?.get(b"FS").ok()?
        }
    };
    let spec = document.dereference(spec).ok()?.1.as_dict().ok()?;
    // pdfium names a file by its file specification, as here, and not by
    // its key in the tree, which a program may make a number. It follows a
    // name that is an object of its own, and passes over an empty one.
    let (key, name) = (["UF", "F", "DOS", "Mac", "Unix"].iter()).find_map(|key| {
        let value = document.dereference(spec.get(key.as_bytes()).ok()?).ok()?.1;
        let name = lopdf::decode_text_string(value).ok()?;
        (!name.is_empty()).then_some((*key, name))
    })?;
    if !same_name(&name, &asked.name, key == "UF") {
        return None;
    }
    let embedded = spec.get(b"EF").ok()?;
    let embedded = document.dereference(embedded).ok()?.1.as_dict().ok()?;
    // pdfium looks for the stream under these keys, in this order.
    let stream = (["UF", "F", "DOS", "Mac", "Unix"].iter())
        .find_map(|key| embedded.get(key.as_bytes()).ok())?;
    let stream = document.dereference(stream).ok()?.1.as_stream().ok()?;
    // lopdf takes a `/Filter` that is an object of its own for no filter at
    // all, and would write the file still packed, so pdfium writes it.
    if stream.dict.get(b"Filter").is_ok() && stream.filters().is_err() {
        return Some(Answer::Declined);
    }
    let bytes = match stream.decompressed_content_with_limit(ATTACHMENT_MOST) {
        Ok(bytes) => bytes,
        Err(lopdf::Error::Decompress(lopdf::DecompressError::MemoryLimitExceeded { .. })) => {
            return Some(Answer::TooLarge);
        }
        // A filter lopdf does not know, such as an abbreviated name, is
        // one pdfium may know.
        Err(lopdf::Error::Unimplemented(_)) => return Some(Answer::Declined),
        Err(_) => return None,
    };
    if let Err(why) = crate::atomic_write(std::path::Path::new(&asked.to), &bytes) {
        return Some(Answer::Unwritten(why.to_string()));
    }
    Some(Answer::Saved)
}

/// Whether a file's name as lopdf reads it is the name pdfium gave it.
/// pdfium reads a `/F` that is not Unicode in the system's code page, and
/// on a Mac turns a `/` in it into a `:`, so for a name not read from
/// `/UF` only the letters and digits of the English alphabet, and the dots,
/// are compared when the two differ. Such a name must have a letter or a
/// digit before its last dot, or two names in another alphabet would be
/// the same.
fn same_name(read: &str, given: &str, unicode: bool) -> bool {
    let plain = |name: &str| -> String {
        (name.chars())
            .filter(|c| c.is_ascii_alphanumeric() || *c == '.')
            .collect()
    };
    let (read_plain, given_plain) = (plain(read), plain(given));
    let stem = read_plain
        .rsplit_once('.')
        .map_or(read_plain.as_str(), |(stem, _)| stem);
    read == given
        || (!unicode
            && read_plain == given_plain
            && stem.chars().any(|c| c.is_ascii_alphanumeric()))
}

/// The `(name, value)` pairs of the name tree at `node`, in order, and
/// whether they are all of them. A tree deeper than 32 levels is taken to
/// loop, and a node is read once however often the tree names it, or a
/// crafted tree that names each node twice would take as long as one twice
/// as deep for every level; such a tree is not whole. `/Names` and `/Kids`
/// may be arrays of their own, as pdfium reads them.
fn leaves<'a>(
    document: &'a Document,
    node: &'a Object,
    out: &mut Vec<(&'a Object, &'a Object)>,
    depth: usize,
    seen: &mut std::collections::HashSet<ObjectId>,
) -> bool {
    if let Object::Reference(id) = node {
        if !seen.insert(*id) {
            return false;
        }
    }
    let Some(node) = (depth < 32)
        .then(|| document.dereference(node).ok())
        .flatten()
        .and_then(|(_, node)| node.as_dict().ok())
    else {
        return depth < 32;
    };
    let array = |key: &[u8]| {
        let object = node.get(key).ok()?;
        document.dereference(object).ok()?.1.as_array().ok()
    };
    // A node with both is read as pdfium reads it: by its names alone.
    if let Some(names) = array(b"Names") {
        for [name, value] in names.as_chunks::<2>().0 {
            out.push((name, value));
        }
        true
    } else if let Some(kids) = array(b"Kids") {
        // A tree that is not whole is not read further.
        (kids.iter()).all(|kid| leaves(document, kid, out, depth + 1, seen))
    } else {
        true
    }
}

/// The most a stream is inflated to while two versions of it are compared.
/// A stream larger than this is taken to have changed.
pub(crate) const COMPARED: usize = 256 * 1024 * 1024;

/// `written`, which pdfium saved from the document that was `original`, as
/// an incremental update of `original`: the original bytes unchanged, with
/// only the objects that changed appended after them. A signature covers the
/// bytes of the file as it was signed, so this is how a signed document is
/// changed without breaking its signature.
///
/// pdfium's save keeps every object's number, which is what makes this
/// possible: an object is compared with the object of the same number in
/// the original. A stream counts as unchanged when only its compression
/// differs, because pdfium compresses every stream it saves.
///
/// Answers `Unwritten::Certified` when the original is certified and its
/// certification does not allow `update`. Answers `Unwritten::Failed` when
/// lopdf cannot read either version, when the original is encrypted or its
/// cross-reference table had to be rebuilt, when the update, read back, is
/// not the document pdfium wrote. Answers `Unwritten::Stopped` when the
/// other process that does it takes too long or ends partway.
pub fn incremental(original: &[u8], written: &[u8], update: Update) -> Result<Vec<u8>, Unwritten> {
    match apart(&Ask::Incremental(update), &[original, written]) {
        Some(Some((Answer::Updated, bytes))) => Ok(bytes),
        Some(Some((Answer::Certified, _))) => Err(Unwritten::Certified),
        Some(Some((Answer::Locked, _))) => Err(Unwritten::Locked),
        Some(Some((Answer::Closed, _))) => Err(Unwritten::Closed),
        Some(Some(_)) => Err(Unwritten::Failed),
        Some(None) => Err(Unwritten::Stopped),
        None => incremental_here(original, written, update),
    }
}

/// [`incremental`], done in this process.
fn incremental_here(original: &[u8], written: &[u8], update: Update) -> Result<Vec<u8>, Unwritten> {
    let old = read_bytes(original).map_err(|_| Unwritten::Failed)?;
    if !certification_allows(&old, update) {
        return Err(Unwritten::Certified);
    }
    let new = (read_bytes(written).ok())
        .filter(read_whole)
        .ok_or(Unwritten::Failed)?;
    // The `/P` of a signature's `/Lock` says what may change after it, as a
    // certification's does.
    let before = fields_of(&old).ok_or(Unwritten::Failed)?;
    let closed = locks_of(&old, &before)
        .filter_map(|lock| old.dereference(lock.get(b"P").ok()?).ok()?.1.as_i64().ok())
        .any(|allowed| !update.allowed_by(allowed));
    if update == Update::Fields {
        let after = fields_of(&new).ok_or(Unwritten::Failed)?;
        if closed || fills_a_locked_field(&old, &before, &after) {
            return Err(Unwritten::Locked);
        }
    }
    if closed {
        return Err(Unwritten::Closed);
    }
    made_incremental(original, old, new).ok_or(Unwritten::Failed)
}

/// Every form field that has a name, by its full name. See [`fields_of`].
type Fields<'a> = Vec<(String, &'a lopdf::Dictionary)>;

/// Whether `after`, the fields of a new version of `old`, gives one another
/// value than `before`, the fields of `old`, where a signature in `old`
/// locks that field (its `/Lock`, which the specification calls FieldMDP).
/// Filling it in would make the signature invalid.
fn fills_a_locked_field(old: &Document, before: &Fields, after: &Fields) -> bool {
    let locked: Vec<Locks> = locks_of(old, before)
        .map(|lock| {
            let named = (array_in(old, lock, b"Fields").iter())
                .filter_map(|name| lopdf::decode_text_string(old.dereference(name).ok()?.1).ok())
                .collect();
            match lock.get(b"Action").and_then(Object::as_name).ok() {
                Some(b"Include") => Locks::These(named),
                Some(b"Exclude") => Locks::AllBut(named),
                _ => Locks::AllBut(Vec::new()),
            }
        })
        .collect();
    fn value<'a>(fields: &[(String, &'a lopdf::Dictionary)], name: &str) -> Option<&'a Object> {
        (fields.iter())
            .find(|(other, _)| other == name)
            .and_then(|(_, field)| field.get(b"V").ok())
    }
    (after.iter()).any(|(name, field)| {
        let changed = match (value(before, name), field.get(b"V").ok()) {
            (Some(was), Some(is)) => !same(was, is),
            (was, is) => was.is_some() != is.is_some(),
        };
        changed
            && (locked.iter()).any(|lock| match lock {
                Locks::These(names) => names.contains(name),
                Locks::AllBut(names) => !names.contains(name),
            })
    })
}

/// The `/Lock` of every signature among `fields` that has been signed.
fn locks_of<'a, 'b>(
    document: &'a Document,
    fields: &'b [(String, &'a lopdf::Dictionary)],
) -> impl Iterator<Item = &'a lopdf::Dictionary> + use<'a, 'b> {
    (fields.iter()).filter_map(move |(_, field)| {
        let signature = field.get(b"FT").and_then(Object::as_name).ok() == Some(b"Sig");
        let lock = field
            .get(b"Lock")
            .ok()
            .filter(|_| signature && field.has(b"V"))?;
        document.dereference(lock).ok()?.1.as_dict().ok()
    })
}

/// The array at `key` in `dictionary`, written there or in an object of its
/// own, or an empty one if there is none.
fn array_in<'a>(
    document: &'a Document,
    dictionary: &'a lopdf::Dictionary,
    key: &[u8],
) -> &'a [Object] {
    (dictionary.get(key).ok())
        .and_then(|array| document.dereference(array).ok()?.1.as_array().ok())
        .map_or(&[], |array| array.as_slice())
}

/// Which fields a signature's `/Lock` locks, by their full names.
enum Locks {
    These(Vec<String>),
    AllBut(Vec<String>),
}

/// Every form field of `document` that has a name, by its full name: the
/// names of its parents and its own, joined by points. A field is a child of
/// one other, so one met again is not looked into: a tree that loops, or
/// whose fields share their children, would otherwise be walked without end.
///
/// `None` if the names come to more than [`NAMES_MOST`]. Every name holds
/// those of the fields above it, so a small file with fields nested
/// thousands deep could fill the memory with them.
fn fields_of(document: &Document) -> Option<Fields<'_>> {
    let form = (document.catalog().ok())
        .and_then(|catalog| catalog.get(b"AcroForm").ok())
        .and_then(|form| document.dereference(form).ok()?.1.as_dict().ok());
    let Some(form) = form else {
        return Some(Vec::new());
    };
    let mut out = Vec::new();
    let mut held = 0;
    let mut seen = std::collections::HashSet::new();
    // The first field is on top, and each one's children go above the next.
    let mut waiting: Vec<(&Object, String)> = (array_in(document, form, b"Fields").iter().rev())
        .map(|field| (field, String::new()))
        .collect();
    while let Some((node, parent)) = waiting.pop() {
        let Ok((id, Object::Dictionary(field))) = document.dereference(node) else {
            continue;
        };
        if id.is_some_and(|id| !seen.insert(id)) {
            continue;
        }
        let own = (field.get(b"T").ok())
            .and_then(|t| lopdf::decode_text_string(document.dereference(t).ok()?.1).ok());
        let name = match &own {
            Some(own) if parent.is_empty() => own.clone(),
            Some(own) => format!("{parent}.{own}"),
            None => parent,
        };
        let kids = array_in(document, field, b"Kids");
        // Counted before it is copied, for the field and each of its kids.
        held += name.len() * (kids.len() + 1);
        if held > NAMES_MOST {
            return None;
        }
        if own.is_some() {
            out.push((name.clone(), field));
        }
        waiting.extend(kids.iter().rev().map(|kid| (kid, name.clone())));
    }
    Some(out)
}

/// The most bytes the full names of a form's fields may take. A form of ten
/// thousand fields takes about one megabyte.
const NAMES_MOST: usize = 64 << 20;

/// The update itself, once the certification allows it.
fn made_incremental(original: &[u8], old: Document, mut new: Document) -> Option<Vec<u8>> {
    if old.was_encrypted() || old.xref_start == 0 {
        return None;
    }
    generations(&mut new, &old);
    let mut update = lopdf::IncrementalDocument::create_from(original.to_vec(), old);
    let changed: Vec<(ObjectId, Object)> = (new.objects.iter())
        .filter(|(_, object)| !layout(object))
        .filter(|(id, object)| {
            let before = update.get_prev_documents().objects.get(id);
            !before.is_some_and(|before| same(before, object))
        })
        .map(|(id, object)| (*id, object.clone()))
        .collect();
    let max_id = update.get_prev_documents().max_id.max(new.max_id);
    let appended = &mut update.new_document;
    for (id, object) in changed {
        appended.objects.insert(id, object);
    }
    appended.max_id = max_id;
    for key in [b"Root".as_slice(), b"Info"] {
        match new.trailer.get(key) {
            Ok(value) => appended.trailer.set(key, value.clone()),
            Err(_) => {
                appended.trailer.remove(key);
            }
        }
    }
    let mut bytes = Vec::new();
    update.save_to(&mut bytes).ok()?;
    let read = read_bytes(&bytes).ok()?;
    if read.xref_recovery.is_some() {
        return None;
    }
    let whole = (new.objects.iter())
        .filter(|(_, object)| !layout(object))
        .all(|(id, object)| read.objects.get(id).is_some_and(|got| same(got, object)));
    whole.then_some(bytes)
}

/// A document written as small as lopdf can write it: objects nothing
/// refers to dropped, streams compressed, and the other objects packed into
/// compressed object streams. pdfium leaves a removed page's objects in the
/// file and writes every object on its own, so a document it has saved
/// comes out smaller every time. The document is written whole, so Adobe's
/// usage rights no longer hold in it and are taken out, or Adobe Reader
/// would say it was changed.
/// When the app is ending, the other process is stopped and the document
/// is answered as it was.
pub fn compact(bytes: Vec<u8>) -> Vec<u8> {
    let work = Work {
        unrights: crate::markup::usage_rights(&bytes),
        ..Default::default()
    };
    rework_until(bytes, &work, true).map_or_else(|refused| refused.bytes, |(bytes, _)| bytes)
}

/// The document in `bytes`, changed by `work` and then compacted. A
/// document the work did not change is written only if that makes it
/// smaller.
///
/// Answers `Err` with `bytes` as they were ([`Refused`]) when lopdf cannot read them,
/// when the document is encrypted, when the result does not read back as
/// the same document, when an unchanged document comes out no smaller, or
/// when the other process that does the work fails. Done in this process,
/// a document over [`LIMIT`] is not read at all.
pub fn rework(bytes: Vec<u8>, work: &Work) -> Result<(Vec<u8>, Done), Refused> {
    rework_until(bytes, work, false)
}

/// [`rework`], given up on when the app is ending if `quits`.
fn rework_until(bytes: Vec<u8>, work: &Work, quits: bool) -> Result<(Vec<u8>, Done), Refused> {
    match apart_until(&Ask::Rework(Box::new(work.clone())), &[&bytes], quits) {
        Some(Some((Answer::Reworked(done), written))) => Ok((written, done)),
        Some(Some(_)) => Err(Refused {
            bytes,
            why: Why::Unreadable,
        }),
        Some(None) => Err(Refused {
            bytes,
            why: Why::Stopped,
        }),
        None => rework_within(bytes, work, LIMIT),
    }
}

/// A document [`rework`] did not change, as it was given.
#[derive(Debug)]
pub struct Refused {
    pub bytes: Vec<u8>,
    pub why: Why,
}

/// Why [`rework`] did not change a document.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Why {
    /// lopdf cannot read it, or the result did not check out.
    Unreadable,
    /// The work was done in this process, and the document is over
    /// [`LIMIT`].
    TooLarge,
    /// The other process that does the work took too long or ended
    /// partway.
    Stopped,
}

/// [`rework`], done in this process, on a document of at most `limit` bytes.
fn rework_here(bytes: Vec<u8>, work: &Work, limit: usize) -> Result<(Vec<u8>, Done), Vec<u8>> {
    if bytes.len() > limit {
        return Err(bytes);
    }
    match read_bytes(&bytes) {
        Ok(mut document) if !document.was_encrypted() && read_whole(&document) => {
            let was = Shape::of(&document);
            let mut done = Done::default();
            let changed = work.apply(&mut document, &mut done, limit);
            if !work.order.is_empty() && !done.ordered {
                return Err(bytes);
            }
            smaller(document, bytes, changed, was).map(|written| (written, done))
        }
        _ => Err(bytes),
    }
}

/// What a document read from a file must still be once lopdf has worked on
/// it: the same number of pages, and no more references to objects that
/// are not there.
struct Shape {
    pages: usize,
    missing: usize,
}

impl Shape {
    fn of(document: &Document) -> Shape {
        let mut missing = 0;
        let mut waiting: Vec<&Object> = document.objects.values().collect();
        waiting.extend(document.trailer.iter().map(|(_, value)| value));
        while let Some(object) = waiting.pop() {
            match object {
                Object::Reference(id) => missing += !document.objects.contains_key(id) as usize,
                Object::Array(items) => waiting.extend(items),
                Object::Dictionary(dictionary) => waiting.extend(dictionary.iter().map(|(_, v)| v)),
                Object::Stream(stream) => waiting.extend(stream.dict.iter().map(|(_, v)| v)),
                _ => {}
            }
        }
        Shape {
            pages: document.get_pages().len(),
            missing,
        }
    }

    /// Whether `self`, after the work, is no worse than `was`, before it.
    fn holds(&self, was: &Shape) -> bool {
        self.pages == was.pages && self.missing <= was.missing
    }
}

/// `document`, which was read from `bytes`, written as [`compact`] writes
/// it. Unless it was `changed`, it is written only if that is smaller. What
/// is written is read back and compared with `document`, and with `was`,
/// the shape of the document before the work.
fn smaller(
    mut document: Document,
    bytes: Vec<u8>,
    changed: bool,
    was: Shape,
) -> Result<Vec<u8>, Vec<u8>> {
    prune(&mut document);
    // PDF/A forbids a filter on the XMP metadata, so that it can be read
    // without a PDF reader, and pdfium leaves it uncompressed too.
    for object in document.objects.values_mut() {
        if let Object::Stream(stream) = object {
            if stream.dict.get(b"Type").and_then(Object::as_name).ok() == Some(b"Metadata") {
                stream.allows_compression = false;
            }
        }
    }
    document.compress();
    // Object and cross-reference streams came with PDF 1.5. A file that says
    // it is older, as PDF/A-1 does, is written without them.
    let modern = document.version.as_str() >= "1.5";
    let options = lopdf::SaveOptions::builder()
        .use_object_streams(modern)
        .use_xref_streams(modern)
        .build();
    let mut written = Vec::new();
    if document.save_with_options(&mut written, options).is_err()
        || (!changed && written.len() >= bytes.len())
    {
        return Err(bytes);
    }
    let Ok(read) = read_bytes(&written) else {
        return Err(bytes);
    };
    if read.xref_recovery.is_some() || !Shape::of(&read).holds(&was) {
        return Err(bytes);
    }
    let whole = (document.objects.iter())
        .filter(|(_, object)| !layout(object))
        .all(|(id, object)| read.objects.get(id).is_some_and(|got| same(got, object)));
    if whole {
        Ok(written)
    } else {
        Err(bytes)
    }
}

/// pdfium writes every object as generation 0. An object that `old`
/// numbers with a later generation is given that generation back in `new`,
/// with every reference to it, so that it compares with the original and
/// is not appended again with everything that refers to it.
fn generations(new: &mut Document, old: &Document) {
    let later: std::collections::HashMap<u32, u16> = (old.objects.keys())
        .filter(|&&(number, generation)| generation != 0 && !old.objects.contains_key(&(number, 0)))
        .copied()
        .collect();
    if later.is_empty() {
        return;
    }
    let mut again = |(number, generation): &mut ObjectId| {
        if *generation == 0 {
            *generation = later.get(number).copied().unwrap_or(0);
        }
    };
    new.objects = std::mem::take(&mut new.objects)
        .into_iter()
        .map(|((number, generation), mut object)| {
            each_reference(&mut object, &mut again);
            let generation = match generation {
                0 => later.get(&number).copied().unwrap_or(0),
                given => given,
            };
            ((number, generation), object)
        })
        .collect();
    (new.trailer.iter_mut()).for_each(|(_, value)| each_reference(value, &mut again));
}

/// Whether lopdf read every object the file lists. Reading leniently, it
/// skips an object it cannot parse, and a document written from what it
/// read would be without that object.
fn read_whole(document: &Document) -> bool {
    use lopdf::xref::XrefEntry;
    (document.reference_table.entries.iter()).all(|(&number, entry)| match *entry {
        XrefEntry::Normal { generation, .. } => {
            document.objects.contains_key(&(number, generation))
        }
        XrefEntry::Compressed { .. } => document.objects.contains_key(&(number, 0)),
        _ => true,
    })
}

/// Whether a document allows `update` to be added. A document that is not
/// certified allows any update, and a certification what its `/P` says
/// ([`Update::allowed_by`]). A certification that cannot be read allows
/// nothing.
fn certification_allows(document: &Document, update: Update) -> bool {
    fn dictionary<'a>(document: &'a Document, object: &'a Object) -> Option<&'a lopdf::Dictionary> {
        document.dereference(object).ok()?.1.as_dict().ok()
    }
    let deref = |object| dictionary(document, object);
    let Ok(catalog) = document.catalog() else {
        return false;
    };
    let Ok(perms) = catalog.get(b"Perms") else {
        return true;
    };
    let Some(perms) = deref(perms) else {
        return false;
    };
    let Ok(signature) = perms.get(b"DocMDP") else {
        return true;
    };
    let Some(signature) = deref(signature) else {
        return false;
    };
    let allowed = (array_in(document, signature, b"Reference").iter())
        .filter_map(deref)
        .filter_map(|reference| deref(reference.get(b"TransformParams").ok()?))
        .find_map(|params| {
            (document
                .dereference(params.get(b"P").ok()?)
                .ok()?
                .1
                .as_i64())
            .ok()
        })
        .unwrap_or(2);
    update.allowed_by(allowed)
}

/// Whether an object is part of how the file is laid out rather than of the
/// document: a stream of objects or of cross-references, which a save makes
/// anew.
fn layout(object: &Object) -> bool {
    matches!(object.type_name(), Ok(b"ObjStm" | b"XRef"))
}

/// Whether two versions of an object say the same thing. A string is the
/// same whether it is written in hexadecimal or not, a number whether it
/// is written with a point or not, and a stream is compared by what it
/// holds, not by how it is compressed. pdfium writes numbers with fewer
/// digits than some files have, so numbers within a hundred-thousandth of
/// their size of each other are the same.
fn same(one: &Object, other: &Object) -> bool {
    let close = |one: f32, other: f32| (one - other).abs() <= 1e-5 * one.abs().max(1.0);
    match (one, other) {
        (Object::String(one, _), Object::String(other, _)) => one == other,
        (Object::Integer(whole), Object::Real(real))
        | (Object::Real(real), Object::Integer(whole)) => close(*whole as f32, *real),
        (Object::Real(one), Object::Real(other)) => close(*one, *other),
        (Object::Array(one), Object::Array(other)) => {
            one.len() == other.len() && one.iter().zip(other).all(|(a, b)| same(a, b))
        }
        (Object::Dictionary(one), Object::Dictionary(other)) => same_entries(one, other, &[]),
        (Object::Stream(one), Object::Stream(other)) => {
            let encoding = [b"Filter".as_slice(), b"DecodeParms", b"Length"];
            // Equal bytes have an equal length, however `/Length` is written.
            (one.content == other.content && same_entries(&one.dict, &other.dict, &[b"Length"]))
                || (same_entries(&one.dict, &other.dict, &encoding)
                    && content_of(one).is_some_and(|content| Some(content) == content_of(other)))
        }
        _ => one == other,
    }
}

/// Whether two dictionaries have the same entries, apart from `ignored`.
fn same_entries(one: &lopdf::Dictionary, other: &lopdf::Dictionary, ignored: &[&[u8]]) -> bool {
    let kept = |dictionary: &lopdf::Dictionary| {
        (dictionary.iter())
            .filter(|(key, _)| !ignored.contains(&key.as_slice()))
            .count()
    };
    kept(one) == kept(other)
        && (one.iter())
            .filter(|(key, _)| !ignored.contains(&key.as_slice()))
            .all(|(key, value)| other.get(key).is_ok_and(|theirs| same(value, theirs)))
}

/// Drop every object that cannot be reached from the trailer. lopdf's own
/// `prune_objects` takes seconds on a long book, because it looks each
/// reference up in a list.
fn prune(document: &mut Document) {
    let reached = reached_from(document, document.trailer.iter().map(|(_, v)| v).collect());
    document.objects.retain(|id, _| reached.contains(id));
}

/// Every object that can be reached from the objects `waiting`.
fn reached_from<'a>(
    document: &'a Document,
    mut waiting: Vec<&'a Object>,
) -> std::collections::HashSet<ObjectId> {
    let mut reached = std::collections::HashSet::new();
    while let Some(object) = waiting.pop() {
        match object {
            Object::Reference(id) => {
                if reached.insert(*id) {
                    waiting.extend(document.objects.get(id));
                }
            }
            Object::Array(items) => waiting.extend(items),
            Object::Dictionary(dictionary) => waiting.extend(dictionary.iter().map(|(_, v)| v)),
            Object::Stream(stream) => waiting.extend(stream.dict.iter().map(|(_, v)| v)),
            _ => {}
        }
    }
    reached
}

/// `see` shown every dictionary written in `object`, itself included, and
/// none that it refers to.
fn each_dictionary(object: &Object, see: &mut impl FnMut(&lopdf::Dictionary)) {
    let dictionary = match object {
        Object::Dictionary(dictionary) => dictionary,
        Object::Stream(stream) => &stream.dict,
        Object::Array(items) => {
            return (items.iter()).for_each(|item| each_dictionary(item, see));
        }
        _ => return,
    };
    see(dictionary);
    (dictionary.iter()).for_each(|(_, value)| each_dictionary(value, see));
}

/// `change` done to every reference in `object`.
fn each_reference(object: &mut Object, change: &mut impl FnMut(&mut ObjectId)) {
    let entries = match object {
        Object::Reference(id) => return change(id),
        Object::Array(items) => {
            return (items.iter_mut()).for_each(|item| each_reference(item, change));
        }
        Object::Dictionary(entries) => entries,
        Object::Stream(stream) => &mut stream.dict,
        _ => return,
    };
    (entries.iter_mut()).for_each(|(_, value)| each_reference(value, change));
}

/// What a stream holds once its filters are undone, if that can be said.
pub(crate) fn content_of(stream: &lopdf::Stream) -> Option<Vec<u8>> {
    match stream.dict.has(b"Filter") {
        true => stream.decompressed_content_with_limit(COMPARED).ok(),
        false => Some(stream.content.clone()),
    }
}

/// The details of a document a reader can change, as its `/Info` gives
/// them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Details {
    pub title: String,
    pub author: String,
    pub subject: String,
    /// The program that made the document, `/Creator`. Left as it is when
    /// `None`.
    #[serde(default)]
    pub made_with: Option<String>,
}

/// Said when lopdf does not read a document whose details are to change.
const DETAILS_NOT_WRITTEN: &str = "The details of this document cannot be changed here: \
     its file is written in a way that cannot be changed safely.";

/// Said when a document is too large to be changed in the app's own process.
pub const TOO_LARGE: &str = "it is too large to be changed here.";

/// Said when the other process that changes a document took too long or
/// ended partway.
pub const STOPPED: &str = "changing the file took too long or stopped partway, \
     so the file was left as it was.";

/// Write `details` into the document at `path`, with the time of the change.
/// A detail left empty is taken out. The document's XMP metadata, where it
/// has some, is left as it is.
// ponytail: other programs that prefer XMP to `/Info` show the old title;
// write `dc:title` too if that is ever seen.
pub fn write_details(path: &str, details: &Details) -> Result<(), String> {
    let work = Work {
        details: Some(details.clone()),
        ..Work::default()
    };
    crate::markup::rewrite(path, Update::Other, |bytes| match rework(bytes, &work) {
        Ok((bytes, done)) => Ok(crate::markup::Saved {
            bytes,
            signed: done.signed,
        }),
        Err(refused) => Err(match refused.why {
            Why::TooLarge => {
                format!("The details of this document cannot be changed: {TOO_LARGE}")
            }
            Why::Stopped => {
                format!("The details of this document could not be changed: {STOPPED}")
            }
            Why::Unreadable => DETAILS_NOT_WRITTEN.into(),
        }),
    })
}

/// [`write_details`]'s change to the document.
fn set_details(document: &mut Document, details: &Details) {
    let info = match document.trailer.get(b"Info") {
        Ok(Object::Reference(id)) if document.get_dictionary(*id).is_ok() => *id,
        held => {
            let info = match held {
                Ok(Object::Dictionary(info)) => info.clone(),
                _ => lopdf::Dictionary::new(),
            };
            let id = document.add_object(info);
            document.trailer.set("Info", id);
            id
        }
    };
    let now = chrono::Utc::now().format("D:%Y%m%d%H%M%SZ").to_string();
    let Ok(info) = document.get_dictionary_mut(info) else {
        return;
    };
    let given = [
        ("Title", &details.title),
        ("Author", &details.author),
        ("Subject", &details.subject),
    ];
    for (key, value) in given {
        match value.trim() {
            "" => {
                info.remove(key.as_bytes());
            }
            value => info.set(key, lopdf::text_string(value)),
        }
    }
    if let Some(made_with) = &details.made_with {
        info.set("Creator", lopdf::text_string(made_with));
    }
    info.set("ModDate", Object::string_literal(now));
}

/// Whether the document carries a digital signature: a signature dictionary
/// with something in its `/Contents`. A blank signature field is not one.
pub fn signed(document: &Document) -> bool {
    document.objects.values().any(|object| {
        let dictionary = match object {
            Object::Dictionary(dictionary) => dictionary,
            Object::Stream(stream) => &stream.dict,
            _ => return false,
        };
        dictionary.has(b"ByteRange")
            && (dictionary.get(b"Contents"))
                .and_then(Object::as_str)
                .is_ok_and(|contents| contents.iter().any(|&byte| byte != 0))
    })
}

/// A JPEG decoded only if its own header gives no more pixels than the
/// picture's dictionary, which the limits on what is decoded were checked
/// against, and decodes to at most `limit` bytes. The header can say
/// otherwise, and would be believed: a JPEG whose dictionary says it is
/// grey can hold three or four colours a pixel.
fn jpeg_sized(
    content: &[u8],
    width: u32,
    height: u32,
    limit: usize,
) -> Option<image::DynamicImage> {
    let mut reader =
        image::ImageReader::with_format(std::io::Cursor::new(content), image::ImageFormat::Jpeg);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(width);
    limits.max_image_height = Some(height);
    limits.max_alloc = (limits.max_alloc).map(|most| most.min(limit as u64));
    reader.limits(limits);
    reader.decode().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::{dictionary, Stream};

    /// A stream of objects that unpacks to more than [`PACKED_MOST`] is not
    /// unpacked, and what it held is noticed to be missing.
    #[test]
    fn a_stream_of_objects_that_unpacks_without_end_is_left_out() {
        for (spaces, whole) in [(1 << 10, true), (PACKED_MOST, false)] {
            let mut packed = b"9 0 (within)".to_vec();
            packed.resize(packed.len() + spaces, b' ');
            let mut packed = lopdf::Stream::new(lopdf::Dictionary::new(), packed);
            packed.compress().unwrap();
            let mut bytes = b"%PDF-1.7\n".to_vec();
            let mut entries = vec![0u8; 7];
            let mut add = |bytes: &mut Vec<u8>, number: u32, written: &[u8]| {
                entries.push(1);
                entries.extend((bytes.len() as u32).to_be_bytes());
                entries.extend([0, 0]);
                bytes.extend(format!("{number} 0 obj\n").into_bytes());
                bytes.extend(written);
                bytes.extend(b"\nendobj\n");
                entries.clone()
            };
            add(&mut bytes, 1, b"<< /Type /Catalog /Pages 2 0 R >>");
            add(&mut bytes, 2, b"<< /Type /Pages /Kids [] /Count 0 >>");
            let mut written = format!(
                "<< /Type /ObjStm /N 1 /First 4 /Filter /FlateDecode /Length {} >>\nstream\n",
                packed.content.len()
            )
            .into_bytes();
            written.extend(&packed.content);
            written.extend(b"\nendstream");
            let mut entries = add(&mut bytes, 3, &written);
            // Object 9 is the first in object 3.
            entries.extend([2, 0, 0, 0, 3, 0, 0]);
            let table = bytes.len();
            bytes.extend(
                format!(
                    "4 0 obj\n<< /Type /XRef /Size 10 /Root 1 0 R /W [1 4 2] /Index [0 4 9 1] \
                     /Length {} >>\nstream\n",
                    entries.len()
                )
                .into_bytes(),
            );
            bytes.extend(&entries);
            bytes.extend(format!("\nendstream\nendobj\nstartxref\n{table}\n%%EOF\n").into_bytes());
            let read = read_bytes(&bytes).unwrap();
            assert_eq!(read.objects.contains_key(&(9, 0)), whole, "{spaces}");
            assert_eq!(read_whole(&read), whole, "{spaces}");
        }
    }

    /// A form's fields nested thousands deep are not read, since each full
    /// name repeats the ones above it. Fields nested deeper than any real
    /// form's, with names that come to little, are.
    #[test]
    fn field_names_that_would_fill_the_memory_are_not_read() {
        for (deep, length, read) in [(100, 10, true), (1000, 2000, false)] {
            let mut document = Document::with_version("1.7");
            let name = document.add_object(Object::string_literal("n".repeat(length)));
            let mut field = document.add_object(dictionary! { "T" => name });
            for _ in 1..deep {
                field =
                    document.add_object(dictionary! { "T" => name, "Kids" => vec![field.into()] });
            }
            let form = document.add_object(dictionary! { "Fields" => vec![field.into()] });
            let catalog = document.add_object(dictionary! { "AcroForm" => form });
            document.trailer.set("Root", catalog);
            let fields = fields_of(&document).map(|fields| fields.len());
            assert_eq!(fields, read.then_some(deep));
        }
    }

    /// **A copy with a password is read back decrypted**, and refused when
    /// what it decrypts to is not the document. One byte of a stream's
    /// ciphertext is changed here, which leaves the file's shape as it was.
    #[test]
    fn a_password_copy_that_decrypts_to_something_else_is_refused() {
        let bytes = std::fs::read(crate::fixture::prose_pdf()).unwrap();
        let written = encrypt_here(&bytes, "sesame").expect("a copy with a password");
        let read =
            Document::load_mem_with_options(&written, lopdf::LoadOptions::with_password("sesame"))
                .unwrap();
        let was = Shape::of(&read);
        assert!(reads_back(&written, "sesame", &read.objects, &was));
        // The first byte after the first `stream` keyword, which is in the
        // stream's initialisation vector, so the rest still decrypts.
        let at = (written.windows(7))
            .enumerate()
            .find(|(at, window)| *window == b"stream\n" && &written[at - 3..*at] != b"end")
            .map(|(at, _)| at + 7)
            .unwrap();
        let mut changed = written.clone();
        changed[at] ^= 0x01;
        let shaped =
            Document::load_mem_with_options(&changed, lopdf::LoadOptions::with_password("sesame"))
                .is_ok_and(|read| read.xref_recovery.is_none() && Shape::of(&read).holds(&was));
        assert!(shaped, "the shape alone does not tell");
        assert!(!reads_back(&changed, "sesame", &read.objects, &was));
    }

    /// A JPEG larger than its dictionary says is not decoded at all.
    #[test]
    fn a_jpeg_past_its_stated_size_is_not_decoded() {
        let mut jpeg = Vec::new();
        let picture = image::DynamicImage::ImageRgb8(image::RgbImage::new(40, 30));
        let encoder = image::codecs::jpeg::JpegEncoder::new(&mut jpeg);
        picture.write_with_encoder(encoder).unwrap();
        assert!(jpeg_sized(&jpeg, 40, 30, 3600).is_some());
        assert!(jpeg_sized(&jpeg, 20, 30, 3600).is_none());
        assert!(jpeg_sized(&jpeg, 40, 15, 3600).is_none());
    }

    /// **A JPEG is decoded only up to the limit at the colours its own
    /// header gives**, not those its dictionary says: a colour JPEG said
    /// to be grey would be three times the size the limit was checked at.
    #[test]
    fn a_jpeg_is_held_to_the_limit_at_its_own_colours() {
        let mut jpeg = Vec::new();
        let picture = image::DynamicImage::ImageRgb8(image::RgbImage::new(40, 30));
        let encoder = image::codecs::jpeg::JpegEncoder::new(&mut jpeg);
        picture.write_with_encoder(encoder).unwrap();
        assert!(jpeg_sized(&jpeg, 40, 30, 40 * 30).is_none(), "grey's size");
        assert!(jpeg_sized(&jpeg, 40, 30, 40 * 30 * 3).is_some());
    }

    /// Two pictures with the same pixels and palettes that differ only in
    /// bytes that are not UTF-8 stay two pictures, and two that are the
    /// same become one.
    #[test]
    fn pictures_that_differ_in_their_palettes_are_not_merged() {
        let mut document = Document::with_version("1.7");
        let picture = |palette: &[u8]| {
            Stream::new(
                dictionary! {
                    "Type" => "XObject", "Subtype" => "Image", "Width" => 2, "Height" => 1,
                    "BitsPerComponent" => 8,
                    "ColorSpace" => vec![
                        "Indexed".into(), "DeviceRGB".into(), 1.into(),
                        Object::String(palette.to_vec(), lopdf::StringFormat::Literal),
                    ],
                },
                vec![0, 1],
            )
        };
        let red = document.add_object(picture(&[0xff, 0x80, 0x80, 0xc0, 0x90, 0x90]));
        let blue = document.add_object(picture(&[0x80, 0x80, 0xff, 0x90, 0x90, 0xc0]));
        let again = document.add_object(picture(&[0xff, 0x80, 0x80, 0xc0, 0x90, 0x90]));
        assert!(merge_twins(&mut document));
        assert!(document.objects.contains_key(&red));
        assert!(document.objects.contains_key(&blue));
        assert!(!document.objects.contains_key(&again));
    }

    /// Two annotations that are the same, written without a `/Type`, stay
    /// two: each belongs to the page that lists it.
    #[test]
    fn annotations_without_a_type_are_not_merged() {
        let mut document = Document::with_version("1.7");
        let annotation = || {
            dictionary! {
                "Subtype" => "Link",
                "Rect" => vec![0.into(), 0.into(), 10.into(), 10.into()],
            }
        };
        let one = document.add_object(annotation());
        let other = document.add_object(annotation());
        merge_twins(&mut document);
        assert!(document.objects.contains_key(&one) && document.objects.contains_key(&other));
    }

    /// **A name tree that names each node twice is read in a moment**, not
    /// in the two to the thirtieth steps a walk of every name would take.
    #[test]
    fn a_tree_naming_its_nodes_twice_is_read_once() {
        let mut document = Document::with_version("1.7");
        let mut node = document.add_object(dictionary! {
            "Names" => vec![Object::string_literal("data.csv"), Object::Null],
        });
        for _ in 0..30 {
            node = document.add_object(dictionary! { "Kids" => vec![node.into(), node.into()] });
        }
        let began = std::time::Instant::now();
        let mut out = Vec::new();
        let root = Object::Reference(node);
        // pdfium would count it more than once, so it is not whole.
        assert!(!leaves(
            &document,
            &root,
            &mut out,
            0,
            &mut Default::default()
        ));
        assert_eq!(out.len(), 1);
        assert!(began.elapsed().as_secs() < 1, "{:?}", began.elapsed());
    }

    /// A document carrying one file, `spec` being its file specification
    /// without `/EF`, and the file packed with `filter`.
    fn carrying(spec: lopdf::Dictionary, filter: Option<&str>) -> Document {
        let mut document = Document::with_version("1.7");
        let mut dict = dictionary! {};
        if let Some(filter) = filter {
            dict.set("Filter", Object::Name(filter.as_bytes().to_vec()));
        }
        let stream = document.add_object(lopdf::Stream::new(dict, b"words".to_vec()));
        let mut spec = spec;
        spec.set("EF", dictionary! { "F" => stream });
        let spec = document.add_object(spec);
        let catalog = document.add_object(dictionary! {
            "Type" => "Catalog",
            "Names" => dictionary! {
                "EmbeddedFiles" => dictionary! {
                    "Names" => vec![Object::string_literal("0"), spec.into()],
                },
            },
        });
        document.trailer.set("Root", catalog);
        document
    }

    fn asked(name: &str, to: &str) -> Attachment {
        Attachment {
            from: String::new(),
            password: None,
            carried: Carried::Own(0),
            name: name.into(),
            to: to.into(),
        }
    }

    /// A file is found as pdfium names it, passing over an empty `/UF`, and
    /// a file packed in a way lopdf does not know is left to pdfium. A file
    /// that cannot be written says why.
    #[test]
    fn an_attachment_lopdf_cannot_unpack_is_left_to_pdfium() {
        let dir = std::env::temp_dir().join(format!("moonowl-carrying-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let to = dir.join("notes.txt").to_string_lossy().into_owned();
        let spec = || {
            dictionary! {
                "UF" => Object::string_literal(""),
                "F" => Object::string_literal("notes.txt"),
            }
        };
        let plain = carrying(spec(), None);
        assert!(matches!(
            found_attachment(&plain, &asked("notes.txt", &to)),
            Some(Answer::Saved)
        ));
        assert_eq!(std::fs::read(&to).unwrap(), b"words");
        let abbreviated = carrying(spec(), Some("Fl"));
        assert!(matches!(
            found_attachment(&abbreviated, &asked("notes.txt", &to)),
            Some(Answer::Declined)
        ));
        let nowhere = dir
            .join("notes.txt")
            .join("in-a-file")
            .to_string_lossy()
            .into_owned();
        assert!(matches!(
            found_attachment(&plain, &asked("notes.txt", &nowhere)),
            Some(Answer::Unwritten(_))
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `/Names` and `/Kids` that are arrays of their own are read, as
    /// pdfium reads them.
    #[test]
    fn a_tree_whose_arrays_are_objects_of_their_own_is_read() {
        let mut document = Document::with_version("1.7");
        let names = document.add_object(vec![Object::string_literal("first.pdf"), Object::Null]);
        let first = document.add_object(dictionary! { "Names" => names });
        let second = document.add_object(dictionary! {
            "Names" => vec![Object::string_literal("second.pdf"), Object::Null],
        });
        let kids = document.add_object(vec![first.into(), second.into()]);
        let root = Object::Reference(document.add_object(dictionary! { "Kids" => kids }));
        let mut out = Vec::new();
        assert!(leaves(
            &document,
            &root,
            &mut out,
            0,
            &mut Default::default()
        ));
        let said: Vec<_> = (out.iter())
            .map(|(name, _)| lopdf::decode_text_string(name).unwrap())
            .collect();
        assert_eq!(said, ["first.pdf", "second.pdf"]);
    }

    /// A name pdfium read in another code page, or with a `/` turned into a
    /// `:`, is the same name.
    #[test]
    fn names_are_compared_by_their_plain_letters() {
        assert!(same_name(
            "Über/report.pdf",
            "\u{c3}\u{153}ber:report.pdf",
            false
        ));
        assert!(!same_name("report.pdf", "other.pdf", false));
        // A name read from `/UF` is Unicode, and must be the same.
        assert!(!same_name(
            "Über/report.pdf",
            "\u{c3}\u{153}ber:report.pdf",
            true
        ));
        // Two names in another alphabet have no plain letters to compare.
        assert!(!same_name("報告.pdf", "概要.pdf", false));
    }

    /// A document of one page, saved with an old-style cross-reference
    /// table or, with `modern`, with object streams and a cross-reference
    /// stream.
    fn one_page(modern: bool) -> Vec<u8> {
        let mut document = Document::with_version("1.7");
        let tree = document.new_object_id();
        let content = document.add_object(Stream::new(dictionary! {}, b"0 0 m".to_vec()));
        let page = document.add_object(dictionary! {
            "Type" => "Page", "Parent" => tree, "Contents" => content,
            "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
        });
        let pages = dictionary! { "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1 };
        document.objects.insert(tree, Object::Dictionary(pages));
        let catalog = document.add_object(dictionary! { "Type" => "Catalog", "Pages" => tree });
        document.trailer.set("Root", catalog);
        let mut bytes = Vec::new();
        if modern {
            document.save_modern(&mut bytes).unwrap();
        } else {
            document.reference_table.cross_reference_type =
                lopdf::xref::XrefType::CrossReferenceTable;
            document.save_to(&mut bytes).unwrap();
        }
        bytes
    }

    #[test]
    fn a_result_that_lost_an_object_or_a_page_does_not_hold() {
        let document = Document::load_mem(&one_page(false)).unwrap();
        let was = Shape::of(&document);
        assert!(Shape::of(&document).holds(&was));
        let mut lost = document.clone();
        let page = *lost.get_pages().get(&1).unwrap();
        let content = lost.get_page_contents(page)[0];
        lost.objects.remove(&content);
        assert!(!Shape::of(&lost).holds(&was), "a page's content went");
        let mut fewer = document.clone();
        let tree = fewer
            .catalog()
            .unwrap()
            .get(b"Pages")
            .unwrap()
            .as_reference()
            .unwrap();
        let tree = fewer.get_dictionary_mut(tree).unwrap();
        tree.set("Kids", Vec::<Object>::new());
        tree.set("Count", 0);
        assert!(!Shape::of(&fewer).holds(&was), "a page went");
    }

    #[test]
    fn numbers_written_with_fewer_digits_are_the_same() {
        assert!(same(&Object::Real(1.234_567_9), &Object::Real(1.23457)));
        assert!(same(&Object::Real(612.000_01), &Object::Integer(612)));
        assert!(!same(&Object::Real(1.2345), &Object::Real(1.2346)));
    }

    #[test]
    fn a_pdf_a_file_is_compacted_as_pdf_a_allows() {
        let mut document = Document::with_version("1.4");
        let tree = document.new_object_id();
        let content = b"0 0 m ".repeat(1000);
        let content = document.add_object(Stream::new(dictionary! {}, content));
        let xmp = b"<x:xmpmeta pdfaid:part='1'/> ".repeat(100);
        let xmp = Stream::new(
            dictionary! { "Type" => "Metadata", "Subtype" => "XML" },
            xmp,
        );
        let xmp = document.add_object(xmp);
        let page = document.add_object(dictionary! {
            "Type" => "Page", "Parent" => tree, "Contents" => content,
            "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
        });
        let pages = dictionary! { "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1 };
        document.objects.insert(tree, Object::Dictionary(pages));
        let catalog = dictionary! { "Type" => "Catalog", "Pages" => tree, "Metadata" => xmp };
        let catalog = document.add_object(catalog);
        document.trailer.set("Root", catalog);
        document.reference_table.cross_reference_type = lopdf::xref::XrefType::CrossReferenceTable;
        let mut bytes = Vec::new();
        document.save_to(&mut bytes).unwrap();

        let compacted = compact(bytes.clone());
        assert!(compacted.len() < bytes.len(), "the content is compressed");
        let read = Document::load_mem(&compacted).unwrap();
        let xmp = read.catalog().unwrap().get(b"Metadata").unwrap();
        let xmp = read.dereference(xmp).unwrap().1.as_stream().unwrap();
        assert!(!xmp.dict.has(b"Filter"), "the metadata is not");
        let streams = compacted.windows(7).filter(|w| w == b"/ObjStm").count();
        assert_eq!(streams, 0, "and no object streams in PDF 1.4");
    }

    /// `bytes` with a title put into the page and the content compressed,
    /// which is what pdfium does to every stream it saves.
    fn changed(bytes: &[u8]) -> Vec<u8> {
        let mut document = Document::load_mem(bytes).unwrap();
        let page = *document.get_pages().get(&1).unwrap();
        let dictionary = document.get_dictionary_mut(page).unwrap();
        dictionary.set("UserUnit", 2);
        document.compress();
        let mut bytes = Vec::new();
        document.save_to(&mut bytes).unwrap();
        bytes
    }

    #[test]
    fn an_update_keeps_the_original_bytes_and_appends_only_what_changed() {
        for modern in [false, true] {
            let original = one_page(modern);
            let written = changed(&original);
            let update = incremental(&original, &written, Update::Other).expect("an update");
            assert!(update.starts_with(&original), "the original bytes stay");
            let appended = &update[original.len()..];
            let objects = appended.windows(4).filter(|w| w == b" obj").count();
            let streams = appended.windows(5).filter(|w| w == b"/XRef").count();
            assert_eq!(streams, modern as usize, "the original's kind of table");
            assert_eq!(objects - streams, 1, "only the page is appended");
            let read = Document::load_mem(&update).unwrap();
            let page = *read.get_pages().get(&1).unwrap();
            let unit = read.get_dictionary(page).unwrap().get(b"UserUnit").unwrap();
            assert_eq!(unit.as_i64().unwrap(), 2);
        }
    }

    #[test]
    fn a_compacted_document_drops_what_nothing_refers_to() {
        let mut document = Document::load_mem(&one_page(false)).unwrap();
        let orphan = document.add_object(Stream::new(dictionary! {}, vec![b'x'; 4000]));
        let mut bytes = Vec::new();
        document.save_to(&mut bytes).unwrap();
        let compacted = compact(bytes.clone());
        assert!(compacted.len() < bytes.len());
        let read = Document::load_mem(&compacted).unwrap();
        assert!(!read.objects.contains_key(&orphan));
        assert_eq!(read.get_pages().len(), 1);
        // What cannot be read is handed back as it was.
        assert_eq!(compact(b"not a pdf".to_vec()), b"not a pdf");
    }

    #[test]
    fn an_object_is_the_same_however_it_is_spelled() {
        assert!(same(&Object::Real(400.0), &Object::Integer(400)));
        assert!(!same(&Object::Real(400.5), &Object::Integer(400)));
        let literal = Object::String(b"a".to_vec(), lopdf::StringFormat::Literal);
        let hex = Object::String(b"a".to_vec(), lopdf::StringFormat::Hexadecimal);
        assert!(same(
            &Object::Array(vec![literal]),
            &Object::Array(vec![hex])
        ));
        let roomy = Stream::new(dictionary! {}, vec![b'0'; 200]);
        let mut squeezed = roomy.clone();
        squeezed.compress().unwrap();
        assert!(squeezed.dict.has(b"Filter"));
        assert!(same(&Object::Stream(roomy), &Object::Stream(squeezed)));
        let other = Stream::new(dictionary! {}, vec![b'1'; 200]);
        let zeros = Stream::new(dictionary! {}, vec![b'0'; 200]);
        assert!(!same(&Object::Stream(zeros), &Object::Stream(other)));
    }

    #[test]
    fn only_a_signature_with_contents_is_a_signature() {
        let mut document = Document::with_version("1.7");
        let blank = dictionary! { "Type" => "Sig", "ByteRange" => vec![0.into()],
        "Contents" => Object::String(vec![0; 8], lopdf::StringFormat::Hexadecimal) };
        let id = document.add_object(blank);
        assert!(!signed(&document));
        let filled = dictionary! { "Type" => "Sig", "ByteRange" => vec![0.into()],
        "Contents" => Object::String(vec![0x30, 0x82], lopdf::StringFormat::Hexadecimal) };
        document.objects.insert(id, Object::Dictionary(filled));
        assert!(signed(&document));
    }

    #[test]
    fn an_object_keeps_its_generation_in_an_update() {
        let made = |generation: u16| {
            let mut document = Document::with_version("1.7");
            let content = (50, generation);
            let stream = Stream::new(dictionary! {}, b"0 0 m".to_vec());
            document.objects.insert(content, Object::Stream(stream));
            let page = document.add_object(dictionary! { "Contents" => content });
            document.trailer.set("Root", page);
            document
        };
        let (old, mut new) = (made(3), made(0));
        generations(&mut new, &old);
        assert!(new.objects.contains_key(&(50, 3)));
        let page = new.trailer.get(b"Root").unwrap().as_reference().unwrap();
        let contents = new.get_dictionary(page).unwrap().get(b"Contents").unwrap();
        assert_eq!(contents.as_reference().unwrap(), (50, 3));
    }

    /// Only a document refused for its size is said to be too large.
    #[test]
    fn a_refusal_says_whether_the_size_was_the_reason() {
        let large = rework(vec![0; LIMIT + 1], &Work::default()).unwrap_err();
        assert!(large.why == Why::TooLarge && large.bytes.len() == LIMIT + 1);
        let unreadable = rework(b"not a document".to_vec(), &Work::default()).unwrap_err();
        assert_eq!(unreadable.why, Why::Unreadable);
    }

    /// Labels, headings and links are all written by page position, so a
    /// document whose pages could not be put in order is handed back whole
    /// rather than worked on in the wrong order.
    #[test]
    fn an_order_that_cannot_be_applied_refuses_the_whole_work() {
        let bytes = one_page(false);
        let work = Work {
            order: vec![1, 0],
            number: Some((1, "iv".into(), None)),
            ..Work::default()
        };
        let refused = rework_here(bytes.clone(), &work, LIMIT).unwrap_err();
        assert_eq!(refused, bytes);
    }

    #[test]
    fn a_document_with_an_object_lopdf_cannot_read_is_not_rewritten() {
        let bytes = one_page(false);
        let at = bytes.windows(9).position(|w| w == b"/MediaBox").unwrap();
        let mut broken = bytes.clone();
        broken.splice(at..at, b"/Broken [[ ".iter().copied());
        assert!(Document::load_mem(&broken).is_ok(), "lopdf reads around it");
        assert!(rework_here(broken, &Work::default(), LIMIT).is_err());
    }

    #[test]
    fn a_certified_document_takes_highlights_only_if_it_allows_them_and_nothing_else() {
        let certified = |allowed: i64, update: Update| {
            let mut document = Document::with_version("1.7");
            let params = dictionary! { "Type" => "TransformParams", "P" => allowed };
            let reference =
                dictionary! { "TransformMethod" => "DocMDP", "TransformParams" => params };
            let signature = document.add_object(dictionary! {
                "Type" => "Sig", "Reference" => vec![reference.into()],
            });
            let catalog = document.add_object(dictionary! {
                "Type" => "Catalog", "Perms" => dictionary! { "DocMDP" => signature },
            });
            document.trailer.set("Root", catalog);
            certification_allows(&document, update)
        };
        let marks = Update::Annotations;
        assert!(!certified(1, marks) && !certified(2, marks) && certified(3, marks));
        assert!(!certified(3, Update::Other), "page labels or details");
        let plain = Document::load_mem(&one_page(false)).unwrap();
        assert!(certification_allows(&plain, Update::Other));
        // A certification lopdf cannot find allows nothing.
        let mut lost = Document::with_version("1.7");
        let missing = lost.new_object_id();
        let catalog = lost.add_object(dictionary! {
            "Type" => "Catalog", "Perms" => dictionary! { "DocMDP" => missing },
        });
        lost.trailer.set("Root", catalog);
        assert!(!certification_allows(&lost, Update::Annotations));
    }

    #[cfg(unix)]
    /// A script at `path` that runs `body`, written by another process. On
    /// Linux a program cannot be started while any process holds it open for
    /// writing, and a test thread that starts a process while this one writes
    /// the file would hold it.
    fn write_script(path: &std::path::Path, body: &str) {
        use std::io::Write;
        let mut sh = std::process::Command::new("sh")
            .arg("-c")
            .arg("cat > \"$1\" && chmod 755 \"$1\"")
            .arg("sh")
            .arg(path)
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        sh.stdin.take().unwrap().write_all(body.as_bytes()).unwrap();
        assert!(sh.wait().unwrap().success());
    }

    /// A helper that answers nonsense is ended rather than waited on. This
    /// one sends back what it is sent, so it is still writing the document
    /// into a full pipe when its answer fails to read.
    #[cfg(unix)]
    #[test]
    fn a_helper_that_answers_nonsense_is_ended() {
        let helper = std::env::temp_dir().join(format!("moonowl-echo-{}", std::process::id()));
        write_script(&helper, "#!/bin/sh\nexec cat\n");
        let document = vec![0; 4 * 1024 * 1024];
        let answer = apart_with(
            &helper,
            &Ask::Incremental(Update::Other),
            &[&document, &document],
            PATIENCE,
            false,
        );
        assert!(matches!(answer, Some(None)));
        let _ = std::fs::remove_file(helper);
    }

    /// A helper that claims an answer longer than memory can hold is not
    /// believed, since allocating that much would end the app.
    #[cfg(unix)]
    #[test]
    fn a_helper_that_claims_a_huge_answer_is_not_believed() {
        let helper = std::env::temp_dir().join(format!("moonowl-huge-{}", std::process::id()));
        let script =
            "#!/bin/sh\ncat > /dev/null\nprintf '\\377\\377\\377\\377\\377\\377\\377\\177'\n";
        write_script(&helper, script);
        let answer = apart_with(
            &helper,
            &Ask::Incremental(Update::Other),
            &[b"%PDF-"],
            PATIENCE,
            false,
        );
        assert!(matches!(answer, Some(None)));
        let _ = std::fs::remove_file(helper);
    }

    /// A helper that answers well but claims a document far longer than
    /// the one it was sent is not believed either.
    #[cfg(unix)]
    #[test]
    fn a_helper_that_claims_a_huge_document_is_not_believed() {
        let helper = std::env::temp_dir().join(format!("moonowl-long-{}", std::process::id()));
        let answering = |length: &str| {
            let script = format!(
                "#!/bin/sh\ncat > /dev/null\n\
                 printf '\\011\\000\\000\\000\\000\\000\\000\\000\"Updated\"'\n\
                 printf '{length}%%PDF-'\n"
            );
            write_script(&helper, &script);
            let asked = Ask::Incremental(Update::Other);
            apart_with(&helper, &asked, &[b"%PDF-"], PATIENCE, false)
        };
        // Five bytes, as long as what was sent, are believed.
        let five = answering("\\005\\000\\000\\000\\000\\000\\000\\000");
        assert!(matches!(five, Some(Some((Answer::Updated, ref bytes))) if bytes == b"%PDF-"));
        // A terabyte is not.
        let huge = answering("\\000\\000\\000\\000\\000\\001\\000\\000");
        assert!(matches!(huge, Some(None)));
        let _ = std::fs::remove_file(helper);
    }

    /// A helper that never answers is ended once its time is up.
    #[cfg(unix)]
    #[test]
    fn a_helper_that_takes_too_long_is_ended() {
        let helper = std::env::temp_dir().join(format!("moonowl-slow-{}", std::process::id()));
        write_script(&helper, "#!/bin/sh\nexec sleep 60\n");
        let started = std::time::Instant::now();
        let patience = std::time::Duration::from_millis(200);
        let answer = apart_with(
            &helper,
            &Ask::Incremental(Update::Other),
            &[b"%PDF-"],
            patience,
            false,
        );
        assert!(matches!(answer, Some(None)));
        assert!(
            started.elapsed() < std::time::Duration::from_secs(10),
            "it was not waited on"
        );
        let _ = std::fs::remove_file(helper);
    }
}
