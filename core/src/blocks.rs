//! A page taken apart into headings, paragraphs, notes and pictures, in the
//! order they are read in, for the text view, for reading aloud and for the
//! command line.
//!
//! **What this is not sure of is a picture.** A PDF does not say what a
//! paragraph is, so this works it out and will sometimes be wrong. Three
//! things turn a part of the page into a [`Kind::Picture`] of that part: ink
//! that no character on the page explains, which is a figure, a rule or the
//! bar of a fraction; characters the font does not name; and text set in a
//! table's cells or as displayed mathematics. Little of the page is left out:
//! its running head, its page number, the numbers of numbered lines, type set
//! sideways in its margin, text that the page does not show, and the pieces that
//! the lines leave of a photo behind them.
//!
//! Every letter keeps the place in [`PageText`] it came from, so that
//! whatever is done to the text is done to the page.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use crate::render::{Cell, PageSource, PageText, Rect, Set};
use crate::select::blank;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// With its level: 1 for the largest type on the page, or else 2.
    Heading(u8),
    Text,
    /// The words under or over a figure or a table.
    Caption,
    /// A footnote.
    Note,
    /// A part of the page to be shown as it is printed.
    Picture,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Heading(_) => "heading",
            Kind::Text => "text",
            Kind::Caption => "caption",
            Kind::Note => "note",
            Kind::Picture => "picture",
        }
    }
}

/// One letter of a block.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Letter {
    pub c: char,
    /// Its character in the page's [`PageText`]. A space put in for a line's
    /// end has the one before it, and the letters of a ligature share theirs.
    pub at: u32,
    /// [`Set`]'s flags, and [`RAISED`] or [`LOWERED`].
    pub look: u8,
}

/// A letter's look: set above the line, as an exponent is, or below it.
/// These take the place of flags of [`Set`] that no letter shown has.
pub const RAISED: u8 = Set::UNSURE;
pub const LOWERED: u8 = Set::TURNED;

/// The letter that stands for a small picture inside a line: a symbol the
/// font does not name, or a fraction.
pub const PRINTED: char = '\u{fffc}';

/// A part of a line that is shown as it is printed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Printed {
    pub area: Rect,
    /// How far down the page the baseline of its line is.
    pub base: f64,
    /// The type size of its line, in points.
    pub size: f64,
}

/// A page taken apart. See [`read`].
#[derive(Clone, Debug, Default)]
pub struct Page {
    pub text: PageText,
    /// How each of its characters is set.
    pub set: Vec<Set>,
    pub blocks: Vec<Block>,
    /// The size of the type most of the page is set in, in points.
    pub body: f64,
}

/// A sentence, or a heading or the like that is not one, as [`Page::sentences`]
/// finds it.
#[derive(Clone, Debug, PartialEq)]
pub struct Sentence {
    /// Each letter with its character on the page.
    letters: Vec<(char, usize)>,
}

impl Sentence {
    pub fn words(&self) -> String {
        self.letters.iter().map(|letter| letter.0).collect()
    }

    /// The characters it holds, as ranges of the page's own.
    pub fn runs(&self) -> Vec<(usize, usize)> {
        let mut out: Vec<(usize, usize)> = Vec::new();
        for &(_, at) in &self.letters {
            match out.last_mut() {
                // A line's end is two characters that no letter stands for.
                Some(last) if (last.0..=last.1 + 3).contains(&at) => last.1 = last.1.max(at + 1),
                _ => out.push((at, at + 1)),
            }
        }
        out
    }

    /// The sentence from character `at` of the page on, if it holds it.
    pub fn from(&self, at: usize) -> Option<Sentence> {
        let from = self.letters.iter().position(|letter| letter.1 == at)?;
        Some(Sentence {
            letters: self.letters[from..].to_vec(),
        })
    }

    /// Its first character on the page.
    pub fn begins(&self) -> usize {
        self.letters[0].1
    }
}

impl Page {
    /// A block with some of its letters shown as they are printed, for a font
    /// that does not have them. `None` if none of `missing`, their places
    /// among the block's letters, is printed anywhere.
    pub fn shown_as_printed(&self, block: &Block, missing: &[usize]) -> Option<Block> {
        let mut out = block.clone();
        out.printed.clear();
        let mut printed = block.printed.iter();
        let mut changed = false;
        for (nth, letter) in out.letters.iter_mut().enumerate() {
            if letter.c == PRINTED {
                out.printed.extend(printed.next());
                continue;
            }
            let at = letter.at as usize;
            if !missing.contains(&nth) || self.text.boxes[at].height <= 0.0 {
                continue;
            }
            // The letter whose line it stands on, for an exponent.
            let line = (block.letters[..=nth].iter().rev())
                .find(|one| one.look & (RAISED | LOWERED) == 0 && !matches!(one.c, ' ' | PRINTED))
                .map_or(self.set[at], |one| self.set[one.at as usize]);
            out.printed.push(Printed {
                area: printed_at(&self.text, &self.set, at, self.set[at].size as f64).rect(),
                base: line.base as f64,
                size: line.size as f64,
            });
            (letter.c, letter.look) = (PRINTED, 0);
            changed = true;
        }
        changed.then_some(out)
    }

    /// The page's sentences in the order they are read in. What is shown as a
    /// picture has none, unless the whole page is one: a scan's recognised
    /// text is read in the order it was written.
    pub fn sentences(&self) -> Vec<Sentence> {
        let mut out = Vec::new();
        let split = |letters: &[(char, usize)], out: &mut Vec<Sentence>| {
            let chars: Vec<char> = letters.iter().map(|letter| letter.0).collect();
            let blank = |at: &usize| !crate::select::blank(chars[*at]);
            let mut from = 0;
            while let Some(begins) = (from..chars.len()).find(blank) {
                let ends = (begins..chars.len())
                    .find_map(|at| crate::select::sentence_ends(&chars, at, chars.len()))
                    .unwrap_or(chars.len());
                let last = (begins..ends).rfind(blank).unwrap_or(begins);
                // A sentence with no letter and no digit is nothing to say.
                if chars[begins..=last].iter().any(|c| c.is_alphanumeric()) {
                    out.push(Sentence {
                        letters: letters[begins..=last].to_vec(),
                    });
                }
                from = ends;
            }
        };
        for block in &self.blocks {
            let mut letters: Vec<(char, usize)> = Vec::new();
            let mut last: Option<&Letter> = None;
            for letter in &block.letters {
                // An exponent touches its number, and the two would be said as
                // one: "235" for 2³⁵.
                let height = |letter: &Letter| letter.look & (RAISED | LOWERED);
                if let Some(last) = last.filter(|last| {
                    last.c.is_numeric() && letter.c.is_numeric() && height(last) != height(letter)
                }) {
                    letters.push((' ', last.at as usize));
                }
                last = Some(letter);
                letters.push(match letter.c {
                    // A symbol nobody can name is not said.
                    PRINTED => (' ', letter.at as usize),
                    c => (c, letter.at as usize),
                });
            }
            split(&letters, &mut out);
        }
        if out.is_empty() {
            for (from, to) in crate::select::paragraphs(&self.text) {
                let letters: Vec<(char, usize)> = (from..to)
                    .map(|at| match self.text.chars[at] {
                        c if crate::select::blank(c) => (' ', at),
                        c => (c, at),
                    })
                    .collect();
                split(&letters, &mut out);
            }
        }
        out
    }
}

/// A page's characters in the order its blocks are read in, which is not
/// always the order the file has them in, and without its running head and
/// page number. It is a [`PageText`] like any other, so what selects and
/// quotes words on a page does it here too.
#[derive(Debug, Default)]
pub struct InOrder {
    pub text: Rc<PageText>,
    /// The place of each character in the page's own [`PageText`]. A line end
    /// put in between two blocks has that of the character before it.
    pub at: Vec<u32>,
    /// Where each block of words is.
    paragraphs: Vec<(usize, usize)>,
}

impl InOrder {
    /// The paragraph a caret is in, as the text view shows it.
    pub fn paragraph(&self, caret: usize) -> Option<(usize, usize)> {
        (self.paragraphs.iter().copied()).find(|&(from, to)| (from..=to).contains(&caret))
    }

    /// From the first to the last of the characters that are at `at` on the
    /// page, as a range of these.
    pub fn around(&self, at: impl Iterator<Item = u32>) -> Option<(usize, usize)> {
        let wanted: HashSet<u32> = at.collect();
        let is = |here: &usize| wanted.contains(&self.at[*here]) && !blank(self.text.chars[*here]);
        let from = (0..self.at.len()).find(is)?;
        let last = (0..self.at.len()).rfind(is)?;
        Some((from, last + 1))
    }
}

impl Page {
    pub fn in_order(&self) -> InOrder {
        let mut text = PageText::default();
        let (mut places, mut paragraphs) = (Vec::new(), Vec::new());
        let mut put = |c: char, cell: Cell, at: usize| {
            text.chars.push(c);
            text.boxes.push(cell);
            places.push(at as u32);
            places.len()
        };
        let mut count = 0;
        let mut before: Option<usize> = None;
        for block in &self.blocks {
            let mut begins = None;
            for &(from, to) in &block.runs {
                if let Some(end) = before {
                    let between = end..from.max(end);
                    if from >= end && between.clone().all(|at| blank(self.text.chars[at])) {
                        for at in between {
                            count = put(self.text.chars[at], self.text.boxes[at], at);
                        }
                    } else {
                        // The hyphen of a word that goes on somewhere else.
                        if let Some(at) = breaks(&self.text, &[], end).filter(|&at| at == end) {
                            put(self.text.chars[at], self.text.boxes[at], at);
                        }
                        let (last, next) = (self.text.glyph(end - 1), self.text.glyph(from));
                        let middle = next.top + next.height / 2.0;
                        let level = begins.is_some()
                            && (last.top..=last.top + last.height).contains(&middle)
                            && next.left >= last.left;
                        for c in if level { " " } else { "\r\n" }.chars() {
                            count = put(c, Cell::default(), end - 1);
                        }
                    }
                }
                begins = begins.or(Some(count));
                for at in from..to {
                    count = put(self.text.chars[at], self.text.boxes[at], at);
                }
                before = Some(to);
            }
            if let Some(begins) = begins.filter(|_| block.kind != Kind::Picture) {
                paragraphs.push((begins, count));
            }
        }
        InOrder {
            text: Rc::new(text),
            at: places,
            paragraphs,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub kind: Kind,
    /// Where it is on the page, in the page's points.
    pub area: Rect,
    /// Its letters, and none for a picture.
    pub letters: Vec<Letter>,
    /// The parts of its lines that are shown as they are printed, one for
    /// each [`PRINTED`] among its letters, in order.
    pub printed: Vec<Printed>,
    /// The characters it holds, as ranges of the page's own: a picture's too,
    /// so that a word found in one can be shown.
    pub runs: Vec<(usize, usize)>,
    /// How many items of lists the item that it is, or belongs to, is inside of.
    pub depth: usize,
}

impl Block {
    pub fn text(&self) -> String {
        self.letters.iter().map(|letter| letter.c).collect()
    }
}

/// How many pixels a point the page is drawn at to look for ink.
const PROBE: f64 = 2.0;
/// How far from the page's own shade a pixel has to be to count as ink. Less
/// than that is the shade behind a box of text.
const FAINT: i32 = 28;

/// How thick a line drawn across the page is at most, in points.
const THIN: f64 = 2.7;

/// Page `index` taken apart, waiting its turn at the document
/// as [`PageSource::text_aside`] does. `None` when the document has been let
/// go of.
pub fn read(document: &dyn PageSource, index: usize) -> Option<Page> {
    let (text, set) = document.set_aside(index)?;
    let size = document.size_of(index);
    let (width, height) = (
        (size.width * PROBE).round().clamp(1.0, 4000.0) as u32,
        (size.height * PROBE).round().clamp(1.0, 4000.0) as u32,
    );
    let grey = document.grey_aside(index, width, height, None).ok()?;
    let near = (index.saturating_sub(2)..=index + 2)
        .filter(|&page| page != index && page < document.pages())
        .map(|page| Some((page, document.text_aside(page)?)))
        .collect::<Option<Vec<_>>>()?;
    let mut furniture = furniture(index, &text, &near, (size.width, size.height));
    // A renderer that cannot leave out the text is asked no more about it.
    let bare = document.bare_aside(index, width, height).ok();
    let ink = Ink {
        grey: &grey,
        bare: bare.as_deref().unwrap_or_default(),
        width: width as usize,
        height: height as usize,
        across: width as f64 / size.width.max(1.0),
        down: height as f64 / size.height.max(1.0),
    };
    let unseen = unseen(&text, &ink, || document.pictures_aside(index));
    unseen.into_iter().for_each(|at| furniture[at] = true);
    for at in line_numbers(&text, &set, &furniture, &near) {
        furniture[at] = true;
    }
    let mut added = document.added_to(index);
    if !added.is_empty() {
        let view = crate::layout::View::WHOLE;
        let drawn = document.render_aside(index, width, height, view).ok()?;
        added.retain_mut(|area| match put_on(&ink, &drawn.bgra, Area::of(*area)) {
            Some(shown) => {
                *area = shown.rect();
                true
            }
            None => false,
        });
    }
    let body = body_size(&set, &text);
    // The page before is asked which list it ends in.
    let before = (near.iter()).position(|(page, _)| page + 1 == index);
    let inside = before.map_or(Vec::new(), |nth| {
        let mut others = near.clone();
        let (page, last) = std::mem::replace(&mut others[nth], (index, text.clone()));
        let left_out = self::furniture(page, &last, &others, (size.width, size.height));
        unfinished(&last, &left_out, body)
    });
    let blocks = blocks(&text, &set, &furniture, &ink, &near, &added, inside);
    Some(Page {
        text,
        set,
        blocks,
        body,
    })
}

/// **The characters of the words that the page does not show**: text that is
/// not drawn, text in the colour of what is behind it, and text under a box.
/// Those over a picture, or over anything else that is drawn and is not of
/// one shade, are the words recognised on a scan, and are not among them.
/// Words are asked about and not letters, since recognised letters stand only
/// roughly where the scan has them.
fn unseen(text: &PageText, ink: &Ink, pictures: impl FnOnce() -> Vec<(Rect, f64)>) -> Vec<usize> {
    if ink.bare.len() < ink.width * ink.height {
        return Vec::new();
    }
    let drawn = |at: &usize| {
        let cell = text.boxes[*at];
        cell.width > 0.0 && cell.height > 0.0 && !text.chars[*at].is_whitespace()
    };
    let all: Vec<usize> = (0..text.chars.len()).collect();
    let mut hidden: Vec<(Vec<usize>, Area)> = Vec::new();
    for word in all.split(|at| !drawn(at)).filter(|word| !word.is_empty()) {
        // A line's end is not always a character.
        for word in word.chunk_by(|a, b| {
            let (a, b) = (text.glyph(*a), text.glyph(*b));
            b.top < a.top + a.height && a.top < b.top + b.height
        }) {
            let cells = word.iter().map(|&at| Area::of(text.glyph(at)));
            let Some(area) = cells.reduce(Area::with) else {
                continue;
            };
            let edge = |at: f64, per: f64, most: usize| (at * per).clamp(0.0, most as f64);
            let rows = edge(area.top, ink.down, ink.height).floor() as usize
                ..edge(area.bottom, ink.down, ink.height).ceil() as usize;
            let columns = edge(area.left, ink.across, ink.width).floor() as usize
                ..edge(area.right, ink.across, ink.width).ceil() as usize;
            let pixels = || {
                (rows.clone())
                    .flat_map(|row| columns.clone().map(move |column| row * ink.width + column))
            };
            // What the page's edge cuts off is not on it either.
            let shown = pixels().any(|at| ink.grey[at].abs_diff(ink.bare[at]) > 2);
            let shades = || pixels().map(|at| ink.bare[at] as i32);
            let drawn_on = shades().max().unwrap_or(0) - shades().min().unwrap_or(0) > FAINT;
            if !shown && !drawn_on {
                hidden.push((word.to_vec(), area));
            }
        }
    }
    if hidden.is_empty() {
        return Vec::new();
    }
    let pictures = pictures();
    hidden.retain(|(_, area)| !(pictures.iter()).any(|&(at, _)| area.meets(&Area::of(at))));
    hidden.into_iter().flat_map(|(word, _)| word).collect()
}

/// The part of the page a character is printed on, a little wider than it is
/// and as tall as a line of its type.
fn printed_at(text: &PageText, set: &[Set], at: usize, size: f64) -> Area {
    let (cell, base) = (text.glyph(at), set[at].base as f64);
    Area {
        left: cell.left - 0.3,
        right: cell.left + cell.width + 0.3,
        top: base - 0.9 * size,
        bottom: base + 0.3 * size,
    }
}

/// The part of `area` where the page as it is `drawn` with everything on it
/// is not like its own content in `ink`. A field with nothing in it has none.
fn put_on(ink: &Ink, drawn: &[u8], area: Area) -> Option<Area> {
    let drawn = drawn.as_chunks::<4>().0;
    let pixels = |from: f64, to: f64, per: f64, most: usize| {
        let at = |side: f64| (side * per).clamp(0.0, most as f64);
        at(from).floor() as usize..at(to).ceil() as usize
    };
    let mut found: Option<Area> = None;
    for y in pixels(area.top, area.bottom, ink.down, ink.height) {
        for x in pixels(area.left, area.right, ink.across, ink.width) {
            let at = y * ink.width + x;
            let (Some(own), Some(all)) = (ink.grey.get(at), drawn.get(at)) else {
                continue;
            };
            if (*own as i32 - crate::render::shade(all) as i32).abs() <= FAINT {
                continue;
            }
            let pixel = Area {
                left: x as f64 / ink.across,
                top: y as f64 / ink.down,
                right: (x + 1) as f64 / ink.across,
                bottom: (y + 1) as f64 / ink.down,
            };
            found = Some(found.map_or(pixel, |found| found.with(pixel)));
        }
    }
    found
}

/// A page's text with no place for the letters set sideways in its margin,
/// as a publisher's stamp of who downloaded it is. Each of them would count
/// as a line, or as a part of the line beside it, and the running head and
/// the page number would not be found among them.
fn without_stamp(text: &PageText, width: f64) -> PageText {
    let mut out = text.clone();
    let drawn: Vec<usize> = (0..text.chars.len())
        .filter(|&at| text.boxes[at].height > 0.0 && !text.chars[at].is_whitespace())
        .collect();
    // Each letter is over or under the one before it, and touches it.
    let stacked = |a: &usize, b: &usize| {
        let (a, b) = (text.glyph(*a), text.glyph(*b));
        let shared = (a.left + a.width).min(b.left + b.width) - a.left.max(b.left);
        let apart = (b.top - a.top - a.height).max(a.top - b.top - b.height);
        shared > 0.5 * a.width.min(b.width)
            && (a.top - b.top).abs() > 0.2 * a.height
            && apart < 0.6 * a.width.max(b.width)
    };
    for run in drawn.chunk_by(stacked).filter(|run| run.len() >= 12) {
        let cell = text.glyph(run[0]);
        if cell.left + cell.width < 0.1 * width || cell.left > 0.9 * width {
            run.iter().for_each(|&at| out.boxes[at] = Cell::default());
        }
    }
    out
}

/// The running heads and page numbers of page `index`, as
/// [`crate::arrange::furniture_of`] finds them, and a line at the head or the
/// foot of the page that counts along with one at the same height on the
/// pages `near` it: a section's title beside the page number is not the same
/// from page to page.
fn furniture(
    index: usize,
    text: &PageText,
    near: &[(usize, PageText)],
    (width, height): (f64, f64),
) -> Vec<bool> {
    use crate::arrange::{furniture_of, heading_height, lines};
    let lines = |text: &PageText| lines(&without_stamp(text, width));
    let here = lines(text);
    let around: Vec<_> = near
        .iter()
        .map(|(page, text)| (*page, lines(text)))
        .collect();
    let others: Vec<_> = around.iter().map(|(_, lines)| lines.as_slice()).collect();
    let heading = heading_height(&here, &others, height);
    let mut out = furniture_of(&here, text.chars.len(), &others, height, true);
    // "Table 1" at the head of a page is not its running head, though the next
    // page has "Table 2" there.
    for line in &here {
        let (Some(from), Some(to)) = (line.at.iter().min(), line.at.iter().max()) else {
            continue;
        };
        if names_a_figure(text, *from, to + 1) {
            line.at.iter().for_each(|&at| out[at] = false);
        }
    }
    // The number a line begins with and the one it ends with. "2.1" is a
    // section's.
    let numbers = |said: &str| -> [Option<i64>; 2] {
        let whole = |c: char| !c.is_ascii_digit() && c != '.';
        let first = said.split(whole).next();
        let last = said.rsplit(whole).next();
        [first, last].map(|number| number?.parse().ok())
    };
    let ends = |count: usize| [0, 1, count.wrapping_sub(2), count.wrapping_sub(1)];
    let numbered = (here.iter()).any(|line| line.page_number && line.at.iter().any(|&at| out[at]));
    let mut found: Vec<(usize, &crate::arrange::Line)> = Vec::new();
    for nth in ends(here.len()) {
        let Some(line) = here.get(nth) else { continue };
        // A page has its number in one place.
        if numbered && !line.page_number || line.exact.chars().count() >= 120 {
            continue;
        }
        let said = numbers(&line.exact);
        let counting = around.iter().filter(|(page, lines)| {
            let step = *page as i64 - index as i64;
            ends(lines.len())
                .iter()
                .filter_map(|&nth| lines.get(nth))
                .any(|other| {
                    let there = numbers(&other.exact);
                    (other.middle - line.middle).abs() <= 3.0
                        && said
                            .iter()
                            .flatten()
                            .any(|n| there.iter().flatten().any(|m| m - n == step))
                })
        });
        // Words with a number may be a footnote or an item whose number goes
        // up from a page to the next as well.
        let enough = if line.page_number {
            1
        } else {
            around.len().clamp(1, 2)
        };
        let counting = counting.count();
        if counting >= enough {
            found.push((counting, line));
        }
    }
    // Of those that count along, the page's number is the one that does so on
    // the most pages, and then the one nearest to the page's edge. The others
    // are such footnotes.
    let edge = |line: &crate::arrange::Line| line.middle.min(height - line.middle);
    let found = found.into_iter().max_by(|(count, one), (other, two)| {
        (count.cmp(other)).then_with(|| edge(two).total_cmp(&edge(one)))
    });
    if let Some((_, line)) = found {
        line.at.iter().for_each(|&at| out[at] = true);
    }
    // A running head or foot is near the page's edge. The last line of a page
    // that ends early may be like that of the next page and is still text.
    // So is a heading, though the next page has one like it.
    for line in &here {
        let middle = (0.18 * height..0.82 * height).contains(&line.middle);
        if middle || line.is_heading(heading, height) {
            line.at.iter().for_each(|&at| out[at] = false);
        }
    }
    // What is as close to the text as its lines are to each other is a line
    // of it, unless it is a number alone. From the middle of the page
    // outwards, since a running head may be of two lines.
    let half = (here.iter())
        .take_while(|line| line.middle < 0.5 * height)
        .count();
    let mut steps: Vec<f64> = (here.windows(2))
        .map(|two| two[1].middle - two[0].middle)
        .collect();
    steps.sort_by(f64::total_cmp);
    let step = steps.get(steps.len() / 2).copied().unwrap_or_default();
    let above = (1..half).rev().map(|nth| (nth, nth - 1));
    for (inner, outer) in above.chain((half.max(1)..here.len()).map(|nth| (nth - 1, nth))) {
        let (inner, outer) = (&here[inner], &here[outer]);
        let close = (inner.middle - outer.middle).abs() < 1.25 * step;
        if close && !outer.page_number && !inner.at.iter().any(|&at| out[at]) {
            outer.at.iter().for_each(|&at| out[at] = false);
        }
    }
    // A page has to have something besides them.
    if (out.iter().zip(&text.chars)).all(|(&out, c)| out || c.is_whitespace()) {
        out.fill(false);
    }
    out
}

/// **The numbers of numbered lines**, as journals print them beside a
/// manuscript: at least five numbers of digits alone that end or begin at one
/// place across the page, where nothing else on the page is, and that count
/// every line, or every second, fifth or tenth. A page of contents may have its chapters' numbers so, and
/// for that reason one of the pages `near` has to have such numbers at the
/// same place, or there have to be ten if there are no such pages. The last page of a manuscript may then
/// have fewer than five.
fn line_numbers(
    text: &PageText,
    set: &[Set],
    furniture: &[bool],
    near: &[(usize, PageText)],
) -> Vec<usize> {
    let left_out = |at: usize| furniture[at] || set[at].is(Set::TURNED);
    let words_near = near.iter().any(|(_, text)| !text.chars.is_empty());
    let mut out = Vec::new();
    for ends in [true, false] {
        let around: Vec<Vec<Numbered>> = (near.iter())
            .map(|(_, text)| numbered(text, ends, |_| false))
            .collect();
        for here in numbered(text, ends, left_out) {
            let same = |other: &&Numbered| {
                other.step == here.step
                    && other.at.len().max(here.at.len()) >= 5
                    && (other.edge - here.edge).abs() < 3.0
            };
            let known = match words_near {
                true => around.iter().flatten().any(|other| same(&other)),
                false => here.at.len() >= 10,
            };
            let digits: HashSet<usize> = here.at.iter().flatten().copied().collect();
            let cells = || digits.iter().map(|&at| text.glyph(at));
            let left = cells().map(|cell| cell.left).fold(f64::MAX, f64::min);
            let right = cells().map(|cell| cell.left + cell.width);
            let right = right.fold(f64::MIN, f64::max);
            let alone = || {
                (0..text.chars.len()).all(|at| {
                    let cell = text.glyph(at);
                    digits.contains(&at)
                        || cell.width <= 0.0
                        || text.chars[at].is_whitespace()
                        || left_out(at)
                        || cell.left >= right
                        || cell.left + cell.width <= left
                })
            };
            // The lines beside them, on one side or the other, are as many as
            // they count. An entry of a list of references has more than one.
            let (first, last) = cells().fold((f64::MAX, f64::MIN), |(first, last), cell| {
                (first.min(cell.top), last.max(cell.top + cell.height))
            });
            let counts_lines = |from: f64, to: f64| {
                let mut bases: Vec<f32> = (0..text.chars.len())
                    .filter(|&at| {
                        let cell = text.glyph(at);
                        let middle = cell.top + cell.height / 2.0;
                        cell.width > 0.0
                            && !text.chars[at].is_whitespace()
                            && !left_out(at)
                            && (from..to).contains(&(cell.left + cell.width / 2.0))
                            && (first..last).contains(&middle)
                    })
                    .map(|at| set[at].base)
                    .collect();
                bases.sort_by(f32::total_cmp);
                let lines = bases.chunk_by(|a, b| b - a < 4.0).count() as f64;
                let counted = ((here.at.len() - 1) * here.step as usize + 1) as f64;
                (0.5 * counted..=1.3 * counted).contains(&lines)
            };
            let counted = || counts_lines(right, right + 60.0) || counts_lines(left - 60.0, left);
            if known && alone() && counted() {
                out.extend(digits);
            }
        }
    }
    out
}

/// Numbers one under the other that count up. See [`line_numbers`].
struct Numbered {
    /// Where they end across the page, or where they begin.
    edge: f64,
    step: u32,
    /// The characters of each.
    at: Vec<Vec<usize>>,
}

/// The numbers of a page that stand by themselves and end (or else begin) at
/// one place, if they count up by one step from the top of the page.
fn numbered(text: &PageText, ends: bool, left_out: impl Fn(usize) -> bool) -> Vec<Numbered> {
    let drawn: Vec<usize> = (0..text.chars.len())
        .filter(|&at| text.boxes[at].width > 0.0 && !text.chars[at].is_whitespace())
        .filter(|&at| !left_out(at))
        .collect();
    let touches = |a: &usize, b: &usize| {
        let (one, two) = (text.glyph(*a), text.glyph(*b));
        *b == a + 1
            && (one.top - two.top).abs() < one.height.max(two.height)
            && (two.left - one.left - one.width).abs() < 0.5 * one.height.max(two.height)
    };
    let digits =
        |run: &&[usize]| run.len() <= 6 && run.iter().all(|&at| text.chars[at].is_ascii_digit());
    let mut found: Vec<(f64, f64, u32, Vec<usize>)> = (drawn.chunk_by(touches).filter(digits))
        .filter_map(|run| {
            let (first, last) = (text.glyph(run[0]), text.glyph(run[run.len() - 1]));
            let edge = match ends {
                true => last.left + last.width,
                false => first.left,
            };
            let number: String = run.iter().map(|&at| text.chars[at]).collect();
            let middle = first.top + first.height / 2.0;
            Some((edge, middle, number.parse().ok()?, run.to_vec()))
        })
        .collect();
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    (found.chunk_by(|a, b| b.0 - a.0 < 0.8))
        .filter_map(|column| {
            let mut column = column.to_vec();
            column.sort_by(|a, b| a.1.total_cmp(&b.1));
            let step = column.get(1)?.2.checked_sub(column[0].2)?;
            let counts = |two: &[(f64, f64, u32, Vec<usize>)]| two[0].2 + step == two[1].2;
            (matches!(step, 1 | 2 | 5 | 10) && column.windows(2).all(counts)).then(|| Numbered {
                edge: column[0].0,
                step,
                at: column.into_iter().map(|(.., at)| at).collect(),
            })
        })
        .collect()
}

/// A page drawn in grey, a byte a pixel, and how many pixels a point is.
pub struct Ink<'a> {
    pub grey: &'a [u8],
    /// The same without the page's text, or nothing if that is not known.
    pub bare: &'a [u8],
    pub width: usize,
    pub height: usize,
    pub across: f64,
    pub down: f64,
}

/// A rectangle by its edges, which is what all of this compares.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Area {
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
}

impl Area {
    fn of(rect: Rect) -> Area {
        Area {
            left: rect.left,
            top: rect.top,
            right: rect.left + rect.width,
            bottom: rect.top + rect.height,
        }
    }
    fn width(&self) -> f64 {
        self.right - self.left
    }
    fn height(&self) -> f64 {
        self.bottom - self.top
    }
    fn with(self, other: Area) -> Area {
        Area {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }
    fn grown(self, by: f64) -> Area {
        Area {
            left: self.left - by,
            top: self.top - by,
            right: self.right + by,
            bottom: self.bottom + by,
        }
    }
    fn meets(&self, other: &Area) -> bool {
        self.left < other.right
            && other.left < self.right
            && self.top < other.bottom
            && other.top < self.bottom
    }
    /// How much of this one is inside `other`.
    fn inside(&self, other: &Area) -> f64 {
        let across = (self.right.min(other.right) - self.left.max(other.left)).max(0.0);
        let down = (self.bottom.min(other.bottom) - self.top.max(other.top)).max(0.0);
        across * down / (self.width() * self.height()).max(0.01)
    }
    fn rect(&self) -> Rect {
        Rect {
            left: self.left,
            top: self.top,
            width: self.width(),
            height: self.height(),
        }
    }
}

/// Characters that follow each other along one line, with no more than a
/// word's space between any two.
#[derive(Clone, Debug)]
struct Piece {
    from: usize,
    to: usize,
    area: Area,
    base: f64,
    size: f64,
    letters: usize,
    bold: usize,
    italic: usize,
    /// How many are mathematics, by their font or by what they are.
    maths: usize,
    /// How many are not known. See [`odd`].
    odd: usize,
    turned: bool,
}

impl Piece {
    /// Type that is read as words, and not a label or a cell.
    fn long(&self) -> bool {
        self.letters >= 20 && self.maths * 3 < self.letters
    }
}

fn unknown(c: char) -> bool {
    matches!(c, '\0'..='\u{1}' | '\u{3}'..='\u{8}' | '\u{e}'..='\u{1f}' | '\u{7f}'..='\u{9f}'
        | '\u{fffc}'..='\u{ffff}' | '\u{e000}'..='\u{f8ff}')
        // The parts tall brackets are made of, and a root, whose reach is
        // drawn and not said.
        || matches!(c, '\u{239b}'..='\u{23b3}' | '\u{221a}')
        // Scripts and signs the papers this is for do not use, which a font
        // with no table of its characters is taken for.
        || matches!(c, '\u{2500}'..='\u{257f}' | '\u{d80}'..='\u{dff}')
}

/// Hebrew, Arabic and the other scripts written from right to left.
fn right_to_left(c: char) -> bool {
    matches!(c, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{fefe}')
}

/// Chinese and Japanese, which have no spaces between words. Korean has.
fn unspaced(c: char) -> bool {
    matches!(c, '\u{2e80}'..='\u{312f}' | '\u{31a0}'..='\u{9fff}' | '\u{f900}'..='\u{faff}'
        | '\u{ff00}'..='\u{ffef}' | '\u{20000}'..='\u{3ffff}')
}

/// The signs of Zapf Dingbats, which begin the items of a list if anything.
pub(crate) fn dingbat(c: char) -> bool {
    matches!(c, '\u{2701}'..='\u{27be}')
}

/// Whether the character at `at` stands alone and is one that fonts of signs
/// have for the bullet of a list. They name it wrongly or not at all.
fn drawn_bullet(text: &PageText, at: usize) -> bool {
    let c = text.chars[at];
    (dingbat(c) || matches!(c, '\u{80}'..='\u{9f}' | '\u{f020}'..='\u{f0ff}'))
        && (text.chars.get(at + 1)).is_none_or(|c| c.is_whitespace())
}

fn mathematical(c: char) -> bool {
    matches!(c, '=' | '+' | '<' | '>' | '\u{b1}' | '\u{d7}' | '\u{2200}'..='\u{22ff}'
        | '\u{2190}'..='\u{21ff}' | '\u{27c0}'..='\u{27ef}' | '\u{2980}'..='\u{2aff}'
        | '\u{1d400}'..='\u{1d7ff}')
}

/// **The characters that are not shown as letters**: those the font does not
/// name, those of a script written from right to left, since lines are put
/// together from left to right here, and those over and under a fraction's bar
/// or a root's, which text alone cannot say. A rule close under its type is an underline, and one
/// between two whole lines is neither.
///
/// With them comes how each character is set, those of a fraction inside a
/// line having that line's baseline.
fn odd(text: &PageText, set: &[Set], rules: &[Area]) -> (Vec<bool>, Vec<Set>) {
    let mut level = set.to_vec();
    let mut out: Vec<bool> = (text.chars.iter().zip(set))
        .map(|(&c, how)| how.is(Set::UNSURE) || unknown(c) || right_to_left(c))
        .collect();
    let drawn = |at: usize| text.boxes[at].width > 0.0 && !text.chars[at].is_whitespace();
    let edges = |at: usize| {
        let cell = text.boxes[at];
        (cell.left as f64, (cell.left + cell.width) as f64)
    };
    // "ûnd" and "®nd" are "find" from a font that does not say it has an
    // "fi". English has none of these letters before another.
    let words: String = text.chars.iter().collect();
    if words.matches(" the ").count() >= 3 {
        for (odd, pair) in out.iter_mut().zip(text.chars.windows(2)) {
            let ligature = matches!(
                pair[0],
                '\u{fb}'
                    | '\u{ae}'
                    | '\u{af}'
                    | '\u{b0}'
                    | '\u{de}'
                    | '\u{fe}'
                    | '\u{f0}'
                    | '\u{ff}'
            );
            *odd |= ligature && pair[1].is_alphabetic();
        }
        // And "<best,=" is "best," in quotation marks from such a font.
        for at in 1..text.chars.len().saturating_sub(2) {
            let opens = text.chars[at] == '<'
                && !text.chars[at - 1].is_alphanumeric()
                && text.chars[at + 1].is_alphanumeric();
            let rest = at + 1..text.chars.len().min(at + 400);
            let closes = opens.then(|| rest.clone().find(|&at| "<=>".contains(text.chars[at])));
            if let Some(end) = closes.flatten().filter(|&end| {
                text.chars[end] == '='
                    && !text.chars[end - 1].is_whitespace()
                    && !(text.chars.get(end + 1)).is_some_and(|c| c.is_alphanumeric())
            }) {
                (out[at], out[end]) = (true, true);
            }
        }
    }
    for rule in rules {
        let near: Vec<usize> = (0..text.chars.len())
            .filter(|&at| drawn(at) && !set[at].is(Set::TURNED))
            .filter(|&at| (set[at].base as f64 - rule.top).abs() < 2.0 * set[at].size as f64)
            .collect();
        let over = |at: usize| {
            let (left, right) = edges(at);
            (left + right) / 2.0 > rule.left && (left + right) / 2.0 < rule.right
        };
        let up = |at: usize| (rule.top - set[at].base as f64) / set[at].size.max(1.0) as f64;
        let mut above: Vec<usize> = near
            .iter()
            .copied()
            .filter(|&at| over(at) && (0.08..0.95).contains(&up(at)))
            .collect();
        let mut below: Vec<usize> = near
            .iter()
            .copied()
            .filter(|&at| over(at) && (-1.5..-0.45).contains(&up(at)))
            .collect();
        // And their exponents and indices.
        for (these, reach) in [(&mut above, 0.0..1.9), (&mut below, -2.2..-0.3)] {
            let more: Vec<usize> = near
                .iter()
                .copied()
                .filter(|&at| over(at) && !these.contains(&at))
                .filter(|&at| {
                    these.iter().any(|&one| {
                        let up = (rule.top - set[at].base as f64) / set[one].size.max(1.0) as f64;
                        one.abs_diff(at) <= 4
                            && set[at].size < 0.9 * set[one].size
                            && reach.contains(&up)
                    })
                })
                .collect();
            these.extend(more);
        }
        // Whether these go on past the rule's ends, as a line of text does.
        let goes_on = |these: &[usize]| {
            these.iter().any(|&one| {
                near.iter().any(|&at| {
                    let (left, right) = edges(at);
                    let reach = 0.35 * set[at].size as f64;
                    !over(at)
                        && (set[at].base - set[one].base).abs() < 0.1 * set[at].size
                        && right > rule.left - reach
                        && left < rule.right + reach
                })
            })
        };
        // A fraction's bar is as long as what stands over or under it, where
        // a table's rule is longer.
        let spans = |above: &[usize], below: &[usize]| {
            let reach = |these: &[usize]| {
                let ends = these.iter().map(|&at| edges(at));
                let (left, right) = ends.fold((f64::MAX, f64::MIN), |all, one| {
                    (all.0.min(one.0), all.1.max(one.1))
                });
                right - left
            };
            let size = set[below[0]].size as f64;
            rule.width() < reach(above).max(reach(below)) + 1.5 * size
        };
        let root = near.iter().copied().find(|&at| {
            // TeX's own has often no name, and the rule begins at its top
            // right corner.
            let size = set[at].size as f64;
            let meets = (rule.top - text.boxes[at].top as f64).abs() < 0.15 * size;
            let unnamed = out[at] && set[at].is(Set::MATH) && meets;
            (text.chars[at] == '\u{221a}' || unnamed)
                && (edges(at).1 - rule.left).abs() < 0.4 * size
        });
        let size = below
            .iter()
            .map(|&at| set[at].size as f64)
            .fold(0.0, f64::max);
        if let Some(root) = root {
            out[root] = true;
            // And not the line of text under it.
            let foot = text.boxes[root].top + text.boxes[root].height;
            (below
                .iter()
                .filter(|&&at| set[at].base < foot + 0.3 * set[at].size))
            .for_each(|&at| out[at] = true);
        } else if above.len().max(below.len()) <= 40
            && !above.is_empty()
            && !below.is_empty()
            && spans(&above, &below)
            && !goes_on(&above)
            && !goes_on(&below)
        {
            above.iter().chain(&below).for_each(|&at| out[at] = true);
            // The line it stands in, if it stands in one.
            let line = near.iter().copied().find(|&at| {
                let (left, right) = edges(at);
                let beside = rule.left - right < size && left - rule.right < size;
                !over(at) && beside && (-0.45..-0.1).contains(&up(at))
            });
            if let Some(line) = line {
                for &at in above.iter().chain(&below) {
                    level[at].base = set[line].base;
                }
            }
        } else if rule.width() < 2.0 * size && below.len() <= 3 {
            // A bar over a letter, as a mean has.
            below.iter().for_each(|&at| out[at] = true);
        }
    }
    // What is drawn over a character that is not known, as the stroke of
    // "≠" is over its "=", is not known either.
    for at in 0..out.len() {
        if !out[at] || text.boxes[at].height <= 0.0 {
            continue;
        }
        let (left, right) = edges(at);
        for near in at.saturating_sub(3)..(at + 4).min(out.len()) {
            let (from, to) = edges(near);
            let shared = right.min(to) - left.max(from);
            let same = (set[near].base - set[at].base).abs() < 0.6 * set[at].size;
            if drawn(near)
                && same
                && (shared > 0.3 * (to - from)
                    || right - left < 0.5 && from - right < 0.5 && from > left - 0.5)
            {
                out[near] = true;
            }
        }
    }
    // The limits of a sum that is not known belong to it.
    let mut last = 0;
    for at in 1..out.len() {
        if !drawn(at) {
            continue;
        }
        let before = std::mem::replace(&mut last, at);
        let limit = out[before] && set[at].size < 0.85 * line_size(set, text, at);
        let sum = (0..at)
            .rev()
            .take_while(|&near| out[near] || !drawn(near))
            .filter(|&near| out[near])
            .last();
        if limit
            && sum.is_some_and(|sum| set[sum].is(Set::MATH) && set[sum].size > 1.15 * set[at].size)
        {
            out[at] = true;
        }
    }
    (out, level)
}

/// **The letters that are struck out**: "shall not pay" with a line through
/// "not" says the opposite of its letters. The line is looked for on the page
/// without its text, since the letters hide it otherwise. A fraction's bar
/// and a root's are above or below the letters that belong to them, and an
/// underline is below them.
fn struck(text: &PageText, set: &[Set], ink: &Ink, body: f64) -> Vec<usize> {
    if ink.bare.len() < ink.width * ink.height {
        return Vec::new();
    }
    let differ = |a: u8, b: u8| a.abs_diff(b) as i32 > FAINT;
    // As far over and under a line as it would be if it were not one.
    let beyond = (THIN * ink.down).ceil() as usize;
    let through = |at: &usize| {
        let (cell, how) = (text.glyph(*at), set[*at]);
        if cell.width <= 0.0 || text.chars[*at].is_whitespace() || how.is(Set::TURNED) {
            return false;
        }
        let (base, size) = (how.base as f64, how.size as f64);
        let top = (base - 0.45 * size).max(cell.top) * ink.down;
        let foot = (base - 0.12 * size).min(cell.top + cell.height) * ink.down;
        let middle = ((cell.left + cell.width / 2.0) * ink.across).max(0.0) as usize;
        // It may begin and end a little inside of the word.
        let long = (0.4 * body).max(0.7 * cell.width) * ink.across;
        let rows = top.max(beyond as f64) as usize..foot.max(0.0) as usize;
        // A letter recognised on a scan is drawn by the scan, and what crosses
        // it there is its own stroke.
        let pixels = |from: f64, to: f64, most: usize| {
            from.clamp(0.0, most as f64) as usize..to.ceil().clamp(0.0, most as f64) as usize
        };
        let drawn = || {
            let (wide, tall) = (cell.left + cell.width, cell.top + cell.height);
            let across = pixels(cell.left * ink.across, wide * ink.across, ink.width);
            pixels(cell.top * ink.down, tall * ink.down, ink.height).any(|row| {
                let mut at = across.clone().map(|column| row * ink.width + column);
                at.any(|at| ink.grey[at].abs_diff(ink.bare[at]) > 2)
            })
        };
        middle < ink.width
            && rows.into_iter().any(|row| {
                if row + beyond >= ink.height {
                    return false;
                }
                let along = &ink.bare[row * ink.width..(row + 1) * ink.width];
                let line = along[middle];
                let apart = |row: usize| differ(line, ink.bare[row * ink.width + middle]);
                let same = |shade: &&u8| !differ(line, **shade);
                let before = along[..middle].iter().rev().take_while(same).count();
                let after = along[middle..].iter().take_while(same).count();
                apart(row - beyond) && apart(row + beyond) && (before + after) as f64 >= long
            })
            && drawn()
    };
    (0..text.chars.len()).filter(through).collect()
}

/// The accent that a character is when it is drawn by itself over a letter. A
/// sign that is no accent, and would not be what it says over a letter, is a 0.
fn accent_of(c: char) -> Option<char> {
    Some(match c {
        '`' | '\u{2cb}' => '\u{300}',
        '\u{b4}' | '\u{2ca}' => '\u{301}',
        '^' | '\u{2c6}' => '\u{302}',
        '~' | '\u{2dc}' => '\u{303}',
        '\u{af}' | '\u{2c9}' => '\u{304}',
        '\u{2d8}' => '\u{306}',
        '\u{2d9}' => '\u{307}',
        '\u{a8}' => '\u{308}',
        '\u{2da}' => '\u{30a}',
        '\u{2dd}' => '\u{30b}',
        '\u{2c7}' => '\u{30c}',
        '\u{b8}' => '\u{327}',
        '\u{300}'..='\u{36f}' => c,
        c if !c.is_alphanumeric() && !c.is_whitespace() && c > '\u{7e}' => '\0',
        _ => return None,
    })
}

/// **An accent drawn by itself over a letter**, as TeX's older fonts do it,
/// and the letter it belongs to: "H¨unermund" is one name with an "ü". The
/// two are one character where there is one, and a small picture of the page
/// where there is not, as for the mean "x̄". Some files draw the accent only
/// after the rest of the word, or in the middle of it.
fn accents(
    text: &PageText,
    set: &[Set],
    odd: &mut [bool],
) -> std::collections::HashMap<usize, Option<char>> {
    let mut out = std::collections::HashMap::new();
    for at in 0..text.chars.len() {
        let Some(mark) = accent_of(text.chars[at]) else {
            continue;
        };
        let cell = text.boxes[at];
        if cell.width <= 0.0 {
            continue;
        }
        let middle = cell.left + cell.width / 2.0;
        let reach = if mark == '\0' { 3 } else { 60 };
        let around = (1..=reach).flat_map(|step| [at.checked_sub(step), Some(at + step)]);
        let mut around = around.flatten().filter(|&near| near < text.chars.len());
        let under = around.find(|&near| {
            let other = text.boxes[near];
            text.chars[near].is_alphabetic()
                && middle > other.left + 0.1 * other.width
                && middle < other.left + 0.9 * other.width
                && (set[near].base - set[at].base).abs()
                    < if near.abs_diff(at) <= 3 { 0.8 } else { 0.35 } * set[at].size
        });
        let Some(under) = under else { continue };
        let letter = match text.chars[under] {
            '\u{131}' => 'i',
            '\u{237}' => 'j',
            c => c,
        };
        match unicode_normalization::char::compose(letter, mark)
            .filter(|_| !set[under].is(Set::MATH))
        {
            Some(whole) => {
                out.insert(under, Some(whole));
                out.insert(at, None);
                // With the spaces pdfium puts between the two, or the one
                // after an accent that has another before it.
                let blank = |at: &usize| text.chars.get(*at).is_some_and(|c| c.is_whitespace());
                let between = at.min(under) + 1..at.max(under);
                // Where the letters before the accent and after it touch, it
                // is in the middle of a word, and none of the spaces is one.
                let letter = |at: &usize| !blank(at) && accent_of(text.chars[*at]).is_none();
                let before = (at.saturating_sub(8)..at).rev().find(letter);
                let after = (at + 1..(at + 9).min(text.chars.len())).find(letter);
                let word = before.zip(after).filter(|&(one, two)| {
                    let (a, b) = (text.glyph(one), text.glyph(two));
                    (b.left - a.left - a.width).abs() < 0.1 * set[one].size as f64
                        && (set[one].base - set[two].base).abs() < 0.1 * set[one].size
                });
                if let Some((one, two)) = word {
                    let spaces = (one + 1..two).filter(blank);
                    spaces.for_each(|at| _ = out.insert(at, None));
                } else if between.clone().all(|at| blank(&at)) {
                    between.for_each(|at| _ = out.insert(at, None));
                } else if at > 0 && blank(&(at - 1)) && blank(&(at + 1)) {
                    out.insert(at + 1, None);
                }
            }
            None => {
                odd[under] = true;
                // One that follows it is in the same picture. One that comes
                // later would be in a picture of its own.
                match at.abs_diff(under) <= 3 {
                    true => odd[at] = true,
                    false => _ = out.insert(at, None),
                }
            }
        }
    }
    out
}

/// The largest size within a few characters of one.
fn line_size(set: &[Set], text: &PageText, at: usize) -> f32 {
    (at.saturating_sub(12)..(at + 12).min(set.len()))
        .filter(|&near| text.boxes[near].width > 0.0)
        .map(|near| set[near].size)
        .fold(0.0, f32::max)
}

/// TeX's roots, sums and tall brackets hang from their origin instead of
/// standing on it, which would put them on a line of their own. They are
/// given the baseline of the character beside them.
fn stood_up(text: &PageText, set: &[Set]) -> Vec<Set> {
    let mut out = set.to_vec();
    let drawn: Vec<usize> = (0..set.len())
        .filter(|&at| text.boxes[at].width > 0.0 && !text.chars[at].is_whitespace())
        .collect();
    for (nth, &at) in drawn.iter().enumerate() {
        if !set[at].is(Set::MATH) && !unknown(text.chars[at]) {
            continue;
        }
        let beside = [nth.checked_sub(1), Some(nth + 1)];
        let beside = beside.iter().flatten().filter_map(|&near| drawn.get(near));
        for &near in beside {
            let drop = out[near].base - set[at].base;
            let level = (text.boxes[near].left - text.boxes[at].left).abs() < 3.0 * set[at].size;
            if level
                && (0.42 * set[at].size..1.5 * set[at].size).contains(&drop)
                && set[near].size < 1.06 * set[at].size
            {
                out[at].base = out[near].base;
            }
        }
    }
    out
}

fn pieces(text: &PageText, set: &[Set], furniture: &[bool], odd: &[bool]) -> Vec<Piece> {
    // Some fonts say a size that has nothing to do with the type. Others say
    // that of their letters' height, and theirs is a size that letters of
    // other fonts on the page have as well.
    let fits = |at: usize| {
        let (size, tall) = (set[at].size, text.boxes[at].height);
        size > tall * 0.4 && size < tall * 2.5
    };
    let quarters = |at: usize| (set[at].size * 4.0).round() as i64;
    let mut sizes: HashMap<i64, usize> = HashMap::new();
    for at in (0..text.chars.len()).filter(|&at| fits(at)) {
        *sizes.entry(quarters(at)).or_default() += 1;
    }
    let mut out: Vec<Piece> = Vec::new();
    // Whether the piece being made is still being made.
    let mut open = false;
    for at in 0..text.chars.len() {
        let (c, cell, how) = (text.chars[at], text.boxes[at], set[at]);
        if cell.width <= 0.0 || cell.height <= 0.0 || c.is_whitespace() {
            continue;
        }
        if furniture.get(at) == Some(&true) {
            open = false;
            continue;
        }
        let tall = cell.height as f64;
        let size = match how.size as f64 {
            size if fits(at) => size,
            // Formulas are left out: their parts would pass for lines.
            size if !how.is(Set::MATH) && sizes.get(&quarters(at)) > Some(&20) => size,
            _ => tall * 0.85,
        };
        let turned = how.is(Set::TURNED);
        let base = match turned {
            true => (cell.top + cell.height) as f64,
            false => how.base as f64,
        };
        let area = Area {
            left: cell.left as f64,
            right: (cell.left + cell.width) as f64,
            top: if turned {
                cell.top as f64
            } else {
                base - 0.74 * size
            },
            bottom: base + if turned { 0.0 } else { 0.22 * size },
        };
        let maths = how.is(Set::MATH) || mathematical(c);
        if let Some(last) = out.last_mut().filter(|_| open) {
            let big = last.size.max(size);
            let gap = area.left - last.area.right;
            // A large first letter that reaches down beside the lines after
            // it belongs to the first of them.
            let begins = !turned && !last.turned && last.letters == 1 && last.size > 1.6 * size;
            if begins && gap.abs() < 1.2 * size && base > last.area.top && base < last.area.bottom {
                (last.base, last.size) = (base, size);
                (last.area.top, last.area.bottom) = (area.top, area.bottom);
            }
            let big = if begins { size.max(last.size) } else { big };
            let level = (base - last.base).abs() <= 0.5 * big;
            if !turned && !last.turned && level && gap <= 1.1 * big && gap >= -1.2 * big {
                last.to = at + 1;
                // The line is the larger type's: what is smaller and off it
                // is an exponent or an index.
                if size > last.size * 1.05 {
                    (last.base, last.size) = (base, size);
                    last.area.top = area.top;
                    last.area.bottom = area.bottom;
                }
                last.area.left = last.area.left.min(area.left);
                last.area.right = last.area.right.max(area.right);
                last.letters += 1;
                last.bold += how.is(Set::BOLD) as usize;
                last.italic += how.is(Set::ITALIC) as usize;
                last.maths += maths as usize;
                last.odd += odd[at] as usize;
                continue;
            }
        }
        open = !turned;
        out.push(Piece {
            from: at,
            to: at + 1,
            area,
            base,
            size,
            letters: 1,
            bold: how.is(Set::BOLD) as usize,
            italic: how.is(Set::ITALIC) as usize,
            maths: maths as usize,
            odd: odd[at] as usize,
            turned,
        });
    }
    // A root or a tall bracket by itself is where it is drawn, and not around
    // its baseline.
    for piece in out.iter_mut().filter(|piece| piece.letters == 1) {
        let (cell, how) = (text.boxes[piece.from], set[piece.from]);
        if how.is(Set::MATH) && !piece.turned && cell.height > 1.9 * how.size {
            piece.area.top = cell.top as f64;
            piece.area.bottom = (cell.top + cell.height) as f64;
        }
    }
    // The size and the baseline most of its letters have, since a symbol in
    // a line may be from a font that is larger.
    for piece in out
        .iter_mut()
        .filter(|piece| piece.letters > 2 && !piece.turned)
    {
        let drawn = || {
            (piece.from..piece.to).filter(|&at| text.boxes[at].width > 0.0 && set[at].size > 0.0)
        };
        let all_odd = piece.odd == piece.letters;
        let drawn = || drawn().filter(|&at| all_odd || !odd[at]);
        let size = |at: usize| (set[at].size * 4.0).round() as i64;
        let mut counts: std::collections::BTreeMap<i64, usize> = Default::default();
        drawn().for_each(|at| *counts.entry(size(at)).or_default() += 1);
        let Some((most, _)) = counts.into_iter().max_by_key(|&(_, count)| count) else {
            continue;
        };
        let mut bases: Vec<f32> = drawn()
            .filter(|&at| size(at) == most)
            .map(|at| set[at].base)
            .collect();
        bases.sort_by(f32::total_cmp);
        let (base, size) = (bases[bases.len() / 2] as f64, most as f64 / 4.0);
        if size > 0.7 * piece.size {
            (piece.base, piece.size) = (base, size);
            piece.area.top = base - 0.74 * size;
            piece.area.bottom = base + 0.22 * size;
        }
    }
    out
}

/// The size most of the letters are set in.
fn body_size(set: &[Set], text: &PageText) -> f64 {
    let mut sizes: std::collections::BTreeMap<i64, usize> = Default::default();
    for (at, how) in set.iter().enumerate() {
        // Within a word: a plot may draw its points as hundreds of "o".
        let word = (text.chars[at..].iter().take(3)).all(|c| c.is_alphabetic());
        if word && !how.is(Set::TURNED) && how.size > 3.0 {
            *sizes.entry((how.size * 4.0).round() as i64).or_default() += 1;
        }
    }
    (sizes.into_iter())
        .max_by_key(|&(_, count)| count)
        .map_or(10.0, |(size, _)| size as f64 / 4.0)
}

/// A patch of ink that no character explains.
#[derive(Clone)]
struct Patch {
    area: Area,
    /// Nearly all of it is along its edges, or it is of one shade: a frame,
    /// or a box with a colour of its own. What is inside may be text.
    hollow: bool,
}

impl Ink<'_> {
    /// How many pixels there are in an area without the page's text, and how
    /// many of them are drawn. `paper` is the shade that most of the page has.
    fn drawn(&self, area: Area, paper: i32) -> (usize, usize) {
        self.shaded(area, paper, FAINT)
    }
    /// The same with those that are `more` than so far from the paper's shade.
    fn shaded(&self, area: Area, paper: i32, more: i32) -> (usize, usize) {
        let edge = |at: f64, per: f64, most: usize| (at * per).clamp(0.0, most as f64) as usize;
        let (left, right) = [area.left, area.right]
            .map(|at| edge(at, self.across, self.width))
            .into();
        let (top, bottom) = [area.top, area.bottom]
            .map(|at| edge(at, self.down, self.height))
            .into();
        let row = |row: usize| {
            self.bare
                .get(row * self.width + left..row * self.width + right)
        };
        let count = (top..bottom).filter_map(row).flatten();
        let count = count.filter(|&&grey| (grey as i32 - paper).abs() > more);
        ((right - left) * (bottom - top), count.count())
    }
}

/// The shade that most of a page has.
fn paper_of(grey: &[u8]) -> i32 {
    let mut shades = [0usize; 256];
    grey.iter().for_each(|&grey| shades[grey as usize] += 1);
    (0..256).max_by_key(|&shade| shades[shade]).unwrap_or(255) as i32
}

/// **Takes out the parts of a photo that lies behind the text**, which the lines
/// cut into small pieces. They are no figures, and would part the lines and
/// the columns that they lie between.
fn without_backdrop(
    rest: &mut Vec<Patch>,
    added: &[Rect],
    ink: &Ink,
    paper: i32,
    pieces: &[Piece],
    column: &[usize],
    body: f64,
) {
    let drawn = |area: Area| ink.drawn(area, paper);
    let on = (pieces.iter().zip(column)).filter(|(piece, &column)| {
        let (all, drawn) = drawn(piece.area);
        column != 0 && drawn * 5 > all
    });
    if on.count() < 10 {
        return;
    }
    // Lines of text and the headings between them. A title may have a coloured
    // bar of its own behind it.
    let lines: Vec<Area> = (pieces.iter())
        .filter(|piece| !piece.turned && piece.size < 1.3 * body)
        .map(|piece| piece.area)
        .collect();
    rest.retain(|patch| {
        // One as large as this is a photo in a column, and no piece.
        let large = patch.area.width().max(patch.area.height()) > 12.0 * body;
        if large || added.iter().any(|area| Area::of(*area) == patch.area) {
            return true;
        }
        // Nor is one on the bare paper with no text over it, though a box of text
        // is close to it. Its own edge may be blurred.
        let [inner, outer] = [1.0, 2.0].map(|by| ink.shaded(patch.area.grown(by), paper, 6));
        let bare = (outer.1 - inner.1) * 20 < outer.0 - inner.0;
        if bare && !lines.iter().any(|line| line.meets(&patch.area)) {
            return true;
        }
        let near = patch.area.grown(body);
        let (mut all, mut behind) = (0, 0);
        for line in lines.iter().filter(|line| line.meets(&near)) {
            let part = drawn(Area {
                left: line.left.max(near.left),
                top: line.top.max(near.top),
                right: line.right.min(near.right),
                bottom: line.bottom.min(near.bottom),
            });
            (all, behind) = (all + part.0, behind + part.1);
        }
        behind * 5 <= all
    });
}

fn patches(ink: &Ink, text: &PageText, body: f64) -> Vec<Patch> {
    let (width, height) = (ink.width, ink.height);
    if ink.grey.len() < width * height || width == 0 {
        return Vec::new();
    }
    let paper = paper_of(ink.grey);
    let mut left: Vec<bool> = (ink.grey.iter())
        .map(|&grey| (grey as i32 - paper).abs() > FAINT)
        .collect();
    // Take out what the characters draw, and a little around them, since
    // a slanted letter leans out of its box.
    let pixels = |area: Area| {
        let edge = |at: f64, per: f64, most: usize| (at * per).clamp(0.0, most as f64) as usize;
        (
            edge(area.left, ink.across, width)..edge(area.right + 1.0, ink.across, width),
            edge(area.top, ink.down, height)..edge(area.bottom + 1.0, ink.down, height),
        )
    };
    for (cell, c) in text.boxes.iter().zip(&text.chars) {
        if cell.width <= 0.0 || c.is_whitespace() {
            continue;
        }
        let rect = Rect::from(*cell);
        let around = (rect.height * 0.12).clamp(1.0, 4.0);
        let area = Area {
            left: rect.left - around,
            top: rect.top,
            right: rect.left + rect.width + around,
            bottom: rect.top + rect.height,
        };
        let (columns, rows) = pixels(area);
        for row in rows {
            left[row * width + columns.start..row * width + columns.end].fill(false);
        }
    }
    // What is left, patch by patch.
    let mut out = Vec::new();
    let mut waiting = Vec::new();
    let mut patch = Vec::new();
    for start in 0..left.len() {
        if !left[start] {
            continue;
        }
        left[start] = false;
        waiting.push(start);
        patch.clear();
        while let Some(at) = waiting.pop() {
            patch.push(at);
            let (x, y) = (at % width, at / width);
            for near_y in y.saturating_sub(1)..=(y + 1).min(height - 1) {
                for near_x in x.saturating_sub(1)..=(x + 1).min(width - 1) {
                    let near = near_y * width + near_x;
                    if left[near] {
                        left[near] = false;
                        waiting.push(near);
                    }
                }
            }
        }
        let xs = || patch.iter().map(|at| at % width);
        let ys = || patch.iter().map(|at| at / width);
        let (x0, x1) = (xs().min().unwrap_or(0), xs().max().unwrap_or(0));
        let (y0, y1) = (ys().min().unwrap_or(0), ys().max().unwrap_or(0));
        let area = Area {
            left: x0 as f64 / ink.across,
            right: (x1 + 1) as f64 / ink.across,
            top: y0 as f64 / ink.down,
            bottom: (y1 + 1) as f64 / ink.down,
        };
        // A speck, which is the overhang of a letter, a bullet or dust.
        if area.width() < 0.6 * body && area.height() < 0.6 * body {
            continue;
        }
        let edge = patch.iter().filter(|&&at| {
            let (x, y) = (at % width, at / width);
            x < x0 + 6 || x + 6 > x1 || y < y0 + 6 || y + 6 > y1
        });
        let shade = ink.grey[patch[patch.len() / 2]] as i32;
        let same = (patch.iter()).filter(|&&at| (ink.grey[at] as i32 - shade).abs() <= 6);
        let large = area.width() > 6.0 * body && area.height() > 1.5 * body;
        let hollow = large
            && (edge.count() * 20 >= patch.len() * 19 || same.count() * 20 >= patch.len() * 17);
        out.push(Patch { area, hollow });
    }
    out
}

/// Whether a line begins as the words under a figure do: "Figure 3", "Fig.
/// S1" or "TABLE II.", in the languages the papers are mostly in. "Table 3
/// shows that" is a sentence, not a caption.
fn names_a_figure(text: &PageText, from: usize, to: usize) -> bool {
    const NAMES: [&str; 16] = [
        "figure",
        "fig",
        "table",
        "tab",
        "scheme",
        "box",
        "algorithm",
        "listing",
        "chart",
        "plate",
        "abbildung",
        "abb",
        "tabelle",
        "tableau",
        "exhibit",
        "extendeddatafig",
    ];
    // The number may touch the name: "Fig.3".
    let numbered = |word: &[char]| {
        let bare: Vec<char> = (word.iter().copied())
            .filter(|c| c.is_alphanumeric())
            .collect();
        word.iter().any(char::is_ascii_digit)
            || !bare.is_empty() && bare.iter().all(|c| "IVXivx".contains(*c))
            || matches!(bare[..], ['A'..='Z'])
    };
    let words: Vec<&[char]> = (text.chars[from..to].split(|c| c.is_whitespace()))
        .filter(|word| !word.is_empty())
        .take(5)
        .collect();
    let Some(at) = words.iter().position(|word| numbered(word)) else {
        return false;
    };
    let sentence = words.get(at + 1).is_some_and(|next| {
        next[0].is_lowercase() && words[at].last().is_some_and(|c| c.is_alphanumeric())
    });
    let named: String = (words[..=at].iter().copied().flatten())
        .flat_map(|&c| match c {
            '\u{fb01}' => vec!['f', 'i'],
            c => c.to_lowercase().collect(),
        })
        .collect();
    let number = words[at].iter().collect::<String>().to_lowercase();
    !sentence
        && NAMES.iter().any(|name| {
            named.strip_prefix(name).is_some_and(|rest| {
                let rest = rest.trim_start_matches('.');
                rest == number || rest.starts_with(|c: char| c.is_ascii_digit())
            })
        })
}

/// The parts of the page that are shown as pictures of it.
fn regions(
    text: &PageText,
    pieces: &[Piece],
    column: &[usize],
    rules: &[Area],
    rest: Vec<Patch>,
    body: f64,
) -> Vec<Area> {
    // A frame around running text, or a shade behind it, is not a figure.
    let mut found: Vec<Area> = Vec::new();
    for patch in rest {
        let words = (pieces.iter())
            .filter(|piece| piece.long() && piece.area.inside(&patch.area) > 0.8)
            .count();
        // A line down the page between two columns or beside a paragraph.
        let upright = patch.area.width() <= 2.7;
        let drawn = match upright {
            true => patch.area.height() < 6.0 * body,
            false => !(patch.hollow && words >= 2),
        };
        if drawn {
            found.push(patch.area);
        }
    }
    let captions: Vec<bool> = (pieces.iter())
        .map(|piece| names_a_figure(text, piece.from, piece.to))
        .collect();
    // Whether a piece is a line of a paragraph: long, with another line like
    // it right above or below.
    let running: Vec<bool> = (pieces.iter())
        .map(|piece| {
            piece.long()
                && !piece.turned
                && (piece.letters >= 45
                    || pieces.iter().any(|other| {
                        let apart = (other.base - piece.base).abs();
                        other.long()
                            && apart > 0.5 * piece.size
                            && apart < 1.9 * piece.size
                            && (other.size - piece.size).abs() < 0.1 * piece.size
                            && (other.area.left - piece.area.left).abs() < 2.5 * piece.size
                    }))
        })
        .collect();

    // **Tables**: between two rules that begin and end at the same places,
    // with short pieces side by side.
    let mut rules_down = rules.to_vec();
    rules_down.sort_by(|a, b| a.top.total_cmp(&b.top));
    for (at, rule) in rules_down.iter().enumerate() {
        if rule.width() < 6.0 * body {
            continue;
        }
        let level = |other: &&Area| {
            (other.left - rule.left).abs() < 5.0 && (other.right - rule.right).abs() < 5.0
        };
        let Some(next) = rules_down[at + 1..]
            .iter()
            .filter(|other| other.top > rule.bottom + 3.0)
            .find(level)
        else {
            continue;
        };
        let mut between = rule.with(*next);
        let held = |between: &Area| -> Vec<usize> {
            (0..pieces.len())
                .filter(|&at| pieces[at].area.inside(&between.grown(2.0)) > 0.6)
                .collect()
        };
        let inside = held(&between);
        let long = inside.iter().filter(|&&at| running[at]).count();
        let beside = inside.iter().any(|&a| {
            inside.iter().any(|&b| {
                a != b
                    && (pieces[a].base - pieces[b].base).abs() < 0.4 * body
                    && pieces[b].area.left > pieces[a].area.right
            })
        });
        let mut table = beside && long * 2 <= inside.len();
        // The words of a header may be so close that they are one piece. What is
        // between two tables is a caption or text.
        let header = !inside.is_empty()
            && between.height() < 4.0 * body
            && !inside.iter().any(|&at| running[at] || captions[at]);
        // Not every table has a line at its foot. The rows under the last line
        // are three cells or more, none of them a line of the text, unless they
        // begin where the cells over them do.
        while table || header {
            let under: Vec<usize> = (0..pieces.len())
                .filter(|&at| {
                    let area = &pieces[at].area;
                    (between.bottom - 2.0..between.bottom + 1.2 * body).contains(&area.top)
                        && area.bottom > between.bottom
                        && area.right > rule.left
                        && area.left < rule.right
                })
                .collect();
            let over = held(&between);
            let begins = |at: usize| {
                let left = |at: usize| pieces[at].area.left;
                over.iter()
                    .any(|&other| (left(other) - left(at)).abs() < 3.0)
            };
            let aligned = under.iter().filter(|&&at| begins(at)).count() >= 3;
            let cell = |&at: &usize| {
                let piece = &pieces[at];
                let level = (piece.base - pieces[under[0]].base).abs() < 0.4 * body;
                let within =
                    piece.area.left > rule.left - 5.0 && piece.area.right < rule.right + 5.0;
                let apart = column[at] == 0 || aligned;
                level && within && apart && !running[at] && !piece.turned
            };
            if under.len() < 3 || !under.iter().all(cell) {
                break;
            }
            between = (under.iter()).fold(between, |all, &at| all.with(pieces[at].area));
            table = true;
        }
        if table {
            found.push(between);
        }
    }

    // **Displayed mathematics**: a line of it with no running text beside it.
    let odd = |piece: &Piece| {
        // The bullet of a list may be shown as it is printed.
        let bullet = drawn_bullet(text, piece.from) as usize;
        !piece.turned
            && (piece.odd > bullet && piece.letters < 45
                || piece.maths * 5 >= piece.letters * 2 && piece.letters >= 2)
    };
    let beside_text = |piece: &Piece| {
        pieces.iter().zip(&running).any(|(other, &running)| {
            running
                && !std::ptr::eq(piece, other)
                && other.area.top < piece.area.bottom
                && piece.area.top < other.area.bottom
                && (other.area.left - piece.area.right < 1.5 * body)
                && (piece.area.left - other.area.right < 1.5 * body)
        })
    };
    // The last line of a paragraph, under a line of it.
    let ends_text = |piece: &Piece| {
        pieces.iter().zip(&running).any(|(other, &running)| {
            let apart = piece.base - other.base;
            running
                && (0.8 * other.size..1.5 * other.size).contains(&apart)
                && (piece.area.left - other.area.left).abs() < 0.6 * other.size
        })
    };
    let mut shown: Vec<Area> = (pieces.iter().zip(&running))
        .filter(|&(piece, &running)| odd(piece) && !running && !beside_text(piece))
        .filter(|(piece, _)| !ends_text(piece))
        .map(|(piece, _)| piece.area)
        .collect();
    merge(&mut shown, 1.3 * body, 0.9 * body);
    // With the number beside it.
    for region in &mut shown {
        let number = pieces.iter().zip(&running).filter(|(piece, &running)| {
            !running
                && piece.letters <= 8
                && matches!(text.chars[piece.from], '(' | '[')
                && piece.area.left > region.right
                && piece.area.left - region.right < 30.0 * body
                && piece.area.top < region.bottom
                && region.top < piece.area.bottom
        });
        let number = number.map(|(piece, _)| piece.area);
        if let Some(number) = number.min_by(|a, b| a.left.total_cmp(&b.left)) {
            *region = region.with(number);
        }
    }

    // Figures drawn in parts are one, with the labels in and around them.
    let between = |a: &Area, b: &Area| column_between(pieces, column, a, b);
    merge_unless(&mut found, 1.4 * body, 1.2 * body, between);
    for _ in 0..6 {
        let before = found.clone();
        for region in &mut found {
            for (at, piece) in pieces.iter().enumerate() {
                let within = piece.area.inside(region) > most_outside(column[at]);
                let near = piece.area.meets(&region.grown(0.9 * body));
                // The title of a plot, which stands in the middle of it.
                let middle = |area: &Area| (area.left + area.right) / 2.0;
                let centred = (middle(&piece.area) - middle(region)).abs() < 1.5 * body
                    && piece.area.width() < 0.8 * region.width();
                let label = !running[at]
                    && column[at] == 0
                    && !captions[at]
                    && (piece.letters < 40 || piece.turned);
                if within && !(captions[at] && piece.area.inside(region) < 0.8)
                    || near
                        && label
                        && (!is_heading(piece, body) || centred)
                        && !between(region, &piece.area)
                {
                    *region = region.with(piece.area);
                }
            }
            for rule in rules {
                if rule.meets(&region.grown(4.0))
                    && rule.width() < region.width() * 1.5
                    && !between(region, rule)
                {
                    *region = region.with(*rule);
                }
            }
        }
        merge_unless(&mut found, 1.4 * body, 1.2 * body, between);
        if found == before {
            break;
        }
    }
    // A table's lines may leave out what its rows are called: short pieces
    // beside it, each level with a row of two cells or more.
    for region in &mut found {
        let within = |piece: &&Piece| !piece.turned && piece.area.inside(region) > 0.6;
        let cells: Vec<&Piece> = pieces.iter().filter(within).collect();
        let level = |a: &Piece, b: &Piece| (a.base - b.base).abs() < 0.3 * body;
        let is_row = |piece: &Piece| cells.iter().filter(|cell| level(cell, piece)).count() >= 2;
        let middle = (region.left + region.right) / 2.0;
        for left in [true, false] {
            let beside = |reach: Area| -> Vec<usize> {
                (0..pieces.len())
                    .filter(|&at| {
                        let area = &pieces[at].area;
                        area.meets(&reach)
                            && area.inside(region) <= 0.35
                            && left == ((area.left + area.right) / 2.0 < middle)
                    })
                    .collect()
            };
            // The longest of them is near to the table, and the others are
            // over or under it.
            let mut reach = *region;
            match left {
                true => reach.left -= 1.5 * body,
                false => reach.right += 1.5 * body,
            }
            for at in beside(reach) {
                let area = pieces[at].area;
                (reach.left, reach.right) =
                    (reach.left.min(area.left), reach.right.max(area.right));
            }
            let beside = beside(reach);
            let names = |&at: &usize| {
                !running[at] && !captions[at] && pieces[at].letters < 30 && is_row(&pieces[at])
            };
            if beside.len() >= 2 && beside.iter().all(names) {
                *region = (beside.iter()).fold(*region, |all, &at| all.with(pieces[at].area));
            }
        }
    }
    // What stands on an equation's own line, and the limits over and under
    // its signs.
    for _ in 0..4 {
        let before = shown.clone();
        for region in &mut shown {
            for (piece, &running) in pieces.iter().zip(&running) {
                let level = piece.letters < 40
                    && piece.area.top < region.bottom - 0.3 * body
                    && region.top + 0.3 * body < piece.area.bottom;
                let reach = if level { 1.3 } else { 0.5 };
                if !piece.turned
                    && !running
                    && (level || piece.letters <= 3)
                    && piece.area.meets(&region.grown(reach * body))
                {
                    *region = region.with(piece.area);
                }
            }
        }
        merge(&mut shown, 1.0, 1.0);
        if shown == before {
            break;
        }
    }
    found.extend(shown);
    merge_unless(&mut found, 0.0, 0.0, between);
    found
}

/// Which column of text each piece is a line of, however narrow that is: one of
/// three lines or more in the size of the page's text, each under the other.
/// The lines of a newspaper are as short as the labels of a figure. The columns
/// are numbered from 1, and what is in none has a 0. So has a table's column of
/// numbers, and that of what its rows are called.
fn in_columns(text: &PageText, pieces: &[Piece], rules: &[Area], body: f64) -> Vec<usize> {
    // A number, or a word as short as "yes".
    let value: Vec<bool> = (pieces.iter())
        .map(|piece| {
            let said = &text.chars[piece.from..piece.to];
            piece.letters <= 4 || !said.iter().any(|c| c.is_alphabetic())
        })
        .collect();
    // Whether most of these lines are values, or have two values or more beside
    // them. A line drawn over the table or under it is over all of them.
    let of_a_table = |lines: &[usize]| {
        let whole = (lines.iter().map(|&at| pieces[at].area)).reduce(Area::with);
        let near: Vec<&Area> = (rules.iter())
            .filter(|rule| whole.is_some_and(|area| rule.meets(&area.grown(2.5 * body))))
            .collect();
        let named = |at: usize| {
            let line = &pieces[at];
            near.iter().any(|rule| {
                let under =
                    |area: &Area| area.left > rule.left - 5.0 && area.right < rule.right + 5.0;
                let values = (pieces.iter().zip(&value)).filter(|(piece, &value)| {
                    value && (piece.base - line.base).abs() < 0.3 * body && under(&piece.area)
                });
                under(&line.area) && values.count() >= 2
            })
        };
        lines.iter().filter(|&&at| value[at] || named(at)).count() * 2 >= lines.len()
    };
    let text = |piece: &Piece| !piece.turned && (piece.size - body).abs() < 0.1 * body;
    let follows = |over: &Piece, under: &Piece| {
        let (a, b) = (&over.area, &under.area);
        let level = |a: f64, b: f64| (a - b).abs() < 0.3 * body;
        (0.9 * body..1.6 * body).contains(&(under.base - over.base))
            && (level(a.left, b.left) || level(a.right, b.right))
    };
    let mut out = vec![0; pieces.len()];
    let mut seen: Vec<bool> = pieces.iter().map(|piece| !text(piece)).collect();
    for first in 0..pieces.len() {
        if std::mem::replace(&mut seen[first], true) {
            continue;
        }
        let mut lines = vec![first];
        let mut nth = 0;
        while let Some(&at) = lines.get(nth) {
            for other in 0..pieces.len() {
                let (one, two) = (&pieces[at], &pieces[other]);
                if !seen[other] && (follows(one, two) || follows(two, one)) {
                    seen[other] = true;
                    lines.push(other);
                }
            }
            nth += 1;
        }
        let letters: usize = lines.iter().map(|&at| pieces[at].letters).sum();
        if lines.len() >= 3 && letters >= 80 && !of_a_table(&lines) {
            lines.into_iter().for_each(|at| out[at] = first + 1);
        }
    }
    out
}

/// Large or bold type, which a figure under it does not take in.
fn is_heading(piece: &Piece, body: f64) -> bool {
    piece.size > 1.15 * body && piece.letters >= 4
        || piece.bold * 10 >= piece.letters * 9 && piece.letters >= 8 && piece.size >= 0.95 * body
}

/// How much of a piece may be in a picture before it is a part of that. A
/// photo may reach into the lines of a column beside it.
fn most_outside(column: usize) -> f64 {
    match column {
        0 => 0.35,
        _ => 0.8,
    }
}

/// Whether a picture of both areas would have lines of a column in it that
/// neither has.
fn column_between(pieces: &[Piece], column: &[usize], a: &Area, b: &Area) -> bool {
    let both = a.with(*b);
    pieces.iter().zip(column).any(|(piece, &column)| {
        let within = |area: &Area| piece.area.inside(area) > 0.35;
        column != 0 && within(&both) && !within(a) && !within(b)
    })
}

/// What the lines of a column run around, such as a quote or a list of prices:
/// type of another size, or type of any size with a line drawn over it and one
/// under it. It may stand in two columns, with the space between them right
/// through it, and is shown as it is printed. A caption is at a picture, which
/// the column runs around as well.
fn set_into_columns(
    pieces: &[Piece],
    column: &[usize],
    regions: &[Area],
    rules: &[Area],
    body: f64,
) -> Vec<Area> {
    let mut out: Vec<Area> = (pieces.iter())
        .filter(|piece| !piece.turned && (piece.size - body).abs() >= 0.1 * body)
        .map(|piece| piece.area)
        .collect();
    merge_unless(&mut out, 2.5 * body, 2.0 * body, |a, b| {
        column_between(pieces, column, a, b)
    });
    for over in rules {
        let level = |a: f64, b: f64| (a - b).abs() < 5.0;
        let ruled = (rules.iter())
            .filter(|under| level(under.left, over.left) && level(under.right, over.right))
            .filter(|under| under.top > over.bottom)
            .min_by(|a, b| a.top.total_cmp(&b.top))
            .map(|under| over.with(*under));
        // All that is between the two lines ends where they do.
        let within = |area: &Area| {
            let mut held = (pieces.iter())
                .filter(|piece| piece.area.meets(area))
                .peekable();
            held.peek().is_some() && held.all(|piece| piece.area.inside(area) > 0.9)
        };
        out.extend(ruled.filter(within));
    }
    out.retain(|area| {
        let lines = || pieces.iter().zip(column).filter(|(_, &column)| column != 0);
        let beside = lines().filter(|(line, _)| {
            let middle = (line.area.top + line.area.bottom) / 2.0;
            let apart = line.area.right <= area.left + 1.0 || area.right <= line.area.left + 1.0;
            (area.top..area.bottom).contains(&middle) && apart
        });
        // The columns with a line right over it or under it that is as wide as
        // those beside it are not.
        let whole = |from: f64, to: f64| -> Vec<usize> {
            lines()
                .filter(|(line, _)| {
                    let Area { left, right, .. } = line.area;
                    let shared = right.min(area.right) - left.max(area.left);
                    shared > 2.0 * body && (from..to).contains(&line.base)
                })
                .map(|(_, &column)| column)
                .collect()
        };
        let near = 4.0 * body;
        let over = whole(area.top - near, area.top + 0.5 * body);
        let under = whole(area.bottom, area.bottom + near);
        // An indented line after it may have begun another column.
        let around = |(_, of): (&Piece, &usize)| over.contains(of) || under.contains(of);
        area.height() > 2.0 * body
            && !regions
                .iter()
                .any(|region| region.meets(&area.grown(2.0 * body)))
            && !over.is_empty()
            && !under.is_empty()
            && { beside }.any(around)
    });
    // Large type between two lines has been found as both.
    merge(&mut out, 0.0, 0.0);
    out
}

/// The lines that are beside a photo in the rectangle around it, since they
/// follow its outline, each with the photo's place in `regions`. Nothing is
/// drawn behind them, and their column has lines outside of the rectangle.
fn lines_around(
    pieces: &[Piece],
    column: &[usize],
    regions: &[Area],
    rules: &[Area],
    ink: &Ink,
    paper: i32,
) -> Vec<(usize, usize)> {
    let mut widths: HashMap<usize, Area> = HashMap::new();
    for (piece, &of) in pieces.iter().zip(column) {
        let all = widths.entry(of).or_insert(piece.area);
        *all = all.with(piece.area);
    }
    let mut out = Vec::new();
    for (nth, region) in regions.iter().enumerate() {
        // The lines of a table are drawn as well, but they are few, or two of
        // them are as long as it is wide.
        let (all, drawn) = ink.drawn(*region, paper);
        let across =
            |rule: &&Area| rule.inside(region) > 0.9 && rule.width() > 0.8 * region.width();
        if drawn * 25 < all || rules.iter().filter(across).count() >= 2 {
            continue;
        }
        let within = |at: &usize| pieces[*at].area.inside(region) > most_outside(column[*at]);
        let (inside, outside): (Vec<usize>, Vec<usize>) =
            ((0..pieces.len()).filter(|&at| column[at] != 0)).partition(within);
        let clear = |at: &&usize| {
            let (all, drawn) = ink.drawn(pieces[**at].area, paper);
            drawn * 20 < all
        };
        // The photo is behind the text if it is behind more than a few lines.
        let of = |at: usize| (inside.iter()).filter(move |&&other| column[other] == column[at]);
        let mut found: Vec<usize> = (inside.iter().copied())
            .filter(|&at| outside.iter().any(|&other| column[other] == column[at]))
            .filter(|&at| of(at).filter(clear).count() * 5 >= of(at).count() * 4)
            .collect();
        // A narrow line has wide spaces, and what is after one of those is a
        // piece of its own. It is no wider than its column, as a caption beside
        // the line would be.
        let level = |&&at: &&usize| {
            pieces[at].area.top < region.bottom && region.top < pieces[at].area.bottom
        };
        let mut rows: Vec<(usize, Area)> = (outside.iter().chain(&found).filter(level))
            .map(|&at| (at, widths[&column[at]]))
            .collect();
        while let Some((last, width)) = rows.pop() {
            let next: Vec<usize> = (0..pieces.len())
                .filter(|&at| {
                    let (one, two) = (&pieces[last], &pieces[at]);
                    let gap = (two.area.left - one.area.right).max(one.area.left - two.area.right);
                    column[at] == 0
                        && !two.turned
                        && (one.base - two.base).abs() < 0.1 * one.size
                        && (one.size - two.size).abs() < 0.1 * one.size
                        && gap < 4.0 * one.size
                        && two.area.left > width.left - 1.0
                        && two.area.right < width.right + 1.0
                        && within(&at)
                        && clear(&&at)
                        && !found.contains(&at)
                })
                .collect();
            found.extend(&next);
            rows.extend(next.into_iter().map(|at| (at, width)));
        }
        out.extend(found.into_iter().map(|at| (at, nth)));
    }
    out
}

/// **What the rows of a table are called**, where a cell beside the name has
/// several lines: those are a column of text, and the name would be read as the
/// beginning of its first sentence. So the name is a line of its own here, and is
/// read before the cell. A bullet or a number begins an item of a list, and stays.
fn names_apart(
    items: Vec<Item>,
    pieces: &[Piece],
    column: &[usize],
    text: &PageText,
    body: f64,
) -> Vec<Item> {
    let left_of = |of: usize| {
        let lines = pieces
            .iter()
            .zip(column)
            .filter(|(_, &column)| column == of);
        lines
            .map(|(line, _)| line.area.left)
            .fold(f64::MAX, f64::min)
    };
    // How many pieces of a line are the name.
    let names: Vec<usize> = (items.iter())
        .map(|item| {
            let Item::Line(line) = item else { return 0 };
            let cell = line.pieces.iter().position(|&at| column[at] != 0);
            let Some(cell) = cell.filter(|&cell| cell > 0) else {
                return 0;
            };
            let (first, last) = (&pieces[line.pieces[0]], &pieces[line.pieces[cell - 1]]);
            let apart = left_of(column[line.pieces[cell]]) - last.area.right > 0.6 * body;
            let listed =
                text.chars[first.from] == '[' || mark_in(text, first.from, first.to).is_some();
            if apart && !listed {
                cell
            } else {
                0
            }
        })
        .collect();
    let mut out = Vec::new();
    for (nth, item) in items.into_iter().enumerate() {
        // Lines with a name each are rows of one line, which are read across.
        let named = |nth: usize| names.get(nth).is_some_and(|&name| name > 0);
        let alone = named(nth) && !named(nth + 1) && !named(nth.wrapping_sub(1));
        match item {
            Item::Line(line) if alone => {
                let (name, cell) = line.pieces.split_at(names[nth]);
                for part in [name, cell] {
                    let unit = |&at: &usize| Unit {
                        area: pieces[at].area,
                        letters: pieces[at].letters,
                        piece: Some(at),
                        code: false,
                    };
                    let units: Vec<Unit> = part.iter().map(unit).collect();
                    out.extend(lines_of(&units, pieces));
                }
            }
            item => out.push(item),
        }
    }
    out
}

/// The columns that share a line in one of the `parts` of a page, which would
/// then be read across both.
fn mixed_columns(parts: &[Vec<Unit>], pieces: &[Piece], column: &[usize], body: f64) -> Vec<usize> {
    let mut out = Vec::new();
    for item in parts.iter().flat_map(|part| lines_of(part, pieces)) {
        let Item::Line(line) = item else { continue };
        for two in line.pieces.windows(2) {
            let (left, right) = (two[0], two[1]);
            let gap = pieces[right].area.left - pieces[left].area.right;
            let both = [column[left], column[right]];
            if gap > 0.6 * body && !both.contains(&0) && both[0] != both[1] {
                out.extend(both);
            }
        }
    }
    out
}

/// Makes one of every two areas no further apart than `across` and `down`.
fn merge(areas: &mut Vec<Area>, across: f64, down: f64) {
    merge_unless(areas, across, down, |_, _| false);
}

/// The same, but for two that are to stay `apart`.
fn merge_unless(
    areas: &mut Vec<Area>,
    across: f64,
    down: f64,
    apart: impl Fn(&Area, &Area) -> bool,
) {
    let mut at = 0;
    while at < areas.len() {
        let reach = Area {
            left: areas[at].left - across,
            right: areas[at].right + across,
            top: areas[at].top - down,
            bottom: areas[at].bottom + down,
        };
        // One before it as well: that one was out of reach until this one
        // grew. No two of those before it reach each other.
        match (0..areas.len()).find(|&other| {
            other != at && areas[other].meets(&reach) && !apart(&areas[at], &areas[other])
        }) {
            Some(other) => {
                areas[at] = areas[at].with(areas[other]);
                areas.remove(other);
                at -= (other < at) as usize;
            }
            None => at += 1,
        }
    }
}

/// What is put in order: a piece of a line, or a picture.
#[derive(Clone, Copy, Debug)]
struct Unit {
    area: Area,
    letters: usize,
    piece: Option<usize>,
    /// It is a line of a program, or a part of one.
    code: bool,
}

impl Unit {
    /// Whether it is a picture too tall for an equation.
    fn is_photo(&self) -> bool {
        self.piece.is_none() && self.area.height() >= 60.0
    }
}

/// How many times a page is taken apart into columns, at most. A newspaper's
/// page with three articles and a column beside them takes about ten.
const DEEPEST: usize = 20;

/// **The columns of a part of the page, left to right, and what stands above
/// and below them**, taken apart again and again until each part is one
/// column. `known` are the gutters of what this was a part of. A few lines
/// that a photo or a title has cut off have too few letters to show a gutter.
/// `insets` are the photos that were taken out, since columns go on under them.
fn columns(
    mut units: Vec<Unit>,
    body: f64,
    known: &[f64],
    insets: &[Area],
    depth: usize,
    out: &mut Vec<Vec<Unit>>,
) {
    if units.is_empty() {
        return;
    }
    // The bands of the page between which nothing stands, from the top. A
    // figure across the page may reach a hair into the lines over and under
    // it, and one band of them all would have no place for a gutter.
    let reach = |unit: &Unit| match unit.piece {
        Some(_) => unit.area,
        None => Area {
            top: unit.area.top + 0.25 * body,
            bottom: unit.area.bottom - 0.25 * body,
            ..unit.area
        },
    };
    units.sort_by(|a, b| reach(a).top.total_cmp(&reach(b).top));
    let mut bands: Vec<(Area, Vec<Unit>)> = Vec::new();
    for unit in units.iter() {
        let here = reach(unit);
        match bands.last_mut() {
            Some((area, held)) if here.top < area.bottom => {
                *area = area.with(here);
                held.push(*unit);
            }
            _ => bands.push((here, vec![*unit])),
        }
    }
    let whole = units
        .iter()
        .skip(1)
        .fold(units[0].area, |all, unit| all.with(unit.area));
    // A photo may reach a little into the space between two columns.
    let into = |unit: &Unit| if unit.is_photo() { 0.8 * body } else { 0.0 };
    let sides = |band: &[Unit], at: f64| -> Option<(usize, usize)> {
        let (mut left, mut right) = (0, 0);
        for unit in band {
            if unit.area.right - into(unit) <= at {
                left += unit.letters;
            } else if unit.area.left + into(unit) >= at {
                right += unit.letters;
            } else {
                return None;
            }
        }
        Some((left, right))
    };
    // Where a gutter may be: the middle of every space between two units
    // of a band.
    let mut tried: Vec<f64> = Vec::new();
    for (_, band) in &bands {
        let mut across: Vec<&Unit> = band.iter().collect();
        across.sort_by(|a, b| a.area.left.total_cmp(&b.area.left));
        let mut right = f64::MAX;
        for unit in across {
            let gap = unit.area.left - right;
            if gap > 0.6 * body {
                tried.push(right + gap / 2.0);
            }
            right = if right == f64::MAX {
                unit.area.right
            } else {
                right.max(unit.area.right)
            };
        }
    }
    tried.sort_by(f64::total_cmp);
    tried.dedup_by(|a, b| (*a - *b).abs() < 1.5);
    tried.extend(known);
    // A band with nothing but code on both sides may be a row of a program's
    // output, whose gaps are between the cells of a table and are no gutter.
    let score = |at: f64| -> usize {
        let (mut left, mut right) = (0usize, 0usize);
        for (_, band) in &bands {
            if band.iter().all(|unit| unit.code) {
                continue;
            }
            if let Some((l, r)) = sides(band, at).filter(|&(l, r)| l > 0 && r > 0) {
                left += l;
                right += r;
            }
        }
        left.min(right)
    };
    let crosses = |unit: &Unit, at: f64| {
        unit.area.left + into(unit) < at && at < unit.area.right - into(unit)
    };
    // How many letters a gutter needs on both of its sides.
    let needed = |at: f64| if known.contains(&at) { 20 } else { 80 };
    let gutters: Vec<(usize, f64)> = (tried.iter())
        .map(|&at| (score(at), at))
        .filter(|&(score, at)| score >= needed(at))
        .collect();
    // Those that more text is beside than across, not counting headings and
    // pictures. In a column that runs over one, a wide space between two words
    // could pass for it.
    let shown: Vec<f64> = (gutters.iter())
        .filter(|&&(score, at)| {
            let across = (units.iter()).filter(|unit| {
                unit.piece.is_some() && unit.area.height() < 1.15 * body && crosses(unit, at)
            });
            across.map(|unit| unit.letters).sum::<usize>() < score
        })
        .map(|&(_, at)| at)
        .collect();
    // A heading or a picture over some of the columns, under a clear space
    // across the page that ends other columns, begins another article. The one
    // above it is read to its end first.
    let begins = |nth: &usize| {
        let (area, band) = &bands[*nth];
        let over = bands[nth - 1].0.bottom;
        let photo = |inset: &Area| {
            let across = inset.left < whole.right && whole.left < inset.right;
            across && inset.top < area.top && over < inset.bottom
        };
        area.top - over > 0.8 * body
            && !insets.iter().any(photo)
            && tried.iter().any(|&at| {
                let above = bands[..*nth].iter().filter_map(|(_, band)| sides(band, at));
                (band.iter())
                    .filter(|unit| {
                        unit.is_photo() || unit.piece.is_some() && unit.area.height() > 1.4 * body
                    })
                    .any(|unit| crosses(unit, at))
                    && above.map(|(left, right)| left.min(right)).sum::<usize>() >= 80
            })
    };
    if let Some(nth) = (1..bands.len()).find(begins).filter(|_| depth < DEEPEST) {
        let below: Vec<Unit> = (bands.drain(nth..)).flat_map(|(_, band)| band).collect();
        let above: Vec<Unit> = bands.into_iter().flat_map(|(_, band)| band).collect();
        columns(above, body, &shown, insets, depth + 1, out);
        columns(below, body, &shown, insets, depth + 1, out);
        return;
    }
    // How many letters are beside something that is across a gutter, such as a
    // title over some of the columns. To part the page there would end the
    // columns those are in.
    let torn = |at: f64, photos: bool| -> usize {
        (bands.iter())
            .filter(|(_, band)| band.iter().any(|unit| crosses(unit, at)))
            .flat_map(|(_, band)| band.iter().filter(|unit| !crosses(unit, at)))
            .filter(|unit| photos || !unit.is_photo())
            .map(|unit| unit.letters)
            .sum()
    };
    let best = (gutters.into_iter())
        .filter(|(_, at)| {
            let least = (0.13 * whole.width()).max(5.0 * body);
            at - whole.left > least && whole.right - at > least && depth < DEEPEST
        })
        // A date in the running head may be beside what is across, or a photo
        // beside the title. Those are no columns.
        .map(|(score, at)| {
            let none = torn(at, false) < 40;
            ((none, score as isize - torn(at, true) as isize), at)
        })
        .max_by(|a, b| a.0.cmp(&b.0).then(b.1.total_cmp(&a.1)));
    let Some((_, gutter)) = best else {
        out.push(units);
        return;
    };
    // The stretches of bands the gutter runs through.
    let parted: Vec<Option<(usize, usize)>> =
        bands.iter().map(|(_, band)| sides(band, gutter)).collect();
    let mut at = 0;
    let mut alone: Vec<Unit> = Vec::new();
    while at < bands.len() {
        let mut end = at;
        while end < bands.len() && parted[end].is_some() {
            end += 1;
        }
        // A line on the left alone at the start of a stretch is the end of
        // what stands above the columns, or a heading over them.
        let mut from = at;
        while from < end && parted[from].is_some_and(|(_, right)| right == 0) {
            from += 1;
        }
        // Many of them are columns, and those on the right begin further down.
        if from > at && bands[from - 1].0.bottom - bands[at].0.top > 5.0 * body {
            from = at;
        }
        // So is a line on the right alone, if it is nearer to what is above
        // it than to what is below.
        while from > 0
            && from + 1 < end
            && parted[from].is_some_and(|(left, _)| left == 0)
            && bands[from].0.top - bands[from - 1].0.bottom
                < bands[from + 1].0.top - bands[from].0.bottom
        {
            from += 1;
        }
        let both: usize = (from..end)
            .filter_map(|band| parted[band])
            .map(|(left, right)| left.min(right))
            .sum();
        if from == end || both < needed(gutter).min(40) {
            // No columns here: the stretch, and the band after it that the
            // gutter does not run through.
            let end = (end + 1).min(bands.len());
            alone.extend(
                bands[at..end]
                    .iter()
                    .flat_map(|(_, band)| band.iter().copied()),
            );
            at = end;
            continue;
        }
        alone.extend(
            bands[at..from]
                .iter()
                .flat_map(|(_, band)| band.iter().copied()),
        );
        columns(
            std::mem::take(&mut alone),
            body,
            &shown,
            insets,
            depth + 1,
            out,
        );
        let (left, right): (Vec<Unit>, Vec<Unit>) = (bands[from..end].iter())
            .flat_map(|(_, band)| band.iter().copied())
            .partition(|unit| unit.area.right - into(unit) <= gutter);
        columns(left, body, &shown, insets, depth + 1, out);
        columns(right, body, &shown, insets, depth + 1, out);
        at = end;
    }
    if alone.len() < units.len() {
        columns(alone, body, &shown, insets, depth + 1, out);
    } else {
        out.push(alone);
    }
}

/// **Short texts beside each other**, as the entries of a timeline are: the
/// place of each row of them, and its texts from left to right. They have too
/// few letters for `columns` to go by, so a row is a single unit there. `part` is
/// the part of the page that they would be read across in, and `units` all of
/// the page. The file has the texts one after the other. It mostly has a table line
/// by line, and one that it has column by column is told by its cells.
fn short_texts(
    part: &[Unit],
    units: &[Unit],
    pieces: &[Piece],
    column: &[usize],
    text: &PageText,
    body: f64,
) -> Vec<(Area, Vec<Vec<Unit>>)> {
    let mut lines: Vec<(usize, Unit)> = (part.iter())
        .filter_map(|unit| Some((unit.piece?, *unit)))
        .filter(|&(at, _)| column[at] == 0)
        .collect();
    lines.sort_by_key(|&(at, _)| at);
    let around = |lines: &[Unit]| lines.iter().map(|unit| unit.area).reduce(Area::with);
    let over = |a: &Area, b: &Area| a.left < b.right && b.left < a.right;
    let level = |a: &Area, b: &Area| a.top < b.bottom && b.top < a.bottom;
    // The lines that follow each other in the file, each under the last.
    let mut texts: Vec<Vec<Unit>> = Vec::new();
    let mut last: Option<usize> = None;
    for (at, unit) in lines {
        let goes_on = last.is_some_and(|last| {
            let (one, two) = (&pieces[last], &pieces[at]);
            let down = (0.5 * one.size..2.0 * one.size).contains(&(two.base - one.base));
            last + 1 == at && down && over(&one.area, &two.area)
        });
        match texts.last_mut().filter(|_| goes_on) {
            Some(lines) => lines.push(unit),
            None => texts.push(vec![unit]),
        }
        last = Some(at);
    }
    let mut texts: Vec<(Area, Vec<Unit>)> = (texts.into_iter())
        .filter_map(|lines| Some((around(&lines)?, lines)))
        .collect();
    // Three lines or more of words, and not the column of a table.
    let long = |lines: &[Unit]| {
        let letters: usize = lines.iter().map(|unit| unit.letters).sum();
        let words = (lines.iter().filter_map(|unit| unit.piece))
            .flat_map(|at| &text.chars[pieces[at].from..pieces[at].to])
            .filter(|c| c.is_alphabetic());
        lines.len() >= 3 && letters >= 8 * lines.len() && words.count() * 2 > letters
    };
    let near = |a: &Area, b: &Area| level(a, b) && a.meets(&b.grown(5.0 * body));
    // Cells begin right under each other and are level with those beside them.
    // None of them goes on in the next one, as a sentence does.
    let table = |texts: &[(Area, Vec<Unit>)]| {
        let base = |unit: &Unit| unit.piece.map_or(0.0, |at| pieces[at].base);
        let small =
            |unit: &Unit| (unit.piece).is_some_and(|at| text.chars[pieces[at].from].is_lowercase());
        let most = texts.iter().max_by_key(|(_, lines)| lines.len());
        texts.iter().all(|(area, lines)| {
            lines
                .iter()
                .all(|line| (line.area.left - area.left).abs() < 3.0)
                && !lines.iter().skip(1).any(small)
                && lines.iter().all(|line| {
                    let beside = |other: &Unit| (base(other) - base(line)).abs() < 0.3 * body;
                    most.is_some_and(|(_, lines)| lines.iter().any(beside))
                })
        })
    };
    let mut out = Vec::new();
    while let Some(seed) = (0..texts.len()).find(|&one| {
        long(&texts[one].1)
            && (texts.iter()).any(|(area, lines)| {
                long(lines) && near(area, &texts[one].0) && !over(area, &texts[one].0)
            })
    }) {
        let (mut row, lines) = texts.swap_remove(seed);
        let mut beside = vec![(row, lines)];
        // One further away is in the row as well, or it would be read after it.
        while let Some(next) = texts.iter().position(|(area, _)| level(area, &row)) {
            let (area, lines) = texts.swap_remove(next);
            row = row.with(area);
            // What is under another text is a part of it.
            match beside.iter_mut().find(|(other, _)| over(other, &area)) {
                Some((other, held)) => {
                    *other = other.with(area);
                    held.extend(lines);
                }
                None => beside.push((area, lines)),
            }
        }
        let of_the_row = |unit: &Unit| {
            let mut held = beside.iter().flat_map(|(_, lines)| lines);
            unit.piece.is_some() && held.any(|line| line.piece == unit.piece)
        };
        let other = |unit: &&Unit| unit.area.meets(&row) && !of_the_row(unit);
        if units.iter().any(|unit| other(&unit)) || table(&beside) {
            continue;
        }
        beside.sort_by(|a, b| a.0.left.total_cmp(&b.0.left));
        out.push((row, beside.into_iter().map(|(_, lines)| lines).collect()));
    }
    out.sort_by(|a: &(Area, _), b| a.0.top.total_cmp(&b.0.top));
    out
}

/// **The photos that columns go on under**, each row of them with its caption,
/// taken out of `units`. Photos over some of the columns, or over a part of
/// their width, cut each of those in two, and its text goes on under them.
/// That there is text beside the photos shows it. Those with none beside them
/// stay, since the text over them may be read to its end before the text
/// under them.
fn insets(units: &mut Vec<Unit>, body: f64) -> Vec<Vec<Unit>> {
    let mut out = Vec::new();
    while let Some(mut held) = (0..units.len())
        .filter(|&at| units[at].is_photo())
        .find_map(|at| inset(units, at, body))
    {
        held.sort_unstable();
        out.push(
            (held.into_iter().rev())
                .map(|at| units.remove(at))
                .collect(),
        );
    }
    out
}

/// The photo at `seed` with its caption and the photos beside it, if columns
/// go on under it.
fn inset(units: &[Unit], seed: usize, body: f64) -> Option<Vec<usize>> {
    let near = 5.0 * body;
    let middle = |unit: &Unit| (unit.area.top + unit.area.bottom) / 2.0;
    let crosses = |unit: &Unit, x: f64| unit.area.left < x && x < unit.area.right;
    let level = |a: &Area, b: &Area| a.top < b.bottom && b.top < a.bottom;
    let over = |unit: &Unit, area: &Area| {
        unit.area.right.min(area.right) - unit.area.left.max(area.left) > body
    };
    let lines = || units.iter().filter(|unit| unit.piece.is_some());
    // Where the space between two of the columns may be: right after a line
    // over the photo or under it.
    let Area { top, bottom, .. } = units[seed].area;
    let above: Vec<&Unit> = (lines())
        .filter(|line| (top - near..top).contains(&middle(line)))
        .collect();
    let mut gutters: Vec<f64> = (lines())
        .filter(|line| (top - near..bottom + 2.0 * near).contains(&middle(line)))
        .map(|line| line.area.right + 0.3 * body)
        .collect();
    gutters.sort_by(f64::total_cmp);
    gutters.dedup_by(|a, b| (*a - *b).abs() < 0.1 * body);
    gutters.into_iter().find_map(|gutter| {
        let mut held = vec![seed];
        let mut area = units[seed].area;
        // A line right under the photo is its caption if it is across the
        // space between the columns, or if nothing is beside it and it is
        // apart from what is under it. Every photo that the caption is under
        // belongs to it.
        let mut foot = bottom;
        while let Some(at) = (0..units.len()).find(|at| {
            let unit = &units[*at];
            if held.contains(at) || !over(unit, &area) {
                return false;
            }
            if unit.piece.is_none() {
                let above = unit.area.bottom < foot + 2.0 * body;
                return unit.is_photo() && level(&unit.area, &area) && above;
            }
            let gap = unit.area.top - foot;
            let alone = || {
                let others = || lines().filter(|other| over(other, &area));
                let under = (others())
                    .map(|other| other.area.top - unit.area.bottom)
                    .filter(|under| *under > -0.25 * body)
                    .fold(f64::MAX, f64::min);
                others()
                    .filter(|other| level(&other.area, &unit.area))
                    .count()
                    == 1
                    && gap.max(0.6 * body) < under
            };
            gap > -0.5 * body
                && unit.area.bottom < bottom + near
                && (crosses(unit, gutter) || gap < 2.0 * body && alone())
        }) {
            area = area.with(units[at].area);
            foot = area.bottom;
            held.push(at);
        }
        // What the next line follows closely is no caption but the text.
        let follows = |said: &Unit| {
            let apart = |line: &Unit| line.area.top - foot;
            lines().any(|line| {
                over(line, &said.area) && (-0.25 * body..0.6 * body).contains(&apart(line))
            })
        };
        let mut said = held.iter().map(|&at| &units[at]);
        if said.any(|unit| unit.piece.is_some() && follows(unit)) {
            return None;
        }
        // A column that the photo reaches into by a hair counts as well.
        let parted = |rows: std::ops::Range<f64>| {
            let rows: Vec<&Unit> = (lines())
                .filter(|line| rows.contains(&middle(line)))
                .filter(|line| line.area.left < area.right && area.left < line.area.right)
                .collect();
            rows.iter().any(|line| line.area.right <= gutter)
                && rows.iter().any(|line| line.area.left >= gutter)
                && !rows.iter().any(|line| crosses(line, gutter))
        };
        // Whether there is text beside the photo from its top to its foot.
        let beside = |on_side: &dyn Fn(&Area) -> bool| {
            (0..((bottom - top) / near).max(1.0) as usize).all(|nth| {
                let from = top + nth as f64 * near;
                lines()
                    .any(|line| (from..from + near).contains(&middle(line)) && on_side(&line.area))
            })
        };
        // No line over it runs across the space between the columns, but a
        // heading may. The photo may also be where one of them begins.
        let begins = (above.iter().filter(|line| over(line, &area)))
            .all(|line| !crosses(line, gutter) || line.area.height() > 1.15 * body);
        let goes_on = held.iter().any(|&at| crosses(&units[at], gutter))
            && begins
            && parted(area.bottom..area.bottom + near)
            && (beside(&|line| (area.left - 2.0 * near..=area.left).contains(&line.right))
                || beside(&|line| (area.right..=area.right + 2.0 * near).contains(&line.left)));
        goes_on.then_some(held)
    })
}

/// A line of one column.
#[derive(Clone, Debug)]
struct Line {
    pieces: Vec<usize>,
    area: Area,
    base: f64,
    size: f64,
    letters: usize,
    bold: bool,
    italic: bool,
}

enum Item {
    Line(Line),
    Picture(Area),
}

/// The lines and the pictures of a column, from the top.
fn lines_of(units: &[Unit], pieces: &[Piece]) -> Vec<Item> {
    let mut out: Vec<Item> = Vec::new();
    let mut at: Vec<usize> = units.iter().filter_map(|unit| unit.piece).collect();
    at.sort_by(|&a, &b| pieces[a].base.total_cmp(&pieces[b].base));
    let mut lines: Vec<Line> = Vec::new();
    for at in at {
        let piece = &pieces[at];
        let level = lines.iter_mut().rev().take(3).find(|line| {
            (line.base - piece.base).abs() < 0.45 * line.size.max(piece.size)
                && line.pieces.iter().all(|&other| {
                    let other = &pieces[other].area;
                    other.right <= piece.area.left + 1.0 || piece.area.right <= other.left + 1.0
                })
        });
        match level {
            Some(line) => {
                line.pieces.push(at);
                line.area = line.area.with(piece.area);
                if piece.letters > line.letters {
                    (line.size, line.base) = (piece.size, piece.base);
                }
                line.letters += piece.letters;
                line.bold &= piece.bold * 10 >= piece.letters * 9;
                line.italic &= piece.italic * 10 >= piece.letters * 7;
            }
            None => lines.push(Line {
                pieces: vec![at],
                area: piece.area,
                base: piece.base,
                size: piece.size,
                letters: piece.letters,
                bold: piece.bold * 10 >= piece.letters * 9,
                italic: piece.italic * 10 >= piece.letters * 7,
            }),
        }
    }
    for line in &mut lines {
        line.pieces
            .sort_by(|&a, &b| pieces[a].area.left.total_cmp(&pieces[b].area.left));
    }
    out.extend(lines.into_iter().map(Item::Line));
    let pictures = units.iter().filter(|unit| unit.piece.is_none());
    out.extend(pictures.map(|unit| Item::Picture(unit.area)));
    let top = |item: &Item| match item {
        Item::Line(line) => line.area.top,
        Item::Picture(area) => area.top,
    };
    out.sort_by(|a, b| top(a).total_cmp(&top(b)));
    out
}

/// Three lines or more that each have three pieces apart from one another,
/// beginning at the same places, are a table with no rules.
fn unruled_tables(items: Vec<Item>, pieces: &[Piece]) -> Vec<Item> {
    let cells = |item: &Item| match item {
        Item::Line(line) if line.pieces.len() >= 3 => Some(line.clone()),
        _ => None,
    };
    let aligned = |a: &Line, b: &Line| {
        let starts = |line: &Line| -> Vec<f64> {
            (line.pieces.iter())
                .flat_map(|&at| [pieces[at].area.left, pieces[at].area.right])
                .collect()
        };
        let other = starts(b);
        let same = (starts(a).iter())
            .filter(|x| other.iter().any(|y| (*x - y).abs() < 3.0))
            .count();
        same >= 3
    };
    let mut out: Vec<Item> = Vec::new();
    let mut run: Vec<Line> = Vec::new();
    let close = |run: &mut Vec<Line>, out: &mut Vec<Item>| {
        if run.len() >= 3 {
            let area = run
                .iter()
                .skip(1)
                .fold(run[0].area, |all, line| all.with(line.area));
            out.push(Item::Picture(area.grown(1.0)));
            run.clear();
        } else {
            out.extend(run.drain(..).map(Item::Line));
        }
    };
    for item in items {
        match cells(&item) {
            Some(line) if run.last().is_none_or(|last| aligned(last, &line)) => run.push(line),
            Some(line) => {
                close(&mut run, &mut out);
                run.push(line);
            }
            None => {
                close(&mut run, &mut out);
                out.push(item);
            }
        }
    }
    close(&mut run, &mut out);
    out
}

/// Whether all of a piece is in a typewriter's font.
fn is_code(text: &PageText, set: &[Set], piece: &Piece) -> bool {
    (piece.from..piece.to)
        .filter(|&at| text.boxes[at].width > 0.0 && !text.chars[at].is_whitespace())
        .all(|at| set[at].is(Set::MONO))
}

/// Lines of a program are shown as they are printed, since where they end and
/// how far they are set in are part of what they say.
fn programs(items: Vec<Item>, text: &PageText, set: &[Set], pieces: &[Piece]) -> Vec<Item> {
    let mono = |line: &Line| (line.pieces.iter()).all(|&at| is_code(text, set, &pieces[at]));
    let mut out: Vec<Item> = Vec::new();
    let mut last = false;
    for item in items {
        let line = match &item {
            Item::Line(line) if mono(line) => line,
            _ => {
                last = false;
                out.push(item);
                continue;
            }
        };
        let (area, size) = (line.area, line.size);
        match out.last_mut() {
            Some(Item::Picture(above)) if last && area.top - above.bottom < 1.2 * size => {
                *above = above.with(area);
            }
            _ => out.push(Item::Picture(area)),
        }
        last = true;
    }
    out
}

/// A paragraph being put together from its lines.
struct Paragraph {
    lines: Vec<Line>,
    picture: Option<Area>,
}

/// What an item of a list begins with: its bullet, or the signs around its
/// number, and that number, which is 0 for a bullet.
type Mark = (String, u32);

/// A bullet or a number that begins an item of a list.
fn begins_an_item(text: &PageText, line: &Line, pieces: &[Piece]) -> bool {
    mark_of(text, line, pieces).is_some()
}

fn mark_of(text: &PageText, line: &Line, pieces: &[Piece]) -> Option<Mark> {
    let first = &pieces[line.pieces[0]];
    mark_in(text, first.from, first.to)
}

/// The mark that the characters from `from` to `to` begin with.
fn mark_in(text: &PageText, from: usize, to: usize) -> Option<Mark> {
    let word: String = (from..to)
        .map(|at| text.chars[at])
        .take_while(|c| !c.is_whitespace())
        .take(6)
        .collect();
    let bullet = matches!(
        word.as_str(),
        "\u{2022}"
            | "\u{25cf}"
            | "\u{25aa}"
            | "\u{25e6}"
            | "\u{2013}"
            | "\u{2014}"
            | "\u{2023}"
            | "\u{25a0}"
            | "\u{2219}"
            | "\u{b7}"
            | "-"
            | "*"
    );
    if bullet || drawn_bullet(text, from) {
        return Some((word, 0));
    }
    let inner = word.trim_start_matches(['(', '[']);
    let bare = inner.trim_end_matches([')', '.', ']']);
    let one = bare.chars().next().filter(|_| bare.len() < inner.len())?;
    let (kind, number) = match one {
        '0'..='9' if bare.len() <= 3 => ("1", bare.parse().ok()?),
        'a'..='z' if bare.len() == 1 && inner != word => ("a", one as u32),
        'A'..='Z' if bare.len() == 1 && inner != word => ("A", one as u32),
        _ => return None,
    };
    Some((word.replacen(bare, kind, 1), number))
}

/// **How many items of lists each paragraph of a column is inside of.** A
/// paragraph is its left edge, and its mark if it begins an item. `None` is
/// what stands apart from the text, such as a caption, and is in no list.
///
/// `inside` has the items that the column before ended in, and has those of
/// this one afterwards. The list goes on here if the first item is the next
/// after one of them. Their edges are then moved to where they are in this
/// column.
fn depths(
    column: &[Option<(f64, Option<Mark>)>],
    inside: &mut Vec<(f64, Mark)>,
    body: f64,
) -> Vec<usize> {
    let said = || column.iter().flatten();
    let moved = (said().position(|(_, mark)| mark.is_some())).and_then(|nth| {
        let (left, mark) = said().nth(nth)?;
        let (signs, number) = mark.as_ref()?;
        // Text further out ends the list.
        if said().take(nth).any(|(before, _)| before < left) {
            return None;
        }
        let follows = |(_, (other, last)): &&(f64, Mark)| {
            other == signs && (*number == 0 || *number == last + 1)
        };
        Some(left - inside.iter().rfind(follows)?.0)
    });
    match moved {
        Some(by) => inside.iter_mut().for_each(|(edge, _)| *edge += by),
        None if said().next().is_none() => {}
        None => inside.clear(),
    }
    (column.iter())
        .map(|paragraph| {
            let Some((left, mark)) = paragraph else {
                return 0;
            };
            inside.retain(|(edge, _)| *left > edge + 0.5 * body);
            inside.extend(mark.clone().map(|mark| (*left, mark)));
            inside.len().saturating_sub(1)
        })
        .collect()
}

/// The items of lists that a page ends in, for a list that goes on on the
/// next one. Only its text is known, and what of it is `left_out`, so a
/// footnote in the way hides the list.
fn unfinished(text: &PageText, left_out: &[bool], body: f64) -> Vec<(f64, Mark)> {
    let mut inside = Vec::new();
    let mut column = Vec::new();
    let mut above = f64::MIN;
    let mut to = 0;
    for line in text.chars.split_inclusive(|c| matches!(c, '\r' | '\n')) {
        let from = to;
        to += line.len();
        let shown = |at: &usize| {
            !left_out[*at] && text.boxes[*at].width > 0.0 && !text.chars[*at].is_whitespace()
        };
        let Some(first) = (from..to).find(shown) else {
            continue;
        };
        let glyph = text.glyph(first);
        // Further up the page is the next column.
        if glyph.top < above - 2.0 * body {
            depths(&column, &mut inside, body);
            column.clear();
        }
        above = glyph.top;
        let mark = mark_in(text, first, to);
        // The second line of an item may begin where its first one does.
        let room = if mark.is_some() { 0.0 } else { body };
        column.push(Some((glyph.left + room, mark)));
    }
    depths(&column, &mut inside, body);
    inside
}

/// What stands between an entry of a table of contents and its number.
enum Leader {
    Dots,
    Gap,
}

/// The paragraphs in the lines of a column. `insets` are the photos on the
/// page, which may take a part of its width.
fn paragraphs(
    text: &PageText,
    items: Vec<Item>,
    pieces: &[Piece],
    insets: &[Area],
) -> Vec<Paragraph> {
    let lines: Vec<&Line> = (items.iter())
        .filter_map(|item| match item {
            Item::Line(line) => Some(line),
            Item::Picture(_) => None,
        })
        .collect();
    // The usual distance from line to line, for each line's size.
    let mut leads: Vec<f64> = (lines.windows(2))
        .filter(|two| (two[0].size - two[1].size).abs() < 0.1 * two[0].size)
        .map(|two| (two[1].base - two[0].base) / two[0].size)
        .filter(|lead| (0.8..2.6).contains(lead))
        .collect();
    leads.sort_by(f64::total_cmp);
    let lead = leads.get(leads.len() * 2 / 5).copied().unwrap_or(1.25);
    // The photo a line is beside, if there is one that takes a part of the
    // column's width.
    let left = lines
        .iter()
        .map(|line| line.area.left)
        .fold(f64::MAX, f64::min);
    let right = lines
        .iter()
        .map(|line| line.area.right)
        .fold(f64::MIN, f64::max);
    let beside = |line: &Line| {
        insets.iter().position(|area| {
            let level = area.top < line.area.bottom && line.area.top < area.bottom;
            level && area.left < right && left < area.right
        })
    };
    // Lines that follow the outline of a photo begin and end anywhere.
    let outlined = |line: &Line| insets.iter().any(|area| line.area.inside(area) > 0.1);
    // How far to the right a column's long lines go.
    let right_of = |line: &Line| {
        (lines.iter())
            .filter(|other| beside(other) == beside(line))
            .filter(|other| (other.size - line.size).abs() < 0.12 * line.size)
            .filter(|other| (other.base - line.base).abs() < 14.0 * line.size)
            .map(|other| other.area.right)
            .fold(line.area.right, f64::max)
    };
    let first_word = |line: &Line| {
        let piece = &pieces[line.pieces[0]];
        let mut end = piece.from;
        while end + 1 < piece.to && !text.chars[end + 1].is_whitespace() {
            end += 1;
        }
        let cell = text.glyph(end);
        cell.left + cell.width - piece.area.left
    };
    let full = |line: &Line, next: &Line| {
        line.area.right + 0.25 * line.size + first_word(next) > right_of(line) - 0.3 * line.size
    };
    let stops = |line: &Line| {
        let last = &pieces[line.pieces[line.pieces.len() - 1]];
        let end = (last.from..last.to)
            .rev()
            .map(|at| text.chars[at])
            .find(|c| !c.is_whitespace());
        matches!(end, Some('.' | '!' | '?' | ':'))
    };
    // Whether a line is an entry of a table of contents or of a list like it,
    // which ends in a number of its own: after a row of dots, or after a gap.
    let entry = |line: &Line| -> Option<Leader> {
        let mut said: Vec<usize> = (line.pieces.iter())
            .flat_map(|&at| pieces[at].from..pieces[at].to)
            .filter(|&at| text.boxes[at].width > 0.0 && !text.chars[at].is_whitespace())
            .collect();
        let count = (said.iter().rev())
            .take_while(|&&at| text.chars[at].is_ascii_digit())
            .count();
        let number = said.split_off(said.len() - count);
        let (first, before) = (text.glyph(*number.first()?), text.glyph(*said.last()?));
        let dots = (said.iter().rev())
            .take_while(|&&at| matches!(text.chars[at], '.' | '\u{b7}' | '\u{2026}' | '\u{2024}'))
            .count();
        let gap = first.left - before.left - before.width;
        match dots >= 3 {
            true => Some(Leader::Dots),
            false => (gap > 1.5 * line.size).then_some(Leader::Gap),
        }
    };
    // Whether the entries here hang: their first lines stand out to the left
    // and end full, where a paragraph's indented line comes after a short one.
    let (mut hangs, mut indents) = (0, 0);
    for two in lines.windows(2) {
        let step = two[1].area.left - two[0].area.left;
        if two[1].base - two[0].base < 1.6 * lead * two[0].size
            && !two.iter().any(|line| outlined(line))
            && (0.7 * two[0].size..5.0 * two[0].size).contains(&step)
        {
            match full(two[0], two[1]) {
                true => hangs += 1,
                false => indents += 1,
            }
        }
    }
    let hanging = hangs >= 3 && hangs > 2 * indents;
    let mut out: Vec<Paragraph> = Vec::new();
    for item in &items {
        let line = match item {
            Item::Picture(area) => {
                out.push(Paragraph {
                    lines: Vec::new(),
                    picture: Some(*area),
                });
                continue;
            }
            Item::Line(line) => line.clone(),
        };
        let goes_on = out
            .last()
            .filter(|last| last.picture.is_none())
            .and_then(|last| last.lines.last().map(|before| (before, last.lines.len())))
            .is_some_and(|(before, count)| {
                let size = before.size;
                let apart = (line.base - before.base) / size;
                let step = match beside(before) == beside(&line) {
                    true => line.area.left - before.area.left,
                    false => 0.0,
                };
                let middle = |line: &Line| (line.area.left + line.area.right) / 2.0;
                let centred =
                    (middle(&line) - middle(before)).abs() < 0.4 * size && step.abs() > 0.8 * size;
                let entries = match entry(before) {
                    Some(Leader::Dots) => true,
                    Some(Leader::Gap) => entry(&line).is_some(),
                    None => false,
                };
                !entries
                    && (line.size - size).abs() < 0.12 * size
                    && (line.bold == before.bold || full(before, &line) && !stops(before))
                    && apart > 0.0
                    && apart < (lead * 1.28).max(lead + 0.2)
                    && !begins_an_item(text, &line, pieces)
                    && (centred && !full(before, &line)
                        || centred && line.size > 11.5
                        || (outlined(before) || outlined(&line))
                            && !(stops(before) && line.area.left - before.area.left > 0.7 * size)
                        || (full(before, &line)
                            && match hanging {
                                // An entry's second line steps in, and the
                                // rest of them stay there.
                                true => step > -0.7 * size && (step < 0.7 * size || count == 1),
                                // A first line that was indented is followed
                                // by one that is not.
                                false => step < 0.7 * size && (step > -0.7 * size || count == 1),
                            }))
            });
        match out.last_mut().filter(|_| goes_on) {
            Some(last) => last.lines.push(line),
            None => out.push(Paragraph {
                lines: vec![line],
                picture: None,
            }),
        }
    }
    out
}

/// The blocks of a page. `furniture` says which characters are its running
/// head and its page number, which are left out. The pages `near` it are only
/// asked how they spell a word. `added` is where the page has something that
/// is not in `ink`, as [`PageSource::added_to`] says.
pub fn blocks(
    text: &PageText,
    set: &[Set],
    furniture: &[bool],
    ink: &Ink,
    near: &[(usize, PageText)],
    added: &[Rect],
    mut inside: Vec<(f64, Mark)>,
) -> Vec<Block> {
    let set = &stood_up(text, set);
    // TeX's fonts of signs have tall brackets where others have a tab or the
    // end of a line, and those would pass for spaces.
    let mut spelled = text.clone();
    for (at, c) in spelled.chars.iter_mut().enumerate() {
        if matches!(c, '\t'..='\r') && set[at].is(Set::MATH) && text.boxes[at].width > 0.0 {
            *c = '\0';
        }
    }
    let text = &spelled.clone();
    let body = body_size(set, text);
    let page = Area {
        left: 0.0,
        top: 0.0,
        right: ink.width as f64 / ink.across.max(0.01),
        bottom: ink.height as f64 / ink.down.max(0.01),
    };
    let thin = |area: &Area| area.height() <= THIN && area.width() >= 0.4 * body;
    let (rules, mut rest): (Vec<Patch>, Vec<Patch>) =
        (patches(ink, text, body).into_iter()).partition(|patch| thin(&patch.area));
    let rules: Vec<Area> = rules.into_iter().map(|patch| patch.area).collect();
    // What is put on the page is drawn as a figure is, with its labels: a
    // ticked box stays with what it says.
    rest.extend(added.iter().map(|area| Patch {
        area: Area::of(*area),
        hollow: false,
    }));
    // A page written from right to left is shown as it is printed, and its
    // words stay in the order the file has them in.
    let letters = || text.chars.iter().filter(|c| c.is_alphabetic());
    if letters().filter(|&&c| right_to_left(c)).count() * 2 > letters().count() {
        let drawn = (0..text.chars.len()).filter(|&at| text.boxes[at].width > 0.0);
        let all = (drawn.map(|at| Area::of(text.glyph(at))))
            .chain(rest.iter().map(|patch| patch.area))
            .chain(rules.iter().copied())
            .reduce(Area::with);
        return vec![Block {
            kind: Kind::Picture,
            area: with_room(all.unwrap_or(page), page, &[]),
            letters: Vec::new(),
            printed: Vec::new(),
            runs: vec![(0, text.chars.len())],
            depth: 0,
        }];
    }
    let (mut odd, level) = odd(text, set, &rules);
    for at in struck(text, set, ink, body) {
        odd[at] = true;
    }
    // The letters with their accents on, so that everything after this sees
    // the words.
    for (at, whole) in accents(text, set, &mut odd) {
        match whole {
            Some(whole) => spelled.chars[at] = whole,
            // A mark that is on its letter now takes no place of its own.
            None => {
                spelled.chars[at] = '\u{ad}';
                spelled.boxes[at] = Cell::default();
            }
        }
    }
    let text = &spelled;
    // The exponent or the index of a letter that is shown as it is printed is
    // in the same picture, or a line could end between the two.
    let drawn: Vec<usize> = (0..text.chars.len())
        .filter(|&at| text.boxes[at].width > 0.0 && !text.chars[at].is_whitespace())
        .collect();
    let mut index = false;
    for two in drawn.windows(2) {
        let (before, at) = (two[0], two[1]);
        let (one, two) = (text.glyph(before), text.glyph(at));
        let gap = two.left - one.left - one.width;
        let small = set[at].size < 0.88 * set[before].size;
        let off = (set[at].base - set[before].base).abs() > 0.06 * set[before].size;
        // The rest of an index is as small and as low as its first letter.
        let same = (set[at].size - set[before].size).abs() < 0.1 && !off;
        index = odd[before]
            && (small && off || index && same)
            && gap.abs() < 0.15 * set[before].size as f64;
        odd[at] |= index;
    }
    let mut pieces = pieces(text, &level, furniture, &odd);
    let mut column = in_columns(text, &pieces, &rules, body);
    let paper = paper_of(ink.bare);
    without_backdrop(&mut rest, added, ink, paper, &pieces, &column, body);
    // A small sign drawn in a line of text, as "⊥⊥" often is, is shown with
    // the character it covers, or with the one nearest to it.
    let (signs, rest): (Vec<Patch>, Vec<Patch>) = rest.into_iter().partition(|patch| {
        let area = patch.area;
        area.height() < 1.5 * body
            && area.width() < 5.0 * body
            && pieces.iter().any(|piece| {
                let middle = (area.top + area.bottom) / 2.0;
                piece.long()
                    && (piece.area.top - 0.2 * body..piece.area.bottom + 0.2 * body)
                        .contains(&middle)
                    && area.left < piece.area.right + 1.5 * body
                    && area.right > piece.area.left - 1.5 * body
            })
    });
    let signs: Vec<Area> = signs.into_iter().map(|patch| patch.area).collect();
    for sign in &signs {
        let away = |at: usize| {
            let cell = text.glyph(at);
            let across = (cell.left - sign.right)
                .max(sign.left - cell.left - cell.width)
                .max(0.0);
            let down = (cell.top - sign.bottom)
                .max(sign.top - cell.top - cell.height)
                .max(0.0);
            let line = cell.top < sign.bottom && sign.top < cell.top + cell.height;
            across + if line { 0.0 } else { 10.0 * body } + down
        };
        let letters = |piece: &Piece| {
            (piece.from..piece.to)
                .filter(|&at| text.boxes[at].width > 0.0 && !text.chars[at].is_whitespace())
                .collect::<Vec<_>>()
        };
        let all: Vec<usize> = pieces
            .iter()
            .filter(|piece| !piece.turned)
            .flat_map(letters)
            .collect();
        let covered: Vec<usize> = all.iter().copied().filter(|&at| away(at) <= 0.0).collect();
        let nearest = all
            .iter()
            .copied()
            .min_by(|&a, &b| away(a).total_cmp(&away(b)));
        for at in covered
            .iter()
            .copied()
            .chain(nearest.filter(|_| covered.is_empty()))
        {
            if !std::mem::replace(&mut odd[at], true) {
                let held = pieces
                    .iter_mut()
                    .find(|piece| (piece.from..piece.to).contains(&at));
                held.into_iter().for_each(|piece| piece.odd += 1);
            }
        }
    }
    let mono = set.iter().filter(|how| how.is(Set::MONO)).count();
    let typewritten = mono * 5 > set.len() * 3;
    // The parts of the page in the order they are read, the photos that columns
    // go on under, and all the photos.
    let taken_apart = |column: &[usize]| {
        // The lines over and under a quote are not those of a table that would
        // reach from one quote to the next. A quote has two of them, and a small
        // table that the text runs around has a third under its header.
        let mut quotes = set_into_columns(&pieces, column, &[], &rules, body);
        quotes.retain(|quote| {
            let near = quote.grown(4.0 * body);
            let held = || rules.iter().filter(|rule| rule.inside(&near) > 0.9);
            let level = |a: &Area, b: &Area| {
                (a.left - b.left).abs() < 5.0 && (a.right - b.right).abs() < 5.0
            };
            !held().any(|one| held().filter(|other| level(one, other)).count() >= 3)
        });
        let mut free = rules.clone();
        free.retain(|rule| !quotes.iter().any(|quote| rule.inside(quote) > 0.9));
        let mut regions = regions(text, &pieces, column, &free, rest.clone(), body);
        // Type set sideways in the margin is the publisher's stamp. Anywhere
        // else it is shown as it is printed.
        let mut sideways: Vec<Area> = Vec::new();
        for piece in pieces.iter().filter(|piece| piece.turned) {
            let margin = piece.area.right < 0.1 * page.right || piece.area.left > 0.9 * page.right;
            if !margin {
                sideways.push(piece.area);
            }
        }
        // More than a label or two is a table set sideways, with whatever is
        // drawn between its cells.
        if sideways.len() > 200 {
            let table = sideways
                .iter()
                .fold(sideways[0], |all, area| all.with(*area));
            sideways = vec![table];
        }
        merge(&mut sideways, 1.5 * body, 1.5 * body);
        regions.extend(sideways);
        merge_unless(&mut regions, 2.0, 2.0, |a, b| {
            column_between(&pieces, column, a, b)
        });
        // A coloured strip or a tab at the page's edge is the publisher's too.
        regions.retain(|region| {
            let at_edge = region.left < 6.0 || region.right > page.right - 6.0;
            let words =
                (pieces.iter()).any(|piece| !piece.turned && piece.area.inside(region) > 0.5);
            let put = added.iter().any(|area| Area::of(*area).meets(region));
            words || put || !at_edge || region.width() > 0.1 * page.right
        });

        let mut boxes = set_into_columns(&pieces, column, &regions, &rules, body);
        let wrapped = lines_around(&pieces, column, &regions, &rules, ink, paper);
        for nth in (0..regions.len()).rev() {
            if wrapped.iter().any(|&(_, of)| of == nth) {
                boxes.push(regions.remove(nth));
            }
        }
        let mut units: Vec<Unit> = (regions.iter())
            .map(|area| Unit {
                area: *area,
                letters: ((area.height() / body * area.width() / body) as usize).max(4),
                piece: None,
                code: false,
            })
            .collect();
        for (at, piece) in pieces.iter().enumerate() {
            let held = |region: &Area| piece.area.inside(region) > most_outside(column[at]);
            if piece.turned
                || regions.iter().chain(&boxes).any(held)
                    && !wrapped.iter().any(|&(line, _)| line == at)
            {
                continue;
            }
            units.push(Unit {
                area: piece.area,
                letters: piece.letters,
                piece: Some(at),
                code: !typewritten && is_code(text, set, piece),
            });
        }
        let photos: Vec<Area> = (units.iter().filter(|unit| unit.is_photo()))
            .map(|unit| unit.area)
            .collect();
        let mut insets = insets(&mut units, body);
        insets.extend(boxes.into_iter().map(|area| {
            let (letters, piece, code) = (0, None, false);
            vec![Unit {
                area,
                letters,
                piece,
                code,
            }]
        }));
        // A row of them counts as one, with its caption.
        let around = |inset: &Vec<Unit>| inset.iter().map(|unit| unit.area).reduce(Area::with);
        let rows: Vec<Area> = insets.iter().filter_map(around).collect();
        let mut parts = Vec::new();
        columns(units.clone(), body, &[], &rows, 0, &mut parts);
        let short: Vec<_> = (parts.iter())
            .flat_map(|part| short_texts(part, &units, &pieces, column, text, body))
            .collect();
        let holds = |all: &[Unit], one: &Unit| all.iter().any(|unit| unit.piece == one.piece);
        if !short.is_empty() {
            for (area, texts) in &short {
                units.retain(|unit| !texts.iter().any(|text| holds(text, unit)));
                units.push(Unit {
                    area: *area,
                    letters: texts.iter().flatten().map(|unit| unit.letters).sum(),
                    piece: None,
                    code: false,
                });
            }
            parts.clear();
            columns(units, body, &[], &rows, 0, &mut parts);
        }
        // The texts of each row are parts of their own.
        for (area, texts) in short {
            let row = |unit: &Unit| unit.piece.is_none() && unit.area == area;
            let Some(at) = parts.iter().position(|part| part.iter().any(row)) else {
                continue;
            };
            let (over, under): (Vec<Unit>, Vec<Unit>) = (parts.remove(at).into_iter())
                .filter(|unit| !row(unit))
                .partition(|unit| unit.area.top < area.top);
            let split = std::iter::once(over).chain(texts).chain([under]);
            parts.splice(at..at, split.filter(|part| !part.is_empty()));
        }
        (parts, insets, rows, photos)
    };
    // Where two columns cannot be told apart beside a photo, or text is printed
    // over one, their lines may be a part of it after all: no text is better
    // than sentences that run into each other.
    let (parts, insets, rows, mut photos) = loop {
        let apart = taken_apart(&column);
        let mixed = mixed_columns(&apart.0, &pieces, &column, body);
        if mixed.is_empty() {
            break apart;
        }
        for column in column.iter_mut().filter(|column| mixed.contains(column)) {
            *column = 0;
        }
    };
    let mut parts: Vec<(Vec<Unit>, bool)> = parts.into_iter().map(|part| (part, false)).collect();
    // A line beside none of them may be beside a row of them, or its caption.
    photos.extend(&rows);
    // Photos that columns go on under are read after the first of those, and
    // before it if it begins under them.
    for (inset, area) in insets.into_iter().zip(rows) {
        let has = |part: &[Unit], side: &dyn Fn(&Area) -> bool| {
            part.iter().any(|unit| {
                let Area { left, right, .. } = unit.area;
                let over = unit.piece.is_some() && left < area.right && area.left < right;
                over && side(&unit.area)
            })
        };
        let under = |part: &[Unit]| has(part, &|line| line.bottom > area.bottom);
        let at = (parts.iter())
            .position(|(part, _)| under(part) && has(part, &|line| line.top < area.top))
            .map(|at| at + 1)
            .or_else(|| parts.iter().position(|(part, _)| under(part)))
            // At the foot of the page, after the first with a line beside it.
            .or_else(|| {
                let beside = |line: &Area| line.top < area.bottom && area.top < line.bottom;
                let at = parts.iter().position(|(part, _)| has(part, &beside));
                at.map(|at| at + 1)
            });
        parts.insert(at.unwrap_or(parts.len()), (inset, true));
    }

    let mut words = Words::of(text);
    words.beside = near.iter().map(|(_, text)| Words::of(text)).collect();
    let mut out: Vec<Block> = Vec::new();
    let mut notes: Vec<Block> = Vec::new();
    // Whether what is read now is in the list of references.
    let mut references = false;
    for (part, inset) in parts {
        let mut items = lines_of(&part, &pieces);
        if inset {
            // The photos of a row are read from left to right, then the caption.
            items.sort_by(|a, b| match (a, b) {
                (Item::Picture(a), Item::Picture(b)) => a.left.total_cmp(&b.left),
                (a, b) => matches!(a, Item::Line(_)).cmp(&matches!(b, Item::Line(_))),
            });
        }
        if !typewritten {
            items = programs(items, text, set, &pieces);
        }
        let items = unruled_tables(items, &pieces);
        let items = names_apart(items, &pieces, &column, text, body);
        let (mut made, begins): (Vec<Block>, Vec<_>) = (paragraphs(text, items, &pieces, &photos)
            .into_iter())
        .map(|paragraph| {
            let first = (paragraph.lines.first())
                .map(|line| (line.area.left, mark_of(text, line, &pieces)));
            let mut block = block(text, &words, set, &odd, &signs, &pieces, paragraph, body);
            if inset && block.kind != Kind::Picture {
                block.kind = Kind::Caption;
            }
            (block, first)
        })
        .unzip();
        let small = |block: &Block| block.kind == Kind::Text && size_of(set, block) < 0.93 * body;
        // References are often in small type and numbered as footnotes are.
        let listed: Vec<bool> = (made.iter())
            .map(|block| {
                // Its heading is often no larger than the text, and passes for
                // a line of it.
                if names_the_references(&block.text()) {
                    references = true;
                } else if matches!(block.kind, Kind::Heading(_)) {
                    references = false;
                }
                references
            })
            .collect();
        // Small type right under a table or a figure is the note to it, and
        // stays there.
        for at in 1..made.len() {
            let (over, block) = (&made[at - 1], &made[at]);
            let under = match over.kind {
                Kind::Picture => over.area.height > 60.0,
                kind => matches!(kind, Kind::Caption | Kind::Note),
            };
            let gap = block.area.top - over.area.top - over.area.height;
            let beside = block.area.left > over.area.left + over.area.width
                || over.area.left > block.area.left + block.area.width;
            let near = gap < 1.5 * body && !beside && block.letters.len() < 700;
            // Not the rest of a sentence that an equation stands in.
            let begins = (block.letters.first())
                .is_some_and(|first| first.look & RAISED != 0 || !first.c.is_lowercase());
            if under && near && begins && small(block) && !listed[at] {
                made[at].kind = Kind::Note;
            }
        }
        // The small type at a column's foot is its footnotes, if the first of
        // it begins with a mark. They are read after the page.
        let small = |(at, block): &(usize, &Block)| small(block) && !listed[*at];
        let foot = made.len() - made.iter().enumerate().rev().take_while(small).count();
        let marked = made[foot..].iter().position(|block| {
            block.area.top > 0.45 * page.bottom
                && block.letters.first().is_some_and(|first| {
                    first.look & RAISED != 0
                        || first.c.is_ascii_digit()
                        || matches!(
                            first.c,
                            '*' | '\u{2217}' | '\u{2020}' | '\u{2021}' | '\u{a7}' | '\u{b6}'
                        )
                })
        });
        let foot = match marked {
            Some(at) if foot > 0 => foot + at,
            _ => made.len(),
        };
        let column: Vec<_> = (made[..foot].iter().zip(begins))
            .map(|(block, begins)| match block.kind {
                // One with a number is no item, and a list ends at it.
                Kind::Heading(_) => Some((f64::MIN, None)),
                Kind::Caption | Kind::Note => None,
                Kind::Text | Kind::Picture => begins,
            })
            .collect();
        let depths = depths(&column, &mut inside, body);
        for (at, mut block) in made.into_iter().enumerate() {
            if at >= foot {
                block.kind = Kind::Note;
                notes.push(block);
            } else {
                block.depth = depths[at];
                out.push(block);
            }
        }
    }
    let mut out = joined(text, &words, out);
    out.extend(notes);
    // A word that the page's end broke keeps its hyphen, since its other half
    // is somewhere else.
    for block in &mut out {
        let (Some(&last), Some(&(_, to))) = (block.letters.last(), block.runs.last()) else {
            continue;
        };
        let broken = |&at: &usize| matches!(text.chars.get(at), Some('\u{2}' | '\u{fffe}'));
        if let Some(at) = [to - 1, to]
            .iter()
            .find(|at| broken(at))
            .filter(|_| last.c.is_alphabetic())
        {
            let (c, at) = ('-', *at as u32);
            block.letters.push(Letter { c, at, ..last });
        }
    }
    // The characters in a picture, for a word found there. Each is in one
    // block only, also where a photo reaches into a line or into another photo.
    let mut held = vec![false; text.chars.len()];
    for &(from, to) in out.iter().flat_map(|block| &block.runs) {
        held[from..to].fill(true);
    }
    for block in out.iter_mut().filter(|block| block.kind == Kind::Picture) {
        let area = Area::of(block.area);
        if block.runs.is_empty() {
            block.runs = (pieces.iter())
                .filter(|piece| piece.area.inside(&area) > 0.35 && !held[piece.from])
                .map(|piece| (piece.from, piece.to))
                .collect();
            for &(from, to) in &block.runs {
                held[from..to].fill(true);
            }
        }
        block.area = with_room(area, page, &pieces);
    }
    out
}

/// A picture's area with a little room around it, held on the page. The room
/// ends half way to the type beside it, which is not a part of the picture.
fn with_room(area: Area, page: Area, pieces: &[Piece]) -> Rect {
    const ROOM: f64 = 3.0;
    let [mut left, mut top, mut right, mut bottom] = [ROOM; 4];
    let near = area.grown(2.0 * ROOM);
    let beside = |piece: &&Piece| piece.area.meets(&near) && piece.area.inside(&area) <= 0.35;
    for Piece { area: other, .. } in pieces.iter().filter(beside) {
        let gaps = [
            (&mut left, area.left - other.right),
            (&mut top, area.top - other.bottom),
            (&mut right, other.left - area.right),
            (&mut bottom, other.top - area.bottom),
        ];
        // It is on the side where it is furthest away.
        if let Some((room, gap)) = gaps.into_iter().max_by(|a, b| a.1.total_cmp(&b.1)) {
            *room = room.min((gap / 2.0).max(0.0));
        }
    }
    let shown = Area {
        left: (area.left - left).max(page.left),
        top: (area.top - top).max(page.top),
        right: (area.right + right).min(page.right),
        bottom: (area.bottom + bottom).min(page.bottom),
    };
    shown.rect()
}

/// Whether a heading is the one over the list of references.
fn names_the_references(said: &str) -> bool {
    let bare = said
        .trim_matches(|c: char| !c.is_alphabetic())
        .to_lowercase();
    matches!(
        bare.as_str(),
        "references"
            | "reference list"
            | "references and notes"
            | "bibliography"
            | "literature"
            | "literature cited"
            | "works cited"
            | "literatur"
            | "literaturverzeichnis"
            | "bibliographie"
            | "références"
            | "referencias"
            | "referências"
            | "bibliografía"
            | "bibliografia"
    )
}

/// The size most of a block's letters are set in, from its first forty.
fn size_of(set: &[Set], block: &Block) -> f64 {
    let mut sizes: Vec<f32> = (block.letters.iter().take(40))
        .map(|letter| set[letter.at as usize].size)
        .collect();
    sizes.sort_by(f32::total_cmp);
    sizes.get(sizes.len() * 3 / 4).copied().unwrap_or(0.0) as f64
}

/// A paragraph that stops in the middle of a sentence goes on in the next one
/// of its own kind: over a column's end, or on the other side of a figure.
fn joined(text: &PageText, words: &Words, blocks: Vec<Block>) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    // The last paragraph, and whether only what floats has come since.
    let mut last: Option<usize> = None;
    let kinds: Vec<Kind> = blocks.iter().map(|block| block.kind).collect();
    // Whether a picture has a caption over or under it, with no more than
    // other pictures between the two.
    let named = |mut kinds: std::slice::Iter<Kind>, back: bool| {
        let other = |kind: &&Kind| **kind != Kind::Picture;
        let next = if back {
            kinds.rfind(other)
        } else {
            kinds.find(other)
        };
        next == Some(&Kind::Caption)
    };
    let is = |nth: usize, kind: Kind| kinds.get(nth) == Some(&kind);
    // Whether a picture stands apart from the text, so that a sentence goes
    // on past it. One with no caption does not, even a photo: in a newspaper,
    // what comes after it is often the text of another column. **A low one
    // may be an equation, which stands inside of a sentence**, so the caption
    // has to be right beside it, and no other picture's.
    let floats: Vec<bool> = (blocks.iter().enumerate())
        .map(|(nth, block)| {
            if block.area.height < 60.0 {
                let (over, under) = (nth.wrapping_sub(1), nth + 1);
                return is(over, Kind::Caption) && !is(nth.wrapping_sub(2), Kind::Picture)
                    || is(under, Kind::Caption) && !is(nth + 2, Kind::Picture);
            }
            named(kinds[..nth].iter(), true) || named(kinds[nth..].iter(), false)
        })
        .collect();
    for (nth, block) in blocks.into_iter().enumerate() {
        match block.kind {
            Kind::Text => {
                let first = block.letters.first().map_or(' ', |letter| letter.c);
                let before = last.and_then(|at| out.get_mut(at)).filter(|before| {
                    let end = before.letters.last().map_or('.', |letter| letter.c);
                    let stops = matches!(end, '.' | '!' | '?' | ':' | ';')
                        || end == '\u{201d}'
                        || end == ')' && !first.is_lowercase();
                    first.is_lowercase() && !stops && before.letters.len() > 40
                });
                match before {
                    Some(before) => {
                        let hyphen = before
                            .runs
                            .last()
                            .and_then(|&(_, to)| breaks(text, &[], to));
                        let second = before.letters.len();
                        if hyphen.is_none() {
                            let at = before.letters.last().map_or(0, |letter| letter.at);
                            before.letters.push(Letter {
                                c: ' ',
                                at,
                                look: 0,
                            });
                        }
                        before.letters.extend(block.letters);
                        if let Some(hyphen) = hyphen {
                            words.join(&mut before.letters, second, hyphen);
                        }
                        before.printed.extend(block.printed);
                        before.runs.extend(block.runs);
                    }
                    None => {
                        out.push(block);
                        last = Some(out.len() - 1);
                    }
                }
            }
            Kind::Heading(_) => {
                last = None;
                out.push(block);
            }
            // What follows it is read after it.
            Kind::Picture if !floats[nth] => {
                last = None;
                out.push(block);
            }
            _ => out.push(block),
        }
    }
    out
}

/// The character before `to`, or at it, if it is the hyphen of a word broken
/// by a line's end.
fn breaks(text: &PageText, odd: &[bool], to: usize) -> Option<usize> {
    let is = |at: usize| {
        odd.get(at) != Some(&true)
            && matches!(text.chars.get(at), Some('\u{2}' | '\u{fffe}' | '\u{ad}'))
    };
    [to.wrapping_sub(1), to].into_iter().find(|&at| is(at))
}

/// Whether the address that `before` ends with, if it does, goes on with the
/// first word of the line `after` it: one is broken behind a sign, and what
/// follows has such a sign inside it as well. A full stop there can also be
/// the end of the sentence.
fn address_goes_on(before: &[Letter], after: &[char]) -> bool {
    let word: Vec<char> = (before.iter().rev())
        .map(|letter| letter.c)
        .take_while(|c| !c.is_whitespace())
        .collect();
    let word: String = word.into_iter().rev().collect();
    let word = word.trim_start_matches(|c: char| !c.is_alphanumeric());
    let next: String = after.iter().take_while(|c| !c.is_whitespace()).collect();
    if matches!(word, "http:" | "https:") {
        return next.starts_with("//");
    }
    let sign = |c: char| "/.-_=?&%#~:".contains(c);
    let next = next.trim_end_matches(|c: char| !c.is_alphanumeric() && c != '/');
    // It is the end after a slash or a bracket, and before a capital letter,
    // as in "Self-report" or "U.S.", unless that begins the rest of an
    // address, as in "R-project.org/package".
    let sentence_ends = word.strip_suffix('.').is_some_and(|word| {
        !word.ends_with(char::is_alphanumeric)
            || next.starts_with(char::is_uppercase) && !(next.contains('/') && next.contains('.'))
    });
    let address = |word: &str| {
        let begins = ["www.", "doi:"];
        word.contains("://") || begins.iter().any(|begins| word.starts_with(begins))
    };
    // An address right under another one, as in two footnotes, is its own.
    address(word) && !address(next) && word.ends_with(sign) && next.contains(sign) && !sentence_ends
}

/// Second halves that nearly always follow a hyphen: "evidence-based".
const COMPOUNDS: [&str; 27] = [
    "aged",
    "aligned",
    "based",
    "being",
    "biased",
    "blind",
    "controlled",
    "dependent",
    "designed",
    "documented",
    "driven",
    "evoked",
    "focused",
    "free",
    "independent",
    "level",
    "like",
    "making",
    "order",
    "oriented",
    "related",
    "reported",
    "scale",
    "specific",
    "supervised",
    "term",
    "wise",
];

/// First halves that are words themselves and make one word with the next.
const GLUED: [&str; 14] = [
    "counter", "every", "hyper", "inter", "over", "some", "super", "there", "under", "what",
    "when", "where", "with", "more",
];

/// The words of a page, which tell whether a hyphen at a line's end is the
/// word's own, as in "sequence-aligned", or only broke it, as in
/// "trans-former". The file does not say.
#[derive(Default)]
struct Words {
    whole: HashSet<String>,
    /// Those with a hyphen inside a line.
    hyphened: HashSet<String>,
    /// Those of the pages beside it.
    beside: Vec<Words>,
}

impl Words {
    fn of(text: &PageText) -> Words {
        let mut words = Words::default();
        let part =
            |c: &char| c.is_alphabetic() || matches!(c, '-' | '\u{2}' | '\u{fffe}' | '\u{ad}');
        for word in text.chars.split(|c| !part(c)) {
            let word: String = word.iter().flat_map(|c| c.to_lowercase()).collect();
            if word.chars().all(char::is_alphabetic) {
                words.whole.insert(word);
            } else if word.chars().all(|c| c.is_alphabetic() || c == '-') {
                words.hyphened.insert(word);
            }
        }
        words
    }

    /// Whether `first` and `second`, the halves of a word that a line's end
    /// broke, have a hyphen between them. In thirty papers with some 3,000
    /// words broken so, this kept 8 hyphens that a dictionary does not have,
    /// such as "non-smokers", and dropped at most 117 that it does.
    fn hyphen_between(&self, first: &str, second: &str) -> bool {
        // The page itself is asked first, and then the pages beside it.
        let (one, two) = (format!("{first}{second}"), format!("{first}-{second}"));
        for words in std::iter::once(self).chain(&self.beside) {
            match (words.whole.contains(&one), words.hyphened.contains(&two)) {
                (true, _) => return false,
                (_, true) => return true,
                _ => {}
            }
        }
        let known = |word: &str| word.chars().count() > 3 && self.whole.contains(word);
        matches!(first, "self" | "quasi")
            || first == "meta" && second.starts_with("analy")
            || first.chars().count() > 3
                && !GLUED.contains(&first)
                && (COMPOUNDS.contains(&second) || known(first) && known(second))
    }

    /// Put the hyphen back into a word whose second half begins at letter
    /// `second`, if it is the word's own. `at` is its character on the page.
    fn join(&self, letters: &mut Vec<Letter>, second: usize, at: usize) {
        let spelled = |letters: &mut dyn Iterator<Item = &Letter>| -> Vec<char> {
            letters
                .map(|letter| letter.c)
                .take_while(|c| c.is_alphabetic())
                .flat_map(char::to_lowercase)
                .collect()
        };
        let first: String = (spelled(&mut letters[..second].iter().rev()).into_iter())
            .rev()
            .collect();
        let after: String = spelled(&mut letters[second..].iter()).into_iter().collect();
        // "step-by-" goes on with one, where "cross-sec-" does not.
        let inner = letters[..second]
            .iter()
            .rev()
            .nth(first.chars().count())
            .is_some_and(|letter| letter.c == '-')
            && matches!(first.as_str(), "and" | "by" | "of" | "the" | "to");
        // "COVID-19" is not broken at its hyphen: see [`crate::search::own_hyphen`].
        let digit = (letters.get(second)).is_some_and(|letter| letter.c.is_ascii_digit());
        if digit || !after.is_empty() && (inner || self.hyphen_between(&first, &after)) {
            let look = letters[second].look;
            letters.insert(
                second,
                Letter {
                    c: '-',
                    at: at as u32,
                    look,
                },
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn block(
    text: &PageText,
    words: &Words,
    set: &[Set],
    odd: &[bool],
    signs: &[Area],
    pieces: &[Piece],
    paragraph: Paragraph,
    body: f64,
) -> Block {
    if let Some(area) = paragraph.picture {
        return Block {
            kind: Kind::Picture,
            area: area.rect(),
            letters: Vec::new(),
            printed: Vec::new(),
            runs: Vec::new(),
            depth: 0,
        };
    }
    let lines = paragraph.lines;
    let area = lines
        .iter()
        .skip(1)
        .fold(lines[0].area, |all, line| all.with(line.area));
    let held = || {
        lines
            .iter()
            .flat_map(|line| &line.pieces)
            .map(|&at| &pieces[at])
    };
    let runs: Vec<(usize, usize)> = held().map(|piece| (piece.from, piece.to)).collect();
    // **Not sure of many of its letters: the paragraph is shown as it is
    // printed.** A few are small pictures in its lines.
    let (unknown, all) = held().fold((0, 0), |(odd, all), piece| {
        (odd + piece.odd, all + piece.letters)
    });
    if unknown * 4 > all {
        return Block {
            kind: Kind::Picture,
            area: area.rect(),
            letters: Vec::new(),
            printed: Vec::new(),
            runs,
            depth: 0,
        };
    }
    let mut letters: Vec<Letter> = Vec::new();
    let mut printed: Vec<Printed> = Vec::new();
    // Where the second half of a broken word begins, and the hyphen.
    let mut halves: Vec<(usize, usize)> = Vec::new();
    for line in &lines {
        for (nth, &at) in line.pieces.iter().enumerate() {
            let piece = &pieces[at];
            let gap = match nth {
                0 => f64::MAX,
                _ => piece.area.left - pieces[line.pieces[nth - 1]].area.right,
            };
            let ends = letters.last().map(|letter| letter.at as usize);
            let hyphen = ends.and_then(|end| breaks(text, odd, end + 1));
            if let Some(hyphen) = hyphen {
                halves.push((letters.len(), hyphen));
            }
            if let Some(end) = ends.filter(|_| gap > 0.15 * line.size && hyphen.is_none()) {
                // A hyphen the page draws at a line's end is a word's own, and
                // a line of Chinese goes on in the next one with no space.
                let goes_on = nth == 0
                    && (letters.last().is_some_and(|letter| {
                        letter.c == '-' || unspaced(letter.c) && unspaced(text.chars[piece.from])
                    }) || address_goes_on(&letters, &text.chars[piece.from..piece.to]));
                if !goes_on {
                    letters.push(Letter {
                        c: ' ',
                        at: end as u32,
                        look: 0,
                    });
                }
            }
            spell(
                text,
                set,
                odd,
                signs,
                piece,
                line,
                &mut letters,
                &mut printed,
            );
        }
    }
    for (second, hyphen) in halves.into_iter().rev() {
        words.join(&mut letters, second, hyphen);
    }
    while letters.last().is_some_and(|letter| letter.c == ' ') {
        letters.pop();
    }
    let count: usize = lines.iter().map(|line| line.letters).sum();
    let size = lines[0].size;
    let first = &pieces[lines[0].pieces[0]];
    let ends = letters.last().map_or(' ', |letter| letter.c);
    let words = letters
        .iter()
        .filter(|letter| letter.c.is_alphabetic())
        .count();
    let kind = if names_a_figure(text, first.from, first.to) {
        Kind::Caption
    } else if lines.len() <= 4
        && count <= 220
        && words >= 2
        && (size >= 1.35 * body
            || size >= 1.12 * body && ends != '.'
            || !matches!(ends, '.' | ',' | ';' | ':')
                && size >= 0.93 * body
                && (lines.iter().all(|line| line.bold)
                    || lines.len() <= 2
                        && count <= 90
                        && lines.iter().all(|line| line.italic)
                        && letters[0].c != PRINTED
                        && !letters[0].c.is_lowercase()))
    {
        Kind::Heading(if size >= 1.35 * body { 1 } else { 2 })
    } else {
        Kind::Text
    };
    Block {
        kind,
        area: area.rect(),
        letters,
        printed,
        runs,
        depth: 0,
    }
}

/// Whether the space at `at` is one that pdfium has put in, and the letters
/// on both sides of it are next to each other on the page. It does so around
/// an exponent, since that is not on the line.
fn no_space(text: &PageText, set: &[Set], piece: &Piece, at: usize) -> bool {
    let drawn = |at: &usize| text.boxes[*at].width > 0.0 && !text.chars[*at].is_whitespace();
    let (before, after) = (
        (piece.from..at).rev().find(drawn),
        (at..piece.to).find(drawn),
    );
    let (Some(before), Some(after)) = (before, after) else {
        return false;
    };
    let gap = text.glyph(after).left - text.glyph(before).left - text.glyph(before).width;
    // The letters of a slanted word may reach into the space after it.
    let level = (set[before].base - set[after].base).abs() < 0.5;
    let words = [before, after].map(|at| text.chars[at].is_alphanumeric()) == [true; 2];
    // One that is in the file has the size of its font.
    !(level && words)
        && (before + 1..after).all(|at| set[at].size <= 1.0)
        && gap.abs() < 0.13 * piece.size
}

/// The letters of a piece that begin a word though the text has no space before
/// them. pdfium leaves out a space where the gap is a little narrower than it
/// expects. The gap is still as wide as those that have one, and wider than
/// those between the letters of a word.
fn lost_spaces(text: &PageText, set: &[Set], odd: &[bool], piece: &Piece) -> Vec<usize> {
    let drawn: Vec<usize> = (piece.from..piece.to)
        .filter(|&at| text.boxes[at].width > 0.0 && text.boxes[at].height > 0.0)
        .filter(|&at| !text.chars[at].is_whitespace())
        .collect();
    let word = |at: usize| {
        text.chars[at].is_alphabetic() && !odd[at] && !set[at].is(Set::MATH | Set::MONO)
    };
    // Each with the gap before it.
    let (mut spaces, mut within) = (Vec::new(), Vec::new());
    for two in drawn.windows(2) {
        let (before, at) = (two[0], two[1]);
        if !word(before) || !word(at) || set[before] != set[at] {
            continue;
        }
        let (one, two) = (text.glyph(before), text.glyph(at));
        let gap = two.left - one.left - one.width;
        let spaced = (before..at).any(|at| text.chars[at].is_whitespace());
        if spaced { &mut spaces } else { &mut within }.push((at, gap));
    }
    let middle = |gaps: &mut Vec<(usize, f64)>| {
        gaps.sort_by(|a, b| a.1.total_cmp(&b.1));
        gaps.get(gaps.len() / 2).map(|&(_, gap)| gap)
    };
    let (Some(space), Some(letters)) = (middle(&mut spaces), middle(&mut within)) else {
        return Vec::new();
    };
    within.retain(|&(_, gap)| gap > 0.75 * space && gap - letters > 0.1 * piece.size);
    within.into_iter().map(|(at, _)| at).collect()
}

/// A piece's characters as letters.
#[allow(clippy::too_many_arguments)]
fn spell(
    text: &PageText,
    set: &[Set],
    odd: &[bool],
    signs: &[Area],
    piece: &Piece,
    line: &Line,
    out: &mut Vec<Letter>,
    printed: &mut Vec<Printed>,
) {
    let lost = lost_spaces(text, set, odd, piece);
    for at in piece.from..piece.to {
        let c = text.chars[at];
        if lost.contains(&at) {
            let (c, at) = (' ', at as u32);
            out.push(Letter { c, at, look: 0 });
        }
        if odd[at] && text.boxes[at].height > 0.0 {
            let size = (set[at].size as f64).min(1.3 * line.size);
            let area = printed_at(text, set, at, size);
            let area = (signs.iter())
                .filter(|sign| sign.meets(&area.grown(0.5 * size)))
                .fold(area, |all, sign| all.with(*sign));
            // Those that follow each other are one picture.
            let follows = (out.iter().rev()).find(|letter| letter.c != ' ');
            let follows = follows.is_some_and(|letter| letter.c == PRINTED);
            let near = |last: &Printed| {
                let last = last.area;
                area.left - (last.left + last.width) < 0.3 * line.size
                    && last.top < area.bottom + 0.3 * line.size
                    && area.top < last.top + last.height + 0.3 * line.size
            };
            match printed.last_mut().filter(|last| follows && near(last)) {
                Some(last) => {
                    let was = last.area;
                    let all = Area {
                        left: was.left,
                        top: was.top,
                        right: was.left + was.width,
                        bottom: was.top + was.height,
                    };
                    last.area = all.with(area).rect();
                }
                None => {
                    printed.push(Printed {
                        area: area.rect(),
                        base: line.base,
                        size: line.size,
                    });
                    out.push(Letter {
                        c: PRINTED,
                        at: at as u32,
                        look: 0,
                    });
                }
            }
            continue;
        }
        let mut put = |c: char, look: u8| {
            out.push(Letter {
                c,
                at: at as u32,
                look,
            })
        };
        if c.is_whitespace() {
            if no_space(text, set, piece, at) {
                continue;
            }
            if !matches!(out.last(), Some(letter) if letter.c == ' ') {
                out.push(Letter {
                    c: ' ',
                    at: at as u32,
                    look: 0,
                });
            }
            continue;
        }
        let how = set[at];
        let mut look = how.flags & (Set::BOLD | Set::ITALIC | Set::MONO);
        // Smaller type off the line is an exponent or an index.
        let off = (line.base - how.base as f64) / line.size;
        if (how.size as f64) < 0.88 * line.size {
            if off > 0.12 {
                look |= RAISED;
            } else if off < -0.06 {
                look |= LOWERED;
            }
        }
        // The letters of formulas that are characters of their own, "𝑛" and
        // "𝐱", are shown in the text's font.
        let plain = {
            let mut plain = c;
            unicode_normalization::char::decompose_compatible(c, |first| plain = first);
            plain
        };
        let (c, look) = match c {
            '\u{1d400}'..='\u{1d433}' | '\u{1d7ce}'..='\u{1d7d7}' => (plain, look | Set::BOLD),
            '\u{1d434}'..='\u{1d467}' | '\u{1d6e2}'..='\u{1d71b}' => (plain, look | Set::ITALIC),
            '\u{210e}' => ('h', look | Set::ITALIC),
            c => (c, look),
        };
        match c {
            '\u{2}' | '\u{fffe}' | '\u{ad}' => {}
            '\u{fb00}' => "ff".chars().for_each(|c| put(c, look)),
            '\u{fb01}' => "fi".chars().for_each(|c| put(c, look)),
            '\u{fb02}' => "fl".chars().for_each(|c| put(c, look)),
            '\u{fb03}' => "ffi".chars().for_each(|c| put(c, look)),
            '\u{fb04}' => "ffl".chars().for_each(|c| put(c, look)),
            '\u{fb05}' | '\u{fb06}' => "st".chars().for_each(|c| put(c, look)),
            c => put(c, look),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hyphen_at_a_lines_end_stays_if_it_is_the_words_own() {
        let page = "A sequence is aligned by hand. The state-of-play here is a trans-former. \
                    The transformer has position-wise layers.";
        let words = Words::of(&PageText {
            chars: page.chars().collect(),
            ..Default::default()
        });
        assert!(
            words.hyphen_between("sequence", "aligned"),
            "both are words"
        );
        assert!(words.hyphen_between("position", "wise"));
        assert!(words.hyphen_between("evidence", "based"));
        assert!(words.hyphen_between("self", "report"));
        assert!(
            !words.hyphen_between("trans", "former"),
            "it is there whole"
        );
        assert!(!words.hyphen_between("infor", "mation"));
        assert!(!words.hyphen_between("over", "view"));
        // The pages beside it are asked about a word that it does not have.
        assert!(!words.hyphen_between("cross", "over"));
        let beside = "A cross-over trial. A trans-former is an infor-mation.";
        let words = Words {
            beside: vec![Words::of(&PageText {
                chars: beside.chars().collect(),
                ..Default::default()
            })],
            ..words
        };
        assert!(words.hyphen_between("cross", "over"));
        assert!(
            !words.hyphen_between("trans", "former"),
            "the page's own spelling comes first"
        );
    }

    fn read_first(path: &str) -> (PageText, Vec<Block>) {
        let document = crate::render::open(path).unwrap();
        let page = read(document.as_ref(), 0).unwrap();
        (page.text, page.blocks)
    }

    /// Two columns are read one after the other, and never across.
    #[test]
    fn columns_are_read_one_after_the_other() {
        let (_, blocks) = read_first(&crate::fixture::columns_pdf());
        let kinds: Vec<Kind> = blocks.iter().map(|block| block.kind).collect();
        assert_eq!(kinds, [Kind::Heading(1), Kind::Text, Kind::Text]);
        assert_eq!(
            blocks[0].text(),
            "A title across the whole width of the page"
        );
        let (left, right) = (&blocks[1].area, &blocks[2].area);
        assert!(left.left + left.width < right.left);
        assert!((left.top - right.top).abs() < 1.0);
        assert!(blocks[1]
            .text()
            .starts_with("Lorem ipsum dolor sit amet, consectetur elit Lorem"));
    }

    /// A figure across the page that reaches a little into the first line
    /// under it leaves the two columns there apart.
    #[test]
    fn columns_under_a_figure_that_touches_them_are_two() {
        let unit = |left: f64, right: f64, top: f64, bottom: f64, piece| Unit {
            area: Area {
                left,
                top,
                right,
                bottom,
            },
            letters: 40,
            piece,
            code: false,
        };
        let mut units = vec![unit(60.0, 540.0, 100.0, 400.8, None)];
        for nth in 0..6 {
            // The lines of the right column stand between those of the left.
            let (top, at) = (400.0 + 12.0 * nth as f64, 2 * nth);
            units.push(unit(60.0, 290.0, top, top + 9.6, Some(at)));
            units.push(unit(310.0, 540.0, top + 5.0, top + 14.6, Some(at + 1)));
        }
        let mut parts = Vec::new();
        columns(units, 10.0, &[], &[], 0, &mut parts);
        let parts: Vec<Vec<_>> = (parts.iter())
            .map(|part| part.iter().map(|unit| unit.piece).collect())
            .collect();
        let column = |first: usize| (0..6).map(|nth| Some(2 * nth + first)).collect();
        assert_eq!(parts, [vec![None], column(0), column(1)]);
    }

    /// A row of photos with one caption, over two columns of three, does not
    /// end the two: each goes on under it, as the first one does beside it.
    /// So it is if the two begin under the photos. Across all the columns it
    /// may end them, and what is over it is read before what is under it.
    #[test]
    fn columns_go_on_under_photos_that_another_runs_past() {
        let words = [
            "amber", "birch", "cedar", "delta", "ember", "fjord", "grove",
        ];
        // One sentence, column after column, with no line like another.
        let line = |column: usize, row: usize| {
            let word = |by: usize| words[(row + by) % 7];
            let part = ["first", "second", "third"][column];
            format!("{part} {} {} {}", word(0), word(row / 7 + 1), word(3))
        };
        let up = |row: usize| 700.0 - 12.0 * row as f64;
        // `drop` is how many lines further down than usual the caption is.
        for (first, photos, drop, name) in [
            (1, 14..23, 0, "photos-beside"),
            (1, 14..25, 2, "photos-caption-apart"),
            (1, 0..9, 0, "photos-first"),
            (0, 14..23, 0, "photos-across"),
        ] {
            let lefts = [60.0, 230.0, 400.0];
            let mut stream = String::from("0.6 g\n");
            // Each photo is a little higher than the one to the left of it.
            for (nth, left) in lefts[first..].iter().enumerate() {
                let up = up(photos.end - 2 - drop) + nth as f64;
                stream += &format!("{} {up} 140 84 re f\n", left + 5.0);
            }
            stream += "0 g\n";
            let caption = "On the left: one of the photos. On the right: another one, as large";
            stream += &lines_at(&[("F1", caption, lefts[first], up(photos.end - 1))]);
            let mut said = [const { String::new() }; 6];
            for (column, left) in lefts.into_iter().enumerate() {
                for row in 0..40 {
                    // The caption has a clear space under it.
                    if column >= first && (photos.start..=photos.end).contains(&row) {
                        continue;
                    }
                    let line = line(column, row);
                    stream += &lines_at(&[("F1", &line, left, up(row))]);
                    // Over the photos, or under them.
                    let part = &mut said[column + 3 * (row >= photos.end) as usize];
                    *part += &format!("{line} ");
                }
            }
            let blocks = drawn(name, &stream);
            let text: Vec<String> = (blocks.iter())
                .filter(|block| block.kind == Kind::Text)
                .map(Block::text)
                .collect();
            let order: &[usize] = match first {
                1 => &[0, 3, 1, 4, 2, 5],
                _ => &[0, 1, 2, 3, 4, 5],
            };
            let whole: String = order.iter().map(|&part| said[part].as_str()).collect();
            let read = text.join(" ").replace(&format!("{caption} "), "");
            assert_eq!(read, whole.trim_end(), "{name}");
            if first == 1 {
                let kinds: Vec<Kind> = blocks.iter().map(|block| block.kind).collect();
                let photo = Kind::Picture;
                assert_eq!(kinds, [Kind::Text, photo, photo, Kind::Caption]);
                assert!(blocks[1].area.left < blocks[2].area.left, "{name}");
            }
        }
    }

    /// The columns of a page as they are to be read: each with its left edge,
    /// the row it begins in, and the one before which it ends. Its text is what the lines say in order.
    fn columns_drawn(columns: &[(f64, usize, usize)]) -> (String, String) {
        let words = [
            "amber", "birch", "cedar", "delta", "ember", "fjord", "grove",
        ];
        let (mut stream, mut said) = (String::new(), String::new());
        for (nth, &(left, from, to)) in columns.iter().enumerate() {
            for row in from..to {
                let word = |by: usize| words[(row + by) % 7];
                let line = format!("{nth}{} {} {}", word(0), word(row / 7 + 1), word(3));
                stream += &lines_at(&[("F1", &line, left, 740.0 - 12.0 * row as f64)]);
                said += &format!("{line} ");
            }
        }
        (stream, said)
    }

    /// The text of a page without its headings and its pictures.
    fn text_of(blocks: &[Block]) -> String {
        (blocks.iter())
            .filter(|block| block.kind == Kind::Text)
            .map(|block| block.text() + " ")
            .collect()
    }

    /// A column that runs down the whole page is read to its end, before those
    /// beside it, over which another article begins. A photo beside the title
    /// is no column that would be cut there.
    #[test]
    fn a_column_beside_two_articles_is_read_whole() {
        let (text, said) = columns_drawn(&[
            (60.0, 21, 55),
            (230.0, 21, 32),
            (400.0, 21, 32),
            (230.0, 37, 55),
            (400.0, 37, 55),
        ]);
        let mut stream = String::from("0.6 g 400 500 140 230 re f 0 g\n");
        stream += "BT /F1 26 Tf 60 700 Td (A title over two of them) Tj ET\n";
        stream += "BT /F1 26 Tf 230 320 Td (Another over the others) Tj ET\n";
        let blocks = drawn("column-whole", &(stream + &text));
        assert_eq!(text_of(&blocks), said);
    }

    /// The space that a photo leaves in the columns that go on under it is not
    /// the end of an article, also where a picture begins beside it.
    #[test]
    fn a_picture_beside_a_photo_does_not_end_the_columns_that_go_on() {
        let (text, said) = columns_drawn(&[
            (30.0, 0, 50),
            (142.0, 0, 14),
            (142.0, 26, 50),
            (254.0, 0, 14),
            (254.0, 26, 50),
            (366.0, 0, 19),
            (478.0, 0, 19),
        ]);
        let mut stream = String::from("0.6 g 145 445 200 120 re f\n");
        stream += "0.4 g 366 150 210 340 re f 0 g\n";
        let blocks = drawn("photo-and-picture", &(stream + &text));
        assert_eq!(text_of(&blocks), said);
    }

    /// A photo that reaches a little into the space between two columns does not
    /// stop them from being read one after the other.
    #[test]
    fn a_photo_may_reach_into_the_space_between_columns() {
        let (text, said) = columns_drawn(&[(30.0, 0, 50), (142.0, 0, 50), (254.0, 0, 30)]);
        let stream = String::from("0.6 g 237 150 117 228 re f 0 g\n");
        let blocks = drawn("photo-at-the-foot", &(stream + &text));
        assert_eq!(text_of(&blocks), said);

        let (text, said) = columns_drawn(&[
            (30.0, 0, 50),
            (142.0, 0, 14),
            (142.0, 30, 50),
            (254.0, 0, 50),
        ]);
        let stream = String::from("0.6 g 125 402 128 168 re f 0 g\n");
        let blocks = drawn("photo-in-the-middle", &(stream + &text));
        assert_eq!(text_of(&blocks), said);

        // Into the next column as well, whose lines beside it are indented.
        let (text, said) = columns_drawn(&[
            (30.0, 0, 50),
            (142.0, 0, 14),
            (142.0, 30, 50),
            (254.0, 0, 14),
            (268.0, 14, 30),
            (254.0, 30, 50),
        ]);
        let stream = String::from("0.6 g 125 402 136 168 re f 0 g\n");
        let blocks = drawn("photo-in-the-next", &(stream + &text));
        assert_eq!(text_of(&blocks), said);
    }

    /// A quote in large type, or a list in small type, that two columns run
    /// around is shown as it is printed, and the columns are read as if it were
    /// not there. So is a quote in the size of the text that stands between two
    /// drawn lines. A heading in a column is still a heading.
    #[test]
    fn columns_run_around_what_is_set_into_them() {
        let words = [
            "amber", "birch", "cedar", "delta", "ember", "fjord", "grove",
        ];
        let up = |row: usize| 700.0 - 12.0 * row as f64;
        for (size, ruled, name) in [
            (14, false, "box-quote"),
            (7, false, "box-list"),
            (10, true, "box-ruled"),
            (14, true, "box-quote-ruled"),
        ] {
            let (mut stream, mut said) = (String::new(), String::new());
            for nth in 0..2 {
                for row in 0..40 {
                    // The lines beside it are shorter, and end or begin at it.
                    let beside = (12..18).contains(&row);
                    let count = if beside { 2 } else { 4 };
                    let line: Vec<&str> = (0..count)
                        .map(|by| words[(row + nth + by * (row / 7 + 1)) % 7])
                        .collect();
                    let line = format!("{nth}{}", line.join(" "));
                    let left = [60.0, if beside { 265.0 } else { 200.0 }][nth];
                    stream += &lines_at(&[("F1", &line, left, up(row))]);
                    said += &format!("{line} ");
                }
            }
            for (nth, line) in ["Set into the", "two columns", "around it"]
                .iter()
                .enumerate()
            {
                let up = up(13) - 18.0 * nth as f64;
                stream += &format!("BT /F1 {size} Tf 145 {up} Td ({line}) Tj ET\n");
            }
            if ruled {
                for up in [up(12) + 3.0, up(17)] {
                    stream += &format!("0.5 w 140 {up} m 255 {up} l S\n");
                }
            }
            let blocks = drawn(name, &stream);
            assert_eq!(text_of(&blocks), said, "{name}");
            let pictures = blocks.iter().filter(|block| block.kind == Kind::Picture);
            assert_eq!(pictures.count(), 1, "{name}");
        }

        let (mut stream, _) = columns_drawn(&[
            (60.0, 0, 40),
            (230.0, 0, 12),
            (230.0, 16, 40),
            (400.0, 0, 40),
        ]);
        stream += "BT /F1 13 Tf 230 591 Td (A heading that is) Tj ET\n";
        stream += "BT /F1 13 Tf 230 575 Td (two lines long) Tj ET\n";
        let blocks = drawn("box-heading", &stream);
        let heading = |block: &Block| matches!(block.kind, Kind::Heading(_));
        let heading = blocks.iter().find(|block| heading(block)).unwrap();
        assert_eq!(heading.text(), "A heading that is two lines long");
    }

    /// The name of a table's row is not read as the beginning of the cell beside
    /// it, which has several lines. The number of an item in a list stays with it.
    #[test]
    fn the_name_of_a_row_is_apart_from_the_cell_beside_it() {
        let cell = [
            "This is the first of the lines that the cell beside the name has",
            "in it, and they go on for as long as any paragraph of the text",
            "does. This is the last one.",
        ];
        let page = |name: &str| {
            let mut stream = String::new();
            for row in 0..3 {
                for (nth, said) in cell.into_iter().enumerate() {
                    let up = 700.0 - 12.0 * nth as f64 - 50.0 * row as f64;
                    if nth == 0 {
                        stream += &lines_at(&[("F1", name, 72.0, up)]);
                    }
                    stream += &lines_at(&[("F1", said, 150.0, up)]);
                }
            }
            stream
        };
        let said = |file: &str, name: &str| -> Vec<String> {
            drawn(file, &page(name)).iter().map(Block::text).collect()
        };
        let cell = cell.join(" ");
        let row = ["open qa", &cell];
        assert_eq!(said("row-names", "open qa"), [row, row, row].concat());
        assert_eq!(said("row-numbers", "1.")[0], format!("1. {cell}"));
    }

    /// A small table that the text runs around has a line over it, one under its
    /// header and one at its foot. What is between two of them is no quote, and
    /// the table is whole.
    #[test]
    fn a_table_that_the_text_runs_around_is_whole() {
        let up = |row: usize| 700.0 - 12.0 * row as f64;
        let long = "The words of this paragraph go on over the whole width of the page, as they do";
        let short = "Beside the table they have less room than";
        let mut stream = String::new();
        for row in 0..24 {
            let said = if (8..15).contains(&row) { short } else { long };
            stream += &lines_at(&[("F1", said, 72.0, up(row))]);
        }
        for line in [up(8) + 8.0, up(10) + 8.0, up(13) + 8.0] {
            stream += &format!("0.8 w 300 {line} m 440 {line} l S\n");
        }
        for (row, cells) in [
            (9, ["Alg.", "Temp 0", "Temp 1"]),
            (11, ["DPO", "0.36", "0.31"]),
            (12, ["PPO", "0.26", "0.23"]),
        ] {
            for (cell, left) in cells.into_iter().zip([305.0, 345.0, 395.0]) {
                stream += &lines_at(&[("F1", cell, left, up(row))]);
            }
        }
        let blocks = drawn("table-beside", &stream);
        let said: Vec<String> = (blocks.iter())
            .filter(|block| block.kind != Kind::Picture)
            .map(Block::text)
            .collect();
        assert!(!said.iter().any(|said| said.contains("DPO")), "{said:?}");
        let table = blocks.iter().find(|block| block.kind == Kind::Picture);
        assert!(
            table.unwrap().area.height > 55.0,
            "{:?}",
            table.unwrap().area
        );
    }

    /// The lines over and under two quotes begin and end at the same places. What
    /// is between the quotes is the end of one article and the title of the next,
    /// and no table.
    #[test]
    fn what_is_between_two_quotes_is_no_table() {
        let words = [
            "amber", "birch", "cedar", "delta", "ember", "fjord", "grove",
        ];
        let up = |row: usize| 700.0 - 12.0 * row as f64;
        let (mut stream, mut said) = (String::new(), String::new());
        for (rows, quote) in [(0..20, 8), (26..46, 34)] {
            for nth in 0..2 {
                for row in rows.clone() {
                    let beside = (quote..quote + 6).contains(&row);
                    let line: Vec<&str> = (0..if beside { 2 } else { 4 })
                        .map(|by| words[(row + nth + by * (row / 7 + 1)) % 7])
                        .collect();
                    let line = format!("{nth}{}", line.join(" "));
                    let left = [60.0, if beside { 265.0 } else { 200.0 }][nth];
                    stream += &lines_at(&[("F1", &line, left, up(row))]);
                    said += &format!("{line} ");
                }
            }
            for up in [up(quote) + 3.0, up(quote + 5)] {
                stream += &format!("0.5 w 140 {up} m 255 {up} l S\n");
            }
            stream += &lines_at(&[("F1", "Set into the two", 150.0, up(quote + 2))]);
        }
        for (word, left) in [("Two", 145), ("so", 212)] {
            stream += &format!("BT /F1 20 Tf {left} {} Td ({word}) Tj ET\n", up(23));
        }
        let blocks = drawn("two-quotes", &stream);
        assert_eq!(text_of(&blocks), said);
        let pictures = blocks.iter().filter(|block| block.kind == Kind::Picture);
        assert_eq!(pictures.count(), 2);
    }

    /// A table with no line at its foot is one picture with all its rows, also
    /// where its cells are centred and begin at other places in each row.
    #[test]
    fn a_table_with_no_line_at_its_foot_is_whole() {
        let mut stream = String::from("72 700 m 460 700 l S 72 684 m 460 684 l S\n");
        stream += &lines_at(&[("F1", "Name Factor First Second Third", 76.0, 689.0)]);
        for row in 0..8 {
            let up = 672.0 - 12.0 * row as f64;
            let shift = [0.0, 7.0, 3.5][row % 3];
            for (nth, cell) in ["MDI", "0.301", "0.113", "0.129", "0.041"]
                .iter()
                .enumerate()
            {
                let left = 80.0 + 80.0 * nth as f64 + shift;
                stream += &lines_at(&[("F1", cell, left, up)]);
            }
        }
        for row in 0..3 {
            stream += &lines_at(&[("F1", PROSE, 72.0, 556.0 - 12.0 * row as f64)]);
        }
        let blocks = drawn("table-no-foot", &stream);
        let kinds: Vec<Kind> = blocks.iter().map(|block| block.kind).collect();
        assert_eq!(kinds, [Kind::Picture, Kind::Text]);
        assert!(blocks[1].text().starts_with("The words around it"));
        assert!(blocks[0].area.top + blocks[0].area.height > 792.0 - 588.0);
    }

    /// The rows of a table, from `up` the page down, each with its cells at
    /// these places.
    fn rows_at(rows: &[&[&str]], places: &[f64], up: f64) -> String {
        let mut stream = String::new();
        for (row, cells) in rows.iter().enumerate() {
            for (cell, left) in cells.iter().zip(places) {
                stream += &lines_at(&[("F1", cell, *left, up - 12.0 * row as f64)]);
            }
        }
        stream
    }

    /// What the rows of a table are called may have as many letters as a narrow
    /// column of text. The table is still one picture, with the header over its
    /// first line and the rows under its last one.
    #[test]
    fn what_the_rows_of_a_table_are_called_is_no_column_of_text() {
        let places = [76.0, 220.0, 300.0, 380.0];
        let mut stream = String::from("72 684 m 460 684 l S 72 633 m 460 633 l S\n");
        stream += &rows_at(&[&["variable", "estimate", "error", "p"]], &places, 688.0);
        let rows: [&[&str]; 4] = [
            &["the intercept", "0.301", "0.113", "0.041"],
            &["a shootout", "0.386", "0.049", "0.000"],
            &["repeated appearance", "0.305", "0.058", "0.000"],
            &["only in the game", "0.223", "0.061", "0.001"],
        ];
        stream += &rows_at(&rows, &places, 673.0);
        let rows: [&[&str]; 3] = [
            &["a national cup", "0.235", "0.036", "0.000"],
            &["an international cup", "0.180", "0.079", "0.113"],
            &["the home team", "0.038", "0.022", "0.332"],
        ];
        stream += &rows_at(&rows, &places, 622.0);
        for row in 0..3 {
            stream += &lines_at(&[("F1", PROSE, 72.0, 556.0 - 12.0 * row as f64)]);
        }
        let blocks = drawn("table-names", &stream);
        let kinds: Vec<Kind> = blocks.iter().map(|block| block.kind).collect();
        assert_eq!(kinds, [Kind::Picture, Kind::Text]);
        let area = Area::of(blocks[0].area);
        assert!(area.top < 792.0 - 695.0 && area.bottom > 792.0 - 598.0);
    }

    /// The last line of a table and the first of the next one have only the
    /// caption between them, and that is no table.
    #[test]
    fn a_caption_between_two_tables_is_not_in_either() {
        let places = [76.0, 220.0, 300.0];
        let rows: [&[&str]; 3] = [
            &["The first model", "44M", "1.18"],
            &["The second", "38M", "1.11"],
            &["Ours", "41M", "1.10"],
        ];
        let mut stream = String::new();
        for up in [700.0, 590.0] {
            for line in [up, up - 16.0, up - 56.0] {
                stream += &format!("72 {line} m 360 {line} l S\n");
            }
            stream += &rows_at(&[&["Model", "Size", "Test"]], &places, up - 11.0);
            stream += &rows_at(&rows, &places, up - 28.0);
        }
        stream += &lines_at(&[("F1", "Table 2: How the small models do", 120.0, 616.0)]);
        let blocks = drawn("two-tables", &stream);
        let kinds: Vec<Kind> = blocks.iter().map(|block| block.kind).collect();
        assert_eq!(kinds, [Kind::Picture, Kind::Caption, Kind::Picture]);
    }

    /// The rows under the last line of a table may be words, with no number to
    /// tell them from text. They begin where the cells over them do.
    #[test]
    fn a_table_of_words_with_no_line_at_its_foot_is_whole() {
        let places = [76.0, 220.0, 300.0];
        let mut stream = String::from("72 700 m 400 700 l S 72 684 m 400 684 l S\n");
        stream += &rows_at(&[&["Method", "Contact", "Notes"]], &places, 689.0);
        let rows: [&[&str]; 5] = [
            &["Way of asking people", "By letter", "Slow but cheap"],
            &["Telephone interview", "By phone", "Quick and dear"],
            &["Personal interview", "At home", "Slow and dear"],
            &["Online questionnaire", "By mail", "Quick and cheap"],
            &["Panel of households", "By diary", "Slow and exact"],
        ];
        stream += &rows_at(&rows, &places, 672.0);
        let blocks = drawn("table-of-words", &stream);
        let kinds: Vec<Kind> = blocks.iter().map(|block| block.kind).collect();
        assert_eq!(kinds, [Kind::Picture]);
    }

    /// The lines of a table may be so many that they cover as much of it as a
    /// pale photo would. Its cells are still no lines that run around a photo.
    #[test]
    fn a_table_with_many_lines_is_no_photo() {
        let places = [76.0, 160.0];
        let rows: [&[&str]; 6] = [
            &[
                "Spring",
                "Crocus, tulip, violet, primrose, anemone, cowslip, hyacinth",
            ],
            &[
                "Summer",
                "Poppy, cornflower, foxglove, lavender, campion, lupin, rose",
            ],
            &[
                "Autumn",
                "Dahlia, aster, heather, sedum, cyclamen, saffron, colchicum",
            ],
            &[
                "Winter",
                "Snowdrop, hellebore, aconite, camellia, jasmine, mahonia",
            ],
            &[
                "Woods",
                "Bluebell, ramson, sorrel, woodruff, celandine, hepatica",
            ],
            &[
                "Water",
                "Iris, marigold, lotus, rush, sedge, reed, lily, watercress",
            ],
        ];
        let mut stream = String::from("1 w 72 712 m 480 712 l S\n");
        let mut up = 700.0;
        for (nth, row) in rows.iter().enumerate() {
            stream += &rows_at(&[row], &places, up);
            // One has a second line, and passes for text.
            if nth == 1 {
                up -= 12.0;
                stream += &rows_at(
                    &[&["", "and chamomile, knapweed, betony, larkspur, sweet pea"]],
                    &places,
                    up,
                );
            }
            stream += &format!("72 {} m 480 {} l S\n", up - 4.0, up - 4.0);
            up -= 15.0;
        }
        let said = text_of(&drawn("table-many-lines", &stream));
        assert!(
            !said.contains("aconite") && !said.contains("sedge"),
            "{said}"
        );
    }

    /// The entries of a timeline stand beside each other and are too short to
    /// pass for columns. The file has each of them whole, and they are read
    /// like that. What it has line by line may be a table, and stays in rows.
    #[test]
    fn short_texts_beside_each_other_are_read_one_by_one() {
        let entries = [
            ["1987", "The first of them", "is a new paper", "in town"],
            ["1992", "A second name", "is on its cover", "from now"],
            ["2006", "Number hundred", "is printed with", "colours"],
        ];
        let line = |nth: usize, row: usize| {
            let said = entries[nth][row];
            // About the middle of its entry.
            let left = 120.0 + 110.0 * nth as f64 - 2.4 * said.len() as f64;
            lines_at(&[("F1", said, left, 600.0 - 12.0 * row as f64)])
        };
        let read = |name: &str, stream: String| -> String {
            let said: Vec<String> = (drawn(name, &stream).iter())
                .map(|block| block.text())
                .collect();
            said.join(" ")
        };
        let by_entry = (0..12).map(|at| line(at / 4, at % 4)).collect();
        assert_eq!(read("timeline", by_entry), entries.concat().join(" "));
        let by_row = (0..12).map(|at| line(at % 3, at / 3)).collect();
        assert!(read("timeline-rows", by_row).starts_with("1987 1992 2006"));
    }

    /// An entry that stands further away from the others is still read in its
    /// turn.
    #[test]
    fn a_short_text_further_away_is_read_in_its_turn() {
        let entries: [&[&str]; 3] = [
            &["1987", "The first of them", "is a new paper", "in town"],
            &["1992", "A second name", "is on its cover", "from now"],
            &["2006", "Number hundred", "is printed with", "colours"],
        ];
        let stream: String = (entries.iter().zip([90.0, 230.0, 340.0]))
            .flat_map(|(lines, left)| {
                let rows = (lines.iter().enumerate()).map(move |(row, line)| (row, line, left));
                rows.map(|(row, line, left)| {
                    lines_at(&[("F1", line, left, 600.0 - 12.0 * row as f64)])
                })
            })
            .collect();
        let blocks = drawn("timeline-apart", &stream);
        let said: Vec<String> = blocks.iter().map(|block| block.text()).collect();
        assert_eq!(said.join(" "), entries.concat().join(" "));
    }

    /// A few programs write a table column by column. Its cells begin right under
    /// each other, and none goes on in the next one.
    #[test]
    fn a_table_written_column_by_column_is_a_picture() {
        let columns: [&[&str]; 3] = [
            &["Country", "Germany", "Portugal", "Argentina", "Australia"],
            &[
                "Capital city",
                "Berlin",
                "Lisbon",
                "Buenos Aires",
                "Canberra",
            ],
            &[
                "Main language",
                "German",
                "Portuguese",
                "Spanish",
                "English",
            ],
        ];
        let mut stream = String::new();
        for (cells, left) in columns.iter().zip([100.0, 180.0, 260.0]) {
            for (row, cell) in cells.iter().enumerate() {
                stream += &lines_at(&[("F1", cell, left, 600.0 - 13.0 * row as f64)]);
            }
        }
        let blocks = drawn("table-by-column", &stream);
        let kinds: Vec<Kind> = blocks.iter().map(|block| block.kind).collect();
        assert_eq!(kinds, [Kind::Picture]);
    }

    /// Lines that follow the outline of a photo are in the rectangle around it,
    /// and are still the text of their column. So is a word that a wide space
    /// sets apart from its line. The photo is after the column's text.
    #[test]
    fn lines_that_follow_the_outline_of_a_photo_are_text() {
        let words = [
            "amber", "birch", "cedar", "delta", "ember", "fjord", "grove",
        ];
        let up = |row: usize| 700.0 - 12.0 * row as f64;
        // A triangle under the diagonal from the left at the foot of row 24 to
        // the right at the top of row 14.
        let (foot, top) = (up(24), up(14) + 8.0);
        for (rows, name) in [(40, "outline"), (25, "outline-at-the-foot")] {
            let mut stream = format!("0.6 g 60 {foot} m 185 {foot} l 185 {top} l f 0 g\n");
            let mut said = String::new();
            for nth in 0..2 {
                for row in 0..rows {
                    let count = match row {
                        14..25 if nth == 0 => [4, 3, 3, 2, 2, 2, 1, 1, 0, 0, 0][row - 14],
                        _ => 4,
                    };
                    let line: Vec<String> = (0..count)
                        .map(|by| words[(row + nth + by * (row / 7 + 1)) % 7].to_string())
                        .collect();
                    let left = 60.0 + 140.0 * nth as f64;
                    match nth == 0 && row == 18 {
                        true => {
                            for (word, left) in line.iter().zip([left, left + 42.0]) {
                                stream += &lines_at(&[("F1", word, left, up(row))]);
                            }
                        }
                        false => stream += &lines_at(&[("F1", &line.join(" "), left, up(row))]),
                    }
                    if count > 0 {
                        said += &format!("{} ", line.join(" "));
                    }
                }
            }
            let blocks = drawn(name, &stream);
            assert_eq!(text_of(&blocks), said, "{name}");
            let photo = blocks.iter().position(|block| block.kind == Kind::Picture);
            let photo = photo.unwrap();
            assert!(photo > 0 && photo < blocks.len() - 1, "{name}");
            assert!(blocks[photo + 1].area.left > 190.0, "{name}");
        }
    }

    /// A photo behind the text, which the lines cut into pieces, is no figure,
    /// and does not mix the columns. One that has no text over it is.
    #[test]
    fn a_photo_behind_the_text_is_left_out() {
        let (text, said) = columns_drawn(&[(60.0, 0, 40), (170.0, 0, 40)]);
        let mut behind = String::from("0.6 g\n");
        for (across, down) in (0..5).flat_map(|across| (0..10).map(move |down| (across, down))) {
            let (left, up) = (50 + 40 * across, 260 + 48 * down);
            behind += &format!("{left} {up} 33 37 re f\n");
        }
        behind += "400 500 60 60 re f 0 g\n";
        let blocks = drawn("photo-behind", &(behind + &text));
        assert_eq!(text_of(&blocks), said);
        let pictures: Vec<f64> = (blocks.iter())
            .filter(|block| block.kind == Kind::Picture)
            .map(|block| block.area.left.round())
            .collect();
        assert_eq!(pictures, [397.0]);
    }

    /// A small figure close to text in a coloured box is no piece of a photo.
    #[test]
    fn a_figure_beside_a_coloured_box_stays() {
        let words = "amber birch cedar delta ember";
        let mut stream = String::from("0.8 g 50 440 170 312 re f 50 200 170 180 re f 0 g\n");
        stream += "1 0 0 RG 2 w 70 385 m 70 435 l 150 435 l 70 395 m 100 420 l 150 400 l S\n";
        for row in (0..24).chain(31..44) {
            stream += &lines_at(&[("F1", words, 60.0, 740.0 - 12.0 * row as f64)]);
        }
        let blocks = drawn("figure-and-box", &stream);
        let pictures = blocks.iter().filter(|block| block.kind == Kind::Picture);
        assert_eq!(pictures.count(), 1);
    }

    /// What was put on a page is shown, also where a photo is behind it.
    #[test]
    fn what_is_put_on_a_photo_behind_the_text_stays() {
        let pieces: Vec<Piece> = (0..12)
            .map(|from| (from, 100.0 + 12.0 * from as f64))
            .map(|(from, top)| Piece {
                from,
                to: from + 1,
                area: Area {
                    left: 60.0,
                    top,
                    right: 260.0,
                    bottom: top + 9.6,
                },
                base: top + 7.4,
                size: 10.0,
                letters: 40,
                bold: 0,
                italic: 0,
                maths: 0,
                odd: 0,
                turned: false,
            })
            .collect();
        // White around the lines, so that the paper is not the photo's shade.
        let mut bare = vec![255u8; 600 * 800];
        for row in bare.chunks_mut(600).skip(90).take(170) {
            row[50..300].fill(80);
        }
        let ink = Ink {
            grey: &bare,
            bare: &bare,
            width: 600,
            height: 800,
            across: 1.0,
            down: 1.0,
        };
        let [cut, put] = [100.0, 150.0].map(|left| Rect {
            left,
            top: 140.0,
            width: 20.0,
            height: 12.0,
        });
        let patch = |area| Patch {
            area: Area::of(area),
            hollow: false,
        };
        let mut rest = vec![patch(cut), patch(put)];
        without_backdrop(&mut rest, &[put], &ink, 255, &pieces, &[1; 12], 10.0);
        let left: Vec<Area> = rest.iter().map(|patch| patch.area).collect();
        assert_eq!(left, [Area::of(put)]);
    }

    /// The lines of a narrow column are as short as a figure's labels. They are
    /// not taken for a part of the photo close beside them, also where its
    /// credit is set sideways between the two.
    #[test]
    fn a_narrow_column_is_not_a_part_of_the_photo_beside_it() {
        let words = [
            "amber", "birch", "cedar", "delta", "ember", "fjord", "grove",
        ];
        let line = |row: usize| {
            [row, row / 7 + 1, 3]
                .map(|by| words[(row + by) % 7])
                .join(" ")
        };
        let up = |row: usize| 700.0 - 12.0 * row as f64;
        let mut stream = format!("0.6 g 155 {} 300 250 re f 0 g\n", up(24));
        stream += &format!(
            "BT /F1 6 Tf 0 1 -1 0 152 {} Tm (Photo: A. Name) Tj ET\n",
            up(16)
        );
        for row in 0..40 {
            stream += &lines_at(&[("F1", &line(row), 60.0, up(row))]);
            if row > 25 {
                let line = format!("The article under the photo goes on in its line {row}, here.");
                stream += &lines_at(&[("F1", &line, 170.0, up(row))]);
            }
        }
        let blocks = drawn("photo-narrow", &stream);
        let said: Vec<String> = (blocks.iter())
            .filter(|block| block.kind == Kind::Text)
            .map(Block::text)
            .collect();
        let column: Vec<String> = (0..40).map(line).collect();
        assert!(said.join(" ").contains(&column.join(" ")), "{said:?}");
        let photo = blocks.iter().find(|block| block.kind == Kind::Picture);
        assert!(photo.unwrap().area.left > 140.0);
    }

    /// Where two columns cannot be told apart beside a photo that reaches into
    /// one of them, no line is read from one into the other. They may be shown
    /// as they are printed.
    #[test]
    fn columns_beside_a_photo_are_never_read_across() {
        let up = |row: usize| 700.0 - 12.0 * row as f64;
        let mut stream = format!("0.6 g 312 {} 238 340 re f 0 g\n", up(27));
        let heading = "A heading over two of the columns, beside it";
        stream += &lines_at(&[("F2", heading, 60.0, up(0))]);
        for row in 2..44 {
            for (column, left) in [("left", 60.0), ("middle", 210.0), ("right", 390.0)] {
                if column != "right" || row > 28 {
                    let line = format!("Line {row} of the {column} one");
                    stream += &lines_at(&[("F1", &line, left, up(row))]);
                }
            }
        }
        let blocks = drawn("photo-columns", &stream);
        for block in blocks.iter().filter(|block| block.kind != Kind::Picture) {
            let said = block.text();
            // The middle column begins with line 2, after the end of the left.
            for row in 3..44 {
                let across = format!("left one Line {row} of the middle one");
                assert!(!said.contains(&across), "{said}");
            }
        }
    }

    /// A photo between two columns that takes a part of the width of both. The
    /// lines beside it are shorter than the others, and end no paragraph.
    #[test]
    fn text_beside_a_photo_is_in_the_paragraph_around_it() {
        let up = |row: usize| 700.0 - 12.0 * row as f64;
        let mut stream = format!("0.6 g 190 {} 230 104 re f 0 g\n", up(22));
        let mut said = [const { String::new() }; 2];
        for row in 0..40 {
            let beside = (14..23).contains(&row);
            for (column, part) in ["Left", "Right"].into_iter().enumerate() {
                let line = match beside {
                    true => format!("{part} words in line {row}"),
                    false => format!("{part} words that go on for all of line {row}"),
                };
                let left = [60.0, if beside { 430.0 } else { 320.0 }][column];
                stream += &lines_at(&[("F1", &line, left, up(row))]);
                said[column] += &format!("{line} ");
            }
        }
        let blocks = drawn("photo-between", &stream);
        let text: Vec<String> = (blocks.iter())
            .filter(|block| block.kind == Kind::Text)
            .map(Block::text)
            .collect();
        assert_eq!(text, said.map(|said| said.trim_end().to_string()));
    }

    /// A title over two of three columns. The column beside it is read whole,
    /// and is not cut off at the title. If the title is under a clear space
    /// that ends the columns over it, it begins another article, and they are
    /// read before it.
    #[test]
    fn a_title_does_not_cut_the_column_beside_it() {
        let up = |row: usize| 700.0 - 12.0 * row as f64;
        let title = |left: f64, row: usize| {
            let up = up(row);
            format!("BT /F1 26 Tf {left} {up} Td (A title over both columns) Tj ET\n")
        };
        let column = |part: &str, left: f64, rows: std::ops::Range<usize>| -> String {
            let words = ["amber", "birch", "cedar", "delta", "ember"];
            let line = |row: usize| {
                let (one, two) = (words[row % 5], words[row / 5 % 5]);
                lines_at(&[("F1", &format!("{part} {one} {two} goes on"), left, up(row))])
            };
            rows.map(line).collect()
        };
        // The columns and the title in the order they are read in.
        let order = |name: &str, stream: &str| -> Vec<String> {
            let parts = ["one", "two", "three", "A", "four", "five", "six"];
            let text: Vec<String> = drawn(name, stream).iter().map(Block::text).collect();
            let mut said: Vec<String> = (text.join(" ").split(' '))
                .filter(|word| parts.contains(word))
                .map(str::to_string)
                .collect();
            said.dedup();
            said
        };
        let beside = [
            column("one", 60.0, 0..45),
            title(230.0, 2),
            column("two", 230.0, 5..45),
            column("three", 400.0, 5..45),
        ];
        assert_eq!(
            order("title-beside", &beside.concat()),
            ["one", "A", "two", "three"]
        );
        let under = [
            column("one", 60.0, 0..20),
            column("two", 230.0, 0..20),
            column("three", 400.0, 0..20),
            title(60.0, 24),
            column("four", 60.0, 27..50),
            column("five", 230.0, 27..50),
            column("six", 400.0, 23..50),
        ];
        assert_eq!(
            order("title-under", &under.concat()),
            ["one", "two", "three", "A", "four", "five", "six"]
        );
    }

    /// Under a box across two of three columns are two more lines of each. That
    /// is too little text to show the space between the two, but the text over
    /// the box has shown it.
    #[test]
    fn the_last_lines_of_two_columns_are_not_mixed() {
        let up = |row: usize| 700.0 - 12.0 * row as f64;
        let mut stream = format!("0.6 g 225 {} 325 40 re f 0 g\n", up(33));
        for (column, part) in ["one", "two", "three"].into_iter().enumerate() {
            for row in (0..37).filter(|row| column == 0 || !(29..35).contains(row)) {
                let line = format!("{part} {} goes on", ["amber", "birch", "cedar"][row % 3]);
                let left = [60.0, 230.0, 400.0][column];
                stream += &lines_at(&[("F1", &line, left, up(row))]);
            }
        }
        let blocks = drawn("last-lines", &stream);
        let text: Vec<String> = blocks.iter().map(Block::text).collect();
        let text = text.join(" ");
        let mut order: Vec<&str> = (text.split(' '))
            .filter(|word| ["one", "two", "three"].contains(word))
            .collect();
        order.dedup();
        // The lines over the box are read before those under it.
        assert_eq!(order, ["one", "two", "three", "two", "three"]);
    }

    /// The third column begins further down than the two beside it, as it does
    /// under a photo. The two are not cut there. A box further down cuts them.
    #[test]
    fn columns_are_not_cut_where_the_next_one_begins() {
        let up = |row: usize| 700.0 - 12.0 * row as f64;
        let mut stream = format!("0.6 g 55 {} 300 40 re f 0 g\n", up(33));
        for (column, part) in ["one", "two", "three"].into_iter().enumerate() {
            for row in 0..45 {
                if (29..35).contains(&row) && column < 2 || row < 15 && column == 2 {
                    continue;
                }
                let line = format!("{part} {} goes on", ["amber", "birch", "cedar"][row % 3]);
                let left = [60.0, 230.0, 400.0][column];
                stream += &lines_at(&[("F1", &line, left, up(row))]);
            }
        }
        let blocks = drawn("begins-further-down", &stream);
        let text: Vec<String> = blocks.iter().map(Block::text).collect();
        let text = text.join(" ");
        let mut order: Vec<&str> = (text.split(' '))
            .filter(|word| ["one", "two", "three"].contains(word))
            .collect();
        order.dedup();
        assert_eq!(order, ["one", "two", "one", "two", "three"]);
    }

    /// The file of this page has its two columns line by line in turn. In
    /// order, the left one is whole before the right one begins, no word is
    /// lost, and a paragraph is one although its lines are apart in the file.
    #[test]
    fn the_words_are_put_in_the_order_they_are_read_in() {
        let document = crate::render::open(&crate::fixture::columns_pdf()).unwrap();
        let page = read(document.as_ref(), 0).unwrap();
        let order = page.in_order();
        let drawn = |text: &PageText| -> Vec<usize> {
            (0..text.chars.len())
                .filter(|&at| text.boxes[at].width > 0.0 && !blank(text.chars[at]))
                .collect()
        };
        let here = drawn(&order.text);
        assert_eq!(here.len(), drawn(&page.text).len());
        for &at in &here {
            assert_eq!(order.text.chars[at], page.text.chars[order.at[at] as usize]);
        }
        let rights: Vec<bool> = (here.iter())
            .map(|&at| order.text.glyph(at))
            .filter(|cell| cell.top > 80.0)
            .map(|cell| cell.left > 300.0)
            .collect();
        assert!(rights.is_sorted(), "left before right");
        let (from, to) = order.paragraph(here[here.len() / 4]).unwrap();
        let said = crate::select::quote_on_one_line(&order.text, from, to);
        assert_eq!(said, page.blocks[1].text());
    }

    /// A letter keeps its place in the page's text.
    #[test]
    fn a_letter_knows_its_character() {
        let (text, blocks) = read_first(&crate::fixture::columns_pdf());
        for letter in blocks.iter().flat_map(|block| &block.letters) {
            assert!(letter.c == ' ' || text.chars[letter.at as usize] == letter.c);
        }
    }

    /// A figure is a picture, and the picture is where it is printed.
    #[test]
    fn what_is_drawn_is_a_picture() {
        let (_, blocks) = read_first(&crate::fixture::margins_pdf());
        assert!(blocks.iter().any(|block| block.kind == Kind::Picture));
    }

    /// What is filled into a form is drawn over the page, and is a picture as
    /// anything drawn is. A field with nothing in it is none.
    #[test]
    fn what_is_put_on_a_page_is_a_picture() {
        let (_, blocks) = read_first(&crate::fixture::form_pdf());
        let shown = |left: f64, top: f64| {
            blocks.iter().any(|block| {
                let area = block.area;
                block.kind == Kind::Picture
                    && (area.left..area.left + area.width).contains(&left)
                    && (area.top..area.top + area.height).contains(&top)
            })
        };
        assert!(shown(80.0, 130.0), "the name filled in: {blocks:?}");
        assert!(shown(80.0, 183.0), "a check box: {blocks:?}");
        assert!(shown(80.0, 400.0), "a field nobody can change: {blocks:?}");
        assert!(!shown(200.0, 320.0), "an empty field: {blocks:?}");
        // A box is in the picture its label is in.
        let boxed = |left: f64, top: f64, label: f64| {
            blocks.iter().any(|block| {
                let area = Area::of(block.area);
                block.kind == Kind::Picture
                    && area.left < left
                    && area.right > label
                    && (area.top..area.bottom).contains(&top)
            })
        };
        assert!(boxed(80.0, 183.0, 120.0), "I agree: {blocks:?}");
        assert!(boxed(80.0, 233.0, 120.0), "Small: {blocks:?}");
        assert!(boxed(180.0, 233.0, 220.0), "Large: {blocks:?}");
    }

    /// A word with a line drawn through it is shown as it is printed, and one
    /// with a line under it is a word like any other.
    #[test]
    fn what_is_struck_out_is_shown_as_it_is_printed() {
        let lines =
            "BT /F1 10 Tf 12 TL 72 700 Td (The tenant shall not pay for the repairs that) Tj T* \
                     (the owner of the house has asked somebody for.) Tj ET\n";
        let ruled = |up: f64| {
            let stream = format!("{lines}0.6 w 147 {up} m 163 {up} l S");
            let path = crate::fixture::drawn_pdf(&format!("ruled-{up}"), &[&stream]);
            read_first(&path).1[0].text()
        };
        let rest = "pay for the repairs that the owner of the house has asked somebody for.";
        assert_eq!(ruled(702.6), format!("The tenant shall {PRINTED} {rest}"));
        assert_eq!(ruled(698.4), format!("The tenant shall not {rest}"));
        // Words that are not drawn themselves stand for a scan's, whose own
        // strokes are lines too.
        let hidden = lines.replace("BT", "BT 3 Tr");
        let stream = format!("{hidden}0.6 w 147 702.6 m 163 702.6 l S");
        let path = crate::fixture::drawn_pdf("ruled-scan", &[&stream]);
        let said: String = read_first(&path).1.iter().map(Block::text).collect();
        assert_eq!(said, "not pay");
    }

    /// Some files draw a word's accent only after the word, and it is on its
    /// letter all the same. One with no character of its own is printed.
    #[test]
    fn an_accent_drawn_after_its_word_is_on_its_letter() {
        let said = |accent: &str, left: f64| {
            let stream = format!(
                "BT /F1 10 Tf 72 700 Td (See Rucker ) Tj ET BT /F1 10 Tf {left} 700 Td ({accent}) Tj \
                 ET BT /F1 10 Tf 127 700 Td (and all of the others who have written about it since.) Tj ET"
            );
            let path = crate::fixture::drawn_pdf(&format!("accent-{left}"), &[&stream]);
            let said: Vec<String> = read_first(&path).1.iter().map(Block::text).collect();
            said
        };
        // A dieresis over the "u", and a macron over the "k".
        assert_eq!(
            said("\\310", 100.9),
            ["See Rücker and all of the others who have written about it since."]
        );
        assert_eq!(
            said("\\305", 111.2),
            [format!(
                "See Ruc{PRINTED}er and all of the others who have written about it since."
            )]
        );
    }

    /// Some files draw an accent in the middle of its word, after other letters
    /// of it, and pdfium puts a space on both sides. The word stays one.
    #[test]
    fn an_accent_drawn_in_the_middle_of_its_word_does_not_part_it() {
        let show = |said: &str, left: f64| format!("BT /F1 10 Tf {left} 700 Td ({said}) Tj ET ");
        // The accent of the "u" comes after the "l", and that of the "e" after it.
        let stream = show("See Ruckl", 72.0)
            + &show("\\310", 100.9)
            + &show("e and others", 117.58)
            + &show("\\302", 118.6)
            + &show("who have written about all of it since.", 180.0);
        let (page, blocks) = read_first(&crate::fixture::drawn_pdf("accent-within", &[&stream]));
        let raw: String = page.chars.iter().collect();
        assert!(raw.contains("Ruckl "), "pdfium parts it: {raw:?}");
        let said: Vec<String> = blocks.iter().map(Block::text).collect();
        assert_eq!(
            said,
            ["See Rücklé and others who have written about all of it since."]
        );
    }

    /// Where the file has no spaces, pdfium puts one into every gap that is wide
    /// enough. One that is a little narrower than the others gets one as well.
    #[test]
    fn a_space_that_the_text_leaves_out_is_put_back() {
        let line = "[(sind) -150 (nur) -134 (ihre) -150 (Mittel) -150 (in) -150 (der)] TJ";
        let stream = format!("BT /F1 10 Tf 60 700 Td {line} ET\n");
        let (text, blocks) = read_first(&crate::fixture::drawn_pdf("lost-space", &[&stream]));
        let file: String = text.chars.iter().collect();
        assert_eq!(file, "sind nurihre Mittel in der");
        assert_eq!(blocks[0].text(), "sind nur ihre Mittel in der");
    }

    /// The bullets of a font with no name are not the signs that they are
    /// called, and each still begins an item.
    #[test]
    fn a_bullet_nobody_can_name_is_shown_as_it_is_printed() {
        let (_, blocks) = read_first(&crate::fixture::bullets_pdf());
        let said: Vec<String> = blocks.iter().map(Block::text).collect();
        let item = |said: &str| format!("{PRINTED} the {said}");
        assert_eq!(
            said[1..],
            [item("first"), item("second"), item("third")],
            "{said:?}"
        );
    }

    /// What a content stream draws, read as a page of its own.
    fn drawn(name: &str, stream: &str) -> Vec<Block> {
        read_first(&crate::fixture::drawn_pdf(name, &[stream])).1
    }

    /// The lines of a content stream, each with its font, its left edge and
    /// how far up the page it is.
    fn lines_at(lines: &[(&str, &str, f64, f64)]) -> String {
        (lines.iter())
            .map(|(font, said, left, up)| {
                format!("BT /{font} 10 Tf {left} {up} Td ({said}) Tj ET\n")
            })
            .collect()
    }

    const PROSE: &str = "The words around it are set in lines as long as this one is, and go on.";

    /// The rows of what a program printed stay whole, however far apart their
    /// cells are, and nothing of the lines around them is in the picture.
    #[test]
    fn the_rows_of_a_programs_output_stay_whole() {
        let mut lines = vec![("F1", PROSE, 72.0, 700.0)];
        for row in 0..8 {
            let up = 688.0 - 12.0 * row as f64;
            lines.push(("F2", "Aronson 1948", 72.0, up));
            lines.push(("F2", "0.325584765", 330.0, up));
        }
        lines.push(("F1", PROSE, 72.0, 592.0));
        let blocks = drawn("output", &lines_at(&lines));
        let kinds: Vec<Kind> = blocks.iter().map(|block| block.kind).collect();
        assert_eq!(kinds, [Kind::Text, Kind::Picture, Kind::Text]);
        let area = Area::of(blocks[1].area);
        assert!(area.left < 72.0 && area.right > 396.0, "{area:?}");
        for text in [&blocks[0], &blocks[2]] {
            assert!(!Area::of(text.area).meets(&area), "{text:?} and {area:?}");
        }
    }

    /// A table whose lines leave out the names of its rows is one picture
    /// with them, and the sentence that it stands in goes on after it.
    #[test]
    fn a_table_has_the_names_of_its_rows() {
        let lines = [
            (
                "F1",
                "The results of the studies can be put in tables, given by",
                72.0,
                700.0,
            ),
            ("F1", "Treated", 180.0, 665.0),
            ("F1", "ai", 240.0, 665.0),
            ("F1", "bi", 280.0, 665.0),
            ("F1", "Control", 180.0, 645.0),
            ("F1", "ci", 240.0, 645.0),
            ("F1", "di", 280.0, 645.0),
            (
                "F1",
                "for which one of the outcome measures is calculated here.",
                72.0,
                610.0,
            ),
        ];
        let grid = "0.5 w 228 638 80 40 re S 228 658 m 308 658 l S 268 638 m 268 678 l S\n";
        let blocks = drawn("named-rows", &(lines_at(&lines) + grid));
        let kinds: Vec<Kind> = blocks.iter().map(|block| block.kind).collect();
        assert_eq!(kinds, [Kind::Text, Kind::Picture, Kind::Text]);
        assert!(blocks[1].area.left < 180.0, "{:?}", blocks[1].area);
    }

    /// An author's last line belongs to the names over it, and not to the
    /// ones in the next row, which stand in other columns.
    #[test]
    fn a_grid_of_authors_is_read_name_by_name() {
        let mut lines = Vec::new();
        for (middle, name) in [
            (140.0, "Aparna Patel"),
            (306.0, "Huifen Chan"),
            (470.0, "Charles Palmer"),
        ] {
            lines.push(("F1", name, middle - 30.0, 700.0));
            lines.push(("F1", "A Laboratory for Sciences", middle - 58.0, 688.0));
            lines.push(("F1", "A Town in a Country", middle - 45.0, 676.0));
        }
        lines.push(("F1", "cpalmer@example.com", 420.0, 664.0));
        for (middle, name) in [(223.0, "John Smith"), (388.0, "Julius Kumquat")] {
            lines.push(("F1", name, middle - 25.0, 640.0));
            lines.push(("F1", "The Consortium for Research", middle - 63.0, 628.0));
        }
        for row in 0..4 {
            for left in [72.0, 330.0] {
                let said = "The paper itself is in two columns of text.";
                lines.push(("F1", said, left, 590.0 - 12.0 * row as f64));
            }
        }
        let said: String = (drawn("authors", &lines_at(&lines)).iter())
            .map(|block| block.text() + "\n")
            .collect();
        let at = |words: &str| {
            said.find(words)
                .unwrap_or_else(|| panic!("{words} in {said}"))
        };
        assert!(at("Charles Palmer") < at("cpalmer@"), "{said}");
        assert!(at("cpalmer@") < at("John Smith"), "{said}");
    }

    /// An item inside another knows how deep it is, also after a paragraph
    /// that belongs to one of them, and the text after the list is in none.
    #[test]
    fn a_list_inside_a_list_is_set_in() {
        let lines = [
            ("F1", "Here is what there is to do about it:", 72.0, 700.0),
            ("F1", "1. The first of the things", 82.0, 680.0),
            ("F1", "\\(a\\) with a part of it", 102.0, 660.0),
            ("F1", "\\(b\\) and another part", 102.0, 640.0),
            ("F1", "2. The second one", 82.0, 620.0),
            ("F1", "And that was all of it.", 72.0, 590.0),
        ];
        let depths: Vec<usize> = (drawn("nested", &lines_at(&lines)).iter())
            .map(|block| block.depth)
            .collect();
        assert_eq!(depths, [0, 0, 1, 1, 0, 0]);
    }

    /// A list inside a list goes on in the next column and on the next page,
    /// wherever those are. Text further out ends it, and so does another
    /// list.
    #[test]
    fn a_list_inside_a_list_goes_on() {
        let depths = |name: &str, streams: &[&str]| -> Vec<Vec<usize>> {
            let path = crate::fixture::drawn_pdf(name, streams);
            let document = crate::render::open(&path).unwrap();
            (0..streams.len())
                .map(|page| {
                    let read = read(document.as_ref(), page).unwrap();
                    read.blocks.iter().map(|block| block.depth).collect()
                })
                .collect()
        };
        let list = [
            ("F1", "1. The first of the things", 82.0, 120.0),
            ("F1", "\\(a\\) with a part of it", 102.0, 100.0),
        ];
        let next = |across: f64| {
            [
                ("F1", "\\(b\\) and another part", 102.0 + across, 700.0),
                ("F1", "\\(c\\) and one more", 102.0 + across, 680.0),
                ("F1", "2. The second one", 82.0 + across, 660.0),
            ]
        };
        // Both columns have text beside the other's list.
        let prose = |left: f64, up: f64| ("F1", "The paper itself is in two columns.", left, up);
        let mut columns: Vec<_> = (0..45)
            .map(|line| prose(72.0, 700.0 - 12.0 * line as f64))
            .collect();
        columns.extend(list);
        columns.extend(next(250.0));
        columns.extend((0..45).map(|line| prose(322.0, 630.0 - 12.0 * line as f64)));
        assert_eq!(
            depths("list-columns", &[&lines_at(&columns)]),
            [[0, 0, 1, 1, 1, 0, 0]]
        );
        let (one, two) = (lines_at(&list), lines_at(&next(20.0)));
        assert_eq!(
            depths("list-pages", &[&one, &two]),
            [vec![0, 1], vec![1, 1, 0]]
        );
        let ended = lines_at(&[("F1", "That was the list.", 72.0, 720.0)]) + &two;
        assert_eq!(depths("list-ended", &[&one, &ended])[1], [0; 4]);
        let other = lines_at(&[
            ("F1", "1. Another list", 102.0, 700.0),
            ("F1", "2. It goes on", 102.0, 680.0),
        ]);
        assert_eq!(depths("list-other", &[&one, &other])[1], [0, 0]);
    }

    /// A small table with a caption is not an equation: the sentence goes on
    /// on the other side of it.
    #[test]
    fn a_sentence_goes_on_after_a_small_table() {
        let first = "This sentence is cut in two by a table that has nothing to do with";
        let lines = [
            ("F1", first, 72.0, 700.0),
            ("F1", "Table 1: The numbers.", 72.0, 670.0),
            ("F1", "One", 90.0, 650.0),
            ("F1", "Two", 190.0, 650.0),
            ("F1", "Three", 290.0, 650.0),
            ("F1", "the words around it, and then it ends.", 72.0, 610.0),
        ];
        let rules = "0.5 w 72 662 m 372 662 l S 72 644 m 372 644 l S\n";
        let blocks = drawn("small-table", &(lines_at(&lines) + rules));
        assert_eq!(
            blocks[0].text(),
            format!("{first} the words around it, and then it ends.")
        );
        let kinds: Vec<Kind> = blocks[1..].iter().map(|block| block.kind).collect();
        assert_eq!(kinds, [Kind::Caption, Kind::Picture]);
    }

    /// pdfium puts spaces around what is not on the line. An exponent has none
    /// on the page, and a word after it does.
    #[test]
    fn an_exponent_touches_its_letter() {
        let stream = "BT 72 700 Td /F1 10 Tf (The variance is called s) Tj /F1 7 Tf 4 Ts (2) Tj \
                      0 Ts /F1 10 Tf (, and s) Tj /F1 7 Tf 4 Ts (2) Tj 0 Ts /F1 10 Tf \
                      ( is what the rest of it is about.) Tj ET";
        assert_eq!(
            drawn("exponent", stream)[0].text(),
            "The variance is called s2, and s2 is what the rest of it is about."
        );
    }

    /// An address that a line's end breaks is one word, and the word after an
    /// address is another.
    #[test]
    fn an_address_over_two_lines_has_no_space() {
        let goes_on = |before: &str, after: &str| {
            let letter = |c| Letter { c, at: 0, look: 0 };
            let before: Vec<Letter> = before.chars().map(letter).collect();
            address_goes_on(&before, &after.chars().collect::<Vec<_>>())
        };
        assert!(goes_on(
            "URL http://CRAN.",
            "R-project.org/package=metafor."
        ));
        assert!(goes_on("(http:", "//www.spss.com/)"));
        assert!(goes_on("https://doi.org/", "10.1145/1122445"));
        assert!(goes_on("http://www.cc-ims.net/", "revman/."));
        assert!(!goes_on(
            "See http://www.stata.com/.",
            "Sterne JAC wrote it."
        ));
        assert!(!goes_on("See http://www.stata.com/", "and the others."));
        assert!(goes_on("https://doi.org/10.1037/0033-2909.", "112.1.155"));
        let data = "The data are at https://osf.io/abcd";
        for next in ["Self-report measures were", "U.S. adults", "Yes/No items"] {
            assert!(!goes_on(&format!("{data}."), next), "{next}");
            assert!(!goes_on(&format!("{data}/."), next), "{next}");
        }
        assert!(!goes_on(&format!("({data}/)."), "3.5 points were"));
        assert!(!goes_on("It ends here.", "R-project.org/package is next."));
        for next in [
            "http://www.fit.vutbr.cz/",
            "www.fit.vutbr.cz/",
            "doi:10.1/2",
        ] {
            assert!(
                !goes_on("http://metaoptimize.com/projects/", next),
                "{next}"
            );
        }
    }

    /// What comes after a photo with no caption may be another column's text,
    /// so it is not put together with the sentence before it.
    #[test]
    fn a_sentence_does_not_go_on_past_a_figure_with_no_caption() {
        let first = "This sentence stops at a photo, and nothing says that it goes on with";
        let rest = "the words that come after it on the page.";
        let lines = lines_at(&[("F1", first, 72.0, 700.0), ("F1", rest, 72.0, 430.0)]);
        let blocks = drawn("bare-figure", &(lines + "0.7 g 150 500 200 130 re f\n"));
        let kinds: Vec<Kind> = blocks.iter().map(|block| block.kind).collect();
        assert_eq!(kinds, [Kind::Text, Kind::Picture, Kind::Text]);
    }

    /// An equation stays inside its sentence, also right over a figure with
    /// a caption, and between a caption and what that belongs to.
    #[test]
    fn a_sentence_does_not_go_on_past_an_equation_beside_a_figure() {
        let first = "The estimate that follows from all of these assumptions is given by";
        let rest = "where the first of these is the one that was measured here.";
        let figure = "0.5 w 150 500 200 130 re S 150 500 m 350 630 l S\n";
        let table = "0.5 w 72 632 m 372 632 l S 72 604 m 372 604 l S\n";
        for (name, caption, up, rules) in [
            ("equation-figure", "Figure 1: A box.", 470.0, figure),
            ("equation-table", "Table 1: The numbers.", 640.0, table),
        ] {
            let mut lines = vec![
                ("F1", first, 72.0, 700.0),
                ("F1", "x = y + z", 250.0, 670.0),
                ("F1", caption, 72.0, up),
                ("F1", rest, 72.0, 430.0),
            ];
            if name == "equation-table" {
                let cells = [("One", 90.0), ("Two", 190.0), ("Three", 290.0)];
                lines.extend(cells.map(|(cell, left)| ("F1", cell, left, 615.0)));
            }
            let blocks = drawn(name, &(lines_at(&lines) + rules));
            let said: Vec<String> = blocks.iter().map(Block::text).collect();
            assert_eq!(said[0], first, "{name}");
            assert_eq!(said.last().unwrap(), rest, "{name}");
            let kinds = blocks.iter().filter(|block| block.kind == Kind::Picture);
            assert_eq!(kinds.count(), 2, "{name}: {said:?}");
        }
    }

    /// The voice is given a space there between two numbers, or it would read
    /// both as one.
    #[test]
    fn a_number_and_its_exponent_are_said_apart() {
        let stream = "BT 72 700 Td /F1 10 Tf (There are 2) Tj /F1 7 Tf 4 Ts (35) Tj 0 Ts \
                      /F1 10 Tf ( of them, and s) Tj /F1 7 Tf 4 Ts (2) Tj 0 Ts /F1 10 Tf \
                      ( is what the rest of it is about.) Tj ET";
        let path = crate::fixture::drawn_pdf("exponent-said", &[stream]);
        let document = crate::render::open(&path).unwrap();
        let said: Vec<String> = (read(&*document, 0).unwrap().sentences().iter())
            .map(Sentence::words)
            .collect();
        assert_eq!(
            said,
            ["There are 2 35 of them, and s2 is what the rest of it is about."]
        );
    }

    /// Words that are not drawn, or that are as white as the page, are not
    /// shown. Those recognised on a scan are still there.
    #[test]
    fn what_the_page_does_not_show_is_left_out() {
        let stream = "BT /F1 10 Tf 72 700 Td (The words that anybody can read.) Tj ET\n\
                      BT 3 Tr /F1 10 Tf 72 640 Td (The words that are not drawn.) Tj ET\n\
                      BT 0 Tr 1 g /F1 10 Tf 72 600 Td (The words that are white.) Tj ET";
        let path = crate::fixture::drawn_pdf("unseen", &[stream]);
        let (_, blocks) = read_first(&path);
        let said: Vec<String> = blocks.iter().map(Block::text).collect();
        assert_eq!(said, ["The words that anybody can read."]);

        let (text, blocks) = read_first(&crate::fixture::covered_text_pdf());
        let held = |said: &str| {
            let all: String = text.chars.iter().collect();
            let at = all[..all.find(said).expect(said)].chars().count();
            (blocks.iter().flat_map(|block| &block.runs))
                .any(|&(from, to)| (from..to).contains(&at))
        };
        assert!(held("Over nothing") && held("Over the picture") && held("Under the scan"));
        assert!(!held("Under a box") && !held("White on white"));
    }

    /// The numbers beside the lines of a manuscript are no part of its
    /// sentences, and a list's own numbers stay.
    #[test]
    fn the_numbers_of_numbered_lines_are_left_out() {
        let page = |first: usize, step: usize| -> String {
            (0..20)
                .map(|nth| {
                    let (up, number) = (700 - 24 * nth, first + nth);
                    // They end 10 points from the text, as LaTeX sets them.
                    let left = 62.0 - 3.892 * number.to_string().len() as f64;
                    let number = match number % step {
                        0 => format!("BT /F1 7 Tf {left} {up} Td ({number}) Tj ET\n"),
                        _ => String::new(),
                    };
                    format!(
                        "{number}BT /F1 10 Tf 72 {up} Td \
                         (words of a manuscript that go on and on in lines of 12 or so) Tj ET\n"
                    )
                })
                .collect()
        };
        for step in [1, 2] {
            let (one, two) = (page(1, step), page(21, step));
            let name = format!("numbered-lines-{step}");
            let path = crate::fixture::drawn_pdf(&name, &[&one, &two]);
            let document = crate::render::open(&path).unwrap();
            for index in 0..2 {
                let page = read(document.as_ref(), index).unwrap();
                let said: Vec<String> = page.blocks.iter().map(Block::text).collect();
                let said = said.join(" ");
                assert_eq!(said.matches("lines of 12 or so").count(), 20, "{said}");
                let rest = said.replace("lines of 12 or so", "");
                assert!(!rest.contains(|c: char| c.is_ascii_digit()), "{said}");
            }
        }
        // The rows of a table count as well, under words at the same edge.
        let table: String = (1..=8)
            .map(|nth| {
                format!(
                    "BT /F1 10 Tf 72 {} Td ({nth}   row) Tj ET\n",
                    600 - 14 * nth
                )
            })
            .collect();
        let table = format!("BT /F1 10 Tf 72 640 Td (The rows of it) Tj ET\n{table}");
        let path = crate::fixture::drawn_pdf("counted-rows", &[&table, &table]);
        let (text, blocks) = read_first(&path);
        let at = text.chars.iter().position(|&c| c == '7').unwrap();
        assert!(
            (blocks.iter().flat_map(|block| &block.runs)).any(|run| (run.0..run.1).contains(&at))
        );
    }

    /// Each entry of a table of contents is a paragraph of its own, whether
    /// dots or only a gap lead to its number.
    #[test]
    fn the_entries_of_a_table_of_contents_are_apart() {
        let titles = [
            "Preface",
            "A first chapter",
            "A second one",
            "The last",
            "Index",
        ];
        let page = |dots: &str| -> String {
            (titles.iter().zip(0..))
                .map(|(title, nth)| {
                    let up = 700 - 14 * nth;
                    format!(
                        "BT /F1 10 Tf 72 {up} Td ({title} {dots}) Tj ET\n\
                         BT /F1 10 Tf 400 {up} Td ({}) Tj ET\n",
                        3 + 11 * nth + nth % 2
                    )
                })
                .collect()
        };
        for (name, dots) in [("gap", ""), ("dots", ". . . . . . . . . . .")] {
            let path = crate::fixture::drawn_pdf(&format!("contents-{name}"), &[&page(dots)]);
            let (_, blocks) = read_first(&path);
            let said: Vec<String> = blocks.iter().map(Block::text).collect();
            assert_eq!(said.len(), 5, "{said:?}");
            for (said, title) in said.iter().zip(titles) {
                assert!(said.starts_with(title), "{said}");
            }
        }
    }

    /// The page of a scan is one picture.
    #[test]
    fn a_scan_is_a_picture_of_its_page() {
        let (_, blocks) = read_first(&crate::fixture::scanned_pdf());
        assert!(!blocks.is_empty());
        assert!(blocks.iter().all(|block| block.kind == Kind::Picture));
    }

    /// A line of text on an otherwise empty page, taken apart.
    fn read_line(said: &str) -> Vec<Block> {
        read_lines(&[(said, 10.0)])
    }

    /// Lines of ten-point type, each with how tall its font says it is.
    fn read_lines(lines: &[(&str, f64)]) -> Vec<Block> {
        let lines: Vec<_> = (lines.iter().enumerate())
            .map(|(nth, &(said, tall))| (said, tall, 10.0, 108.0 + 12.0 * nth as f64))
            .collect();
        read_page(&lines, 0..0)
    }

    /// Lines with their height, their size and their baseline, on a page that
    /// is black from `drawn.start` to `drawn.end` points down.
    fn read_page(lines: &[(&str, f64, f32, f64)], drawn: std::ops::Range<usize>) -> Vec<Block> {
        let (mut text, mut set) = (PageText::default(), Vec::new());
        for &(said, tall, size, base) in lines {
            for (at, c) in said.chars().enumerate() {
                let cell = Rect {
                    left: 72.0 + 5.0 * at as f64,
                    top: base + 0.2 * tall - tall,
                    width: if c == ' ' { 0.0 } else { 5.0 },
                    height: tall,
                };
                text.chars.push(c);
                text.boxes.push(cell.into());
                set.push(Set {
                    size,
                    base: base as f32,
                    flags: 0,
                });
            }
        }
        let mut grey = vec![255u8; 600 * 800];
        for down in drawn {
            grey[600 * down + 72..600 * down + 400].fill(0);
        }
        let ink = Ink {
            grey: &grey,
            bare: &[],
            width: 600,
            height: 800,
            across: 1.0,
            down: 1.0,
        };
        blocks(&text, &set, &[], &ink, &[], &[], Vec::new())
    }

    /// A font that says its letters are four times as tall as they are does
    /// not lift its line over the ones before it, nor make it a heading.
    #[test]
    fn a_line_in_a_font_that_says_it_is_tall_stays_in_its_place() {
        let lines = [
            "one line of the paragraph that is as wide as those",
            "two lines of the paragraph that is as wide as this",
            "and three lines of the paragraph that is as wide a",
        ];
        let made = read_lines(&[(lines[0], 10.0), (lines[1], 10.0), (lines[2], 40.0)]);
        assert_eq!(made.len(), 1, "{made:?}");
        assert_eq!(made[0].kind, Kind::Text);
        assert_eq!(made[0].text(), lines.join(" "));
    }

    /// Small numbered type at the foot of a page is its footnotes, unless it
    /// is under the heading of the references.
    #[test]
    fn a_list_of_references_is_not_footnotes() {
        let kinds = |heading: &str, size: f32| -> Vec<Kind> {
            let words = "The words of the paper are set in type of ten points";
            let read = read_page(
                &[
                    (words, 10.0, 10.0, 100.0),
                    (words, 10.0, 10.0, 112.0),
                    (words, 10.0, 10.0, 124.0),
                    (heading, 14.0, size, 500.0),
                    ("1. Somebody A. What they wrote. 2001.", 8.0, 8.0, 520.0),
                    ("2. Somebody B. What they wrote. 2002.", 8.0, 8.0, 530.0),
                ],
                0..0,
            );
            read.iter().map(|block| block.kind).collect()
        };
        let (text, heading) = (Kind::Text, Kind::Heading(1));
        assert_eq!(kinds("6. References", 14.0), [text, heading, text, text]);
        assert_eq!(kinds("REFERENCES", 10.0), [text; 4]);
        assert_eq!(
            kinds("The results", 14.0),
            [text, heading, Kind::Note, Kind::Note]
        );
    }

    /// Small type right under a figure is its note and is read with it, and
    /// not the small type further down.
    #[test]
    fn a_note_under_a_figure_stays_with_it() {
        let words = "The words of the paper are set in type of ten points";
        let read = read_page(
            &[
                ("Values are means of all the groups.", 8.0, 8.0, 217.0),
                (words, 10.0, 10.0, 260.0),
                (words, 10.0, 10.0, 272.0),
                (words, 10.0, 10.0, 284.0),
                ("A remark that is set in small type.", 8.0, 8.0, 320.0),
            ],
            100..200,
        );
        let kinds: Vec<Kind> = read.iter().map(|block| block.kind).collect();
        assert_eq!(kinds, [Kind::Picture, Kind::Note, Kind::Text, Kind::Text]);
    }

    /// TeX hangs a root from its baseline, and gives some tall brackets the
    /// number of a tab.
    #[test]
    fn a_tall_sign_is_where_it_is_drawn() {
        let mut text = PageText {
            chars: vec!['\t'],
            ..Default::default()
        };
        text.boxes.push(crate::render::Cell {
            left: 72.0,
            top: 100.0,
            width: 8.0,
            height: 30.0,
        });
        let set = [Set {
            size: 10.0,
            base: 100.5,
            flags: Set::MATH,
        }];
        let ink = Ink {
            grey: &vec![255; 600 * 800],
            bare: &[],
            width: 600,
            height: 800,
            across: 1.0,
            down: 1.0,
        };
        let read = blocks(&text, &set, &[], &ink, &[], &[], Vec::new());
        assert_eq!(read.len(), 1);
        assert_eq!(read[0].kind, Kind::Picture);
        let area = read[0].area;
        assert!(area.top < 100.0 && area.top > 90.0, "{area:?}");
        assert!(area.top + area.height > 130.0, "{area:?}");
    }

    /// What stands under a root is shown as the page has it, also where the
    /// font does not say that the sign is a root.
    #[test]
    fn what_is_under_a_root_without_a_name_is_not_read() {
        let mut text = PageText::default();
        let mut set = Vec::new();
        // The sign is 12 points wide and hangs from the top of the letters.
        for (c, left, top, width, base, flags) in [
            ('y', 60.0, 104.0, 6.0, 110.0, 0),
            ('p', 70.0, 98.0, 12.0, 109.0, Set::MATH | Set::UNSURE),
            ('x', 83.0, 104.0, 6.0, 110.0, 0),
            ('z', 90.0, 104.0, 6.0, 110.0, 0),
            ('w', 110.0, 104.0, 6.0, 110.0, 0),
        ] {
            text.chars.push(c);
            text.boxes.push(
                Rect {
                    left,
                    top,
                    width,
                    height: if c == 'p' { 14.0 } else { 6.0 },
                }
                .into(),
            );
            set.push(Set {
                size: 12.0,
                base,
                flags,
            });
        }
        let bar = Area {
            left: 82.0,
            top: 98.0,
            right: 97.0,
            bottom: 98.5,
        };
        let (out, _) = odd(&text, &set, &[bar]);
        assert_eq!(out, [false, true, true, true, false]);
    }

    /// A word of three parts, broken after its second hyphen.
    #[test]
    fn a_word_with_two_hyphens_keeps_the_second_at_a_lines_end() {
        let broken = |first: &str, second: &str| {
            let first = format!("They are going to need a {first}\u{2}");
            let second = format!("{second} and then some of the words");
            read_lines(&[(&first, 10.0), (&second, 10.0)])[0].text()
        };
        assert!(broken("step-by", "step").contains("a step-by-step and"));
        assert!(broken("cross-sec", "tional").contains("a cross-sectional and"));
        assert!(broken("COVID", "19").contains("a COVID-19 and"));
    }

    /// The character that stands for a picture in a line is not a letter of
    /// the page's own.
    #[test]
    fn a_pictures_own_character_is_not_known() {
        assert!(unknown(PRINTED));
    }

    /// A page that ends in the middle of a word ends with its hyphen.
    #[test]
    fn a_word_broken_by_the_pages_end_keeps_its_hyphen() {
        let made = read_line("They draw what they are going to need as a num\u{2}");
        assert!(made[0].text().ends_with("as a num-"), "{made:?}");
        let made = read_line("They draw what they are going to need as a number");
        assert!(made[0].text().ends_with("as a number"), "{made:?}");
    }

    /// A stamp set sideways in the margin does not hide the running foot
    /// beside it, and a column of figures in the text is no stamp.
    #[test]
    fn a_stamp_in_the_margin_is_no_part_of_the_lines() {
        let mut text = PageText::default();
        for (left, top) in (0..20)
            .map(|nth| (580.0, 700.0 - 5.0 * nth as f64))
            .chain((0..20).map(|nth| (300.0, 100.0 + 12.0 * nth as f64)))
            .chain((0..20).map(|nth| (60.0 + 5.0 * nth as f64, 650.0)))
        {
            let cell = Rect {
                left,
                top,
                width: 5.0,
                height: 5.0,
            };
            text.chars.push('x');
            text.boxes.push(cell.into());
        }
        let left = without_stamp(&text, 600.0);
        assert!(left.boxes[..20].iter().all(|cell| cell.height == 0.0));
        assert_eq!(left.boxes[20..], text.boxes[20..]);
    }

    /// The lines of page 2 that are taken for its running heads and page
    /// numbers, of three pages. Each line is given with its size and how far
    /// down the page it is. `{}` in it is the number of its page, and `{title}`
    /// is another word on each page.
    fn left_out(lines: &[(&str, f64, f64)]) -> Vec<String> {
        let page = |number: usize| {
            let mut text = PageText::default();
            for &(said, size, top) in lines {
                let said = said
                    .replace("{}", &number.to_string())
                    .replace("{title}", ["Methods", "Results", "Discussion"][number - 1]);
                for (at, c) in said.chars().chain(['\n']).enumerate() {
                    let cell = Rect {
                        left: 72.0 + 0.5 * size * at as f64,
                        top,
                        width: if c.is_whitespace() { 0.0 } else { 0.5 * size },
                        height: size,
                    };
                    text.chars.push(c);
                    text.boxes.push(cell.into());
                }
            }
            text
        };
        let text = page(2);
        let near = [(0, page(1)), (2, page(3))];
        let out = furniture(1, &text, &near, (612.0, 792.0));
        (text.chars.iter().zip(&out))
            .map(|(&c, &out)| if out || c == '\n' { c } else { ' ' })
            .collect::<String>()
            .lines()
            .map(|line| line.trim().to_string())
            .filter(|line| !line.is_empty())
            .collect()
    }

    /// **A heading that is like the one on the next page is still a
    /// heading**, and so is any line of the text, whatever it counts.
    #[test]
    fn only_running_heads_and_page_numbers_are_left_out() {
        let text = |more: &[(&'static str, f64, f64)]| {
            let body =
                (0..40).map(|nth| ("Some words of the text.", 10.0, 150.0 + 14.0 * nth as f64));
            let mut lines: Vec<_> = body.collect();
            lines.extend(more);
            // The last of them is at the foot of every page.
            left_out(&lines)
        };
        let foot = ("{}", 10.0, 750.0);
        // The same title twice, or the number of an exercise or a section.
        for title in ["Our main result", "Problem {}", "{} A section"] {
            assert_eq!(text(&[(title, 17.0, 60.0), foot]), ["2"], "{title}");
        }
        // The head of the page, with its number beside a title or not.
        assert_eq!(text(&[("A paper", 10.0, 40.0), foot]), ["A paper", "2"]);
        assert_eq!(text(&[("{} {title}", 10.0, 40.0)]), ["2 Results"]);
        // A footnote and a section's number in type as small as the text.
        assert_eq!(text(&[("{} See the {title}.", 8.0, 720.0), foot]), ["2"]);
        assert_eq!(text(&[("{}.1 {title}", 10.0, 60.0)]), [""; 0]);
        // The same on the page's last line, under a head with its number.
        let head = ("{} {title}", 10.0, 40.0);
        assert_eq!(
            text(&[head, ("{} See {title}.", 8.0, 720.0)]),
            ["2 Results"]
        );
        // The last line of the text.
        assert_eq!(text(&[("item {}", 10.0, 150.0 + 14.0 * 40.0), foot]), ["2"]);
    }

    /// Characters a font does not name are never shown as letters.
    #[test]
    fn what_has_no_name_is_shown_as_it_is_printed() {
        let made =
            read_line("A line of text where one sign \u{fffd} is not known to anybody at all");
        assert_eq!(made.len(), 1);
        assert_eq!(made[0].text().matches(PRINTED).count(), 1);
        assert_eq!(made[0].printed.len(), 1);
        assert!(!made[0].text().contains('\u{fffd}'));
        // And when most of them are unknown, the whole line is a picture.
        let made = read_line("\u{fffd}\u{fffd}\u{fffd}\u{fffd} a \u{fffd}\u{fffd}\u{fffd}\u{fffd} b \u{fffd}\u{fffd}\u{fffd}");
        assert!(
            made.iter().all(|block| block.kind == Kind::Picture),
            "{made:?}"
        );
    }

    /// Lines are put together from left to right, so what is written the
    /// other way is shown as it is printed, and read in the file's order.
    #[test]
    fn what_is_written_from_right_to_left_is_a_picture() {
        let said = "\u{64a}\u{648}\u{644}\u{62f} \u{62c}\u{645}\u{64a}\u{639} \u{627}\u{644}\u{646}\u{627}\u{633} \u{623}\u{62d}\u{631}\u{627}\u{631}\u{627}.";
        let made = read_lines(&[(said, 10.0), (said, 10.0)]);
        assert_eq!(made.len(), 1, "{made:?}");
        assert_eq!(made[0].kind, Kind::Picture);
        assert_eq!(made[0].runs, [(0, 2 * said.chars().count())]);
        let page = Page {
            text: PageText {
                chars: said.chars().collect(),
                boxes: (0..said.chars().count())
                    .map(|at| Cell {
                        left: 5.0 * at as f32,
                        top: 100.0,
                        width: 5.0,
                        height: 10.0,
                    })
                    .collect(),
            },
            set: Vec::new(),
            blocks: made,
            body: 10.0,
        };
        let sentences = page.sentences();
        assert_eq!(sentences.len(), 1);
        assert_eq!(sentences[0].words(), said);

        // A word of it in a line of English is a small picture there.
        let made = read_line(&format!(
            "The word {} stands in a line of English that is much longer",
            &said[..8]
        ));
        let shown = made[0].text();
        assert_eq!(shown.matches(PRINTED).count(), 1, "{shown}");
        assert!(!shown.contains(right_to_left), "{shown}");
    }

    #[test]
    fn a_caption_is_told_from_a_sentence_about_a_figure() {
        let caption = |said: &str| {
            let text = PageText {
                chars: said.chars().collect(),
                ..Default::default()
            };
            names_a_figure(&text, 0, text.chars.len())
        };
        for said in [
            "Figure 3. The results of it",
            "Fig.3 The results",
            "Fig. S1: The results",
            "Table 2 Means of the groups",
            "Table A1. Means",
            "TABLE II",
            "Table IV. Means of the groups",
            "\u{fb01}gure 4 The results",
            "Extended Data Fig. 5 | The results",
            "Abbildung 2: Die Werte",
        ] {
            assert!(caption(said), "{said}");
        }
        for said in [
            "Figure 1 shows the results",
            "Figures 1 and 2 show the results",
            "Tables 2 and 3 report the means",
            "Fig. S1 shows the results",
            "Table II shows the means",
            "Box plots of 3 groups are given",
            "Table of contents iv",
            "Charting a course in 2001",
        ] {
            assert!(!caption(said), "{said}");
        }
    }

    #[test]
    fn lines_of_chinese_are_put_together_without_a_space() {
        let line =
            "\u{4eba}\u{4eba}\u{751f}\u{800c}\u{81ea}\u{7531}\u{5728}\u{5c0a}\u{4e25}\u{548c}"
                .repeat(3);
        let made = read_lines(&[
            (&line, 10.0),
            (&line, 10.0),
            ("and a line in English to end it", 10.0),
        ]);
        let shown = made.iter().map(Block::text).collect::<Vec<_>>().join("|");
        assert!(shown.starts_with(&line.repeat(2)), "{shown}");
        assert!(!shown.contains("\u{548c}and"), "{shown}");
    }

    /// Areas in reach of each other are one, also when one of them has only
    /// come into reach by growing.
    #[test]
    fn areas_in_reach_of_each_other_are_one() {
        let area = |left: f64, top: f64| Area {
            left,
            top,
            right: left + 1.0,
            bottom: top + 1.0,
        };
        // The first is out of reach of the other two, but not of the area
        // around both.
        let mut areas = vec![area(0.0, 0.0), area(2.0, 3.0), area(4.0, 1.0)];
        merge(&mut areas, 1.5, 1.5);
        assert_eq!(areas.len(), 1, "{areas:?}");

        // Charts of four bars each, bar by bar and not chart by chart.
        let mut areas: Vec<Area> = (0..4)
            .flat_map(|bar| (0..500).map(move |chart| (bar, chart)))
            .map(|(bar, chart)| {
                let (across, down) = (chart % 25, chart / 25);
                area(20.0 * across as f64 + 2.0 * bar as f64, 20.0 * down as f64)
            })
            .collect();
        merge(&mut areas, 1.5, 1.5);
        assert_eq!(areas.len(), 500);
        assert!(areas.iter().all(|area| area.width() == 7.0));
        // Side by side, they stay in the order they are read in.
        assert!(areas.is_sorted_by(|a, b| (a.top, a.left) <= (b.top, b.left)));
    }

    /// The rule everything here serves: a character on the page is in a
    /// block's text, or in a picture, or it is part of the running head.
    #[test]
    fn nothing_on_the_page_is_left_out() {
        for path in [
            crate::fixture::columns_pdf(),
            crate::fixture::prose_pdf(),
            crate::fixture::notes_pdf(),
            crate::fixture::margins_pdf(),
            crate::fixture::links_pdf(),
        ] {
            let (text, blocks) = read_first(&path);
            let lost: String = (0..text.chars.len())
                .filter(|&at| text.boxes[at].width > 0.0 && !text.chars[at].is_whitespace())
                .filter(|&at| {
                    !blocks.iter().any(|block| {
                        block
                            .runs
                            .iter()
                            .any(|&(from, to)| (from..to).contains(&at))
                    })
                })
                .map(|at| text.chars[at])
                .collect();
            assert_eq!(lost, "", "{path}");
        }
    }
}
