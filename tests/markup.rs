//! Marking a passage, what lands in the file, and taking it out again.

use moonowl::markup;
use moonowl::render::{self, PageSource, Rect};

/// A copy of the plain fixture, in a directory of this test's own: everything
/// here writes to the document, and the fixtures are shared.
fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("moonowl-markup-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory to write in");
    let path = dir.join("marked.pdf");
    moonowl::fixture::draft(&path, 3);
    path
}

/// The first line of a page, as rectangles.
fn first_line(document: &std::sync::Arc<dyn PageSource>, page: usize) -> (Vec<Rect>, String) {
    let text = document.text_of(page - 1);
    let end = text.chars.len().min(12);
    (text.quads(0, end), text.chars[..end].iter().collect())
}

#[test]
fn a_marked_passage_is_a_highlight_in_the_file() {
    let path = scratch("written");
    let document = render::open(path.to_str().unwrap()).expect("the fixture opens");
    let (quads, words) = first_line(&document, 1);
    assert!(!quads.is_empty(), "the fixture has text on its first page");
    assert!(document.markup().is_empty(), "and no markup in it yet");
    drop(document);

    markup::add(
        path.to_str().unwrap(),
        &[(1, quads.clone())],
        "#ffd60a",
        "Moonowl",
    )
    .expect("the highlight is written");

    // Read back through a second open, which is the only thing that proves it
    // is in the *file* rather than in a list this process is holding.
    let again = render::open(path.to_str().unwrap()).expect("the document reopens");
    let marks = again.markup();
    assert_eq!(marks.len(), 1);
    assert_eq!(marks[0].page, 1);
    assert_eq!(marks[0].color, "#ffd60a");
    assert_eq!(marks[0].quads.len(), quads.len(), "one run per line");
    // The words under it, read off the page rather than out of the file — see
    // `markup::quote_under`, and the reason no quote is written.
    let quoted = markup::quote_under(&again.text_of(0), &marks[0].quads);
    assert_eq!(
        quoted,
        words.trim(),
        "the mark covers the words it was given"
    );
}

#[test]
fn the_mark_is_where_the_words_are() {
    // Not merely present: in the right place, which is the half a round trip
    // through the file cannot show on its own. pdfium counts from the bottom
    // of a page and everything in this crate counts from the top, so a flip
    // done once too often is a mark that lands mirrored down the page — and
    // it would still read back as one highlight with the right colour.
    let path = scratch("placed");
    let document = render::open(path.to_str().unwrap()).expect("the fixture opens");
    let (quads, _) = first_line(&document, 1);
    let wanted = quads[0];
    drop(document);

    markup::add(
        path.to_str().unwrap(),
        &[(1, quads.clone())],
        "#7bed9f",
        "Moonowl",
    )
    .expect("written");
    let again = render::open(path.to_str().unwrap()).expect("reopened");
    let landed = again.markup()[0].quads[0];
    assert!(
        (landed.left - wanted.left).abs() < 0.5
            && (landed.top - wanted.top).abs() < 0.5
            && (landed.width - wanted.width).abs() < 0.5
            && (landed.height - wanted.height).abs() < 0.5,
        "the run came back as {landed:?}, and it was drawn at {wanted:?}",
    );
}

#[test]
fn a_highlight_already_in_the_file_can_be_taken_out() {
    // An annotation already in the document comes out in one call, and this
    // is the test that says so.
    let path = scratch("removed");
    let name = path.to_str().unwrap().to_string();
    let document = render::open(&name).expect("the fixture opens");
    let (first, _) = first_line(&document, 1);
    let (second, _) = first_line(&document, 2);
    drop(document);

    markup::add(&name, &[(1, first.clone())], "#ffd60a", "Moonowl").expect("the first is written");
    markup::add(&name, &[(2, second.clone())], "#74c0fc", "Moonowl")
        .expect("the second is written");
    let marks = render::open(&name).expect("reopened").markup();
    assert_eq!(marks.len(), 2);

    markup::remove(&name, 1, marks[0].index).expect("the first comes out");
    let left = render::open(&name).expect("reopened").markup();
    assert_eq!(left.len(), 1, "one of them went and the other stayed");
    assert_eq!(left[0].page, 2);
    assert_eq!(left[0].color, "#74c0fc");

    markup::remove(&name, 2, left[0].index).expect("and so does the other");
    assert!(render::open(&name).expect("reopened").markup().is_empty());
}

#[test]
fn nothing_is_left_beside_the_document() {
    // The reader's folder is theirs: after two writes it holds the document
    // alone.
    let path = scratch("beside");
    let name = path.to_str().unwrap().to_string();
    let document = render::open(&name).expect("opens");
    let (quads, _) = first_line(&document, 1);
    drop(document);

    markup::add(&name, &[(1, quads.clone())], "#ffd60a", "Moonowl").expect("written");
    markup::add(&name, &[(2, quads)], "#ffd60a", "Moonowl").expect("written again");
    let left: Vec<_> = std::fs::read_dir(path.parent().unwrap())
        .expect("the folder")
        .map(|entry| entry.expect("an entry").file_name())
        .collect();
    assert_eq!(left, vec![std::ffi::OsString::from("marked.pdf")]);
}

#[test]
fn the_mark_is_drawn_on_the_page() {
    // pdfium generates the appearance stream for a markup annotation that has
    // none — `GenerateHighlightAP` in `cpdf_generateap.cpp` — so a highlight
    // created through `FPDFPage_CreateAnnot` and saved is one every other
    // reader draws too. Nothing in this crate asks it to: annotations are on
    // by default in `PdfRenderConfig`, which is the whole of why a mark is
    // pixels on the page here rather than a rectangle this reader lays over
    // it. That is the one place markup parts company with the search hits and
    // the selection beside it, and it is the right way round: a mark is in
    // the document, and the document is what pdfium draws.
    let path = scratch("drawn");
    let name = path.to_str().unwrap().to_string();
    let document = render::open(&name).expect("opens");
    let (quads, _) = first_line(&document, 1);
    let size = document.size_of(0);
    let (width, height) = (size.width.round() as u32, size.height.round() as u32);
    let view = moonowl::layout::View::WHOLE;
    let sample = |document: &std::sync::Arc<dyn PageSource>| {
        let mut pixel = [0u8; 3];
        let at = (
            (quads[0].left + quads[0].width / 2.0).round() as u32,
            (quads[0].top + quads[0].height / 2.0).round() as u32,
        );
        document
            .render(0, width, height, view, &mut |bitmap| {
                let start = ((at.1 * bitmap.width + at.0) * 4) as usize;
                pixel.copy_from_slice(&bitmap.bgra[start..start + 3]);
            })
            .expect("the page draws");
        pixel
    };
    let before = sample(&document);
    drop(document);

    markup::add(&name, &[(1, quads.clone())], "#ffd60a", "Moonowl").expect("written");
    let after = sample(&render::open(&name).expect("reopened"));
    assert_ne!(before, after, "the page under the mark changed");
    // BGRA, as `Bitmap` says and as `render` asks for — see `pdfium.rs`: the
    // mark is `#ffd60a`, a yellow light enough to go in as it is, so what
    // comes back is high in the last two channels and low in the first.
    assert!(
        after[2] > 200 && after[1] > 180 && after[0] < 60,
        "the pixel came back as {after:?}, which is not the colour it was marked in",
    );

    // And another colour, which is drawn too: a `/C` changed under an
    // appearance stream is a file that says green and a page that shows red.
    let was = render::open(&name).expect("reopened").markup()[0].clone();
    // Green, because a blue black type reads on is no longer pure blue.
    markup::recolour(&name, 1, was.index, "#00ff00").expect("recoloured");
    let again = render::open(&name).expect("reopened");
    let marks = again.markup();
    assert_eq!(
        marks.len(),
        1,
        "the old mark came out as the new one went in"
    );
    assert_eq!(marks[0].color, "#00ff00");
    assert_eq!(marks[0].quads, was.quads, "over the same words");
    let green = sample(&again);
    assert!(
        green[1] > 200 && green[0] < 60 && green[2] < 60,
        "the pixel came back as {green:?} after the mark was made green",
    );
}

#[test]
fn a_dark_mark_goes_in_light_enough_to_read_through() {
    // Every reader multiplies a highlight into the page, so a black one is
    // black words on black in Preview too. What goes in is lifted off the
    // ink instead, and a colour that already reads is left as it was.
    let path = scratch("dark");
    let name = path.to_str().unwrap().to_string();
    let (quads, _) = first_line(&render::open(&name).expect("opens"), 1);
    markup::add(&name, &[(1, quads)], "#000000", "Moonowl").expect("written");
    let written = render::open(&name).expect("reopened").markup()[0]
        .color
        .clone();
    let rgb = moonowl::palette::read_colour(&written).expect("a colour");
    assert!(
        moonowl::palette::contrast_ratio(rgb, [0; 3]) >= moonowl::palette::MARK_READS,
        "a black mark went in as {written}, which black type does not read on",
    );
    assert_eq!(moonowl::palette::offered("#ff6b6b"), "#ff6b6b");
}

/// **A dark line keeps its colour, and is lightened only when it becomes a
/// highlight**, which lies under the words.
#[test]
fn a_dark_line_made_a_highlight_is_lightened() {
    let path = scratch("dark-line");
    let name = path.to_str().unwrap().to_string();
    let (quads, _) = first_line(&render::open(&name).expect("opens"), 1);
    markup::add_noted(
        &name,
        &[(1, quads)],
        "#1c3d8f",
        markup::Style::Underline,
        "",
        "",
    )
    .expect("written");
    let colour = || {
        render::open(&name).expect("reopened").markup()[0]
            .color
            .clone()
    };
    assert!(colour().eq_ignore_ascii_case("#1c3d8f"), "{}", colour());
    markup::restyle(&name, 1, 0, markup::Style::Highlight).expect("restyled");
    let rgb = moonowl::palette::read_colour(&colour()).expect("a colour");
    assert!(
        moonowl::palette::contrast_ratio(rgb, [0; 3]) >= moonowl::palette::MARK_READS,
        "the underline became a highlight in {}, which black type does not read on",
        colour()
    );
}

/// **An underline made into a highlight has its lines meet**, as a new
/// highlight's do, so the colour is not laid down twice between them.
#[test]
fn an_underline_made_a_highlight_has_its_lines_meet() {
    let path = scratch("lines-meet");
    let name = path.to_str().unwrap().to_string();
    let run = |top| Rect {
        left: 72.0,
        top,
        width: 200.0,
        height: 14.0,
    };
    markup::add_noted(
        &name,
        &[(1, vec![run(100.0), run(110.0)])],
        "#1c3d8f",
        markup::Style::Underline,
        "",
        "",
    )
    .expect("written");
    markup::restyle(&name, 1, 0, markup::Style::Highlight).expect("restyled");
    let mark = render::open(&name).expect("reopened").markup()[0].clone();
    assert_eq!(mark.style, markup::Style::Highlight);
    let (upper, lower) = (mark.quads[0], mark.quads[1]);
    assert!(
        (upper.top + upper.height - lower.top).abs() < 0.01,
        "the lines overlap or leave a gap: {upper:?}, {lower:?}"
    );
}

/// **A highlight made into an underline gets its lines' whole runs back**,
/// which the highlight had cut short where its lines met, or the line
/// would be drawn too high.
#[test]
fn a_highlight_made_an_underline_has_its_whole_runs() {
    use lopdf::dictionary;
    let path = scratch("whole-runs");
    let name = path.to_str().unwrap().to_string();
    // Two lines set so tightly that their runs overlap.
    let mut document = lopdf::Document::with_version("1.7");
    let font = document.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
    });
    let content = document.add_object(lopdf::Stream::new(
        dictionary! {},
        b"BT /F1 18 Tf 72 700 Td (Typography gyp) Tj 0 -15 Td (Height Tall) Tj ET".to_vec(),
    ));
    let pages = document.new_object_id();
    let page = document.add_object(dictionary! {
        "Type" => "Page", "Parent" => pages, "Contents" => content,
        "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
        "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } },
    });
    document.objects.insert(
        pages,
        dictionary! { "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1 }.into(),
    );
    let catalog = document.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages });
    document.trailer.set("Root", catalog);
    document.save(&path).expect("written");

    let text = render::open(&name).expect("opens").text_of(0);
    let runs = text.quads(0, text.chars.len());
    assert_eq!(runs.len(), 2, "{runs:?}");
    assert!(
        runs[0].top + runs[0].height > runs[1].top,
        "the runs overlap: {runs:?}"
    );
    markup::add_noted(
        &name,
        &[(1, runs.clone())],
        "#ffd400",
        markup::Style::Highlight,
        "",
        "",
    )
    .expect("written");
    markup::restyle(&name, 1, 0, markup::Style::Underline).expect("restyled");
    let mark = render::open(&name).expect("reopened").markup()[0].clone();
    assert_eq!(mark.style, markup::Style::Underline);
    for (quad, run) in mark.quads.iter().zip(&runs) {
        assert!(
            (quad.top - run.top).abs() < 0.01 && (quad.height - run.height).abs() < 0.01,
            "{quad:?} is not {run:?}"
        );
    }
}

/* ------------------------------------------------------------ the gesture */

use moonowl::harness::{Options, Reader};

/// A copy of the prose fixture — one line of type near the top of each of six
/// pages — in a directory of this test's own, because every test below writes
/// to the document it opens.
fn readable(name: &str) -> String {
    let dir = std::env::temp_dir().join(format!("moonowl-marked-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory to write in");
    let path = dir.join("prose.pdf");
    std::fs::copy(moonowl::fixture::prose_pdf(), &path).expect("a copy of the fixture");
    path.to_string_lossy().into_owned()
}

/// Where the one line of a `prose_pdf` page sits inside its box. `select.rs`
/// works the same number out the same way.
const LINE: f32 = 0.108;

fn open(path: &str) -> Reader {
    Reader::open_with(path, Options::default())
}

#[test]
fn the_swatches_have_a_way_out_that_keeps_the_selection() {
    let mut reader = open(&readable("closed"));
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    assert!(reader.harness.query(".markup-popover").is_some());
    reader.click(".markup-close");
    assert!(
        reader.harness.query(".markup-popover").is_none(),
        "the × puts the swatches away"
    );
    assert!(
        !reader.harness.query_all(".selected").is_empty(),
        "and leaves the passage selected"
    );
}

#[test]
fn the_swatches_offer_to_copy_the_passage() {
    let mut reader = open(&readable("copied"));
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-copy");
    assert_eq!(reader.copied(), vec!["A needle in the first page."]);
    assert_eq!(reader.state().notice, "Copied.");
}

/// **A word or two can be looked up**, and a whole sentence is not
/// offered.
#[test]
fn the_swatches_offer_to_look_up_a_word() {
    let mut reader = open(&readable("looked-up"));
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    assert!(reader.harness.query(".markup-look-up").is_none());
    reader.sweep_page(1, (0.10, LINE), (0.20, LINE));
    reader.click(".markup-look-up");
    let address = reader.opened().pop().expect("an address");
    let looked_up = if cfg!(target_os = "macos") {
        "dict://A%20needle"
    } else {
        "https://duckduckgo.com/?q=define+A%20needle"
    };
    assert_eq!(address, looked_up);
    assert!(reader.harness.query(".markup-popover").is_none());
}

#[test]
fn the_swatches_wait_to_be_asked_for_when_the_setting_says_so() {
    let options = Options {
        settings: vec![("offer_highlight_on_select".into(), serde_json::json!(false))],
        ..Options::default()
    };
    let mut reader = Reader::open_with(&readable("unoffered"), options);
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    assert!(reader.harness.query(".markup-popover").is_none());
    assert!(!reader.harness.query_all(".selected").is_empty());
}

/// **The picker's knob goes where the pointer goes**, short of the dark that
/// black type cannot be read on. Across the foot of the square the colour
/// keeps the saturation the pointer asks for: a colour too dark is made
/// brighter, straight up the square, not paler. Paler, the foot of the
/// square would be a few per cent saturated all the way across, and the knob
/// would stay at the left edge wherever the pointer went.
#[test]
fn the_picker_follows_the_pointer_into_the_dark() {
    fn saturation(hex: &str) -> f64 {
        let rgb = moonowl::palette::read_colour(hex).expect("a colour");
        let (top, bottom) = (*rgb.iter().max().unwrap(), *rgb.iter().min().unwrap());
        f64::from(top - bottom) / f64::from(top.max(1))
    }
    fn press(reader: &mut Reader, selector: &str, at: (f32, f32)) {
        let (x, y, width, height) = reader.box_of(selector).expect("on screen");
        reader.click_at(x + width * at.0, y + height * at.1);
    }
    let mut reader = open(&readable("picker"));
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-more");
    reader.click_nth(".colours-window .color-swatch", 0);
    // A red, whose full strength is far enough off black to leave room.
    press(&mut reader, ".colours-window .color-strip", (0.01, 0.5));
    for across in [0.2, 0.4, 0.6, 0.8] {
        press(&mut reader, ".colours-window .color-square", (across, 0.95));
        let hex = reader.field(".colours-window .color-hex");
        assert!(
            (saturation(&hex) - f64::from(across)).abs() < 0.06,
            "at {across} across the foot, {hex} is not where the pointer is"
        );
    }
}

/// **A palette is chosen, changed and kept as a theme is.** The shipped ones
/// are listed, choosing one offers its colours at once, and a shipped one
/// changed is saved as a copy that new marks are made in from then on —
/// leaving the shipped file as it was. The copy, being the reader's own, can
/// be deleted.
#[test]
fn a_palette_is_chosen_changed_and_kept() {
    let config = std::env::temp_dir().join(format!("moonowl-palettes-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&config);
    let options = Options {
        config: config.clone(),
        ..Options::default()
    };
    let mut reader = Reader::open_with(&readable("palettes"), options);
    let first = |reader: &mut Reader| reader.harness.attr(".markup-swatch", "data-colour");
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-more");
    assert_eq!(
        reader.attribute_all(".palette-choice", "data-palette"),
        ["soft", "vivid", "muted"]
    );
    assert_eq!(
        reader
            .harness
            .attr(".palette-choice.on", "data-palette")
            .as_deref(),
        Some("soft")
    );

    reader.click_nth(".palette-choice", 1);
    assert_eq!(first(&mut reader).as_deref(), Some("#ffd60a"));

    // The first colour, retyped: the swatch under the passage follows.
    reader.click_nth(".colours-window .color-hex", 0);
    reader.press("End");
    for _ in 0..7 {
        reader.press("Backspace");
    }
    reader.type_text("#abcdef");
    assert_eq!(
        first(&mut reader).as_deref(),
        Some("#abcdef"),
        "the popover under the window shows the change at once"
    );

    reader.click(".colours-window .chip.action.primary");
    assert_eq!(reader.state().notice, "Saved Vivid copy.");
    assert_eq!(
        reader
            .harness
            .attr(".palette-choice.on", "data-palette")
            .as_deref(),
        Some("vivid-copy")
    );
    let palettes = config.join("palettes");
    let read = |name: &str| std::fs::read_to_string(palettes.join(name)).unwrap_or_default();
    assert!(read("vivid-copy.toml").contains("#abcdef"));
    assert!(
        read("vivid.toml").contains("#ffd60a"),
        "the shipped file is as it was"
    );

    // The copy is the reader's own, so it can go: Delete is the second of
    // New palette and Delete palette.
    reader.click_nth(".colours-window .pane-actions .chip.action", 1);
    reader.click(".ask-go");
    assert!(!palettes.join("vivid-copy.toml").exists());
    assert_eq!(
        reader
            .harness
            .attr(".palette-choice.on", "data-palette")
            .as_deref(),
        Some("soft"),
        "and the shipped default is in use again"
    );

    // A palette of the reader's own, begun from the button: untouched, it is
    // kept only when saved.
    reader.click(".colours-window .pane-actions .chip.action");
    assert_eq!(
        reader.text_all(".colours-window .chip.action.primary"),
        ["Save palette"]
    );
    reader.click(".colours-window .chip.action.primary");
    assert_eq!(reader.state().notice, "Saved New palette.");
    assert!(palettes.join("new-palette.toml").exists());
    assert_eq!(
        reader
            .harness
            .attr(".palette-choice.on", "data-palette")
            .as_deref(),
        Some("new-palette")
    );

    reader.press("Escape");
    assert!(
        reader.harness.query(".colours-window").is_none(),
        "Escape closes the window"
    );
    assert!(
        reader.harness.query(".markup-popover").is_some(),
        "and the swatches are still there to mark with"
    );
    let _ = std::fs::remove_dir_all(&config);
}

#[test]
fn a_sweep_offers_the_colours_and_a_swatch_marks_the_passage() {
    let path = readable("swept");
    let mut reader = open(&path);
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    // **The swatches come up by themselves**: a popover reachable only by a
    // shortcut is a feature nobody finds.
    let swatches = reader.harness.query_all(".markup-swatch").len();
    assert_eq!(swatches, 6, "six colours, which is what the settings hold");

    let chosen = reader
        .harness
        .attr(".markup-swatch", "data-colour")
        .unwrap_or_default();
    reader.click(".markup-swatch");
    assert_eq!(reader.state().notice, "", "a mark says nothing");
    assert!(
        reader.harness.query(".markup-popover").is_none(),
        "and the swatches go once one of them has been chosen",
    );

    // In the file, which is the whole point of the feature.
    let marks = render::open(&path).expect("reopens").markup();
    assert_eq!(marks.len(), 1);
    assert_eq!(marks[0].page, 1);
    assert_eq!(marks[0].color, chosen, "in the colour that was pressed");
}

#[test]
fn the_panel_lists_the_passage_and_the_words_in_it() {
    let path = readable("listed");
    let mut reader = open(&path);
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-swatch");
    // The prose fixture has no table of contents, so the panel opens on its
    // pages — see `Viewer::restore`. The markup lives beside the contents.
    reader.press_chord("mod+b");
    reader.click("[data-tab=\"contents\"]");

    let rows = reader.harness.query_all(".markup-row");
    assert_eq!(
        rows.len(),
        1,
        "one row, in the panel that already lists marks"
    );
    let said = reader.harness.text_content(".markup-row .mark-go");
    assert!(
        said.starts_with("A needle"),
        "the row says what was marked, and it said {said:?}",
    );
}

/// **A highlight chosen in the sidebar is brought into view**, and Back goes
/// to where the reader was. Going to the top of its page could leave it
/// below the window.
#[test]
fn a_highlight_chosen_in_the_panel_is_in_view() {
    let path = readable("in-view");
    let size = render::open(&path).expect("opens").size_of(2);
    let low = Rect {
        left: 72.0,
        top: size.height * 0.9,
        width: 200.0,
        height: 14.0,
    };
    markup::add(&path, &[(3, vec![low])], "#74c0fc", "").expect("written");
    let options = Options {
        height: 400,
        settings: vec![("fit_mode".into(), "width".into())],
        ..Options::default()
    };
    let mut reader = Reader::open_with(&path, options);
    reader.press_chord("mod+b");
    reader.click("[data-tab=\"contents\"]");
    reader.click(".markup-row .mark-go");
    // The row in the sidebar names its page in the same way as the page does.
    let page = reader.box_of(".page[data-page='3']").expect("the page");
    let y = page.1 + page.3 * 0.91;
    assert!((60.0..400.0).contains(&y), "the highlight is at {y}");
    reader.press_chord("mod+[");
    assert_eq!(reader.state().page, 1, "Back goes to where it was");
}

#[test]
fn a_mark_is_still_there_the_next_time_the_document_is_opened() {
    // A second reader over the same file, which is what "in the document"
    // means and the only way to ask it.
    let path = readable("kept");
    let mut reader = open(&path);
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-swatch");
    drop(reader);

    let mut again = open(&path);
    again.press_chord("mod+b");
    again.click("[data-tab=\"contents\"]");
    assert_eq!(again.harness.query_all(".markup-row").len(), 1);
}

/// **One press is not a removal.** The × turns into the word for what it
/// does, and Escape puts it back.
#[test]
fn the_first_press_on_a_rows_cross_asks() {
    let path = readable("asked");
    let mut reader = open(&path);
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-swatch");
    reader.press_chord("mod+b");
    reader.click("[data-tab=\"contents\"]");

    reader.click(".markup-row .mark-drop");
    assert_eq!(
        reader.harness.text_content(".markup-row .mark-drop"),
        "Remove"
    );
    assert_eq!(render::open(&path).expect("reopens").markup().len(), 1);
    reader.press("Escape");
    assert_eq!(
        reader.harness.text_content(".markup-row .mark-drop"),
        "",
        "back to the cross, which is a drawing",
    );
    assert_eq!(render::open(&path).expect("reopens").markup().len(), 1);
}

#[test]
fn a_mark_can_be_taken_off_from_the_panel() {
    let path = readable("dropped");
    let mut reader = open(&path);
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-swatch");
    // The prose fixture has no table of contents, so the panel opens on its
    // pages — see `Viewer::restore`. The markup lives beside the contents.
    reader.press_chord("mod+b");
    reader.click("[data-tab=\"contents\"]");
    assert_eq!(reader.harness.query_all(".markup-row").len(), 1);

    reader.click(".markup-row .mark-drop");
    reader.click(".markup-row .mark-drop");
    assert_eq!(reader.state().notice, "", "nor does taking one out");
    assert_eq!(reader.harness.query_all(".markup-row").len(), 0);
    // And out of the file, not merely off the screen. See the head of
    // `src/markup.rs`.
    assert!(render::open(&path).expect("reopens").markup().is_empty());
}

/// **A comment whose write is refused is still in its field.** The file
/// changed on disk, so nothing is written, and the words typed are not lost.
#[test]
fn a_comment_that_is_refused_stays_in_its_field() {
    let path = readable("comment-refused");
    let mut reader = open(&path);
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-swatch");
    reader.click_on_page(1, (0.30, LINE));
    reader.click(".mark-comment");
    reader.type_text("Worth a second look");

    // Somebody else's highlight, written before the watch has said so.
    let (line, _) = first_line(&render::open(&path).expect("opens"), 2);
    markup::add(&path, &[(2, line)], "#74c0fc", "Zotero").expect("theirs is written");

    reader.press_chord("mod+enter");
    let notice = reader.state().notice;
    assert!(notice.contains("changed on disk"), "{notice}");
    assert!(
        notice.ends_with("Your words are still in the field."),
        "{notice}"
    );
    assert_eq!(reader.field(".note-card-field"), "Worth a second look");

    // Refused only until the reload, so closing the window writes them.
    reader.document_changed(&path);
    reader.press_chord("mod+w");
    reader.settle();
    let notes: Vec<_> = (render::open(&path).expect("reopens").markup())
        .into_iter()
        .map(|mark| mark.note)
        .collect();
    assert!(
        notes.contains(&"Worth a second look".to_string()),
        "{notes:?}"
    );
}

/// **A comment refused while the file is read again goes back to its own
/// mark.** Another program put a highlight before it in the page's list,
/// so the mark the comment was typed on has moved, and the card is opened
/// on it again where it now is.
#[test]
fn a_refused_comment_returns_to_its_mark_where_it_moved() {
    use lopdf::{dictionary, Object};
    let path = readable("comment-refused-moved");
    let mut reader = open(&path);
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-swatch");
    reader.click_on_page(1, (0.30, LINE));
    reader.click(".mark-comment");
    reader.type_text("Worth a second look");

    // Somebody else's highlight, first in the page's list, written before
    // the watch has said so.
    let mut file = lopdf::Document::load(&path).unwrap();
    let page = *file.get_pages().get(&1).unwrap();
    let theirs = file.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Highlight",
        "Rect" => vec![72.into(), 100.into(), 200.into(), 112.into()],
        "QuadPoints" => vec![72.into(), 112.into(), 200.into(), 112.into(), 72.into(), 100.into(), 200.into(), 100.into()],
        "C" => vec![0.5.into(), 0.75.into(), 1.into()],
    });
    let listed = file
        .get_dictionary(page)
        .unwrap()
        .get(b"Annots")
        .unwrap()
        .clone();
    let mut annots = file
        .dereference(&listed)
        .unwrap()
        .1
        .as_array()
        .unwrap()
        .clone();
    annots.insert(0, Object::Reference(theirs));
    match listed {
        Object::Reference(list) => {
            file.objects.insert(list, Object::Array(annots));
        }
        _ => file.get_dictionary_mut(page).unwrap().set("Annots", annots),
    }
    file.save(&path).unwrap();

    reader.while_writing(|reader| {
        reader.press_chord("mod+enter");
        reader.document_changed(&path);
    });
    assert_eq!(reader.field(".note-card-field"), "Worth a second look");
    // Done again writes the words, onto the mark they were typed on.
    reader.press_chord("mod+enter");
    let marks = render::open(&path).expect("reopens").markup();
    assert_eq!(marks.len(), 2, "{marks:?}");
    let noted: Vec<_> = (marks.iter())
        .map(|mark| (mark.index, mark.note.as_str()))
        .collect();
    // Theirs is first in the list, and ours after it.
    assert_eq!(noted, [(0, ""), (1, "Worth a second look")]);
}

/// **A comment opened again during its own write, and left as it was,
/// keeps the words written.** Its field opened with the words from before
/// that write, and is not written back over the words that landed.
#[test]
fn a_comment_reopened_during_its_write_keeps_the_edit() {
    let path = readable("comment-reopened");
    // With the page fitted, the comment has a card beside it.
    let mut reader = Reader::open_with(
        &path,
        Options {
            settings: vec![("fit_mode".into(), "page".into())],
            ..Options::default()
        },
    );
    reader.sweep_page(1, (0.10, LINE), (0.30, LINE));
    reader.click(".markup-swatch");
    reader.settle();
    reader.click_on_page(1, (0.20, LINE));
    reader.click(".mark-comment");
    reader.type_text("First");
    reader.press_chord("mod+enter");
    reader.settle();
    reader.click(".note-card-edit");
    reader.type_text(" and second");
    reader.while_writing(|reader| {
        reader.press_chord("mod+enter");
        reader.click(".note-card-edit");
        assert_eq!(reader.field(".note-card-field"), "First");
    });
    assert_eq!(reader.field(".note-card-field"), "First and second");
    reader.press_chord("mod+enter");
    reader.settle();
    let marks = render::open(&path).expect("reopens").markup();
    let noted: Vec<_> = marks.iter().map(|mark| mark.note.as_str()).collect();
    assert_eq!(noted, ["First and second"], "{}", reader.state().notice);
}

/// **⌘⇧H over a comment typed on a new mark writes it and opens
/// nothing.** The mark takes the selection with it, so there is nothing
/// left to put the colours over.
#[test]
fn the_key_after_a_comment_on_a_new_mark_opens_nothing() {
    let path = readable("comment-then-key");
    let mut reader = open(&path);
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-comment");
    reader.type_text("Written first");
    reader.while_writing(|reader| {
        reader.press_chord("mod+shift+h");
        assert!(reader.harness.query(".markup-popover").is_none());
        assert_eq!(reader.state().notice, "");
    });
    let marks = render::open(&path).expect("reopens").markup();
    assert_eq!(marks.len(), 1);
    assert_eq!(marks[0].note, "Written first");
}

/// **⌘⇧H over a selection that is not on screen says so**, rather than
/// doing nothing.
#[test]
fn the_key_over_a_selection_off_screen_says_so() {
    let mut reader = Reader::open_with(
        &readable("selection-off-screen"),
        Options {
            settings: vec![("scroll_mode".into(), "paged".into())],
            ..Options::default()
        },
    );
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.press("Escape");
    reader.press("l");
    reader.settle();
    assert_eq!(reader.state().page, 2);
    reader.press_chord("mod+shift+h");
    assert_eq!(
        reader.state().notice,
        "The selection is not on screen, so it cannot be highlighted from here."
    );
}

/// **A comment goes onto the mark it was typed on**, while a mark before it
/// on the page is being made again as another kind of mark. The restyled
/// mark goes to the end of the page's list, so the mark the comment was
/// opened on is no longer at the place it was.
#[test]
fn a_comment_stays_with_its_mark_while_another_is_restyled() {
    let path = readable("comment-moved");
    let marks = || render::open(&path).expect("reopens").markup();
    let mut reader = open(&path);
    reader.sweep_page(1, (0.10, LINE), (0.30, LINE));
    reader.click(".markup-swatch");
    reader.sweep_page(1, (0.40, LINE), (0.55, LINE));
    reader.click(".markup-swatch");
    assert_eq!(marks().len(), 2);
    reader.while_writing(|reader| {
        reader.click_on_page(1, (0.20, LINE));
        reader.click(".mark-style[data-style='underline']");
        reader.click_on_page(1, (0.42, LINE));
        reader.click(".mark-comment");
        reader.type_text("On the second");
        reader.press_chord("mod+enter");
    });
    let written = marks();
    assert_eq!(written.len(), 2);
    let noted: Vec<_> = written
        .iter()
        .filter(|mark| !mark.note.is_empty())
        .collect();
    assert_eq!(noted.len(), 1, "{written:?}");
    assert_eq!(noted[0].note, "On the second");
    let first = written
        .iter()
        .map(|mark| mark.quads[0].left)
        .fold(f64::MAX, f64::min);
    assert!(
        noted[0].quads[0].left > first,
        "the comment is on the second mark"
    );
}

/// **A comment waits for the document's highlights to be read**, which is
/// when the reader knows whether one can be written into it.
#[test]
fn a_comment_waits_for_the_highlights_to_be_read() {
    let path = readable("comment-reading");
    let mut reader = open(&readable("comment-reading-before"));
    reader.while_reading_marks(|reader| {
        reader.hand_over(&path);
        reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
        reader.click(".markup-comment");
        assert_eq!(
            reader.state().notice,
            "Still reading this document. Try again in a moment."
        );
        assert!(reader.harness.query(".note-card-field").is_none());
    });
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-comment");
    reader.type_text("Worth a second look");
    reader.press_chord("mod+enter");
    let marks = render::open(&path).expect("reopens").markup();
    assert_eq!(marks.len(), 1);
    assert_eq!(marks[0].note, "Worth a second look");
}

/// **Nothing is written into a draft the reader is not looking at.** A mark
/// is a place in *this* file, and Zotero or a compiler may have written
/// another since: taken out by index there, it takes out something else.
#[test]
fn a_mark_is_not_taken_out_of_a_file_that_changed_under_it() {
    let path = readable("changed-under");
    let mut reader = open(&path);
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-swatch");
    reader.press_chord("mod+b");
    reader.click("[data-tab=\"contents\"]");

    // Somebody else's highlight, written before the watch has said so.
    let (line, _) = first_line(&render::open(&path).expect("opens"), 2);
    markup::add(&path, &[(2, line)], "#74c0fc", "Zotero").expect("theirs is written");

    reader.click(".markup-row .mark-drop");
    reader.click(".markup-row .mark-drop");
    assert!(
        reader.state().notice.contains("changed on disk"),
        "{}",
        reader.state().notice
    );
    assert_eq!(
        render::open(&path).expect("reopens").markup().len(),
        2,
        "both are still there"
    );
}

#[test]
fn a_mark_clicked_on_offers_to_come_off_and_does() {
    // A mark is a thing on a page, so the way to take it off is on the page,
    // and not only on a row in a panel.
    let path = readable("clicked-off");
    let mut reader = open(&path);
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-swatch");
    assert_eq!(render::open(&path).expect("reopens").markup().len(), 1);
    assert!(
        reader.harness.query(".mark-popover").is_none(),
        "nothing is offered until the mark is clicked",
    );

    // A click, not a sweep: the press and the release in the same place, over
    // the words that were marked.
    reader.click_on_page(1, (0.30, LINE));
    assert!(
        reader.harness.query(".mark-popover").is_some(),
        "clicking the mark asks about the mark",
    );

    reader.click(".mark-remove");
    assert_eq!(reader.state().notice, "", "nor does taking one out");
    assert!(reader.harness.query(".mark-popover").is_none());
    // Out of the file.
    assert!(render::open(&path).expect("reopens").markup().is_empty());
}

#[test]
fn a_mark_clicked_on_a_clickpad_still_asks() {
    // Pressing a clickpad down slides the pointer a few pixels, and past
    // two that would be a sweep: a letter selected and the swatches offered.
    let path = readable("clickpad");
    let mut reader = open(&path);
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-swatch");
    // From several places along the line, so that the slide crosses from
    // one letter into the next somewhere.
    for at in [0.20, 0.23, 0.26, 0.29, 0.32, 0.35, 0.38, 0.41] {
        reader.click_unsteadily_on_page(1, (at, LINE), 3.9);
        assert!(reader.harness.query(".mark-popover").is_some(), "at {at}");
    }
}

#[test]
fn a_sweep_across_a_mark_selects_it_rather_than_asking_about_it() {
    // The reason the question is asked on the release and not on the press:
    // a passage that is already marked is exactly the passage somebody wants
    // to select and copy, and a popover that opened when the sweep began
    // would take itself down again as the sweep went on.
    let path = readable("swept-over");
    let mut reader = open(&path);
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-swatch");

    reader.sweep_page(1, (0.12, LINE), (0.40, LINE));
    assert!(
        reader.harness.query(".selected").is_some(),
        "the marked words can still be selected",
    );
    assert!(
        reader.harness.query(".mark-popover").is_none(),
        "and a sweep is not a question about the mark",
    );
}

#[test]
fn a_click_off_the_mark_asks_nothing() {
    let path = readable("clicked-past");
    let mut reader = open(&path);
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-swatch");
    // Well below the one line this fixture's pages carry.
    reader.click_on_page(1, (0.30, 0.70));
    assert!(reader.harness.query(".mark-popover").is_none());
}

#[test]
fn the_key_says_which_of_the_two_things_is_wrong() {
    // "Select something first" and "there is no text in this document" are
    // different sentences, and the second is the one worth saying: no amount
    // of selecting will help on a scan.
    let mut reader = open(&readable("unselected"));
    reader.press_chord("mod+shift+h");
    assert_eq!(
        reader.state().notice,
        "Select something first, and this highlights it."
    );
    assert!(reader.harness.query(".markup-popover").is_none());
}

#[test]
fn the_swatches_come_up_under_the_line_they_are_about() {
    // Under the line, not over the words they are about. Here the rectangle
    // is the line's own, so there is a number to check.
    let mut reader = open(&readable("placed-popover"));
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    assert!(
        reader.harness.query(".selected").is_some(),
        "a line is selected"
    );
    assert!(
        reader.harness.query(".markup-popover").is_some(),
        "the swatches are up"
    );
    let line = reader.harness.layout_rect(".selected");
    let popover = reader.harness.layout_rect(".markup-popover");
    assert!(
        popover.y >= line.y + line.height,
        "the swatches are at {} and the line ends at {}",
        popover.y,
        line.y + line.height,
    );
}

#[cfg(unix)]
#[test]
fn a_document_that_cannot_be_written_keeps_its_marks_beside_it() {
    // Step 7's first edge, and the one that decides whether this feature can
    // be trusted at all: a passage the reader marked is not lost because the
    // disk said no.
    use std::os::unix::fs::PermissionsExt;
    let path = readable("read-only");
    let before = std::fs::read(&path).expect("the fixture is on disk");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o444))
        .expect("make it read-only");

    let mut reader = open(&path);
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    assert!(
        reader.harness.query_all(".markup-comment").is_empty(),
        "a comment is not offered where it cannot be written",
    );
    reader.click(".markup-swatch");
    assert_eq!(
        reader.state().notice,
        "Highlighted. This document is read-only, so the highlight is kept only in Moonowl.",
    );
    // The prose fixture has no table of contents, so the panel opens on its
    // pages — see `Viewer::restore`. The markup lives beside the contents.
    reader.press_chord("mod+b");
    reader.click("[data-tab=\"contents\"]");
    assert_eq!(reader.harness.query_all(".markup-row").len(), 1);
    assert_eq!(
        reader.harness.text_content(".markup-beside"),
        "Only in Moonowl",
        "and the row says which kind of mark it is",
    );
    assert_eq!(
        std::fs::read(&path).expect("still there"),
        before,
        "the document itself was not touched",
    );

    // Taken off again, which for this kind is a line out of `library.toml`.
    reader.click(".markup-row .mark-drop");
    reader.click(".markup-row .mark-drop");
    assert_eq!(reader.harness.query_all(".markup-row").len(), 0);

    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644));
}

#[test]
fn a_passage_survives_the_document_being_rebuilt() {
    // **The case the whole journal exists for.** A paper recompiled by LaTeX
    // is a new file: every annotation in the old one went with it, and the
    // words are usually still there. So the passage is looked up again and
    // written back — offered, never done on its own, because re-anchoring is
    // a guess however good a one.
    let path = readable("rebuilt");
    let mut reader = open(&path);
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-swatch");
    let marks = render::open(&path).expect("reopens").markup();
    assert_eq!(marks.len(), 1);
    // A comment written on it, which the file alone carries.
    markup::set_note(&path, 1, marks[0].index, "see chapter 2", "").expect("noted");
    reader.document_changed(&path);

    // The compiler's output: the same six pages, written over the top the way
    // `atomic_write` and every LaTeX run does it.
    std::fs::copy(moonowl::fixture::prose_pdf(), &path).expect("recompiled");
    reader.document_changed(&path);
    assert!(
        render::open(&path).expect("reopens").markup().is_empty(),
        "the rebuild took the annotation with it, which is the premise",
    );
    assert_eq!(
        reader.state().notice,
        "This version of the document lost a highlight. The sidebar can put it back.",
    );
    assert!(
        reader.harness.query(".kept").is_none(),
        "and it is not drawn where the old version had it",
    );

    reader.press_chord("mod+b");
    reader.click("[data-tab=\"contents\"]");
    assert_eq!(
        reader.harness.text_content(".markup-restore"),
        "Restore 1 highlight",
        "and the panel offers to look it up again",
    );
    reader.click(".markup-restore");
    assert_eq!(reader.state().notice, "1 highlight restored.");
    let marks = render::open(&path).expect("reopens").markup();
    assert_eq!(marks.len(), 1, "and it is in the file again");
    assert_eq!(marks[0].page, 1);
    assert_eq!(marks[0].note, "see chapter 2", "with its comment");
    assert!(
        reader.harness.query(".markup-restore").is_none(),
        "with nothing left to offer",
    );
    moonowl::store::flush();
    let library = moonowl::library::load(&reader.config);
    let journal: Vec<_> = (library.files.iter())
        .flat_map(|entry| &entry.highlights)
        .collect();
    assert_eq!(journal.len(), 1, "and the journal still holds it");
    assert!(
        journal[0].annotation_id.is_some(),
        "as a mark in the file, so the next rebuild can put it back again",
    );
    // And ⌘Z takes back what was put back, as it does a highlight.
    reader.press_chord("mod+z");
    assert!(
        render::open(&path).expect("reopens").markup().is_empty(),
        "{}",
        reader.state().notice,
    );
}

#[test]
fn a_mark_the_reader_took_off_is_not_offered_back() {
    // The other half of the same machinery: a mark missing from the file
    // after a removal looks exactly like a
    // mark a rebuild lost. The journal is told first, which is what tells
    // them apart.
    let path = readable("not-offered");
    let mut reader = open(&path);
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-swatch");
    reader.press_chord("mod+b");
    reader.click("[data-tab=\"contents\"]");
    reader.click(".markup-row .mark-drop");
    reader.click(".markup-row .mark-drop");
    assert_eq!(reader.harness.query_all(".markup-row").len(), 0);
    assert!(
        reader.harness.query(".markup-restore").is_none(),
        "nothing was lost, so there is nothing to put back",
    );
}

#[test]
fn the_mark_is_on_the_screen_in_the_colour_it_was_given() {
    // **This test renders rather than re-reading**: a highlight written with
    // the corners in
    // the wrong order reads back perfectly and draws as nothing, and a page
    // drawn with pdfium's byte order reversed reads back perfectly and draws
    // red as blue. Neither is visible from anywhere but a pixel.
    let path = readable("on-screen");
    let options = Options {
        settings: vec![("highlight_palette".into(), serde_json::json!("vivid"))],
        ..Options::default()
    };
    let mut reader = Reader::open_with(&path, options);
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    // The third swatch of Vivid — `#ff6b6b`, the one colour of the six whose
    // channels are far enough apart to say which is which.
    let colour = reader
        .attribute_all(".markup-swatch", "data-colour")
        .get(2)
        .cloned()
        .expect("six swatches");
    assert_eq!(colour, "#ff6b6b");
    reader.click_nth(".markup-swatch", 2);
    assert_eq!(reader.state().notice, "", "a mark says nothing");

    let shot = reader.screenshot();
    let wanted: [i32; 3] = [0xff, 0x6b, 0x6b];
    let mut close = 0;
    for y in 0..shot.height {
        for x in 0..shot.width {
            let pixel = shot.at(x, y);
            if (0..3).all(|c| (pixel[c] as i32 - wanted[c]).abs() <= 24) {
                close += 1;
            }
        }
    }
    assert!(
        close > 500,
        "only {close} pixels of the window are the colour the passage was marked in",
    );
}

/// Past the limit a mark goes beside the document, because writing it in is
/// the whole file rewritten on the thread that draws the window. The file is
/// sparse: a length, and no bytes.
#[test]
fn a_very_large_document_is_not_written_into() {
    let path = std::env::temp_dir().join(format!("moonowl-huge-{}.pdf", std::process::id()));
    let file = std::fs::File::create(&path).expect("a file");
    file.set_len(moonowl::markup::IN_FILE_LIMIT + 1)
        .expect("a length");
    let standing = moonowl::markup::standing(path.to_str().unwrap(), false, false, None);
    let _ = std::fs::remove_file(&path);
    assert!(!standing.into_file);
    assert_eq!(standing.refused, "This document is very large");
}

#[cfg(unix)]
#[test]
fn a_mark_on_a_linked_document_lands_where_the_link_points() {
    // A rename replaces a link itself, never its target: a highlight renamed
    // over the link would turn it into a plain copy and leave the real paper
    // unmarked.
    let path = scratch("linked");
    let link = path.with_file_name("link.pdf");
    std::os::unix::fs::symlink(&path, &link).expect("a link to the fixture");
    let document = render::open(link.to_str().unwrap()).expect("opens through the link");
    let (quads, _) = first_line(&document, 1);
    drop(document);

    markup::add(link.to_str().unwrap(), &[(1, quads)], "#ffd60a", "Moonowl").expect("written");

    assert!(
        link.symlink_metadata().unwrap().file_type().is_symlink(),
        "the link is still a link"
    );
    let real = render::open(path.to_str().unwrap()).expect("the target reopens");
    assert_eq!(real.markup().len(), 1, "and the mark is in the target");
}

/// **A signed document keeps its signature when it is marked.** The mark
/// is appended after the signed bytes as an incremental update, so nothing
/// is asked, and the file still begins with every byte the signature covers.
#[test]
fn a_signed_document_is_marked_after_its_signed_bytes() {
    marked_after_its_signed_bytes(&moonowl::fixture::signed_pdf(), "signed");
}

/// The same, for a file written with object streams and a cross-reference
/// stream, as most files written since PDF 1.5 are.
#[test]
fn a_modern_signed_document_is_marked_after_its_signed_bytes() {
    let fixture = moonowl::fixture::signed_modern_pdf();
    let bytes = std::fs::read(&fixture).expect("read");
    assert!(bytes.windows(5).any(|w| w == b"/XRef") && bytes.windows(7).any(|w| w == b"/ObjStm"));
    assert!(render::open(&fixture).expect("opens").sealed());
    marked_after_its_signed_bytes(&fixture, "modern");
}

fn marked_after_its_signed_bytes(fixture: &str, name: &str) {
    let dir = std::env::temp_dir().join(format!("moonowl-marked-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory to write in");
    let path = dir.join("signed.pdf");
    std::fs::copy(fixture, &path).expect("a copy of the fixture");
    let path = path.to_string_lossy().into_owned();
    let before = std::fs::read(&path).expect("read");

    let mut reader = open(&path);
    reader.press_chord("mod+a");
    reader.press_chord("mod+shift+h");
    reader.click(".markup-swatch");
    assert!(
        reader.harness.query_all(".ask-go").is_empty(),
        "nothing is asked"
    );
    assert_eq!(render::open(&path).expect("reopens").markup().len(), 1);
    let marked = std::fs::read(&path).expect("read");
    assert!(
        marked.starts_with(&before),
        "the signed bytes are as they were"
    );
    assert!(
        render::open(&path).expect("reopens").sealed(),
        "and still signed"
    );

    // Taking the mark out again is appended too.
    reader.press_chord("mod+b");
    reader.click("[data-tab=\"contents\"]");
    reader.click(".markup-row .mark-drop");
    reader.click(".markup-row .mark-drop");
    assert!(render::open(&path).expect("reopens").markup().is_empty());
    let unmarked = std::fs::read(&path).expect("read");
    assert!(unmarked.starts_with(&marked), "each change is appended");
}

/// **A certification decides what may be appended.** A highlight goes into
/// a document whose certification allows annotations, and into no other.
/// No certification allows page labels, so numbering is refused whatever
/// `/P` says.
#[test]
fn a_certified_document_takes_only_the_changes_it_allows() {
    let copy = |allowed: i64| {
        let dir = std::env::temp_dir().join(format!(
            "moonowl-marked-{}-certified-{allowed}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("a directory to write in");
        let path = dir.join("certified.pdf");
        std::fs::copy(moonowl::fixture::certified_pdf(allowed), &path).expect("a copy");
        path.to_string_lossy().into_owned()
    };
    let mark = |path: &str| {
        let (quads, _) = first_line(&render::open(path).expect("opens"), 1);
        markup::add(path, &[(1, quads)], "#ffd60a", "Acrobat")
    };

    let open_to_marks = copy(3);
    let before = std::fs::read(&open_to_marks).unwrap();
    mark(&open_to_marks).expect("a highlight is allowed");
    assert!(std::fs::read(&open_to_marks).unwrap().starts_with(&before));
    let numbered = moonowl::arrange::Edit::Number(1, "i".into(), None);
    let refused = numbered.write(&open_to_marks).unwrap_err();
    assert!(refused.contains("certified"), "{refused}");

    let closed = copy(2);
    let before = std::fs::read(&closed).unwrap();
    let refused = mark(&closed).unwrap_err();
    assert!(refused.contains("certified"), "{refused}");
    assert_eq!(
        std::fs::read(&closed).unwrap(),
        before,
        "nothing is written"
    );
}

/// **A certification that allows no annotations keeps highlights beside
/// the document**, as an encrypted or read-only one does, and says why once.
#[test]
fn a_certified_document_that_allows_no_annotations_keeps_highlights_aside() {
    let dir = std::env::temp_dir().join(format!("moonowl-marked-{}-closed", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory to write in");
    let path = dir.join("certified.pdf");
    std::fs::copy(moonowl::fixture::certified_pdf(2), &path).expect("a copy of the fixture");
    let path = path.to_string_lossy().into_owned();
    let before = std::fs::read(&path).expect("read");

    let mut reader = open(&path);
    reader.press_chord("mod+a");
    reader.press_chord("mod+shift+h");
    reader.click(".markup-swatch");
    reader.settle();
    let notice = reader.state().notice;
    assert!(
        notice.contains("certified it, so the highlight is kept only in Moonowl"),
        "{notice}"
    );
    assert_eq!(
        std::fs::read(&path).expect("read"),
        before,
        "nothing is written"
    );
}

/// A highlight kept only beside the document is made while a thread reads
/// the document, since it does not let go of the document.
#[test]
fn a_highlight_kept_aside_is_made_while_the_text_is_saved() {
    let dir = std::env::temp_dir().join(format!("moonowl-aside-busy-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory to write in");
    let path = dir.join("certified.pdf");
    std::fs::copy(moonowl::fixture::certified_pdf(2), &path).expect("a copy of the fixture");
    let path = path.to_string_lossy().into_owned();
    let mut reader = Reader::open_with(
        &path,
        Options {
            chooses: vec![vec![dir
                .join("certified.txt")
                .to_string_lossy()
                .into_owned()]],
            ..Options::default()
        },
    );
    reader.while_answering(|reader| {
        reader.click(".chip.title");
        reader.click("[data-item=save-text]");
        reader.settle();
        reader.press_chord("mod+a");
        reader.press_chord("mod+shift+h");
        reader.click(".markup-swatch");
        reader.settle();
        let notice = reader.state().notice;
        assert!(notice.contains("kept only in Moonowl"), "{notice}");
    });
}

/// **A Remove waiting for its second press does not outlive a reload.** The
/// row it was armed on is keyed by an index into the file's annotations, and
/// after a rewrite by something else that index is somebody else's: one
/// click would take out a highlight nobody had asked twice about.
#[test]
fn a_reload_disarms_a_removal() {
    let path = readable("rearmed");
    let (quads, _) = first_line(&render::open(&path).expect("opens"), 1);
    markup::add(&path, &[(1, quads.clone())], "#ffd60a", "Acrobat").expect("written");

    let mut reader = open(&path);
    reader.press_chord("mod+b");
    reader.click("[data-tab=\"contents\"]");
    reader.click(".markup-row .mark-drop");

    markup::add(&path, &[(1, quads)], "#a0d8ff", "Acrobat").expect("written again");
    reader.document_changed(&path);
    reader.settle();
    reader.click(".markup-row .mark-drop");
    assert_eq!(
        render::open(&path).expect("reopens").markup().len(),
        2,
        "one click after a reload only arms"
    );
}

/// **Marking a passage keeps the way back.** Every write reopens the
/// document, and only a reopen for a rebuild by something else clears the
/// history.
#[test]
fn a_mark_keeps_the_way_back() {
    let path = readable("way-back");
    let mut reader = open(&path);
    reader.press("p");
    reader.type_text("2");
    reader.press("Enter");
    assert_eq!(reader.state().page, 2);

    reader.sweep_page(2, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-swatch");
    assert_eq!(render::open(&path).expect("reopens").markup().len(), 1);

    reader.press_chord("mod+[");
    assert_eq!(reader.state().page, 1);
}

/// **A writable document in a folder that is not is refused up front**, as a
/// read-only one is: the write is a new file in the folder renamed over the
/// document, and it would fail at the write with a highlight half made.
#[cfg(unix)]
#[test]
fn a_document_in_a_read_only_folder_is_marked_beside_it() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("moonowl-folder-{}-shut", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory");
    let path = dir.join("paper.pdf");
    std::fs::copy(readable("folder-source"), &path).expect("a copy");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).expect("shut it");

    let standing = markup::standing(&path.to_string_lossy(), false, false, None);
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).expect("open it");
    assert!(!standing.into_file);
    assert!(standing.refused.contains("folder"), "{}", standing.refused);
}

/// **Half a draft is not written over.** A compiler that starts writing just
/// after the reader's stamp check hands pdfium a document without its end,
/// which it repairs, and the repair would be renamed over the draft in
/// progress.
#[test]
fn a_document_caught_half_written_is_left_alone() {
    let path = readable("half");
    let (quads, _) = first_line(&render::open(&path).expect("opens"), 1);
    let mut bytes = std::fs::read(&path).expect("read");
    bytes.truncate(bytes.len() / 2);
    std::fs::write(&path, &bytes).expect("half of it");

    let refused = markup::add(&path, &[(1, quads)], "#ffd60a", "Moonowl").expect_err("refused");
    assert!(refused.contains("being written"), "{refused}");
    assert_eq!(std::fs::read(&path).expect("read"), bytes, "and untouched");
}

/// **A document moved away while open keeps reading.** The write cannot land,
/// and letting go of the file for it would lose the only handle still reading
/// the moved file: every page would go blank.
#[cfg(unix)]
#[test]
fn a_highlight_on_a_document_moved_away_leaves_it_readable() {
    let path = readable("moved");
    let mut reader = open(&path);
    std::fs::rename(&path, format!("{path}.moved")).expect("moved");
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-swatch");
    let notice = reader.state().notice;
    assert!(notice.contains("no longer where"), "{notice}");
    // Kept beside the document, and drawn where it was made: pdfium has
    // nothing of it to draw.
    let (_, top, width, _) = reader
        .box_of(".kept")
        .expect("the highlight is on the page");
    let (_, page_top, page_width, page_height) = reader.box_of(".page").expect("a page");
    assert!(
        ((top - page_top) / page_height - LINE).abs() < 0.05,
        "at {top}"
    );
    assert!(width > page_width * 0.3, "{width} of {page_width}");
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.press_chord("mod+c");
    assert!(
        reader.copied().last().is_some_and(|text| !text.is_empty()),
        "the page still has its words"
    );
}

/// **A mark taken off in another app stays off.** It does not come back as a
/// row "not in the document", with an offer to put it back, as though a
/// rebuild had lost it.
#[test]
fn a_mark_taken_off_elsewhere_is_not_a_ghost() {
    let path = readable("taken-elsewhere");
    let mut reader = open(&path);
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-swatch");
    reader.press("ArrowRight");
    reader.settle();
    reader.sweep_page(2, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-swatch");
    assert_eq!(render::open(&path).expect("reopens").markup().len(), 2);

    // Preview, say, taking off the second.
    let second = render::open(&path).expect("reopens").markup()[1].clone();
    moonowl::markup::remove(&path, second.page, second.index).expect("taken off");
    reader.document_changed(&path);

    reader.press_chord("mod+b");
    reader.click("[data-tab=\"contents\"]");
    assert_eq!(reader.harness.query_all(".markup-row").len(), 1);
    assert!(reader.harness.query(".markup-restore").is_none());
}

/// **The swatches answer a pointer already over them, on the frame they
/// appear.** A sweep let go of just below its last line leaves the pointer
/// where the popover then comes up. With the scrollbar faded and no link on
/// the page, the swatch under it would otherwise not be hovered and moving
/// over the swatches would change nothing — see `.hit-layer`. One frame is all this lets
/// happen after the release, because that is all the window is sure to draw.
#[test]
fn a_swatch_under_the_pointer_is_hovered_the_frame_it_appears() {
    use blitz_traits::events::{BlitzPointerId, MouseEventButton, MouseEventButtons, UiEvent};
    let mut reader = open(&readable("hovered"));
    // Where the swatches come up for this sweep.
    reader.sweep_page(1, (0.10, LINE), (0.25, LINE));
    let swatch = reader
        .harness
        .layout_rect_of(reader.harness.query_all(".markup-swatch")[3]);
    let (x, y) = (
        swatch.x + swatch.width / 2.0,
        swatch.y + swatch.height / 2.0,
    );
    reader.press("Escape");
    reader.press("Escape");
    // The bar fades a few seconds after the last scroll.
    for token in 0..20 {
        reader.deliver(moonowl::emit::News {
            event: moonowl::emit::Event::BarTimeout(token),
            target: None,
        });
    }
    reader.settle();
    assert!(reader.harness.query(".scrollbar").is_none());

    let from = reader.point_on(1, (0.10, LINE));
    reader.harness.mouse_down_at(from.0, from.1);
    reader.carry(x, y);
    reader.harness.pump();
    reader.harness.mouse_up_at(x, y);
    let under = reader.harness.query_all(".markup-swatch")[3];
    assert_eq!(
        reader.harness.hovered(),
        Some(under),
        "hovered as it appears"
    );
    reader
        .harness
        .dispatch(UiEvent::PointerMove(blitz_test_harness::pointer_event(
            BlitzPointerId::Mouse,
            x + 2.0,
            y + 1.0,
            MouseEventButton::Main,
            MouseEventButtons::empty(),
            Default::default(),
        )));
    assert_eq!(reader.harness.hovered(), Some(under), "and after a move");
}

/// "Remove all highlights" asks, and a yes takes every one out: the file's
/// in one write, and the ones beside it with them.
#[test]
fn every_highlight_comes_out_at_once_after_asking() {
    let path = readable("all");
    let (quads, _) = first_line(&render::open(&path).expect("opens"), 1);
    let (more, _) = first_line(&render::open(&path).expect("opens"), 2);
    markup::add(&path, &[(1, quads), (2, more)], "#ffd60a", "Acrobat").expect("written");
    let mut reader = open(&path);

    remove_all_highlights(&mut reader);
    assert_eq!(
        reader.harness.query_all(".ask-window").len(),
        1,
        "it asks first"
    );
    let undo = if cfg!(target_os = "macos") {
        "⌘Z"
    } else {
        "Ctrl+Z"
    };
    assert_eq!(
        reader.harness.text_content(".ask-body .pane-lede"),
        format!(
            "This removes all 2 highlights in this document, and any comments and replies on them. Press {undo} to undo."
        ),
    );
    reader.press("Escape");
    assert_eq!(
        render::open(&path).expect("reopens").markup().len(),
        2,
        "and Escape is no"
    );

    remove_all_highlights(&mut reader);
    reader.click(".ask-go");
    assert!(render::open(&path).expect("reopens").markup().is_empty());
    reader.click("[data-tab=\"contents\"]");
    assert_eq!(reader.harness.query_all(".markup-row").len(), 0);

    assert!(
        reader.harness.query("[data-item='unmark-all']").is_none(),
        "with none left, there is nothing to remove"
    );
}

#[test]
fn a_highlight_change_is_undone_and_redone() {
    let path = readable("undo");
    let marks = || render::open(&path).expect("reopens").markup();
    let mut reader = open(&path);
    reader.press_chord("mod+z");
    assert_eq!(reader.state().notice, "Nothing to undo.");

    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-swatch");
    assert_eq!(marks().len(), 1);
    reader.press_chord("mod+z");
    assert!(marks().is_empty(), "a mark made is taken back");
    reader.press_chord("mod+shift+z");
    assert_eq!(marks().len(), 1, "and made again");

    // Every mark at once, which is the one that asks.
    remove_all_highlights(&mut reader);
    reader.click(".ask-go");
    assert!(marks().is_empty());
    reader.press_chord("mod+z");
    assert_eq!(marks().len(), 1, "every mark comes back");
    reader.press_chord("mod+z");
    assert!(marks().is_empty(), "and the one before that");
    reader.press_chord("mod+shift+z");
    reader.press_chord("mod+shift+z");
    assert!(marks().is_empty(), "redone in order");
    reader.press_chord("mod+shift+z");
    assert_eq!(reader.state().notice, "Nothing to redo.");

    // A change on disk that is not ours forgets them: undo puts the whole
    // file back, and would take that change with it.
    reader.press_chord("mod+z");
    assert_eq!(marks().len(), 1);
    let (line, _) = first_line(&render::open(&path).expect("opens"), 2);
    markup::add(&path, &[(2, line)], "#74c0fc", "Zotero").expect("theirs is written");
    reader.document_changed(&path);
    reader.press_chord("mod+z");
    assert_eq!(reader.state().notice, "Nothing to undo.");
    assert_eq!(marks().len(), 2, "theirs is kept");
}

/// **An undo the disk refuses for now is kept**, with every step before
/// it, and works once the disk lets it.
#[cfg(unix)]
#[test]
fn an_undo_the_disk_refuses_can_be_tried_again() {
    use std::os::unix::fs::PermissionsExt;
    let path = readable("undo-refused");
    let folder = std::path::Path::new(&path)
        .parent()
        .expect("a folder")
        .to_path_buf();
    let marks = || render::open(&path).expect("reopens").markup();
    let mut reader = open(&path);
    reader.sweep_page(1, (0.10, LINE), (0.30, LINE));
    reader.click(".markup-swatch");
    reader.sweep_page(1, (0.40, LINE), (0.45, LINE));
    reader.click(".markup-swatch");
    assert_eq!(marks().len(), 2);

    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o555)).expect("locked");
    reader.press_chord("mod+z");
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755)).expect("unlocked");
    let notice = reader.state().notice;
    assert!(
        notice.ends_with("Nothing was undone, and it can be tried again."),
        "{notice}"
    );
    assert_eq!(marks().len(), 2);

    reader.press_chord("mod+z");
    assert_eq!(marks().len(), 1);
    reader.press_chord("mod+z");
    assert!(marks().is_empty(), "and the step before it");
}

/// **An undo whose copy has gone from the disk says so once**, and the
/// steps are forgotten rather than tried again on every press.
#[test]
fn an_undo_whose_copy_has_gone_is_forgotten() {
    let path = readable("undo-gone");
    let marks = || render::open(&path).expect("reopens").markup();
    let mut reader = open(&path);
    reader.sweep_page(1, (0.10, LINE), (0.30, LINE));
    reader.click(".markup-swatch");
    let before = std::fs::read(&path).expect("reads");
    reader.sweep_page(1, (0.40, LINE), (0.45, LINE));
    reader.click(".markup-swatch");
    assert_eq!(marks().len(), 2);

    // The copy the second step puts back is the document as it was before
    // it. The first step left a copy in the folder too, so it is found by
    // what it holds.
    let folder = reader.config.join("undo");
    let copy = std::fs::read_dir(&folder)
        .expect("the undo folder")
        .flatten()
        .map(|entry| entry.path())
        .find(|copy| std::fs::read(copy).is_ok_and(|body| body == before))
        .expect("the second step's copy");
    std::fs::remove_file(copy).expect("removed");

    reader.press_chord("mod+z");
    assert_eq!(reader.state().notice, markup::NO_COPY);
    assert_eq!(marks().len(), 2);
    reader.press_chord("mod+z");
    assert_eq!(reader.state().notice, "Nothing to undo.");
}

/// A picture dropped while a comment is typed writes the comment first.
#[test]
fn a_picture_dropped_while_commenting_writes_the_comment_first() {
    let path = readable("comment-dropped");
    let png = std::path::Path::new(&path).with_file_name("scan.png");
    image::RgbaImage::from_pixel(100, 140, image::Rgba([255, 0, 0, 255]))
        .save(&png)
        .unwrap();
    let mut reader = open(&path);
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-comment");
    reader.type_text("Worth a second look");
    reader.drop_document(png.to_str().unwrap());
    reader.settle();
    let marks = render::open(&path).expect("reopens").markup();
    assert_eq!(marks.len(), 1);
    assert_eq!(marks[0].note, "Worth a second look");
}

#[test]
fn a_passage_takes_a_comment_that_other_readers_can_read() {
    let path = readable("comment");
    let marks = || render::open(&path).expect("reopens").markup();
    let mut reader = open(&path);
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-comment");
    assert!(
        reader.harness.query(".markup-swatch").is_none(),
        "the field takes the row"
    );
    reader.type_text("Worth a second look");
    reader.press_chord("mod+enter");
    // A highlight with `/Contents`, which is what Preview and Acrobat write.
    let written = marks();
    assert_eq!(written.len(), 1);
    assert_eq!(written[0].note, "Worth a second look");

    // Clicked on, the mark says it, and it can be changed.
    reader.click_on_page(1, (0.30, LINE));
    assert_eq!(
        reader.harness.text_content(".mark-note .note-card-text"),
        "Worth a second look"
    );
    // Edited in its card, where it is read, and the rest of the menu goes.
    reader.click(".mark-note .note-card-edit");
    assert!(reader.harness.query(".mark-popover").is_none());
    assert_eq!(reader.field(".note-card-field"), "Worth a second look");
    reader.type_text(", twice");
    reader.click(".note-card-done");
    assert_eq!(marks()[0].note, "Worth a second look, twice");

    reader.press_chord("mod+b");
    reader.click("[data-tab=\"contents\"]");
    assert_eq!(
        reader.harness.text_content(".markup-note"),
        "Worth a second look, twice"
    );

    reader.press_chord("mod+b");
    reader.press_chord("mod+z");
    assert_eq!(marks()[0].note, "Worth a second look", "and undone");

    // Its words taken off, and the mark left. Clicked somewhere else on it:
    // a fast run is within a double click of the last click there.
    reader.click_on_page(1, (0.45, LINE));
    reader.click(".mark-uncomment");
    assert_eq!(marks().len(), 1);
    assert_eq!(marks()[0].note, "");
    reader.press_chord("mod+z");
    assert_eq!(marks()[0].note, "Worth a second look");

    // Done while the document is being written keeps the field and its
    // words, and they are written when that write lands.
    reader.while_writing(|reader| {
        reader.sweep_page(1, (0.40, LINE), (0.55, LINE));
        reader.click(".markup-swatch");
        reader.sweep_page(1, (0.12, LINE), (0.30, LINE));
        reader.click(".markup-comment");
        reader.type_text("not yet");
        reader.press_chord("mod+enter");
        assert_eq!(
            reader.state().notice,
            "Still writing the last change into the document. Try again in a moment."
        );
        assert_eq!(reader.field(".note-card-field"), "not yet");
    });
    assert!(reader.harness.query(".note-card-field").is_none());
    let written = marks();
    assert_eq!(written.len(), 3);
    assert!(written.iter().any(|mark| mark.note == "not yet"));
    reader.press_chord("mod+z");
    reader.press_chord("mod+z");
    assert_eq!(marks().len(), 1);

    // Escape keeps the words, as a press elsewhere does, and ⌘Z takes them
    // back.
    reader.sweep_page(1, (0.12, LINE), (0.40, LINE));
    reader.click(".markup-comment");
    reader.type_text("never mind");
    reader.press("Escape");
    assert_eq!(marks().len(), 2);
    reader.press_chord("mod+z");
    assert_eq!(marks().len(), 1);
    assert_eq!(marks()[0].note, "Worth a second look");
}

#[test]
fn a_mark_taken_off_with_its_comment_says_so_and_how_to_get_it_back() {
    let path = readable("comment-off");
    let marks = || render::open(&path).expect("reopens").markup();
    let mut reader = open(&path);
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-comment");
    reader.type_text("Worth keeping");
    reader.press_chord("mod+enter");
    reader.click_on_page(1, (0.30, LINE));
    reader.click(".mark-remove");
    assert!(marks().is_empty());
    let undo = if cfg!(target_os = "macos") {
        "⌘Z"
    } else {
        "Ctrl+Z"
    };
    assert_eq!(
        reader.state().notice,
        format!("Comment also removed.\nPress {undo} to undo.")
    );
    reader.press_chord("mod+z");
    assert_eq!(marks()[0].note, "Worth keeping");
}

#[test]
fn a_marks_menu_has_its_comment_then_its_colours_then_its_rows() {
    let path = readable("one-row");
    let mut reader = open(&path);
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-comment");
    reader.type_text("A comment long enough to wrap onto a second line of its own, if it has to");
    reader.press_chord("mod+enter");
    reader.click_on_page(1, (0.30, LINE));
    let (_, swatch, _, _) = reader.box_of(".mark-swatch").expect("swatches");
    let (_, note, _, height) = reader.box_of(".mark-note").expect("the comment");
    assert!(note + height <= swatch, "the comment above the colours");
    // Edited in its card, so there is no row for that.
    assert_eq!(
        reader.attribute_all(".mark-popover .menu-item", "data-item"),
        vec!["copy", "recolour", "uncomment", "remove"],
    );
    let rows: Vec<f32> = [
        ".mark-popover [data-item='copy']",
        ".mark-popover [data-item='recolour']",
        ".mark-uncomment",
        ".mark-remove",
    ]
    .iter()
    .map(|row| reader.box_of(row).expect(row).1)
    .collect();
    assert!(rows[0] > swatch, "the rows under the colours");
    assert!(
        rows.windows(2).all(|pair| pair[1] > pair[0] + 20.0),
        "one under another: {rows:?}"
    );
}

#[test]
fn undo_in_a_field_undoes_the_typing_and_not_a_highlight() {
    let path = readable("field-undo");
    let mut reader = open(&path);
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-swatch");
    reader.press_chord("mod+f");
    reader.type_text("needle first");
    reader.press("Backspace");
    reader.press_chord("mod+z");
    assert_eq!(reader.field(".find-field"), "needle first");
    reader.press_chord("mod+z");
    assert_eq!(
        reader.field(".find-field"),
        "",
        "a run of typing is one step"
    );
    reader.press_chord("mod+shift+z");
    assert_eq!(reader.field(".find-field"), "needle first");
    assert_eq!(
        render::open(&path).expect("reopens").markup().len(),
        1,
        "the highlight is still there"
    );
}

/// **And on a layout that types no Latin letter on Z**: ⌘Z on a Cyrillic
/// layout arrives as ⌘я, and it is still the field's undo.
#[test]
fn undo_in_a_field_on_a_cyrillic_layout_undoes_the_typing() {
    use dioxus::html::{Code, Key, Modifiers};
    let path = readable("field-undo-cyrillic");
    let mut reader = open(&path);
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-swatch");
    reader.press_chord("mod+f");
    reader.type_text("needle");
    let command = if cfg!(target_os = "macos") {
        Modifiers::SUPER
    } else {
        Modifiers::CONTROL
    };
    reader.press_coded(Key::Character("я".into()), Code::KeyZ, command);
    assert_eq!(
        render::open(&path).expect("reopens").markup().len(),
        1,
        "the highlight is still there"
    );
    assert_eq!(reader.field(".find-field"), "", "and the typing is undone");
}

/// **A comment is signed with the reader's name**, as Preview signs one, and
/// a mark that names nobody takes the name of whoever writes on it.
#[test]
fn a_comment_is_signed_with_the_readers_name() {
    let path = readable("signed-comment");
    let options = Options {
        settings: vec![("author".into(), serde_json::json!("A Reader"))],
        ..Options::default()
    };
    let mut reader = Reader::open_with(&path, options);
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-comment");
    reader.type_text("Worth a second look");
    reader.press_chord("mod+enter");
    let by = |path: &str| {
        render::open(path)
            .expect("reopens")
            .notes_of(0)
            .into_iter()
            .map(|note| note.by)
            .collect::<Vec<_>>()
    };
    assert_eq!(by(&path), ["A Reader"], "the name is the comment's author");

    let unsigned = readable("unsigned-comment");
    let (line, _) = first_line(&render::open(&unsigned).expect("opens"), 1);
    markup::add(&unsigned, &[(1, line)], "#74c0fc", "").expect("a mark of nobody's");
    let index = render::open(&unsigned).expect("reopens").markup()[0].index;
    markup::set_note(&unsigned, 1, index, "mine now", "A Reader").expect("noted");
    assert_eq!(
        by(&unsigned),
        ["A Reader"],
        "and signs a mark that named nobody"
    );
}

/// A draft that is not the one the write was meant for is not written over.
/// That the check is made right before the rename, after the read and the
/// save, is `config`'s own test.
#[test]
fn a_mark_is_not_written_into_a_draft_that_changed() {
    let path = scratch("changed");
    let file = path.to_str().unwrap();
    let document = render::open(file).expect("the fixture opens");
    let (quads, _) = first_line(&document, 1);
    drop(document);
    let before = std::fs::read(&path).expect("the fixture");
    let stamp = render::stamp_of(file).expect("a stamp");
    let mut elsewhere = stamp;
    elsewhere.0 += 1;
    let elsewhere = Some(elsewhere);
    let refused = markup::into_draft(elsewhere, || {
        markup::add(file, &[(1, quads.clone())], "#ffd60a", "Moonowl")
    });
    assert!(refused.is_err(), "refused");
    assert_eq!(
        std::fs::read(&path).expect("still there"),
        before,
        "and untouched"
    );
    markup::into_draft(Some(stamp), || {
        markup::add(file, &[(1, quads)], "#ffd60a", "Moonowl")
    })
    .expect("the draft it was meant for takes it");
}

/// A draft of the same length with the same time, as a compiler writes
/// within one tick of a coarse clock, is still another draft.
#[cfg(unix)]
#[test]
fn a_draft_of_the_same_length_and_time_is_another_draft() {
    let path = scratch("same-stamp");
    let file = path.to_str().unwrap();
    let before = render::stamp_of(file).expect("a stamp");
    let body = std::fs::read(&path).expect("the fixture");
    let next = path.with_extension("next");
    std::fs::write(&next, &body).expect("the next draft");
    let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
    std::fs::File::options()
        .write(true)
        .open(&next)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    std::fs::rename(&next, &path).expect("put in place");
    let after = render::stamp_of(file).expect("a stamp");
    assert_eq!((after.0, after.1), (before.0, before.1));
    assert_ne!(after, before);
}

/// A new permission changes the file's metadata but not the draft, so a
/// mark written afterwards is not refused.
#[cfg(unix)]
#[test]
fn a_new_permission_is_the_same_draft() {
    use std::os::unix::fs::PermissionsExt;
    let path = scratch("same-draft");
    let file = path.to_str().unwrap();
    let before = render::stamp_of(file).expect("a stamp");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
    assert_eq!(render::stamp_of(file), Some(before));
}

/// **A refused "Remove all" keeps every mark.** The journal is emptied
/// before the write, and a write that fails must not leave it empty: a mark
/// a rebuild lost would be gone for good, with nothing to undo.
#[cfg(unix)]
#[test]
fn remove_all_refused_keeps_the_marks_only_in_moonowl() {
    let path = readable("all-refused");
    let mut reader = open(&path);
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-swatch");
    // Rebuilt, so the mark is held only in Moonowl.
    std::fs::copy(moonowl::fixture::prose_pdf(), &path).expect("recompiled");
    reader.document_changed(&path);
    reader.press("ArrowRight");
    reader.settle();
    reader.sweep_page(2, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-swatch");
    assert_eq!(render::open(&path).expect("reopens").markup().len(), 1);

    std::fs::rename(&path, format!("{path}.moved")).expect("moved");
    remove_all_highlights(&mut reader);
    reader.click(".ask-go");
    let notice = reader.state().notice;
    assert!(notice.contains("no longer where"), "{notice}");
    reader.click("[data-tab=\"contents\"]");
    assert_eq!(
        reader.harness.query_all(".markup-row").len(),
        2,
        "both marks are still listed"
    );
}

/// **Restore writes once per colour, and every write lands.** The second
/// write is not refused as "changed on disk" because of the first, which
/// would take the undo history with it.
#[test]
fn passages_in_two_colours_are_restored_together() {
    let path = readable("rebuilt-colours");
    let document = render::open(&path).expect("opens");
    let (one, _) = first_line(&document, 1);
    let (two, _) = first_line(&document, 2);
    drop(document);
    markup::add(&path, &[(1, one)], "#ffd60a", "").expect("written");
    markup::add(&path, &[(2, two)], "#5ac8fa", "").expect("written");
    let mut reader = open(&path);

    std::fs::copy(moonowl::fixture::prose_pdf(), &path).expect("recompiled");
    reader.document_changed(&path);
    reader.press_chord("mod+b");
    reader.click("[data-tab=\"contents\"]");
    reader.click(".markup-restore");
    assert_eq!(reader.state().notice, "2 highlights restored.");
    assert_eq!(render::open(&path).expect("reopens").markup().len(), 2);
    reader.press_chord("mod+z");
    assert!(
        render::open(&path).expect("reopens").markup().is_empty(),
        "{}",
        reader.state().notice,
    );
}

/// **Close file waits for a write.** The document stays while the write is
/// going in, and the window does not say it is empty, or the desk would take
/// it for an empty window while it is still showing the document.
#[test]
fn close_file_during_a_write_keeps_the_window_full() {
    use moonowl::app::Ask;
    let mut reader = open(&readable("close-writing"));
    reader.while_writing(|reader| {
        reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
        reader.click(".markup-swatch");
        reader.click(".chip.title");
        reader.click("[data-item=\"close-document\"]");
        assert_eq!(
            reader.state().notice,
            "Still writing the last change into the document. Try again in a moment."
        );
    });
    assert!(
        !reader
            .asks()
            .iter()
            .any(|ask| matches!(ask, Ask::Showing { .. })),
        "{:?}",
        reader.asks()
    );
}

/// **A comment on a signed document is written without a question**, after
/// the signed bytes.
#[test]
fn a_comment_on_a_signed_document_is_appended() {
    let dir = std::env::temp_dir().join(format!("moonowl-noted-{}-signed", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory to write in");
    let path = dir.join("signed.pdf");
    std::fs::copy(moonowl::fixture::signed_pdf(), &path).expect("a copy of the fixture");
    let path = path.to_string_lossy().into_owned();
    let before = std::fs::read(&path).expect("read");

    let mut reader = open(&path);
    reader.press_chord("mod+a");
    reader.press_chord("mod+shift+h");
    reader.click(".markup-comment");
    reader.type_text("keep me");
    reader.press_chord("mod+enter");
    assert!(
        reader.harness.query_all(".ask-go").is_empty(),
        "nothing is asked"
    );
    let marks = render::open(&path).expect("reopens").markup();
    assert_eq!(marks.len(), 1);
    assert_eq!(marks[0].note, "keep me");
    assert!(std::fs::read(&path).expect("read").starts_with(&before));
}

/// **A write that cannot happen leaves the page as the file has it.** The
/// stand-in painted for the write does not stay on the page, where a removal
/// refused because the document had moved would show the mark gone.
#[cfg(unix)]
#[test]
fn a_refused_removal_leaves_the_mark_on_the_page() {
    let path = readable("moved-unmark");
    let (quads, _) = first_line(&render::open(&path).expect("opens"), 1);
    markup::add(&path, &[(1, quads)], "#ff6b6b", "").expect("written");
    let mut reader = open(&path);
    let red = |reader: &mut Reader| {
        let shot = reader.screenshot();
        let mut close = 0;
        for y in 0..shot.height {
            for x in 0..shot.width {
                let pixel = shot.at(x, y);
                if (0..3).all(|c| (pixel[c] as i32 - [0xff, 0x6b, 0x6b][c]).abs() <= 24) {
                    close += 1;
                }
            }
        }
        close
    };
    assert!(red(&mut reader) > 500, "the mark is drawn");

    std::fs::rename(&path, format!("{path}.moved")).expect("moved");
    reader.press_chord("mod+b");
    reader.click("[data-tab=\"contents\"]");
    reader.click(".markup-row .mark-drop");
    reader.click(".markup-row .mark-drop");
    let notice = reader.state().notice;
    assert!(notice.contains("no longer where"), "{notice}");
    assert!(red(&mut reader) > 500, "and still drawn");
}

/// **The panel lists the marks of a document it was open on at launch.**
/// Listed before the marks are read, the empty list would be kept until the
/// next write.
#[test]
fn the_panel_open_at_launch_lists_the_marks() {
    let dir = std::env::temp_dir().join(format!("moonowl-marked-{}-launch", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory to write in");
    let path = dir.join("contents.pdf");
    std::fs::copy(moonowl::fixture::contents_pdf(), &path).expect("a copy of the fixture");
    let path = path.to_string_lossy().into_owned();
    let (quads, _) = first_line(&render::open(&path).expect("opens"), 1);
    markup::add(&path, &[(1, quads)], "#ffd60a", "").expect("written");
    // Opened once before, so the journal already holds the mark and reading
    // it again changes nothing in it.
    let options = || Options {
        settings: vec![("show_sidebar".into(), serde_json::json!(true))],
        config: dir.join("config"),
        ..Options::default()
    };
    drop(Reader::open_with(&path, options()));
    let reader = Reader::open_with(&path, options());
    assert_eq!(reader.state().sidebar.as_deref(), Some("contents"));
    assert_eq!(reader.harness.query_all(".markup-row").len(), 1);
}

/// **A rebuild that brings highlights of its own still lost the reader's.**
/// Any highlight in the new file could otherwise be read as "the reader's
/// were taken off in another app", and they would be dropped with nothing to
/// restore.
#[test]
fn a_rebuild_with_highlights_of_its_own_offers_the_lost_ones_back() {
    let path = readable("rebuilt-marked");
    let mut reader = open(&path);
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-swatch");

    // The compiler's output, with a highlight of its own on page 3.
    std::fs::copy(moonowl::fixture::prose_pdf(), &path).expect("recompiled");
    let (quads, _) = first_line(&render::open(&path).expect("opens"), 3);
    markup::add(&path, &[(3, quads)], "#5ac8fa", "pdfcomment").expect("written");
    reader.document_changed(&path);
    assert_eq!(
        reader.state().notice,
        "This version of the document lost a highlight. The sidebar can put it back.",
    );
    reader.press_chord("mod+b");
    reader.click("[data-tab=\"contents\"]");
    assert_eq!(
        reader.harness.text_content(".markup-restore"),
        "Restore 1 highlight"
    );
}

/// **A highlight a rebuild lost is still kept when a new mark takes its
/// place in the file**: the same page, colour, length of quote and place in
/// the page's list.
#[test]
fn a_lost_highlight_is_kept_beside_a_new_mark_in_its_place() {
    let path = readable("lost-and-new");
    let document = render::open(&path).expect("opens");
    let text = document.text_of(0);
    let first = text.quads(0, 6);
    let quote = markup::quote_under(&text, &first);
    let other = (7..text.chars.len() - 6)
        .map(|from| text.quads(from, from + 6))
        .find(|quads| markup::quote_under(&text, quads).len() == quote.len())
        .expect("another passage as long");
    drop(document);
    markup::add(&path, &[(1, first)], "#ffd60a", "Moonowl").expect("written");
    let mut reader = open(&path);

    std::fs::copy(moonowl::fixture::prose_pdf(), &path).expect("recompiled");
    reader.document_changed(&path);
    markup::add(&path, &[(1, other)], "#ffd60a", "Moonowl").expect("written");
    reader.document_changed(&path);

    moonowl::store::flush();
    let library = moonowl::library::load(&reader.config);
    let held: Vec<_> = (library.files.iter())
        .flat_map(|entry| &entry.highlights)
        .collect();
    assert_eq!(held.len(), 2, "{held:?}");
    assert_eq!(held.iter().filter(|held| held.lost).count(), 1);
}

/// …and a recoloured mark, which is a new mark on the same words, is not
/// taken for one a rebuild lost.
#[test]
fn the_only_mark_recoloured_is_not_lost() {
    let path = readable("recoloured-only");
    let mut reader = open(&path);
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-swatch");
    let was = render::open(&path).expect("reopens").markup()[0]
        .color
        .clone();
    reader.click_on_page(1, (0.30, LINE));
    reader.click_nth(".mark-swatch", 2);
    let marks = render::open(&path).expect("reopens").markup();
    assert_eq!(marks.len(), 1);
    assert_ne!(marks[0].color, was, "recoloured");
    assert_eq!(reader.state().notice, "");
    reader.press_chord("mod+b");
    reader.click("[data-tab=\"contents\"]");
    assert_eq!(reader.harness.query_all(".markup-row").len(), 1);
    assert!(reader.harness.query(".markup-restore").is_none());
}

/// **A mark kept only in Moonowl waits for a write**, as a mark in the file
/// does. A refused write puts back the journal as it was when the write
/// began, and a mark taken off in between would come back with it.
#[test]
fn a_mark_only_in_moonowl_waits_for_a_write() {
    let path = readable("beside-writing");
    let mut reader = open(&path);
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-swatch");
    // Rebuilt, so the mark is held only in Moonowl.
    std::fs::copy(moonowl::fixture::prose_pdf(), &path).expect("recompiled");
    reader.document_changed(&path);
    reader.press_chord("mod+b");
    reader.click("[data-tab=\"contents\"]");
    assert_eq!(reader.harness.query_all(".markup-row").len(), 1);

    reader.while_writing(|reader| {
        reader.sweep_page(2, (0.10, LINE), (0.55, LINE));
        reader.click(".markup-swatch");
        reader.click(".markup-row .mark-drop");
        reader.click(".markup-row .mark-drop");
        assert_eq!(
            reader.state().notice,
            "Still writing the last change into the document. Try again in a moment."
        );
    });
    assert_eq!(
        reader.harness.query_all(".markup-row").len(),
        2,
        "the mark kept only in Moonowl is still listed, beside the new one"
    );
}

/// **⌘W waits for a write**, as Close file does, so the reader hears
/// whether the highlight went in.
#[test]
fn closing_the_window_during_a_write_waits() {
    use moonowl::app::Ask;
    let mut reader = open(&readable("close-window-writing"));
    reader.while_writing(|reader| {
        reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
        reader.click(".markup-swatch");
        reader.press_chord("mod+w");
        assert_eq!(
            reader.state().notice,
            "Still writing the last change into the document. Try again in a moment."
        );
    });
    assert!(
        !reader.asks().iter().any(|ask| matches!(ask, Ask::Close)),
        "{:?}",
        reader.asks()
    );
}

/// The document's text is not read while a highlight is being written,
/// since the write lets go of the document until it lands.
#[test]
fn the_text_is_not_saved_while_a_highlight_is_written() {
    let path = readable("text-while-writing");
    let to = path.replace(".pdf", ".txt");
    let mut reader = Reader::open_with(
        &path,
        Options {
            chooses: vec![vec![to.clone()], vec![to.clone()]],
            ..Options::default()
        },
    );
    let save_text = |reader: &mut Reader| {
        reader.click(".chip.title");
        reader.click("[data-item=save-text]");
        reader.settle();
    };
    reader.while_writing(|reader| {
        reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
        reader.click(".markup-swatch");
        save_text(reader);
        assert!(reader.dialogs().is_empty(), "no file is asked for");
        assert_eq!(
            reader.state().notice,
            "Still writing the last change into the document. Try again in a moment."
        );
    });
    assert!(!std::path::Path::new(&to).exists());
    save_text(&mut reader);
    assert!(
        std::path::Path::new(&to).exists(),
        "{}",
        reader.state().notice
    );
}

/// The document's text is saved while the document reloads, since a reload
/// keeps the document until the new one is ready.
#[test]
fn the_text_is_saved_while_the_document_reloads() {
    let path = readable("text-while-reloading");
    let to = path.replace(".pdf", ".txt");
    let mut reader = Reader::open_with(
        &path,
        Options {
            chooses: vec![vec![to.clone()]],
            ..Options::default()
        },
    );
    reader.while_writing(|reader| {
        reader.document_changed(&path);
        reader.click(".chip.title");
        reader.click("[data-item=save-text]");
        reader.settle();
    });
    assert!(
        std::path::Path::new(&to).exists(),
        "{}",
        reader.state().notice
    );
}

/// **A refused highlight is kept even with no window to hear of it.** The
/// window may have closed, or the app be quitting, by the time the write is
/// refused, so the thread that wrote keeps it.
#[cfg(unix)]
#[test]
fn a_refused_highlight_is_kept_with_no_window_to_land_in() {
    use std::os::unix::fs::PermissionsExt;
    let path = readable("refused-unheard");
    let folder = std::path::Path::new(&path)
        .parent()
        .expect("a folder")
        .to_path_buf();
    let mut reader = open(&path);
    // The folder refuses the new file, so the write is refused.
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o555)).expect("locked");
    let kept = |reader: &Reader| {
        moonowl::store::flush();
        let library = moonowl::library::load(&reader.config);
        library
            .files
            .iter()
            .map(|entry| entry.highlights.len())
            .sum::<usize>()
    };
    reader.while_writing(|reader| {
        reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
        reader.click(".markup-swatch");
        assert_eq!(kept(reader), 1, "kept before the window has heard");
    });
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755)).expect("unlocked");
    assert!(
        reader.state().notice.contains("kept only in Moonowl"),
        "{}",
        reader.state().notice
    );
    assert_eq!(kept(&reader), 1, "and kept once, not again by the window");
}

/// **A highlight refused because the document was changing is not kept
/// beside it.** The notice asks for the passage to be marked again, and
/// marking it again leaves one mark, in the document.
#[test]
fn a_highlight_refused_while_the_document_changed_can_be_made_again() {
    let path = readable("refused-for-now");
    let mut reader = open(&path);
    let kept = |reader: &Reader| {
        moonowl::store::flush();
        let library = moonowl::library::load(&reader.config);
        (library.files.iter())
            .flat_map(|entry| &entry.highlights)
            .filter(|held| held.annotation_id.is_none())
            .count()
    };
    // Written behind the reader's back, so the write is refused.
    let (line, _) = first_line(&render::open(&path).expect("opens"), 2);
    markup::add(&path, &[(2, line)], "#74c0fc", "Zotero").expect("theirs is written");
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-swatch");
    assert_eq!(reader.state().notice, markup::CHANGED);
    assert_eq!(kept(&reader), 0, "nothing is kept only in Moonowl");

    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-swatch");
    assert_eq!(render::open(&path).expect("reopens").markup().len(), 2);
    assert_eq!(kept(&reader), 0, "and the passage is marked once");
}

/// **A document that does not end as a whole PDF does is still marked**
/// when it is the draft that was opened. pdfium reads one with junk after
/// its end marker, and nothing is writing it.
#[test]
fn a_document_with_junk_after_its_end_is_marked() {
    let path = readable("junk-after-end");
    let mut bytes = std::fs::read(&path).expect("reads");
    bytes.extend(std::iter::repeat_n(b' ', 70_000));
    std::fs::write(&path, bytes).expect("writes");
    let mut reader = open(&path);
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-swatch");
    assert_eq!(
        render::open(&path).expect("reopens").markup().len(),
        1,
        "{}",
        reader.state().notice
    );
}

/// **The comment on a new highlight is kept when the write is refused.**
/// Refused for good, it is kept with the highlight beside the document.
#[cfg(unix)]
#[test]
fn a_new_highlights_comment_is_kept_when_the_write_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    let path = readable("comment-kept");
    let folder = std::path::Path::new(&path)
        .parent()
        .expect("a folder")
        .to_path_buf();
    let mut reader = open(&path);
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o555)).expect("locked");
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-comment");
    reader.type_text("Worth a second look");
    reader.press_chord("mod+enter");
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755)).expect("unlocked");
    let notice = reader.state().notice;
    assert!(
        notice.ends_with("The highlight and its comment are kept only in Moonowl."),
        "{notice}"
    );
    reader.press_chord("mod+b");
    reader.click("[data-tab=\"contents\"]");
    assert_eq!(
        reader.harness.text_content(".markup-note"),
        "Worth a second look"
    );
}

/// …and refused only because the document was changing, it is kept beside
/// the document too: the reload that follows takes the passage away, and
/// the words would go with it.
#[test]
fn a_new_highlights_comment_is_kept_while_the_document_changed() {
    let path = readable("comment-again");
    let mut reader = open(&path);
    let (line, _) = first_line(&render::open(&path).expect("opens"), 2);
    markup::add(&path, &[(2, line)], "#74c0fc", "Zotero").expect("theirs is written");
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-comment");
    reader.type_text("Worth a second look");
    reader.press_chord("mod+enter");
    let notice = reader.state().notice;
    assert!(
        notice.ends_with("The highlight and its comment are kept only in Moonowl."),
        "{notice}"
    );
    assert_eq!(render::open(&path).expect("reopens").markup().len(), 1);
    reader.document_changed(&path);
    reader.press_chord("mod+b");
    reader.click("[data-tab=\"contents\"]");
    assert!(reader
        .harness
        .text_content(".markup-note")
        .contains("Worth a second look"));
}

/// **A window that goes saves the palette being edited**, as closing the
/// Highlight colours window does.
#[test]
fn a_window_closed_over_the_colours_saves_the_palette() {
    let config = std::env::temp_dir().join(format!("moonowl-palettes-gone-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&config);
    let options = Options {
        config: config.clone(),
        ..Options::default()
    };
    let mut reader = Reader::open_with(&readable("palettes-gone"), options);
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-more");
    reader.click_nth(".colours-window .color-hex", 0);
    reader.press("End");
    for _ in 0..7 {
        reader.press("Backspace");
    }
    reader.type_text("#abcdef");
    drop(reader);
    moonowl::store::flush();
    let copy =
        std::fs::read_to_string(config.join("palettes").join("soft-copy.toml")).unwrap_or_default();
    assert!(copy.contains("#abcdef"), "{copy}");
    let settings = std::fs::read_to_string(config.join("settings.toml")).unwrap_or_default();
    assert!(
        settings.contains("highlight_palette = \"soft-copy\""),
        "{settings}"
    );
    let _ = std::fs::remove_dir_all(&config);
}

/// **A mark kept only in Moonowl is not taken for one in the file** that has
/// the same words and colour. Each mark in the file answers for one entry,
/// and the one kept beside the document stays.
#[cfg(unix)]
#[test]
fn a_mark_beside_the_document_survives_the_same_mark_in_it() {
    use std::os::unix::fs::PermissionsExt;
    let config = std::env::temp_dir().join(format!("moonowl-beside-and-in-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&config);
    let options = || Options {
        config: config.clone(),
        ..Options::default()
    };
    let path = readable("beside-and-in");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o444)).expect("read-only");
    let mut reader = Reader::open_with(&path, options());
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-swatch");
    drop(reader);
    moonowl::store::flush();

    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("writable");
    let mut reader = Reader::open_with(&path, options());
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-swatch");
    assert_eq!(render::open(&path).expect("reopens").markup().len(), 1);
    reader.press_chord("mod+b");
    reader.click("[data-tab=\"contents\"]");
    assert_eq!(reader.harness.query_all(".markup-row").len(), 2);
    assert_eq!(reader.harness.query_all(".markup-beside").len(), 1);
}

/// **A mark kept only in Moonowl and put back is one mark**, in the file.
#[cfg(unix)]
#[test]
fn a_mark_beside_the_document_put_back_is_listed_once() {
    use std::os::unix::fs::PermissionsExt;
    let config = std::env::temp_dir().join(format!("moonowl-beside-back-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&config);
    let options = || Options {
        config: config.clone(),
        ..Options::default()
    };
    let path = readable("beside-back");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o444)).expect("read-only");
    let mut reader = Reader::open_with(&path, options());
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-swatch");
    drop(reader);
    moonowl::store::flush();

    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("writable");
    let mut reader = Reader::open_with(&path, options());
    reader.press_chord("mod+b");
    reader.click("[data-tab=\"contents\"]");
    reader.click(".markup-restore");
    assert_eq!(render::open(&path).expect("reopens").markup().len(), 1);
    assert_eq!(reader.harness.query_all(".markup-row").len(), 1);
    assert!(reader.harness.query(".markup-beside").is_none());
}

/// **"Remove all" waits for a write under way**, even with only marks kept
/// beside the document to take away.
#[cfg(unix)]
#[test]
fn removing_every_mark_beside_the_document_waits_for_a_write() {
    use std::os::unix::fs::PermissionsExt;
    let config = std::env::temp_dir().join(format!("moonowl-beside-all-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&config);
    let options = || Options {
        config: config.clone(),
        ..Options::default()
    };
    let path = readable("beside-all");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o444)).expect("read-only");
    let mut reader = Reader::open_with(&path, options());
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-swatch");
    drop(reader);
    moonowl::store::flush();

    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("writable");
    let mut reader = Reader::open_with(&path, options());
    reader.while_writing(|reader| {
        reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
        reader.click(".markup-swatch");
        remove_all_highlights(reader);
        reader.click(".ask-go");
        assert_eq!(
            reader.state().notice,
            "Still writing the last change into the document. Try again in a moment."
        );
    });
    reader.click("[data-tab=\"contents\"]");
    assert!(
        reader.harness.query(".markup-beside").is_some(),
        "the mark beside the document is still there"
    );
}

/// A recompile takes down a question about the document, whose answer it may
/// have changed, and leaves a question about a palette up.
#[test]
fn a_recompile_leaves_a_question_about_a_palette_up() {
    let config = std::env::temp_dir().join(format!("moonowl-asked-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&config);
    std::fs::create_dir_all(config.join("palettes")).expect("a palettes directory");
    std::fs::write(
        config.join("palettes/mine.toml"),
        "name = \"Mine\"\ncolors = [\"#f7df8b\", \"#b5dcb4\", \"#f2b8b0\", \"#b3d4ef\", \"#f6c99a\", \"#d3c2ec\"]\n",
    )
    .expect("a palette of the reader's own");
    let path = readable("palette-asked");
    let options = Options {
        config: config.clone(),
        ..Options::default()
    };
    let mut reader = Reader::open_with(&path, options);
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-more");
    reader.click("[data-palette='mine']");
    reader.click_nth(".colours-window .pane-actions .chip.action", 1);
    assert_eq!(reader.harness.query_all(".ask-window").len(), 1, "it asks");
    reader.document_changed(&path);
    assert_eq!(
        reader.harness.query_all(".ask-window").len(),
        1,
        "the question about the palette is still up"
    );
    reader.click(".ask-go");
    assert!(!config.join("palettes/mine.toml").exists());
    let _ = std::fs::remove_dir_all(&config);
}

/// A sweep that ends at the very start of the next page still offers the
/// colours, under the words it took on the page before.
#[test]
fn a_sweep_that_ends_at_the_top_of_the_next_page_can_be_highlighted() {
    let mut reader = open(&readable("over-the-edge"));
    reader.resize(800, 2600);
    let from = reader.point_on(1, (0.10, LINE));
    let to = reader.point_on(2, (0.0, 0.0));
    reader.sweep(from, to);
    assert!(
        reader.harness.query(".markup-popover").is_some(),
        "the colours are offered: {}",
        reader.state().notice
    );
}

/// **A highlight's popup comes out with it**, by either way a highlight is
/// taken out. Left behind, it is a note on the page that points at nothing.
/// A recoloured highlight is changed in place and keeps its popup.
#[test]
fn a_highlight_takes_its_popup_with_it() {
    // Whether the file still has a popup, and how many highlights page one
    // has.
    fn left(path: &str) -> (bool, usize) {
        let bytes = std::fs::read(path).expect("the file");
        let popup = String::from_utf8_lossy(&bytes).contains("/Popup");
        let document = render::open(path).expect("opens");
        let marks = document
            .markup()
            .iter()
            .filter(|mark| mark.page == 1 && mark.style == markup::Style::Highlight)
            .count();
        (popup, marks)
    }
    let copy = |name: &str| {
        let dir = std::env::temp_dir().join(format!("moonowl-popup-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a directory to write in");
        let path = dir.join("notes.pdf");
        std::fs::copy(moonowl::fixture::notes_pdf(), &path).expect("a copy of the fixture");
        path.to_string_lossy().into_owned()
    };
    let comment = |path: &str| {
        let document = render::open(path).expect("opens");
        let marks = document.markup();
        marks
            .iter()
            .find(|mark| mark.page == 1 && mark.style == markup::Style::Highlight)
            .expect("the comment")
            .index
    };

    let path = copy("removed");
    assert_eq!(left(&path), (true, 1));
    markup::remove(&path, 1, comment(&path)).expect("taken out");
    assert_eq!(left(&path), (false, 0), "removed");

    let path = copy("recoloured");
    markup::recolour(&path, 1, comment(&path), "#00ff00").expect("recoloured");
    assert_eq!(left(&path), (true, 1), "recoloured");

    let path = copy("all");
    markup::remove_all(&path, &[1]).expect("all taken out");
    assert_eq!(left(&path), (false, 0), "all removed");
}

/// **A folder that refuses the write keeps the highlight in Moonowl.** The
/// document itself can be opened for writing, so the check before the write
/// passes, and what the disk refuses is the new file beside it.
#[cfg(unix)]
#[test]
fn a_folder_that_refuses_the_write_keeps_the_highlight() {
    use std::os::unix::fs::PermissionsExt;
    let path = readable("folder-refuses");
    let folder = std::path::Path::new(&path)
        .parent()
        .expect("a folder")
        .to_path_buf();
    let mut reader = open(&path);
    let before = std::fs::read(&path).expect("the document");
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o555)).expect("locked");
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-swatch");
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755)).expect("unlocked");
    assert_eq!(
        std::fs::read(&path).expect("the document"),
        before,
        "the document changed"
    );
    assert!(
        reader.state().notice.contains("kept only in Moonowl"),
        "{}",
        reader.state().notice
    );
    reader.press_chord("mod+b");
    reader.click("[data-tab=\"contents\"]");
    assert_eq!(
        reader.harness.query_all(".markup-row").len(),
        1,
        "the highlight is still listed"
    );
}

/// "Remove all highlights", at the foot of the Highlights list in the
/// Contents panel.
fn remove_all_highlights(reader: &mut Reader) {
    if reader.harness.query("[data-item='unmark-all']").is_none() {
        if reader.state().sidebar.is_none() {
            reader.press_chord("mod+b");
        }
        reader.click("[data-tab=\"contents\"]");
    }
    reader.click("[data-item='unmark-all']");
}

#[test]
fn an_underline_and_a_strike_out_are_marks_like_a_highlight() {
    let path = scratch("lined");
    let name = path.to_str().unwrap().to_string();
    let document = render::open(&name).expect("the fixture opens");
    let (first, _) = first_line(&document, 1);
    let (second, _) = first_line(&document, 2);
    drop(document);

    for (page, quads, colour, style) in [
        (1, &first, "#e03131", markup::Style::Underline),
        (2, &second, "#74c0fc", markup::Style::Strikeout),
    ] {
        markup::add_noted(
            &name,
            &[(page, quads.clone())],
            colour,
            style,
            "Moonowl",
            "",
        )
        .expect("written");
    }
    let bytes = std::fs::read(&path).expect("the file");
    let written = String::from_utf8_lossy(&bytes);
    assert!(written.contains("/Underline") && written.contains("/StrikeOut"));

    // Read back in their own styles, and in their colours although each
    // carries an appearance stream, which draws its line with a stroke.
    let marks = render::open(&name).expect("reopened").markup();
    let styles: Vec<_> = marks
        .iter()
        .map(|mark| (mark.style, mark.color.as_str()))
        .collect();
    assert_eq!(
        styles,
        [
            (markup::Style::Underline, "#e03131"),
            (markup::Style::Strikeout, "#74c0fc")
        ]
    );

    // Recoloured, an underline stays an underline.
    markup::recolour(&name, 1, marks[0].index, "#2f9e44").expect("recoloured");
    let marks = render::open(&name).expect("reopened").markup();
    let first_mark = marks
        .iter()
        .find(|mark| mark.page == 1)
        .expect("still there");
    assert_eq!(first_mark.style, markup::Style::Underline);
    assert_eq!(first_mark.color, "#2f9e44");

    for mark in &marks {
        markup::remove(&name, mark.page, mark.index).expect("taken out");
    }
    assert!(render::open(&name).expect("reopened").markup().is_empty());
}

#[test]
fn the_popover_strikes_out_in_the_colour_pressed() {
    let path = readable("struck");
    let mut reader = open(&path);
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    assert!(
        reader.harness.query(".markup-style").is_none(),
        "the styles wait behind their button"
    );
    reader.click(".markup-styles-button");
    reader.click(".markup-style.strikeout");
    assert!(
        reader.harness.query(".markup-popover").is_some(),
        "choosing the style leaves the swatches up"
    );
    assert!(
        reader.harness.query(".markup-style").is_none(),
        "and puts the styles away"
    );
    assert_eq!(
        reader.harness.query_all(".markup-swatch.lined").len(),
        6,
        "and each swatch shows a line"
    );
    let chosen = reader
        .harness
        .attr(".markup-swatch", "data-colour")
        .unwrap_or_default();
    reader.click(".markup-swatch");

    let marks = render::open(&path).expect("reopens").markup();
    assert_eq!(marks.len(), 1);
    assert_eq!(marks[0].style, markup::Style::Strikeout);
    assert_eq!(marks[0].color, chosen);

    // The style is kept for the next passage, and Highlight goes back to
    // highlighting.
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    assert_eq!(
        reader.text_all(".markup-styles-button"),
        vec!["Strike out".to_string()]
    );
    reader.click(".markup-styles-button");
    assert!(reader.harness.query(".markup-style.strikeout.on").is_some());
    reader.click(".markup-style.highlight");
    assert!(reader.harness.query(".markup-swatch.lined").is_none());
}

#[test]
fn the_popover_can_be_turned_off_from_itself() {
    let mut reader = open(&readable("unoffered"));
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-hide");
    assert!(reader.harness.query(".markup-popover").is_none());
    assert!(
        reader.state().notice.contains("Settings"),
        "the notice says how to get it back: {}",
        reader.state().notice
    );
    assert!(
        !reader.harness.query_all(".selected").is_empty(),
        "and the passage stays selected"
    );
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    assert!(
        reader.harness.query(".markup-popover").is_none(),
        "the next selection offers nothing"
    );

    // Brought up by the key, the same button switches it back on, and the
    // popover stays.
    reader.press_chord("mod+shift+h");
    assert_eq!(
        reader
            .harness
            .attr(".markup-hide", "aria-pressed")
            .as_deref(),
        Some("true")
    );
    reader.click(".markup-hide");
    assert!(reader.harness.query(".markup-popover").is_some());
    assert_eq!(
        reader.state().notice,
        "The menu appears again when you select text."
    );
    reader.click(".markup-close");
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    assert!(
        reader.harness.query(".markup-popover").is_some(),
        "the next selection offers the colours again"
    );
}

#[test]
fn an_area_boxed_with_alt_is_kept_as_a_square() {
    let path = readable("boxed");
    let mut reader = open(&path);
    reader.box_page(1, (0.2, 0.4), (0.6, 0.7));
    assert!(
        reader.harness.query(".area-box").is_some(),
        "the box is drawn"
    );
    assert!(
        reader.harness.query(".markup-style").is_none()
            && reader.harness.query(".markup-copy").is_some(),
        "and only the colours and Copy are offered for it"
    );
    assert_eq!(reader.harness.query_all(".markup-swatch.boxed").len(), 6);
    let chosen = reader
        .harness
        .attr(".markup-swatch", "data-colour")
        .unwrap_or_default();
    reader.click(".markup-swatch");
    assert!(
        reader.harness.query(".area-box").is_none(),
        "the dashed box goes"
    );

    let document = render::open(&path).expect("reopens");
    let marks = document.markup();
    assert_eq!(marks.len(), 1);
    assert_eq!(marks[0].style, markup::Style::Area);
    assert_eq!(marks[0].color, chosen);
    let size = document.size_of(0);
    let [area] = marks[0].quads[..] else {
        panic!("an area is one box");
    };
    assert!(
        (area.left / size.width - 0.2).abs() < 0.02
            && (area.top / size.height - 0.4).abs() < 0.02
            && (area.width / size.width - 0.4).abs() < 0.02
            && (area.height / size.height - 0.3).abs() < 0.02,
        "the box is where it was drawn: {area:?} on {size:?}"
    );
    drop(document);
    let bytes = std::fs::read(&path).expect("the file");
    assert!(String::from_utf8_lossy(&bytes).contains("/Square"));

    // Recoloured, it stays a box, under the name it had.
    let name = || {
        let file = lopdf::Document::load(&path).unwrap();
        let page = *file.get_pages().get(&1).unwrap();
        let annotations = file.get_dictionary(page).unwrap().get(b"Annots").unwrap();
        let annotations = file.dereference(annotations).unwrap().1.as_array().unwrap();
        let mark = file
            .get_dictionary(annotations[0].as_reference().unwrap())
            .unwrap();
        lopdf::decode_text_string(mark.get(b"NM").unwrap()).unwrap()
    };
    let named = name();
    assert!(named.starts_with("moonowl-area"), "{named}");
    markup::recolour(&path, 1, marks[0].index, "#ffa8a8").expect("recoloured");
    let marks = render::open(&path).expect("reopens").markup();
    assert_eq!(
        (marks[0].style, marks[0].color.as_str()),
        (markup::Style::Area, "#ffa8a8")
    );
    assert_eq!(name(), named);

    // And it comes out again.
    markup::remove(&path, 1, marks[0].index).expect("taken out");
    assert!(render::open(&path).expect("reopens").markup().is_empty());
}

/// **An underline and a strike-out on a turned page** are written and read
/// back where the words are, and drawn there.
#[test]
fn an_underline_and_a_strike_out_on_a_turned_page_are_where_the_words_are() {
    for style in [markup::Style::Underline, markup::Style::Strikeout] {
        let dir = std::env::temp_dir().join(format!(
            "moonowl-marked-{}-turned-{style:?}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("a directory to write in");
        let path = dir.join("turned.pdf");
        std::fs::copy(moonowl::fixture::turned_pdf(90), &path).expect("a copy of the fixture");
        let path = path.to_string_lossy().into_owned();
        let document = render::open(&path).expect("opens");
        let text = document.text_of(0);
        let words = text.quads(0, text.chars.len());
        drop(document);
        markup::add_noted(&path, &[(1, words.clone())], "#e03131", style, "", "").expect("written");
        let document = render::open(&path).expect("reopens");
        let marks = document.markup();
        assert_eq!(marks.len(), 1);
        assert_eq!(marks[0].style, style);
        let near = |a: &Rect, b: &Rect| {
            (a.left - b.left).abs() < 1.0
                && (a.top - b.top).abs() < 1.0
                && (a.width - b.width).abs() < 1.0
                && (a.height - b.height).abs() < 1.0
        };
        assert!(
            !words.is_empty()
                && marks[0].quads.len() == words.len()
                && (marks[0].quads.iter().zip(&words)).all(|(mark, word)| near(mark, word)),
            "{style:?}: {:?} against {words:?}",
            marks[0].quads
        );
        // Every red pixel is on the words' box, a little widened.
        let size = document.size_of(0);
        // Drawn at four times the size, so that pdfium's line, one point
        // wide, covers whole pixels wherever the font puts the words.
        const SCALE: f64 = 4.0;
        let (width, height) = (
            (size.width * SCALE).round() as u32,
            (size.height * SCALE).round() as u32,
        );
        let page = document
            .render_owned(0, width, height, moonowl::layout::View::WHOLE)
            .expect("the page draws");
        let (mut red, mut astray, mut across) = (0, 0, 0.0);
        for (at, px) in page.bgra.chunks(4).enumerate() {
            if px[2] > 180 && px[1] < 120 && px[0] < 120 {
                red += 1;
                let (x, y) = (
                    (at as u32 % width) as f64 / SCALE,
                    (at as u32 / width) as f64 / SCALE,
                );
                let on = words.iter().find(|word| {
                    (word.left - 3.0..=word.left + word.width + 3.0).contains(&x)
                        && (word.top - 3.0..=word.top + word.height + 3.0).contains(&y)
                });
                astray += usize::from(on.is_none());
                if let Some(word) = on {
                    across += (x - word.left) / word.width;
                }
            }
        }
        assert!(red > 20, "{style:?}: the line is drawn: {red}");
        assert_eq!(astray, 0, "{style:?}: and only over the words");
        // The page is turned a quarter clockwise, so its words run down it
        // with the foot of their letters on the left. An underline is drawn
        // along that side of them, and a strike-out through their middle.
        let across = across / red as f64;
        let wanted = match style {
            markup::Style::Underline => 0.0..0.2,
            _ => 0.35..0.65,
        };
        assert!(
            wanted.contains(&across),
            "{style:?}: {across:.2} across the words"
        );
    }
}

/// **A box a rebuild took is put back where it was drawn**, not around the
/// words under it: it marks a place, and over a scan there are no words.
#[test]
fn a_box_a_rebuild_took_is_put_back_where_it_was_drawn() {
    let path = readable("boxed-rebuilt");
    let mut reader = open(&path);
    reader.box_page(1, (0.2, 0.4), (0.6, 0.7));
    reader.click(".markup-swatch");
    let drawn = render::open(&path).expect("reopens").markup()[0]
        .quads
        .clone();

    std::fs::copy(moonowl::fixture::prose_pdf(), &path).expect("recompiled");
    reader.document_changed(&path);
    reader.press_chord("mod+b");
    reader.click("[data-tab=\"contents\"]");
    reader.click(".markup-restore");
    assert_eq!(reader.state().notice, "1 highlight restored.");
    let marks = render::open(&path).expect("reopens").markup();
    assert_eq!(marks.len(), 1);
    assert_eq!(marks[0].style, markup::Style::Area);
    let [was] = drawn[..] else { panic!("one box") };
    let [now] = marks[0].quads[..] else {
        panic!("one box")
    };
    assert!(
        (was.left - now.left).abs() < 0.5
            && (was.top - now.top).abs() < 0.5
            && (was.width - now.width).abs() < 0.5
            && (was.height - now.height).abs() < 0.5,
        "{now:?} is where {was:?} was"
    );
}

/// **A square another program wrote is not a mark of Moonowl's**: a
/// reviewer's rectangle is a comment, and "Remove all highlights" leaves it.
#[test]
fn a_square_from_another_program_is_not_a_mark() {
    let dir = std::env::temp_dir().join(format!("moonowl-square-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory to write in");
    let path = dir.join("notes.pdf");
    std::fs::copy(moonowl::fixture::notes_pdf(), &path).expect("a copy of the fixture");
    let path = path.to_string_lossy().into_owned();
    let areas = |path: &str| {
        let marks = render::open(path).expect("opens").markup();
        marks
            .iter()
            .filter(|mark| mark.style == markup::Style::Area)
            .count()
    };
    assert_eq!(areas(&path), 0);
    markup::remove_all(&path, &[1]).expect("removed");
    let bytes = std::fs::read(&path).expect("the file");
    assert!(
        String::from_utf8_lossy(&bytes).contains("/Square"),
        "the square stays"
    );
}

#[test]
fn an_alt_click_boxes_nothing() {
    let mut reader = open(&readable("unboxed"));
    reader.box_page(1, (0.3, 0.5), (0.3, 0.5));
    assert!(reader.harness.query(".area-box").is_none());
    assert!(reader.harness.query(".markup-popover").is_none());
}

/// **A highlight changes nothing else on its page.** The other annotations
/// there, written by somebody else and with no appearance of their own, are
/// as they were: pdfium makes an appearance for every annotation it draws,
/// and only the new mark should get one.
#[test]
fn a_highlight_leaves_the_other_annotations_on_its_page_alone() {
    let dir = std::env::temp_dir().join(format!("moonowl-others-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory to write in");
    let path = dir.join("notes.pdf");
    std::fs::copy(moonowl::fixture::notes_pdf(), &path).expect("a copy of the fixture");
    let path = path.to_string_lossy().into_owned();
    // Every annotation on page 1 that is not a highlight, as its dictionary.
    let others = |path: &str| {
        let document = lopdf::Document::load(path).expect("lopdf reads it");
        let page = *document.get_pages().get(&1).expect("page 1");
        let annots = document
            .get_dictionary(page)
            .and_then(|page| page.get(b"Annots"))
            .and_then(|annots| annots.as_array())
            .expect("annotations")
            .clone();
        annots
            .iter()
            .filter_map(|annot| document.dereference(annot).ok())
            .filter_map(|(_, annot)| annot.as_dict().ok().cloned())
            .filter(|annot| {
                annot.get(b"Subtype").and_then(|s| s.as_name()).ok() != Some(b"Highlight")
            })
            // pdfium writes every dictionary's keys in its own order.
            .map(|annot| {
                (annot.iter())
                    .map(|(key, value)| format!("{} {value:?}", String::from_utf8_lossy(key)))
                    .collect::<std::collections::BTreeSet<_>>()
            })
            .collect::<Vec<_>>()
    };
    let before = others(&path);
    let quads = vec![Rect {
        left: 72.0,
        top: 80.0,
        width: 200.0,
        height: 20.0,
    }];
    markup::add(&path, &[(1, quads)], "#ffd60a", "Moonowl").expect("written");
    assert_eq!(others(&path), before);
}

/// A highlight on a page of links leaves nothing behind for the links:
/// pdfium draws nothing for a link, so none is given a stand-in appearance,
/// and the file grows by the highlight alone, as on a page with no links.
#[test]
fn a_highlight_on_a_page_of_links_adds_only_itself() {
    let dir = std::env::temp_dir().join(format!("moonowl-linked-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory to write in");
    let count = |path: &str| {
        lopdf::Document::load(path)
            .expect("lopdf reads it")
            .objects
            .len()
    };
    let quads = vec![Rect {
        left: 72.0,
        top: 80.0,
        width: 200.0,
        height: 20.0,
    }];
    // Page 1 carries two links; page 4 carries nothing.
    let grown: Vec<usize> = [1, 4]
        .into_iter()
        .map(|page| {
            let path = dir.join(format!("links-{page}.pdf"));
            std::fs::copy(moonowl::fixture::links_pdf(), &path).expect("a copy of the fixture");
            let path = path.to_string_lossy().into_owned();
            let before = count(&path);
            markup::add(&path, &[(page, quads.clone())], "#ffd60a", "Moonowl").expect("written");
            count(&path) - before
        })
        .collect();
    assert_eq!(
        grown[0], grown[1],
        "objects added on the linked page, and on the plain one"
    );
}

/// A mark is marked for printing, as Acrobat needs to print it.
#[test]
fn a_mark_is_printed() {
    let path = scratch("printed");
    let path = path.to_str().unwrap();
    let document = render::open(path).expect("the fixture opens");
    let (quads, _) = first_line(&document, 1);
    drop(document);
    markup::add(path, &[(1, quads)], "#ffd60a", "Moonowl").expect("written");
    let flags = || -> Vec<i64> {
        let document = lopdf::Document::load(path).expect("lopdf reads it");
        (document.objects.values())
            .filter_map(|object| object.as_dict().ok())
            .filter(|annot| {
                annot.get(b"Subtype").and_then(|s| s.as_name()).ok() == Some(b"Highlight")
            })
            .map(|annot| annot.get(b"F").and_then(|f| f.as_i64()).unwrap_or(0))
            .collect()
    };
    let read = flags();
    assert_eq!(read.len(), 1);
    assert_ne!(read[0] & 4, 0, "/F has the Print bit");
    // A mark another program wrote with no Print bit gets it when it is
    // recoloured.
    let mut document = lopdf::Document::load(path).unwrap();
    for object in document.objects.values_mut() {
        if let Ok(annot) = object.as_dict_mut() {
            if annot.get(b"Subtype").and_then(|s| s.as_name()).ok() == Some(b"Highlight") {
                annot.set("F", 0);
            }
        }
    }
    document.save(path).unwrap();
    let index = render::open(path).unwrap().markup()[0].index;
    markup::recolour(path, 1, index, "#2f9e44").expect("recoloured");
    assert_ne!(flags()[0] & 4, 0, "the recoloured mark has the Print bit");
    // Taking its comment out changes nothing else about it.
    let mut document = lopdf::Document::load(path).unwrap();
    for object in document.objects.values_mut() {
        if let Ok(annot) = object.as_dict_mut() {
            if annot.get(b"Subtype").and_then(|s| s.as_name()).ok() == Some(b"Highlight") {
                annot.set("F", 0);
            }
        }
    }
    document.save(path).unwrap();
    let index = render::open(path).unwrap().markup()[0].index;
    markup::set_note(path, 1, index, "A note.", "Moonowl").expect("noted");
    let index = render::open(path).unwrap().markup()[0].index;
    markup::set_note(path, 1, index, "", "Moonowl").expect("taken out");
    assert_eq!(flags()[0] & 4, 0, "the mark is still not printed");
}

/// **A mark can become another kind of mark** from its menu: a highlight an
/// underline, and back with undo. It keeps its colour.
#[test]
fn a_mark_changes_kind_and_keeps_its_colour() {
    let path = readable("restyled");
    let marks = || render::open(&path).expect("reopens").markup();
    let mut reader = open(&path);
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-swatch");
    let was = marks()[0].clone();
    assert_eq!(was.style, markup::Style::Highlight);

    reader.click_on_page(1, (0.30, LINE));
    assert!(reader
        .harness
        .query(".mark-style.on[data-style='highlight']")
        .is_some());
    reader.click(".mark-style[data-style='underline']");
    let now = marks();
    assert_eq!(now.len(), 1);
    assert_eq!(now[0].style, markup::Style::Underline);
    assert_eq!(now[0].color, was.color, "the same colour");
    assert_eq!(now[0].quads, was.quads, "over the same words");
    assert!(
        reader.harness.query(".mark-popover").is_none(),
        "the menu goes"
    );

    reader.press_chord("mod+z");
    assert_eq!(marks()[0].style, markup::Style::Highlight, "undone");
    drop(reader);

    // It keeps its comment, and what other programs name it by and file it
    // under.
    let mut file = lopdf::Document::load(&path).unwrap();
    let page = *file.get_pages().get(&1).unwrap();
    let annotation = |file: &lopdf::Document| -> lopdf::ObjectId {
        let annotations = file.get_dictionary(page).unwrap().get(b"Annots").unwrap();
        let annotations = file.dereference(annotations).unwrap().1.as_array().unwrap();
        annotations[0].as_reference().unwrap()
    };
    let id = annotation(&file);
    let mark = file.get_dictionary_mut(id).unwrap();
    for (key, value) in [
        ("Contents", "A note."),
        ("NM", "zotero-1234"),
        ("Subj", "Method"),
        ("RC", "<body><p>A note.</p></body>"),
        ("CreationDate", "D:20240131"),
        ("M", "D:20240201120000"),
    ] {
        mark.set(key, lopdf::Object::string_literal(value));
    }
    file.save(&path).unwrap();
    markup::restyle(&path, 1, 0, markup::Style::Strikeout).unwrap();
    let file = lopdf::Document::load(&path).unwrap();
    let mark = file.get_dictionary(annotation(&file)).unwrap();
    assert_eq!(
        mark.get(b"Subtype").unwrap().as_name().unwrap(),
        b"StrikeOut"
    );
    for (key, value) in [
        ("Contents", "A note."),
        ("NM", "zotero-1234"),
        ("Subj", "Method"),
        ("RC", "<body><p>A note.</p></body>"),
        // The day it was made stays the day written, with no time or zone
        // added.
        ("CreationDate", "D:20240131"),
    ] {
        let kept = lopdf::decode_text_string(mark.get(key.as_bytes()).unwrap()).unwrap();
        assert_eq!(kept, value, "{key}");
    }
    let changed = lopdf::decode_text_string(mark.get(b"M").unwrap()).unwrap();
    assert_ne!(changed, "D:20240201120000", "a new kind is a change");

    // A subject that only names the old kind, as Acrobat writes one, goes.
    let mut file = lopdf::Document::load(&path).unwrap();
    let id = annotation(&file);
    let mark = file.get_dictionary_mut(id).unwrap();
    mark.set("Subj", lopdf::Object::string_literal("Cross-Out"));
    file.save(&path).unwrap();
    markup::restyle(&path, 1, 0, markup::Style::Underline).unwrap();
    let file = lopdf::Document::load(&path).unwrap();
    let mark = file.get_dictionary(annotation(&file)).unwrap();
    assert!(mark.get(b"Subj").is_err(), "no subject naming the old kind");
    assert!(mark.get(b"NM").is_ok());
}

/// "Remove all highlights…" is in the Document menu while there are
/// highlights, and not otherwise.
#[test]
fn the_document_menu_removes_all_highlights() {
    let path = readable("unmark-from-menu");
    let mut reader = open(&path);
    reader.click(".chip.title");
    assert!(reader.harness.query("[data-item='unmark-all']").is_none());
    reader.press("Escape");

    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-swatch");
    reader.click(".chip.title");
    reader.click(".menu.document [data-item='unmark-all']");
    reader.click(".ask-go");
    assert!(render::open(&path).expect("reopens").markup().is_empty());
}

/// **The highlight colours stay on the page** when the words selected are
/// near its right edge, so that every button in them can be pressed.
#[test]
fn the_popover_stays_inside_the_page() {
    // A window as narrow as a phone's, where the page is narrower than
    // the colours are wide.
    let options = Options {
        width: 480,
        ..Options::default()
    };
    let mut reader = Reader::open_with(&readable("right-edge"), options);
    reader.sweep_page(1, (0.30, LINE), (0.45, LINE));
    assert!(reader.harness.query(".markup-popover").is_some());
    let page = reader.harness.layout_rect(".page");
    let popover = reader.harness.layout_rect(".markup-popover");
    assert!(
        popover.x >= page.x - 0.5 && popover.x + popover.width <= page.x + page.width + 0.5,
        "{popover:?} on {page:?}"
    );
    for button in [".markup-style", ".markup-hide", ".markup-close"] {
        if let Some(node) = reader.harness.query(button) {
            let rect = reader.harness.layout_rect_of(node);
            assert!(
                rect.x + rect.width <= page.x + page.width + 0.5,
                "{button} at {rect:?} on {page:?}"
            );
        }
    }
}

/// Closing the window or quitting writes a comment being typed first, and
/// the window goes only once it is written.
#[test]
fn closing_writes_the_comment_being_typed_first() {
    use moonowl::app::Ask;
    let path = readable("comment-closing");
    let mut reader = open(&path);
    for (words, quit) in [("Worth a second look", false), ("And a third", true)] {
        reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
        reader.click(".markup-comment");
        reader.type_text(words);
        match quit {
            false => reader.press_chord("mod+w"),
            true => reader.close_asked(true),
        }
        reader.settle();
        // A Quit goes by itself once the comment is in, and a close is
        // asked for again.
        let gone: &[Ask] = if quit { &[Ask::QuitAnswered] } else { &[] };
        assert_eq!(reader.asks(), gone);
        let notes: Vec<_> = (render::open(&path).expect("reopens").markup())
            .into_iter()
            .map(|mark| mark.note)
            .collect();
        assert!(notes.contains(&words.to_string()), "{notes:?}");
    }
    reader.press_chord("mod+w");
    reader.settle();
    assert_eq!(reader.asks().last(), Some(&Ask::Close));
}

/// The subtypes of the annotations on the first page, as the file has them.
fn subtypes(path: &str) -> Vec<String> {
    let document = lopdf::Document::load(path).expect("lopdf reads it");
    let (_, page) = document.get_pages().into_iter().next().expect("a page");
    let page = document.get_dictionary(page).expect("the page");
    let Ok(annots) = page.get(b"Annots") else {
        return Vec::new();
    };
    let annots = document.dereference(annots).expect("the list").1;
    (annots.as_array().expect("an array").iter())
        .map(|annot| {
            let annot = document.dereference(annot).expect("an annotation").1;
            let subtype = annot.as_dict().unwrap().get(b"Subtype").unwrap();
            String::from_utf8_lossy(subtype.as_name().unwrap()).into_owned()
        })
        .collect()
}

/// **A clean copy keeps no appearance of what it left out**, since a
/// note's appearance can hold its words. pdfium's whole save leaves out
/// what nothing refers to any more.
#[test]
fn a_clean_copy_keeps_no_appearance_of_what_it_left_out() {
    use lopdf::{dictionary, Object, Stream};
    let dir = std::env::temp_dir().join(format!("moonowl-without-ap-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("notes.pdf");
    let mut file = lopdf::Document::load(moonowl::fixture::notes_pdf()).unwrap();
    let appearance = file.add_object(Stream::new(
        dictionary! { "Type" => "XObject", "Subtype" => "Form", "BBox" => vec![0.into(), 0.into(), 20.into(), 20.into()] },
        b"BT /Helv 4 Tf 0 0 Td (Secret words) Tj ET".to_vec(),
    ));
    let page = *file.get_pages().get(&1).unwrap();
    let page = file.get_dictionary(page).unwrap();
    let sticky = file
        .dereference(page.get(b"Annots").unwrap())
        .unwrap()
        .1
        .as_array()
        .unwrap()[0]
        .as_reference()
        .unwrap();
    let sticky = file.get_object_mut(sticky).unwrap().as_dict_mut().unwrap();
    sticky.set("AP", dictionary! { "N" => Object::Reference(appearance) });
    file.save(&path).unwrap();
    let path = path.to_string_lossy().into_owned();
    let copy = dir.join("clean.pdf").to_string_lossy().into_owned();
    markup::copy_without(&path, &copy, markup::Leaving::ALL, true, None).unwrap();
    let copy = lopdf::Document::load(&copy).unwrap();
    let words = |stream: &Stream| {
        stream
            .decompressed_content()
            .unwrap_or_else(|_| stream.content.clone())
    };
    assert!(!(copy.objects.values())
        .filter_map(|object| object.as_stream().ok())
        .any(|stream| words(stream)
            .windows(12)
            .any(|window| window == b"Secret words")));
}

/// **A clean copy of a tagged document keeps nothing it left out**: the
/// structure tree names each annotation, and would otherwise keep a note's
/// words in the file.
#[test]
fn a_clean_copy_of_a_tagged_document_keeps_nothing_it_left_out() {
    use lopdf::{dictionary, Object};
    let dir = std::env::temp_dir().join(format!("moonowl-without-tagged-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("tagged.pdf");
    let mut file = lopdf::Document::load(moonowl::fixture::notes_pdf()).unwrap();
    let page = *file.get_pages().get(&1).unwrap();
    let sticky = (file.get_dictionary(page).unwrap())
        .get(b"Annots")
        .and_then(|annots| file.dereference(annots))
        .unwrap()
        .1
        .as_array()
        .unwrap()[0]
        .as_reference()
        .unwrap();
    let root = file.new_object_id();
    let element = file.add_object(dictionary! {
        "Type" => "StructElem", "S" => "Annot", "P" => root, "Pg" => page,
        "K" => dictionary! { "Type" => "OBJR", "Obj" => sticky, "Pg" => page },
    });
    let parents = file.add_object(dictionary! { "Nums" => vec![0.into(), element.into()] });
    file.objects.insert(
        root,
        Object::Dictionary(dictionary! {
            "Type" => "StructTreeRoot", "K" => vec![element.into()], "ParentTree" => parents,
        }),
    );
    (file.get_object_mut(sticky).unwrap().as_dict_mut().unwrap()).set("StructParent", 0);
    file.catalog_mut().unwrap().set("StructTreeRoot", root);
    file.save(&path).unwrap();
    let path = path.to_string_lossy().into_owned();
    let copy = dir.join("clean.pdf").to_string_lossy().into_owned();
    markup::copy_without(&path, &copy, markup::Leaving::ALL, true, None).unwrap();
    let copy = lopdf::Document::load(&copy).unwrap();
    let kept = (copy.objects.values()).any(|object| {
        object.as_dict().is_ok_and(|entries| {
            entries.get(b"Contents").and_then(|said| said.as_str()).ok()
                == Some(b"Check this against the second edition.")
        })
    });
    assert!(!kept, "the note is still in the file");
}

/// **A `/Popup` that names a link takes nothing with it.** Only a popup
/// is taken out with its highlight; a link named there by a careless
/// program stays.
#[test]
fn a_popup_that_names_a_link_leaves_the_link() {
    let dir = std::env::temp_dir().join(format!("moonowl-bad-popup-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("notes.pdf");
    let mut file = lopdf::Document::load(moonowl::fixture::notes_pdf()).unwrap();
    let page = *file.get_pages().get(&1).unwrap();
    let annots: Vec<lopdf::ObjectId> = (file.get_dictionary(page).unwrap())
        .get(b"Annots")
        .and_then(|annots| file.dereference(annots))
        .unwrap()
        .1
        .as_array()
        .unwrap()
        .iter()
        .map(|annot| annot.as_reference().unwrap())
        .collect();
    // Text, Highlight, Popup, Square, Link.
    let (highlight, link) = (annots[1], annots[4]);
    (file
        .get_object_mut(highlight)
        .unwrap()
        .as_dict_mut()
        .unwrap())
    .set("Popup", lopdf::Object::Reference(link));
    file.save(&path).unwrap();
    let path = path.to_string_lossy().into_owned();
    let copy = dir.join("clean.pdf").to_string_lossy().into_owned();
    let highlights = markup::Leaving {
        highlights: true,
        notes: false,
    };
    assert_eq!(
        markup::copy_without(&path, &copy, highlights, true, None),
        Ok(1)
    );
    // The highlight's own popup still names it as its `/Parent`, so it goes
    // too, from the copy and from the document.
    assert_eq!(subtypes(&copy), ["Text", "Square", "Link"]);
    markup::remove_all(&path, &[1]).unwrap();
    assert_eq!(subtypes(&path), ["Text", "Square", "Link"]);
}

/// **A copy without annotations leaves out what it is asked to**, with
/// each one's popup, and keeps the link and a square another program drew.
/// The document itself is not changed.
#[test]
fn a_copy_leaves_out_highlights_and_notes() {
    let dir = std::env::temp_dir().join(format!("moonowl-without-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a directory to write in");
    let notes = moonowl::fixture::notes_pdf();
    let before = subtypes(&notes);
    assert_eq!(before, ["Text", "Highlight", "Popup", "Square", "Link"]);
    let at = |name: &str| dir.join(name).to_string_lossy().into_owned();

    let only_notes = markup::Leaving {
        highlights: false,
        notes: true,
    };
    assert_eq!(
        markup::copy_without(&notes, &at("notes.pdf"), only_notes, true, None),
        Ok(1)
    );
    assert_eq!(
        subtypes(&at("notes.pdf")),
        ["Highlight", "Popup", "Square", "Link"]
    );

    assert_eq!(
        markup::copy_without(&notes, &at("all.pdf"), markup::Leaving::ALL, true, None),
        Ok(2)
    );
    assert_eq!(subtypes(&at("all.pdf")), ["Square", "Link"]);
    assert_eq!(subtypes(&notes), before, "the document is as it was");
    // What was left out is not in the file at all, not even in an earlier
    // version of it.
    let said = |path: &str| {
        let document = lopdf::Document::load(path).expect("lopdf reads it");
        let mut strings = Vec::new();
        let mut waiting: Vec<&lopdf::Object> = document.objects.values().collect();
        while let Some(object) = waiting.pop() {
            match object {
                lopdf::Object::String(bytes, _) => {
                    strings.push(String::from_utf8_lossy(bytes).into_owned())
                }
                lopdf::Object::Array(items) => waiting.extend(items),
                lopdf::Object::Dictionary(entries) => {
                    waiting.extend(entries.iter().map(|(_, v)| v))
                }
                lopdf::Object::Stream(stream) => waiting.extend(stream.dict.iter().map(|(_, v)| v)),
                _ => {}
            }
        }
        strings
    };
    let comment = "Check this against the second edition.";
    assert!(said(&notes).iter().any(|s| s == comment));
    assert!(!said(&at("all.pdf")).iter().any(|s| s == comment));
    assert!(!said(&at("all.pdf")).iter().any(|s| s == "A Reader"));

    // Nothing is written over when that is asked, and nothing is written
    // when there is nothing to leave out.
    assert!(
        markup::copy_without(&notes, &at("all.pdf"), markup::Leaving::ALL, true, None).is_err()
    );
    // Unless it is asked to, as after the save dialog asked about it.
    assert_eq!(
        markup::copy_without(&notes, &at("all.pdf"), markup::Leaving::ALL, false, None),
        Ok(2)
    );
    let plain = at("plain.pdf");
    moonowl::fixture::draft(std::path::Path::new(&plain), 2);
    assert_eq!(
        markup::copy_without(
            &plain,
            &at("plain-copy.pdf"),
            markup::Leaving::ALL,
            true,
            None
        ),
        Ok(0)
    );
    assert!(!dir.join("plain-copy.pdf").exists());
}

/// **A signed document has no clean copy**, since the signed part of the
/// file would still hold what the copy leaves out.
#[test]
fn a_signed_document_has_no_clean_copy() {
    let dir = std::env::temp_dir().join(format!("moonowl-without-{}-signed", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a directory to write in");
    let path = dir.join("signed.pdf");
    std::fs::copy(moonowl::fixture::signed_pdf(), &path).expect("a copy of the fixture");
    let path = path.to_string_lossy().into_owned();
    let document = render::open(&path).expect("opens");
    let (quads, _) = first_line(&document, 1);
    drop(document);
    markup::add(&path, &[(1, quads)], "#ffd60a", "Moonowl").expect("the mark is appended");

    let copy = dir.join("copy.pdf").to_string_lossy().into_owned();
    let refused = markup::copy_without(&path, &copy, markup::Leaving::ALL, true, None).unwrap_err();
    assert!(refused.contains("signed"), "{refused}");
    assert!(!std::path::Path::new(&copy).exists());
}

/// **A clean copy that lopdf cannot finish is not made**, because pdfium's
/// save alone would keep what was left out in the file. Under `cargo test`
/// lopdf works in this process, which refuses a document over
/// `objects::LIMIT`.
#[test]
fn a_clean_copy_lopdf_cannot_finish_is_not_made() {
    use lopdf::{dictionary, Object, Stream};
    let dir = std::env::temp_dir().join(format!("moonowl-without-large-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("large.pdf");
    let mut file = lopdf::Document::load(moonowl::fixture::notes_pdf()).unwrap();
    // pdfium compresses a stream with no filter when it saves, so the
    // padding is bytes that do not compress.
    let mut seed = 1u32;
    let noise = (0..=moonowl::objects::LIMIT)
        .map(|_| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 24) as u8
        })
        .collect();
    let padding = file.add_object(Stream::new(dictionary! {}, noise));
    file.catalog_mut()
        .unwrap()
        .set("Padding", Object::Reference(padding));
    file.save(&path).unwrap();
    let path = path.to_string_lossy().into_owned();
    let copy = dir.join("clean.pdf").to_string_lossy().into_owned();
    let refused = markup::copy_without(&path, &copy, markup::Leaving::ALL, true, None).unwrap_err();
    assert!(refused.contains("too large"), "{refused}");
    assert!(!std::path::Path::new(&copy).exists());
}

/// **The swatches offer a line its colour as it is**, and a highlight its
/// colour made light enough to read black words through, from a palette of
/// the reader's own with a dark blue in it.
#[test]
fn the_swatches_offer_a_line_its_own_colour() {
    let config = std::env::temp_dir().join(format!("moonowl-dark-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&config);
    std::fs::create_dir_all(config.join("palettes")).expect("a palettes directory");
    std::fs::write(
        config.join("palettes/dark.toml"),
        "name = \"Dark\"\ncolors = [\"#1c3d8f\", \"#b5dcb4\", \"#f2b8b0\", \"#b3d4ef\", \"#f6c99a\", \"#d3c2ec\"]\n",
    )
    .expect("a palette of the reader's own");
    let path = readable("dark-swatches");
    let options = Options {
        config: config.clone(),
        settings: vec![
            ("highlight_palette".into(), serde_json::json!("dark")),
            ("markup_style".into(), serde_json::json!("underline")),
        ],
        ..Options::default()
    };
    let mut reader = Reader::open_with(&path, options);
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    let first = || reader.attribute_all(".markup-swatch", "data-colour")[0].clone();
    assert_eq!(
        first(),
        "#1c3d8f",
        "an underline is offered the colour as it is"
    );
    reader.click_nth(".markup-swatch", 0);
    reader.settle();
    let marks = render::open(&path).expect("reopens").markup();
    assert_eq!(
        (marks[0].style, marks[0].color.as_str()),
        (markup::Style::Underline, "#1c3d8f")
    );

    // The pen is offered the colour as it is, and the colour last marked in
    // is still chosen. The highlighter is offered it made lighter, and
    // switching to it keeps the same colour of the palette.
    reader.right_click_on_page(1, (0.5, 0.5));
    reader.click(".menu.context [data-item='draw']");
    let chosen = |reader: &Reader| reader.attribute_all(".draw-swatch.on", "data-colour");
    assert_eq!(
        chosen(&reader),
        ["#1c3d8f"],
        "the pen draws in the colour as it is"
    );
    reader.click(".draw-nib[data-nib='Highlighter']");
    let lighter = chosen(&reader);
    assert_eq!(lighter.len(), 1, "one swatch is chosen: {lighter:?}");
    assert_ne!(
        lighter[0], "#1c3d8f",
        "the highlighter draws in it made lighter"
    );
    reader.click(".draw-nib[data-nib='Pen']");
    assert_eq!(chosen(&reader), ["#1c3d8f"]);
    let _ = std::fs::remove_dir_all(&config);
}

/// A write refused because another program had changed the document brings
/// that program's draft in, so no step of undo is left that would put the
/// file from before it back.
#[test]
fn undo_after_a_refused_write_keeps_the_other_programs_mark() {
    let path = readable("refused-undo");
    let mut reader = open(&path);
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-swatch");
    let (line, _) = first_line(&render::open(&path).expect("opens"), 2);
    markup::add(&path, &[(2, line)], "#74c0fc", "Zotero").expect("theirs is written");
    reader.sweep_page(1, (0.10, LINE), (0.35, LINE));
    reader.click(".markup-swatch");
    assert_eq!(reader.state().notice, markup::CHANGED);
    reader.press_chord("mod+z");
    reader.settle();
    assert_eq!(reader.state().notice, "Nothing to undo.");
    let pages: Vec<usize> = (render::open(&path).unwrap().markup().iter())
        .map(|mark| mark.page)
        .collect();
    assert_eq!(pages, [1, 2]);
}

/// A highlight made into an underline is an underline in the journal too,
/// and comes back as one after a recompile.
#[test]
fn a_restyled_mark_is_put_back_in_its_new_style() {
    let path = readable("restyled");
    let mut reader = open(&path);
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-swatch");
    reader.click_on_page(1, (0.30, LINE));
    reader.click(".mark-style[data-style='underline']");
    let style = |path: &str| render::open(path).unwrap().markup()[0].style;
    assert_eq!(style(&path), markup::Style::Underline);
    std::fs::copy(moonowl::fixture::prose_pdf(), &path).expect("recompiled");
    reader.document_changed(&path);
    reader.press_chord("mod+b");
    reader.click("[data-tab=\"contents\"]");
    reader.click(".markup-restore");
    reader.settle();
    assert_eq!(style(&path), markup::Style::Underline);
}

/// Quitting while a change is being written waits for it, and then goes by
/// itself.
#[test]
fn quitting_during_a_write_goes_once_it_is_written() {
    use moonowl::app::Ask;
    let path = readable("quit-writing");
    let mut reader = open(&path);
    reader.while_writing(|reader| {
        reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
        reader.click(".markup-swatch");
        reader.close_asked(true);
        assert!(reader.asks().is_empty(), "{:?}", reader.asks());
        assert_eq!(
            reader.state().notice,
            "Moonowl quits once the last change is written."
        );
    });
    assert_eq!(reader.asks(), [Ask::QuitAnswered]);
    assert_eq!(render::open(&path).expect("reopens").markup().len(), 1);
}

/// A comment whose write is refused comes back to the window, so quitting a
/// second time while it is being written does not take the window.
#[test]
fn quitting_twice_keeps_a_comment_that_was_refused() {
    let path = readable("quit-twice");
    let mut reader = open(&path);
    reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
    reader.click(".markup-swatch");
    reader.click_on_page(1, (0.30, LINE));
    reader.click(".mark-comment");
    reader.type_text("Worth a second look");
    let (line, _) = first_line(&render::open(&path).expect("opens"), 2);
    markup::add(&path, &[(2, line)], "#74c0fc", "Zotero").expect("theirs is written");
    reader.while_writing(|reader| {
        reader.close_asked(true);
        reader.close_asked(true);
    });
    assert!(reader.asks().is_empty(), "{:?}", reader.asks());
    let state = reader.state();
    assert!(
        state.notice.starts_with(markup::CHANGED),
        "{}",
        state.notice
    );
    assert_eq!(reader.field(".note-card-field"), "Worth a second look");
}

/// **Words typed while another document opens are written first**, and it
/// takes this one's place once they are. If they are refused, this document
/// stays, and so do the words.
#[test]
fn a_comment_typed_while_another_document_opens_is_written() {
    use moonowl::app::Ask;
    for refused in [false, true] {
        let path = readable(&format!("typed-opening-{refused}"));
        let other = path.replace(".pdf", "-other.pdf");
        std::fs::copy(&path, &other).expect("a second document");
        let mut reader = open(&path);
        reader.while_opening(|reader| {
            reader.hand_over(&other);
            reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
            reader.click(".markup-comment");
            reader.type_text("Worth a second look");
            if refused {
                let (line, _) = first_line(&render::open(&path).expect("opens"), 2);
                markup::add(&path, &[(2, line)], "#74c0fc", "Zotero").expect("written");
            }
        });
        let shown = (reader.asks().iter()).any(|ask| matches!(ask, Ask::Showing { .. }));
        assert_eq!(shown, !refused, "{:?}", reader.asks());
        let notes: Vec<String> = (render::open(&path).unwrap().markup().into_iter())
            .map(|mark| mark.note)
            .collect();
        match refused {
            false => assert_eq!(notes, ["Worth a second look"]),
            true => {
                let notice = reader.state().notice;
                moonowl::store::flush();
                let library = moonowl::library::load(&reader.config);
                let kept = (library.files.iter())
                    .flat_map(|file| &file.highlights)
                    .any(|mark| mark.note == "Worth a second look");
                assert!(kept, "{notice}");
                assert!(
                    notice.ends_with("The other document was not opened."),
                    "{notice}"
                );
            }
        }
    }
}

/// A comment being typed is left as it is when the document that was
/// opening turns out not to open: nothing takes this one's place.
#[test]
fn a_document_that_does_not_open_leaves_the_comment_being_typed() {
    let path = readable("typed-broken");
    let broken = path.replace(".pdf", "-broken.pdf");
    std::fs::write(&broken, "not a document").expect("a broken file");
    let mut reader = open(&path);
    reader.while_opening(|reader| {
        reader.hand_over(&broken);
        reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
        reader.click(".markup-comment");
        reader.type_text("Worth a sec");
    });
    assert_eq!(reader.field(".note-card-field"), "Worth a sec");
}

/// A Quit that waits for a write still goes when another document finishes
/// opening in the meantime.
#[test]
fn quitting_during_a_write_goes_though_another_document_opens() {
    use moonowl::app::Ask;
    let path = readable("quit-opening");
    let other = path.replace(".pdf", "-other.pdf");
    std::fs::copy(&path, &other).expect("a second document");
    let mut reader = open(&path);
    reader.while_writing(|reader| {
        reader.hand_over(&other);
        reader.sweep_page(1, (0.10, LINE), (0.55, LINE));
        reader.click(".markup-swatch");
        reader.close_asked(true);
        assert_eq!(
            reader.state().notice,
            "Moonowl quits once the last change is written."
        );
    });
    let asks = reader.asks();
    assert_eq!(asks.last(), Some(&Ask::QuitAnswered), "{asks:?}");
    assert_eq!(render::open(&path).expect("reopens").markup().len(), 1);
}
