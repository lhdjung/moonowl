//! Drawing on a page with the pen or the highlighter: strokes written as
//! `/Ink`, read back as marks, and changed and taken out as marks are.

use moonowl::markup::{self, Nib};
use moonowl::render;

fn readable(name: &str) -> String {
    let dir = std::env::temp_dir().join(format!("moonowl-drawn-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory to write in");
    let path = dir.join("prose.pdf");
    std::fs::copy(moonowl::fixture::prose_pdf(), &path).expect("a copy of the fixture");
    path.to_string_lossy().into_owned()
}

/// Where the one line of a `prose_pdf` page sits down its page, as a
/// fraction of its height.
const LINE: f64 = 0.108;

/// A zigzag along the page's one line, in the page's own points: `size` is
/// the page's.
fn zigzag(size: moonowl::layout::Size) -> Vec<[f64; 2]> {
    let middle = size.height * LINE;
    (0..12)
        .map(|at| {
            [
                size.width * (0.1 + 0.05 * at as f64),
                middle - 4.0 + 8.0 * (at % 2) as f64,
            ]
        })
        .collect()
}

#[test]
fn a_drawing_is_ink_that_reads_back_as_a_mark() {
    let path = readable("ink");
    let size = render::open(&path).expect("opens").size_of(0);
    let width = size.width;
    let line = size.height * LINE;
    let strokes = vec![zigzag(size), vec![[width * 0.8, line + 60.0]]];
    markup::add_drawing(&path, &[(1, strokes, "#3a7bd5".into(), Nib::Pen)], "Reader")
        .expect("drawn");

    let document = render::open(&path).expect("reopens");
    let marks = document.markup();
    assert_eq!(marks.len(), 1, "one drawing on the page is one mark");
    assert_eq!(marks[0].style, markup::Style::Ink);
    assert_eq!(marks[0].color, "#3a7bd5");
    // Boxes along the strokes, not one box round the lot: the zigzag and
    // the dot are apart, and nothing between them is covered.
    assert!(marks[0].quads.len() >= 3, "{:?}", marks[0].quads);
    let covers = |x: f64, y: f64| {
        marks[0].quads.iter().any(|quad| {
            x >= quad.left
                && x <= quad.left + quad.width
                && y >= quad.top
                && y <= quad.top + quad.height
        })
    };
    assert!(covers(width * 0.8, line + 60.0), "the dot is a mark");
    assert_eq!(
        appearance(&path).2,
        [24, 4],
        "and is listed as two points, so that a reader drawing from the list draws it"
    );
    assert!(covers(width * 0.3, line), "so is the zigzag");
    assert!(
        !covers(width * 0.5, line + 30.0),
        "the paper between them is not"
    );
    assert!(
        document.signatures().is_empty(),
        "a drawing is not listed as a signature"
    );
    drop(document);

    // Recoloured and with a comment taken off, it keeps its strokes.
    markup::recolour(&path, 1, marks[0].index, "#d53a3a").expect("recoloured");
    assert!(
        appearance(&path).0.contains("1 J"),
        "a drawing recoloured keeps the appearance drawn for it"
    );
    let again = render::open(&path).expect("reopens").markup();
    assert_eq!(
        (again[0].style, again[0].color.as_str()),
        (markup::Style::Ink, "#d53a3a")
    );
    assert_eq!(
        again[0].quads, marks[0].quads,
        "the strokes stay where they were"
    );
    markup::set_note(&path, 1, again[0].index, "a note", "Reader").expect("noted");
    markup::set_note(&path, 1, again[0].index, "", "Reader").expect("unnoted");
    let again = render::open(&path).expect("reopens").markup();
    assert_eq!(again[0].quads, marks[0].quads);
    assert!(again[0].note.is_empty());
    assert!(
        markup::restyle(&path, 1, again[0].index, markup::Style::Highlight).is_err(),
        "a drawing does not become a highlight"
    );

    markup::remove(&path, 1, again[0].index).expect("taken out");
    assert!(render::open(&path).expect("reopens").markup().is_empty());
}

/// The first drawing as the file has it: its normal appearance's content,
/// whether its resources multiply it into the page, and how many numbers
/// each stroke has in its `/InkList`.
fn appearance(path: &str) -> (String, bool, Vec<usize>) {
    use lopdf::Object;
    let file = lopdf::Document::load(path).expect("lopdf reads it");
    let page = *file.get_pages().get(&1).expect("a first page");
    let annotations = file.get_dictionary(page).unwrap().get(b"Annots").unwrap();
    let annotations = file.dereference(annotations).unwrap().1.as_array().unwrap();
    let ink = (annotations.iter())
        .map(|at| file.dereference(at).unwrap().1.as_dict().unwrap())
        .find(|mark| mark.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Ink"))
        .expect("an /Ink on the page");
    let listed = (ink
        .get(b"InkList")
        .and_then(Object::as_array)
        .expect("strokes")
        .iter())
    .map(|stroke| stroke.as_array().map_or(0, Vec::len))
    .collect();
    let normal = ink.get(b"AP").expect("the drawing has an appearance");
    let normal = file.dereference(normal).unwrap().1.as_dict().unwrap();
    let stream = file.dereference(normal.get(b"N").unwrap()).unwrap().1;
    let stream = stream.as_stream().expect("a normal appearance");
    let content = stream
        .decompressed_content()
        .unwrap_or_else(|_| stream.content.clone());
    let dictionary = |object: &Object| {
        file.dereference(object)
            .ok()
            .and_then(|(_, object)| object.as_dict().ok().cloned())
    };
    let multiplies = (stream.dict.get(b"Resources").ok())
        .and_then(dictionary)
        .and_then(|resources| resources.get(b"ExtGState").ok().and_then(dictionary))
        .is_some_and(|states| {
            states.iter().any(|(_, state)| {
                dictionary(state).is_some_and(|state| {
                    state.get(b"BM").and_then(Object::as_name).ok() == Some(b"Multiply")
                })
            })
        });
    (
        String::from_utf8_lossy(&content).into_owned(),
        multiplies,
        listed,
    )
}

/// The highlighter is multiplied into the page, so the type under it stays
/// as dark as it was, and its round ends and corners keep a wide stroke that
/// doubles back on itself from growing spikes.
#[test]
fn the_highlighter_leaves_the_type_under_it_dark() {
    let path = readable("highlighter");
    let size = render::open(&path).expect("opens").size_of(0);
    let (width, line) = (size.width, size.height * LINE);
    let (wide, high) = (600u32, (600.0 * size.height / size.width) as u32);
    let draw = || {
        (render::open(&path).expect("opens"))
            .render_owned(0, wide, high, moonowl::layout::View::WHOLE)
            .expect("drawn")
            .bgra
            .to_vec()
    };
    let plain = draw();
    markup::add_drawing(
        &path,
        &[(1, vec![zigzag(size)], "#f7df8b".into(), Nib::Highlighter)],
        "",
    )
    .expect("drawn");
    let (content, multiplies, _) = appearance(&path);
    assert!(
        content.contains("1 J") && content.contains("1 j"),
        "the strokes have round ends and corners: {content}"
    );
    assert!(multiplies, "the highlighter multiplies");
    let bytes = std::fs::read(&path).expect("the file");
    assert!(String::from_utf8_lossy(&bytes).contains("moonowl-ink-highlighter"));

    // Two points either side of the zigzag's middle are under the stroke all
    // along it. There, the paper becomes the highlighter's colour and the
    // type stays as dark as it was. pdfium draws in blue, green, red order.
    let drawn = draw();
    let scale = wide as f64 / size.width;
    let row = |y: f64| (y * scale) as usize;
    let (left, right) = (
        (width * 0.2 * scale) as usize,
        (width * 0.6 * scale) as usize,
    );
    let band: Vec<usize> = (row(line - 2.0)..row(line + 2.0))
        .flat_map(|y| (left..right).map(move |x| (y * wide as usize + x) * 4))
        .collect();
    let dark = |p: &[u8]| p[0].max(p[1]).max(p[2]) < 60;
    let type_under: Vec<usize> = (band.iter().copied())
        .filter(|&at| dark(&plain[at..at + 4]))
        .collect();
    assert!(!type_under.is_empty(), "there is type under the stroke");
    assert!(
        band.iter()
            .any(|&at| drawn[at + 2] > 200 && drawn[at] < 180 && !dark(&plain[at..at + 4])),
        "the paper under the stroke is yellow"
    );
    assert!(
        (type_under.iter()).all(|&at| drawn[at..at + 3].iter().max() < Some(&100)),
        "and the type under it is still dark"
    );
}

use moonowl::harness::{Options, Reader};

fn open(path: &str) -> Reader {
    Reader::open_with(path, Options::default())
}

/// The pen comes out from a page's right-click, draws while it is out, and
/// writes nothing until it is put away.
#[test]
fn the_pen_draws_and_done_writes_the_drawing() {
    let path = readable("pen");
    let mut reader = open(&path);
    reader.right_click_on_page(1, (0.5, 0.5));
    reader.click(".menu.context [data-item='draw']");
    assert!(
        reader.harness.query(".draw-bar").is_some(),
        "the pen's bar is up"
    );
    assert!(
        reader.harness.query(".draw-undo").is_none(),
        "with nothing to undo yet"
    );

    reader.sweep_page(1, (0.2, 0.3), (0.6, 0.4));
    assert!(
        reader.harness.query(".ink polyline").is_some(),
        "the stroke is drawn over the page"
    );
    assert!(
        reader.harness.query_all(".selected").is_empty(),
        "and nothing is selected by it"
    );
    assert!(
        render::open(&path).expect("opens").markup().is_empty(),
        "nothing is written while the pen is out"
    );

    // Undo takes the stroke back, and a second one stays.
    reader.press_chord("mod+z");
    assert!(reader.harness.query(".ink polyline").is_none());
    reader.sweep_page(1, (0.2, 0.6), (0.5, 0.7));
    reader.click(".draw-nib[data-nib='Highlighter']");
    reader.sweep_page(1, (0.2, 0.8), (0.5, 0.8));
    reader.click(".draw-done");
    assert!(
        reader.harness.query(".draw-bar").is_none(),
        "Done puts the pen away"
    );
    assert!(
        reader.harness.query(".ink polyline").is_some(),
        "the strokes stay on the page until pdfium has drawn them"
    );
    reader.later(1.0);
    assert!(
        reader.harness.query(".ink polyline").is_some(),
        "and the page has not been drawn again yet"
    );
    reader.screenshot();
    reader.later(0.1);
    assert!(reader.harness.query(".ink polyline").is_none());

    // A stroke keeps the nib it was drawn with: the pen's and the
    // highlighter's are two drawings.
    let marks = render::open(&path).expect("reopens").markup();
    assert_eq!(marks.len(), 2);
    assert!(marks.iter().all(|mark| mark.style == markup::Style::Ink));
    let bytes = std::fs::read(&path).expect("the file");
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("moonowl-ink-highlighter") && text.contains("moonowl-ink-pen"));
    reader.press_chord("mod+b");
    reader.click("[data-tab=\"contents\"]");
    assert_eq!(
        reader.harness.query_all(".markup-row").len(),
        2,
        "the drawings are listed with the marks"
    );

    // And they come out as a highlight does, with undo.
    reader.press_chord("mod+z");
    assert!(render::open(&path).expect("reopens").markup().is_empty());
}

/// A drawing written while one before it waits for its page to be drawn
/// again leaves the earlier one's strokes over the page too.
#[test]
fn a_second_drawing_keeps_the_first_over_the_page() {
    let path = readable("second");
    let mut reader = open(&path);
    for top in [0.3, 0.6] {
        reader.right_click_on_page(1, (0.5, 0.5));
        reader.click(".menu.context [data-item='draw']");
        reader.sweep_page(1, (0.2, top), (0.6, top + 0.1));
        reader.click(".draw-done");
        reader.settle();
    }
    assert_eq!(render::open(&path).expect("opens").markup().len(), 2);
    assert_eq!(
        reader.harness.query_all(".ink polyline").len(),
        2,
        "both drawings stay until pdfium has drawn them"
    );
    reader.screenshot();
    reader.later(0.1);
    assert!(reader.harness.query(".ink polyline").is_none());
}

/// Undo while a stroke is being drawn takes that stroke back, and the rest
/// of the drag draws nothing, rather than carrying on the stroke before it.
#[test]
fn undo_during_a_stroke_ends_it() {
    let path = readable("undo-running");
    let mut reader = open(&path);
    reader.right_click_on_page(1, (0.5, 0.5));
    reader.click(".menu.context [data-item='draw']");
    reader.sweep_page(1, (0.2, 0.3), (0.6, 0.4));
    let before = reader.attribute_all(".ink polyline", "points");
    assert_eq!(before.len(), 1);

    let (from, to) = (
        reader.point_on(1, (0.2, 0.6)),
        reader.point_on(1, (0.6, 0.7)),
    );
    reader.harness.mouse_down_at(from.0, from.1);
    reader.carry(from.0 + 5.0, from.1 + 5.0);
    reader.press_chord("mod+z");
    reader.carry(to.0, to.1);
    reader.harness.mouse_up_at(to.0, to.1);
    reader.settle();
    assert_eq!(
        reader.attribute_all(".ink polyline", "points"),
        before,
        "the first stroke is as it was"
    );
}

/// A stroke over a note draws, and opens neither the note nor the comment.
#[test]
fn the_pen_opens_no_notes() {
    let dir = std::env::temp_dir().join(format!("moonowl-drawn-{}-notes", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory to write in");
    let path = dir.join("notes.pdf");
    std::fs::copy(moonowl::fixture::notes_pdf(), &path).expect("a copy of the fixture");
    let mut reader = Reader::open_with(
        &path.to_string_lossy(),
        Options {
            width: 600,
            ..Options::default()
        },
    );
    reader.right_click_on_page(1, (0.5, 0.5));
    reader.click(".menu.context [data-item='draw']");
    reader.click(".note-spot");
    reader.click(".note-line");
    assert!(reader.harness.query(".note-card").is_none());
    assert!(reader.harness.query(".mark-note").is_none());
    assert!(
        reader.harness.query(".draw-bar").is_some(),
        "the pen is still out"
    );
}

/// A drawing the document refuses stays out with the pen, to be written
/// again, and once refused it does not keep the window open.
#[test]
fn a_refused_drawing_stays_on_the_page() {
    use moonowl::app::Ask;
    let path = readable("refused");
    let mut reader = open(&path);
    reader.right_click_on_page(1, (0.5, 0.5));
    reader.click(".menu.context [data-item='draw']");
    reader.sweep_page(1, (0.2, 0.3), (0.6, 0.4));
    let aside = format!("{path}.aside");
    std::fs::rename(&path, &aside).expect("moved away");
    reader.click(".draw-done");
    assert!(
        reader.harness.query(".draw-bar").is_some(),
        "the pen is still out"
    );
    assert!(reader.harness.query(".ink polyline").is_some());
    assert!(
        reader
            .state()
            .notice
            .ends_with("The drawing is still on the page."),
        "{}",
        reader.state().notice
    );

    std::fs::rename(&aside, &path).expect("moved back");
    reader.click(".draw-done");
    assert_eq!(render::open(&path).expect("reopens").markup().len(), 1);

    reader.right_click_on_page(1, (0.5, 0.5));
    reader.click(".menu.context [data-item='draw']");
    reader.sweep_page(1, (0.2, 0.6), (0.6, 0.7));
    std::fs::rename(&path, &aside).expect("moved away");
    reader.press_chord("mod+w");
    reader.settle();
    assert!(
        reader.asks().is_empty(),
        "the first close writes the drawing"
    );
    assert!(reader.harness.query(".draw-bar").is_some());
    reader.press_chord("mod+w");
    reader.settle();
    assert_eq!(reader.asks(), [Ask::Close], "the second lets it go");
}

/// "Redact…" with strokes drawn and not yet written keeps them: it waits
/// for a write under way, writes them, and boxes areas once they are in.
#[test]
fn redacting_keeps_the_drawing() {
    let path = readable("redacting");
    let mut reader = open(&path);
    reader.right_click_on_page(1, (0.5, 0.5));
    reader.click(".menu.context [data-item='draw']");
    reader.sweep_page(1, (0.2, 0.3), (0.6, 0.4));
    reader.while_writing(|reader| {
        reader.document_changed(&path);
        reader.right_click_on_page(1, (0.5, 0.5));
        reader.click(".menu.context [data-item='redact']");
        assert!(reader.harness.query(".draw-cancel").is_none());
    });
    assert!(reader.harness.query(".ink polyline").is_some());

    reader.right_click_on_page(1, (0.5, 0.5));
    reader.click(".menu.context [data-item='redact']");
    assert_eq!(render::open(&path).expect("reopens").markup().len(), 1);
    reader.right_click_on_page(1, (0.5, 0.5));
    reader.click(".menu.context [data-item='redact']");
    assert!(reader.harness.query(".draw-cancel").is_some());
}

/// A new draft on disk puts away what was drawn and not yet written, since
/// its places are on the pages that have gone.
#[test]
fn a_new_draft_puts_the_drawing_away() {
    let path = readable("new-draft");
    let mut reader = open(&path);
    for item in ["draw", "redact"] {
        reader.right_click_on_page(1, (0.5, 0.5));
        reader.click(&format!(".menu.context [data-item='{item}']"));
        reader.sweep_page(1, (0.2, 0.3), (0.6, 0.4));
        std::fs::copy(moonowl::fixture::notes_pdf(), &path).expect("a new draft");
        reader.document_changed(&path);
        assert!(reader.harness.query(".draw-bar").is_none(), "{item}");
        assert!(reader.harness.query(".ink").is_none(), "{item}");
        assert!(
            reader
                .state()
                .notice
                .starts_with("The document changed on disk"),
            "{item}: {}",
            reader.state().notice
        );
        std::fs::copy(moonowl::fixture::prose_pdf(), &path).expect("the first draft");
        reader.document_changed(&path);
    }
    assert!(render::open(&path).expect("reopens").markup().is_empty());
}

/// Escape puts the pen away too, and writes what was drawn; a pen put away
/// with nothing drawn writes nothing.
#[test]
fn escape_puts_the_pen_away() {
    let path = readable("escape");
    let before = std::fs::read(&path).expect("the file");
    let mut reader = open(&path);
    reader.right_click_on_page(1, (0.5, 0.5));
    reader.click(".menu.context [data-item='draw']");
    reader.press("Escape");
    assert!(reader.harness.query(".draw-bar").is_none());
    assert_eq!(std::fs::read(&path).expect("the file"), before);

    reader.right_click_on_page(1, (0.5, 0.5));
    reader.click(".menu.context [data-item='draw']");
    reader.sweep_page(1, (0.2, 0.3), (0.6, 0.4));
    reader.press("Escape");
    assert_eq!(render::open(&path).expect("reopens").markup().len(), 1);
}

/// A drawing clicked on opens its menu, which offers the pen's colours but no
/// other kinds of mark, and a click on the paper beside it opens nothing.
#[test]
fn a_drawing_opens_its_menu_only_near_its_strokes() {
    let path = readable("menu");
    let mut reader = open(&path);
    reader.right_click_on_page(1, (0.5, 0.5));
    reader.click(".menu.context [data-item='draw']");
    reader.sweep_page(1, (0.2, 0.5), (0.6, 0.5));
    reader.click(".draw-done");
    reader.later(1.0);

    reader.click_on_page(1, (0.4, 0.7));
    assert!(reader.harness.query(".mark-popover").is_none());
    reader.click_on_page(1, (0.4, 0.5));
    assert!(reader.harness.query(".mark-popover").is_some());
    assert!(reader.harness.query(".mark-styles").is_none());
    assert_eq!(reader.harness.query_all(".mark-swatch").len(), 9);
}

/// Strokes drawn while another document opens were drawn on the one put
/// down, and go with it.
#[test]
fn a_drawing_goes_with_the_document_put_down() {
    let path = readable("put-down");
    let other = path.replace("prose.pdf", "other.pdf");
    std::fs::copy(&path, &other).expect("a second document");
    let mut reader = open(&path);
    reader.while_opening(|reader| {
        reader.hand_over(&other);
        reader.right_click_on_page(1, (0.5, 0.5));
        reader.click(".menu.context [data-item='draw']");
        reader.sweep_page(1, (0.2, 0.3), (0.6, 0.4));
        assert!(reader.harness.query(".ink polyline").is_some());
    });
    assert!(reader.harness.query(".draw-bar").is_none());
    assert!(reader.harness.query(".ink polyline").is_none());
}

/// A drawing is listed by its page, not by scraps of the words its stroke
/// crosses, which are not the words it marks.
#[test]
fn a_drawing_is_listed_by_its_page() {
    let path = readable("listed");
    let mut reader = open(&path);
    reader.right_click_on_page(1, (0.5, 0.5));
    reader.click(".menu.context [data-item='draw']");
    reader.sweep_page(1, (0.05, LINE as f32), (0.6, LINE as f32));
    reader.click(".draw-done");
    reader.settle();
    reader.press_chord("mod+b");
    reader.click("[data-tab=\"contents\"]");
    let row = reader.harness.text_content(".markup-row .mark-go");
    assert!(row.trim().starts_with("Page 1"), "{row:?}");
}

/// On a page the file turns, a drawing is drawn where it was drawn on the
/// page as it is seen, and reads back there.
#[test]
fn a_drawing_on_a_turned_page_reads_back_where_it_was_drawn() {
    for turn in [90, 180, 270] {
        let dir = std::env::temp_dir().join(format!(
            "moonowl-drawn-{}-turned-{turn}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("a directory to write in");
        let path = dir.join("turned.pdf");
        std::fs::copy(moonowl::fixture::turned_pdf(turn), &path).expect("a copy");
        let path = path.to_string_lossy().into_owned();
        let size = render::open(&path).expect("opens").size_of(0);
        let strokes = vec![vec![
            [size.width * 0.2, size.height * 0.3],
            [size.width * 0.6, size.height * 0.3],
        ]];
        markup::add_drawing(&path, &[(1, strokes, "#3a7bd5".into(), Nib::Pen)], "Reader")
            .expect("drawn");
        let marks = render::open(&path).expect("reopens").markup();
        assert_eq!(marks.len(), 1, "at {turn}");
        let covers = |x: f64, y: f64| {
            marks[0].quads.iter().any(|quad| {
                x >= quad.left
                    && x <= quad.left + quad.width
                    && y >= quad.top
                    && y <= quad.top + quad.height
            })
        };
        for x in [0.2, 0.4, 0.6] {
            assert!(
                covers(size.width * x, size.height * 0.3),
                "{x} at {turn}: {:?}",
                marks[0].quads
            );
        }
        assert!(!covers(size.width * 0.4, size.height * 0.6), "at {turn}");

        // And pdfium draws it there, upright as the page is seen.
        let (wide, high) = (600u32, (600.0 * size.height / size.width) as u32);
        let drawn = (render::open(&path).expect("opens"))
            .render_owned(0, wide, high, moonowl::layout::View::WHOLE)
            .expect("drawn")
            .bgra
            .to_vec();
        let blue_near = |x: f64, y: f64| {
            let (x, y) = ((x * wide as f64) as i64, (y * high as f64) as i64);
            (y - 4..=y + 4).any(|row| {
                let at =
                    ((row.clamp(0, high as i64 - 1) as usize) * wide as usize + x as usize) * 4;
                let (b, r) = (drawn[at] as i32, drawn[at + 2] as i32);
                b > r + 60
            })
        };
        for x in [0.3, 0.4, 0.5] {
            assert!(blue_near(x, 0.3), "drawn at {x}, 0.3 at {turn}");
        }
        assert!(!blue_near(0.4, 0.6), "nothing at 0.4, 0.6 at {turn}");
    }
}

/// A second drawing that is refused does not leave the strokes of the first
/// over the page, which has them in it by then.
#[test]
fn a_refused_second_drawing_lets_the_first_go() {
    let path = readable("second-refused");
    let mut reader = open(&path);
    let draw = |reader: &mut Reader, top: f32| {
        reader.right_click_on_page(1, (0.5, 0.5));
        reader.click(".menu.context [data-item='draw']");
        reader.sweep_page(1, (0.2, top), (0.6, top + 0.1));
    };
    draw(&mut reader, 0.3);
    reader.click(".draw-done");
    draw(&mut reader, 0.6);
    let aside = format!("{path}.aside");
    std::fs::rename(&path, &aside).expect("moved away");
    reader.click(".draw-done");
    std::fs::rename(&aside, &path).expect("moved back");
    assert!(reader.harness.query(".draw-bar").is_some(), "refused");
    assert_eq!(reader.harness.query_all(".ink polyline").len(), 2);

    reader.screenshot();
    reader.later(5.0);
    assert_eq!(
        reader.harness.query_all(".ink polyline").len(),
        1,
        "only the drawing not yet written is shown over the page"
    );
}

/// **The pen has dark inks to write with** before the palette's colours, and
/// starts in the first of them. The highlighter, whose strokes lie over the
/// words, has only the palette's.
#[test]
fn the_pen_has_dark_inks() {
    let path = readable("inks");
    let mut reader = Reader::open(&path);
    reader.right_click_on_page(1, (0.5, 0.5));
    reader.click(".menu.context [data-item='draw']");
    let offered = |reader: &Reader| reader.attribute_all(".draw-swatch", "data-colour");
    let chosen = |reader: &Reader| reader.attribute_all(".draw-swatch.on", "data-colour");
    assert_eq!(offered(&reader).len(), 9);
    assert_eq!(offered(&reader)[..3], markup::PEN_INKS);
    assert_eq!(chosen(&reader), [markup::PEN_INKS[0]]);
    reader.click_nth(".draw-swatch", 2);
    reader.click(".draw-nib[data-nib='Highlighter']");
    assert_eq!(offered(&reader).len(), 6);
    assert_eq!(chosen(&reader), offered(&reader)[..1]);
    reader.click(".draw-nib[data-nib='Pen']");
    assert_eq!(
        chosen(&reader),
        [markup::PEN_INKS[2]],
        "the pen keeps its ink"
    );
    reader.sweep_page(1, (0.2, 0.3), (0.6, 0.35));
    reader.click(".draw-done");
    reader.settle();
    let marks = render::open(&path).expect("reopens").markup();
    assert_eq!(marks[0].color, markup::PEN_INKS[2]);

    // Its own menu offers them too, so that one ink can become another.
    reader.click_on_page(1, (0.4, 0.325));
    let swatches = reader.attribute_all(".mark-popover .mark-swatch", "data-colour");
    assert_eq!(swatches[..3], markup::PEN_INKS);
}
