//! Taking things out of a document: its highlights as a file of their own,
//! a page as a picture, and its text.

use moonowl::app::{highlights_as, Choosing, HighlightFormat, MarkKey, MarkRow};
use moonowl::emit::{Event, News};
use moonowl::harness::{Options, Reader};
use moonowl::markup;
use moonowl::objects::Carried;
use moonowl::render;

/// A directory of this test's own, with a three-page draft in it.
fn draft_in(name: &str) -> (std::path::PathBuf, String) {
    let dir = std::env::temp_dir().join(format!("moonowl-export-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a directory to write in");
    let path = dir.join("paper.pdf");
    moonowl::fixture::draft(&path, 3);
    (dir, path.to_string_lossy().into_owned())
}

/// The first words of page 2, highlighted in the file.
fn highlight(path: &str) {
    let document = render::open(path).expect("the fixture opens");
    let text = document.text_of(1);
    let quads = text.quads(0, text.chars.len().min(12));
    drop(document);
    markup::add(path, &[(2, quads)], "#ffd60a", "Moonowl").expect("the highlight is written");
}

fn row(page: usize, quote: &str, note: &str, made: Option<&str>, key: MarkKey) -> MarkRow {
    MarkRow {
        page,
        color: "#ffd60a".into(),
        quote: quote.into(),
        note: note.into(),
        made: made.map(|made| moonowl::markup::PdfDate {
            at: chrono::DateTime::parse_from_rfc3339(made).unwrap(),
            zoned: true,
            timed: true,
        }),
        style: markup::Style::Highlight,
        key,
    }
}

#[test]
fn highlights_are_written_as_markdown_text_or_json() {
    let made = "2026-10-27T12:00:00+01:00";
    let rows = vec![
        (
            row(
                3,
                "A needle",
                "Look this up.",
                Some(made),
                MarkKey::InFile(3, 0),
            ),
            "iii".to_string(),
        ),
        (
            row(5, "in a haystack", "", None, MarkKey::Beside("x".into())),
            "5".to_string(),
        ),
        (
            MarkRow {
                style: markup::Style::Area,
                ..row(6, "", "The figure", None, MarkKey::InFile(6, 1))
            },
            "6".to_string(),
        ),
    ];
    // The date in the reader's own time zone, which the test cannot fix.
    let day = chrono::DateTime::parse_from_rfc3339(made)
        .unwrap()
        .with_timezone(&chrono::Local)
        .format("%-d %b %Y")
        .to_string();
    assert_eq!(
        highlights_as(HighlightFormat::Markdown, "Paper", "paper.pdf", &rows, &[]),
        format!(
            "# Paper\n\n> A needle\n>\n> — p. iii · {day}\n\nLook this up.\n\n\
             > in a haystack\n>\n> — p. 5 · only in Moonowl\n\n\
             p. 6 · area\n\nThe figure\n"
        )
    );
    assert_eq!(
        highlights_as(HighlightFormat::Text, "Paper", "paper.pdf", &rows, &[]),
        format!(
            "Paper\n\n“A needle” — p. iii · {day}\nLook this up.\n\n\
             “in a haystack” — p. 5 · only in Moonowl\n\n\
             p. 6 · area\nThe figure\n"
        )
    );
    let json: serde_json::Value = serde_json::from_str(&highlights_as(
        HighlightFormat::Json,
        "Paper",
        "paper.pdf",
        &rows,
        &[],
    ))
    .unwrap();
    assert_eq!(json["title"], "Paper");
    assert_eq!(json["file"], "paper.pdf");
    assert_eq!(
        json["highlights"][0],
        serde_json::json!({
            "kind": "highlight", "page": 3, "label": "iii", "quote": "A needle",
            "comment": "Look this up.",
            "created": made, "color": "#ffd60a", "in_file": true,
        })
    );
    assert_eq!(json["highlights"][1]["created"], serde_json::Value::Null);
    assert_eq!(json["highlights"][1]["in_file"], false);
    assert_eq!(json["highlights"][2]["kind"], "area");

    // A date the document wrote with no zone is given with none, as the
    // command line gives it.
    let mut unzoned = rows[0].clone();
    unzoned.0.made = Some(moonowl::markup::PdfDate {
        at: chrono::DateTime::parse_from_rfc3339("2026-10-27T12:00:00+05:00").unwrap(),
        zoned: false,
        timed: true,
    });
    let json: serde_json::Value = serde_json::from_str(&highlights_as(
        HighlightFormat::Json,
        "Paper",
        "paper.pdf",
        &[unzoned],
        &[],
    ))
    .unwrap();
    assert_eq!(json["highlights"][0]["created"], "2026-10-27T12:00:00");
}

#[test]
fn markdown_shows_the_readers_words_as_they_are() {
    let rows = vec![(
        row(
            1,
            "x_y [a] <b> c|d ~e",
            "# Not a heading\n- not a list\n2. nor this",
            None,
            MarkKey::InFile(1, 0),
        ),
        "1".to_string(),
    )];
    assert_eq!(
        highlights_as(
            HighlightFormat::Markdown,
            "*Paper*",
            "paper.pdf",
            &rows,
            &[]
        ),
        "# \\*Paper\\*\n\n> x\\_y \\[a\\] \\<b> c\\|d \\~e\n>\n> — p. 1\n\n\
         \\# Not a heading\\\n\\- not a list\\\n2\\. nor this\n"
    );
    assert!(
        highlights_as(HighlightFormat::Text, "*Paper*", "paper.pdf", &rows, &[])
            .contains("“x_y [a] <b> c|d ~e” — p. 1\n# Not a heading\n"),
        "plain text is left as it is"
    );
    // A line that ends in a carriage return alone is a line all the same.
    let rows = vec![(
        row(1, "", "ok\r# x\r\n- y", None, MarkKey::InFile(1, 0)),
        "1".to_string(),
    )];
    let markdown = highlights_as(HighlightFormat::Markdown, "Paper", "paper.pdf", &rows, &[]);
    assert!(
        markdown.ends_with("\nok\\\n\\# x\\\n\\- y\n"),
        "{markdown:?}"
    );
    // Indented, a line would be code, where the escapes show.
    let rows = vec![(
        row(1, "", "first\n\n    x_y", None, MarkKey::InFile(1, 0)),
        "1".to_string(),
    )];
    let markdown = highlights_as(HighlightFormat::Markdown, "Paper", "paper.pdf", &rows, &[]);
    assert!(markdown.ends_with("\nfirst\n\nx\\_y\n"), "{markdown:?}");
    let text = highlights_as(HighlightFormat::Text, "Paper", "paper.pdf", &rows, &[]);
    assert!(!text.contains('\r'), "{text:?}");
    // An entity is shown as typed, and a title is one heading.
    let rows = vec![(
        row(1, "", "&lt;b&gt; &amp;", None, MarkKey::InFile(1, 0)),
        "1".to_string(),
    )];
    let markdown = highlights_as(
        HighlightFormat::Markdown,
        "Foo\nBar #",
        "paper.pdf",
        &rows,
        &[],
    );
    assert!(markdown.starts_with("# Foo Bar \\#\n"), "{markdown:?}");
    assert!(
        markdown.ends_with("\n\\&lt;b\\&gt; \\&amp;\n"),
        "{markdown:?}"
    );
}

#[test]
fn the_document_menu_exports_the_highlights_in_the_format_typed() {
    let (dir, path) = draft_in("menu");
    highlight(&path);
    let to = dir.join("notes.json").to_string_lossy().into_owned();
    let mut reader = Reader::open_with(
        &path,
        Options {
            chooses: vec![vec![to.clone()]],
            ..Options::default()
        },
    );
    reader.click(".chip.title");
    reader.click("[data-item=export-highlights]");
    reader.settle();
    let (asked, suggested) = reader.dialogs().pop().expect("a save dialog");
    assert_eq!(asked, Choosing::ExportHighlights);
    assert_eq!(
        suggested.as_deref(),
        Some(dir.join("paper-highlights.md").to_str().unwrap())
    );
    assert_eq!(reader.state().notice, "Exported 1 highlight to notes.json.");
    let json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&to).unwrap()).unwrap();
    let highlight = &json["highlights"][0];
    assert_eq!(highlight["page"], 2);
    assert_eq!(highlight["in_file"], true);
    assert!(!highlight["quote"].as_str().unwrap().is_empty());
    // The date the file gives the highlight, which was just now.
    let created = chrono::DateTime::parse_from_rfc3339(highlight["created"].as_str().unwrap())
        .expect("a date");
    let ago = chrono::Utc::now().signed_duration_since(created);
    assert!(ago.num_minutes().abs() < 10, "made {ago} ago");
}

/// **Notes other programs left are exported too**, after the highlights,
/// and a document with neither says so and writes nothing.
#[test]
fn the_export_takes_the_notes_too() {
    let to = draft_in("notes")
        .0
        .join("notes.md")
        .to_string_lossy()
        .into_owned();
    let mut reader = Reader::open_with(
        &moonowl::fixture::notes_pdf(),
        Options {
            chooses: vec![vec![to.clone()]],
            ..Options::default()
        },
    );
    reader.click(".chip.title");
    reader.click("[data-item=export-highlights]");
    reader.settle();
    let notice = reader.state().notice;
    assert!(
        notice.starts_with("Exported ") && notice.contains(" note"),
        "{notice}"
    );
    let written = std::fs::read_to_string(&to).unwrap();
    assert!(written.contains("\n## Notes\n"), "{written}");
    // A highlight's comment is written with its highlight, and only there.
    let comment = "This is the sentence the whole argument turns on.";
    assert_eq!(written.matches(comment).count(), 1, "{written}");
    assert_eq!(
        written
            .matches("Check this against the second edition.")
            .count(),
        1,
        "{written}"
    );

    let (dir, path) = draft_in("none");
    let to = dir.join("nothing.md").to_string_lossy().into_owned();
    let mut reader = Reader::open_with(
        &path,
        Options {
            chooses: vec![vec![to.clone()]],
            ..Options::default()
        },
    );
    reader.click(".chip.title");
    reader.click("[data-item=export-highlights]");
    reader.settle();
    assert_eq!(
        reader.state().notice,
        "This document has no highlights or notes to export."
    );
    assert!(!std::path::Path::new(&to).exists());
}

/// **A note's date is written as a highlight's is**, for a program to
/// read: RFC 3339, not words.
#[test]
fn the_json_export_dates_a_note_as_a_highlight() {
    let made = chrono::DateTime::parse_from_rfc3339("2026-09-28T21:09:00+02:00").unwrap();
    let note = moonowl::render::Note {
        rect: moonowl::render::Rect {
            left: 0.0,
            top: 0.0,
            width: 10.0,
            height: 10.0,
        },
        icon: true,
        by: "A Reader".into(),
        when: "28 Sep 2026, 21:09".into(),
        dates: [
            Some(moonowl::markup::PdfDate {
                at: made,
                zoned: true,
                timed: true,
            }),
            None,
        ],
        colour: None,
        marked: false,
        text: "Check this.".into(),
        index: 0,
        pinned: true,
        boxed: false,
    };
    let written = highlights_as(
        HighlightFormat::Json,
        "Title",
        "a.pdf",
        &[],
        &[(note, 1, "1".into())],
    );
    let read: serde_json::Value = serde_json::from_str(&written).unwrap();
    assert_eq!(read["notes"][0]["created"], "2026-09-28T21:09:00+02:00");
}

/// A page saved as a picture is the page at 300 dpi, in its own colours.
#[test]
fn a_page_is_saved_as_a_picture_from_the_document_menu() {
    let (dir, path) = draft_in("picture");
    let to = dir.join("page.png").to_string_lossy().into_owned();
    let mut reader = Reader::open_with(
        &path,
        Options {
            chooses: vec![vec![to.clone()]],
            ..Options::default()
        },
    );
    reader.click(".chip.title");
    reader.click("[data-item=save-picture]");
    reader.settle();
    let (asked, suggested) = reader.dialogs().pop().expect("a save dialog");
    assert_eq!(asked, Choosing::SavePicture(1));
    assert_eq!(
        suggested.as_deref(),
        Some(dir.join("paper-page-1.png").to_str().unwrap())
    );
    assert_eq!(reader.state().notice, "Saved page 1 as page.png.");

    let size = render::open(&path).unwrap().size_of(0);
    let picture = image::open(&to).expect("a PNG").to_rgb8();
    assert_eq!(
        (picture.width(), picture.height()),
        (
            (size.width * 300.0 / 72.0).round() as u32,
            (size.height * 300.0 / 72.0).round() as u32
        )
    );
    assert_eq!(picture.get_pixel(0, 0).0, [255, 255, 255], "white paper");
    assert!(
        picture.pixels().any(|pixel| pixel.0[0] < 100),
        "and dark type on it"
    );
    // The strips line up: the picture is the page drawn whole.
    let whole = render::open(&path)
        .unwrap()
        .render_owned(
            0,
            picture.width(),
            picture.height(),
            moonowl::layout::View::WHOLE,
        )
        .unwrap();
    let differ = (whole.bgra.as_chunks::<4>().0.iter().zip(picture.pixels()))
        .filter(|(drawn, saved)| {
            (0..3).any(|channel| drawn[2 - channel].abs_diff(saved.0[channel]) > 8)
        })
        .count();
    assert!(
        differ * 1000 < whole.bgra.len() / 4,
        "{differ} pixels differ"
    );
}

#[test]
fn the_text_of_every_page_is_saved_with_a_blank_line_between_pages() {
    let (dir, path) = draft_in("text");
    let to = dir.join("paper.txt").to_string_lossy().into_owned();
    let mut reader = Reader::open_with(
        &path,
        Options {
            chooses: vec![vec![to.clone()]],
            ..Options::default()
        },
    );
    reader.click(".chip.title");
    reader.click("[data-item=save-text]");
    reader.settle();
    let (asked, _) = reader.dialogs().pop().expect("a save dialog");
    assert_eq!(asked, Choosing::SaveText);
    assert_eq!(reader.state().notice, "Saved the text as paper.txt.");
    let saved = std::fs::read_to_string(&to).unwrap();
    assert_eq!(
        saved,
        "Page 1 of the fixture.\n\nPage 2 of the fixture.\n\nPage 3 of the fixture.\n"
    );
}

#[test]
fn a_document_with_no_text_says_so_instead_of_saving_an_empty_file() {
    let (dir, _) = draft_in("scan");
    let picture = dir.join("scan.png").to_string_lossy().into_owned();
    image::RgbImage::from_pixel(60, 80, image::Rgb([200, 200, 200]))
        .save(&picture)
        .unwrap();
    let scan = dir.join("scan.pdf").to_string_lossy().into_owned();
    let picture = moonowl::arrange::Sheet {
        from: Some(picture),
        page: 1,
        turn: 0,
    };
    moonowl::arrange::assemble(None, &[picture], moonowl::arrange::Layout::One, &scan)
        .expect("a page with no text");
    let to = dir.join("scan.txt").to_string_lossy().into_owned();
    let mut reader = Reader::open_with(
        &scan,
        Options {
            chooses: vec![vec![to.clone()]],
            ..Options::default()
        },
    );
    reader.click(".chip.title");
    reader.click("[data-item=save-text]");
    reader.settle();
    assert!(reader
        .state()
        .notice
        .starts_with("This document has no text to save."));
    assert!(!std::path::Path::new(&to).exists());
}

/// A document put down while its text is read would answer every page
/// with nothing, so the text is refused rather than cut short.
#[test]
fn the_text_of_a_released_document_is_refused() {
    let (_dir, path) = draft_in("released");
    let document = render::open(&path).unwrap();
    assert!(moonowl::export::text(&*document).unwrap().contains('\n'));
    document.release();
    assert_eq!(
        moonowl::export::text(&*document),
        Err(moonowl::export::CLOSED_WHILE_READ.to_string())
    );
    // Let go of while its second page is read, and taken up again, as a
    // write that fails does.
    let document = render::open(&path).unwrap();
    assert!(document.pages() > 1);
    assert_eq!(
        moonowl::export::text(&LetGoOf(document)),
        Err(moonowl::export::CLOSED_WHILE_READ.to_string())
    );
}

/// A document let go of for the reading of its second page.
struct LetGoOf(std::sync::Arc<dyn render::PageSource>);

impl render::PageSource for LetGoOf {
    fn pages(&self) -> usize {
        self.0.pages()
    }

    fn size_of(&self, index: usize) -> moonowl::layout::Size {
        self.0.size_of(index)
    }

    fn render(
        &self,
        index: usize,
        width: u32,
        height: u32,
        view: moonowl::layout::View,
        take: &mut dyn FnMut(render::Bitmap),
    ) -> Result<(), String> {
        self.0.render(index, width, height, view, take)
    }

    fn opened_in(&self) -> f64 {
        0.0
    }

    fn text_aside(&self, index: usize) -> Option<render::PageText> {
        if index == 1 {
            self.0.release();
        }
        let text = self.0.text_aside(index);
        self.0.retake();
        text
    }
}

#[test]
fn the_name_typed_decides_the_format_of_the_highlights() {
    assert_eq!(HighlightFormat::of("notes.json"), HighlightFormat::Json);
    assert_eq!(HighlightFormat::of("notes.TXT"), HighlightFormat::Text);
    assert_eq!(HighlightFormat::of("notes.md"), HighlightFormat::Markdown);
    assert_eq!(HighlightFormat::of("notes"), HighlightFormat::Markdown);
}

/// A copy is never saved over the document being read, which has no undo
/// for that.
#[test]
fn a_flattened_copy_is_not_saved_over_the_document() {
    let (_dir, path) = draft_in("flattened-over");
    highlight(&path);
    let before = std::fs::read(&path).unwrap();
    let mut reader = Reader::open_with(
        &path,
        Options {
            chooses: vec![vec![path.clone()]],
            ..Options::default()
        },
    );
    reader.click(".chip.title");
    reader.click("[data-item=save-flattened]");
    reader.settle();
    assert!(
        (reader.state().notice).starts_with("Choose a new name. That document is open in a window"),
        "{}",
        reader.state().notice
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

/// **A flattened copy keeps the highlight's colour on the page and drops the
/// annotation**, so no program can move or remove it. The document itself is
/// not changed.
#[test]
fn a_flattened_copy_draws_the_highlights_into_the_page() {
    let (dir, path) = draft_in("flattened");
    highlight(&path);
    let to = dir
        .join("paper-flattened.pdf")
        .to_string_lossy()
        .into_owned();
    let mut reader = Reader::open_with(
        &path,
        Options {
            chooses: vec![vec![to.clone()]],
            ..Options::default()
        },
    );
    reader.click(".chip.title");
    reader.click("[data-item=save-flattened]");
    reader.settle();
    let (asked, suggested) = reader.dialogs().pop().expect("a save dialog");
    assert_eq!(asked, Choosing::SaveFlattened);
    assert_eq!(suggested.as_deref(), Some(to.as_str()));
    assert!(
        reader
            .state()
            .notice
            .starts_with("Saved a flattened copy as paper-flattened.pdf."),
        "{}",
        reader.state().notice
    );

    let before = render::open(&path).expect("the document opens");
    assert_eq!(before.markup().len(), 1, "the document keeps its highlight");
    let after = render::open(&to).expect("the copy opens");
    assert_eq!(after.pages(), 3);
    assert!(
        after.markup().is_empty(),
        "the copy has no highlight to remove"
    );
    let yellow = |document: &dyn render::PageSource| {
        let page = document
            .render_owned(1, 300, 400, moonowl::layout::View::WHOLE)
            .expect("page two draws");
        page.bgra
            .chunks(4)
            .filter(|px| px[2] > 200 && px[1] > 180 && px[0] < 120)
            .count()
    };
    let (marked, flat) = (yellow(&*before), yellow(&*after));
    assert!(
        marked > 50,
        "the highlight is drawn in the document: {marked}"
    );
    assert!(
        flat * 10 > marked * 9,
        "and just as much of it in the copy: {flat} against {marked}"
    );
}

/// **A highlight is written with its appearance**, so that a reader which
/// draws only what is stored in the file shows it too.
#[test]
fn a_highlight_carries_its_appearance_in_the_file() {
    let (_dir, path) = draft_in("appearance");
    highlight(&path);
    let file = lopdf::Document::load(&path).expect("lopdf reads the file");
    let page = *file.get_pages().get(&2).expect("page two");
    let page = file.get_dictionary(page).unwrap();
    let annots = page.get(b"Annots").unwrap();
    let annots = match annots {
        lopdf::Object::Reference(id) => file.get_object(*id).unwrap().as_array().unwrap(),
        object => object.as_array().unwrap(),
    };
    let highlight = match &annots[0] {
        lopdf::Object::Reference(id) => file.get_dictionary(*id).unwrap(),
        object => object.as_dict().unwrap(),
    };
    let appearance = highlight.get(b"AP").expect("the highlight has an /AP");
    let appearance = match appearance {
        lopdf::Object::Reference(id) => file.get_dictionary(*id).unwrap(),
        object => object.as_dict().unwrap(),
    };
    assert!(appearance.has(b"N"), "and a normal appearance in it");
}

#[test]
fn a_file_the_document_carries_is_listed_and_saved() {
    let dir = std::env::temp_dir().join(format!("moonowl-attached-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory to write in");
    let path = dir.join("paper.pdf");
    std::fs::copy(moonowl::fixture::attached_pdf(), &path).expect("a copy of the fixture");
    let path = path.to_string_lossy().into_owned();
    let to = dir.join("data.csv").to_string_lossy().into_owned();
    let figure = dir.join("figure.txt").to_string_lossy().into_owned();
    let _ = std::fs::remove_file(&to);
    let _ = std::fs::remove_file(&figure);
    let mut reader = Reader::open_with(
        &path,
        Options {
            chooses: vec![vec![to.clone()], vec![figure.clone()]],
            settings: vec![("show_sidebar".into(), serde_json::json!(true))],
            ..Options::default()
        },
    );
    reader.settle();
    assert_eq!(
        reader.text_all(".attachment-name"),
        ["data.csv", "notes.txt", "figure.txt"]
    );
    assert_eq!(reader.text_all(".attachment-page"), ["Page 1"]);

    reader.click(".mark-go.attachment");
    reader.settle();
    let (asked, suggested) = reader.dialogs().pop().expect("a save dialog");
    assert_eq!(
        asked,
        Choosing::SaveAttachment(Carried::Own(0), "data.csv".into())
    );
    assert_eq!(
        suggested.as_deref(),
        Some(to.as_str()),
        "named as it is in the document"
    );
    assert_eq!(reader.state().notice, "Saved data.csv.");
    assert_eq!(
        std::fs::read_to_string(&to).expect("written"),
        moonowl::fixture::ATTACHED_CSV
    );

    // A file attached to the page, which the walk for the marks found.
    reader.click_nth(".mark-go.attachment", 2);
    reader.settle();
    let (asked, suggested) = reader.dialogs().pop().expect("a save dialog");
    let Choosing::SaveAttachment(on_page @ Carried::OnPage { page: 1, .. }, name) = asked else {
        panic!("{asked:?}");
    };
    assert_eq!(name, "figure.txt");
    assert_eq!(suggested.as_deref(), Some(figure.as_str()));
    assert_eq!(reader.state().notice, "Saved figure.txt.");
    assert_eq!(
        std::fs::read_to_string(&figure).expect("written"),
        moonowl::fixture::ATTACHED_FIGURE
    );

    // A file no longer in the place the dialog was opened for, as after a
    // reload, is not written in its place, nor is another of the same name
    // on another page.
    let elsewhere = figure.replace("figure.txt", "elsewhere.txt");
    reader.deliver(moonowl::emit::News {
        event: moonowl::emit::Event::Chosen(
            Choosing::SaveAttachment(on_page, "gone.txt".into()),
            vec![elsewhere.clone()],
        ),
        target: None,
    });
    reader.settle();
    assert_eq!(reader.state().notice, "The file is gone.");
    let Carried::OnPage { index, .. } = on_page else {
        unreachable!()
    };
    reader.deliver(moonowl::emit::News {
        event: moonowl::emit::Event::Chosen(
            Choosing::SaveAttachment(Carried::OnPage { page: 2, index }, "figure.txt".into()),
            vec![elsewhere.clone()],
        ),
        target: None,
    });
    reader.settle();
    assert_eq!(reader.state().notice, "The file is gone.");
    assert!(!std::path::Path::new(&elsewhere).exists());
}

/// `export::flattened` of the document at `path`, opened again from a file.
fn flattened(path: &str, name: &str) -> (std::sync::Arc<dyn render::PageSource>, String) {
    let document = render::open(path).expect("the document opens");
    let to = std::env::temp_dir()
        .join(format!("moonowl-flat-{}-{name}.pdf", std::process::id()))
        .to_string_lossy()
        .into_owned();
    let flat = moonowl::export::flattened(&*document, &to).expect("a flattened copy");
    assert!(!flat.form_kept && !flat.links_lost);
    (render::open(&to).expect("the copy opens"), to)
}

/// A flattened copy too large for lopdf to read here keeps its form, and
/// says so.
#[test]
fn a_flattened_copy_lopdf_cannot_read_says_it_keeps_its_form() {
    let document = past_lopdf(&moonowl::fixture::form_pdf(), "form");
    let flat = moonowl::export::flattened(&*document, &flat_to()).expect("a flattened copy");
    assert!(flat.form_kept);
}

/// …and says that its links to other pages lead nowhere.
#[test]
fn a_flattened_copy_lopdf_cannot_read_says_its_links_are_lost() {
    let document = past_lopdf(&moonowl::fixture::links_pdf(), "links");
    let flat = moonowl::export::flattened(&*document, &flat_to()).expect("a flattened copy");
    assert!(flat.links_lost);
}

/// Somewhere to write a flattened copy that is not looked at.
fn flat_to() -> String {
    let dir = std::env::temp_dir().join(format!("moonowl-flat-unread-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory to write in");
    dir.join("copy.pdf").to_string_lossy().into_owned()
}

/// The document at `fixture`, made larger than lopdf reads in this process.
fn past_lopdf(fixture: &str, name: &str) -> std::sync::Arc<dyn render::PageSource> {
    let dir = std::env::temp_dir().join(format!("moonowl-flat-large-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory to write in");
    let path = dir.join(format!("{name}.pdf"));
    let mut document = lopdf::Document::load(fixture).expect("lopdf reads it");
    // Noise, which compressing does not make smaller, past what lopdf reads
    // in this process.
    let mut state = 0x2545_f491_u32;
    let noise: Vec<u8> = (0..11 * 1024 * 1024)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as u8
        })
        .collect();
    let padding = document.add_object(lopdf::Stream::new(lopdf::dictionary! {}, noise));
    document.catalog_mut().unwrap().set("Padding", padding);
    document.save(&path).expect("written");
    render::open(&path.to_string_lossy()).expect("the document opens")
}

/// **A flattened copy keeps its links, headings and page labels**, though
/// flattening takes every annotation off a page.
#[test]
fn a_flattened_copy_keeps_its_links_and_headings() {
    let path = moonowl::fixture::links_pdf();
    let document = render::open(&path).expect("opens");
    let (copy, _) = flattened(&path, "links");
    let links = |document: &dyn render::PageSource| {
        (0..document.pages())
            .map(|index| document.links_of(index))
            .collect::<Vec<_>>()
    };
    assert!(links(&*document).iter().any(|page| !page.is_empty()));
    assert_eq!(links(&*copy), links(&*document));
    assert_eq!(copy.labels(), document.labels());

    let path = moonowl::fixture::contents_pdf();
    let (copy, _) = flattened(&path, "contents");
    let titles = |headings: Vec<render::Heading>| {
        (headings.into_iter())
            .map(|heading| (heading.title, heading.page))
            .collect::<Vec<_>>()
    };
    let headings = titles(render::open(&path).expect("opens").outline());
    assert!(!headings.is_empty());
    assert_eq!(titles(copy.outline()), headings);
}

/// **A flattened copy has no form**: its fields are drawn into the pages, and
/// a signature or certification left in the catalog would claim a document
/// that no longer has them.
#[test]
fn a_flattened_copy_has_no_form_or_certification() {
    let (_, to) = flattened(&moonowl::fixture::certified_pdf(3), "certified");
    let file = lopdf::Document::load(&to).expect("lopdf reads the copy");
    let catalog = file.catalog().expect("a catalog");
    assert!(!catalog.has(b"AcroForm") && !catalog.has(b"Perms"));
}

/// **A turned page flattens where it is drawn**: the highlight on it is as
/// large in the copy as in the document.
#[test]
fn a_turned_page_is_flattened_where_it_is_drawn() {
    let dir = std::env::temp_dir().join(format!("moonowl-flat-turned-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory to write in");
    let path = dir.join("turned.pdf");
    std::fs::copy(moonowl::fixture::turned_pdf(90), &path).expect("a copy of the fixture");
    let path = path.to_string_lossy().into_owned();
    let document = render::open(&path).expect("opens");
    let text = document.text_of(0);
    let quads = text.quads(0, text.chars.len());
    drop(document);
    markup::add(&path, &[(1, quads)], "#ffd60a", "").expect("the highlight is written");
    let (copy, _) = flattened(&path, "turned");
    assert!(copy.markup().is_empty());
    let yellow = |document: &dyn render::PageSource| {
        let page = document
            .render_owned(0, 400, 300, moonowl::layout::View::WHOLE)
            .expect("the page draws");
        (page.bgra.chunks(4))
            .filter(|px| px[2] > 200 && px[1] > 180 && px[0] < 120)
            .map(|_| 1)
            .sum::<usize>()
    };
    let (marked, flat) = (yellow(&*render::open(&path).unwrap()), yellow(&*copy));
    assert!(marked > 50, "the highlight is drawn: {marked}");
    assert!(
        flat * 10 > marked * 9 && flat * 10 < marked * 11,
        "and as much of it in the copy: {flat} against {marked}"
    );
}

/// **Saving an attachment holds up no highlight**: the file is written from
/// the disk, not from the open document.
#[test]
fn a_highlight_is_made_while_an_attachment_is_saved() {
    let dir = std::env::temp_dir().join(format!("moonowl-attached-mark-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory to write in");
    let path = dir.join("paper.pdf");
    std::fs::copy(moonowl::fixture::attached_pdf(), &path).expect("a copy of the fixture");
    let path = path.to_string_lossy().into_owned();
    let to = dir.join("data.csv").to_string_lossy().into_owned();
    let mut reader = Reader::open_with(
        &path,
        Options {
            chooses: vec![vec![to.clone()]],
            settings: vec![("show_sidebar".into(), serde_json::json!(true))],
            ..Options::default()
        },
    );
    reader.while_answering(|reader| {
        reader.click(".mark-go.attachment");
        reader.sweep_page(1, (0.10, 0.11), (0.5, 0.11));
        reader.click(".markup-swatch");
    });
    assert_eq!(
        render::open(&path).expect("reopens").markup().len(),
        1,
        "{}",
        reader.state().notice
    );
    assert_eq!(
        std::fs::read_to_string(&to).unwrap(),
        moonowl::fixture::ATTACHED_CSV
    );
    // The reopen after the highlight reads the page with a file attached
    // again, so the file stays in the list.
    reader.settle();
    assert_eq!(
        reader.text_all(".attachment-name"),
        ["data.csv", "notes.txt", "figure.txt"]
    );
}

/// A link to the next page by name, as a slide's buttons have, cannot be
/// put back in a flattened copy, and is counted so that the reader is told.
#[test]
fn a_flattened_copy_counts_the_links_it_leaves_out() {
    let dir = std::env::temp_dir().join(format!("moonowl-flat-named-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory to write in");
    let path = dir.join("named.pdf");
    use lopdf::dictionary;
    let mut document = lopdf::Document::load(moonowl::fixture::links_pdf()).unwrap();
    let page = *document.get_pages().get(&1).unwrap();
    let link = document.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Link",
        "Rect" => vec![300.into(), 300.into(), 400.into(), 320.into()],
        "A" => dictionary! { "S" => "Named", "N" => "NextPage" },
    });
    let annots = document
        .get_dictionary_mut(page)
        .unwrap()
        .get_mut(b"Annots")
        .unwrap();
    annots.as_array_mut().unwrap().push(link.into());
    document.save(&path).unwrap();
    let document = render::open(&path.to_string_lossy()).unwrap();
    let flat = moonowl::export::flattened(&*document, &flat_to()).expect("a flattened copy");
    assert_eq!(flat.left_out, 1);
}

/// **A clean copy leaves out the highlights**, for sharing, and the
/// document keeps them.
#[test]
fn a_clean_copy_leaves_the_highlights_out() {
    let (dir, path) = draft_in("clean");
    highlight(&path);
    let to = dir.join("paper-clean.pdf").to_string_lossy().into_owned();
    let mut reader = Reader::open_with(
        &path,
        Options {
            chooses: vec![vec![to.clone()]],
            ..Options::default()
        },
    );
    reader.click(".chip.title");
    reader.click("[data-item=save-clean]");
    reader.settle();
    let (asked, suggested) = reader.dialogs().pop().expect("a save dialog");
    assert_eq!(asked, Choosing::SaveClean);
    assert_eq!(suggested.as_deref(), Some(to.as_str()));
    assert_eq!(
        reader.state().notice,
        "Saved a copy without 1 annotation as paper-clean.pdf."
    );
    assert_eq!(render::open(&path).expect("opens").markup().len(), 1);
    let copy = render::open(&to).expect("the copy opens");
    assert_eq!(copy.pages(), 3);
    assert!(copy.markup().is_empty());
}

/// **A picture on the page is saved at its own resolution** from a
/// right-click on it, and a right-click on type does not offer one.
#[test]
fn a_right_click_on_a_picture_saves_it() {
    let (dir, path) = draft_in("figure");
    let to = dir.join("scan.png").to_string_lossy().into_owned();
    let mut reader = Reader::open_with(
        &moonowl::fixture::scanned_pdf(),
        Options {
            chooses: vec![vec![to.clone()]],
            ..Options::default()
        },
    );
    reader.right_click_on_page(1, (0.5, 0.5));
    reader.click("[data-item=save-figure]");
    reader.settle();
    let (asked, _) = reader.dialogs().pop().expect("a save dialog");
    assert!(
        matches!(asked, Choosing::SaveFigure(1, 0, Some(_))),
        "{asked:?}"
    );
    assert_eq!(reader.state().notice, "Saved the picture as scan.png.");
    let decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&to).unwrap()));
    let info = decoder.read_info().expect("a PNG");
    assert_eq!((info.info().width, info.info().height), (1224, 1584));
    let mut reader = Reader::open_with(&path, Options::default());
    reader.right_click_on_page(1, (0.5, 0.2));
    assert!(reader.harness.query("[data-item=save-picture]").is_some());
    assert!(reader.harness.query("[data-item=save-figure]").is_none());
}

/// **A page, or a picture on it, is copied as a picture** from a
/// right-click: the page at 200 dpi, the picture at its own resolution.
#[test]
fn a_right_click_copies_the_page_or_its_picture() {
    let scan = moonowl::fixture::scanned_pdf();
    let size = render::open(&scan).unwrap().size_of(0);
    let dots = |points: f64| (points * 200.0 / 72.0).round();
    let mut reader = Reader::open_with(&scan, Options::default());
    reader.right_click_on_page(1, (0.5, 0.5));
    reader.click("[data-item=copy-page]");
    reader.settle();
    assert_eq!(reader.state().notice, "Copied page 1 as a picture.");
    let page = format!("picture {}×{} ", dots(size.width), dots(size.height));
    let copied = reader.copied();
    assert!(copied.last().unwrap().starts_with(&page), "{copied:?}");
    reader.right_click_on_page(1, (0.5, 0.5));
    reader.click("[data-item=copy-figure]");
    reader.settle();
    assert_eq!(reader.state().notice, "Copied the picture.");
    let copied = reader.copied();
    assert!(
        copied.last().unwrap().starts_with("picture 1224×1584 "),
        "{copied:?}"
    );
}

/// **A copied page keeps its colours in their order**: red stays red, as
/// the clipboard reads RGBA and pdfium draws BGRA.
#[test]
fn a_copied_page_is_red_where_the_page_is() {
    let (dir, _) = draft_in("copied-red");
    let path = dir.join("red.pdf");
    picture_pdf(&path, b"0.9 0.1 0.2 rg 0 0 200 200 re f");
    let document = render::open(path.to_str().unwrap()).unwrap();
    let (rgba, width, height) = moonowl::export::copied(
        &*document,
        0,
        moonowl::layout::View {
            rotation: 0,
            crop: None,
        },
    )
    .unwrap();
    assert_eq!((width, height), (556, 556));
    let middle = 4 * (278 * 556 + 278);
    let [r, g, b] = [0, 1, 2].map(|at| i32::from(rgba[middle + at]));
    assert!(
        (r - 230).abs() < 3 && (g - 26).abs() < 3 && (b - 51).abs() < 3,
        "{r} {g} {b}"
    );
}

/// **An area boxed with ⌥ is copied as a picture** by the popover's Copy,
/// as it is seen on a page turned a quarter.
#[test]
fn a_boxed_area_is_copied_as_a_picture() {
    // The page with a black box over a line of words, turned a quarter to
    // the right, so that the box runs down the page as it is seen.
    let covered = moonowl::fixture::covered_text_pdf();
    let size = render::open(&covered).unwrap().size_of(0);
    let mut reader = Reader::open_with(&covered, Options::default());
    reader.press_action(moonowl::keymap::Action::RotateRight);
    reader.settle();
    reader.box_page(1, (0.495, 0.25), (0.54, 0.45));
    reader.click(".markup-copy");
    reader.settle();
    assert_eq!(reader.state().notice, "Copied the area as a picture.");
    let copied = reader.copied();
    let last = copied.last().unwrap();
    let (width, height) = last
        .strip_prefix("picture ")
        .and_then(|rest| rest.split(' ').next())
        .and_then(|size| size.split_once('×'))
        .map(|(w, h)| (w.parse::<f64>().unwrap(), h.parse::<f64>().unwrap()))
        .unwrap_or_else(|| panic!("{copied:?}"));
    // Turned, the page is as wide as it was high.
    let dots = |points: f64| points * 200.0 / 72.0;
    assert!((width - dots(0.045 * size.height)).abs() < 4.0, "{last}");
    assert!((height - dots(0.2 * size.width)).abs() < 4.0, "{last}");
    // And the picture is of the box, not of the paper or the grey picture
    // that lie where the area would be on the page left upright.
    assert!(last.ends_with("#000000"), "{last}");
}

/// **A picture is not saved once the file has changed since the
/// right-click**, even when the menu stays open through the reload: the
/// same place among the page's pictures is another picture.
#[test]
fn a_picture_is_not_saved_from_a_changed_file() {
    let (dir, _) = draft_in("figure-changed");
    let path = dir.join("scan.pdf");
    std::fs::copy(moonowl::fixture::scanned_pdf(), &path).unwrap();
    let path = path.to_string_lossy().into_owned();
    let to = dir.join("scan.png").to_string_lossy().into_owned();
    let mut reader = Reader::open_with(
        &path,
        Options {
            chooses: vec![vec![to.clone()]],
            ..Options::default()
        },
    );
    reader.right_click_on_page(1, (0.5, 0.5));
    let mut bytes = std::fs::read(&path).unwrap();
    bytes.extend_from_slice(b"\n% A comment, so that the file has changed.\n");
    std::fs::write(&path, bytes).unwrap();
    reader.document_changed(&path);
    reader.settle();
    reader.click("[data-item=save-figure]");
    reader.settle();
    assert!(
        reader.state().notice.starts_with("The document changed"),
        "{}",
        reader.state().notice
    );
    assert!(!std::path::Path::new(&to).exists());
}

/// **A picture turned a quarter turn is saved too**, as it is seen.
#[test]
fn a_turned_picture_is_saved() {
    let (dir, _) = draft_in("turned");
    let from = dir.join("turned.pdf");
    picture_pdf(&from, b"q 0 200 -200 0 200 0 cm /Im0 Do Q");
    let document = render::open(from.to_str().unwrap()).unwrap();
    assert_eq!(document.pictures_aside(0).len(), 1);
    let (pixels, width, height) = document.picture_aside(0, 0).expect("the picture is read");
    assert_eq!((width, height), (1000, 1000));
    assert_eq!(pixels.len(), 1000 * 1000 * 4);
    // A picture twice as wide as it is high, turned a quarter, is saved
    // twice as high as it is wide, as it is seen, and not stretched.
    let from = dir.join("turned-wide.pdf");
    let content = b"q 0 200 -100 0 100 0 cm /Im0 Do Q";
    picture_pdf_sized(&from, content, (1000, 500));
    let document = render::open(from.to_str().unwrap()).unwrap();
    let (_, width, height) = document.picture_aside(0, 0).expect("the picture is read");
    assert_eq!((width, height), (500, 1000));
}

/// **A picture the page mirrors or turns a half is saved as it is seen.**
/// Red grows to the right in the picture, and green downwards.
#[test]
fn a_mirrored_picture_is_saved_as_it_is_seen() {
    let (dir, _) = draft_in("mirrored");
    for (name, content, right, down) in [
        (
            "upright.pdf",
            &b"q 200 0 0 200 0 0 cm /Im0 Do Q"[..],
            true,
            true,
        ),
        (
            "across.pdf",
            &b"q -200 0 0 200 200 0 cm /Im0 Do Q"[..],
            false,
            true,
        ),
        (
            "down.pdf",
            &b"q 200 0 0 -200 0 200 cm /Im0 Do Q"[..],
            true,
            false,
        ),
        (
            "half.pdf",
            &b"q -200 0 0 -200 200 200 cm /Im0 Do Q"[..],
            false,
            false,
        ),
    ] {
        let from = dir.join(name);
        picture_pdf(&from, content);
        let document = render::open(from.to_str().unwrap()).unwrap();
        let (rgba, width, height) = document.picture_aside(0, 0).unwrap();
        let at = |x: u32, y: u32| &rgba[((y * width + x) * 4) as usize..][..3];
        let (near, far) = (at(10, 10), at(width - 10, height - 10));
        assert_eq!(far[0] > near[0], right, "{name}: red");
        assert_eq!(far[1] > near[1], down, "{name}: green");
    }
}

/// **A picture on a turned page, or in a turned form, is saved as it is
/// seen.** Red grows to the right in the picture, and green downwards.
/// Turned a quarter clockwise, by the page's `/Rotate` or by the matrix of
/// the form around it, red grows downwards and green to the left.
#[test]
fn a_picture_on_a_turned_page_is_saved_as_it_is_seen() {
    use lopdf::{dictionary, Object, Stream};
    let (dir, _) = draft_in("turned-page");
    let drawn = b"q 200 0 0 100 0 0 cm /Im0 Do Q";
    for name in ["page.pdf", "form.pdf"] {
        let from = dir.join(name);
        picture_pdf_sized(&from, drawn, (1000, 500));
        let mut file = lopdf::Document::load(&from).unwrap();
        let page = *file.get_pages().get(&1).unwrap();
        if name == "page.pdf" {
            let page = file.get_object_mut(page).unwrap().as_dict_mut().unwrap();
            page.set("Rotate", 90);
        } else {
            let resources = file
                .get_dictionary(page)
                .unwrap()
                .get(b"Resources")
                .unwrap();
            let resources = resources.as_dict().unwrap().clone();
            let form = file.add_object(Stream::new(
                dictionary! {
                    "Type" => "XObject", "Subtype" => "Form",
                    "BBox" => vec![0.into(), 0.into(), 200.into(), 200.into()],
                    "Matrix" => vec![0.into(), (-1).into(), 1.into(), 0.into(), 0.into(), 200.into()],
                    "Resources" => resources,
                },
                drawn.to_vec(),
            ));
            let content = file.add_object(Stream::new(dictionary! {}, b"/Fm0 Do".to_vec()));
            let page = file.get_object_mut(page).unwrap().as_dict_mut().unwrap();
            page.set("Contents", content);
            page.set(
                "Resources",
                dictionary! { "XObject" => dictionary! { "Fm0" => Object::Reference(form) } },
            );
        }
        file.save(&from).unwrap();
        let document = render::open(from.to_str().unwrap()).unwrap();
        let (rgba, width, height) = document.picture_aside(0, 0).expect(name);
        assert_eq!((width, height), (500, 1000), "{name}");
        let at = |x: u32, y: u32| &rgba[((y * width + x) * 4) as usize..][..3];
        assert!(
            at(10, height - 10)[0] > at(10, 10)[0],
            "{name}: red grows downwards"
        );
        assert!(
            at(10, 10)[1] > at(width - 10, 10)[1],
            "{name}: green grows to the left"
        );
    }
}

/// **A picture too large to hold is refused**, and nothing is drawn.
#[test]
fn a_picture_too_large_is_refused() {
    let (dir, _) = draft_in("huge-picture");
    let from = dir.join("huge.pdf");
    large_picture_pdf(&from);
    // Only the size the picture says it has is read before the refusal.
    let mut document = lopdf::Document::load(&from).unwrap();
    for object in document.objects.values_mut() {
        if let Ok(stream) = object.as_stream_mut() {
            if stream.dict.has(b"Width") {
                stream.dict.set("Width", 6000);
                stream.dict.set("Height", 6000);
            }
        }
    }
    document.save(&from).unwrap();
    let document = render::open(from.to_str().unwrap()).unwrap();
    assert_eq!(document.pictures_aside(0).len(), 1);
    assert_eq!(
        document
            .picture_aside(0, 0)
            .map(|(_, width, height)| (width, height)),
        Err("That picture is too large to be saved.".to_string())
    );
}

/// **A picture drawn far larger or smaller than its pixels is saved at its
/// own pixels.** pdfium would first draw a stretched one at its size on the
/// page, and a picture smaller than a point not at all.
#[test]
fn a_stretched_or_tiny_picture_is_saved_at_its_own_pixels() {
    let (dir, _) = draft_in("stretched-picture");
    for (name, content) in [
        ("stretched.pdf", &b"q 7000 0 0 7000 0 0 cm /Im0 Do Q"[..]),
        ("tiny.pdf", &b"q 0.5 0 0 0.5 10 10 cm /Im0 Do Q"[..]),
    ] {
        let from = dir.join(name);
        picture_pdf_sized(&from, content, (10, 10));
        let document = render::open(from.to_str().unwrap()).unwrap();
        assert_eq!(
            (document.picture_aside(0, 0)).map(|(_, width, height)| (width, height)),
            Ok((10, 10)),
            "{name}"
        );
    }
}

/// **A grey picture read at its own pixels is saved in colour**, since
/// pdfium hands it back one byte a pixel and the PNG is written in RGBA.
/// Ten pixels a row is padded to twelve.
#[test]
fn a_grey_picture_read_at_its_own_pixels_is_saved() {
    let (dir, _) = draft_in("grey-picture");
    let from = dir.join("grey.pdf");
    picture_pdf_sized(&from, b"q 0.5 0 0 0.5 10 10 cm /Im0 Do Q", (10, 10));
    let mut file = lopdf::Document::load(&from).unwrap();
    let grey: Vec<u8> = (0..100).map(|at| at as u8 * 2).collect();
    for object in file.objects.values_mut() {
        if let Ok(picture) = object.as_stream_mut() {
            if picture.dict.has(b"Width") {
                picture.dict.set("ColorSpace", "DeviceGray");
                picture.dict.remove(b"Filter");
                picture.set_content(grey.clone());
            }
        }
    }
    file.save(&from).unwrap();
    let document = render::open(from.to_str().unwrap()).unwrap();
    let (rgba, width, height) = document.picture_aside(0, 0).unwrap();
    assert_eq!((width, height), (10, 10));
    let red: Vec<u8> = rgba.chunks(4).map(|pixel| pixel[0]).collect();
    assert_eq!(red, grey);
    let to = dir.join("grey.png").to_string_lossy().into_owned();
    moonowl::export::save_figure(&*document, 0, 0, &to).unwrap();
}

/// **A picture in indexed colour read at its own pixels is saved in its
/// colours**, not as the numbers of its colours. A picture whose pixels
/// cannot be decoded is refused, not saved.
#[test]
fn an_indexed_or_broken_picture_read_at_its_own_pixels() {
    use lopdf::Object;
    let (dir, _) = draft_in("indexed-picture");
    let tiny = b"q 0.5 0 0 0.5 10 10 cm /Im0 Do Q";
    let rewrite = |name: &str, change: &dyn Fn(&mut lopdf::Stream)| {
        let from = dir.join(name);
        picture_pdf_sized(&from, tiny, (10, 10));
        let mut file = lopdf::Document::load(&from).unwrap();
        for object in file.objects.values_mut() {
            if let Ok(picture) = object.as_stream_mut() {
                if picture.dict.has(b"Width") {
                    change(picture);
                }
            }
        }
        file.save(&from).unwrap();
        render::open(from.to_str().unwrap()).unwrap()
    };
    // Two colours: 0 is red and 1 is blue.
    let document = rewrite("indexed.pdf", &|picture| {
        picture.dict.set(
            "ColorSpace",
            vec![
                Object::Name(b"Indexed".to_vec()),
                Object::Name(b"DeviceRGB".to_vec()),
                1.into(),
                Object::string_literal(vec![255u8, 0, 0, 0, 0, 255]),
            ],
        );
        picture.dict.remove(b"Filter");
        picture.set_content((0..100).map(|at| (at % 2) as u8).collect());
    });
    let (rgba, width, height) = document.picture_aside(0, 0).unwrap();
    assert_eq!((width, height), (10, 10));
    assert_eq!(&rgba[..8], [255, 0, 0, 255, 0, 0, 255, 255]);

    let document = rewrite("broken.pdf", &|picture| {
        picture.dict.set("Filter", "DCTDecode");
        picture.set_content(b"not a JPEG".to_vec());
    });
    assert!(document.picture_aside(0, 0).is_err());
}

/// One page 200 points square, covered by a colour picture of 1,000 pixels
/// a side stored with Flate: 360 dpi, more than a smaller copy keeps.
fn large_picture_pdf(path: &std::path::Path) {
    picture_pdf(path, b"q 200 0 0 200 0 0 cm /Im0 Do Q");
}

/// [`large_picture_pdf`], with the picture drawn by `content`.
fn picture_pdf(path: &std::path::Path, content: &[u8]) {
    picture_pdf_sized(path, content, (1000, 1000));
}

/// [`picture_pdf`], with a picture of `size` pixels.
fn picture_pdf_sized(path: &std::path::Path, content: &[u8], size: (u32, u32)) {
    use lopdf::{dictionary, Object, Stream};
    let mut state = 1u64;
    let pixels: Vec<u8> = (0..size.0 * size.1)
        .flat_map(|at| {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            let grain = (state >> 60) as u8;
            let (x, y) = (at % size.0, at / size.0);
            [
                (x / 4) as u8 / 2 + grain,
                (y / 4) as u8 / 2 + grain,
                128 + grain,
            ]
        })
        .collect();
    let mut document = lopdf::Document::with_version("1.7");
    let mut picture = Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Image", "Width" => size.0, "Height" => size.1,
            "ColorSpace" => "DeviceRGB", "BitsPerComponent" => 8,
        },
        pixels,
    );
    picture.compress().unwrap();
    let picture = document.add_object(picture);
    let content = document.add_object(Stream::new(dictionary! {}, content.to_vec()));
    let tree = document.new_object_id();
    let page = document.add_object(dictionary! {
        "Type" => "Page", "Parent" => tree, "Contents" => content,
        "MediaBox" => vec![0.into(), 0.into(), 200.into(), 200.into()],
        "Resources" => dictionary! { "XObject" => dictionary! { "Im0" => picture } },
    });
    let pages = dictionary! { "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1 };
    document.objects.insert(tree, Object::Dictionary(pages));
    let catalog = document.add_object(dictionary! { "Type" => "Catalog", "Pages" => tree });
    document.trailer.set("Root", catalog);
    document.save(path).unwrap();
}

/// **A copy is not made from a document still being written**, as a
/// compiler leaves it halfway through: it would be a copy of half of it.
#[test]
fn a_copy_is_not_made_from_half_a_document() {
    use moonowl::export::{write_copy, Copy};
    let (dir, _) = draft_in("half-written");
    let from = dir.join("half.pdf");
    large_picture_pdf(&from);
    let bytes = std::fs::read(&from).unwrap();
    std::fs::write(&from, &bytes[..bytes.len() / 2]).unwrap();
    let from = from.to_string_lossy().into_owned();
    for copy in [Copy::Smaller(200.0), Copy::Unlocked(None)] {
        let to = dir.join("copy.pdf").to_string_lossy().into_owned();
        let refused = write_copy(&from, &to, &copy, true, None)
            .map(drop)
            .unwrap_err();
        assert!(refused.contains("being written"), "{copy:?}: {refused}");
    }
}

/// **A picture whose predictor lopdf would not undo is not made smaller.**
/// With its `/DecodeParms`, or one of the values in them, in an object of
/// its own, lopdf hands back rows still under a TIFF predictor, which are
/// as long as the picture's pixels and would be written as a scrambled
/// JPEG.
#[test]
fn a_smaller_copy_leaves_a_picture_under_a_predictor_it_cannot_read() {
    use lopdf::{dictionary, Object};
    let (dir, _) = draft_in("smaller-predictor");
    for apart in [true, false] {
        let from = dir.join(format!("predicted-{apart}.pdf"));
        large_picture_pdf(&from);
        let mut document = lopdf::Document::load(&from).unwrap();
        let params = match apart {
            true => Object::Reference(document.add_object(dictionary! {
                "Predictor" => 2, "Columns" => 1000, "Colors" => 3, "BitsPerComponent" => 8,
            })),
            false => {
                let predictor = document.add_object(Object::Integer(2));
                Object::Dictionary(dictionary! {
                    "Predictor" => predictor, "Columns" => 1000, "Colors" => 3, "BitsPerComponent" => 8,
                })
            }
        };
        for object in document.objects.values_mut() {
            if let Ok(picture) = object.as_stream_mut() {
                if picture.dict.has(b"Width") {
                    picture.dict.set("DecodeParms", params.clone());
                }
            }
        }
        document.save(&from).unwrap();
        let work = moonowl::objects::Work {
            shrink: Some(200.0),
            ..Default::default()
        };
        let bytes = std::fs::read(&from).unwrap();
        let written = match moonowl::objects::rework(bytes, &work) {
            Ok((written, _)) => written,
            Err(refused) => refused.bytes,
        };
        let written = lopdf::Document::load_mem(&written).unwrap();
        let filters: Vec<_> = (written.objects.values())
            .filter_map(|object| object.as_stream().ok())
            .filter(|stream| stream.dict.has(b"Width"))
            .map(|stream| {
                stream
                    .dict
                    .get(b"Filter")
                    .unwrap()
                    .as_name()
                    .unwrap()
                    .to_vec()
            })
            .collect();
        assert_eq!(filters, [b"FlateDecode".to_vec()], "{apart}");
    }
}

/// **A smaller copy made in the app's own process decodes no picture past
/// `objects::LIMIT`**, since that process keeps the memory it has used.
/// The other process has no such limit.
#[test]
fn a_smaller_copy_made_here_leaves_a_picture_past_the_limit() {
    let (dir, _) = draft_in("smaller-limit");
    let from = dir.join("large.pdf");
    let side = 2000;
    picture_pdf_sized(&from, b"q 200 0 0 200 0 0 cm /Im0 Do Q", (side, side));
    assert!((side * side * 3) as usize > moonowl::objects::LIMIT);
    let work = moonowl::objects::Work {
        shrink: Some(200.0),
        ..Default::default()
    };
    let bytes = std::fs::read(&from).unwrap();
    assert!(bytes.len() < moonowl::objects::LIMIT);
    let left = moonowl::objects::rework(bytes, &work).is_err();
    assert!(left, "nothing was made smaller");
}

/// **A picture's soft mask is not made smaller**, though the picture is:
/// JPEG would blur the edge it draws.
#[test]
fn a_smaller_copy_leaves_soft_masks_alone() {
    use lopdf::{dictionary, Object, Stream};
    let (dir, _) = draft_in("smaller-mask");
    let from = dir.join("masked.pdf");
    large_picture_pdf(&from);
    let mut document = lopdf::Document::load(&from).unwrap();
    let mask = Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Image", "Width" => 1000, "Height" => 1000,
            "ColorSpace" => "DeviceGray", "BitsPerComponent" => 8,
        },
        (0..1000 * 1000).map(|at| (at % 251) as u8).collect(),
    );
    let mask = document.add_object(mask);
    // The colour picture is given a mask; a masked picture is left alone
    // too, so a second, unmasked one shows that the copy shrinks pictures.
    let picture = (document.objects.iter())
        .find(|(_, object)| object.as_stream().is_ok_and(|s| s.dict.has(b"Width")))
        .map(|(id, _)| *id)
        .unwrap();
    let mut masked = document
        .get_object(picture)
        .unwrap()
        .as_stream()
        .unwrap()
        .clone();
    masked.dict.set("SMask", Object::Reference(mask));
    let masked = document.add_object(masked);
    let page = *document.get_pages().get(&1).unwrap();
    let content = document.add_object(Stream::new(
        dictionary! {},
        b"q 100 0 0 100 0 0 cm /Im0 Do Q q 100 0 0 100 100 100 cm /Im1 Do Q".to_vec(),
    ));
    let page = document
        .get_object_mut(page)
        .unwrap()
        .as_dict_mut()
        .unwrap();
    page.set("Contents", content);
    page.set(
        "Resources",
        dictionary! { "XObject" => dictionary! { "Im0" => picture, "Im1" => masked } },
    );
    document.save(&from).unwrap();
    let from = from.to_string_lossy().into_owned();
    let to = dir
        .join("masked-smaller.pdf")
        .to_string_lossy()
        .into_owned();
    moonowl::export::smaller(&*render::open(&from).unwrap(), &to)
        .expect("a smaller copy")
        .expect("one that is smaller");
    let read = lopdf::Document::load(&to).unwrap();
    let widths: Vec<(i64, bool)> = (read.objects.values())
        .filter_map(|object| object.as_stream().ok())
        .filter(|stream| stream.dict.has(b"Width"))
        .map(|stream| {
            let gray = stream
                .dict
                .get(b"ColorSpace")
                .and_then(|c| c.as_name())
                .ok()
                == Some(b"DeviceGray");
            (stream.dict.get(b"Width").unwrap().as_i64().unwrap(), gray)
        })
        .collect();
    assert!(widths.contains(&(1000, true)), "the mask {widths:?}");
    assert!(
        widths.contains(&(1000, false)),
        "the masked picture {widths:?}"
    );
    assert!(
        widths.contains(&(417, false)),
        "the other picture {widths:?}"
    );
}

/// **A signed document gets no copy written whole**, smaller or with a
/// password, since its signature would not hold in it.
#[test]
fn a_signed_document_gets_no_copy_written_whole() {
    let (dir, _) = draft_in("signed-copies");
    let document = render::open(&moonowl::fixture::signed_pdf()).unwrap();
    let to = dir.join("copy.pdf").to_string_lossy().into_owned();
    let smaller = moonowl::export::smaller(&*document, &to).unwrap_err();
    assert!(smaller.contains("signed"), "{smaller}");
    let protected = moonowl::export::protected(&*document, "sesame", &to).unwrap_err();
    assert!(protected.contains("signed"), "{protected}");
    assert!(!std::path::Path::new(&to).exists());
}

/// **A password longer than other readers read is refused**, since the
/// copy would not open with it there.
#[test]
fn a_password_too_long_is_refused() {
    let (dir, path) = draft_in("long-password");
    let document = render::open(&path).unwrap();
    let to = dir.join("copy.pdf").to_string_lossy().into_owned();
    assert_eq!(
        moonowl::export::protected(&*document, &"é".repeat(64), &to),
        Err(moonowl::export::PASSWORD_TOO_LONG.to_string())
    );
    moonowl::export::protected(&*document, &format!("a{}", "é".repeat(63)), &to)
        .expect("127 bytes is enough");
    assert_eq!(
        moonowl::export::protected(&*document, "ｓｅｓａｍｅ", &to),
        Err(moonowl::export::PASSWORD_UNUSABLE.into())
    );
}

/// **An unlocked copy drops Adobe's usage rights**, since it is written
/// whole and their signature would not hold in it.
#[test]
fn an_unlocked_copy_drops_usage_rights() {
    let (dir, _) = draft_in("unlocked-rights");
    let source = moonowl::fixture::usage_rights_pdf();
    let given = lopdf::Document::load(&source).expect("lopdf reads the fixture");
    assert!(
        given.catalog().unwrap().get(b"Perms").is_ok(),
        "the fixture has usage rights"
    );
    let document = render::open(&source).unwrap();
    let to = dir.join("unlocked.pdf").to_string_lossy().into_owned();
    moonowl::export::unlocked(&*document, &to).expect("an unlocked copy");
    let bytes = std::fs::read(&to).unwrap();
    // Read through lopdf, since the catalog can be packed into a
    // compressed object stream, where its bytes do not show.
    let read = lopdf::Document::load_mem(&bytes).expect("lopdf reads the copy");
    let catalog = read.catalog().expect("a catalog");
    assert!(
        catalog.get(b"Perms").is_err(),
        "the usage rights are still in"
    );
    assert!(render::open(&to).is_ok());
}

/// **An unlocked copy too large to drop its usage rights here is not
/// made**, rather than made with rights whose signature no longer holds.
/// Under `cargo test` there is no other process, so lopdf works here, up
/// to `objects::LIMIT`.
#[test]
fn a_large_unlocked_copy_that_keeps_usage_rights_is_refused() {
    let (dir, _) = draft_in("unlocked-rights-large");
    let mut padded = lopdf::Document::load(moonowl::fixture::usage_rights_pdf()).unwrap();
    // Bytes that do not compress, so that the copy pdfium saves is large too.
    let mut seed = 1u64;
    let noise: Vec<u8> = (0..moonowl::objects::LIMIT + 1024 * 1024)
        .map(|_| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            (seed >> 56) as u8
        })
        .collect();
    let stream = padded.add_object(lopdf::Stream::new(lopdf::Dictionary::new(), noise));
    let root = padded.trailer.get(b"Root").unwrap().as_reference().unwrap();
    (padded.get_object_mut(root).unwrap().as_dict_mut().unwrap()).set("Padding", stream);
    let from = dir.join("large.pdf");
    padded.save(&from).unwrap();
    let document = render::open(&from.to_string_lossy()).unwrap();
    let to = dir.join("unlocked.pdf");
    let made = moonowl::export::unlocked(&*document, &to.to_string_lossy());
    assert_eq!(
        made.unwrap_err(),
        "large.pdf is too large to be unlocked here."
    );
    assert!(!to.exists());
}

/// **A copy is made only of the draft it was asked of.** What was checked
/// of the document, such as that it is not signed, was checked of the one
/// open, and a file replaced on disk since is not copied.
#[test]
fn a_copy_of_a_document_changed_on_disk_is_refused() {
    let (dir, _) = draft_in("smaller-changed");
    let from = dir.join("scan.pdf");
    large_picture_pdf(&from);
    let document = render::open(&from.to_string_lossy()).unwrap();
    moonowl::fixture::draft(&from, 2);
    let to = dir.join("scan-smaller.pdf");
    let refused = moonowl::export::smaller(&*document, &to.to_string_lossy()).unwrap_err();
    assert_eq!(refused, moonowl::export::COPY_CHANGED);
    assert!(!to.exists());
}

/// **A smaller copy scales a large picture down** to 150 dpi as a JPEG,
/// and looks the same.
#[test]
fn a_smaller_copy_scales_its_pictures_down() {
    let (dir, _) = draft_in("smaller");
    let from = dir.join("scan.pdf");
    large_picture_pdf(&from);
    let from = from.to_string_lossy().into_owned();
    let to = dir.join("scan-smaller.pdf").to_string_lossy().into_owned();
    let document = render::open(&from).unwrap();
    let (was, now) = moonowl::export::smaller(&*document, &to)
        .expect("a smaller copy")
        .expect("one that is smaller");
    assert!(now * 2 < was, "{now} bytes from {was}");
    let read = lopdf::Document::load(&to).unwrap();
    let picture = (read.objects.values())
        .filter_map(|object| object.as_stream().ok())
        .find(|stream| stream.dict.get(b"Subtype").and_then(|s| s.as_name()).ok() == Some(b"Image"))
        .expect("the picture");
    assert_eq!(picture.dict.get(b"Width").unwrap().as_i64().unwrap(), 417);
    assert_eq!(
        picture.dict.get(b"Filter").unwrap().as_name().unwrap(),
        b"DCTDecode"
    );
    let view = moonowl::layout::View {
        rotation: 0,
        crop: None,
    };
    let middle = |path: &str| {
        let drawn = render::open(path)
            .unwrap()
            .render_owned(0, 100, 100, view)
            .unwrap();
        drawn.bgra[(50 * 100 + 50) * 4..][..3].to_vec()
    };
    let (before, after) = (middle(&from), middle(&to));
    for (a, b) in before.iter().zip(&after) {
        assert!(a.abs_diff(*b) < 12, "{before:?} became {after:?}");
    }
    // Nothing is written where it would not be smaller.
    let again = dir.join("again.pdf").to_string_lossy().into_owned();
    let copy = render::open(&to).unwrap();
    assert_eq!(moonowl::export::smaller(&*copy, &again), Ok(None));
    assert!(!std::path::Path::new(&again).exists());
}

/// **A signed document refuses a copy written whole at once**, before a
/// password or a file has been asked for.
#[test]
fn a_signed_document_refuses_a_copy_before_asking() {
    let mut reader = Reader::open(&moonowl::fixture::signed_pdf());
    for item in ["save-smaller", "save-protected", "save-clean"] {
        reader.click(".chip.title");
        reader.click(&format!("[data-item={item}]"));
        assert!(
            reader.state().notice.starts_with("This document is signed"),
            "{item}: {}",
            reader.state().notice
        );
    }
    assert!(reader.harness.query(".ask-window").is_none());
    assert!(reader.dialogs().is_empty());
}

/// **A copy being made says so**, since a long document takes a while.
#[test]
fn a_copy_being_made_says_so() {
    let dir = std::env::temp_dir().join(format!("moonowl-saving-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let to = dir.join("copy.pdf").to_string_lossy().into_owned();
    let mut reader = Reader::open(&moonowl::fixture::prose_pdf());
    for choosing in [
        Choosing::SaveSmaller,
        Choosing::SaveClean,
        Choosing::SaveFlattened,
        Choosing::SaveText,
        Choosing::SaveProtected(moonowl::emit::Password("sesame".into())),
    ] {
        let named = format!("{choosing:?}");
        reader.while_answering(|reader| {
            reader.deliver(News {
                event: Event::Chosen(choosing, vec![to.clone()]),
                target: None,
            });
            assert_eq!(reader.state().notice, "Saving copy.pdf…", "{named}");
        });
        assert_ne!(reader.state().notice, "Saving copy.pdf…", "{named}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// **Escape closes the window for a copy with a password**, also when the
/// keyboard is no longer in one of its fields.
#[test]
fn escape_closes_the_password_window() {
    let mut reader = Reader::open(&moonowl::fixture::prose_pdf());
    reader.click(".chip.title");
    reader.click("[data-item=save-protected]");
    assert!(reader.harness.query(".ask-window").is_some());
    reader.click(".ask-window .window-title");
    reader.press("Escape");
    assert!(reader.harness.query(".ask-window").is_none());
}

/// **A document pdfium opened is copied even where it does not read as
/// whole**, such as a download cut off before its end marker, as long as
/// it is still the draft that was opened.
#[test]
fn a_document_with_no_end_marker_is_copied() {
    let (dir, path) = draft_in("no-end");
    let bytes = std::fs::read(&path).unwrap();
    let end = (bytes.windows(5).rposition(|w| w == b"%%EOF")).expect("an end marker");
    std::fs::write(&path, &bytes[..end]).unwrap();
    let document = render::open(&path).unwrap();
    let to = dir.join("shut.pdf").to_string_lossy().into_owned();
    moonowl::export::protected(&*document, "owl", &to).expect("a copy with a password");
    assert!(render::open_with(&to, Some("owl")).is_ok());
    let flat = dir.join("flat.pdf").to_string_lossy().into_owned();
    moonowl::export::flattened(&*document, &flat).expect("a flattened copy");
    assert_eq!(render::open(&flat).unwrap().pages(), document.pages());
}
