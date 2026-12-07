//! The document in other forms: a page or one of its pictures as a PNG,
//! the text of every page, a copy with its annotations drawn into the
//! pages, and the copies Export writes whole: unlocked, smaller, with a
//! password, and without the reader's marks.

use crate::layout::{Crop, View};
use crate::render::PageSource;
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};

/// Raised when the app ends. A picture or a text being made is then given
/// up between one strip or page and the next, and nothing is written, so
/// that quitting does not wait for a whole book to be read.
pub static GIVE_UP: AtomicBool = AtomicBool::new(false);

/// Said when a file was given up because the app was ending.
pub(crate) const GIVEN_UP: &str = "The app was ending, so the file was not made.";

/// The resolution of a page saved as a picture, which is enough to print it.
pub const PICTURE_DPI: f64 = 300.0;

/// The most pixels a page saved as a picture has. A page larger than A0 is
/// drawn at a lower resolution, since a poster or a plan at 300 dpi can be
/// billions of pixels.
pub const PICTURE_PIXELS: f64 = 100_000_000.0;

/// The most pixels a picture saved from a page has. Unlike a page, it is
/// held whole while it is converted, in up to five copies of four bytes a
/// pixel, so this cap keeps it near 500MB at worst. That is why the picture
/// is saved by the other process where there is one. A larger picture is
/// refused.
pub const FIGURE_PIXELS: f64 = 25_000_000.0;

/// The most bytes of pixels drawn at a time. A whole A4 page at 300 dpi is
/// 35MB, and macOS keeps a freed block that large for the life of the
/// process, so the page is drawn in strips of rows, and each strip is
/// written to the file before the next one is drawn. pdfium goes through
/// the whole page's content for every strip, so a smaller strip is a
/// slower picture: an A4 page is about nine strips at this size.
const STRIP_BYTES: usize = 4 << 20;

/// Page `index` written to `to` as a PNG at [`PICTURE_DPI`], or at most
/// [`PICTURE_PIXELS`], as printed: in the file's own colours, not the
/// theme's. With `new`, never over a file already there.
pub fn save_picture(
    document: &dyn PageSource,
    index: usize,
    to: &str,
    new: bool,
) -> Result<(), String> {
    let size = document.size_of(index);
    let scale = (PICTURE_DPI / 72.0).min((PICTURE_PIXELS / (size.width * size.height)).sqrt());
    let pixels = |points: f64| (points * scale).round().max(1.0) as u32;
    let (width, height) = (pixels(size.width), pixels(size.height));
    let strip = (STRIP_BYTES / (width as usize * 4)).clamp(1, height as usize) as u32;
    let mut rgb = Vec::with_capacity(width as usize * strip as usize * 3);
    let failed = |e: png::EncodingError| {
        std::io::Error::other(format!("The picture could not be made: {e}"))
    };
    crate::config::atomic_write_with(std::path::Path::new(to), new, &mut |file| {
        let mut encoder = png::Encoder::new(file, width, height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(failed)?;
        let mut stream = writer.stream_writer().map_err(failed)?;
        for top in (0..height).step_by(strip as usize) {
            if GIVE_UP.load(Ordering::Relaxed) {
                return Err(std::io::Error::other(GIVEN_UP));
            }
            let rows = strip.min(height - top);
            let view = View {
                rotation: 0,
                crop: Some(Crop {
                    x: 0.0,
                    y: f64::from(top) / f64::from(height),
                    width: 1.0,
                    height: f64::from(rows) / f64::from(height),
                }),
            };
            // Drawn into a strip of its own, which goes before the next is
            // drawn, and only while no page for the window is waiting.
            let drawn =
                (document.render_aside(index, width, rows, view)).map_err(std::io::Error::other)?;
            rgb.clear();
            for [blue, green, red, _] in drawn.bgra.as_chunks::<4>().0 {
                rgb.extend([*red, *green, *blue]);
            }
            drop(drawn);
            stream.write_all(&rgb)?;
        }
        stream.finish().map_err(failed)?;
        writer.finish().map_err(failed)
    })
}

/// The resolution of a page, or part of one, copied as a picture: sharp
/// on a slide, and a ninth of the pixels of one saved at 300 dpi.
pub const COPY_DPI: f64 = 200.0;

/// Page `index`, or the part of it `view.crop` keeps, drawn as `view`
/// turns it, as RGBA rows for the clipboard, with their width and height.
/// At [`COPY_DPI`], or at most [`FIGURE_PIXELS`], in the file's own colours
/// as a saved page is.
pub fn copied(
    document: &dyn PageSource,
    index: usize,
    view: View,
) -> Result<(crate::render::Pixels, u32, u32), String> {
    let size = document.size_of(index);
    let (mut across, mut down) = (size.width, size.height);
    if !view.rotation.is_multiple_of(180) {
        (across, down) = (down, across);
    }
    if let Some(crop) = view.crop {
        (across, down) = (across * crop.width, down * crop.height);
    }
    let scale = (COPY_DPI / 72.0).min((FIGURE_PIXELS / (across * down)).sqrt());
    let pixels = |points: f64| (points * scale).round().max(1.0) as u32;
    let drawn = document.render_aside(index, pixels(across), pixels(down), view)?;
    let mut rgba = drawn.bgra;
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Ok((rgba, drawn.width, drawn.height))
}

/// Said when the document on disk is no longer the one a copy was asked of.
pub const COPY_CHANGED: &str =
    "The document changed on disk while the copy was being made, so it was not saved.";

/// Said when the document changed before its picture was saved, since a
/// picture is known by its place among the page's pictures.
pub const FIGURE_CHANGED: &str =
    "The document changed while the picture's name was chosen, so it was not saved.";

/// Picture `at` on page `index`, as [`PageSource::pictures_of`] lists
/// them, written to `to` as a PNG at its own resolution. It is made in the
/// other process where there is one (see [`crate::objects::figure`]).
pub fn save_figure(
    document: &dyn PageSource,
    index: usize,
    at: usize,
    to: &str,
) -> Result<(), String> {
    crate::objects::figure(document, index, at, to)
        .unwrap_or_else(|| save_figure_here(document, index, at, to))
}

/// [`save_figure`], made in this process.
pub(crate) fn save_figure_here(
    document: &dyn PageSource,
    index: usize,
    at: usize,
    to: &str,
) -> Result<(), String> {
    let (rgba, width, height) = document.picture_aside(index, at)?;
    let failed = |e: png::EncodingError| {
        std::io::Error::other(format!("The picture could not be made: {e}"))
    };
    crate::config::atomic_write_with(std::path::Path::new(to), false, &mut |file| {
        let mut encoder = png::Encoder::new(file, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(failed)?;
        writer.write_image_data(&rgba).map_err(failed)?;
        writer.finish().map_err(failed)
    })
}

/// Said when the document was closed or written while its text was being
/// read.
pub const CLOSED_WHILE_READ: &str =
    "The document was closed while its text was being read. Try again.";

/// The text of every page, with a blank line between one page and the
/// next. A page with no text adds nothing, so a scan gives an empty string.
/// A document released while it is read is refused, even if it is taken up
/// again before the end, since the file would be cut short where it was
/// put down.
pub fn text(document: &dyn PageSource) -> Result<String, String> {
    let mut out = String::new();
    for index in 0..document.pages() {
        if GIVE_UP.load(Ordering::Relaxed) {
            return Err(GIVEN_UP.to_string());
        }
        let Some(text) = document.text_aside(index) else {
            return Err(CLOSED_WHILE_READ.to_string());
        };
        let page = crate::select::quote(&text, 0, text.chars.len());
        let page = page.trim();
        if page.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(page);
    }
    if !out.is_empty() {
        out.push('\n');
    }
    Ok(out)
}

/// Said when a smaller copy of an encrypted document is asked for.
pub const ENCRYPTED_SMALLER: &str =
    "This document is encrypted, so a smaller copy of it cannot be made.";

/// Said instead of making a flattened copy of an encrypted document, which
/// pdfium cannot write again with its password.
pub const ENCRYPTED_FLAT: &str =
    "This document is encrypted, so a flattened copy of it cannot be made.";

/// A copy of the document with its highlights, signatures, notes and form
/// fields drawn into the pages, so that no program can move or remove them.
/// Every annotation the reader can see is drawn in, whether or not it is
/// marked for printing, since many programs' highlights are not.
///
/// The copy is read from the file, not from the open document. The copy
/// keeps its links, its headings and its page labels. Its form is taken
/// out, since its fields are now drawn into the pages. The result is
/// compacted like any new file.
///
/// The copy is written to `to`. The work is done in the process that does
/// lopdf's work, which has a pdfium of its own and writes the copy itself,
/// because saving a large book takes pdfium a second, and no window could
/// draw a page for that long. Where that process cannot be started, it is
/// done here by [`flatten_at`].
pub fn flattened(document: &dyn PageSource, to: &str) -> Result<Flat, String> {
    if document.encrypted() {
        return Err(ENCRYPTED_FLAT.into());
    }
    let read = document.stamp();
    crate::objects::flatten(document.path(), to, read).unwrap_or_else(|| {
        let (bytes, flat) = flatten_at(document.path(), read, |bytes, work| {
            crate::objects::rework(bytes, work).map_err(|refused| refused.bytes)
        })?;
        crate::atomic_write(std::path::Path::new(to), &bytes).map(|()| flat)
    })
}

/// A copy of an encrypted document with no password and none of its
/// restrictions, written to `to`. pdfium saves it with
/// `FPDF_REMOVE_SECURITY`, which writes the streams and strings decrypted
/// and leaves out the encryption dictionary. The copy is read from the
/// file, with the password the document was opened with. See
/// [`write_copy`] for where it is made.
pub fn unlocked(document: &dyn PageSource, to: &str) -> Result<(), String> {
    keeps_no_signature(document, "an unlocked copy")?;
    let copy = Copy::Unlocked(document.password().map(str::to_string));
    write_copy(document.path(), to, &copy, false, document.stamp()).map(drop)
}

/// The bytes of `name` with Adobe's usage rights taken out. The copy is
/// written whole, so the rights no longer hold in it, and Adobe Reader
/// would say it was changed. If lopdf cannot read the copy, they stay in,
/// as they do when a highlight is written. A copy too large for lopdf to
/// read in this process is refused, as a smaller copy is.
pub(crate) fn without_rights(bytes: Vec<u8>, limit: usize, name: &str) -> Result<Vec<u8>, String> {
    if !crate::markup::usage_rights(&bytes) {
        return Ok(bytes);
    }
    let work = crate::objects::Work {
        unrights: true,
        ..Default::default()
    };
    match crate::objects::rework_within(bytes, &work, limit) {
        Ok((written, _)) => Ok(written),
        Err(refused) if refused.why == crate::objects::Why::TooLarge => {
            Err(format!("{name} is too large to be unlocked here."))
        }
        Err(refused) => Ok(refused.bytes),
    }
}

/// A copy written whole from a file. See [`write_copy`].
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub enum Copy {
    /// [`unlocked`], opened with this password.
    Unlocked(Option<String>),
    /// [`protected`]: unlocked first if `encrypted`, opened with `opened`,
    /// given `password`, and checked to have `pages` pages.
    Protected {
        encrypted: bool,
        opened: Option<String>,
        password: String,
        pages: usize,
    },
    /// [`smaller`], for a document whose longest page is this many points.
    Smaller(f64),
    /// [`crate::markup::copy_without`].
    Clean(crate::markup::Leaving),
}

/// A copy's passwords are never printed, so a failed test or a log does
/// not show them. See [`crate::emit::Password`].
impl std::fmt::Debug for Copy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Copy::Unlocked(_) => f.write_str("Unlocked(..)"),
            Copy::Protected {
                encrypted, pages, ..
            } => (f.debug_struct("Protected"))
                .field("encrypted", encrypted)
                .field("pages", pages)
                .finish_non_exhaustive(),
            Copy::Smaller(longest) => f.debug_tuple("Smaller").field(longest).finish(),
            Copy::Clean(leaving) => f.debug_tuple("Clean").field(leaving).finish(),
        }
    }
}

/// What [`write_copy`] wrote: the sizes of the document and of the copy, in
/// bytes, and how many annotations a clean copy left out.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Copied {
    pub was: u64,
    pub now: u64,
    pub left_out: usize,
}

/// `copy` of the document at `from`, written to `to`, and with `new` never
/// over a file already there. `None` when there was nothing to write.
///
/// **The other process makes it**, reading the document from the disk and
/// writing the copy itself, as it makes a flattened copy: the app then holds
/// neither file, and pdfium's lock is not held while a whole book loads and
/// saves. Where there is no other process, the copy is made here.
///
/// With `read`, the copy is made only of that draft of the document: what
/// was checked of the document, such as that it is not signed, was checked
/// of that draft.
pub fn write_copy(
    from: &str,
    to: &str,
    copy: &Copy,
    new: bool,
    read: Option<crate::render::Stamp>,
) -> Result<Option<Copied>, String> {
    crate::objects::copy(from, to, copy, new, read)
        .unwrap_or_else(|| copy_here(from, to, copy, new, read, crate::objects::LIMIT))
}

/// [`write_copy`], made in this process, with lopdf's part on at most
/// `limit` bytes (see [`crate::objects::rework_within`]).
pub(crate) fn copy_here(
    from: &str,
    to: &str,
    copy: &Copy,
    new: bool,
    read: Option<crate::render::Stamp>,
    limit: usize,
) -> Result<Option<Copied>, String> {
    // The draft that was opened is read even where it does not look whole,
    // and the stamp is compared after the read, so that a draft that
    // replaced it meanwhile is not copied.
    let copied = crate::markup::into_draft(read, || copy_bytes(from, copy, limit));
    if read.is_some() && crate::render::stamp_of(from) != read {
        return Err(COPY_CHANGED.into());
    }
    let Some((bytes, left_out)) = copied? else {
        return Ok(None);
    };
    let to = std::path::Path::new(to);
    match new {
        true => crate::config::atomic_write_new(to, &bytes)?,
        false => crate::atomic_write(to, &bytes)?,
    }
    Ok(Some(Copied {
        was: std::fs::metadata(from).map_or(0, |file| file.len()),
        now: bytes.len() as u64,
        left_out,
    }))
}

/// The bytes of [`copy_here`]'s copy, and how many annotations it left
/// out, or `None` when there is nothing to write.
fn copy_bytes(from: &str, copy: &Copy, limit: usize) -> Result<Option<(Vec<u8>, usize)>, String> {
    let name = crate::store::file_name(from);
    let read = || crate::markup::whole_document(from);
    match copy {
        Copy::Unlocked(opened) => {
            let (saved, pages) = unlocked_bytes(from, opened.as_deref())?;
            let made = without_rights(saved, limit, &name)?;
            // Opened with no password before it is written, to make sure
            // it can be.
            match opens(&made, None, pages)? {
                true => Ok(Some((made, 0))),
                false => Err(UNLOCKED_NOT_MADE.into()),
            }
        }
        Copy::Protected {
            encrypted,
            opened,
            password,
            pages,
        } => {
            // An encrypted document is unlocked first, so its copy has the
            // new password instead of the old one.
            let bytes = match encrypted {
                true => unlocked_bytes(from, opened.as_deref())?.0,
                false => read()?,
            };
            let made =
                crate::objects::encrypt_within(&bytes, password, limit).map_err(
                    |why| match why {
                        crate::objects::Why::TooLarge => {
                            format!("{name} is too large to be given a password here.")
                        }
                        _ => "The copy with a password could not be made.".to_string(),
                    },
                )?;
            drop(bytes);
            // Opened with the password before it is written, to make sure
            // it can be, and not without it, to make sure it is locked.
            match opens(&made, Some(password), *pages)? && !opens(&made, None, *pages)? {
                true => Ok(Some((made, 0))),
                false => Err("The copy with a password could not be made.".into()),
            }
        }
        Copy::Smaller(longest) => {
            let bytes = read()?;
            let was = bytes.len();
            // The copy is written whole, so Adobe's usage rights no longer
            // hold in it, and Adobe Reader would say it was changed.
            let work = crate::objects::Work {
                shrink: Some(*longest),
                unrights: true,
                ..Default::default()
            };
            match crate::objects::rework_within(bytes, &work, limit) {
                Ok((made, _)) if made.len() < was => Ok(Some((made, 0))),
                Ok(_) => Ok(None),
                Err(refused) if refused.why == crate::objects::Why::TooLarge => {
                    Err(format!("{name} is too large to be made smaller here."))
                }
                // lopdf refuses a document it cannot read and one it could
                // make no smaller in the same way, and neither can be made
                // smaller.
                Err(_) => Ok(None),
            }
        }
        Copy::Clean(leaving) => crate::markup::without_at(from, *leaving, limit),
    }
}

/// Said when the unlocked copy could not be made, or did not open.
const UNLOCKED_NOT_MADE: &str = "The unlocked copy could not be made.";

/// Whether a copy opens with `password` and has `pages` pages.
fn opens(copy: &[u8], password: Option<&str>, pages: usize) -> Result<bool, String> {
    use pdfium_render::prelude::PdfiumLibraryBindingsAccessor;
    let _library = crate::pdfium::library();
    let bindings = crate::pdfium::pdfium()?.bindings();
    let copy = unsafe { bindings.FPDF_LoadMemDocument64(copy, password) };
    Ok(!copy.is_null()
        && unsafe {
            let count = bindings.FPDF_GetPageCount(copy);
            bindings.FPDF_CloseDocument(copy);
            count as usize == pages
        })
}

/// The bytes [`unlocked`] writes, of the document at `path` opened with
/// `password`, and how many pages it has. pdfium's lock is held while it
/// loads and saves.
fn unlocked_bytes(path: &str, password: Option<&str>) -> Result<(Vec<u8>, usize), String> {
    use pdfium_render::prelude::PdfiumLibraryBindingsAccessor;
    const FPDF_REMOVE_SECURITY: u32 = 3;
    let name = crate::store::file_name(path);
    let bytes = crate::markup::whole_document(path)?;
    let saved = {
        let _library = crate::pdfium::library();
        let bindings = crate::pdfium::pdfium()?.bindings();
        let copy = unsafe { bindings.FPDF_LoadMemDocument64(&bytes, password) };
        if copy.is_null() {
            return Err(format!("{name} could not be read."));
        }
        let pages = unsafe { bindings.FPDF_GetPageCount(copy) } as usize;
        let saved = crate::arrange::save_raw(bindings, copy, FPDF_REMOVE_SECURITY);
        unsafe { bindings.FPDF_CloseDocument(copy) };
        saved.map(|saved| (saved, pages))
    };
    saved.map_err(|_| UNLOCKED_NOT_MADE.to_string())
}

/// The most bytes of a password that readers use.
pub const PASSWORD_MOST: usize = 127;

/// Said of a password longer than [`PASSWORD_MOST`].
pub const PASSWORD_TOO_LONG: &str = "The password is too long. A PDF password can be at \
     most 127 bytes, which is 127 plain letters, or fewer accented ones.";

/// Why `password` cannot be given to a copy, if it cannot.
pub fn password_refused(password: &str) -> Option<&'static str> {
    // Other readers use only the first 127 bytes of a password, so a longer
    // one would not open the copy there.
    if password.len() > PASSWORD_MOST {
        return Some(PASSWORD_TOO_LONG);
    }
    // The password is written normalised, as the specification asks, and
    // readers that do not normalise what is typed would not open the copy
    // with a password that normalising changes.
    if stringprep::saslprep(password).ok().as_deref() != Some(password) {
        return Some(PASSWORD_UNUSABLE);
    }
    None
}

/// Said of a password that normalising changes or refuses.
pub const PASSWORD_UNUSABLE: &str = "Not every PDF reader would read this password the \
     same way. Choose one without unusual characters, such as full-width letters.";

/// Refused, saying so, when `document` is signed or certified: a `copy`
/// such as "a smaller copy" is written whole, and the signature would not
/// hold in it.
pub fn keeps_no_signature(document: &dyn PageSource, copy: &str) -> Result<(), String> {
    match document.sealed() || document.certified().is_some() {
        true => Err(format!(
            "This document is signed, and the signature would not hold in {copy}."
        )),
        false => Ok(()),
    }
}

/// A copy of the document that opens only with `password`, written to
/// `to`. An encrypted document is unlocked first, so its copy has the new
/// password instead of the old one. The copy is opened with the password
/// before it is written, to make sure it can be. See [`write_copy`] for
/// where it is made.
pub fn protected(document: &dyn PageSource, password: &str, to: &str) -> Result<(), String> {
    keeps_no_signature(document, "a copy with a password")?;
    if let Some(refused) = password_refused(password) {
        return Err(refused.into());
    }
    let copy = Copy::Protected {
        encrypted: document.encrypted(),
        opened: document.password().map(str::to_string),
        password: password.into(),
        pages: document.pages(),
    };
    write_copy(document.path(), to, &copy, false, document.stamp()).map(drop)
}

/// A copy of the document with its large pictures scaled down to
/// [`crate::objects::SMALLER_DPI`] and written as JPEG, and everything
/// else compacted, written to `to`. Answers the sizes of the document and
/// of the copy, in bytes, or `None` when the copy would be no smaller, and
/// then nothing is written. See [`write_copy`] for where it is made.
pub fn smaller(document: &dyn PageSource, to: &str) -> Result<Option<(u64, u64)>, String> {
    if document.encrypted() {
        return Err(ENCRYPTED_SMALLER.into());
    }
    keeps_no_signature(document, "a smaller copy")?;
    let longest = (0..document.pages())
        .map(|index| {
            let size = document.size_of(index);
            size.width.max(size.height)
        })
        .fold(0.0, f64::max);
    let copied = write_copy(
        document.path(),
        to,
        &Copy::Smaller(longest),
        false,
        document.stamp(),
    )?;
    Ok(copied.map(|copied| (copied.was, copied.now)))
}

/// The bytes of [`flattened`]'s copy of the document at `path`, made in
/// this process with `rework` for lopdf's part. pdfium's lock is taken for one page at a
/// time, so the pages being drawn for the window go between them. Loading
/// the copy and saving it hold the lock throughout. Only the draft that
/// was opened, `read`, is flattened, as for [`write_copy`].
pub(crate) fn flatten_at(
    path: &str,
    read: Option<crate::render::Stamp>,
    rework: impl FnOnce(
        Vec<u8>,
        &crate::objects::Work,
    ) -> Result<(Vec<u8>, crate::objects::Done), Vec<u8>>,
) -> Result<(Vec<u8>, Flat), String> {
    let name = crate::store::file_name(path);
    // A file that is gone is said to be gone, and one replaced since it was
    // opened is not flattened.
    let bytes = crate::markup::into_draft(read, || crate::markup::whole_document(path))?;
    if read.is_some() && crate::render::stamp_of(path) != read {
        return Err(COPY_CHANGED.into());
    }
    let pdfium = crate::pdfium::pdfium()?;
    let held = crate::pdfium::library();
    let copy = pdfium
        .load_pdf_from_byte_vec(bytes, None)
        .map_err(|e| format!("{name} could not be read: {e}"))?;
    let pages = copy.pages().len();
    let has_form = copy.form().is_some();
    drop(held);
    let mut relink = Vec::new();
    let mut left_out = 0;
    let mut flatten = || -> Result<Vec<u8>, String> {
        for index in 0..pages as usize {
            if GIVE_UP.load(Ordering::Relaxed) {
                return Err(GIVEN_UP.to_string());
            }
            let _held = crate::pdfium::library_when_free();
            let (links, others) = links_on(&copy, index);
            left_out += others;
            flatten(&copy, index)?;
            relink.extend(put_back(&copy, index, links));
        }
        let _held = crate::pdfium::library();
        copy.save_to_bytes()
            .map_err(|e| format!("The flattened copy could not be made: {e}"))
    };
    let made = flatten();
    // Closing the document is a call into pdfium too.
    let held = crate::pdfium::library();
    drop(copy);
    drop(held);
    let work = crate::objects::Work {
        relink,
        unform: true,
        ..Default::default()
    };
    made.map(|bytes| match rework(bytes, &work) {
        Ok((bytes, done)) => (
            bytes,
            Flat {
                form_kept: false,
                links_lost: done.links_lost,
                left_out,
            },
        ),
        // Links to pages are pointed at their pages by lopdf, so without it
        // they lead nowhere.
        Err(bytes) => (
            bytes,
            Flat {
                form_kept: has_form,
                links_lost: !work.relink.is_empty(),
                left_out,
            },
        ),
    })
}

/// What [`flattened`] says of the copy it wrote.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Flat {
    /// Whether the copy still has its form, which happens when lopdf
    /// cannot read it.
    pub form_kept: bool,
    /// Whether some links to pages in the copy lead nowhere, which happens
    /// for the same reason.
    pub links_lost: bool,
    /// How many links were left out because they lead neither to an
    /// address nor to a page of the document: to another file, to a
    /// program, or to the next page by name, as a slide's buttons do.
    pub left_out: usize,
}

/// Where a link leads: to an address, or to a page (zero-based) and a spot
/// on it.
enum Leads {
    Away(String),
    To(usize, Option<crate::render::Pin>),
}

/// The links on page `index` of `document`, with their rectangles in the
/// page's own space, and how many other links it has, which lead neither
/// to an address nor to a page. The caller holds pdfium's lock.
// ponytail: those others are counted, not kept. Copying their actions
// through lopdf would keep them.
fn links_on(
    document: &pdfium_render::prelude::PdfDocument,
    index: usize,
) -> (Vec<(pdfium_render::prelude::PdfRect, Leads)>, usize) {
    let Ok(page) = document.pages().get(index as i32) else {
        return (Vec::new(), 0);
    };
    let (mut links, mut others) = (Vec::new(), 0);
    for link in page.links().iter() {
        let Ok(rect) = link.rect() else { continue };
        let action = link.action();
        let away = (action.as_ref())
            .and_then(|action| action.as_uri_action())
            .and_then(|uri| uri.uri().ok())
            .filter(|uri| !uri.is_empty());
        let leads = match away {
            Some(uri) => Leads::Away(uri),
            None => {
                let place = link.destination().or_else(|| {
                    action
                        .as_ref()?
                        .as_local_destination_action()?
                        .destination()
                        .ok()
                });
                // A link with no action at all leads nowhere, and is not
                // missed.
                let Some(place) = place else {
                    others += usize::from(action.is_some());
                    continue;
                };
                let Ok(to) = place.page_index() else {
                    others += 1;
                    continue;
                };
                Leads::To(to as usize, crate::pdfium::spot_of(&place))
            }
        };
        links.push((rect, leads));
    }
    (links, others)
}

/// Put `links` on page `index` again, after flattening took every
/// annotation off it. An address is written here. A link to a page is
/// answered instead, to be pointed at its page by lopdf, since pdfium has no
/// call that writes a destination. The caller holds pdfium's lock.
fn put_back(
    document: &pdfium_render::prelude::PdfDocument,
    index: usize,
    links: Vec<(pdfium_render::prelude::PdfRect, Leads)>,
) -> Vec<crate::outline::Relink> {
    use pdfium_render::prelude::{PdfiumLibraryBindingsAccessor, FS_RECTF};
    // FPDF_ANNOT_LINK.
    const LINK: i32 = 2;
    let Ok(page) = document.pages().get(index as i32) else {
        return Vec::new();
    };
    let bindings = page.bindings();
    let handle = bindings.get_handle_from_page(&page);
    let mut relink = Vec::new();
    for (rect, leads) in links {
        unsafe {
            let annotation = bindings.FPDFPage_CreateAnnot(handle, LINK);
            if annotation.is_null() {
                continue;
            }
            let rect = FS_RECTF {
                left: rect.left().value,
                top: rect.top().value,
                right: rect.right().value,
                bottom: rect.bottom().value,
            };
            bindings.FPDFAnnot_SetRect(annotation, &rect);
            // With no border written, other programs draw a box around it.
            bindings.FPDFAnnot_SetBorder(annotation, 0.0, 0.0, 0.0);
            match leads {
                Leads::Away(uri) => {
                    bindings.FPDFAnnot_SetURI(annotation, &uri);
                }
                Leads::To(to, spot) => relink.push(crate::outline::Relink {
                    page: index,
                    annotation: (bindings.FPDFPage_GetAnnotCount(handle) - 1) as usize,
                    to,
                    spot,
                }),
            }
            bindings.FPDFPage_CloseAnnot(annotation);
        }
    }
    relink
}

/// Page `index` (zero-based) of `document` with its annotations drawn into
/// its content, as it is shown. The caller holds pdfium's lock.
pub(crate) fn flatten(
    document: &pdfium_render::prelude::PdfDocument,
    index: usize,
) -> Result<(), String> {
    let page = (document.pages().get(index as i32))
        .map_err(|e| format!("Page {} could not be read: {e}", index + 1))?;
    // Some annotations have no appearance stream of their own, such as
    // highlights made by other programs, or by this one before it wrote
    // them. pdfium makes one when it draws the page, and flattening draws in
    // only the appearance that is in the file, so the page is drawn at one
    // pixel first.
    page.render(1, 1, None)
        .map_err(|e| format!("Page {} could not be drawn: {e}", index + 1))?;
    // pdfium's own call, as the page is shown rather than as it is printed.
    // pdfium-render's `flatten` asks for what is printed, and then writes the
    // page's content again from what it read before the flattening, which
    // takes the flattened marks out.
    use pdfium_render::prelude::PdfiumLibraryBindingsAccessor;
    let bindings = page.bindings();
    let handle = bindings.get_handle_from_page(&page);
    // The flag 0 is FLAT_NORMALDISPLAY, and pdfium answers 0
    // (FLATTEN_FAIL) when the page could not be flattened.
    if unsafe { bindings.FPDFPage_Flatten(handle, 0) } == 0 {
        return Err(format!("Page {} could not be flattened.", index + 1));
    }
    Ok(())
}
