//! Signing a document with ink: the store, what lands in the file, and where.
//!
//! The other half of the word is not here and cannot be — see `sign.rs`'s own
//! note and `signing-assessment.md`. What is tested is the half this reader
//! does: a signature drawn once, kept, and dropped onto a page as the
//! specification's own `/Ink` annotation.

use moonowl::render::{self, Rect};
use moonowl::sign::{self, Signature};

/// A copy of the plain fixture, in a directory of this test's own — everything
/// here writes to the document, and the fixtures are shared.
fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("moonowl-sign-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory to write in");
    let path = dir.join("signed.pdf");
    moonowl::fixture::draft(&path, 3);
    path
}

/// A config directory of this test's own, handed to the store rather than set
/// in the environment — see `sign::dir`, and the reason it takes a path.
fn own_config(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("moonowl-signs-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a config directory");
    dir
}

/// Something that looks like a name written by hand: three strokes, none of
/// them straight, filling most of the unit box.
fn scrawl() -> Signature {
    let curve = |from: f64, to: f64, height: f64| -> Vec<[f64; 2]> {
        (0..24)
            .map(|step| {
                let along = step as f64 / 23.0;
                let x = from + (to - from) * along;
                [x, height + 0.18 * (along * std::f64::consts::TAU).sin()]
            })
            .collect()
    };
    Signature {
        name: "A Reader".to_string(),
        id: String::new(),
        strokes: vec![
            curve(0.02, 0.44, 0.5),
            curve(0.46, 0.98, 0.42),
            // The crossbar, which is a straight line and is the stroke that
            // would be lost by anything that assumed a signature curves.
            vec![[0.10, 0.86], [0.90, 0.86]],
        ],
    }
}

/* --------------------------------------------------------------- the store */

#[test]
fn a_signature_is_a_file_that_comes_back() {
    let config = own_config("roundtrip");
    assert!(sign::load_all(&config).is_empty(), "nothing kept yet");

    let stored = sign::save(&config, &scrawl()).expect("it is kept");
    assert_eq!(stored.id, "a-reader", "the id is made from the name");

    let back = sign::load_all(&config);
    assert_eq!(back.len(), 1);
    assert_eq!(back[0].name, "A Reader");
    assert_eq!(back[0].id, "a-reader");
    assert_eq!(back[0].strokes.len(), 3, "all three strokes");

    sign::forget(&config, "a-reader").expect("it goes");
    assert!(sign::load_all(&config).is_empty(), "and it is gone");
}

#[test]
fn two_signatures_of_the_same_name_do_not_replace_each_other() {
    let config = own_config("twice");
    let first = sign::save(&config, &scrawl()).expect("kept");
    let second = sign::save(&config, &scrawl()).expect("kept again");
    assert_eq!(first.id, "a-reader");
    assert_eq!(second.id, "a-reader-2");
    assert_eq!(sign::load_all(&config).len(), 2, "both are there");
}

/// The second of two quick saves is named before the first is written: the
/// first is still pending, and its name is taken all the same.
#[test]
fn a_signature_not_yet_written_still_takes_its_name() {
    let config = own_config("pending");
    let first = sign::named(&config, &scrawl(), &[]).expect("named");
    let second = sign::named(&config, &scrawl(), std::slice::from_ref(&first)).expect("named");
    assert_eq!(first.id, "a-reader");
    assert_eq!(second.id, "a-reader-2");
}

#[test]
fn a_pad_nobody_drew_on_is_refused() {
    let config = own_config("empty");
    let nothing = Signature {
        name: "Nobody".to_string(),
        ..Default::default()
    };
    assert!(
        sign::save(&config, &nothing).is_err(),
        "there is nothing to keep"
    );
    assert!(sign::load_all(&config).is_empty());
}

/// **Trimming happens on the way in, so what is on disk is what will be
/// drawn.** A signature drawn in the middle of a pad is not a smaller
/// signature; it is the same one, and dropping it at 40 points should give 40
/// points of ink rather than 40 points of mostly-empty box.
///
/// The fixture is square, deliberately, so that "0 to 1 on both axes" is the
/// right answer here and stays the right answer under a trim that keeps the
/// shape — which is what `a_wide_name_keeps_its_shape` below is about.
#[test]
fn a_signature_drawn_in_a_corner_is_kept_at_its_own_size() {
    let config = own_config("trim");
    let cramped = Signature {
        name: "Small".to_string(),
        id: String::new(),
        strokes: vec![vec![[0.4, 0.4], [0.6, 0.5], [0.4, 0.6]]],
    };
    let stored = sign::save(&config, &cramped).expect("kept");
    let xs: Vec<f64> = stored.strokes[0].iter().map(|p| p[0]).collect();
    let ys: Vec<f64> = stored.strokes[0].iter().map(|p| p[1]).collect();
    let span = |v: &[f64]| {
        let lo = v.iter().cloned().fold(f64::MAX, f64::min);
        let hi = v.iter().cloned().fold(f64::MIN, f64::max);
        (lo, hi)
    };
    assert_eq!(span(&xs), (0.0, 1.0), "stretched across");
    assert_eq!(span(&ys), (0.0, 1.0), "and down");
}

/// A straight line has no height, and dividing by it would put every point at
/// infinity — which reads back out of the file as an annotation nothing draws.
#[test]
fn a_signature_that_is_one_straight_line_survives_being_trimmed() {
    let flat = Signature {
        name: "Line".to_string(),
        id: String::new(),
        strokes: vec![vec![[0.1, 0.5], [0.9, 0.5]]],
    };
    let trimmed = flat.trimmed();
    for point in trimmed.strokes.iter().flatten() {
        assert!(point[0].is_finite() && point[1].is_finite(), "{point:?}");
        assert!((0.0..=1.0).contains(&point[1]), "{point:?}");
    }
    assert_eq!(flat.aspect(), 1.0, "and it has a width to be drawn at");
}

/// **One scale for both axes, and it is the whole of what `trimmed` gets
/// right.** Stretching each axis to 0-1 separately throws the shape away, so
/// a name written across a pad comes back square — which is invisible to
/// anything that asks whether a signature is there, and obvious the moment one
/// is looked at.
#[test]
fn a_wide_name_keeps_its_shape() {
    let wide = Signature {
        name: "Wide".to_string(),
        id: String::new(),
        // Four across, one down.
        strokes: vec![vec![[10.0, 20.0], [50.0, 30.0], [90.0, 20.0]]],
    };
    let trimmed = wide.trimmed();
    let xs: Vec<f64> = trimmed.strokes[0].iter().map(|point| point[0]).collect();
    let ys: Vec<f64> = trimmed.strokes[0].iter().map(|point| point[1]).collect();
    let hi = |v: &[f64]| v.iter().cloned().fold(f64::MIN, f64::max);
    assert_eq!(hi(&ys), 1.0, "one unit tall, which is the unit");
    assert_eq!(
        hi(&xs),
        8.0,
        "and eight units wide, because that is its shape"
    );
    assert_eq!(trimmed.aspect(), 8.0);
    // And the shape is the same before and after, which is the property that
    // matters — the numbers above are one instance of it.
    assert!((wide.aspect() - trimmed.aspect()).abs() < 1e-9);
}

/* ------------------------------------------------------------- the document */

#[test]
fn a_signature_dropped_on_a_page_is_ink_in_the_file() {
    let path = scratch("written");
    let file = path.to_str().unwrap();
    let document = render::open(file).expect("the fixture opens");
    assert!(document.signatures().is_empty(), "nothing signed yet");
    drop(document);

    sign::place(
        file,
        2,
        Rect {
            left: 90.0,
            top: 640.0,
            width: 0.0,
            height: 48.0,
        },
        0,
        &scrawl().trimmed(),
        sign::INK,
    )
    .expect("the signature is written");

    // Read back through a second open, which is the only thing that proves it
    // is in the *file* rather than in a list this process is holding.
    let again = render::open(file).expect("the document reopens");
    let placed = again.signatures();
    assert_eq!(placed.len(), 1, "one signature");
    assert_eq!(placed[0].page, 2, "on the page it was dropped on");
    assert_eq!(placed[0].by, "A Reader", "and it says whose it is");
}

/// **On paper too.** An annotation prints only when its `/F` carries the
/// Print bit (4), and pdfium starts it at 0 — so a signed form would print
/// unsigned from Preview, from Moonowl's own print sheet, and from pdfium.
#[test]
fn a_signature_and_its_date_are_printed() {
    let path = scratch("printed");
    let file = path.to_str().unwrap();
    let at = |top| Rect {
        left: 90.0,
        top,
        width: 0.0,
        height: 40.0,
    };
    sign::place(file, 1, at(400.0), 0, &scrawl().trimmed(), sign::INK).expect("signed");
    sign::place_text(file, 1, at(500.0), 0, "14 March 2024", sign::INK).expect("dated");

    let bytes = String::from_utf8_lossy(&std::fs::read(&path).expect("the file")).into_owned();
    // pdfium writes each annotation's keys in order, `/Type` last, so the
    // text between two `/Type/Annot` is one annotation (the first after
    // the page's `/Annots[`).
    for subtype in ["/Subtype/Ink", "/Subtype/Stamp"] {
        let chunk = bytes
            .split("/Type/Annot")
            .find(|chunk| chunk.contains(subtype))
            .unwrap_or_else(|| panic!("{subtype} in the file"));
        let dict = chunk.rsplit("/Annots[").next().unwrap_or(chunk);
        assert!(
            dict.contains("/F 4"),
            "the {subtype} annotation is flagged for print: {dict}"
        );
    }
}

/// **An ink annotation lists its strokes**, as the specification requires:
/// one `/InkList` entry per stroke, beside the appearance that draws them.
#[test]
fn a_signature_lists_its_strokes() {
    let path = scratch("ink-list");
    let file = path.to_str().unwrap();
    let at = Rect {
        left: 90.0,
        top: 400.0,
        width: 0.0,
        height: 40.0,
    };
    let signature = scrawl().trimmed();
    sign::place(file, 1, at, 0, &signature, sign::INK).expect("signed");
    let bytes = String::from_utf8_lossy(&std::fs::read(&path).expect("the file")).into_owned();
    let list = bytes
        .split("/InkList")
        .nth(1)
        .unwrap_or_else(|| panic!("an /InkList in the file"));
    let list = &list[..list.find("]]").expect("the list closes") + 1];
    assert_eq!(
        list.matches('[').count() - 1,
        signature.strokes.len(),
        "one entry per stroke: {list}"
    );
}

/// **A typed line with letters Helvetica lacks is set in a font that has
/// them**, and that font goes into the file. Where no system font has them,
/// the line is refused rather than printed with gaps. Only the glyphs the
/// line uses go in, and they are drawn.
#[test]
fn a_typed_line_beyond_western_letters_brings_its_own_font() {
    let path = scratch("dvorak");
    let file = path.to_str().unwrap();
    let before = std::fs::metadata(&path).expect("the file").len();
    let at = Rect {
        left: 90.0,
        top: 500.0,
        width: 0.0,
        height: 14.0,
    };
    match sign::place_text(file, 1, at, 0, "Antonín Dvořák, Чайковский", sign::INK) {
        Ok(()) => {
            let bytes = std::fs::read(&path).expect("the file");
            let bytes = String::from_utf8_lossy(&bytes);
            assert!(bytes.contains("/FontFile2"), "the font is in the file");
            let grew = bytes.len() as u64 - before;
            assert!(grew < 100_000, "only the glyphs it uses: {grew} bytes");
            let document = render::open(file).expect("opens");
            let size = document.size_of(0);
            let mut dark = 0;
            document
                .render(
                    0,
                    size.width.round() as u32,
                    size.height.round() as u32,
                    moonowl::layout::View::WHOLE,
                    &mut |bitmap| {
                        for y in 490..520u32 {
                            for x in 85..400u32 {
                                let at = ((y * bitmap.width + x) * 4) as usize;
                                dark += (bitmap.bgra[at + 2] < 200) as u32;
                            }
                        }
                    },
                )
                .expect("the page draws");
            assert!(dark > 50, "and the line is drawn");
        }
        Err(said) => assert!(said.starts_with("No font on this computer"), "{said}"),
    }
}

/// Not merely present: **the right way up**. pdfium counts from the bottom of
/// a page and everything in this crate counts from the top, and a flip done
/// once too often is a signature upside down at the other end of the page —
/// which would still read back as one ink annotation with the right name.
#[test]
fn the_signature_lands_where_it_was_dropped() {
    let path = scratch("placed");
    let file = path.to_str().unwrap();
    let wanted = Rect {
        left: 90.0,
        top: 640.0,
        width: 0.0,
        height: 48.0,
    };
    sign::place(file, 1, wanted, 0, &scrawl().trimmed(), sign::INK).expect("written");

    let again = render::open(file).expect("reopened");
    let landed = again.signatures()[0].at;
    // Within a nib, which is what `box_of` pads by so that a stroke drawn
    // centred on its path is not shaved by a viewer clipping to `/Rect`.
    let nib = 48.0 / 28.0 + 0.5;
    assert!(
        (landed.left - wanted.left).abs() < nib,
        "left: {landed:?} against {wanted:?}",
    );
    assert!(
        (landed.top - wanted.top).abs() < nib,
        "top: {landed:?} against {wanted:?}",
    );
    assert!(
        (landed.height - wanted.height).abs() < 2.0 * nib,
        "height: {landed:?} against {wanted:?}",
    );
    // The width is the signature's own shape rather than anything passed in —
    // a signature is drawn to a height and is whatever width its hand makes
    // it, which is the whole reason `place` ignores the width it is given.
    let expected = wanted.height * scrawl().trimmed().aspect();
    assert!(
        (landed.width - expected).abs() < 2.0 * nib,
        "width: {landed:?}, wanted about {expected}",
    );
}

/// A signature comes off again, in one call, and it is the same one a
/// highlight comes out through.
#[test]
fn a_signature_can_be_taken_off_again() {
    let path = scratch("removed");
    let file = path.to_str().unwrap();
    sign::place(
        file,
        1,
        Rect {
            left: 80.0,
            top: 600.0,
            width: 0.0,
            height: 40.0,
        },
        0,
        &scrawl().trimmed(),
        sign::INK,
    )
    .expect("written");
    let placed = render::open(file).expect("reopened").signatures();
    assert_eq!(placed.len(), 1);

    moonowl::markup::remove(file, placed[0].page, placed[0].index).expect("taken off");
    assert!(
        render::open(file)
            .expect("reopened again")
            .signatures()
            .is_empty(),
        "and it is gone from the file",
    );
}

/// **Two signatures on one page are two annotations**, and the second does not
/// disturb the first — which is the case that would break if the write were
/// building the page's annotations rather than adding to them.
#[test]
fn a_second_signature_joins_the_first() {
    let path = scratch("two");
    let file = path.to_str().unwrap();
    let mark = scrawl().trimmed();
    for top in [560.0, 640.0] {
        sign::place(
            file,
            1,
            Rect {
                left: 80.0,
                top,
                width: 0.0,
                height: 40.0,
            },
            0,
            &mark,
            sign::INK,
        )
        .expect("written");
    }
    let placed = render::open(file).expect("reopened").signatures();
    assert_eq!(placed.len(), 2, "both are there");
    assert_ne!(placed[0].at.top, placed[1].at.top, "in two places");
}

/// **What signing this document would mean, asked before it is offered.** The
/// fixture is an ordinary file in a writable directory, so all three answers
/// are the easy ones; the point of the test is that the question is asked at
/// all and that `rewrites` is false for a document carrying no signature.
#[test]
fn an_ordinary_document_can_be_signed_and_says_so() {
    let path = scratch("standing");
    let standing = moonowl::markup::standing(path.to_str().unwrap(), false, false, None);
    assert!(standing.into_file, "{}", standing.refused);
    assert!(standing.refused.is_empty());
    assert!(!standing.signed, "it carries no signature to break");
}

/// An encrypted document is refused before the disk is asked, for the reason
/// markup refuses one: the save is `FPDF_SaveAsCopy`, and what that produces
/// for a document opened with a password is not a question worth guessing at
/// over somebody's file.
#[test]
fn an_encrypted_document_is_not_signed() {
    let path = scratch("locked");
    let standing = moonowl::markup::standing(path.to_str().unwrap(), true, false, None);
    assert!(!standing.into_file);
    assert_eq!(standing.refused, "This document is encrypted");
}

/* -------------------------------------------------------- and in the app */

mod through_the_reader {
    use moonowl::harness::{Options, Reader};
    use moonowl::render;

    /// A reader over a document of its own, with a config directory of its
    /// own — signing writes to both.
    fn reader(name: &str) -> (Reader, std::path::PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("moonowl-signui-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a directory");
        let pdf = dir.join("doc.pdf");
        moonowl::fixture::draft(&pdf, 3);
        let reader = Reader::open_with(
            pdf.to_str().expect("a path"),
            Options {
                width: 1100,
                height: 800,
                config: dir.clone(),
                ..Default::default()
            },
        );
        (reader, pdf)
    }

    /// A name across the pad: wide, curved, and nothing like a square — which
    /// is what makes it able to say whether the shape survived.
    fn wave() -> Vec<(f32, f32)> {
        (0..30)
            .map(|step| {
                let along = step as f32 / 29.0;
                (
                    0.08 + 0.84 * along,
                    0.5 + 0.3 * (along * std::f32::consts::TAU).sin(),
                )
            })
            .collect()
    }

    fn open_the_window(reader: &mut Reader) {
        // **Widened for the click and given straight back.** The window opens
        // off the Document menu, and that menu hangs off the document's name,
        // which has no room in a 1100px bar — see `tests/menus.rs`. Everything
        // below is measured at 1100, where the pad and the page are the sizes
        // these tests were written against, so the bar is borrowed rather than
        // kept.
        reader.resize(1280, 800);
        reader.click(".chip.title");
        let items = reader.text_all(".menu.document .menu-item");
        let at = items
            .iter()
            .position(|label| label.starts_with("Sign"))
            .expect("the Document menu offers signing");
        reader.click_nth(".menu.document .menu-item", at);
        reader.resize(1100, 800);
    }

    /// **A document that is already signed says so, in the window that is
    /// about to break it.**
    ///
    /// The Sign window's first sentence says this is not a digital signature.
    /// The place to say what the document's *own* digital signatures are is
    /// directly under that sentence, and a reader who came here wanting the
    /// green tick should meet them before they meet the pad.
    #[test]
    fn the_window_says_what_the_document_is_already_signed_with() {
        let dir = std::env::temp_dir().join(format!("moonowl-signui-{}-seal", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a directory");
        let pdf = dir.join("doc.pdf");
        std::fs::copy(moonowl::fixture::signed_pdf(), &pdf).expect("a signed copy");
        let mut reader = Reader::open_with(
            pdf.to_str().expect("a path"),
            Options {
                width: 1100,
                height: 800,
                config: dir.clone(),
                ..Default::default()
            },
        );

        open_the_window(&mut reader);
        assert_eq!(
            reader.text_all(".sign-seal .sign-name"),
            vec!["Signed".to_string()]
        );
        assert_eq!(
            reader.text_all(".sign-seal .sign-where"),
            vec![format!(
                "signed {} · I agree to the terms",
                super::signed_day()
            )],
        );
    }

    /// **A date goes on the page the same way a name does.**
    ///
    /// One armed slot and one click, whichever of the two it is — see
    /// `app::Placing`. The button that fills the field does not place
    /// anything, so a reader who wants a different date can edit it.
    #[test]
    fn a_date_typed_in_the_window_lands_on_the_page() {
        let (mut reader, pdf) = reader("dated");
        open_the_window(&mut reader);

        reader.click(".sign-today");
        reader.click(".sign-place-text");
        // Mid-page, because 0.6 of a page is below the foot of an 800px
        // window at fit width and a pointer cannot reach what is not there.
        reader.click_on_page(1, (0.3, 0.5));

        let placed = render::open(pdf.to_str().expect("a path"))
            .expect("reopened")
            .signatures();
        assert_eq!(placed.len(), 1);
        assert_eq!(placed[0].kind, moonowl::sign::Written::Line);
        assert_eq!(placed[0].by, moonowl::sign::today());
        assert_eq!(placed[0].page, 1);
    }

    /// **A signature is taken back like a highlight**: ⌘Z right after one
    /// lands takes it off again, rather than finding nothing to undo.
    #[test]
    fn a_line_placed_by_mistake_is_undone() {
        let (mut reader, pdf) = reader("undone");
        open_the_window(&mut reader);
        reader.click(".sign-today");
        reader.click(".sign-place-text");
        reader.click_on_page(1, (0.3, 0.5));
        let placed = || {
            render::open(pdf.to_str().expect("a path"))
                .expect("reopened")
                .signatures()
                .len()
        };
        assert_eq!(placed(), 1);
        reader.press("Escape");
        reader.press_chord("mod+z");
        assert_eq!(placed(), 0, "{}", reader.state().notice);
    }

    /// **And one taken off comes back with ⌘Z.**
    #[test]
    fn a_line_taken_off_by_mistake_is_put_back() {
        let (mut reader, pdf) = reader("unsigned");
        open_the_window(&mut reader);
        reader.click(".sign-today");
        reader.click(".sign-place-text");
        reader.click_on_page(1, (0.3, 0.5));
        let placed = || {
            render::open(pdf.to_str().expect("a path"))
                .expect("reopened")
                .signatures()
                .len()
        };
        assert_eq!(placed(), 1);
        if reader.harness.query(".sign-forget").is_none() {
            open_the_window(&mut reader);
        }
        reader.click(".sign-forget");
        reader.click(".sign-forget.armed");
        assert_eq!(placed(), 0, "{}", reader.state().notice);
        reader.press("Escape");
        reader.press_chord("mod+z");
        assert_eq!(placed(), 1, "{}", reader.state().notice);
    }

    /// **"Sign here…" has had its click already**: the right-click it was
    /// chosen from said where, so what is chosen in the window goes straight
    /// there.
    #[test]
    fn sign_here_puts_it_where_the_right_click_was() {
        let (mut reader, pdf) = reader("here");
        reader.right_click_on_page(1, (0.3, 0.5));
        reader.click(".menu.context [data-item='sign']");
        reader.click(".sign-today");
        reader.click(".sign-place-text");

        let placed = render::open(pdf.to_str().expect("a path"))
            .expect("reopened")
            .signatures();
        assert_eq!(placed.len(), 1, "no second click was asked for");
        assert_eq!(placed[0].page, 1);
        assert_eq!(reader.state().notice, "Written on page 1.");
    }

    /// **"Sign here…" across a recompile asks for the click again**: the
    /// point was chosen on the draft before, where other words may now be.
    #[test]
    fn sign_here_across_a_recompile_asks_for_the_click_again() {
        let (mut reader, pdf) = reader("here-recompiled");
        reader.right_click_on_page(1, (0.3, 0.5));
        reader.click(".menu.context [data-item='sign']");
        moonowl::fixture::draft(&pdf, 3);
        reader.document_changed(pdf.to_str().expect("a path"));
        reader.settle();
        reader.click(".sign-today");
        reader.click(".sign-place-text");
        let signed = || {
            render::open(pdf.to_str().expect("a path"))
                .expect("reopened")
                .signatures()
                .len()
        };
        assert_eq!(signed(), 0, "nothing was written where the old draft was");
        assert!(
            reader.state().notice.contains("Click on the page"),
            "{}",
            reader.state().notice
        );
        reader.click_on_page(1, (0.3, 0.6));
        assert_eq!(signed(), 1, "{}", reader.state().notice);
    }

    /// An empty field is not a thing to place, and pressing the button says so
    /// rather than arming a click that would write nothing.
    #[test]
    fn an_empty_line_is_not_placed() {
        let (mut reader, pdf) = reader("empty-line");
        open_the_window(&mut reader);
        reader.click(".sign-place-text");
        assert_eq!(
            reader.text_all(".notice"),
            vec!["There is nothing typed to put on the page.".to_string()],
        );
        reader.click_on_page(1, (0.3, 0.6));
        assert!(render::open(pdf.to_str().expect("a path"))
            .expect("reopened")
            .signatures()
            .is_empty());
    }

    /// **A press beside the window keeps a drawing**, where it closes an
    /// empty one: a hand signing runs off the pad, and one stray press would
    /// lose the lot.
    #[test]
    fn a_press_beside_the_window_keeps_what_was_drawn() {
        let (mut reader, _) = reader("stray");
        open_the_window(&mut reader);
        reader.click_at(4.0, 400.0);
        assert!(
            reader.harness.query(".sign-window").is_none(),
            "an empty one closes"
        );

        open_the_window(&mut reader);
        reader.scrawl(&wave());
        reader.click_at(4.0, 400.0);
        assert!(
            reader.harness.query(".sign-window").is_some(),
            "the drawing was lost"
        );
    }

    /// **The pad draws as the page will show it**: in the theme's ink where
    /// it recolours, not the navy that goes into the file — on a dark theme's
    /// pad that would be all but invisible.
    #[test]
    fn the_pad_draws_in_the_themes_ink() {
        let (mut reader, _) = reader("pad-ink");
        open_the_window(&mut reader);
        reader.scrawl(&wave());
        let worn = reader.chosen.get();
        let text = if worn.recolor {
            moonowl::palette::hex(worn.text)
        } else {
            moonowl::sign::INK.to_string()
        };
        let strokes = reader.attribute_all(".scrawl polyline", "stroke");
        assert!(!strokes.is_empty());
        assert!(strokes.iter().all(|stroke| *stroke == text), "{strokes:?}");
    }

    /// **The whole gesture, end to end**: draw a name, keep it, take it up,
    /// click on a page, and find ink in the file.
    #[test]
    fn a_name_drawn_once_is_ink_on_the_page() {
        let (mut reader, pdf) = reader("gesture");
        open_the_window(&mut reader);
        assert_eq!(
            reader.text_all(".sign-window .window-title"),
            vec!["Sign this document".to_string()],
        );

        reader.scrawl(&wave());
        reader.click(".sign-body .text-field");
        reader.type_text("A Reader");
        reader.click(".sign-window .pane-actions button.primary");
        assert_eq!(reader.text_all(".sign-name"), vec!["A Reader".to_string()]);
        // On the list at once, and on the disk once the scribe has been round
        // — the write is not on the thread drawing the window.
        reader.flush();
        assert_eq!(
            moonowl::sign::load_all(pdf.parent().expect("a directory"))
                .iter()
                .map(|kept| kept.name.clone())
                .collect::<Vec<_>>(),
            vec!["A Reader".to_string()],
        );

        reader.click(".sign-use");
        assert_eq!(
            reader.text_all(".notice"),
            vec!["Click on the page where the signature should go.".to_string()],
            "and the window closes on a question",
        );

        reader.click_on_page(1, (0.3, 0.5));
        assert_eq!(
            reader.text_all(".notice"),
            vec!["Signed on page 1.".to_string()],
        );

        let placed = render::open(pdf.to_str().expect("a path"))
            .expect("the document reopens")
            .signatures();
        assert_eq!(placed.len(), 1, "and it is in the file");
        assert_eq!(placed[0].by, "A Reader");
    }

    /// **The shape survives the trip.** Every scale between the pad and the
    /// page has to be the same in both axes, and there are three of them —
    /// `keep_signature`, `trimmed` and `place`. One that divides x and y by
    /// different numbers makes a fault that is not visible in any assertion
    /// about *whether* a signature is there: a name written across the pad
    /// arrives on the page as a square.
    #[test]
    fn a_wide_name_lands_wide() {
        let (mut reader, pdf) = reader("shape");
        open_the_window(&mut reader);
        reader.scrawl(&wave());
        reader.click(".sign-body .text-field");
        reader.type_text("Wide");
        reader.click(".sign-window .pane-actions button.primary");
        reader.click(".sign-use");
        reader.click_on_page(1, (0.3, 0.5));

        let placed = render::open(pdf.to_str().expect("a path"))
            .expect("reopened")
            .signatures();
        let at = placed.first().expect("one signature").at;
        // The wave is drawn across 84% of a 440pt pad and down 60% of a 150pt
        // one, so it is about four times as wide as it is tall. Two, because
        // what is being caught is a signature that came back square.
        assert!(at.width / at.height > 2.0, "the shape was lost: {at:?}",);
    }

    /// **Three quick saves are three files.** The pad's list is built from
    /// what it has kept, not read off the disk, where a save the scribe has
    /// not written yet is not: read off the disk, the third save would take
    /// the first one's name and replace its file without a word.
    #[test]
    fn quick_saves_do_not_replace_each_other() {
        let (mut reader, _pdf) = reader("quick");
        open_the_window(&mut reader);
        // The scribe held up, so that nothing lands between the saves.
        moonowl::store::later(|| std::thread::sleep(std::time::Duration::from_millis(400)));
        for _ in 0..3 {
            reader.scrawl(&wave());
            reader.click(".sign-body .text-field");
            reader.type_text("Me");
            reader.click(".sign-window .pane-actions button.primary");
        }
        reader.flush();
        let kept: Vec<String> = moonowl::sign::load_all(&reader.config)
            .into_iter()
            .map(|kept| kept.id)
            .collect();
        assert_eq!(kept, ["me", "me-2", "me-3"]);
    }

    /// Escape puts a signature down rather than signing something with it.
    /// A mode a reader cannot leave without using it is a mode that signs the
    /// wrong page.
    #[test]
    fn escape_puts_the_signature_down() {
        let (mut reader, pdf) = reader("escape");
        open_the_window(&mut reader);
        reader.scrawl(&wave());
        reader.click(".sign-window .pane-actions button.primary");
        reader.click(".sign-use");
        reader.press("Escape");
        assert_eq!(
            reader.text_all(".notice"),
            vec!["Cancelled. The signature was not put on the page.".to_string()],
        );
        reader.click_on_page(1, (0.3, 0.5));
        assert!(
            render::open(pdf.to_str().expect("a path"))
                .expect("reopened")
                .signatures()
                .is_empty(),
            "and the click that followed signed nothing",
        );
    }

    /// And Escape with the window up closes the window, which is the arm above
    /// it: two states, and the reader is in one of them.
    #[test]
    fn escape_closes_the_window() {
        let (mut reader, _) = reader("close");
        open_the_window(&mut reader);
        assert!(reader.box_of(".sign-window").is_some());
        reader.press("Escape");
        assert!(reader.box_of(".sign-window").is_none());
    }

    /// A pad nobody drew on keeps nothing, and says so rather than writing an
    /// empty file into the list.
    #[test]
    fn an_empty_pad_is_not_a_signature() {
        let (mut reader, _) = reader("empty");
        open_the_window(&mut reader);
        reader.click(".sign-window .pane-actions button.primary");
        assert_eq!(
            reader.text_all(".notice"),
            vec!["Draw a signature first, and this keeps it.".to_string()],
        );
        assert!(reader.text_all(".sign-name").is_empty());
    }

    /// One kept can be taken off the list again.
    #[test]
    fn a_signature_can_be_forgotten_from_the_window() {
        let (mut reader, _) = reader("forget");
        open_the_window(&mut reader);
        reader.scrawl(&wave());
        reader.click(".sign-body .text-field");
        reader.type_text("Gone");
        reader.click(".sign-window .pane-actions button.primary");
        assert_eq!(reader.text_all(".sign-name"), vec!["Gone".to_string()]);
        reader.click(".sign-forget");
        reader.click(".sign-forget");
        assert!(reader.text_all(".sign-name").is_empty());
    }

    /// **A signature comes off again, from the window that put it on.**
    #[test]
    fn a_signature_on_the_document_can_be_taken_off() {
        let (mut reader, pdf) = reader("unsign");
        open_the_window(&mut reader);
        reader.scrawl(&wave());
        reader.click(".sign-window .pane-actions button.primary");
        reader.click(".sign-use");
        reader.click_on_page(1, (0.3, 0.5));
        assert_eq!(
            render::open(pdf.to_str().expect("a path"))
                .expect("reopened")
                .signatures()
                .len(),
            1,
        );

        open_the_window(&mut reader);
        assert_eq!(
            reader.text_all(".sign-where"),
            vec!["page 1".to_string()],
            "the window lists what is already on the document",
        );
        reader.click(".sign-forget");
        reader.click(".sign-forget");
        assert_eq!(
            reader.text_all(".notice"),
            vec!["Signature removed from page 1.".to_string()],
        );
        assert!(
            render::open(pdf.to_str().expect("a path"))
                .expect("reopened")
                .signatures()
                .is_empty(),
            "and it is out of the file",
        );
    }

    /// **A plain key typed into a field is not a shortcut.** `space` is a
    /// screen down and `d` is half of one, so otherwise typing a name into the
    /// Sign window's Name field would scroll the document behind the window. See `prefs::typing_is_not_a_shortcut`.
    #[test]
    fn typing_a_name_does_not_move_the_document() {
        let (mut reader, _) = reader("keys");
        open_the_window(&mut reader);
        let before = reader.state().scroll;
        reader.click(".sign-body .text-field");
        reader.type_text("A Reader");
        assert_eq!(reader.state().scroll, before, "the document stayed put");
    }
}

/* -------------------------------------------- a date, and a line of text */

/// **A line of text goes onto the page and is drawn there.**
///
/// The assessment asks for this beside the drawing — *the form under a
/// signature usually wants both* — and the interesting half is that it is
/// drawn at all: a `/FreeText` annotation with no appearance stream is text
/// nobody renders, pdfium included, which is why this is a `/Stamp` with a
/// real text object in it. Counting dark pixels is the only way to tell those
/// two apart, because both of them read back out of the file.
#[test]
fn a_line_of_text_is_drawn_on_the_page() {
    let path = scratch("typed");
    let file = path.to_str().expect("a path");
    let at = Rect {
        left: 100.0,
        top: 300.0,
        width: 0.0,
        height: sign::LINE_HEIGHT,
    };

    let dark = |file: &str| {
        let document = render::open(file).expect("opens");
        let size = document.size_of(0);
        let (width, height) = (size.width.round() as u32, size.height.round() as u32);
        let mut counted = 0u32;
        document
            .render(
                0,
                width,
                height,
                moonowl::layout::View::WHOLE,
                &mut |bitmap| {
                    for y in 290..312u32 {
                        for x in 95..260u32 {
                            let at = ((y * bitmap.width + x) * 4) as usize;
                            if bitmap.bgra[at + 2] < 200 {
                                counted += 1;
                            }
                        }
                    }
                },
            )
            .expect("the page draws");
        counted
    };

    assert_eq!(dark(file), 0, "nothing is written there yet");
    sign::place_text(file, 1, at, 0, "14 March 2024", sign::INK).expect("written");
    assert!(dark(file) > 50, "and now there is type on the page");
}

/// It reads back beside the ink, because a reader taking something off a page
/// does not think of the two as separate features — and it says what it says.
#[test]
fn a_line_of_text_is_listed_and_comes_off_again() {
    let path = scratch("typed-off");
    let file = path.to_str().expect("a path");
    sign::place_text(
        file,
        2,
        Rect {
            left: 72.0,
            top: 400.0,
            width: 0.0,
            height: sign::LINE_HEIGHT,
        },
        0,
        "Reading, 14 March 2024",
        sign::INK,
    )
    .expect("written");

    let reopened = render::open(file).expect("reopened");
    assert!(
        reopened.notes_of(1).is_empty(),
        "the words are on the page, not a note behind it"
    );
    let placed = reopened.signatures();
    assert_eq!(placed.len(), 1);
    assert_eq!(placed[0].kind, sign::Written::Line);
    assert_eq!(placed[0].page, 2);
    assert_eq!(placed[0].by, "Reading, 14 March 2024");

    moonowl::markup::remove(file, placed[0].page, placed[0].index).expect("taken off");
    assert!(render::open(file)
        .expect("reopened again")
        .signatures()
        .is_empty());
}

/// A hand and a line on one page are two annotations and two rows, and each
/// says which it is.
#[test]
fn a_signature_and_a_date_sit_side_by_side() {
    let path = scratch("both");
    let file = path.to_str().expect("a path");
    sign::place(
        file,
        1,
        Rect {
            left: 80.0,
            top: 600.0,
            width: 0.0,
            height: 40.0,
        },
        0,
        &scrawl().trimmed(),
        sign::INK,
    )
    .expect("signed");
    sign::place_text(
        file,
        1,
        Rect {
            left: 300.0,
            top: 610.0,
            width: 0.0,
            height: sign::LINE_HEIGHT,
        },
        0,
        &sign::today(),
        sign::INK,
    )
    .expect("dated");

    let placed = render::open(file).expect("reopened").signatures();
    assert_eq!(placed.len(), 2);
    let kinds: Vec<sign::Written> = placed.iter().map(|one| one.kind).collect();
    assert!(kinds.contains(&sign::Written::Hand));
    assert!(kinds.contains(&sign::Written::Line));
}

/// Nothing typed is not a thing to put on a page, and it is refused with a
/// sentence rather than written as an empty annotation.
#[test]
fn nothing_typed_is_not_placed() {
    let path = scratch("blank-line");
    let file = path.to_str().expect("a path");
    let at = Rect {
        left: 100.0,
        top: 300.0,
        width: 0.0,
        height: sign::LINE_HEIGHT,
    };
    assert!(sign::place_text(file, 1, at, 0, "   ", sign::INK).is_err());
    assert!(render::open(file).expect("opens").signatures().is_empty());
}

/// Today is a date somebody would write on a form, and it round-trips through
/// the reader that shows a document's own dates.
#[test]
fn today_is_a_date_a_person_would_write() {
    let today = sign::today();
    let parts: Vec<&str> = today.split(' ').collect();
    assert_eq!(parts.len(), 3, "day, month and year: {today}");
    assert!(parts[0]
        .parse::<u32>()
        .is_ok_and(|day| (1..=31).contains(&day)));
    assert!(parts[1].chars().all(|c| c.is_alphabetic()));
    assert!(parts[2].parse::<i64>().is_ok_and(|year| year >= 2024));
}

/// The day arithmetic, against dates whose answers are known: the epoch, a
/// leap day, the day before one, and a century that is not a leap year.
#[test]
fn the_day_count_becomes_the_right_date() {
    // `civil` is not public — it is reached through the one caller that is,
    // which is the whole of what it exists for.
    assert_eq!(sign::in_words("D:19700101000000"), "1 January 1970");
    assert_eq!(sign::in_words("D:20000229000000"), "29 February 2000");
    assert_eq!(sign::in_words("D:19000228000000"), "28 February 1900");
}

/* ------------------------------------ what the document is already signed with */

/// **A document that already carries a cryptographic signature is signed
/// with ink after the bytes that signature covers**, as an incremental
/// update, so the signature it carries still covers what it covered.
#[test]
fn ink_on_a_signed_document_leaves_the_signed_bytes_alone() {
    let dir = std::env::temp_dir().join(format!("moonowl-seal-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory");
    let path = dir.join("carries-a-signature.pdf");
    std::fs::copy(moonowl::fixture::signed_pdf(), &path).expect("a copy to write to");
    let file = path.to_str().expect("a path");
    let before = std::fs::read(file).expect("read");

    let opened = moonowl::render::open(file).expect("it opens");
    let standing = moonowl::markup::standing(opened.path(), false, opened.sealed(), None);
    assert!(standing.into_file && standing.signed);
    drop(opened);
    let at = Rect {
        left: 100.0,
        top: 100.0,
        width: 0.0,
        height: 40.0,
    };
    sign::place(file, 1, at, 0, &scrawl().trimmed(), sign::INK).expect("signed");
    let after = std::fs::read(file).expect("read");
    assert!(
        after.starts_with(&before),
        "the signed bytes are as they were"
    );
    let again = moonowl::render::open(file).expect("it reopens");
    assert!(again.sealed());
    assert_eq!(again.signatures().len(), 1, "and the ink is there");
}

/// **A signature field is not a signature, and this is the test that says so.**
///
/// `FPDF_GetSignatureCount` counts every `/FT /Sig` field in the `/AcroForm`
/// whether or not anybody has signed it, and a blank one is the ordinary
/// furniture of a contract: it is the line at the foot of the page. Warning a
/// reader that ink will break a signature that has never been made is worse
/// than saying nothing, because a warning nobody can act on is one they learn
/// to ignore.
#[test]
fn a_blank_signature_field_is_not_a_signature() {
    let blank = moonowl::fixture::unsigned_field_pdf();
    let seals = moonowl::render::open(&blank).expect("it opens").seals();
    assert_eq!(seals.len(), 1, "pdfium counts the field either way");
    assert!(!seals[0].filled, "and this one has nothing in it");
    assert_eq!(seals[0].says(), "waiting to be signed");
    assert!(
        !moonowl::markup::standing(
            &blank,
            false,
            moonowl::render::open(&blank).expect("it opens").sealed(),
            None,
        )
        .signed,
        "so there is no signature here for ink to break",
    );
}

/// **What a signature says about itself is read out of it and shown.**
///
/// Four facts, and every one of them certain: that something was actually
/// signed, when it says it was, why, and whether it forbids changes. See
/// [`sign::Seal`] for the three things the assessment expected here that are
/// not obtainable at all — the signer's name among them.
#[test]
fn a_signature_says_when_and_why() {
    let seals = moonowl::render::open(&moonowl::fixture::signed_pdf())
        .expect("it opens")
        .seals();
    assert_eq!(seals.len(), 1);
    assert!(seals[0].filled);
    assert_eq!(seals[0].when, signed_day());
    assert_eq!(seals[0].reason, "I agree to the terms");
    assert_eq!(
        seals[0].says(),
        format!("signed {} · I agree to the terms", signed_day())
    );
}

/// A PDF date is written for a machine and read by a person, and a date that
/// will not parse is handed back as it was written rather than dropped or
/// guessed at.
#[test]
fn a_date_is_shown_in_words_or_as_it_was_written() {
    assert_eq!(sign::in_words("D:20240314093000+01'00'"), signed_day());
    assert_eq!(
        sign::in_words("D:19991231120000Z"),
        day_of("1999-12-31T12:00:00Z")
    );
    // A day with no time stays the day it is, whatever its zone.
    assert_eq!(sign::in_words("D:20240131Z"), "31 January 2024");
    // No `D:`, which a good many writers leave off.
    assert_eq!(sign::in_words("20240101000000"), "1 January 2024");
    // Month 13 is not a month, and the string is the only honest answer left.
    assert_eq!(sign::in_words("D:20241301000000"), "D:20241301000000");
    // And neither is the 31st of February.
    assert_eq!(sign::in_words("D:20240231000000"), "D:20240231000000");
    assert_eq!(sign::in_words("last Tuesday"), "last Tuesday");
    assert_eq!(sign::in_words(""), "");
}

/// A document nobody has been near carries none of this, and asking is not an
/// error.
#[test]
fn an_ordinary_document_carries_no_signatures() {
    assert!(moonowl::render::open(&moonowl::fixture::prose_pdf())
        .expect("it opens")
        .seals()
        .is_empty());
}

/// The day a moment falls on by the reader's own clock, which is what a
/// date with a zone is shown as: 8:30 UTC is still the day before west of
/// UTC−8:30.
fn day_of(rfc3339: &str) -> String {
    (chrono::DateTime::parse_from_rfc3339(rfc3339).expect("a moment"))
        .with_timezone(&chrono::Local)
        .format("%-d %B %Y")
        .to_string()
}

/// The day the fixture's signature was made, `D:20240314093000+01'00'`.
fn signed_day() -> String {
    day_of("2024-03-14T09:30:00+01:00")
}
