//! The document shown as text: one column in the reader's font, with every
//! word still being the one on the page. See `app/text.rs`.

use moonowl::fixture;
use moonowl::harness::{Options, Reader};
use moonowl::render;

fn as_text(reader: &Reader) -> bool {
    reader.harness.query(".viewer.as-text").is_some()
}

fn switch(reader: &mut Reader) {
    reader.click(".chip.as-text");
    reader.settle();
}

/// The document as text, from its first page.
fn open(path: &str) -> Reader {
    let mut reader = Reader::open(path);
    switch(&mut reader);
    assert!(as_text(&reader));
    reader
}

/// A directory and a copy of a document in it, to write to.
fn scratch(name: &str, of: &str) -> (std::path::PathBuf, String) {
    let dir = std::env::temp_dir().join(format!("moonowl-text-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a directory to write in");
    let path = dir.join("document.pdf");
    std::fs::copy(of, &path).expect("copied");
    // As the library names it, whichever way the document is opened.
    let path = path.canonicalize().expect("a path");
    (dir, path.to_str().unwrap().to_string())
}

/// The middle of the first element `selector` finds.
fn middle(reader: &Reader, selector: &str) -> (f32, f32) {
    let (x, y, width, height) = reader.box_of(selector).expect(selector);
    (x + width / 2.0, y + height / 2.0)
}

#[test]
fn the_switch_shows_text_and_pages_at_the_same_place() {
    let mut reader = Reader::open(&fixture::long_prose_pdf());
    for _ in 0..9 {
        reader.wheel_screen();
    }
    reader.settle();
    let before = reader.state();
    assert!(before.page > 4);
    assert!(!as_text(&reader), "the pages are the default");

    switch(&mut reader);
    assert!(as_text(&reader));
    let shown = reader.text_all(".page-number");
    let next = (before.page + 1).to_string();
    assert!(
        shown.contains(&next),
        "page {next} is in the margin: {shown:?}"
    );

    switch(&mut reader);
    let after = reader.state();
    assert!(!as_text(&reader));
    assert_eq!(after.scroll, before.scroll, "nothing was scrolled");

    // And back and forth without scrolling goes nowhere at all.
    switch(&mut reader);
    let text = reader.state().scroll;
    switch(&mut reader);
    switch(&mut reader);
    assert!((reader.state().scroll - text).abs() < 1.0);
}

#[test]
fn a_document_opens_as_it_was_last_read() {
    let (dir, path) = scratch("again", &fixture::long_prose_pdf());
    let options = || Options {
        config: dir.join("config"),
        ..Default::default()
    };
    let at = {
        let mut reader = Reader::open_with(&path, options());
        switch(&mut reader);
        for _ in 0..12 {
            reader.wheel_screen();
            reader.settle();
        }
        reader.flush();
        reader.state()
    };
    assert!(at.page > 3);
    let mut again = Reader::open_with(&path, options());
    again.settle();
    assert!(as_text(&again), "as text, as it was left");
    assert_eq!(again.state().page, at.page);
    // Another document is not.
    let other = Reader::open_with(&fixture::prose_pdf(), options());
    assert!(!as_text(&other));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_text_and_the_pages_have_a_zoom_each() {
    let mut reader = Reader::open(&fixture::long_prose_pdf());
    let zoom = reader.state().zoom;
    switch(&mut reader);
    assert_eq!(reader.state().zoom, "100%");
    reader.press_chord("mod+=");
    assert_eq!(reader.state().zoom, "110%");
    reader.pinch(0.3);
    reader.pinch_ended();
    assert_eq!(reader.state().zoom, "143%", "a pinch does too");
    switch(&mut reader);
    assert_eq!(reader.state().zoom, zoom);
    reader.press_chord("mod+=");
    assert_ne!(reader.state().zoom, zoom);
    switch(&mut reader);
    assert_eq!(reader.state().zoom, "143%");
}

/// Zooming makes the sheet larger with everything on it, and moves no word
/// to another line. A sheet wider than the window can be moved sideways.
#[test]
fn zooming_the_text_leaves_its_lines_as_they_are() {
    let mut reader = open(&fixture::long_prose_pdf());
    reader.press_chord("mod+f");
    reader.type_text("while");
    reader.settle();
    let was = reader.box_of(".page").expect("a page");
    let hit = reader.box_of(".hit").expect("a hit");
    // 110%, 125%, 150%, 175% and 200%.
    for _ in 0..5 {
        reader.press_chord("mod+=");
    }
    reader.settle();
    assert_eq!(reader.state().zoom, "200%");
    let now = reader.box_of(".page").expect("a page");
    assert_eq!((now.2, now.3), (2.0 * was.2, 2.0 * was.3), "{was:?}");
    // The word is where it was on the sheet, and twice as large.
    let larger = reader.box_of(".hit").expect("a hit");
    let near = |a: f32, b: f32| (a - b).abs() < 2.5;
    assert!(near(larger.2, 2.0 * hit.2), "{hit:?} {larger:?}");
    assert!(near(larger.0 - now.0, 2.0 * (hit.0 - was.0)), "{larger:?}");
    assert!(near(larger.1 - now.1, 2.0 * (hit.1 - was.1)), "{larger:?}");

    let (_, _, window, _) = reader.box_of(".root").expect("the window");
    let sheet = reader.box_of(".text-sheet").expect("a sheet");
    assert!(sheet.2 > window, "wider than the window");
    reader.wheel_across(5000.0);
    let moved = reader.box_of(".text-sheet").expect("a sheet");
    assert_eq!(moved.0 + moved.2, window, "its right edge");
}

/// Lines that are longer than the window is wide are shown from where they
/// begin, and not from their middle.
#[test]
fn zoomed_lines_are_shown_from_where_they_begin() {
    let mut reader = Reader::open_with(
        &fixture::long_prose_pdf(),
        Options {
            width: 640,
            ..Default::default()
        },
    );
    switch(&mut reader);
    let (left, _, width, _) = reader.box_of(".page").expect("a page");
    assert_eq!((left, width), (36.0, 568.0), "small margins");
    for _ in 0..3 {
        reader.press_chord("mod+=");
    }
    let (left, _, width, _) = reader.box_of(".page").expect("a page");
    assert_eq!((left, width), (20.0, 852.0));
    // They go on where the reader moves them.
    reader.wheel_across(100.0);
    assert_eq!(reader.box_of(".page").expect("a page").0, -80.0);
    // The exact middle is a place like any other.
    reader.wheel_across(26.0);
    assert_eq!(reader.box_of(".page").expect("a page").0, -106.0);
}

/// The size of the text is what sets the lines anew, and the zoom stays.
#[test]
fn a_new_text_size_moves_words_from_line_to_line() {
    let mut reader = open(&fixture::long_prose_pdf());
    reader.press_chord("mod+=");
    let was = reader.box_of(".page").expect("a page");
    reader.click(".chip.fit");
    for _ in 0..6 {
        reader.click_nth(".menu.text-view .step-up", 1);
    }
    reader.settle();
    assert_eq!(reader.state().zoom, "110%");
    let now = reader.box_of(".page").expect("a page");
    assert_eq!(now.2, was.2, "the column is as wide");
    assert!(now.3 > 1.4 * was.3, "larger words need more lines: {now:?}");
}

#[test]
fn a_wider_column_has_fewer_lines_and_keeps_the_place() {
    let mut reader = open(&fixture::long_prose_pdf());
    for _ in 0..6 {
        reader.wheel_screen();
        reader.settle();
    }
    let page = reader.state().page;
    let was = reader.box_of(".page").expect("a page");
    reader.click(".chip.fit");
    let steps = reader.harness.query_all(".menu.text-view .step-down").len();
    assert_eq!(steps, 4, "zoom, size, spacing and width");
    for _ in 0..4 {
        reader.click_nth(".menu.text-view .step-down", 3);
    }
    reader.settle();
    let now = reader.box_of(".page").expect("a page");
    assert!(now.2 < was.2, "{now:?} is narrower than {was:?}");
    assert_eq!(reader.state().page, page);
}

#[test]
fn find_paints_the_words_where_they_are_now() {
    let mut reader = open(&fixture::prose_pdf());
    reader.press_chord("mod+f");
    reader.type_text("needle");
    reader.settle();
    let state = reader.state();
    assert!(state.hits > 0, "{state:?}");
    // The word is six letters of 18 pixels, wherever the page has it.
    let (_, _, width, height) = reader.box_of(".hit").expect("a hit");
    assert!((40.0..90.0).contains(&width), "{width}");
    assert!((18.0..30.0).contains(&height), "{height}");
}

/// A highlight made in the text view is one in the file, over the same words
/// on the page.
#[test]
fn a_highlight_made_as_text_is_written_where_the_words_are_printed() {
    let (dir, path) = scratch("mark", &fixture::long_prose_pdf());
    let mut reader = open(&path);
    let (left, top, _, _) = reader.box_of(".page").expect("a page");
    let from = (left + 2.0, top + 46.0);
    reader.sweep(from, (left + 200.0, top + 46.0));
    assert!(!reader.harness.query_all(".selected").is_empty());
    reader.press_chord("mod+c");
    let words = reader.copied().last().cloned().expect("copied");
    assert!(words.trim().len() > 10, "{words}");
    reader.click(".markup-swatch");
    reader.settle();
    assert!(as_text(&reader), "the reload keeps the text");

    let document = render::open(&path).expect("opens");
    let marks = document.markup();
    assert_eq!(marks.len(), 1, "{}", reader.state().notice);
    let text = document.text_of(0);
    assert_eq!(
        moonowl::markup::quote_under(&text, &marks[0].quads),
        words.trim()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_link_leads_to_its_page_and_back() {
    // Its pages are a line or two long.
    let mut reader = Reader::open_with(
        &fixture::links_pdf(),
        Options {
            height: 400,
            ..Default::default()
        },
    );
    switch(&mut reader);
    let links = reader.harness.query_all(".link").len();
    assert!(links >= 2, "{links}");
    let before = reader.state();
    // The first leads to the web.
    reader.click_nth(".link", 1);
    reader.settle();
    assert!(as_text(&reader));
    assert_ne!(reader.state().label, before.label);
    reader.press_chord("mod+[");
    reader.settle();
    assert_eq!(reader.state().label, before.label);
}

/// A page nobody can read words off is shown as it is printed, and a click
/// on a picture goes to it on the page.
#[test]
fn a_page_with_no_text_is_a_picture_of_itself() {
    let mut reader = open(&fixture::scanned_pdf());
    assert!(reader.harness.query(".cut").is_some());
    let (x, y) = middle(&reader, ".cut");
    reader.click_at(x, y);
    reader.settle();
    assert!(!as_text(&reader));
}

/// A scan that lies on its side is turned here as well, with the marks on it.
#[test]
fn a_picture_is_turned_with_the_pages() {
    let (dir, path) = scratch("turned", &fixture::scanned_pdf());
    let mut reader = Reader::open(&path);
    reader.box_page(1, (0.02, 0.02), (0.5, 0.3));
    reader.click(".markup-swatch");
    reader.settle();
    switch(&mut reader);
    assert!(reader.harness.query_all(".cut").len() > 1);
    reader.press_chord("mod+r");
    reader.settle();
    assert_eq!(reader.state().notice, "The pictures are turned 90°.");
    // As a whole, or its lines would be apart and in the wrong order.
    let (left, top, wide, tall) = reader.box_of(".cut").expect("a figure");
    // What was at the top left of the page is at the top right.
    reader.click_at(left + wide * 0.9, top + tall * 0.25);
    reader.settle();
    assert!(as_text(&reader));
    assert!(reader.harness.query(".mark-popover").is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A turned picture is drawn as it is turned: a black square in its top left
/// corner goes from corner to corner, to the right.
#[test]
fn a_turned_picture_is_drawn_turned() {
    let stream = "0.5 w 150 300 300 400 re S 155 595 100 100 re f";
    let mut reader = open(&fixture::drawn_pdf("corner", &[stream]));
    for corner in [(0, 0), (1, 0), (1, 1), (0, 1), (0, 0)] {
        let (left, top, wide, tall) = reader.box_of(".cut").expect("a figure");
        let shot = reader.screenshot();
        let black: Vec<(u32, u32)> = [(0, 0), (1, 0), (1, 1), (0, 1)]
            .into_iter()
            .filter(|&(x, y)| {
                let at = |side: f32, long: f32, end: u32| match end {
                    0 => side + 0.15 * long,
                    _ => side + 0.85 * long,
                };
                shot.at(at(left, wide, x) as u32, at(top, tall, y) as u32)[0] < 100
            })
            .collect();
        assert_eq!(black, [corner]);
        reader.press_chord("mod+r");
        reader.settle();
    }
}

/// A box and a drawing are shown on words too, which are in other lines, and
/// a drawing's bar opens it. What the highlighter went over is highlighted.
#[test]
fn boxes_and_drawings_on_words_are_shown_in_the_text() {
    let (dir, path) = scratch("around", &fixture::long_prose_pdf());
    let mut reader = Reader::open(&path);
    // Around two lines, by the pen across two, by the highlighter over one,
    // and around nothing.
    reader.box_page(1, (0.1, 0.22), (0.6, 0.29));
    reader.click(".markup-swatch");
    reader.settle();
    reader.box_page(1, (0.1, 0.16), (0.6, 0.2));
    reader.click(".markup-swatch");
    reader.settle();
    reader.right_click_on_page(1, (0.5, 0.5));
    reader.click(".menu.context [data-item='draw']");
    reader.sweep_page(1, (0.15, 0.3), (0.5, 0.33));
    reader.click(".draw-nib[data-nib='Highlighter']");
    reader.sweep_page(1, (0.15, 0.43), (0.5, 0.43));
    reader.click(".draw-done");
    reader.settle();
    let marks = render::open(&path).expect("opens").markup();
    assert_eq!(marks.len(), 4);

    switch(&mut reader);
    let (left, top, width, height) = reader.box_of(".page").expect("a page");
    let boxed = reader.box_of(".boxed-words").expect("the box");
    assert!(boxed.0 >= left - 10.0 && boxed.2 <= width + 20.0);
    assert!(boxed.1 > top - 10.0 && boxed.3 < 0.5 * height, "{boxed:?}");
    assert_eq!(reader.harness.query_all(".drawn-beside").len(), 2);
    let shot = reader.screenshot();
    let coloured = |y: u32| {
        (left as u32..(left + width) as u32).any(|x| {
            let [r, _, b, _] = shot.at(x, y);
            r.abs_diff(b) > 40
        })
    };
    // Under the box and over the end of the text.
    let lines = (boxed.1 + boxed.3 + 4.0) as u32..(top + height) as u32;
    assert!(lines.into_iter().any(coloured), "what is highlighted");
    let bar = middle(&reader, ".drawn-beside");
    assert!(bar.0 > left + width, "beside the lines");
    reader.click_at(bar.0, bar.1);
    reader.settle();
    assert!(reader.harness.query(".mark-popover").is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn what_only_pages_have_goes_back_to_them() {
    let mut reader = open(&fixture::prose_pdf());
    reader.click(".chip.title");
    reader.click("[data-item=draw]");
    reader.settle();
    assert!(!as_text(&reader), "the pen is for pages");
}

/// What is filled into a form or typed on a page is in the text as well.
#[test]
fn what_is_put_on_a_page_is_shown_in_the_text() {
    let reader = open(&fixture::form_pdf());
    assert!(reader.harness.query(".cut").is_some());

    let dir = std::env::temp_dir().join(format!("moonowl-text-typed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("typed.pdf");
    std::fs::copy(fixture::prose_pdf(), &path).unwrap();
    let mut reader = Reader::open(path.to_str().unwrap());
    reader.settle();
    reader.right_click_on_page(1, (0.4, 0.5));
    let items = reader.text_all(".menu.context .menu-item");
    let add = items.iter().position(|item| item.starts_with("Add text"));
    reader.click_nth(".menu.context .menu-item", add.expect("the item"));
    reader.settle();
    reader.type_text("My own words");
    reader.press("Enter");
    reader.settle();
    switch(&mut reader);
    assert_eq!(reader.harness.query_all(".cut").len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// **A page that a selection is on is read once**, and not on every frame,
/// after the reader has scrolled so far that it is not kept any more.
#[test]
fn a_selection_out_of_sight_costs_nothing_to_scroll_past() {
    use moonowl::render::{Bitmap, PageSource, PageText, Pixels, Set};
    use std::sync::{Arc, Mutex};

    /// A document that writes down each page taken apart.
    struct Counting(Arc<dyn PageSource>, Mutex<Vec<usize>>);
    impl PageSource for Counting {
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
            take: &mut dyn FnMut(Bitmap),
        ) -> Result<(), String> {
            self.0.render(index, width, height, view, take)
        }
        fn grey_aside(
            &self,
            index: usize,
            width: u32,
            height: u32,
            crop: Option<moonowl::layout::Crop>,
        ) -> Result<Pixels, String> {
            self.0.grey_aside(index, width, height, crop)
        }
        fn text_of(&self, index: usize) -> PageText {
            self.0.text_of(index)
        }
        fn set_aside(&self, index: usize) -> Option<(PageText, Vec<Set>)> {
            self.1.lock().unwrap().push(index);
            self.0.set_aside(index)
        }
        fn opened_in(&self) -> f64 {
            0.0
        }
    }

    let document = render::open(&fixture::long_prose_pdf()).expect("opens");
    let document = Arc::new(Counting(document, Mutex::default()));
    let mut reader = Reader::over(document.clone(), Options::default());
    reader.settle();
    switch(&mut reader);
    reader.double_click_on(1, (0.2, 0.5));
    reader.settle();
    for _ in 0..40 {
        reader.wheel_screen();
        reader.settle();
    }
    let first = || {
        let read = document.1.lock().unwrap();
        read.iter().filter(|&&index| index == 0).count()
    };
    let before = first();
    for _ in 0..10 {
        reader.wheel(10.0);
    }
    assert!(first() <= before + 1, "read {} times", first() - before);
    // It is still selected, and its words are still there to copy.
    reader.press_chord("mod+c");
    assert_eq!(reader.copied().len(), 1);
}

/// **The size of the text is that of every window**, on the pages set already
/// as on those set later.
#[test]
fn a_size_chosen_in_one_window_is_worn_in_the_other() {
    let (dir, path) = scratch("windows", &fixture::prose_pdf());
    let open = || {
        let mut reader = Reader::open_with(
            &path,
            Options {
                config: dir.join("config"),
                ..Default::default()
            },
        );
        reader.settle();
        if !as_text(&reader) {
            switch(&mut reader);
        }
        reader
    };
    let (mut one, mut other) = (open(), open());
    let height = |reader: &Reader| reader.box_of(".page").expect("a page").3;
    let before = height(&other);
    assert_eq!(height(&one), before);
    one.click(".chip.fit");
    // The first stepper is the zoom, and the next one the size.
    one.click_nth(".menu.text-view .step-up", 1);
    one.settle();
    assert!(height(&one) > before);
    other.settle();
    assert_eq!(height(&other), height(&one));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The words of two columns, one after the other and not line by line.
#[test]
fn columns_are_read_one_after_the_other() {
    let mut reader = open(&fixture::columns_pdf());
    reader.settle();
    let document = render::open(&fixture::columns_pdf()).expect("opens");
    let page = moonowl::blocks::read(document.as_ref(), 0).expect("read");
    let begins: Vec<usize> = page.sentences().iter().map(|one| one.begins()).collect();
    let text = document.text_of(0);
    let lefts: Vec<bool> = begins
        .iter()
        .map(|&at| text.glyph(at).left < 300.0)
        .collect();
    let changes = lefts.windows(2).filter(|pair| pair[0] != pair[1]).count();
    assert!(changes <= 1, "{lefts:?}");
}

/// Only the pages near the reader are kept as text.
#[test]
fn a_long_document_keeps_few_pages_as_text() {
    let mut reader = open(&fixture::long_prose_pdf());
    for _ in 0..40 {
        reader.wheel_screen();
        reader.settle();
    }
    let mounted = reader.state().mounted;
    assert!(mounted.len() < 12, "{mounted:?}");
    assert!(reader.state().page > 10);
    // And a jump far ahead lands on its page.
    reader.press("p");
    reader.type_text("390");
    reader.press("Enter");
    reader.settle();
    assert_eq!(reader.state().page, 390);
}

/// The menu behind the zoom is inside the window, however narrow that is.
#[test]
fn the_menu_behind_the_zoom_is_all_in_the_window() {
    for width in [520, 760, 1100, 1210, 1500] {
        let mut reader = Reader::open_with(
            &fixture::prose_pdf(),
            Options {
                width,
                ..Default::default()
            },
        );
        for text in [false, true] {
            if text {
                switch(&mut reader);
            }
            reader.click(".chip.fit");
            let (left, _, wide, _) = reader.box_of(".menu.view").expect("the menu");
            assert!(
                left >= 0.0 && left + wide <= width as f32,
                "text {text}: {left} and {wide} in {width}"
            );
            reader.press("Escape");
        }
    }
}

/// "Font…" opens Settings where the fonts are, ready to search them.
#[test]
fn choosing_a_font_opens_the_list_of_fonts_and_searches_it() {
    let mut reader = open(&fixture::prose_pdf());
    reader.click(".chip.fit");
    reader.click(".choose-font");
    let (_, top, _, height) = reader.box_of(".window-body").expect("Settings");
    let (_, fonts, _, tall) = reader.box_of(".fonts").expect("the fonts");
    assert!(
        fonts >= top && fonts + tall <= top + height,
        "the fonts are in sight: {fonts} and {tall} in {top} and {height}"
    );
    let all = reader.text_all(".font-list .menu-item").len();
    reader.type_text("DEJA");
    let found = reader.text_all(".font-list .menu-item");
    assert!(!found.is_empty() && found.len() < all, "{found:?}");
    assert!(
        found.iter().all(|name| name.contains("DejaVu")),
        "{found:?}"
    );
    reader.click(".font-list .menu-item");
    assert_eq!(reader.text_all(".font-list .on"), found[..1]);

    // Escape empties the search and stays in Settings.
    reader.click(".font-search");
    reader.press("Escape");
    assert_eq!(reader.text_all(".font-list .menu-item").len(), all);
    assert!(reader.harness.query(".settings-pane").is_some());
}

/// The band is under a line of the column, and stays under the same words
/// when the pages become text.
#[test]
fn the_reading_line_goes_through_the_lines_of_the_text() {
    let mut reader = Reader::open_with(
        &fixture::long_prose_pdf(),
        Options {
            settings: vec![("reading_line".into(), true.into())],
            ..Default::default()
        },
    );
    // Past the heading to "Line 1".
    for _ in 0..2 {
        reader.press("ArrowDown");
    }
    switch(&mut reader);
    let (left, top, _, height) = reader.box_of(".page").expect("a page");
    // The lines are 27 pixels apart, and the strip is left of their letters.
    let lines = height as u32 / 27;
    let under = |reader: &mut Reader| -> Vec<usize> {
        let shot = reader.screenshot();
        let paper = shot.at(left as u32 - 12, top as u32 + 10);
        (0..lines)
            .filter(|line| shot.at(left as u32 - 2, top as u32 + 10 + 27 * line) != paper)
            .map(|line| line as usize)
            .collect()
    };
    let first = under(&mut reader);
    assert_eq!(first.len(), 1, "{first:?}");
    let scroll = reader.state().scroll;
    reader.press("ArrowDown");
    assert_eq!(under(&mut reader), [first[0] + 1]);
    reader.press("ArrowUp");
    assert_eq!(under(&mut reader), first);
    assert_eq!(reader.state().scroll, scroll, "nothing was scrolled");

    // On through the next pages, which the window follows.
    for _ in 0..60 {
        reader.press("ArrowDown");
    }
    assert!(reader.state().scroll > scroll);
    assert!(reader.state().page > 3);

    reader.click(".chip.fit");
    reader.click(".menu.text-view .reading-line");
    reader.press("Escape");
    reader.press("Home");
    assert!(under(&mut reader).is_empty(), "the menu switches it off");
}

/// A list of fonts scrolled far down shows what a search finds, and does not
/// take the clicks on the search field above it.
#[test]
fn a_scrolled_list_of_fonts_can_be_searched() {
    let mut reader = Reader::open_with(
        &fixture::prose_pdf(),
        Options {
            system_font: true,
            ..Default::default()
        },
    );
    switch(&mut reader);
    reader.click(".chip.fit");
    reader.click(".choose-font");
    let names = reader.text_all(".font-list .menu-item");
    // The harness's own fonts are too few to scroll.
    if names.len() < 30 {
        return;
    }
    let worn = reader.text_all(".font-list .on");
    let search = middle(&reader, ".font-search");
    reader.wheel_over(".font-list", 900.0);
    // Away from the field and back.
    let (left, top, _, _) = reader.box_of(".window-body").expect("Settings");
    reader.click_at(left + 220.0, top + 100.0);
    reader.click_at(search.0, search.1);
    assert_eq!(
        reader.text_all(".font-list .on"),
        worn,
        "no font was chosen"
    );
    let last = names.last().unwrap().clone();
    reader.type_text(&last);
    let (_, list, _, tall) = reader.box_of(".scroll-clip").expect("the list");
    let (_, row, _, _) = reader.box_of(".font-list .menu-item").expect("a match");
    assert!(reader.text_all(".font-list .menu-item").contains(&last));
    assert!((list..list + tall).contains(&row), "the match is in sight");
    // And a little scrolling moves nothing far.
    reader.wheel_over(".scroll-clip", 5.0);
    let (_, now, _, _) = reader.box_of(".scroll-clip").expect("the list");
    assert!((now - list).abs() <= 6.0, "{list} went to {now}");
}

/// Lines are as wide as the column unless the reader says otherwise, but a
/// paragraph's last line is not.
#[test]
fn text_is_justified_unless_it_is_switched_off() {
    let mut reader = open(&fixture::long_prose_pdf());
    // How far each of the first lines under the heading is from the right
    // edge of the column.
    let ends = |reader: &mut Reader| -> Vec<u32> {
        let (left, top, width, _) = reader.box_of(".page").expect("a page");
        let (left, top, right) = (left as u32, top as u32, (left + width) as u32);
        let shot = reader.screenshot();
        let paper = shot.at(left + 1, top);
        (2..5)
            .map(|line| {
                let rows = top + 27 * line..top + 27 * (line + 1);
                let last = (left..right)
                    .rev()
                    .find(|&x| rows.clone().any(|y| shot.at(x, y) != paper));
                right - last.expect("a line of text")
            })
            .collect()
    };
    let justified = ends(&mut reader);
    assert!(justified.iter().all(|&short| short < 5), "{justified:?}");
    reader.click(".chip.fit");
    reader.click(".menu.text-view .switch");
    reader.press("Escape");
    let loose = ends(&mut reader);
    assert!(loose.iter().any(|&short| short > 10), "{loose:?}");
}

/// Each page is a sheet on the surround, white under a theme that leaves
/// pages as they are printed and in the theme's colour under any other.
#[test]
fn every_page_of_text_is_a_sheet_of_its_own() {
    for (theme, sheet, surround) in [
        ("professional", [0xff, 0xff, 0xff], [0x52, 0x56, 0x59]),
        ("nord", [0x2e, 0x34, 0x40], [0, 0, 0]),
    ] {
        let mut reader = Reader::open_with(
            &fixture::prose_pdf(),
            Options {
                settings: vec![("theme".into(), theme.into())],
                ..Default::default()
            },
        );
        switch(&mut reader);
        let (left, top, width, height) = reader.box_of(".page").expect("a page");
        let shot = reader.screenshot();
        let at = |x: f32, y: f32| shot.at(x as u32, y as u32)[..3].to_vec();
        let margin = moonowl::layout::SHEET as f32;
        assert_eq!(at(left + width + 20.0, top + 5.0), sheet, "{theme}: margin");
        assert_eq!(at(left + 50.0, top + height + 40.0), sheet, "{theme}: foot");
        let beside = at(left + width + margin + 60.0, top + 5.0);
        assert_ne!(beside, sheet, "{theme}: the surround shows at the side");
        if surround != [0, 0, 0] {
            assert_eq!(beside, surround, "{theme}");
        }
        // Eight pixels under the first sheet is between it and the next.
        let between = at(left + 50.0, top + height + margin + 8.0);
        assert_ne!(between, sheet, "{theme}: and between two sheets");
    }
}

/// The sheet stays until its own foot has left the window, and not only until
/// its last line has.
#[test]
fn a_sheet_is_there_until_its_foot_has_gone() {
    let mut reader = open(&fixture::prose_pdf());
    let (left, top, _, height) = reader.box_of(".page").expect("a page");
    let sheet = [0xff; 4];
    let above = reader.screenshot().at(left as u32 + 5, top as u32 - 30);
    assert_eq!(above, sheet, "the margin above the text");
    // Until 40 pixels of the margin under the first page's text are left.
    let bar = moonowl::app::CHROME as f32;
    reader.wheel(f64::from(top + height - bar + 24.0));
    let shot = reader.screenshot();
    let foot = |down: f32| shot.at(left as u32 + 5, (bar + down) as u32);
    assert_eq!(foot(15.0), sheet, "the margin under the text");
    assert_ne!(foot(48.0), sheet, "the space between two sheets");
}

/// The top of each line with something selected on it, and how much is.
fn selected_lines(reader: &Reader) -> Vec<(i32, f32)> {
    let mut out: std::collections::BTreeMap<i32, f32> = Default::default();
    for node in reader.harness.query_all(".selected") {
        let area = reader.harness.layout_rect_of(node);
        *out.entry(area.y.round() as i32).or_default() += area.width;
    }
    out.into_iter().collect()
}

/// Two columns that the file has line by line in turn: what is selected in
/// the text is what is between the two ends there, and none of the other
/// column. A third click takes the line shown and a fourth the paragraph.
#[test]
fn a_selection_takes_the_words_between_its_ends_as_text() {
    let (dir, path) = scratch("order", &fixture::columns_pdf());
    let mut reader = open(&path);
    let (left, top, width, _) = reader.box_of(".page").expect("a page");
    // The lines of the first paragraph are under the title.
    let line = |nth: f32| top + 80.0 + 27.0 * nth;
    reader.sweep((left + 3.0, line(0.0)), (left + width / 2.0, line(3.0)));
    assert_eq!(selected_lines(&reader).len(), 4);
    reader.press_chord("mod+c");
    let words = reader.copied().last().cloned().expect("copied");
    assert!(words.contains("elit\nLorem ipsum"), "{words}");
    reader.click(".markup-swatch");
    reader.settle();
    let marks = render::open(&path).expect("opens").markup();
    let mine = marks.last().expect("a mark");
    assert!(mine.quads.len() >= 3, "{:?}", mine.quads);
    assert!(mine.quads.iter().all(|quad| quad.left + quad.width < 300.0));

    // Clicks somewhere else, away from the mark.
    let at = (left + 90.0, line(8.0));
    for _ in 0..3 {
        reader.click_at(at.0, at.1);
    }
    let areas = selected_lines(&reader);
    assert_eq!(areas.len(), 1, "the line as it is shown: {areas:?}");
    let wide = areas[0].1;
    assert!(wide > 0.97 * width, "{wide} of {width}");
    reader.click_at(at.0, at.1);
    reader.press_chord("mod+c");
    let words = reader.copied().last().cloned().unwrap();
    assert_eq!(words.matches("Lorem").count(), 40, "the left column");

    // On the page those words do not follow each other, so the selection
    // does not come along, rather than come along with others in it.
    reader.press("Escape");
    switch(&mut reader);
    assert!(reader.harness.query(".selected").is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Words selected in one view are selected in the other.
#[test]
fn a_selection_stays_over_the_switch() {
    let mut reader = Reader::open(&fixture::long_prose_pdf());
    reader.double_click_on(1, (0.2, 0.245));
    let copied = |reader: &mut Reader| {
        reader.press_chord("mod+c");
        reader.copied().last().cloned()
    };
    let word = copied(&mut reader).expect("a word");
    for _ in 0..2 {
        switch(&mut reader);
        assert!(reader.harness.query(".selected").is_some());
        assert_eq!(copied(&mut reader).as_ref(), Some(&word));
    }
}

/// Go to page `page` as a reader does who types its number, which is a jump.
fn jump(reader: &mut Reader, page: &str) {
    reader.press("p");
    reader.type_text(page);
    reader.press("Enter");
    reader.settle();
}

/// **A look at the text or the pages between a jump and the way back from it
/// changes nothing about the way back.**
#[test]
fn back_goes_to_the_same_place_after_the_view_was_switched() {
    for from_text in [false, true] {
        let mut reader = Reader::open(&fixture::long_prose_pdf());
        if from_text {
            switch(&mut reader);
        }
        jump(&mut reader, "12");
        reader.wheel(330.0);
        reader.settle();
        let was = reader.state();
        let place = |reader: &Reader| reader.box_of("[data-page='12']").map(|page| page.1);
        let stood = place(&reader).expect("page 12");
        jump(&mut reader, "190");
        switch(&mut reader);
        switch(&mut reader);
        reader.press_chord("mod+[");
        reader.settle();
        assert_eq!(reader.state().page, was.page, "from text: {from_text}");
        let stands = place(&reader).expect("page 12");
        assert!((stands - stood).abs() < 2.0, "{stands} and not {stood}");
    }
}

/// And in the other view it goes to about the same line, not to the top of
/// the page.
#[test]
fn back_goes_to_a_place_left_in_the_other_view() {
    let mut reader = Reader::open(&fixture::long_prose_pdf());
    jump(&mut reader, "12");
    reader.wheel(700.0);
    reader.settle();
    jump(&mut reader, "190");
    switch(&mut reader);
    reader.press_chord("mod+[");
    reader.settle();
    let top = reader.box_of("[data-page='12']").expect("page 12").1;
    assert!(
        top < -100.0,
        "the page's first lines are over the window: {top}"
    );
}

/// Forty pages as text, thirty-six of them short and the last four long, so
/// that a page not set yet is never as tall as it is taken to be. "Zebra" is
/// at the foot of pages 20 and 40.
fn uneven() -> Reader {
    open(&uneven_pdf(40, |page| page == 20 || page > 36))
}

/// Pages of three lines, but for the `long` ones, which have thirty.
fn uneven_pdf(pages: usize, long: impl Fn(usize) -> bool) -> String {
    let said: Vec<(usize, u32, String)> = (1..=pages)
        .flat_map(|page| (0..if long(page) { 30 } else { 3 }).map(move |line| (page, line)))
        .map(|(page, line)| {
            let word = match line {
                29 if page == 20 || page == 40 => "zebra",
                _ => "word",
            };
            let said = format!("Line {line} of page {page} has the {word} in it.");
            (page, 650 - 20 * line, said)
        })
        .collect();
    let lines: Vec<_> = (said.iter())
        .map(|(page, height, said)| (*page, *height, said.as_str()))
        .collect();
    fixture::texts_pdfs(&format!("uneven-{pages}"), &lines, &lines).0
}

#[test]
fn a_match_on_a_page_not_set_yet_is_put_on_screen() {
    let mut reader = uneven();
    reader.press_chord("mod+f");
    reader.type_text("zebra");
    reader.scan_out();
    reader.settle();
    let (_, height) = reader.window();
    let place = |reader: &Reader| reader.box_of(".hit.current").expect("a match").1;
    let first = place(&reader);
    assert!((100.0..height as f32 / 2.0).contains(&first), "{first}");
    reader.press("Enter");
    reader.settle();
    let last = place(&reader);
    assert!((100.0..height as f32).contains(&last), "{last}");
}

#[test]
fn the_end_of_the_text_is_its_end() {
    let mut reader = uneven();
    reader.press("End");
    reader.settle();
    let end = reader.state().scroll;
    reader.wheel(20_000.0);
    reader.settle();
    assert!((reader.state().scroll - end).abs() < 1.0, "{end}");

    // A scroll away from it is not undone.
    reader.wheel(-600.0);
    reader.settle();
    assert!((reader.state().scroll - (end - 600.0)).abs() < 1.0);
}

/// The pages after it are taken to be too short to bring it to the top of the
/// window, until they have been set.
#[test]
fn a_place_near_the_end_is_landed_on_once_its_page_is_set() {
    let mut reader = uneven();
    switch(&mut reader);
    jump(&mut reader, "39");
    reader.wheel(500.0);
    reader.settle();
    reader.press("Home");
    switch(&mut reader);
    reader.press_chord("mod+[");
    reader.settle();
    let top = reader.box_of("[data-page='39']").expect("page 39").1;
    assert!(top < -100.0, "its first lines are over the window: {top}");
}

/// Each letter of a ligature is as wide as all of it in the file, and is
/// still that letter.
#[test]
fn a_ligature_of_three_letters_is_text() {
    let document = render::open(&fixture::ligature_pdf()).expect("open");
    let page = moonowl::blocks::read(document.as_ref(), 0).expect("read");
    let said: Vec<_> = page.blocks.iter().map(|block| block.text()).collect();
    assert_eq!(said, ["This coefficient is difficult."]);
}

/// The menu behind the zoom scrolls in a window that is not as tall as it.
#[test]
fn the_menu_behind_the_zoom_ends_in_a_short_window() {
    let height = 320;
    let mut reader = Reader::open_with(
        &fixture::prose_pdf(),
        Options {
            height,
            ..Default::default()
        },
    );
    switch(&mut reader);
    reader.click(".chip.fit");
    let (_, top, _, tall) = reader.box_of(".menu.view").expect("the menu");
    assert!(top + tall <= height as f32, "{top} and {tall} in {height}");
}

/// Also one that was never scrolled.
#[test]
fn a_document_left_as_text_at_its_top_opens_as_text() {
    let (dir, path) = scratch("top", &fixture::long_prose_pdf());
    let options = || Options {
        config: dir.join("config"),
        ..Default::default()
    };
    {
        let mut reader = Reader::open_with(&path, options());
        switch(&mut reader);
        reader.flush();
    }
    assert!(as_text(&Reader::open_with(&path, options())));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A document that is not to open where it was left still opens as text.
#[test]
fn text_opens_at_its_start_if_the_place_is_not_to_be_kept() {
    let (dir, path) = scratch("start", &fixture::long_prose_pdf());
    let options = |kept: bool| Options {
        config: dir.join("config"),
        settings: vec![("remember_position".into(), kept.into())],
        ..Default::default()
    };
    {
        let mut reader = Reader::open_with(&path, options(true));
        switch(&mut reader);
        // Further down the first page than one line.
        reader.wheel(250.0);
        reader.settle();
        reader.flush();
    }
    // In a window that is open already, which has a way of its own.
    let mut again = Reader::empty(options(false));
    again.drop_document(&path);
    again.settle();
    assert!(as_text(&again));
    assert_eq!(again.state().scroll, 0.0);
    let _ = std::fs::remove_dir_all(&dir);
}

/// **A page far from the window is read again too once the document has
/// changed**, also if the lines were set anew before that.
#[test]
fn a_new_text_size_does_not_bring_the_last_draft_back() {
    let (dir, path) = scratch("drafts", &fixture::long_prose_pdf());
    let mut reader = open(&path);
    reader.read_out();
    jump(&mut reader, "9");
    let said = |reader: &Reader| {
        reader
            .attribute_all("[data-page='9'] .says", "aria-label")
            .join(" ")
    };
    assert!(said(&reader).contains("has some words"));
    reader.press("Home");
    reader.settle();
    std::fs::copy(fixture::long_prose_edited_pdf(), &path).unwrap();
    reader.document_changed(&path);
    reader.settle();
    reader.click(".chip.fit");
    reader.click_nth(".menu.text-view .step-up", 1);
    reader.press("Escape");
    jump(&mut reader, "9");
    let said = said(&reader);
    assert!(said.contains("was written again"), "{said}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The figures are cut from the page as large as it is now.
#[test]
fn a_figure_is_cut_from_the_page_as_large_as_it_is_now() {
    let (dir, path) = scratch("larger", &fixture::scanned_pdf());
    let mut reader = open(&path);
    // As long in the file, so that nothing in it moves.
    let mut file = std::fs::read(&path).unwrap();
    let (was, now) = (b"/MediaBox [0 0 612 792]", b"/MediaBox [0 0 700 990]");
    let places: Vec<usize> = (0..file.len() - was.len())
        .filter(|&at| file[at..].starts_with(was))
        .collect();
    assert!(!places.is_empty());
    for at in places {
        file[at..at + now.len()].copy_from_slice(now);
    }
    std::fs::write(&path, file).unwrap();
    reader.document_changed(&path);
    reader.settle();
    let mut fresh = open(&path);
    let (x, y, width, height) = fresh.box_of(".cut").expect("a figure");
    let (changed, fresh) = (reader.screenshot(), fresh.screenshot());
    let mut other = 0;
    for down in (y as u32 + 5..(y + height).min(700.0) as u32).step_by(3) {
        for along in (x as u32 + 5..(x + width) as u32 - 5).step_by(3) {
            other += usize::from(changed.at(along, down) != fresh.at(along, down));
        }
    }
    assert_eq!(other, 0, "it is as it is in a window that opens on it");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A window that opens on text has no pages to fit yet, and fits the two
/// that Settings puts side by side once it shows them.
#[test]
fn two_pages_are_fitted_when_the_text_is_left() {
    let (dir, path) = scratch("pair", &Reader::book());
    let options = |settings| Options {
        config: dir.join("config"),
        settings,
        ..Options::with_letter_keys()
    };
    {
        let mut reader = Reader::open_with(
            &path,
            options(vec![
                ("fit_mode".into(), "actual".into()),
                ("zoom".into(), 1.75.into()),
            ]),
        );
        reader.press("s");
        assert_eq!(reader.state().zoom, "Fit width");
        switch(&mut reader);
        reader.flush();
    }
    let mut again = Reader::open_with(&path, options(Vec::new()));
    assert!(as_text(&again));
    switch(&mut again);
    assert_eq!(again.state().zoom, "Fit width");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The page read is long and the one before it short, so that a place on the
/// one is no place on the other.
#[test]
fn a_page_edit_keeps_the_line_at_the_top_of_the_text() {
    let (dir, path) = scratch("edit", &uneven_pdf(6, |page| page > 3));
    let mut reader = open(&path);
    jump(&mut reader, "4");
    reader.wheel(450.0);
    reader.settle();
    let top = |reader: &Reader, page: &str| {
        let page = reader.box_of(&format!("[data-page='{page}']"));
        page.expect("the page").1
    };
    let was = top(&reader, "4");
    reader.click(".chip.title");
    reader.click("[data-item=arrange]");
    reader.settle();
    reader.click(".sheet[data-sheet='2'] .sheet-picture");
    reader.click("[data-item=remove-pages]");
    reader.click("[data-item=save-into]");
    reader.settle();
    assert_eq!(render::open(&path).expect("open").pages(), 5);
    let now = top(&reader, "3");
    assert!((now - was).abs() < 40.0, "{now} and not {was}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// **Two pages across, chosen while the document is reflowed, are both on
/// the screen** once the pages are back, as they are when it is chosen on
/// the pages. A zoom that shows both stays.
#[test]
fn a_spread_chosen_in_reflow_is_fitted_when_the_pages_are_back() {
    for (zoom, fits) in [(1.5, false), (0.5, true)] {
        let mut reader = Reader::open_with(
            &fixture::prose_pdf(),
            Options {
                settings: vec![
                    ("fit_mode".into(), "actual".into()),
                    ("zoom".into(), zoom.into()),
                ],
                ..Default::default()
            },
        );
        let before = reader.box_of(".page").unwrap();
        switch(&mut reader);
        reader.click(".chip.settings");
        let rows = reader.text_all(".menu.settings .menu-item");
        let two = rows.iter().position(|row| row.contains("Two pages across"));
        reader.click_nth(".menu.settings .menu-item", two.expect("the row"));
        switch(&mut reader);
        let (left, _, wide, _) = reader.box_of(".page").unwrap();
        assert!(left >= 0.0, "the first page begins at {left}");
        assert!(left + 2.0 * wide <= reader.window().0 as f32);
        assert_eq!(
            wide == before.2,
            fits,
            "{wide} wide, and {} before",
            before.2
        );
    }
}

/// **Whether a document is read as text is remembered on its own**, also
/// while the place in it is not.
#[test]
fn the_view_is_remembered_without_the_place() {
    let (dir, path) = scratch("view-alone", &fixture::long_prose_pdf());
    let options = |kept: bool| Options {
        config: dir.join("config"),
        settings: vec![("remember_position".into(), kept.into())],
        ..Default::default()
    };
    // Left as text halfway down page 1, with the place kept.
    {
        let mut reader = Reader::open_with(&path, options(true));
        switch(&mut reader);
        reader.wheel(250.0);
        reader.settle();
        reader.flush();
    }
    let kept = || {
        let library = std::fs::read_to_string(dir.join("config/library.toml")).unwrap();
        let line = |key: &str| {
            let mut lines = library.lines();
            lines.find(|line| line.starts_with(key)).map(str::to_string)
        };
        (line("page = "), line("offset = "))
    };
    let place = kept();
    for shown in [false, true] {
        let mut reader = Reader::open_with(&path, options(false));
        assert_eq!(as_text(&reader), !shown);
        switch(&mut reader);
        reader.wheel(700.0);
        reader.settle();
        reader.flush();
        drop(reader);
        let reader = Reader::open_with(&path, options(false));
        assert_eq!(as_text(&reader), shown);
        assert_eq!(reader.state().scroll, 0.0, "it opens at its start");
        assert_eq!(kept(), place, "the place is left as it was");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// **A click that puts a menu away does nothing else**: it does not go to
/// the page of a picture under it.
#[test]
fn a_click_that_closes_a_menu_stays_in_the_text() {
    let mut reader = open(&fixture::scanned_pdf());
    reader.click(".chip.fit");
    assert!(reader.harness.query(".menu.view").is_some());
    let (x, y) = middle(&reader, ".cut");
    reader.click_at(x, y);
    reader.settle();
    assert!(reader.harness.query(".menu.view").is_none());
    assert!(as_text(&reader));
}

/// **A mark on a figure opens in the text view as it does on the page**,
/// and the click that opens it does not go to the page.
#[test]
fn a_mark_on_a_figure_is_opened_in_the_text() {
    let (dir, path) = scratch("marked-figure", &fixture::scanned_pdf());
    let mut reader = Reader::open(&path);
    // The left half of the scan.
    reader.box_page(1, (0.02, 0.02), (0.5, 0.6));
    reader.click(".markup-swatch");
    reader.settle();
    switch(&mut reader);
    let (left, top, wide, tall) = reader.box_of(".cut").expect("a figure");
    reader.click_at(left + wide * 0.2, top + tall * 0.5);
    reader.settle();
    assert!(as_text(&reader));
    assert!(reader.harness.query(".mark-popover").is_some());
    reader.press("Escape");
    // Beside the mark, a click goes to the page as before.
    reader.click_at(left + wide * 0.9, top + tall * 0.5);
    reader.settle();
    assert!(!as_text(&reader));
    let _ = std::fs::remove_dir_all(&dir);
}

/// **After a new draft, a place is found on the lines it has now**, also on
/// a page out of sight, which the last draft had set in other lines.
#[test]
fn a_match_after_a_new_draft_is_where_the_draft_has_it() {
    let line = |y: usize, said: &str| format!("BT /F1 9 Tf 72 {y} Td ({said}) Tj ET\n");
    let draft = |name: &str, long: bool| {
        let page = |at: usize| {
            let mut page = String::new();
            // Tall enough that page 9 is not read again from page 1.
            for y in 0..if long || at != 8 { 50 } else { 2 } {
                let said = "a line of the paragraph above it, which one draft has and one has not";
                page += &line(720 - 11 * y, said);
            }
            page + &line(
                100,
                if at == 8 {
                    "The needle is here."
                } else {
                    "And an end."
                },
            )
        };
        let pages: Vec<String> = (0..16).map(page).collect();
        fixture::drawn_pdf(name, &pages.iter().map(String::as_str).collect::<Vec<_>>())
    };
    let (dir, path) = scratch("draft-lines", &draft("reflow-short", false));
    let mut reader = open(&path);
    jump(&mut reader, "9");
    reader.press("Home");
    reader.settle();
    std::fs::copy(draft("reflow-long", true), &path).unwrap();
    reader.document_changed(&path);
    reader.settle();
    reader.press_chord("mod+f");
    reader.type_text("needle");
    reader.scan_out();
    reader.settle();
    let (_, top, _, _) = reader.box_of(".hit").expect("the match is on the screen");
    let (_, tall) = reader.window();
    assert!(top > 0.0 && f64::from(top) < tall, "at {top} of {tall}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// **A match in a part of the page that Reflow leaves out is said to be
/// only on the page**, or Find would name a match that is nowhere to be seen.
#[test]
fn a_match_in_a_running_head_is_said_to_be_on_the_page() {
    let page = |at: usize| {
        let mut page = "BT /F1 9 Tf 250 760 Td (Quarterly Review) Tj ET\n".to_string();
        for y in 0..12 {
            let said = format!("line {y} of page {at}, which is about something else on each page");
            page += &format!("BT /F1 11 Tf 72 {} Td ({said}) Tj ET\n", 700 - 14 * y);
        }
        page + if at == 2 {
            "BT /F1 11 Tf 72 400 Td (A quarterly paper.) Tj ET\n"
        } else {
            ""
        }
    };
    let pages: Vec<String> = (0..5).map(page).collect();
    let path = fixture::drawn_pdf(
        "running-head",
        &pages.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    let mut reader = open(&path);
    reader.press_chord("mod+f");
    reader.type_text("quarterly");
    reader.scan_out();
    reader.settle();
    let said = "This match is only on the page, in a part that Reflow leaves out.";
    assert_eq!(reader.state().find.as_deref(), Some("1 of 6"));
    assert_eq!(reader.state().notice, said);
    // Page 3 has one in its text as well, after the one in its running head.
    let told: Vec<bool> = (0..5)
        .map(|_| {
            reader.press("Enter");
            reader.settle();
            reader.state().notice == said
        })
        .collect();
    assert_eq!(told, [true, true, false, true, true]);
}

/// **Italics lean to the right in a font that has none**, as the harness's
/// own is one.
#[test]
fn italics_lean_to_the_right() {
    let path = fixture::drawn_pdf(
        "italic",
        &["BT /F3 12 Tf 72 700 Td (lily will fill it.) Tj ET"],
    );
    let settings = vec![("text_size".into(), 40.0.into())];
    let mut reader = Reader::open_with(
        &path,
        Options {
            settings,
            ..Options::default()
        },
    );
    switch(&mut reader);
    let (left, top, _, _) = reader.box_of(".page").expect("a page");
    let shot = reader.screenshot();
    // The first "l", which is one straight stroke.
    let begins = |from: f32, to: f32| {
        let (x, y) = (left as u32 - 12, |down: f32| (top + down) as u32);
        shot.leftmost_ink((x, y(from), x + 40, y(to)))
            .expect("the letter")
    };
    let (head, foot) = (begins(16.0, 20.0), begins(36.0, 40.0));
    assert!(head > foot + 2, "its head is at {head}, its foot at {foot}");
}
