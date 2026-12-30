//! **A read of the document is not a write, and is not made twice.** Its
//! own file, as `frames.rs` is, because the counters it reads are the
//! process's, and its tests run one at a time for the same reason.

use moonowl::harness::{Options, Reader};
use moonowl::stats;

static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn open_sign(reader: &mut Reader) {
    reader.click(".chip.title");
    let items = reader.text_all(".menu.document .menu-item");
    let at = items
        .iter()
        .position(|label| label.starts_with("Sign"))
        .expect("the Document menu offers signing");
    reader.click_nth(".menu.document .menu-item", at);
}

/// The Sign window reads every page on a thread, once per draft. It is not
/// counted as a write, or quit would wait seconds for it on a book.
#[test]
fn the_sign_window_reads_the_document_once_and_not_as_a_write() {
    let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("moonowl-reads-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a directory");
    let pdf = dir.join("doc.pdf");
    moonowl::fixture::draft(&pdf, 3);
    let mut reader = Reader::open_with(
        pdf.to_str().expect("a path"),
        Options {
            width: 1280,
            height: 800,
            config: dir.clone(),
            ..Default::default()
        },
    );
    reader.settle();
    let written = stats::get(&stats::WRITTEN);
    let read = stats::get(&stats::READ);

    open_sign(&mut reader);
    reader.settle();
    assert_eq!(
        stats::get(&stats::READ),
        read + 1,
        "the document was not read on a thread"
    );
    assert_eq!(
        stats::get(&stats::WRITTEN),
        written,
        "the read was counted as a write, which quit waits for"
    );

    reader.press("Escape");
    open_sign(&mut reader);
    reader.settle();
    assert_eq!(
        stats::get(&stats::READ),
        read + 1,
        "the same draft was read again"
    );
}

/// Resting again on a reference reads no page: where it led, or that it
/// led nowhere, is remembered.
#[test]
fn a_reference_rested_on_again_is_not_looked_up_again() {
    let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut reader = Reader::open(&moonowl::fixture::references_pdf());
    reader.settle();
    // "Table 7" leads nowhere, and "[3]" to the bibliography.
    for (x, y) in [(100.0, 268.0), (78.0, 188.0)] {
        let rest = |reader: &mut Reader| {
            let (x, y) = reader.point_on(1, (x / 612.0, y / 792.0));
            reader.point_to(x, y);
            reader.later(0.5);
            reader.settle();
            let (x, y) = reader.point_on(1, (0.9, 0.9));
            reader.point_to(x, y);
            reader.later(0.5);
        };
        let read = stats::get(&stats::READ);
        rest(&mut reader);
        assert_eq!(stats::get(&stats::READ), read + 1, "looked up once");
        rest(&mut reader);
        rest(&mut reader);
        assert_eq!(stats::get(&stats::READ), read + 1, "and not again");
    }
}
