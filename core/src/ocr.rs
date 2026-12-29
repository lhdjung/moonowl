//! Text recognised on scanned pages, and written into each page as text that
//! is not drawn, over the picture, as ocrmypdf does. The page then looks as
//! it did, and its words can be searched, selected, highlighted and copied
//! like any other page's.
//!
//! The words are recognised by the engine the system already has: Vision on
//! macOS, Windows' own text recognition (`Windows.Media.Ocr`) on Windows,
//! and Tesseract elsewhere, or on a Windows without that, when it is
//! installed. Only the words where
//! a page has no text of its own are kept, so a page is never given a second
//! copy of its text.

use crate::export::GIVE_UP;
use crate::layout::Crop;
use crate::render::PageSource;
use crate::render::Rect;
use pdfium_render::prelude::{
    PdfPageContentRegenerationStrategy, PdfPageObjectCommon, PdfPageObjectsCommon,
    PdfPageTextRenderMode, PdfPoints,
};
use std::sync::atomic::{AtomicBool, Ordering};

/// What recognising answers when the app is ending.
const GIVEN_UP: &str = "The app was ending, so no text was recognised.";

/// One word found on a page. Its box is in fractions of the page as it is
/// drawn, from the top left. It runs across the word, and down from the
/// top of the line's capitals to the foot of its descenders, as Vision
/// gives it, so that a short word is set at the size of its line.
#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub text: String,
    pub at: Rect,
}

/// The resolution a page is recognised at. Both engines read type well at
/// 300 dpi.
const DPI: f64 = 300.0;

/// The most pixels a page is recognised at, so that a poster is not
/// billions of them.
const MOST_PIXELS: f64 = 12_000_000.0;

/// Said where no engine can be used.
#[cfg(not(windows))]
pub const NO_ENGINE: &str =
    "Recognising text needs Tesseract, which is not installed on this computer.";
#[cfg(windows)]
pub const NO_ENGINE: &str = "Recognising text needs Windows' text recognition for one of your languages, or Tesseract, and this computer has neither.";

/// Said by [`windows_ocr`] where Windows cannot recognise text, either at
/// all or in any of the reader's languages, and Tesseract is tried instead.
#[cfg(windows)]
const NO_WINDOWS_OCR: &str = "Windows cannot recognise text in your languages.";

/// Said on a Mac whose system has no Vision to recognise text with.
#[cfg(target_os = "macos")]
const NO_VISION: &str = "This version of macOS cannot recognise text.";

/// How much of a page its pictures must cover for it to be recognised, if
/// it has text of its own. A logo or an icon is less.
const PICTURED: f64 = 0.1;

/// What [`recognise`] found: the words on each page it read, by page index
/// (zero-based), and how many pages the engine failed on, which are left
/// out.
#[derive(Debug, Default)]
pub struct Found {
    pub pages: Vec<(usize, Vec<Word>)>,
    pub failed: usize,
}

/// Why `found` holds no words, where it holds none: the document has no
/// scanned pages, so its text is all there already, or the scanned pages it
/// has gave no words.
pub fn nothing_found(found: &Found) -> &'static str {
    match found.pages.is_empty() {
        true => NO_SCANS,
        false => "No text was found on this document's scanned pages.",
    }
}

/// Said of a document with no page to recognise. See [`has_scans`].
pub const NO_SCANS: &str =
    "This document has no scanned pages, so its text can already be searched.";

/// Whether `document` has a page that [`recognise`] would read, for asking
/// before the reader is asked where to save the copy. It looks no further
/// than the first one.
pub fn has_scans(document: &dyn PageSource) -> Result<bool, String> {
    not_too_large(document)?;
    for index in 0..document.pages() {
        if GIVE_UP.load(Ordering::Relaxed) {
            return Err(GIVEN_UP.into());
        }
        if !parts_to_read(document, index)?.1.is_empty() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The copy is written as a mark is, with the whole file in memory several
/// times over, so it is held to the same limit.
fn not_too_large(document: &dyn PageSource) -> Result<(), String> {
    let size = std::fs::metadata(document.path()).map_or(0, |file| file.len());
    match size > crate::markup::IN_FILE_LIMIT {
        true => Err(
            "This document is very large, so a copy of it with recognised text cannot be made."
                .into(),
        ),
        false => Ok(()),
    }
}

/// Said when the reader stops recognising text.
pub const STOPPED: &str = "Recognising text was stopped, so no copy was saved.";

/// Why no copy of `document` with recognised text can be made, if one
/// cannot: an encrypted document, a signed one, whose signature would not
/// hold in a copy with text written into its pages, or one with a page
/// whose `/Type` is wrong, whose pages pdfium cannot write on.
pub fn refused(document: &dyn PageSource) -> Option<String> {
    if document.encrypted() {
        return Some(
            "This document is encrypted, so a copy of it with recognised text cannot be made. \
             Save an unlocked copy first, under Export in Moonowl's Document menu."
                .into(),
        );
    }
    if document.sealed() || document.certified().is_some() {
        return Some(
            "This document is signed, and the signature would not hold in a copy \
             with text written into its pages."
                .into(),
        );
    }
    document.mistyped().map(crate::pdfium::mistyped_refusal)
}

/// The text page `index` of `document` has, and the parts of the page to
/// recognise: all of it if it has no text, and otherwise its pictures, if
/// they cover enough of it. A page that shows nothing has none, so that a
/// blank page in a document of text is not taken for a scan.
fn parts_to_read(
    document: &dyn PageSource,
    index: usize,
) -> Result<(crate::render::PageText, Vec<Crop>), String> {
    let text = (document.text_aside(index)).ok_or(crate::export::CLOSED_WHILE_READ.to_string())?;
    let size = document.size_of(index);
    let pictures = document.pictures_aside(index);
    let parts = if text.chars.iter().any(|c| !c.is_whitespace()) {
        let covered: f64 = pictures.iter().map(|(_, area)| area).sum();
        match covered < PICTURED * size.width * size.height {
            true => Vec::new(),
            false => parts_of(pictures.into_iter().map(|(rect, _)| rect).collect(), size),
        }
    } else if pictures.is_empty() && blank(document, index) {
        Vec::new()
    } else {
        vec![Crop {
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
        }]
    };
    Ok((text, parts))
}

/// Whether page `index` is one colour all over. Even a hairline shows in a
/// drawing this small, as a lighter grey.
fn blank(document: &dyn PageSource, index: usize) -> bool {
    let size = document.size_of(index);
    let scale = (1000.0 / size.width.max(size.height)).min(0.5);
    let pixels = |points: f64| (points * scale).round().max(1.0) as u32;
    let drawn = document.grey_aside(index, pixels(size.width), pixels(size.height), None);
    drawn.is_ok_and(|grey| grey.iter().all(|&pixel| pixel == grey[0]))
}

/// The words on the pages of `document` that are not text already. A page
/// is recognised if it has no text, or if pictures cover some of it: a scan
/// with a line stamped on it, a scan recognised only in part, or a page of
/// type with a scanned table in it. Only the words where the page has no
/// text of its own are kept. A page of text is read only where its pictures
/// are, and a page without text whole. A page that was read and where
/// nothing new was found is listed with no words. A page the engine fails
/// on, for example by taking too long, or that cannot be drawn, is counted
/// and left out, so that one page does not cost the rest. The pages are
/// drawn one at a time, between the pages drawn for the window.
/// Recognising ends early when `stop` is set.
pub fn recognise(document: &dyn PageSource, stop: &AtomicBool) -> Result<Found, String> {
    recognise_with(document, stop, words_in)
}

/// [`recognise`], which tells `at` each page (one-based) as it comes to it.
pub fn recognise_telling(
    document: &dyn PageSource,
    stop: &AtomicBool,
    at: impl Fn(usize),
) -> Result<Found, String> {
    recognise_on(document, stop, engines(), words_in, at)
}

/// [`recognise`], one page at a time, for a process that is one of several
/// recognising other documents at once, which use the cores already.
pub fn recognise_alone(document: &dyn PageSource, stop: &AtomicBool) -> Result<Found, String> {
    recognise_on(document, stop, 1, words_in, |_| {})
}

/// [`recognise`], with the engine named, for the tests.
pub fn recognise_with(
    document: &dyn PageSource,
    stop: &AtomicBool,
    engine: impl Fn(&[u8], u32, u32, f64, &AtomicBool) -> Result<Vec<Word>, String> + Sync,
) -> Result<Found, String> {
    recognise_on(document, stop, engines(), engine, |_| {})
}

/// [`recognise_with`], reading on `threads` threads and telling `at` each
/// page as it comes to it.
fn recognise_on(
    document: &dyn PageSource,
    stop: &AtomicBool,
    threads: usize,
    engine: impl Fn(&[u8], u32, u32, f64, &AtomicBool) -> Result<Vec<Word>, String> + Sync,
    at: impl Fn(usize),
) -> Result<Found, String> {
    not_too_large(document)?;
    // Whether the reader stopped, or the app is ending. This is asked
    // before every part of a page and once more at the end, so that a stop
    // during the last page saves no copy either.
    let halted = || -> Result<(), String> {
        if GIVE_UP.load(Ordering::Relaxed) {
            return Err(GIVEN_UP.into());
        }
        if stop.load(Ordering::Relaxed) {
            return Err(STOPPED.into());
        }
        Ok(())
    };
    // **Pages are drawn here, one at a time, and read by the engine on
    // several threads at once.** Drawing holds pdfium's lock and is quick;
    // reading is slow, and holds no lock. A part waits here until a thread
    // takes it, so at most one picture more than there are threads exists
    // at a time.
    let mut read: Vec<Read> = Vec::new();
    // Each page's letters that lie over its pictures, since only a word
    // found there can lie over text. The rest of its text is let go.
    let mut pages: Vec<(usize, Vec<crate::render::Cell>, crate::layout::Size)> = Vec::new();
    let mut failures: std::collections::BTreeMap<usize, String> = Default::default();
    let missing = AtomicBool::new(false);
    // The pages a part has failed on, whose other parts are then not read.
    let failed = std::sync::Mutex::new(std::collections::BTreeSet::new());
    let gave_up = |page: usize| {
        let failed = failed.lock().unwrap_or_else(|e| e.into_inner());
        failed.contains(&page)
    };
    let (give, take) = std::sync::mpsc::sync_channel::<Job>(0);
    let take = std::sync::Mutex::new(take);
    std::thread::scope(|scope| -> Result<(), String> {
        let (answer, answers) = std::sync::mpsc::channel::<Read>();
        for _ in 0..threads.max(1) {
            let (take, answer, engine, halted, missing, failed, gave_up) = (
                &take,
                answer.clone(),
                &engine,
                &halted,
                &missing,
                &failed,
                &gave_up,
            );
            scope.spawn(move || loop {
                let job = take.lock().unwrap_or_else(|e| e.into_inner()).recv();
                let Ok(job) = job else {
                    break;
                };
                if halted().is_err() || missing.load(Ordering::Relaxed) || gave_up(job.page) {
                    continue;
                }
                // A thread that ended here would leave the pages still to
                // be given waiting for it for ever.
                let words = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    engine(&job.grey, job.width, job.height, job.dpi, stop)
                }))
                .unwrap_or_else(|_| Err("The text on the page could not be recognised.".into()));
                if let Err(said) = &words {
                    missing.fetch_or(engine_missing(said), Ordering::Relaxed);
                    failed
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(job.page);
                }
                let _ = answer.send(Read {
                    page: job.page,
                    order: job.order,
                    part: job.part,
                    words,
                });
            });
        }
        drop(answer);
        let drawn = (|| -> Result<(), String> {
            'pages: for index in 0..document.pages() {
                halted()?;
                if missing.load(Ordering::Relaxed) {
                    break;
                }
                let (text, parts) = parts_to_read(document, index)?;
                if parts.is_empty() {
                    continue;
                }
                at(index + 1);
                let size = document.size_of(index);
                let over = |cell: &crate::render::Cell, part: &Crop| {
                    let (left, top) = (part.x * size.width, part.y * size.height);
                    let (right, bottom) = (
                        left + part.width * size.width,
                        top + part.height * size.height,
                    );
                    f64::from(cell.left) < right
                        && f64::from(cell.left + cell.width) > left
                        && f64::from(cell.top) < bottom
                        && f64::from(cell.top + cell.height) > top
                };
                let letters = (text.chars.iter().zip(&text.boxes))
                    .filter(|(c, cell)| {
                        !c.is_whitespace() && parts.iter().any(|part| over(cell, part))
                    })
                    .map(|(_, cell)| *cell)
                    .collect();
                drop(text);
                pages.push((index, letters, size));
                for (order, part) in parts.into_iter().enumerate() {
                    halted()?;
                    if gave_up(index) {
                        continue 'pages;
                    }
                    let (across, down) = (part.width * size.width, part.height * size.height);
                    let scale = (DPI / 72.0).min((MOST_PIXELS / (across * down)).sqrt());
                    let pixels = |points: f64| (points * scale).round().max(1.0) as u32;
                    let (width, height) = (pixels(across), pixels(down));
                    // A page that cannot be drawn is counted as one the
                    // engine failed on, unless the document was put down
                    // meanwhile.
                    let grey = match document.grey_aside(index, width, height, Some(part)) {
                        Ok(grey) => grey,
                        Err(_) if document.released() => {
                            return Err(crate::export::CLOSED_WHILE_READ.into())
                        }
                        Err(_) => {
                            failures
                                .insert(index, format!("Page {} could not be drawn.", index + 1));
                            continue 'pages;
                        }
                    };
                    let job = Job {
                        page: index,
                        order,
                        part,
                        grey,
                        width,
                        height,
                        dpi: scale * 72.0,
                    };
                    if give.send(job).is_err() {
                        break 'pages;
                    }
                }
            }
            Ok(())
        })();
        // The threads end once there is nothing more to take.
        drop(give);
        read = answers.iter().collect();
        drawn
    })?;
    // Without an engine, no page can be read. The pages the threads passed
    // over once that was known were not read either.
    let mut errors = read.iter().filter_map(|read| read.words.as_ref().err());
    if let Some(said) = errors.find(|said| engine_missing(said)) {
        return Err(said.clone());
    }
    halted()?;
    read.sort_by_key(|read| (read.page, read.order));
    let mut words: std::collections::BTreeMap<usize, Vec<Word>> = Default::default();
    for Read {
        page,
        part,
        words: answer,
        ..
    } in read
    {
        match answer {
            Ok(found) => words
                .entry(page)
                .or_default()
                .extend(found.into_iter().map(|word| Word {
                    at: Rect {
                        left: part.x + word.at.left * part.width,
                        top: part.y + word.at.top * part.height,
                        width: word.at.width * part.width,
                        height: word.at.height * part.height,
                    },
                    ..word
                })),
            Err(said) => {
                failures.entry(page).or_insert(said);
            }
        }
    }
    let mut found = Found {
        failed: failures.len(),
        ..Found::default()
    };
    for (index, text, size) in pages {
        if failures.contains_key(&index) {
            continue;
        }
        let mut on_page = words.remove(&index).unwrap_or_default();
        on_page.retain(|word| !over_text(word, &text, size));
        found.pages.push((index, on_page));
    }
    // Every page that was tried failed, so the reason is worth more than a
    // count: the first page's.
    match failures.into_values().next() {
        Some(said) if found.pages.is_empty() => Err(said),
        _ => Ok(found),
    }
}

/// One part of a page, drawn, for a thread to read.
struct Job {
    page: usize,
    /// Which part of its page it is, so that a page's words stay in the
    /// order of its parts.
    order: usize,
    part: Crop,
    grey: crate::render::Pixels,
    width: u32,
    height: u32,
    dpi: f64,
}

/// What a thread read in one part of a page.
struct Read {
    page: usize,
    order: usize,
    part: Crop,
    words: Result<Vec<Word>, String>,
}

/// How many parts of pages are read at once: one fewer than the machine has
/// cores, so that the window keeps one, and at most four.
///
/// ponytail: four, because each part waiting or being read is a picture of
/// up to `MOST_PIXELS` bytes held at once. If a machine with many cores
/// reads scans slowly, raise it and measure the memory.
fn engines() -> usize {
    std::thread::available_parallelism()
        .map_or(1, |cores| cores.get().saturating_sub(1))
        .clamp(1, 4)
}

/// Whether the engine's answer means it cannot be used at all.
fn engine_missing(said: &str) -> bool {
    #[cfg(target_os = "macos")]
    if said == NO_VISION {
        return true;
    }
    said == NO_ENGINE
}

/// The parts of a page that are pictures, as fractions of the page: the
/// pictures' boxes, with boxes that overlap joined into one, so that no
/// word is read twice. A box is kept within the page.
fn parts_of(mut boxes: Vec<Rect>, size: crate::layout::Size) -> Vec<Crop> {
    // Boxes that only touch are joined too, within a point: a scanner can
    // cut a page into strips, and a line across two strips is one line.
    const TOUCH: f64 = 1.0;
    let overlap = |a: &Rect, b: &Rect| {
        a.left < b.left + b.width + TOUCH
            && b.left < a.left + a.width + TOUCH
            && a.top < b.top + b.height + TOUCH
            && b.top < a.top + a.height + TOUCH
    };
    // Each box takes in every box after it that it overlaps, and is checked
    // against them again whenever it grows. A box that grew can overlap one
    // before it, so this is repeated until nothing is joined: a page cut
    // into a thousand tiles is one pass of about a million comparisons.
    let mut joined = true;
    while joined && !GIVE_UP.load(Ordering::Relaxed) {
        joined = false;
        let mut i = 0;
        while i < boxes.len() {
            let mut j = i + 1;
            while j < boxes.len() {
                if !overlap(&boxes[i], &boxes[j]) {
                    j += 1;
                    continue;
                }
                let (a, b) = (boxes[i], boxes.swap_remove(j));
                let (left, top) = (a.left.min(b.left), a.top.min(b.top));
                boxes[i] = Rect {
                    left,
                    top,
                    width: (a.left + a.width).max(b.left + b.width) - left,
                    height: (a.top + a.height).max(b.top + b.height) - top,
                };
                joined = true;
                j = i + 1;
            }
            i += 1;
        }
    }
    (boxes.into_iter())
        .filter_map(|rect| {
            let x = (rect.left / size.width).clamp(0.0, 1.0);
            let y = (rect.top / size.height).clamp(0.0, 1.0);
            let width = ((rect.left + rect.width) / size.width).clamp(0.0, 1.0) - x;
            let height = ((rect.top + rect.height) / size.height).clamp(0.0, 1.0) - y;
            (width > 0.0 && height > 0.0).then_some(Crop {
                x,
                y,
                width,
                height,
            })
        })
        .collect()
}

/// Whether a recognised word lies over text the page has already: the
/// page's letters cover at least a quarter of the word's box. A recognised
/// box is seldom exactly where the letters are, and one shifted by half a
/// letter misses every letter's middle, but it still covers much of them.
/// Both are measured on the page as it is drawn, from its top left.
fn over_text(word: &Word, letters: &[crate::render::Cell], size: crate::layout::Size) -> bool {
    let left = word.at.left * size.width;
    let top = word.at.top * size.height;
    let (right, bottom) = (
        left + word.at.width * size.width,
        top + word.at.height * size.height,
    );
    let covered: f64 = (letters.iter())
        .map(|cell| {
            let (x0, y0) = (f64::from(cell.left), f64::from(cell.top));
            let (x1, y1) = (x0 + f64::from(cell.width), y0 + f64::from(cell.height));
            let across = (x1.min(right) - x0.max(left)).max(0.0);
            let down = (y1.min(bottom) - y0.max(top)).max(0.0);
            across * down
        })
        .sum();
    covered > 0.0 && covered >= (right - left) * (bottom - top) / 4.0
}

/// The words in a picture of a page, one byte of grey for each pixel,
/// drawn at `dpi` dots an inch. Tesseract is stopped when `stop` is set;
/// Vision cannot be, and finishes its page.
pub fn words_in(
    grey: &[u8],
    width: u32,
    height: u32,
    dpi: f64,
    stop: &AtomicBool,
) -> Result<Vec<Word>, String> {
    #[cfg(target_os = "macos")]
    {
        let _ = stop;
        vision(grey, width, height, dpi)
    }
    // Once Windows has said it cannot recognise text, it is not asked again
    // until the app starts again, since asking costs half a second for every
    // part of every page.
    #[cfg(windows)]
    {
        static UNABLE: AtomicBool = AtomicBool::new(false);
        if !UNABLE.load(Ordering::Relaxed) {
            match windows_ocr(grey, width, height, dpi, stop) {
                Err(said) if said == NO_WINDOWS_OCR => UNABLE.store(true, Ordering::Relaxed),
                found => return found,
            }
        }
        tesseract(grey, width, height, dpi, stop)
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    return tesseract(grey, width, height, dpi, stop);
}

/// `child` and, on Unix, every process it started, ended and waited for.
fn end(child: &mut std::process::Child) {
    #[cfg(unix)]
    {
        unsafe extern "C" {
            fn kill(pid: i32, signal: i32) -> i32;
        }
        // The group's number is the child's. SIGKILL is 9 on every Unix.
        if let Ok(group) = i32::try_from(child.id()) {
            unsafe { kill(-group, 9) };
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// The picture as a PNG that says its resolution. Tesseract takes a picture
/// that does not say to be 70 dpi, and sizes what it looks for by that.
fn png(grey: &[u8], width: u32, height: u32, dpi: f64) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Grayscale);
    encoder.set_depth(png::BitDepth::Eight);
    let per_metre = (dpi / 0.0254).round() as u32;
    encoder.set_pixel_dims(Some(png::PixelDimensions {
        xppu: per_metre,
        yppu: per_metre,
        unit: png::Unit::Meter,
    }));
    (encoder
        .write_header()
        .and_then(|mut writer| writer.write_image_data(grey)))
    .map_err(|e| format!("The page could not be prepared for recognising: {e}"))?;
    Ok(out)
}

/// The words Tesseract finds, read from its table of words. It is asked for
/// the reader's languages and English, as far as they are installed.
pub fn tesseract(
    grey: &[u8],
    width: u32,
    height: u32,
    dpi: f64,
    stop: &AtomicBool,
) -> Result<Vec<Word>, String> {
    let program = tesseract_program();
    // Asked for every picture, which takes a few milliseconds beside the
    // seconds the picture takes, so that a language installed while the app
    // runs is used at once.
    let languages = languages_for(&locales(), &installed_languages(&program, stop));
    tesseract_at(
        &program,
        TESSERACT_LIMIT,
        languages.as_deref(),
        grey,
        width,
        height,
        dpi,
        stop,
    )
}

/// The languages this Tesseract can read, by its own names for them, or
/// none if it does not say.
fn installed_languages(program: &str, stop: &AtomicBool) -> Vec<String> {
    let Ok(child) = tesseract_command(program).arg("--list-langs").spawn() else {
        return Vec::new();
    };
    let limit = std::time::Duration::from_secs(10);
    let Ok((_, said)) = answered(child, None, limit, stop, "Tesseract") else {
        return Vec::new();
    };
    // A heading first, which has spaces in it, and then a name on each line.
    (String::from_utf8_lossy(&said).lines())
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.contains(' '))
        .map(str::to_string)
        .collect()
}

/// The locales the reader's system is set to, such as "de_DE.UTF-8", the
/// language of its words first and then that of its dates, since many people
/// keep a system in English and their own country's formats.
fn locales() -> Vec<String> {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetUserDefaultLocaleName(name: *mut u16, room: i32) -> i32;
        }
        // `LOCALE_NAME_MAX_LENGTH`. The length answered counts the final zero.
        let mut name = [0u16; 85];
        let length = unsafe { GetUserDefaultLocaleName(name.as_mut_ptr(), 85) };
        let length = usize::try_from(length - 1).unwrap_or(0);
        vec![String::from_utf16_lossy(&name[..length])]
    }
    #[cfg(not(windows))]
    ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG", "LC_TIME"]
        .iter()
        .filter_map(|name| std::env::var(name).ok())
        // `LANGUAGE` is a list.
        .flat_map(|value| value.split(':').map(str::to_string).collect::<Vec<_>>())
        .collect()
}

/// What Tesseract's `-l` is given: the languages of `locales` in their
/// order and then English, which much of what people scan is in, each only
/// if it is `installed`. `None` if none is, and Tesseract then goes by its
/// own default.
fn languages_for(locales: &[String], installed: &[String]) -> Option<String> {
    let mut asked: Vec<&str> = Vec::new();
    let wanted = locales
        .iter()
        .filter_map(|locale| tesseract_language(locale));
    for language in wanted.chain(["eng"]) {
        if installed.iter().any(|had| had == language) && !asked.contains(&language) {
            asked.push(language);
        }
    }
    (!asked.is_empty()).then(|| asked.join("+"))
}

/// Tesseract's name for the language of a locale such as "de_DE.UTF-8" or
/// "zh-Hant-TW". Tesseract goes by three letters where a locale has two.
fn tesseract_language(locale: &str) -> Option<&'static str> {
    let locale = locale.to_ascii_lowercase();
    let mut parts = locale.split(['_', '-', '.', '@']);
    let language = parts.next()?;
    let has = |names: &[&str]| parts.clone().any(|part| names.contains(&part));
    match language {
        "zh" if has(&["hant", "tw", "hk", "mo"]) => return Some("chi_tra"),
        "sr" if has(&["latn", "latin"]) => return Some("srp_latn"),
        _ => {}
    }
    (TESSERACT_LANGUAGES.iter())
        .find(|(short, _)| *short == language)
        .map(|(_, name)| *name)
}

/// The languages Tesseract has data for and a locale has two letters for.
#[rustfmt::skip]
const TESSERACT_LANGUAGES: &[(&str, &str)] = &[
    ("af", "afr"), ("am", "amh"), ("ar", "ara"), ("as", "asm"), ("az", "aze"),
    ("be", "bel"), ("bg", "bul"), ("bn", "ben"), ("bo", "bod"), ("br", "bre"),
    ("bs", "bos"), ("ca", "cat"), ("co", "cos"), ("cs", "ces"), ("cy", "cym"),
    ("da", "dan"), ("de", "deu"), ("dv", "div"), ("dz", "dzo"), ("el", "ell"),
    ("en", "eng"), ("eo", "epo"), ("es", "spa"), ("et", "est"), ("eu", "eus"),
    ("fa", "fas"), ("fi", "fin"), ("fo", "fao"), ("fr", "fra"), ("fy", "fry"),
    ("ga", "gle"), ("gd", "gla"), ("gl", "glg"), ("gu", "guj"), ("he", "heb"),
    ("hi", "hin"), ("hr", "hrv"), ("ht", "hat"), ("hu", "hun"), ("hy", "hye"),
    ("id", "ind"), ("is", "isl"), ("it", "ita"), ("iu", "iku"), ("ja", "jpn"),
    ("jv", "jav"), ("ka", "kat"), ("kk", "kaz"), ("km", "khm"), ("kn", "kan"),
    ("ko", "kor"), ("ky", "kir"), ("la", "lat"), ("lb", "ltz"), ("lo", "lao"),
    ("lt", "lit"), ("lv", "lav"), ("mi", "mri"), ("mk", "mkd"), ("ml", "mal"),
    ("mn", "mon"), ("mr", "mar"), ("ms", "msa"), ("mt", "mlt"), ("my", "mya"),
    ("nb", "nor"), ("ne", "nep"), ("nl", "nld"), ("nn", "nor"), ("no", "nor"),
    ("oc", "oci"), ("or", "ori"), ("pa", "pan"), ("pl", "pol"), ("ps", "pus"),
    ("pt", "por"), ("qu", "que"), ("ro", "ron"), ("ru", "rus"), ("sa", "san"),
    ("sd", "snd"), ("si", "sin"), ("sk", "slk"), ("sl", "slv"), ("sq", "sqi"),
    ("sr", "srp"), ("su", "sun"), ("sv", "swe"), ("sw", "swa"), ("ta", "tam"),
    ("te", "tel"), ("tg", "tgk"), ("th", "tha"), ("ti", "tir"), ("to", "ton"),
    ("tr", "tur"), ("tt", "tat"), ("ug", "uig"), ("uk", "ukr"), ("ur", "urd"),
    ("uz", "uzb"), ("vi", "vie"), ("yi", "yid"), ("yo", "yor"), ("zh", "chi_sim"),
];

/// The Tesseract to run. On Windows, the usual installer puts it in its own
/// folder under Program Files, or under the user's own programs when it is
/// installed for one user, and does not add that folder to the path, so
/// those folders are tried first.
pub fn tesseract_program() -> String {
    #[cfg(windows)]
    for (variable, under) in [
        ("ProgramFiles", r"Tesseract-OCR\tesseract.exe"),
        ("LOCALAPPDATA", r"Programs\Tesseract-OCR\tesseract.exe"),
    ] {
        if let Some(installed) = std::env::var_os(variable)
            .map(|folder| std::path::Path::new(&folder).join(under))
            .filter(|installed| installed.is_file())
        {
            return installed.to_string_lossy().into_owned();
        }
    }
    "tesseract".into()
}

/// How long one page may take Tesseract. A page at 300 dpi takes a few
/// seconds; a Tesseract that has stopped answering would otherwise hold the
/// recognising thread, and with it every write, until the app is quit.
pub const TESSERACT_LIMIT: std::time::Duration = std::time::Duration::from_secs(120);

/// `program` with its answer piped and nothing of it shown.
fn tesseract_command(program: &str) -> std::process::Command {
    use std::process::{Command, Stdio};
    let mut command = Command::new(program);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Otherwise a console window opens for every page.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    // A group of its own, so that what it starts ends with it: a
    // `tesseract` that is a script, as a conda install makes, runs the
    // real one as its child.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    command
}

/// [`tesseract`], with the program, the time it may take and the languages
/// it is asked for (its `-l`) named, for the tests.
#[allow(clippy::too_many_arguments)]
pub fn tesseract_at(
    program: &str,
    limit: std::time::Duration,
    languages: Option<&str>,
    grey: &[u8],
    width: u32,
    height: u32,
    dpi: f64,
    stop: &AtomicBool,
) -> Result<Vec<Word>, String> {
    let png = png(grey, width, height, dpi)?;
    let mut command = tesseract_command(program);
    // Several pages are read at once, each by a Tesseract of its own, so
    // each uses one thread rather than its own several.
    if engines() > 1 {
        command.env("OMP_THREAD_LIMIT", "1");
    }
    command.args(["stdin", "stdout"]);
    if let Some(languages) = languages {
        command.args(["-l", languages]);
    }
    command.arg("tsv").stdin(std::process::Stdio::piped());
    let child = command.spawn().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => NO_ENGINE.to_string(),
        _ => format!("Tesseract could not be started: {e}"),
    })?;
    let (status, stdout) = answered(child, Some(png), limit, stop, "Tesseract")?;
    if !status.success() {
        return Err("Tesseract could not read the page.".into());
    }
    Ok(read_table(
        &String::from_utf8_lossy(&stdout),
        f64::from(width),
        f64::from(height),
    ))
}

/// What `child`, an engine named `who`, writes, once it has ended, and how
/// it ended. It is given `input`, and is ended if it takes longer than
/// `limit`, if the app is ending or if `stop` is set.
fn answered(
    mut child: std::process::Child,
    input: Option<Vec<u8>>,
    limit: std::time::Duration,
    stop: &AtomicBool,
    who: &str,
) -> Result<(std::process::ExitStatus, Vec<u8>), String> {
    use std::io::{Read, Write};
    // The answer is read on a thread of its own, so that a long answer does
    // not fill the pipe and stop the engine before it has finished.
    let answer = child.stdout.take().map(|mut out| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            out.read_to_end(&mut bytes).map(|_| bytes)
        })
    });
    // The picture is given on a thread too, so that an engine that never
    // reads it is given up on in time like one that never answers. Killing
    // it ends the write.
    let deadline = std::time::Instant::now() + limit;
    let giving = (child.stdin.take())
        .zip(input)
        .map(|(mut pipe, input)| std::thread::spawn(move || pipe.write_all(&input)));
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            // Quitting waits for this thread, so it does not wait for the
            // engine, and neither does the reader stopping it.
            Ok(None)
                if std::time::Instant::now() < deadline
                    && !GIVE_UP.load(Ordering::Relaxed)
                    && !stop.load(Ordering::Relaxed) =>
            {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Ok(None) => {
                end(&mut child);
                return Err(if GIVE_UP.load(Ordering::Relaxed) {
                    GIVEN_UP.into()
                } else if stop.load(Ordering::Relaxed) {
                    STOPPED.into()
                } else {
                    format!("{who} did not answer in time.")
                });
            }
            Err(e) => {
                end(&mut child);
                return Err(format!("{who} did not answer: {e}"));
            }
        }
    };
    if let Some(Ok(Err(e))) = giving.map(std::thread::JoinHandle::join) {
        return Err(format!("{who} could not be given the page: {e}"));
    }
    // An answer that could not be read is a page that failed, not a page
    // with no words on it.
    let stdout = (answer.and_then(|reading| reading.join().ok()))
        .and_then(Result::ok)
        .ok_or(format!("{who}'s answer could not be read."))?;
    Ok((status, stdout))
}

/// Windows' own text recognition, run through Windows PowerShell, which can
/// reach `Windows.Media.Ocr` with nothing installed. It reads the languages
/// the reader has chosen in Windows' settings. The picture is handed over
/// as a file, since the engine opens a picture by its path. It answers one
/// line for each word: the number of its line, its left, top, width and
/// height in pixels, and the word, apart by tabs.
///
/// ponytail: PowerShell starts again for every part of a page, about half
/// a second each. If that is felt on long scans, keep one running and
/// hand it the pictures one after another.
#[cfg(windows)]
const WINDOWS_OCR: &str = r#"
$ErrorActionPreference = 'Stop'
# Anything that fails before the engine is made means this Windows cannot
# recognise text at all, as on a server without the Windows Runtime or under
# a policy that restricts PowerShell, and the app then uses Tesseract.
try {
    [Console]::OutputEncoding = [System.Text.Encoding]::UTF8
    Add-Type -AssemblyName System.Runtime.WindowsRuntime
    $null = [Windows.Media.Ocr.OcrEngine, Windows.Foundation, ContentType = WindowsRuntime]
    $null = [Windows.Storage.StorageFile, Windows.Storage, ContentType = WindowsRuntime]
    $null = [Windows.Graphics.Imaging.BitmapDecoder, Windows.Graphics, ContentType = WindowsRuntime]
    $asTask = [System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {
        $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and
        $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1'
    } | Select-Object -First 1
    $engine = [Windows.Media.Ocr.OcrEngine]::TryCreateFromUserProfileLanguages()
} catch { exit 3 }
if ($null -eq $asTask -or $null -eq $engine) { exit 3 }
function Await($operation, [Type]$type) {
    $task = $asTask.MakeGenericMethod($type).Invoke($null, @($operation))
    $null = $task.Wait(-1)
    $task.Result
}
$file = Await ([Windows.Storage.StorageFile]::GetFileFromPathAsync($env:MOONOWL_OCR_PICTURE)) ([Windows.Storage.StorageFile])
$stream = Await ($file.OpenAsync([Windows.Storage.FileAccessMode]::Read)) ([Windows.Storage.Streams.IRandomAccessStream])
$decoder = Await ([Windows.Graphics.Imaging.BitmapDecoder]::CreateAsync($stream)) ([Windows.Graphics.Imaging.BitmapDecoder])
# The engine refuses a picture longer on either side than MaxImageDimension,
# which a page drawn at 300 dpi is, so the picture is made smaller as it is
# read, and the boxes are made larger again by the same amount.
$scale = [Math]::Min(1.0, [Windows.Media.Ocr.OcrEngine]::MaxImageDimension / [Math]::Max($decoder.PixelWidth, $decoder.PixelHeight))
$transform = New-Object Windows.Graphics.Imaging.BitmapTransform
$transform.ScaledWidth = [uint32][Math]::Floor($decoder.PixelWidth * $scale)
$transform.ScaledHeight = [uint32][Math]::Floor($decoder.PixelHeight * $scale)
$transform.InterpolationMode = [Windows.Graphics.Imaging.BitmapInterpolationMode]::Fant
$bitmap = Await ($decoder.GetSoftwareBitmapAsync([Windows.Graphics.Imaging.BitmapPixelFormat]::Bgra8, [Windows.Graphics.Imaging.BitmapAlphaMode]::Premultiplied, $transform, [Windows.Graphics.Imaging.ExifOrientationMode]::IgnoreExifOrientation, [Windows.Graphics.Imaging.ColorManagementMode]::DoNotColorManage)) ([Windows.Graphics.Imaging.SoftwareBitmap])
$result = Await ($engine.RecognizeAsync($bitmap)) ([Windows.Media.Ocr.OcrResult])
$stream.Dispose()
$invariant = [System.Globalization.CultureInfo]::InvariantCulture
$number = 0
foreach ($line in $result.Lines) {
    foreach ($word in $line.Words) {
        $box = $word.BoundingRect
        [Console]::Out.WriteLine([string]::Format($invariant, "{0}`t{1}`t{2}`t{3}`t{4}`t{5}", $number, ($box.X / $scale), ($box.Y / $scale), ($box.Width / $scale), ($box.Height / $scale), $word.Text))
    }
    $number++
}
"#;

/// The words Windows' own text recognition finds in a picture of a page.
/// See [`WINDOWS_OCR`].
#[cfg(windows)]
fn windows_ocr(
    grey: &[u8],
    width: u32,
    height: u32,
    dpi: f64,
    stop: &AtomicBool,
) -> Result<Vec<Word>, String> {
    use std::io::Write;
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    static PICTURES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    static SWEPT: std::sync::Once = std::sync::Once::new();
    let png = png(grey, width, height, dpi)?;
    let temp = std::env::temp_dir();
    // A run that was killed leaves its page behind, a picture of somebody's
    // document. Any left from an hour ago or more is taken away.
    SWEPT.call_once(|| {
        let old = |entry: &std::fs::DirEntry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            name.starts_with("moonowl-ocr-")
                && name.ends_with(".png")
                && (entry.metadata().and_then(|m| m.modified()).ok())
                    .and_then(|at| at.elapsed().ok())
                    .is_some_and(|age| age.as_secs() >= 3600)
        };
        for entry in std::fs::read_dir(&temp).into_iter().flatten().flatten() {
            if old(&entry) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    });
    // Made new, never opened through a name already there. A name a
    // killed run left behind, under a process number used again, is
    // passed over for the next.
    let mut tries = 0;
    let path = loop {
        let path = temp.join(format!(
            "moonowl-ocr-{}-{}.png",
            std::process::id(),
            PICTURES.fetch_add(1, Ordering::Relaxed)
        ));
        let made = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .and_then(|mut file| file.write_all(&png));
        match made {
            Ok(()) => break path,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && tries < 100 => tries += 1,
            Err(e) => {
                return Err(format!(
                    "The page could not be prepared for recognising: {e}"
                ))
            }
        }
    };
    // Otherwise a console window opens for every page.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let started = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", WINDOWS_OCR])
        .env("MOONOWL_OCR_PICTURE", &path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
    let answer = match started {
        Ok(child) => answered(
            child,
            None,
            TESSERACT_LIMIT,
            stop,
            "Windows' text recognition",
        ),
        // Only a missing PowerShell means that Windows cannot recognise
        // text at all. Any other failure to start it, such as running out
        // of handles, is this page's alone.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(NO_WINDOWS_OCR.to_string()),
        Err(e) => Err(format!(
            "Windows' text recognition could not be started: {e}"
        )),
    };
    let _ = std::fs::remove_file(&path);
    let (status, stdout) = answer?;
    match status.code() {
        Some(0) => Ok(read_windows(
            &String::from_utf8_lossy(&stdout),
            f64::from(width),
            f64::from(height),
        )),
        Some(3) => Err(NO_WINDOWS_OCR.into()),
        _ => Err("Windows could not read the text on the page.".into()),
    }
}

/// The words in [`WINDOWS_OCR`]'s answer for a picture `width` by `height`
/// pixels, placed as fractions of the picture. Each word takes the top and
/// height of its whole line, as Vision and Tesseract give them.
#[cfg_attr(not(windows), allow(dead_code))]
fn read_windows(answer: &str, width: f64, height: f64) -> Vec<Word> {
    let mut read: Vec<(&str, Rect, &str)> = Vec::new();
    for line in answer.lines() {
        let columns: Vec<&str> = line.trim_end_matches('\r').splitn(6, '\t').collect();
        let [number, left, top, across, down, text] = columns[..] else {
            continue;
        };
        let value = |column: &str| column.parse::<f64>().ok();
        let (Some(left), Some(top), Some(across), Some(down)) =
            (value(left), value(top), value(across), value(down))
        else {
            continue;
        };
        if !text.trim().is_empty() {
            let at = Rect {
                left,
                top,
                width: across,
                height: down,
            };
            read.push((number, at, text.trim()));
        }
    }
    read.iter()
        .map(|(number, at, text)| {
            let line = read.iter().filter(|(other, ..)| other == number);
            let top = line
                .clone()
                .map(|(_, at, _)| at.top)
                .fold(f64::MAX, f64::min);
            let bottom = line
                .map(|(_, at, _)| at.top + at.height)
                .fold(f64::MIN, f64::max);
            Word {
                text: text.to_string(),
                at: Rect {
                    left: at.left / width,
                    top: top / height,
                    width: at.width / width,
                    height: (bottom - top) / height,
                },
            }
        })
        .collect()
}

/// How sure Tesseract must be of a word, out of 100, for it to be kept. A
/// photograph or a plot read as text gives words it is much less sure of.
// ponytail: one number for every scan. If faint scans lose real words,
// lower it, or let the reader choose.
const TESSERACT_SURE: f64 = 30.0;

/// The words in Tesseract's table of words (its `tsv` output) for a picture
/// `width` by `height` pixels, placed as fractions of the picture. A word
/// Tesseract is not sure of is left out.
fn read_table(table: &str, width: f64, height: f64) -> Vec<Word> {
    // Columns: level, page, block, paragraph, line, word, left, top, width,
    // height, confidence and the word. Level 4 is a line and level 5 a
    // word, and a word takes its line's top and height.
    let mut line_at = (0.0, 0.0);
    table
        .lines()
        .skip(1)
        .filter_map(|line| {
            let columns: Vec<&str> = line.split('\t').collect();
            let [level, _, _, _, _, _, left, top, across, down, sure, text] = columns[..] else {
                return None;
            };
            let number = |column: &str| column.parse::<f64>().ok();
            if level == "4" {
                line_at = (number(top)? / height, number(down)? / height);
            }
            (level == "5" && !text.trim().is_empty()).then_some(())?;
            (number(sure)? >= TESSERACT_SURE).then_some(())?;
            Some(Word {
                text: text.trim().to_string(),
                at: Rect {
                    left: number(left)? / width,
                    top: line_at.0,
                    width: number(across)? / width,
                    height: line_at.1,
                },
            })
        })
        .collect()
}

#[cfg(target_os = "macos")]
mod mac {
    use objc2::encode::{Encode, Encoding};

    #[link(name = "Vision", kind = "framework")]
    unsafe extern "C" {}

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct CGRect {
        pub x: f64,
        pub y: f64,
        pub width: f64,
        pub height: f64,
    }

    unsafe impl Encode for CGRect {
        const ENCODING: Encoding = Encoding::Struct(
            "CGRect",
            &[
                Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]),
                Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]),
            ],
        );
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct NSRange {
        pub location: usize,
        pub length: usize,
    }

    unsafe impl Encode for NSRange {
        const ENCODING: Encoding =
            Encoding::Struct("_NSRange", &[usize::ENCODING, usize::ENCODING]);
    }
}

/// The words Vision finds. Each line Vision reads is cut into words at its
/// spaces, and each word is given the box Vision gives that part of the
/// line.
#[cfg(target_os = "macos")]
fn vision(grey: &[u8], width: u32, height: u32, dpi: f64) -> Result<Vec<Word>, String> {
    use mac::{CGRect, NSRange};
    use objc2::rc::autoreleasepool;
    use objc2::runtime::{AnyClass, AnyObject, Bool};
    use objc2::{msg_send, sel};
    use std::ffi::{c_void, CStr};
    use std::ptr::null_mut;

    let png = png(grey, width, height, dpi)?;
    let class = |name: &CStr| AnyClass::get(name).ok_or(NO_VISION.to_string());
    let (handler_class, request_class) = (
        class(c"VNImageRequestHandler")?,
        class(c"VNRecognizeTextRequest")?,
    );
    autoreleasepool(|_| unsafe {
        let data: *mut AnyObject = msg_send![class(c"NSData")?, dataWithBytes: png.as_ptr().cast::<c_void>(), length: png.len()];
        let options: *mut AnyObject = msg_send![class(c"NSDictionary")?, dictionary];
        let handler: *mut AnyObject = msg_send![handler_class, alloc];
        let handler: *mut AnyObject = msg_send![handler, initWithData: data, options: options];
        let request: *mut AnyObject = msg_send![request_class, alloc];
        let request: *mut AnyObject = msg_send![request, init];
        // VNRequestTextRecognitionLevelAccurate.
        let _: () = msg_send![request, setRecognitionLevel: 0isize];
        let _: () = msg_send![request, setUsesLanguageCorrection: Bool::YES];
        let detects = sel!(setAutomaticallyDetectsLanguage:);
        let can: Bool = msg_send![request, respondsToSelector: detects];
        if can.as_bool() {
            let _: () = msg_send![request, setAutomaticallyDetectsLanguage: Bool::YES];
        }
        let requests: *mut AnyObject = msg_send![class(c"NSArray")?, arrayWithObject: request];
        let mut error: *mut AnyObject = null_mut();
        let done: Bool = msg_send![handler, performRequests: requests, error: &mut error];
        let mut words = Vec::new();
        if done.as_bool() {
            let results: *mut AnyObject = msg_send![request, results];
            let count: usize = if results.is_null() {
                0
            } else {
                msg_send![results, count]
            };
            for at in 0..count {
                let observation: *mut AnyObject = msg_send![results, objectAtIndex: at];
                let candidates: *mut AnyObject = msg_send![observation, topCandidates: 1usize];
                let best: *mut AnyObject = msg_send![candidates, firstObject];
                if best.is_null() {
                    continue;
                }
                let string: *mut AnyObject = msg_send![best, string];
                let utf8: *const std::ffi::c_char = msg_send![string, UTF8String];
                if utf8.is_null() {
                    continue;
                }
                let line = CStr::from_ptr(utf8).to_string_lossy().into_owned();
                let whole: CGRect = msg_send![observation, boundingBox];
                // Vision counts a range in UTF-16 units, as NSString does.
                let mut unit = 0;
                for piece in line.split(' ') {
                    let length = piece.encode_utf16().count();
                    if !piece.trim().is_empty() {
                        let range = NSRange {
                            location: unit,
                            length,
                        };
                        let mut error: *mut AnyObject = null_mut();
                        let part: *mut AnyObject =
                            msg_send![best, boundingBoxForRange: range, error: &mut error];
                        let rect: CGRect = if part.is_null() {
                            whole
                        } else {
                            msg_send![part, boundingBox]
                        };
                        // Vision's boxes are fractions from the bottom left.
                        words.push(Word {
                            text: piece.trim().to_string(),
                            at: Rect {
                                left: rect.x,
                                top: 1.0 - rect.y - rect.height,
                                width: rect.width,
                                height: rect.height,
                            },
                        });
                    }
                    unit += length + 1;
                }
            }
        }
        let _: () = msg_send![request, release];
        let _: () = msg_send![handler, release];
        match done.as_bool() {
            true => Ok(words),
            false => Err("The text on the page could not be recognised.".into()),
        }
    })
}

/// The document at `from` written to `to` with the recognised words in it,
/// each as a text object that is not drawn, stretched over the word in the
/// picture. `read` is the stamp of the draft the words were found on. With
/// `new`, a file at `to` is never written over, even one that appears there
/// while the copy is made.
pub fn write(
    from: &str,
    read: Option<crate::render::Stamp>,
    found: &[(usize, Vec<Word>)],
    to: &str,
    new: bool,
) -> Result<(), String> {
    let bytes = std::fs::read(from).map_err(|e| format!("{from}: {e}"))?;
    // The words are placed on the pages they were found on, and a compiler
    // or a sync that has written the file since, perhaps only halfway, may
    // have made other pages of it.
    if crate::render::stamp_of(from) != read {
        return Err(
            "The document changed on disk while its text was being recognised, \
                    so no copy was saved. Try again."
                .into(),
        );
    }
    let name = crate::store::file_name(from);
    let pdfium = crate::pdfium::pdfium()?;
    let held = crate::pdfium::library();
    let mut copy = pdfium
        .load_pdf_from_byte_vec(bytes, None)
        .map_err(|e| format!("{name} could not be read: {e}"))?;
    if let Some(index) = crate::pdfium::mistyped(&copy) {
        drop(copy);
        return Err(crate::pdfium::mistyped_refusal(index));
    }
    drop(held);
    // pdfium's lock is taken for one page at a time, as for a flattened
    // copy, so that the pages being drawn for the window go between them.
    let mut write = || -> Result<Vec<u8>, String> {
        put_words(&mut copy, found)?;
        // Quitting waits for this thread, and saving and compacting a large
        // scan takes a while.
        if GIVE_UP.load(Ordering::Relaxed) {
            return Err(GIVEN_UP.into());
        }
        let _held = crate::pdfium::library();
        copy.save_to_bytes()
            .map_err(|e| format!("the document could not be saved: {e}"))
    };
    let made = write();
    // Closing the document is a call into pdfium too.
    let held = crate::pdfium::library();
    drop(copy);
    drop(held);
    let made = made?;
    if GIVE_UP.load(Ordering::Relaxed) {
        return Err(GIVEN_UP.into());
    }
    // Where lopdf cannot compact it, the copy keeps Adobe's usage rights,
    // as copies other free tools write do. Adobe Reader then turns off the
    // features they gave, and the recognised text is worth more than them.
    let bytes = crate::objects::compact(made);
    // Compacting is given up on when the app is ending, and no copy is
    // written then.
    if GIVE_UP.load(Ordering::Relaxed) {
        return Err(GIVEN_UP.into());
    }
    match new {
        true => crate::config::atomic_write_new(std::path::Path::new(to), &bytes),
        false => crate::atomic_write(std::path::Path::new(to), &bytes),
    }
}

/// The words in `found` written into the pages of `copy`, each as a text
/// object that is not drawn, stretched over the word. pdfium's lock must
/// not be held: it is taken here for the fonts and then for one page at a
/// time. A document with a page whose `/Type` is wrong must be refused
/// first (`pdfium::mistyped`), since pdfium cannot write on its pages.
pub(crate) fn put_words(
    copy: &mut pdfium_render::prelude::PdfDocument<'static>,
    found: &[(usize, Vec<Word>)],
) -> Result<(), String> {
    let (chosen, fonts) = fonts_for(found);
    let failed = |e: pdfium_render::prelude::PdfiumError| {
        format!("The fonts for the recognised text could not be loaded: {e}")
    };
    let held = crate::pdfium::library();
    let helvetica = copy.fonts_mut().helvetica();
    let mut loaded = std::collections::HashMap::new();
    for (at, bytes) in &fonts {
        let font = copy.fonts_mut().load_true_type_from_bytes(bytes, true);
        loaded.insert(*at, font.map_err(failed)?);
    }
    drop(held);
    for ((index, words), chosen) in found.iter().zip(&chosen) {
        if words.is_empty() {
            continue;
        }
        if GIVE_UP.load(Ordering::Relaxed) {
            return Err(GIVEN_UP.into());
        }
        let words: Vec<_> = (words.iter().zip(chosen))
            .filter_map(|(word, chosen)| match (*chosen)? {
                None => Some((word, helvetica)),
                Some(at) => Some((word, loaded[&at])),
            })
            .collect();
        let _held = crate::pdfium::library_when_free();
        write_page(copy, *index, words)?;
    }
    Ok(())
}

/// The font of each recognised word, chosen before pdfium's lock is taken,
/// since that reads the system's font files. Helvetica is not put into the
/// file, but it has only the Western European letters. A word with other
/// letters is set in the first system font that has them all, and the
/// glyphs the document uses from that font go into the file once. A word
/// that no font can set is left out. It would not have been seen, but a
/// search for it finds nothing.
///
/// Answers, for each word of each page, `Some(None)` for Helvetica,
/// `Some(Some(at))` for system font `at`, or `None`; and each system font
/// used, cut down to the letters of its words.
#[allow(clippy::type_complexity)]
fn fonts_for(
    found: &[(usize, Vec<Word>)],
) -> (Vec<Vec<Option<Option<usize>>>>, Vec<(usize, Vec<u8>)>) {
    let mut system = crate::sign::SystemFonts::default();
    let chosen: Vec<Vec<Option<Option<usize>>>> = (found.iter())
        .map(|(_, words)| {
            (words.iter())
                .map(
                    |word| match word.text.chars().all(crate::sign::in_win_ansi) {
                        true => Some(None),
                        false => system.for_line(&word.text).map(Some),
                    },
                )
                .collect()
        })
        .collect();
    let mut used: std::collections::BTreeMap<usize, String> = Default::default();
    let pairs = found.iter().zip(&chosen);
    for ((_, words), chosen) in pairs {
        for (word, chosen) in words.iter().zip(chosen) {
            // Each word is written with a space after it.
            if let Some(Some(at)) = chosen {
                let used = used.entry(*at).or_default();
                used.push_str(&word.text);
                used.push(' ');
            }
        }
    }
    let fonts = (used.into_iter())
        .map(|(at, used)| {
            let whole = system.bytes(at);
            (
                at,
                crate::sign::subset(whole, &used).unwrap_or_else(|| whole.to_vec()),
            )
        })
        .collect();
    (chosen, fonts)
}

fn write_page(
    document: &mut pdfium_render::prelude::PdfDocument<'static>,
    index: usize,
    words: Vec<(&Word, pdfium_render::prelude::PdfFontToken)>,
) -> Result<(), String> {
    let failed = |e: pdfium_render::prelude::PdfiumError| {
        format!(
            "The recognised text could not be written into page {}: {e}",
            index + 1
        )
    };
    let (space, across, down) = {
        let page = document.pages().get(index as i32).map_err(failed)?;
        let space = crate::markup::Space::of(&page);
        (space, page.width().value as f64, page.height().value as f64)
    };
    let mut objects = Vec::with_capacity(words.len());
    for (word, font) in words {
        let (left, top) = (word.at.left * across, word.at.top * down);
        let (width, height) = (word.at.width * across, word.at.height * down);
        if width <= 0.0 || height <= 0.0 {
            continue;
        }
        // The box runs from the top of the capitals to the foot of the
        // descenders, which in Helvetica is 0.718 and 0.207 of the type's
        // size, with the baseline between them.
        let size = height / (0.718 + 0.207);
        let mut object = pdfium_render::prelude::PdfPageTextObject::new(
            document,
            &word.text,
            font,
            PdfPoints::new(size as f32),
        )
        .map_err(failed)?;
        object
            .set_render_mode(PdfPageTextRenderMode::Invisible)
            .map_err(failed)?;
        let set = object
            .width()
            .map(|points| points.value as f64)
            .unwrap_or(0.0);
        if set > 0.0 {
            object.scale((width / set) as f32, 1.0).map_err(failed)?;
        }
        // pdfium puts no space between two text objects when it reads the
        // page's text, so each word carries its own, past the word's box.
        object.set_text(format!("{} ", word.text)).map_err(failed)?;
        if space.turned() != 0.0 {
            (object.rotate_counter_clockwise_degrees(space.turned())).map_err(failed)?;
        }
        let (x, baseline) = space.point_up(left, top + size * 0.718);
        (object.translate(PdfPoints::new(x as f32), PdfPoints::new(baseline as f32)))
            .map_err(failed)?;
        objects.push(object);
    }
    let mut page = document.pages().get(index as i32).map_err(failed)?;
    page.set_content_regeneration_strategy(PdfPageContentRegenerationStrategy::Manual);
    for object in objects {
        page.objects_mut().add_text_object(object).map_err(failed)?;
    }
    page.regenerate_content().map_err(failed)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Picture strips that only touch are read as one part, so that a line
    /// across two of them is read whole. Pictures apart stay apart.
    #[test]
    fn strips_that_touch_are_one_part() {
        let size = crate::layout::Size {
            width: 100.0,
            height: 100.0,
        };
        let strip = |top: f64| Rect {
            left: 0.0,
            top,
            width: 100.0,
            height: 25.0,
        };
        assert_eq!(
            parts_of(vec![strip(0.0), strip(25.0), strip(50.0)], size).len(),
            1
        );
        assert_eq!(parts_of(vec![strip(0.0), strip(60.0)], size).len(), 2);
        // A page of tiles, given out of order, is one part.
        let tile = |at: usize| Rect {
            left: (at % 40) as f64 * 2.5,
            top: (at / 40) as f64 * 2.5,
            width: 2.5,
            height: 2.5,
        };
        let tiles = (0..1600).map(|at| tile((at * 7) % 1600)).collect();
        assert_eq!(parts_of(tiles, size).len(), 1);
        // Two boxes joined can reach one that neither touched.
        let at = |left: f64, top: f64, width: f64, height: f64| Rect {
            left,
            top,
            width,
            height,
        };
        let parts = parts_of(
            vec![
                at(40.0, 40.0, 10.0, 10.0),
                at(0.0, 0.0, 10.0, 10.0),
                at(80.0, 80.0, 10.0, 10.0),
                at(5.0, 5.0, 80.0, 1.0),
                at(85.0, 5.0, 1.0, 80.0),
            ],
            size,
        );
        assert_eq!(parts.len(), 1, "{parts:?}");
    }

    /// **Tesseract's table is read on every platform**, though only a Mac
    /// in CI has an engine at all: a table Tesseract 5 wrote, with Windows
    /// line ends on one line and an empty word, which is left out.
    #[test]
    fn a_table_of_words_from_tesseract_is_read() {
        let table = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n\
            1\t1\t0\t0\t0\t0\t0\t0\t1000\t500\t-1\t\n\
            2\t1\t1\t0\t0\t0\t100\t50\t700\t60\t-1\t\n\
            3\t1\t1\t1\t0\t0\t100\t50\t700\t60\t-1\t\n\
            4\t1\t1\t1\t1\t0\t100\t50\t700\t60\t-1\t\r\n\
            5\t1\t1\t1\t1\t1\t100\t55\t300\t50\t96.5\tMoonowl\r\n\
            5\t1\t1\t1\t1\t2\t450\t52\t350\t55\t91.0\treads\n\
            5\t1\t1\t1\t1\t3\t820\t52\t10\t55\t0.0\t \n\
            5\t1\t1\t1\t1\t4\t840\t52\t100\t55\t12.0\t~/|;\n";
        let words = read_table(table, 1000.0, 500.0);
        let said: Vec<&str> = words.iter().map(|word| word.text.as_str()).collect();
        // The last word, which Tesseract was not sure of, is left out.
        assert_eq!(said, ["Moonowl", "reads"]);
        let at = words[1].at;
        assert!((at.left - 0.45).abs() < 1e-9 && (at.width - 0.35).abs() < 1e-9);
        // The line's top and height, not the word's own.
        assert!((at.top - 0.1).abs() < 1e-9 && (at.height - 0.12).abs() < 1e-9);
    }

    /// Tesseract is asked for the languages the system is set to, by its own
    /// names for them, and for English, and only for those installed.
    #[test]
    fn tesseract_is_asked_for_the_readers_languages() {
        let owned = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        let installed = owned(&["chi_tra", "deu", "eng", "fra", "nor", "osd"]);
        for (locales, asked) in [
            (&["de_DE.UTF-8"][..], "deu+eng"),
            (&["en_US.UTF-8", "de_DE.UTF-8"], "eng+deu"),
            (&["fr-CH", "de-CH", "fr"], "fra+deu+eng"),
            (&["nb_NO"], "nor+eng"),
            (&["zh-Hant-TW"], "chi_tra+eng"),
            // Not installed, no language at all, and no locale.
            (&["pl_PL.UTF-8"], "eng"),
            (&["C.UTF-8", "POSIX", ""], "eng"),
            (&[], "eng"),
        ] {
            let found = languages_for(&owned(locales), &installed);
            assert_eq!(found.as_deref(), Some(asked), "{locales:?}");
        }
        assert_eq!(languages_for(&owned(&["de_DE"]), &[]), None);
        assert_eq!(tesseract_language("zh_CN.UTF-8"), Some("chi_sim"));
        assert_eq!(tesseract_language("sr_RS@latin"), Some("srp_latn"));
    }

    /// Windows' answer is read in any language, with a word given its
    /// whole line's top and height, and a line it cannot read left out.
    #[test]
    fn windows_answer_is_read() {
        let answer = "0\t100\t50\t300\t40\tMoonowl\r\n\
            0\t450\t60\t350\t50\tliest\n\
            1\t100\t200\t200\t40\tÜber Grün\n\
            not a word\n";
        let words = read_windows(answer, 1000.0, 500.0);
        let said: Vec<&str> = words.iter().map(|word| word.text.as_str()).collect();
        assert_eq!(said, ["Moonowl", "liest", "Über Grün"]);
        let at = words[1].at;
        assert!((at.left - 0.45).abs() < 1e-9 && (at.width - 0.35).abs() < 1e-9);
        assert!((at.top - 0.1).abs() < 1e-9 && (at.height - 0.12).abs() < 1e-9);
        assert!((words[2].at.top - 0.4).abs() < 1e-9);
    }

    /// A recognised word shifted down by half a line still lies over the
    /// letters it was read from, though it misses every letter's middle.
    #[test]
    fn a_word_read_a_little_off_its_letters_is_over_them() {
        let cell = |left: f32| crate::render::Cell {
            left,
            top: 100.0,
            width: 10.0,
            height: 20.0,
        };
        let text = [cell(100.0), cell(110.0), cell(120.0)];
        let size = crate::layout::Size {
            width: 1000.0,
            height: 1000.0,
        };
        let word = |left: f64, top: f64| Word {
            text: "Owl".into(),
            at: Rect {
                left,
                top,
                width: 0.03,
                height: 0.02,
            },
        };
        assert!(over_text(&word(0.1, 0.111), &text, size), "shifted");
        assert!(!over_text(&word(0.1, 0.13), &text, size), "the line below");
        assert!(!over_text(&word(0.2, 0.1), &text, size), "beside it");
    }

    /// **A system font goes into the document once**, cut down to the
    /// letters of every page's words, however many pages use it.
    #[test]
    fn a_font_two_pages_use_is_chosen_once() {
        if crate::sign::font_for("Ωμέγα αβ").is_none() {
            eprintln!("no font here sets Greek");
            return;
        }
        let word = |text: &str| Word {
            text: text.into(),
            at: crate::render::Rect {
                left: 0.1,
                top: 0.1,
                width: 0.2,
                height: 0.03,
            },
        };
        let found = [
            (0, vec![word("Moonowl"), word("Ωμέγα")]),
            (1, vec![word("αβ")]),
        ];
        let (chosen, fonts) = fonts_for(&found);
        assert_eq!(fonts.len(), 1);
        let at = fonts[0].0;
        assert_eq!(
            chosen,
            [vec![Some(None), Some(Some(at))], vec![Some(Some(at))]]
        );
        let face = ttf_parser::Face::parse(&fonts[0].1, 0).unwrap();
        assert!("Ωμέγααβ ".chars().all(|c| face.glyph_index(c).is_some()));
    }

    /// **Two words that no one font sets are both kept**, each in a font of
    /// its own. Which letters the system fonts have differs from computer
    /// to computer, so the words are chosen from those this one has.
    #[test]
    fn words_no_one_font_sets_are_each_set_in_their_own() {
        use crate::sign::font_for;
        let letters = ["Iași", "日本", "₹", "ᚠ", "ئ", "Ωμέγα", "ꙮ"];
        let pair = (letters.iter())
            .flat_map(|a| letters.iter().map(move |b| (*a, *b)))
            .find(|(a, b)| {
                font_for(a).is_some()
                    && font_for(b).is_some()
                    && font_for(&format!("{a}{b}")).is_none()
            });
        let Some((a, b)) = pair else {
            eprintln!("every font here sets all of these letters, or none does");
            return;
        };
        let dir = std::env::temp_dir().join(format!("moonowl-ocr-fonts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("scan.pdf").to_string_lossy().into_owned();
        std::fs::copy(crate::fixture::scanned_pdf(), &path).unwrap();
        let word = |text: &str, left: f64| Word {
            text: text.into(),
            at: crate::render::Rect {
                left,
                top: 0.1,
                width: 0.2,
                height: 0.03,
            },
        };
        let found = vec![(0, vec![word("Moonowl", 0.1), word(a, 0.4), word(b, 0.7)])];
        write(&path, crate::render::stamp_of(&path), &found, &path, false).expect("written");
        let document = crate::render::open(&path).unwrap();
        let text = document.text_of(0);
        let text: String = text.chars.iter().collect();
        for word in ["Moonowl", a, b] {
            assert!(text.contains(word), "{word} is in {text:?}");
        }
    }
}
