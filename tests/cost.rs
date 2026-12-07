//! What a reading session costs, asserted rather than observed.
//!
//! The harness needs a memory assertion, and `footprint_mb()` is what it
//! asserts on, because "three copies of every page" is exactly the shape a
//! test catches and a reading session does not.
//!
//! Two things about how it is asserted. It is a *growth* bound rather than a
//! ceiling: what the process costs to start depends on the machine, the
//! allocator and how many system fonts are installed, and none of that is what
//! a leak looks like. And it is asserted on the same counter the app reports,
//! so a number here can be compared with a number from `--measure`.
//!
//! This is the CPU path, which is not the one the app ships — a page here is
//! an `ImageData` on the heap rather than a texture on the GPU. That makes it
//! the *weaker* test of the two for absolute cost and the stronger one for
//! leaks, because everything it holds is charged to the process and nothing is
//! hidden behind a driver.

use moonowl::harness::{Options, Reader};
use moonowl::stats;

/// The tests here read the process's counters, so they take turns.
static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// A window small enough that the rasteriser is not the slow part.
fn options() -> Options {
    Options {
        width: 700,
        height: 560,
        ..Default::default()
    }
}

#[test]
fn reading_a_book_does_not_grow_without_bound() {
    let _turn = ONE_AT_A_TIME.lock();
    let (settled, _) = stats::footprint_mb();
    if settled == 0.0 {
        // macOS answers out of `vmmap` and Linux out of `/proc/self/status`;
        // Windows has neither and would want `GetProcessMemoryInfo` and a
        // dependency for it. Where nothing answers, the counters below still
        // stand — which is most of what a leak of the shape this test exists
        // for actually moves.
        eprintln!("cost: no footprint on this platform; the counters still stand");
    }

    let mut reader = Reader::open_with(&Reader::book(), options());
    // Ten screenfuls to reach a steady state — the first few pages drawn are
    // where the one-off costs land — and then forty more to see whether it
    // keeps climbing. Each one draws a page and rasterises a window, both on
    // the CPU, which is a fifth of a second with the dependencies optimised
    // and four seconds without: see `[profile.dev.package."*"]`.
    for _ in 0..10 {
        reader.wheel_screen();
        reader.screenshot();
    }
    let (warm, _) = stats::footprint_mb();
    let drawn_warm = stats::get(&stats::DRAWN);

    for _ in 0..40 {
        reader.wheel_screen();
        reader.screenshot();
    }
    let (after, peak) = stats::footprint_mb();
    let drawn = stats::get(&stats::DRAWN);
    eprintln!(
        "cost: {drawn} pages drawn ({} in the last forty screenfuls), \
         {warm:.0}MB warm, {after:.0}MB after, {peak:.0}MB peak, \
         {} mounted holding {:.0}MB",
        drawn - drawn_warm,
        stats::get(&stats::MOUNTED),
        stats::get(&stats::RESIDENT) as f64 / 1e6,
    );

    assert!(
        drawn > drawn_warm,
        "the forty screenfuls drew something: {drawn} against {drawn_warm}"
    );

    // What is held is the mounting window and nothing else. A page at this
    // size is 700 × 900-ish × 4 bytes; three of them is the most the layout
    // ever mounts at once.
    let mounted = stats::get(&stats::MOUNTED);
    assert!(
        mounted <= 4,
        "the mounting window is a handful of pages: {mounted}"
    );
    let resident = stats::get(&stats::RESIDENT) as f64 / 1e6;
    assert!(
        resident < 40.0,
        "and they are all it holds: {resident:.0}MB"
    );

    if settled > 0.0 {
        let grew = after - warm;
        assert!(
            grew < 60.0,
            "forty screenfuls after the first ten cost {grew:.0}MB \
             ({warm:.0} → {after:.0}); a page that is not given back looks \
             exactly like this"
        );
    }

    // ---------------------------------------------------------- the column
    //
    // The same question of the thumbnail column, and it is the same test
    // rather than a second one because these counters are the process's: two
    // test functions running at once would each be reading the other's
    // pages.
    //
    // The Pages tab, open and scrolled, is where a leak would hide next. A
    // thumbnail belongs to its row and a row is unmounted the moment it
    // leaves the band, so scrolling four hundred pages of column should cost
    // what a screenful of it costs.
    reader.press_chord("mod+b");
    // book.pdf has no table of contents, so the panel opens on the pages.
    assert_eq!(reader.state().sidebar.as_deref(), Some("pages"));
    for _ in 0..10 {
        reader.wheel_over(".panel.thumb-column", 2_000.0);
        reader.screenshot();
    }
    let (column_warm, _) = stats::footprint_mb();
    for _ in 0..40 {
        reader.wheel_over(".panel.thumb-column", 2_000.0);
        reader.screenshot();
    }
    let (column_after, _) = stats::footprint_mb();
    let thumbs = reader.state().thumbs.len();
    let held = stats::get(&stats::RESIDENT) as f64 / 1e6;
    eprintln!(
        "cost: {thumbs} thumbnails mounted, {} pages and thumbnails in all, \
         holding {held:.0}MB, {column_warm:.0} → {column_after:.0}MB",
        stats::get(&stats::MOUNTED),
    );

    assert!(
        (1..=24).contains(&thumbs),
        "the column is a window, not a list: {thumbs} thumbnails"
    );
    assert!(
        held < 40.0,
        "and what it holds does not grow with the book: {held:.0}MB"
    );
    if settled > 0.0 {
        let grew = column_after - column_warm;
        assert!(
            grew < 60.0,
            "forty screenfuls of column after the first ten cost {grew:.0}MB \
             ({column_warm:.0} → {column_after:.0})"
        );
    }

    // ---------------------------------------------------------- the index
    //
    // The search keeps every page it read for as long as the bar is up, and
    // nothing once it is down.
    reader.press_chord("mod+f");
    reader.type_text("the");
    reader.scan_out();
    let index = stats::get(&stats::INDEX_BYTES);
    eprintln!("cost: the search index holds {:.1}MB", index as f64 / 1e6);
    assert!(index > 0, "a scanned book is an index");
    reader.press("Escape");
    assert_eq!(
        stats::get(&stats::INDEX_BYTES),
        0,
        "and closing the bar gives it back"
    );
}

/// Seven hundred short pages, which count how often each page's links are
/// read.
struct Counted {
    asked: std::sync::Mutex<Vec<usize>>,
}

impl moonowl::render::PageSource for Counted {
    fn pages(&self) -> usize {
        700
    }

    fn size_of(&self, _index: usize) -> moonowl::layout::Size {
        moonowl::layout::Size {
            width: 612.0,
            height: 20.0,
        }
    }

    fn render(
        &self,
        _index: usize,
        width: u32,
        height: u32,
        _view: moonowl::layout::View,
        take: &mut dyn FnMut(moonowl::render::Bitmap),
    ) -> Result<(), String> {
        let bgra = vec![255u8; (width as usize) * (height as usize) * 4];
        take(moonowl::render::Bitmap {
            width,
            height,
            bgra: &bgra,
            drew_in: 0.0,
        });
        Ok(())
    }

    fn links_of(&self, index: usize) -> Vec<moonowl::render::Link> {
        self.asked.lock().unwrap().push(index);
        Vec::new()
    }

    fn opened_in(&self) -> f64 {
        0.0
    }
}

/// **The links, notes and fields of a long book are not all kept.** Read
/// through to the end, the first page has let go of them, and they are read
/// again when it is back on screen.
#[test]
fn a_long_books_links_are_not_all_kept() {
    let _turn = ONE_AT_A_TIME.lock();
    let document = std::sync::Arc::new(Counted {
        asked: Default::default(),
    });
    let mut reader = Reader::over(document.clone(), options());
    reader.settle();
    while reader.state().page < 700 {
        reader.press("PageDown");
        reader.settle();
    }
    reader.press("Home");
    reader.settle();
    let asked = document.asked.lock().unwrap();
    assert!(asked.len() > 512, "{} pages read", asked.len());
    assert_eq!(asked.iter().filter(|&&index| index == 0).count(), 2);
}

/// **A window that cannot be seen for a minute gives its pages back, and
/// draws them again when it is shown.** Hidden for less than that, it keeps
/// them, so a glance at another tab costs nothing.
#[test]
fn a_hidden_window_gives_its_pages_back() {
    use moonowl::emit::{Event, News};
    let _turn = ONE_AT_A_TIME.lock();
    let seen = |seen: bool| News {
        event: Event::Seen(seen),
        target: Some(moonowl::windows::MAIN.into()),
    };
    // How much of the first page on screen is not paper, as the window
    // shows it.
    let inked = |reader: &mut Reader| {
        let (x, y, width, height) = reader.box_of(".page").expect("a page");
        let shot = reader.screenshot();
        let corners = (x as u32, y as u32, (x + width) as u32, (y + height) as u32);
        shot.unlike([255, 255, 255], corners)
    };
    let mut reader = Reader::open_with(&Reader::book(), options());
    reader.press_chord("mod+b");
    reader.settle();
    let pages = |reader: &Reader| reader.attribute_all(".page", "data-page");
    let shown = pages(&reader);
    assert!(!shown.is_empty());
    let thumbs = reader.state().thumbs;
    assert!(!thumbs.is_empty());
    let ink = inked(&mut reader);
    assert!(ink > 0.001, "the page is drawn: {ink}");
    let held = stats::get(&stats::RESIDENT);
    assert!(held > 0);

    reader.deliver(seen(false));
    reader.later(30.0);
    assert_eq!(pages(&reader), shown, "half a minute keeps them");
    reader.deliver(seen(true));
    reader.later(60.0);
    assert_eq!(pages(&reader), shown, "a window shown again keeps them");

    reader.deliver(seen(false));
    reader.later(61.0);
    assert!(pages(&reader).is_empty(), "a minute gives them back");
    assert!(reader.state().thumbs.is_empty(), "and the thumbnails");
    assert_eq!(stats::get(&stats::MOUNTED), 0, "no page is mounted");
    assert_eq!(stats::get(&stats::RESIDENT), 0, "and no pixels are held");
    reader.deliver(seen(true));
    assert_eq!(pages(&reader), shown, "and they come back with the window");
    assert_eq!(reader.state().thumbs, thumbs);
    let again = inked(&mut reader);
    assert!(
        again > ink / 2.0,
        "and are drawn again: {again} against {ink}"
    );
    let back = stats::get(&stats::RESIDENT);
    assert!(back > 0, "holding pixels again: {back} against {held}");
}
