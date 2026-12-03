//! A picture put on a page, with a description for screen readers, and a
//! signature from a picture.

use moonowl::harness::{Options, Reader};
use moonowl::render;
use moonowl::sign;

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("moonowl-picture-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory to write in");
    dir
}

/// A copy of the prose fixture, and a picture beside it: 200 by 100 pixels,
/// white, with a black block in its middle.
fn document_and_picture(name: &str, format: image::ImageFormat) -> (String, String) {
    let dir = scratch(name);
    let pdf = dir.join("prose.pdf");
    std::fs::copy(moonowl::fixture::prose_pdf(), &pdf).expect("a copy of the fixture");
    let picture = image::RgbImage::from_fn(200, 100, |x, y| {
        if (60..140).contains(&x) && (30..70).contains(&y) {
            image::Rgb([0, 0, 0])
        } else {
            image::Rgb([255, 255, 255])
        }
    });
    let extension = format.extensions_str()[0];
    let file = dir.join(format!("block.{extension}"));
    picture.save_with_format(&file, format).expect("a picture");
    (
        pdf.to_string_lossy().into_owned(),
        file.to_string_lossy().into_owned(),
    )
}

/// The page drawn at one pixel a point, blue, green, red and alpha.
fn drawn(path: &str) -> (Vec<u8>, usize) {
    let document = render::open(path).expect("opens");
    let size = document.size_of(0);
    let (wide, high) = (size.width as u32, size.height as u32);
    let pixels = document
        .render_owned(0, wide, high, moonowl::layout::View::WHOLE)
        .expect("drawn");
    (pixels.bgra.to_vec(), wide as usize)
}

fn dark_at(page: &(Vec<u8>, usize), x: f64, y: f64) -> bool {
    let at = (y as usize * page.1 + x as usize) * 4;
    page.0[at..at + 3].iter().all(|&channel| channel < 60)
}

/// How many dark pixels there are in an area of the page, in points.
fn dark_in(
    page: &(Vec<u8>, usize),
    across: std::ops::Range<u32>,
    down: std::ops::Range<u32>,
) -> usize {
    across
        .flat_map(|x| down.clone().map(move |y| (x, y)))
        .filter(|&(x, y)| dark_at(page, x.into(), y.into()))
        .count()
}

#[test]
fn a_picture_goes_on_the_page_at_its_own_size_with_its_description() {
    for format in [image::ImageFormat::Png, image::ImageFormat::Jpeg] {
        let (pdf, file) = document_and_picture(&format!("{format:?}"), format);
        sign::place_picture(
            &pdf,
            1,
            (100.0, 300.0),
            (1000.0, 1000.0),
            0,
            &file,
            "A black block",
            false,
        )
        .expect("placed");

        let placed = render::open(&pdf).expect("reopens").signatures();
        assert_eq!(placed.len(), 1, "{format:?}");
        assert_eq!(placed[0].kind, sign::Written::Picture);
        assert_eq!(placed[0].by, "A black block", "the description is kept");
        // 200 by 100 pixels at three quarters of a point each.
        let at = placed[0].at;
        assert!(
            (at.left - 100.0).abs() < 1.0 && (at.top - 300.0).abs() < 1.0,
            "{at:?}"
        );
        assert!(
            (at.width - 150.0).abs() < 1.0 && (at.height - 75.0).abs() < 1.0,
            "{at:?}"
        );
        // The block is drawn in the middle of it, and the paper around it
        // is the picture's white.
        let page = drawn(&pdf);
        assert!(dark_at(&page, 175.0, 337.0), "{format:?}");
        assert!(!dark_at(&page, 105.0, 305.0), "{format:?}");

        moonowl::markup::remove(&pdf, 1, placed[0].index).expect("taken off");
        assert!(render::open(&pdf).expect("reopens").signatures().is_empty());
    }
}

/// A picture larger than the room it is given is made smaller, keeping its
/// shape, and a signature's is multiplied into the page: the text under
/// its white paper shows.
#[test]
fn a_large_picture_fits_and_a_signature_multiplies() {
    let (pdf, file) = document_and_picture("fits", image::ImageFormat::Png);
    // The text under the left of the picture, beside its black block.
    let text = |page: &_| dark_in(page, 60..78, 60..90);
    let before = text(&drawn(&pdf));
    assert!(before > 0, "the fixture has text there");
    sign::place_picture(&pdf, 1, (60.0, 60.0), (60.0, 60.0), 0, &file, "", true).expect("placed");
    let placed = render::open(&pdf).expect("reopens").signatures();
    let at = placed[0].at;
    assert!(
        (at.width - 60.0).abs() < 1.0 && (at.height - 30.0).abs() < 1.0,
        "{at:?}"
    );
    let page = drawn(&pdf);
    assert_eq!(text(&page), before);
    assert!(dark_at(&page, 90.0, 75.0), "the block is drawn");
}

/// "Add a picture here…" asks for the picture, then for its description,
/// and Place puts both on the page. ⌘Z takes it off.
#[test]
fn add_a_picture_here_asks_for_a_description() {
    let (pdf, file) = document_and_picture("menu", image::ImageFormat::Png);
    let mut reader = Reader::open_with(
        &pdf,
        Options {
            chooses: vec![vec![file]],
            ..Options::default()
        },
    );
    reader.right_click_on_page(1, (0.3, 0.5));
    reader.click(".menu.context [data-item='add-picture']");
    reader.settle();
    assert!(
        render::open(&pdf).expect("opens").signatures().is_empty(),
        "nothing is placed before it is described"
    );
    assert!(reader.harness.query(".note-card.editing").is_some());
    reader.type_text("A black block");
    reader.click(".note-card-done");
    reader.settle();

    let placed = render::open(&pdf).expect("reopens").signatures();
    assert_eq!(placed.len(), 1, "{}", reader.state().notice);
    assert_eq!(placed[0].by, "A black block");
    assert!(reader.harness.query(".note-card.editing").is_none());

    reader.press_chord("mod+z");
    assert!(render::open(&pdf).expect("reopens").signatures().is_empty());
}

/// "Use a picture…" in the Sign window places a picture of a signature
/// where "Sign here…" was chosen.
#[test]
fn a_signature_can_be_a_picture() {
    let (pdf, file) = document_and_picture("sign", image::ImageFormat::Jpeg);
    let mut reader = Reader::open_with(
        &pdf,
        Options {
            chooses: vec![vec![file]],
            ..Options::default()
        },
    );
    reader.right_click_on_page(1, (0.3, 0.5));
    reader.click(".menu.context [data-item='sign']");
    reader.click(".sign-picture");
    reader.settle();

    let placed = render::open(&pdf).expect("reopens").signatures();
    assert_eq!(placed.len(), 1, "{}", reader.state().notice);
    assert_eq!(placed[0].kind, sign::Written::Picture);
    // The middle of its left edge is where the page was clicked.
    let size = render::open(&pdf).expect("reopens").size_of(0);
    let (x, y) = (size.width * 0.3, size.height * 0.5);
    let at = placed[0].at;
    assert!(
        (at.left - x).abs() < 2.0 && (at.top + at.height / 2.0 - y).abs() < 2.0,
        "{at:?} is not at ({x}, {y})"
    );
    assert_eq!(reader.state().notice, "Signed on page 1.");
    assert!(String::from_utf8_lossy(&std::fs::read(&pdf).unwrap()).contains("/Multiply"));
}

/// Escape in the description's card, or the window going, puts the picture
/// away without placing it.
#[test]
fn escape_or_closing_places_no_picture() {
    let (pdf, file) = document_and_picture("unplaced", image::ImageFormat::Png);
    let mut reader = Reader::open_with(
        &pdf,
        Options {
            chooses: vec![vec![file.clone()], vec![file]],
            ..Options::default()
        },
    );
    for close in [false, true] {
        reader.right_click_on_page(1, (0.3, 0.5));
        reader.click(".menu.context [data-item='add-picture']");
        reader.settle();
        reader.type_text("A black block");
        match close {
            false => reader.press("Escape"),
            true => reader.close_asked(false),
        }
        reader.settle();
        assert!(reader.harness.query(".note-card.editing").is_none());
        assert!(
            render::open(&pdf).expect("opens").signatures().is_empty(),
            "{close}"
        );
    }
    assert_eq!(reader.asks(), [moonowl::app::Ask::Close]);
}

/// A picture placed near a corner is moved onto the page, here a page the
/// file turns a quarter (`/Rotate 90`) and crops, and is upright on it.
#[test]
fn a_picture_stays_on_a_turned_page_and_upright() {
    let (pdf, file) = document_and_picture("turned", image::ImageFormat::Png);
    std::fs::copy(moonowl::fixture::turned_pdf(90), &pdf).expect("a copy of the fixture");
    // A mark in the picture's top left corner, so that a picture turned
    // over or mirrored is told from one upright.
    let mut picture = image::open(&file).expect("reads").to_rgb8();
    for (x, y) in (0..40).flat_map(|x| (0..20).map(move |y| (x, y))) {
        picture.put_pixel(x, y, image::Rgb([0, 0, 0]));
    }
    picture.save(&file).expect("a picture");
    let size = render::open(&pdf).expect("opens").size_of(0);
    sign::place_picture(
        &pdf,
        1,
        (size.width - 10.0, size.height - 10.0),
        (1000.0, 1000.0),
        0,
        &file,
        "",
        false,
    )
    .expect("placed");
    let at = render::open(&pdf).expect("reopens").signatures()[0].at;
    assert!(
        (at.left - (size.width - 150.0)).abs() < 1.0
            && (at.top - (size.height - 75.0)).abs() < 1.0
            && (at.width - 150.0).abs() < 1.0
            && (at.height - 75.0).abs() < 1.0,
        "{at:?} on {size:?}"
    );
    // The block, 60 by 30 points, is wider than it is tall.
    let page = drawn(&pdf);
    let (x, y) = (at.left + 75.0, at.top + 37.5);
    assert!(dark_at(&page, x - 25.0, y) && dark_at(&page, x + 25.0, y));
    assert!(!dark_at(&page, x, y - 25.0) && !dark_at(&page, x, y + 25.0));
    let (right, bottom) = (at.left + at.width, at.top + at.height);
    assert!(
        dark_at(&page, at.left + 10.0, at.top + 5.0),
        "the mark is top left"
    );
    assert!(!dark_at(&page, right - 10.0, at.top + 5.0), "not mirrored");
    assert!(
        !dark_at(&page, at.left + 10.0, bottom - 5.0),
        "not upside down"
    );
}

/// With the view turned a quarter, a picture is at most two fifths of the
/// page as the reader sees it: wide along the page's height.
#[test]
fn a_picture_fits_the_page_as_it_is_turned() {
    let (pdf, _) = document_and_picture("turned-view", image::ImageFormat::Png);
    let wide = scratch("turned-view").join("wide.png");
    image::RgbImage::from_pixel(1000, 200, image::Rgb([0, 0, 0]))
        .save(&wide)
        .expect("a picture");
    let mut reader = Reader::open_with(
        &pdf,
        Options {
            chooses: vec![vec![wide.to_string_lossy().into_owned()]],
            ..Options::default()
        },
    );
    reader.click(".chip.rotate-right");
    reader.right_click_on_page(1, (0.3, 0.3));
    reader.click(".menu.context [data-item='add-picture']");
    reader.settle();
    reader.click(".note-card-done");
    reader.settle();
    let placed = render::open(&pdf).expect("reopens").signatures();
    assert_eq!(placed.len(), 1, "{}", reader.state().notice);
    // Across the reader's view is down the page: 40% of 792 points.
    let at = placed[0].at;
    assert!((at.height - 792.0 * 0.4).abs() < 1.0, "{at:?}");
}

/// Where a picture is transparent, the page under it shows.
#[test]
fn the_page_shows_through_a_transparent_picture() {
    let (pdf, _) = document_and_picture("transparent", image::ImageFormat::Png);
    let file = scratch("transparent").join("clear.png");
    image::RgbaImage::from_fn(200, 100, |x, y| {
        if (60..140).contains(&x) && (30..70).contains(&y) {
            image::Rgba([0, 0, 0, 255])
        } else {
            image::Rgba([255, 255, 255, 0])
        }
    })
    .save(&file)
    .expect("a picture");
    // The dark pixels of the text left of where the block goes.
    let text = |page: &_| dark_in(page, 60..105, 60..135);
    let before = text(&drawn(&pdf));
    assert!(before > 0, "the fixture has text there");
    sign::place_picture(
        &pdf,
        1,
        (60.0, 60.0),
        (1000.0, 1000.0),
        0,
        &file.to_string_lossy(),
        "",
        false,
    )
    .expect("placed");
    let page = drawn(&pdf);
    assert_eq!(text(&page), before);
    assert!(dark_at(&page, 135.0, 97.0), "the block is drawn");
}

/// The pictures written into the file, as their width, height and filter.
fn pictures_in(path: &str) -> Vec<(i64, i64, String)> {
    use lopdf::Object;
    let file = lopdf::Document::load(path).expect("lopdf reads it");
    (file.objects.values())
        .filter_map(|object| object.as_stream().ok())
        .filter(|stream| {
            stream.dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Image")
        })
        .map(|stream| {
            let number = |key: &[u8]| stream.dict.get(key).and_then(Object::as_i64).unwrap();
            let filter = (stream.dict.get(b"Filter").and_then(Object::as_name))
                .map(|name| String::from_utf8_lossy(name).into_owned())
                .unwrap_or_default();
            (number(b"Width"), number(b"Height"), filter)
        })
        .collect()
}

/// A picture placed far smaller than its pixels is written with 300 to the
/// inch, and a JPEG stays a JPEG; one placed as large as it is goes in as
/// its file has it.
#[test]
fn a_picture_keeps_only_the_pixels_it_needs() {
    let (pdf, file) = document_and_picture("pixels", image::ImageFormat::Jpeg);
    sign::place_picture(
        &pdf,
        1,
        (100.0, 300.0),
        (1000.0, 1000.0),
        0,
        &file,
        "",
        false,
    )
    .expect("placed");
    let jpeg = std::fs::read(&file).unwrap();
    let written = std::fs::read(&pdf).unwrap();
    assert!(
        written.windows(jpeg.len()).any(|window| window == jpeg),
        "a JPEG small enough goes in as it is"
    );

    let (pdf, _) = document_and_picture("pixels-large", image::ImageFormat::Jpeg);
    let photo = scratch("pixels-large").join("photo.jpg");
    image::RgbImage::from_fn(1600, 1200, |x, y| {
        image::Rgb([(x % 256) as u8, (y % 256) as u8, 90])
    })
    .save(&photo)
    .expect("a picture");
    sign::place_picture(
        &pdf,
        1,
        (100.0, 300.0),
        (72.0, 72.0),
        0,
        &photo.to_string_lossy(),
        "",
        false,
    )
    .expect("placed");
    // An inch wide at 300 to the inch.
    assert_eq!(pictures_in(&pdf), [(300, 225, "DCTDecode".to_string())]);
    let at = render::open(&pdf).expect("reopens").signatures()[0].at;
    assert!(
        (at.width - 72.0).abs() < 1.0 && (at.height - 54.0).abs() < 1.0,
        "{at:?}"
    );
}

/// A picture chosen for a place in a document that has changed since is
/// not placed: the place was a place in the document as it was.
#[test]
fn a_picture_for_a_document_that_changed_is_not_placed() {
    use moonowl::emit::{Choosing, Event, News};
    let (pdf, file) = document_and_picture("stale", image::ImageFormat::Png);
    let mut reader = Reader::open(&pdf);
    let stale = render::stamp_of(&file);
    for choosing in [
        Choosing::PlacePicture(1, (100.0, 100.0), stale),
        Choosing::SignaturePicture(stale),
    ] {
        reader.deliver(News {
            event: Event::Chosen(choosing, vec![file.clone()]),
            target: None,
        });
        assert!(reader.harness.query(".note-card.editing").is_none());
        assert!(
            reader.state().notice.contains("changed"),
            "{}",
            reader.state().notice
        );
    }
    assert!(render::open(&pdf).expect("opens").signatures().is_empty());
}

/// A picture of a signature shorter than a drawn hand still has the middle
/// of its left edge where the page was clicked, and on a view turned a
/// quarter it is upright as the reader sees it.
#[test]
fn a_small_signature_picture_is_centred_and_upright() {
    let (pdf, _) = document_and_picture("small-sign", image::ImageFormat::Png);
    let small = scratch("small-sign").join("small.png");
    // Black in its left third only, so that which way it runs shows.
    image::RgbImage::from_fn(60, 20, |x, _| match x < 20 {
        true => image::Rgb([0, 0, 0]),
        false => image::Rgb([255, 255, 255]),
    })
    .save(&small)
    .expect("a picture");
    let small = small.to_string_lossy().into_owned();
    let mut reader = Reader::open_with(
        &pdf,
        Options {
            chooses: vec![vec![small.clone()], vec![small]],
            ..Options::default()
        },
    );
    reader.right_click_on_page(1, (0.3, 0.5));
    reader.click(".menu.context [data-item='sign']");
    reader.click(".sign-picture");
    reader.settle();
    let placed = render::open(&pdf).expect("reopens").signatures();
    assert_eq!(placed.len(), 1, "{}", reader.state().notice);
    let size = render::open(&pdf).expect("reopens").size_of(0);
    let (x, y) = (size.width * 0.3, size.height * 0.5);
    let at = placed[0].at;
    assert!(at.height < 20.0, "{at:?} is as small as the picture");
    assert!(
        (at.left - x).abs() < 2.0 && (at.top + at.height / 2.0 - y).abs() < 2.0,
        "{at:?} is not at ({x}, {y})"
    );
    let page = drawn(&pdf);
    let middle = at.top + at.height / 2.0;
    assert!(dark_at(&page, at.left + at.width / 6.0, middle), "{at:?}");
    assert!(!dark_at(&page, at.left + at.width * 5.0 / 6.0, middle));

    reader.click(".chip.rotate-right");
    reader.right_click_on_page(1, (0.5, 0.5));
    reader.click(".menu.context [data-item='sign']");
    reader.click(".sign-picture");
    reader.settle();
    let placed = render::open(&pdf).expect("reopens").signatures();
    assert_eq!(placed.len(), 2, "{}", reader.state().notice);
    let down = (placed.iter())
        .find(|placed| placed.at.height > placed.at.width * 2.0)
        .unwrap_or_else(|| panic!("{placed:?}: the second runs down the page"))
        .at;
    // The view is turned right, so the reader's left is the page's foot:
    // the picture begins at the bottom and runs up the page.
    let page = drawn(&pdf);
    let middle = down.left + down.width / 2.0;
    assert!(
        dark_at(&page, middle, down.top + down.height * 5.0 / 6.0),
        "{down:?}"
    );
    assert!(
        !dark_at(&page, middle, down.top + down.height / 6.0),
        "{down:?}"
    );
}

/// A picture too large to be made smaller here: a JPEG goes in as it is,
/// and a PNG, which would have to be decoded whole again, is refused.
#[test]
fn a_picture_too_large_to_make_smaller() {
    let dir = scratch("too-large");
    let (jpeg, png) = (dir.join("large.jpg"), dir.join("large.png"));
    let large = image::RgbImage::from_pixel(2400, 1200, image::Rgb([90, 90, 90]));
    large.save(&jpeg).expect("a JPEG");
    large.save(&png).expect("a PNG");
    let as_pdf =
        |path: &std::path::Path| moonowl::arrange::picture_as_pdf(path.to_str().unwrap(), 100);
    assert!(as_pdf(&jpeg).is_ok());
    let refused = as_pdf(&png).expect_err("refused");
    assert!(refused.contains("too large"), "{refused}");
}
