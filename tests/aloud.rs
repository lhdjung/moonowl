//! Reading aloud: the voice reads a sentence at a time, the sentence being
//! read is painted as the selection is, and Escape stops it.

use moonowl::harness::{Options, Reader};

#[test]
fn sentences_are_found_one_after_another() {
    let document = moonowl::render::open(&moonowl::fixture::references_pdf()).expect("opens");
    let text = document.text_of(0);
    let mut said = Vec::new();
    let mut at = 0;
    while let Some((from, to)) = moonowl::speech::sentence_from(&text, at) {
        said.push(moonowl::select::quote_on_one_line(&text, from, to));
        at = to;
    }
    assert_eq!(
        said,
        [
            "Page 1 of the fixture.",
            "[3] found it first, as the next line says.",
            "Figure 2 has the picture.",
            "See Table 7 for more."
        ]
    );
}

fn reader() -> Reader {
    Reader::open_with(&moonowl::fixture::prose_pdf(), Options::default())
}

#[test]
fn read_aloud_reads_on_from_page_to_page_and_paints_the_sentence() {
    let mut reader = reader();
    reader.right_click_on_page(1, (0.5, 0.05));
    assert_eq!(
        reader
            .harness
            .text_content(".menu.context [data-item='read-aloud']"),
        "Read aloud from here"
    );
    reader.click(".menu.context [data-item='read-aloud']");
    assert_eq!(reader.spoken(), ["A needle in the first page."]);
    assert!(
        !reader.harness.query_all(".selected").is_empty(),
        "the sentence is painted"
    );

    reader.finish_speaking();
    assert_eq!(reader.spoken()[1], "Nothing to look for on this one.");
    assert_eq!(reader.state().page, 2, "the page being read is in sight");

    // The menu offers to stop, and Escape does.
    reader.right_click_on_page(2, (0.5, 0.5));
    assert_eq!(
        reader
            .harness
            .text_content(".menu.context [data-item='read-aloud']"),
        "Stop reading aloud"
    );
    reader.press("Escape");
    reader.press("Escape");
    assert!(reader.harness.query_all(".selected").is_empty());
    reader.finish_speaking();
    assert_eq!(reader.spoken().len(), 2, "a stopped voice reads no further");
}

#[test]
fn read_aloud_begins_at_the_selection_and_ends_with_the_document() {
    let mut reader = reader();
    reader.sweep_page(1, (0.3, 0.108), (0.4, 0.108));
    reader.click(".chip.title");
    reader.click("[data-item=read-aloud]");
    let first = reader.spoken()[0].clone();
    assert!(
        "A needle in the first page.".ends_with(&first) && !first.starts_with('A'),
        "from the selection: {first}"
    );
    let pages = moonowl::fixture::PROSE.len();
    for _ in 1..pages {
        reader.finish_speaking();
    }
    assert_eq!(reader.spoken().len(), pages);
    reader.finish_speaking();
    assert_eq!(
        reader.state().notice,
        "Read aloud to the end of the document."
    );
    assert!(reader.harness.query_all(".selected").is_empty());
}
