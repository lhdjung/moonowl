//! Every page of some PDFs as `blocks.rs` takes it apart, one block a line,
//! to see what a change there does to real papers:
//!
//! ```text
//! export MOONOWL_PDFIUM=$PWD/pdfium/lib
//! cargo run --release -p moonowl-core --example blocks -- PAPERS > before.txt
//! cargo run --release -p moonowl-core --example blocks -- PAPERS > after.txt
//! diff before.txt after.txt
//! ```
//!
//! PAPERS is a folder or a few files. A line that begins with "LEFT OUT" has
//! words of the page that are in no block and no picture. Those should be
//! running heads, page numbers and stamps in the margin, and nothing else.

use moonowl_core::{blocks, render};

fn main() {
    let mut files: Vec<std::path::PathBuf> = Vec::new();
    for named in std::env::args().skip(1) {
        match std::fs::read_dir(&named) {
            Ok(folder) => files.extend(folder.flatten().map(|entry| entry.path())),
            Err(_) => files.push(named.into()),
        }
    }
    files.retain(|file| file.extension().is_some_and(|kind| kind == "pdf"));
    files.sort();
    assert!(!files.is_empty(), "usage: blocks FOLDER, or blocks FILE...");
    for file in files {
        println!("\n==== {}", file.display());
        let document = match render::open(&file.to_string_lossy()) {
            Ok(document) => document,
            Err(why) => {
                println!("{why}");
                continue;
            }
        };
        for index in 0..document.pages() {
            println!("-- page {}", index + 1);
            let Some(page) = blocks::read(document.as_ref(), index) else {
                println!("could not be read");
                continue;
            };
            let mut held = vec![false; page.text.chars.len()];
            for block in &page.blocks {
                for &(from, to) in &block.runs {
                    held[from..to].fill(true);
                }
                let area = block.area;
                match block.kind {
                    blocks::Kind::Picture => println!(
                        "picture {:.0} by {:.0} at {:.0}, {:.0}",
                        area.width, area.height, area.left, area.top
                    ),
                    kind => println!("{} {}", kind.name(), block.text()),
                }
            }
            // The lines left out: characters that follow each other in the
            // file, with the spaces between them.
            let mut left_out = String::new();
            for (at, &c) in page.text.chars.iter().enumerate() {
                match c.is_whitespace() || held[at] || page.text.boxes[at].width <= 0.0 {
                    true if left_out.ends_with(' ') || left_out.is_empty() => {}
                    true => left_out.push(' '),
                    false => left_out.push(c),
                }
            }
            if !left_out.trim().is_empty() {
                println!("LEFT OUT {}", left_out.trim());
            }
        }
    }
}
