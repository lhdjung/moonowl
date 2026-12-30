//! Text recognised on a scanned page and written into it. See `ocr.rs`.

use moonowl::app::Choosing;
use moonowl::emit::{Event, News};
use moonowl::fixture;
use moonowl::harness::Reader;
use moonowl::layout::View;
use moonowl::ocr;
use moonowl::render::{self, PageSource};
use std::sync::atomic::{AtomicUsize, Ordering};

const PLAIN: View = View {
    rotation: 0,
    crop: None,
};

/// A copy of the scanned fixture in a directory of this test's own.
fn scan_in(name: &str) -> String {
    let dir = std::env::temp_dir().join(format!("moonowl-ocr-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a directory to write in");
    let path = dir.join("scan.pdf");
    std::fs::copy(fixture::scanned_pdf(), &path).expect("a copy of the fixture");
    path.to_string_lossy().into_owned()
}

fn text(document: &dyn PageSource, index: usize) -> String {
    document.text_of(index).chars.into_iter().collect()
}

/// Whether this machine can recognise text: Vision on macOS, Windows' own
/// text recognition where it reads one of the user's languages, and
/// Tesseract where it is installed.
fn can_recognise() -> bool {
    cfg!(target_os = "macos") || windows_reads() || has_tesseract()
}

/// Whether Windows' own text recognition reads one of the user's
/// languages. Never on another system.
fn windows_reads() -> bool {
    cfg!(windows)
        && std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "$null = [Windows.Media.Ocr.OcrEngine, Windows.Foundation, ContentType = WindowsRuntime]; \
                 if ($null -eq [Windows.Media.Ocr.OcrEngine]::TryCreateFromUserProfileLanguages()) { exit 3 }",
            ])
            .output()
            .is_ok_and(|out| out.status.success())
}

/// Whether Tesseract is installed. Where `MOONOWL_NEEDS_TESSERACT` is set,
/// as it is on Linux in CI, a machine without it fails the test instead of
/// skipping it.
fn has_tesseract() -> bool {
    let found = std::process::Command::new(moonowl::ocr::tesseract_program())
        .arg("--version")
        .output()
        .is_ok();
    assert!(
        found || std::env::var_os("MOONOWL_NEEDS_TESSERACT").is_none(),
        "no tesseract, and MOONOWL_NEEDS_TESSERACT is set"
    );
    found
}

/// The scans are recognised, the one with a line stamped on it too, and the
/// page of text is not.
#[test]
fn only_the_scanned_pages_are_recognised() {
    if !can_recognise() {
        return;
    }
    let document = render::open(&fixture::scanned_pdf()).unwrap();
    let found = ocr::recognise(&*document, &Default::default())
        .expect("recognised")
        .pages;
    let pages: Vec<usize> = found.iter().map(|(page, _)| *page).collect();
    assert_eq!(
        pages,
        [0, 2, 3, 4, 5],
        "the picture drawn through a form too"
    );
    // On the page of text, only the figure is read: its words, where the
    // figure is, and not the page's own line again.
    let figure = &found[3].1;
    let said: Vec<&str> = figure.iter().map(|word| word.text.as_str()).collect();
    assert_eq!(said.join(" "), fixture::SCANNED.join(" "));
    for word in figure {
        let (x, y) = (word.at.left * 612.0, word.at.top * 792.0);
        assert!(
            (153.0..459.0).contains(&x) && (336.0..732.0).contains(&y),
            "{} at {x}, {y} is in the figure",
            word.text
        );
    }
    // The page drawn through a form is read only where its figure is.
    let included = &found[4].1;
    assert!(!included.is_empty());
    for word in included {
        let (x, y) = (word.at.left * 612.0, word.at.top * 792.0);
        assert!(
            (183.0..429.0).contains(&x) && (348.0..665.0).contains(&y),
            "{} at {x}, {y} is in the figure",
            word.text
        );
    }
    let stamped: Vec<&str> = found[1].1.iter().map(|word| word.text.as_str()).collect();
    assert!(
        stamped.join(" ").contains(fixture::SCANNED[0]),
        "{stamped:?}"
    );
    // The stamp is text already, and is not recognised a second time.
    assert!(!stamped.contains(&"archive"), "{stamped:?}");
    let words: Vec<&str> = found[0].1.iter().map(|word| word.text.as_str()).collect();
    assert_eq!(words.join(" "), fixture::SCANNED.join(" "));
    // "Moonowl" is set at 28pt from 72pt in and 112pt down a 612 by 792 page.
    let first = &found[0].1[0].at;
    assert!((first.left * 612.0 - 72.0).abs() < 6.0, "{first:?}");
    assert!(
        (first.top + first.height) * 792.0 > 112.0 - 4.0,
        "{first:?}"
    );
    assert!(first.top * 792.0 < 112.0 - 14.0, "{first:?}");
}

#[test]
fn tesseract_finds_the_same_words() {
    if !has_tesseract() {
        return;
    }
    let document = render::open(&fixture::scanned_pdf()).unwrap();
    let drawn = document.render_owned(0, 1224, 1584, PLAIN).unwrap();
    let grey: Vec<u8> = drawn
        .bgra
        .as_chunks::<4>()
        .0
        .iter()
        .map(|pixel| pixel[1])
        .collect();
    let words = ocr::tesseract(&grey, 1224, 1584, 144.0, &Default::default()).expect("read");
    let words: Vec<&str> = words.iter().map(|word| word.text.as_str()).collect();
    assert_eq!(words.join(" "), fixture::SCANNED.join(" "));
}

/// A Tesseract that never answers is given up on, so the thread recognising
/// the pages, and every write waiting on it, is not held for ever.
#[cfg(unix)]
#[test]
fn a_tesseract_that_does_not_answer_is_given_up_on() {
    let dir = std::env::temp_dir().join(format!("moonowl-tesseract-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // Grey noise, whose picture is larger than a pipe holds, so that one
    // Tesseract never reads all of it.
    let mut state = 0x2545_f491_u32;
    let noise: Vec<u8> = (0..512 * 512)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as u8
        })
        .collect();
    for (name, script) in [
        ("reads", "#!/bin/sh\ncat > /dev/null\nsleep 30\n"),
        ("does-not-read", "#!/bin/sh\nsleep 30\n"),
    ] {
        let program = dir.join(name).join("tesseract");
        std::fs::create_dir_all(program.parent().unwrap()).unwrap();
        write_script(&program, script);
        let began = std::time::Instant::now();
        let answer = ocr::tesseract_at(
            program.to_str().unwrap(),
            std::time::Duration::from_millis(300),
            None,
            &noise,
            512,
            512,
            72.0,
            &Default::default(),
        );
        assert_eq!(
            answer,
            Err("Tesseract did not answer in time.".into()),
            "{name}"
        );
        assert!(
            began.elapsed().as_secs() < 5,
            "{name}: gave up after {:?}",
            began.elapsed()
        );
        // Stopped by the reader, it is not waited for either.
        let began = std::time::Instant::now();
        let stop = std::sync::atomic::AtomicBool::new(true);
        let answer = ocr::tesseract_at(
            program.to_str().unwrap(),
            std::time::Duration::from_secs(30),
            None,
            &noise,
            512,
            512,
            72.0,
            &stop,
        );
        assert_eq!(answer, Err(ocr::STOPPED.into()), "{name}");
        assert!(
            began.elapsed().as_secs() < 5,
            "{name}: {:?}",
            began.elapsed()
        );
    }
}

/// The words go into the page as text that is not drawn: the page looks as
/// it did, and its text is the words.
#[test]
fn recognised_words_are_written_into_the_page_unseen() {
    if !can_recognise() {
        return;
    }
    let path = scan_in("written");
    let before = render::open(&path).unwrap();
    let found = ocr::recognise(&*before, &Default::default()).unwrap().pages;
    let pixels =
        |document: &dyn PageSource| document.render_owned(0, 306, 396, PLAIN).unwrap().bgra;
    let looked = pixels(&*before);
    before.release();
    let copy = path.replace("scan.pdf", "scan-searchable.pdf");
    ocr::write(&path, render::stamp_of(&path), &found, &copy, false).expect("written");
    let after = render::open(&copy).unwrap();
    let read = text(&*after, 0);
    for line in fixture::SCANNED {
        assert!(read.contains(line), "{read:?}");
    }
    assert_eq!(text(&*after, 1), "This page has text.");
    // "M" covers the M in the picture, which is 28pt type 72pt in, with
    // its top at 92pt down and its foot on the baseline at 112pt, and
    // pdfium's box for a character reaches below the baseline.
    let m = after.text_of(0).boxes[0];
    assert!((m.left - 72.0).abs() < 4.0, "{m:?}");
    assert!(m.top < 94.0 && m.top > 82.0, "{m:?}");
    assert!(
        m.top + m.height > 112.0 && m.top + m.height < 122.0,
        "{m:?}"
    );
    assert!(*pixels(&*after) == *looked, "the page looks as it did");
}

/// "Recognise text…" asks where to save the copy, and the file dialog is
/// answered.
fn recognise_into(reader: &mut Reader, copy: &str) {
    ask_to_recognise(reader);
    name_copy(reader, copy);
}

/// "Recognise text…", up to the file dialog it opens.
fn ask_to_recognise(reader: &mut Reader) {
    reader.click(".chip.title");
    reader.click("[data-item=recognise]");
    reader.settle();
    assert!(reader
        .dialogs()
        .iter()
        .any(|(choosing, _)| *choosing == Choosing::SaveRecognised));
}

/// The answer to that dialog.
fn name_copy(reader: &mut Reader, copy: &str) {
    reader.deliver(News {
        event: Event::Chosen(Choosing::SaveRecognised, vec![copy.to_string()]),
        target: None,
    });
}

/// The text is recognised into a copy, which the notice offers to open.
/// The document itself is left as it was.
#[test]
fn recognise_text_from_the_document_menu_into_a_copy() {
    if !can_recognise() {
        return;
    }
    let path = scan_in("menu");
    let copy = path.replace("scan.pdf", "scan-searchable.pdf");
    let mut reader = Reader::open(&path);
    recognise_into(&mut reader, &copy);
    reader.settle();
    // The notice ends in its Open button.
    assert_eq!(
        reader.state().notice,
        "Saved scan-searchable.pdf, with the text of 5 pages recognised.Open"
    );
    assert!(text(&*render::open(&copy).unwrap(), 0).contains("scanned pages"));
    assert_eq!(text(&*render::open(&path).unwrap(), 0), "");
}

/// A document whose pages are all text, with no pictures, has nothing to
/// recognise, and the reader is told so before a copy is given a name.
#[test]
fn a_document_of_text_has_nothing_to_recognise() {
    let mut reader = Reader::open(&fixture::references_pdf());
    reader.click(".chip.title");
    reader.click("[data-item=recognise]");
    reader.settle();
    assert_eq!(
        reader.state().notice,
        "This document has no scanned pages, so its text can already be searched."
    );
    assert!(reader.dialogs().is_empty());
}

/// The search for a scanned page goes through every page of a document of
/// text, so it can be stopped as the recognition can, and a mark refused
/// meanwhile says so. Closing asks nothing, since there is nothing to lose.
#[test]
fn the_search_for_a_scanned_page_can_be_stopped() {
    let mut reader = Reader::open(&fixture::references_pdf());
    let document = render::open(&fixture::references_pdf()).unwrap();
    assert_eq!(
        ocr::has_scans(&*document, &true.into()),
        Err(ocr::STOPPED.into())
    );
    reader.while_answering(|reader| {
        reader.click(".chip.title");
        reader.click("[data-item=recognise]");
        assert_eq!(reader.state().notice, "Looking for scanned pages\u{2026}");
        reader.box_page(1, (0.2, 0.4), (0.6, 0.7));
        reader.click(".markup-swatch");
        assert_eq!(
            reader.state().notice,
            "Still looking for scanned pages. Try again when it is done, or stop it in the \
             Document menu."
        );
        reader.click(".chip.title");
        assert_eq!(
            reader.text_all("[data-item=recognise] .menu-label"),
            ["Stop recognising text"]
        );
        reader.click("[data-item=recognise]");
        assert_eq!(reader.state().notice, "Stopping\u{2026}");
    });
    assert!(reader.dialogs().is_empty());
}

/// A stop that comes when the thread has its answer already is a stop too: no
/// name is asked for, and no copy is saved.
#[test]
fn a_stop_after_the_last_page_counts() {
    let path = scan_in("late-stop");
    let copy = path.replace("scan.pdf", "scan-searchable.pdf");
    let mut reader = Reader::open(&path);
    let stop = |reader: &mut Reader| {
        reader.click(".chip.title");
        reader.click("[data-item=recognise]");
        assert_eq!(reader.state().notice, "Stopping\u{2026}");
    };
    reader.while_answering(|reader| {
        reader.click(".chip.title");
        reader.click("[data-item=recognise]");
        stop(reader);
    });
    assert!(reader.dialogs().is_empty());
    assert_eq!(reader.state().notice, ocr::STOPPED);
    if !can_recognise() {
        return;
    }
    ask_to_recognise(&mut reader);
    reader.while_writing(|reader| {
        name_copy(reader, &copy);
        stop(reader);
    });
    assert_eq!(reader.state().notice, ocr::STOPPED);
    assert!(!std::path::Path::new(&copy).exists());
}

/// A blank page in a document of text is no scan, while a page with only a
/// line drawn on it is looked at.
#[test]
fn a_blank_page_is_not_a_scan() {
    let words = "BT /F1 12 Tf 72 700 Td (Some words on this page.) Tj ET";
    for (name, stream, scans) in [("blank", "", 0), ("hairline", "72 72 200 0.2 re f", 1)] {
        let document = render::open(&fixture::drawn_pdf(name, &[words, stream])).unwrap();
        let read = |_: &[u8], _, _, _, _: &_| Ok(Vec::new());
        let found = ocr::recognise_with(&*document, &Default::default(), read).unwrap();
        assert_eq!(found.pages.len(), scans, "{name}");
    }
}

/// A certified document is signed, and a copy with text written into its
/// pages would break the signature, so none is offered.
#[test]
fn a_certified_document_is_not_recognised() {
    let mut reader = Reader::open(&fixture::certified_pdf(1));
    reader.click(".chip.title");
    reader.click("[data-item=recognise]");
    assert!(
        reader.state().notice.starts_with("This document is signed"),
        "{}",
        reader.state().notice
    );
    assert!(reader.dialogs().is_empty());
}

/// A mark made while the pages are being recognised is refused. Writing it
/// would let go of the document under the thread reading it, and every page
/// recognised so far would be lost.
#[test]
fn a_mark_waits_while_text_is_recognised() {
    if !can_recognise() {
        return;
    }
    let path = scan_in("marked");
    let copy = path.replace("scan.pdf", "scan-searchable.pdf");
    let mut reader = Reader::open(&path);
    ask_to_recognise(&mut reader);
    reader.while_writing(|reader| {
        name_copy(reader, &copy);
        reader.box_page(1, (0.2, 0.4), (0.6, 0.7));
        reader.click(".markup-swatch");
        assert_eq!(
            reader.state().notice,
            "Still recognising text. Try again when it is done, or stop it in the Document menu."
        );
    });
    assert!(text(&*render::open(&copy).unwrap(), 0).contains("scanned pages"));
    assert!(render::open(&path).unwrap().markup().is_empty());
}

/// **The notice says how far the recognition has got, for as long as it
/// takes**, and the one that offers the copy stays until the reader does
/// something, since nobody may be looking when a long scan is done.
#[test]
fn the_notices_of_a_long_recognition_stay() {
    if !can_recognise() {
        return;
    }
    let path = scan_in("notices");
    let copy = path.replace("scan.pdf", "scan-searchable.pdf");
    let mut reader = Reader::open(&path);
    ask_to_recognise(&mut reader);
    reader.while_writing(|reader| {
        name_copy(reader, &copy);
        let page = "Recognising text on page 6 of 6\u{2026}";
        assert_eq!(reader.state().notice, page);
        reader.later(30.0);
        assert_eq!(reader.state().notice, page);
    });
    let saved = "Saved scan-searchable.pdf, with the text of 5 pages recognised.Open";
    assert_eq!(reader.state().notice, saved);
    // It has its time first, and then goes with the next thing done.
    reader.press("ArrowDown");
    assert_eq!(reader.state().notice, saved);
    reader.later(30.0);
    assert_eq!(reader.state().notice, saved);
    reader.press("ArrowDown");
    assert_eq!(reader.state().notice, "");
}

/// **A document whose text is being recognised is put down only once the
/// reader agrees**, since the copy goes with it. Then nothing more is said
/// about it in the document that takes its place.
#[test]
fn a_document_being_recognised_is_asked_about_before_it_goes() {
    if !can_recognise() {
        return;
    }
    let path = scan_in("asked");
    let copy = path.replace("scan.pdf", "scan-searchable.pdf");
    let (_, other) = fixture::compared_pdfs();
    let mut reader = Reader::open(&path);
    ask_to_recognise(&mut reader);
    reader.while_answering(|reader| {
        name_copy(reader, &copy);
        reader.hand_over(&other);
        assert_eq!(reader.text_all(".ask-go"), ["Stop recognising text"]);
        reader.press("Escape");
        assert_eq!(reader.state().pages, 6, "the scan stays open");
        reader.hand_over(&other);
        reader.click(".ask-go");
        assert_eq!(reader.state().pages, 2);
        reader.click(".chip.title");
        assert_eq!(
            reader.text_all("[data-item='recognise'] .menu-label"),
            ["Recognise text\u{2026}"]
        );
    });
    assert_eq!(reader.state().notice, "");
    assert!(!std::path::Path::new(&copy).exists());
}

/// A palette saved while text is being recognised lands first, and the
/// recognised text is still waited for.
#[test]
fn a_palette_saved_meanwhile_does_not_lose_the_text() {
    if !can_recognise() {
        return;
    }
    let path = scan_in("palette");
    let copy = path.replace("scan.pdf", "scan-searchable.pdf");
    let mut reader = Reader::open(&path);
    reader.box_page(1, (0.2, 0.4), (0.6, 0.7));
    reader.click(".markup-more");
    reader.click(".colours-window .pane-actions .chip.action");
    reader.send(Event::Chosen(Choosing::SaveRecognised, vec![copy.clone()]));
    (reader.harness).click(".colours-window .chip.action.primary");
    reader.settle();
    assert_eq!(
        reader.state().notice,
        "Saved scan-searchable.pdf, with the text of 5 pages recognised.Open"
    );
    assert!(std::path::Path::new(&copy).exists());
}

/// Words found on a document that changes on disk before the copy is
/// written are not written, since its pages may now be other pages, and the
/// reader is told why.
#[test]
fn a_new_draft_while_text_is_recognised_saves_no_copy() {
    if !can_recognise() {
        return;
    }
    let path = scan_in("redrafted");
    let copy = path.replace("scan.pdf", "scan-searchable.pdf");
    let mut reader = Reader::open(&path);
    ask_to_recognise(&mut reader);
    reader.while_writing(|reader| {
        name_copy(reader, &copy);
        // The words are found, and wait to be written.
        reader.settle();
        fixture::draft(std::path::Path::new(&path), 2);
        reader.document_changed(&path);
    });
    assert!(!std::path::Path::new(&copy).exists());
    let notice = reader.state().notice;
    assert!(
        notice.starts_with("The document changed on disk while its text was being recognised"),
        "{notice}"
    );
}

/// A recognised letter that no font on the computer has costs only its own
/// word. The words are never drawn, so leaving one out changes nothing that
/// is seen.
#[test]
fn a_letter_no_font_has_leaves_out_only_its_word() {
    let path = scan_in("unsettable");
    let word = |text: &str, left: f64| ocr::Word {
        text: text.into(),
        at: render::Rect {
            left,
            top: 0.1,
            width: 0.2,
            height: 0.03,
        },
    };
    // U+E000 is in the private use area, which no shipped font draws.
    let found = vec![(0, vec![word("Moonowl", 0.1), word("\u{e000}", 0.4)])];
    ocr::write(&path, render::stamp_of(&path), &found, &path, false).expect("written");
    assert_eq!(text(&*render::open(&path).unwrap(), 0).trim(), "Moonowl");
    // The copy is compacted like any new file, into object streams.
    let bytes = std::fs::read(&path).unwrap();
    assert!(bytes.windows(7).any(|w| w == b"/ObjStm"));
}

/// **A copy with recognised words drops Adobe's usage rights**, since it is
/// written whole and their signature would not hold in it.
#[test]
fn a_recognised_copy_drops_usage_rights() {
    let dir = std::env::temp_dir().join(format!("moonowl-ocr-{}-rights", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = moonowl::fixture::usage_rights_pdf();
    let copy = dir.join("recognised.pdf").to_string_lossy().into_owned();
    let word = ocr::Word {
        text: "Moonowl".into(),
        at: render::Rect {
            left: 0.1,
            top: 0.8,
            width: 0.2,
            height: 0.03,
        },
    };
    ocr::write(
        &path,
        render::stamp_of(&path),
        &[(0, vec![word])],
        &copy,
        false,
    )
    .expect("written");
    let bytes = std::fs::read(&copy).unwrap();
    // Read through lopdf, since the catalog can be packed into a
    // compressed object stream, where its bytes do not show.
    let read = lopdf::Document::load_mem(&bytes).expect("lopdf reads the copy");
    let catalog = read.catalog().expect("a catalog");
    assert!(
        catalog.get(b"Perms").is_err(),
        "the usage rights are still in"
    );
    assert!(text(&*render::open(&copy).unwrap(), 0).contains("Moonowl"));
}

/// **pdfium draws the page for recognising straight into grey**, a quarter
/// the size of the colour page, and it is the grey of the colour page. The
/// width is not a multiple of four, so pdfium pads its rows.
#[test]
fn a_page_is_drawn_for_recognising_in_grey() {
    let document = render::open(&fixture::scanned_pdf()).expect("opens");
    let (width, height) = (301, 389);
    let grey = document
        .grey_aside(0, width, height, None)
        .expect("drawn in grey");
    assert_eq!(grey.len(), (width * height) as usize);
    assert!(grey.iter().any(|&pixel| pixel < 100), "the scan has ink");
    let colour = document
        .render_aside(0, width, height, PLAIN)
        .expect("drawn in colour");
    let luma = (colour.bgra.as_chunks::<4>().0.iter())
        .map(|[b, g, r, _]| ((*r as u32 * 299 + *g as u32 * 587 + *b as u32 * 114) / 1000) as u8);
    let off = grey
        .iter()
        .zip(luma)
        .filter(|(grey, luma)| grey.abs_diff(*luma) > 8)
        .count();
    assert!(
        off * 100 < grey.len(),
        "{off} of {} pixels differ",
        grey.len()
    );
}

/// A signed document is refused as a certified one is: text written into
/// its pages would break the signature.
#[test]
fn a_signed_document_is_not_recognised() {
    let mut reader = Reader::open(&fixture::signed_pdf());
    reader.click(".chip.title");
    reader.click("[data-item=recognise]");
    assert!(
        reader.state().notice.starts_with("This document is signed"),
        "{}",
        reader.state().notice
    );
    assert!(reader.dialogs().is_empty());
}

/// **Words written into a turned page land where they were found** on the
/// page as it is drawn, though the page's box is turned and does not begin
/// at 0,0. Each of the three turns maps a point its own way.
#[test]
fn recognised_words_land_on_a_turned_page_where_they_were_found() {
    for turn in [90, 180, 270] {
        let dir =
            std::env::temp_dir().join(format!("moonowl-ocr-{}-turned-{turn}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("turned.pdf").to_string_lossy().into_owned();
        std::fs::copy(fixture::turned_pdf(turn), &path).unwrap();
        let at = render::Rect {
            left: 0.2,
            top: 0.6,
            width: 0.3,
            height: 0.05,
        };
        let found = vec![(
            0,
            vec![ocr::Word {
                text: "Owl".into(),
                at,
            }],
        )];
        ocr::write(&path, render::stamp_of(&path), &found, &path, false).expect("written");
        let document = render::open(&path).unwrap();
        let size = document.size_of(0);
        assert_eq!(
            size.width > size.height,
            turn != 180,
            "{turn}: the page is drawn turned"
        );
        let text = document.text_of(0);
        let start = (text.chars.windows(3))
            .position(|word| word == ['O', 'w', 'l'])
            .expect("the word is in the page");
        let (first, last) = (text.boxes[start], text.boxes[start + 2]);
        let (left, right) = (f64::from(first.left), f64::from(last.left + last.width));
        let middle = f64::from(first.top + first.height / 2.0);
        assert!(
            (left / size.width - at.left).abs() < 0.02,
            "{turn}: {left} on {size:?}"
        );
        assert!(
            (right / size.width - (at.left + at.width)).abs() < 0.03,
            "{turn}: {right} on {size:?}"
        );
        assert!(
            (at.top..at.top + at.height).contains(&(middle / size.height)),
            "{turn}: {middle} on {size:?}"
        );
    }
}

/// A document caught halfway through being written since its words were
/// found gives no copy: pdfium would repair the half it was handed without
/// a word.
#[test]
fn no_copy_is_written_from_a_document_half_written() {
    let path = scan_in("half");
    let read = render::stamp_of(&path);
    let bytes = std::fs::read(&path).unwrap();
    std::fs::write(&path, &bytes[..bytes.len() / 2]).unwrap();
    let copy = path.replace("scan.pdf", "scan-searchable.pdf");
    let word = ocr::Word {
        text: "Owl".into(),
        at: render::Rect {
            left: 0.1,
            top: 0.1,
            width: 0.1,
            height: 0.02,
        },
    };
    assert_eq!(
        ocr::write(&path, read, &[(0, vec![word])], &copy, false),
        Err(
            "The document changed on disk while its text was being recognised, \
             so no copy was saved. Try again."
                .into()
        )
    );
    assert!(!std::path::Path::new(&copy).exists());
}

/// While a change is written into the document, no file is asked for, and
/// the reader is told why.
#[test]
fn recognise_text_during_a_write_asks_for_no_file() {
    let path = scan_in("during-write");
    let mut reader = Reader::open(&path);
    reader.while_writing(|reader| {
        reader.box_page(1, (0.2, 0.4), (0.6, 0.7));
        reader.click(".markup-swatch");
        reader.click(".chip.title");
        reader.click("[data-item=recognise]");
        assert!(!reader
            .dialogs()
            .iter()
            .any(|(choosing, _)| *choosing == Choosing::SaveRecognised));
        assert_eq!(
            reader.state().notice,
            "Still writing the last change into the document. Try again in a moment."
        );
    });
}

/// A page drawn through a form at four fifths of its size, as `\includepdf`
/// draws a page, is pictured only where its figure is, not where its type
/// is.
#[test]
fn a_figure_inside_a_form_is_pictured_where_it_is() {
    let document = render::open(&fixture::scanned_pdf()).unwrap();
    let pictures = document.pictures_aside(5);
    assert_eq!(pictures.len(), 1, "{pictures:?}");
    let (at, area) = pictures[0];
    let near = |one: f64, other: f64| (one - other).abs() < 0.5;
    assert!(
        near(at.left, 183.6) && near(at.top, 348.0) && near(at.width, 244.8),
        "{at:?}"
    );
    assert!(
        near(at.height, 316.8) && (area - 244.8 * 316.8).abs() < 1.0,
        "{at:?}"
    );
}

/// A page the engine fails on is counted and left out, and the other pages
/// are still read, in order. Pages are read on several threads, so which
/// page the engine is asked about first is not known.
#[test]
fn a_page_the_engine_fails_on_is_counted_and_the_rest_are_read() {
    let document = render::open(&fixture::scanned_pdf()).unwrap();
    let calls = AtomicUsize::new(0);
    let found = ocr::recognise_with(&*document, &Default::default(), |_, _, _, _, _| match calls
        .fetch_add(1, Ordering::Relaxed)
    {
        0 => Err("Tesseract did not answer in time.".into()),
        _ => Ok(Vec::new()),
    })
    .expect("the other pages are kept");
    assert_eq!(found.failed, 1);
    let pages: Vec<usize> = found.pages.iter().map(|(page, _)| *page).collect();
    assert_eq!(pages.len(), 4);
    assert!(pages.is_sorted(), "{pages:?}");
    // When every page fails, the reason is said instead of a count.
    let found = ocr::recognise_with(&*document, &Default::default(), |_, _, _, _, _| {
        Err("Tesseract did not answer in time.".into())
    });
    assert_eq!(found.unwrap_err(), "Tesseract did not answer in time.");
}

/// **An engine found missing is said, even after a page failed another
/// way**, rather than passing the pages not read as read.
#[test]
fn a_missing_engine_is_said_after_another_failure() {
    let document = render::open(&fixture::scanned_pdf()).unwrap();
    let calls = AtomicUsize::new(0);
    let found = ocr::recognise_with(&*document, &Default::default(), |_, _, _, _, _| match calls
        .fetch_add(1, Ordering::Relaxed)
    {
        0 => Err("Tesseract did not answer in time.".into()),
        _ => Err(ocr::NO_ENGINE.into()),
    });
    assert_eq!(
        found.map(|found| found.pages.len()),
        Err(ocr::NO_ENGINE.into())
    );
}

/// A stop while the engine reads the last page saves no copy, whether the
/// engine is stopped (Tesseract) or finishes its page (Vision).
#[test]
fn a_stop_during_the_last_page_saves_no_copy() {
    let document = render::open(&fixture::scanned_pdf()).unwrap();
    let calls = AtomicUsize::new(0);
    ocr::recognise_with(&*document, &Default::default(), |_, _, _, _, _| {
        calls.fetch_add(1, Ordering::Relaxed);
        Ok(Vec::new())
    })
    .unwrap();
    let last = calls.load(Ordering::Relaxed);
    for stopped in [true, false] {
        let stop = std::sync::atomic::AtomicBool::new(false);
        let seen = AtomicUsize::new(0);
        let found = ocr::recognise_with(&*document, &stop, |_, _, _, _, stop| {
            if seen.fetch_add(1, Ordering::Relaxed) + 1 < last {
                return Ok(Vec::new());
            }
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
            match stopped {
                true => Err(ocr::STOPPED.into()),
                false => Ok(Vec::new()),
            }
        });
        assert_eq!(found.unwrap_err(), ocr::STOPPED, "stopped: {stopped}");
    }
}

/// The languages named are what Tesseract is run with.
#[cfg(unix)]
#[test]
fn tesseract_is_run_with_the_languages_named() {
    let dir = std::env::temp_dir().join(format!("moonowl-tesseract-langs-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let program = dir.join("tesseract");
    let asked = dir.join("asked");
    let script = format!(
        "#!/bin/sh\ncat > /dev/null\necho \"$@\" > '{}'\n",
        asked.display()
    );
    write_script(&program, &script);
    for (languages, with) in [
        (Some("deu+eng"), "stdin stdout -l deu+eng tsv\n"),
        (None, "stdin stdout tsv\n"),
    ] {
        let words = ocr::tesseract_at(
            program.to_str().unwrap(),
            std::time::Duration::from_secs(30),
            languages,
            &[0; 64],
            8,
            8,
            72.0,
            &Default::default(),
        );
        assert_eq!(words, Ok(Vec::new()));
        assert_eq!(std::fs::read_to_string(&asked).unwrap(), with);
    }
}

/// A Tesseract that is a script ends with the program it started when it
/// is given up on. It is stopped once the script has written down its
/// child, rather than after a time that a busy machine might overrun.
#[cfg(unix)]
#[test]
fn a_tesseract_given_up_on_ends_what_it_started() {
    let dir = std::env::temp_dir().join(format!("moonowl-tesseract-group-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let started = dir.join("started");
    let _ = std::fs::remove_file(&started);
    let program = dir.join("tesseract");
    // Written under another name and moved into place, so that the file is
    // never read half written.
    let script = format!(
        "#!/bin/sh\nsleep 30 &\necho $! > '{0}.new'\nmv '{0}.new' '{0}'\nwait\n",
        started.display()
    );
    write_script(&program, &script);
    let stop = std::sync::atomic::AtomicBool::new(false);
    let answer = std::thread::scope(|scope| {
        let asking = scope.spawn(|| {
            ocr::tesseract_at(
                program.to_str().unwrap(),
                std::time::Duration::from_secs(60),
                None,
                &[0; 64],
                8,
                8,
                72.0,
                &stop,
            )
        });
        let began = std::time::Instant::now();
        while !started.exists() && began.elapsed().as_secs() < 30 {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        stop.store(true, Ordering::SeqCst);
        asking.join().unwrap()
    });
    assert_eq!(answer, Err(ocr::STOPPED.into()));
    let pid = std::fs::read_to_string(&started).unwrap();
    // Running, and not a zombie: an ended process stays one where nothing
    // reaps orphans, as in a container without an init.
    let alive = || {
        let state = std::process::Command::new("ps")
            .args(["-o", "stat=", "-p", pid.trim()])
            .output()
            .unwrap()
            .stdout;
        let state = String::from_utf8_lossy(&state);
        !state.trim().is_empty() && !state.trim().starts_with('Z')
    };
    let began = std::time::Instant::now();
    while alive() && began.elapsed().as_secs() < 2 {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(!alive(), "the program it started is still running");
}

/// **Pages are read at once** where the machine has the cores for it: the
/// engine is asked about a second page before it has answered the first.
#[test]
fn pages_are_read_at_once() {
    if std::thread::available_parallelism().map_or(1, |cores| cores.get()) < 3 {
        return;
    }
    let document = render::open(&fixture::scanned_pdf()).unwrap();
    let (reading, most) = (AtomicUsize::new(0), AtomicUsize::new(0));
    // Each page waits for a second to arrive, however slowly the pages are
    // drawn, up to a limit shared by all of them.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let found = ocr::recognise_with(&*document, &Default::default(), |_, _, _, _, _| {
        let now = reading.fetch_add(1, Ordering::SeqCst) + 1;
        most.fetch_max(now, Ordering::SeqCst);
        while most.load(Ordering::SeqCst) < 2 && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        reading.fetch_sub(1, Ordering::SeqCst);
        Ok(Vec::new())
    })
    .unwrap();
    assert_eq!(found.pages.len(), 5);
    assert!(most.load(Ordering::SeqCst) > 1, "one page at a time");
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

/// **An engine that fails badly fails only its page**: the others are still
/// read, and the document is not left waiting.
#[test]
fn an_engine_that_panics_fails_only_its_page() {
    let document = render::open(&fixture::scanned_pdf()).unwrap();
    let calls = AtomicUsize::new(0);
    let found = ocr::recognise_with(&*document, &Default::default(), |_, _, _, _, _| match calls
        .fetch_add(1, Ordering::SeqCst)
    {
        0 => panic!("the engine broke"),
        _ => Ok(Vec::new()),
    })
    .unwrap();
    assert_eq!(found.failed, 1);
    assert_eq!(calls.load(Ordering::SeqCst), 5);
}

/// pdfium cannot write on the pages of a document with a page whose
/// `/Type` is wrong. The menu says so before any page is read, and a copy
/// asked for anyway is refused, with the document left as it was.
#[test]
fn a_document_with_a_mistyped_page_is_not_recognised() {
    let said = "Page 1 is not marked as a page in the file";
    let mut reader = Reader::open(&fixture::mistyped_pdf());
    reader.click(".chip.title");
    reader.click("[data-item=recognise]");
    assert!(
        reader.state().notice.starts_with(said),
        "{}",
        reader.state().notice
    );
    assert!(reader.dialogs().is_empty());

    let dir = std::env::temp_dir().join(format!("moonowl-ocr-{}-mistyped", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let copy = dir.join("searchable.pdf").to_string_lossy().into_owned();
    let path = fixture::mistyped_pdf();
    let word = ocr::Word {
        text: "Word".into(),
        at: render::Rect {
            left: 0.1,
            top: 0.5,
            width: 0.1,
            height: 0.02,
        },
    };
    let refused = ocr::write(
        &path,
        render::stamp_of(&path),
        &[(1, vec![word])],
        &copy,
        false,
    )
    .expect_err("refused");
    assert!(refused.starts_with(said), "{refused}");
    assert!(!std::path::Path::new(&copy).exists());
}

/// A page the page tree counts but the file does not have is only blank,
/// not a page with the wrong `/Type`, and does not stop text being
/// written on the others.
#[test]
fn a_missing_page_is_not_taken_for_a_mistyped_one() {
    let dir = std::env::temp_dir().join(format!("moonowl-ocr-{}-missing", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("missing.pdf").to_string_lossy().into_owned();
    let mut document = lopdf::Document::load(fixture::prose_pdf()).unwrap();
    let count = document.get_pages().len() as i64;
    let tree = document
        .catalog()
        .unwrap()
        .get(b"Pages")
        .unwrap()
        .as_reference()
        .unwrap();
    (document.get_dictionary_mut(tree).unwrap()).set("Count", count + 1);
    document.save(&path).unwrap();
    let opened = render::open(&path).unwrap();
    assert_eq!(opened.pages() as i64, count + 1);
    assert_eq!(opened.mistyped(), None);
    assert_eq!(ocr::refused(&*opened), None);
    drop(opened);
    let copy = dir.join("searchable.pdf").to_string_lossy().into_owned();
    let word = ocr::Word {
        text: "Word".into(),
        at: render::Rect {
            left: 0.1,
            top: 0.5,
            width: 0.1,
            height: 0.02,
        },
    };
    ocr::write(
        &path,
        render::stamp_of(&path),
        &[(0, vec![word])],
        &copy,
        false,
    )
    .expect("written");
}
