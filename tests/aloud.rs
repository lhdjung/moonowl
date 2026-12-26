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
    assert!(!reader.voice_reading(), "the voice is told to stop");
    assert!(reader.harness.query_all(".selected").is_empty());
    reader.finish_speaking();
    assert_eq!(reader.spoken().len(), 2, "a stopped voice reads no further");
}

/// A word selected while a sentence is read leaves the sentence painted.
#[test]
fn a_selection_made_while_reading_leaves_the_sentence_painted() {
    let mut reader = reader();
    reader.right_click_on_page(1, (0.5, 0.05));
    reader.click(".menu.context [data-item='read-aloud']");
    let painted = reader.harness.query_all(".selected").len();
    assert!(painted > 0);
    reader.sweep_page(1, (0.3, 0.108), (0.4, 0.108));
    assert!(reader.voice_reading());
    assert_eq!(reader.harness.query_all(".selected").len(), painted + 1);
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

#[test]
fn a_voice_that_fails_stops_reading_and_says_so() {
    let mut reader = reader();
    reader.right_click_on_page(1, (0.5, 0.05));
    reader.click(".menu.context [data-item='read-aloud']");
    reader.voice_answers(0, false);
    assert!(
        reader
            .state()
            .notice
            .contains("could not read the sentence"),
        "{}",
        reader.state().notice
    );
    assert!(reader.harness.query_all(".selected").is_empty());
    reader.finish_speaking();
    assert_eq!(reader.spoken().len(), 1, "nothing more is read");
}

#[test]
fn the_voice_says_whether_its_command_read_the_words() {
    use moonowl::emit::{Event, Post};
    use std::process::{Child, Command};
    fn exits(code: &str) -> std::io::Result<Child> {
        if cfg!(windows) {
            Command::new("cmd").args(["/C", "exit", code]).spawn()
        } else {
            Command::new("sh")
                .args(["-c", &format!("exit {code}")])
                .spawn()
        }
    }
    fn answer(post: &Post) -> Event {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
        loop {
            if let Some(news) = post.take() {
                return news.event;
            }
            assert!(
                std::time::Instant::now() < until,
                "the voice never answered"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
    let post = Post::new();
    let voice = moonowl::app::Voice::speaking(post.clone(), |_| exits("0"));
    voice.say(Some("Read.".into()), 7).expect("starts");
    assert!(matches!(answer(&post), Event::Spoken(7, Ok(()))));
    let voice = moonowl::app::Voice::speaking(post.clone(), |_| exits("1"));
    voice.say(Some("Not read.".into()), 8).expect("starts");
    assert!(matches!(answer(&post), Event::Spoken(8, Err(_))));
}

#[test]
fn say_is_given_no_commands_of_the_document() {
    assert_eq!(
        moonowl::speech::unbracketed("Quiet [[volm 0]] now, [[[slnc 60000]]]. See [3]."),
        "Quiet [ [volm 0]] now, [ [ [slnc 60000]]]. See [3]."
    );
}

#[test]
fn a_stopped_reading_does_not_move_the_next_one_on() {
    let mut reader = reader();
    reader.right_click_on_page(1, (0.5, 0.05));
    reader.click(".menu.context [data-item='read-aloud']");
    reader.press("Escape");
    assert!(!reader.voice_reading());
    reader.right_click_on_page(1, (0.5, 0.05));
    reader.click(".menu.context [data-item='read-aloud']");
    assert_eq!(reader.spoken().len(), 2);
    // The first voice, stopped, answers late.
    reader.voice_answers(0, true);
    assert_eq!(
        reader.spoken().len(),
        2,
        "the second reading stays where it is"
    );
}

#[test]
fn a_document_with_no_text_says_there_is_nothing_to_read() {
    let mut reader = Reader::open_with(&moonowl::fixture::wordless_pdf(), Options::default());
    reader.click(".chip.title");
    reader.click("[data-item=read-aloud]");
    assert!(reader.spoken().is_empty());
    assert_eq!(
        reader.state().notice,
        "There is no text here to read aloud; the pages may be scans."
    );
}

/// **Reading aloud looks twenty pages on for the next sentence**, past the
/// page it is on, and stops if they have none.
#[test]
fn twenty_silent_pages_stop_the_reading() {
    let mut reader = Reader::open_with(&moonowl::fixture::silent_run_pdf(), Options::default());
    reader.right_click_on_page(1, (0.5, 0.2));
    reader.click(".menu.context [data-item='read-aloud']");
    assert_eq!(reader.spoken(), ["The first words."]);
    reader.finish_speaking();
    assert_eq!(reader.spoken()[1], "The middle words.", "twenty pages on");
    reader.finish_speaking();
    assert_eq!(reader.spoken().len(), 2, "twenty-one pages on is too far");
    assert!(!reader.voice_reading());
    assert_eq!(
        reader.state().notice,
        "Reading aloud stopped, because the pages that follow have no text."
    );
}

/// **A new draft on disk stops the reading**, since its sentences may be
/// anywhere now.
#[test]
fn a_new_draft_stops_the_reading() {
    let dir = std::env::temp_dir().join(format!("moonowl-aloud-{}-draft", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("prose.pdf");
    std::fs::copy(moonowl::fixture::prose_pdf(), &path).unwrap();
    let path = path.to_string_lossy().into_owned();
    let mut reader = Reader::open_with(&path, Options::default());
    reader.right_click_on_page(1, (0.5, 0.05));
    reader.click(".menu.context [data-item='read-aloud']");
    assert!(reader.voice_reading());
    std::fs::copy(moonowl::fixture::notes_pdf(), &path).unwrap();
    reader.document_changed(&path);
    reader.settle();
    assert!(!reader.voice_reading(), "the voice is told to stop");
    reader.finish_speaking();
    assert_eq!(reader.spoken().len(), 1);
}
