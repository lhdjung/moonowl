//! Full-document search: the fold, the index, and stepping through what it
//! found.
//!
//! **pdfium answers per character**, so a match is a range of characters and
//! a character already knows its box. See [`crate::render::Rect`].
//!
//! The search rests on four rules:
//!
//! * **`fold`.** Ligatures, accents and soft hyphens stand between a typed
//!   word and the same word in a PDF, and all three are invisible to the
//!   person typing.
//! * **Whole words tested against the *folded* text**, so a word hyphenated
//!   across a line is one whole word by the time the test sees it.
//! * **Starting at the page being read and going outwards.**
//! * **A cap on matches rather than on pages.** With a page cap, a common word
//!   in a long book would reach it in the first chapter, and the rest of the
//!   document would be not capped but *unsearched*.
//!
//! **The scan is sliced**, though pdfium reads a whole 376-page book of
//! typeset mathematics in 498ms. Half a second is still a window that stops
//! answering while somebody is typing.
//!
//! **The index costs twenty-eight bytes a character** — the character, its
//! box in `f32`, and the fold's character and origin — and is given back by
//! [`Search::forget`] when the bar closes. What is stored millions of times is
//! worth storing narrowly, so the boxes are `f32` rather than `f64`
//! (<https://blog.cloudflare.com/dns-cache-memory-optimization-1111/>).
//! [`Search::bytes`] says what it holds, and a test pins it. Past
//! [`INDEX_BUDGET`] a page with no match is let go, and a page with a match
//! keeps only what its matches need: their rectangles and the lines the
//! results list shows. Changing "Match case" then reads those pages again.

use std::collections::BTreeMap;
use std::collections::HashMap;

use crate::render::{PageText, Rect};

/// Where a search gives up.
///
/// A hundred thousand is beyond any query anybody means. Two thousand is a
/// number a real query reaches, and reaching it would leave the rest of the
/// document unsearched rather than capped.
pub const MATCH_LIMIT: usize = 100_000;

/// How much text the index keeps — about six hundred pages of a book. A page
/// read past it that matches nothing is let go, and the next query reads it
/// again. A page read past it that matches keeps only its matches'
/// rectangles and result lines, which [`MATCH_LIMIT`] bounds.
pub const INDEX_BUDGET: usize = 64 << 20;

/// How long a slice of the scan runs before the window gets a turn.
pub const SLICE_MS: f64 = 8.0;

/// How many results a list shows. The app's `results(limit)` is handed one by
/// its caller; here the caller is the sidebar and there is one of it.
pub const RESULT_LIMIT: usize = 300;

/// How a query is matched.
///
/// "Highlight all" is not here: it changes nothing about what is found, only
/// how much of it is painted, and that belongs to the viewer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub match_case: bool,
    pub whole_words: bool,
}

/// One match: a page, and the characters of it that matched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hit {
    /// One-based, as every page number in this crate is.
    pub page: usize,
    /// Into the page's own characters — which is also into its boxes.
    pub from: usize,
    pub to: usize,
}

/// What the find bar says about itself.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub query: String,
    pub total: usize,
    /// Which match the reader is on, zero-based; `None` when there is none.
    pub at: Option<usize>,
    pub scanning: bool,
    /// True when the scan stopped at [`MATCH_LIMIT`], so the total is a floor.
    pub capped: bool,
    /// True when the scan read the whole document and found no text in it at
    /// all — a scan nobody put through OCR, or a renderer with no text
    /// extraction (see [`crate::render::PageSource::text_of`]). Nothing is
    /// wrong; there is simply nothing to search, and "No matches" says the other
    /// thing.
    pub textless: bool,
}

/// One line of the results list: enough of the document either side of a match
/// to read it as a sentence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Result {
    pub at: usize,
    pub page: usize,
    pub before: String,
    pub hit: String,
    pub after: String,
}

/// A page, as the index holds it.
struct Indexed {
    text: PageText,
    /// The page's characters folded, and where each folded character came
    /// from. Rebuilt when "Match case" moves, which is the cheap half — the
    /// trip into the renderer is the expensive one.
    fold: Fold,
    /// Whether [`Indexed::fold`] was made with the case left alone.
    cased: bool,
}

impl Indexed {
    fn bytes(&self) -> usize {
        self.text.bytes()
            + self.fold.text.capacity() * size_of::<char>()
            + self.fold.origin.capacity() * size_of::<u32>()
    }
}

/// What a match on a page the index let go keeps: its rectangles, and its
/// line in the results list.
struct Cut {
    quads: Vec<Rect>,
    line: (String, String, String),
}

impl Cut {
    fn bytes(&self) -> usize {
        size_of::<Cut>()
            + self.quads.capacity() * size_of::<Rect>()
            + self.line.0.capacity()
            + self.line.1.capacity()
            + self.line.2.capacity()
    }
}

/// The index, the matches, and where the reader is in them.
///
/// Deliberately knows nothing about the viewer: it is fed pages and asked
/// questions, so the whole of it can be tested without a document, a window or
/// a screen. What drives it is `app.rs`.
#[derive(Default)]
pub struct Search {
    pages: HashMap<usize, Indexed>,
    /// What `pages` holds on the heap. See [`Search::bytes`].
    held: usize,
    /// The matches of this query on pages read past [`INDEX_BUDGET`], in
    /// the order of `found`'s matches on the same page.
    cut: HashMap<usize, Vec<Cut>>,
    /// What `cut` holds on the heap.
    cut_bytes: usize,
    /// Matches by page, so the ordered list can be rebuilt as pages come in
    /// without sorting the whole of it again.
    found: BTreeMap<usize, Vec<Hit>>,
    /// How many matches `found` holds.
    counted: usize,
    /// Whether `found` or `preferred` moved since [`Search::publish`].
    moved: bool,
    matches: Vec<Hit>,
    at: Option<usize>,
    /// The first match the scan found, which is the nearest one at or after
    /// the page the reader was on rather than the first in the document.
    ///
    /// The list is in page order and the scan is not, so without this a
    /// search from page three of five settles on page one — technically the
    /// first result and never the one anybody meant.
    preferred: Option<Hit>,
    query: String,
    needle: Vec<char>,
    options: Options,
    capped: bool,
    scanning: bool,
    textless: bool,
    /// The pages still to be read, in the order to read them.
    queue: Vec<usize>,
    /// What [`Search::results`] last cut, until the matches change: the
    /// sidebar asks on every frame of a scroll.
    listed: std::cell::RefCell<Option<(usize, std::rc::Rc<Vec<Result>>)>>,
}

impl Search {
    pub fn new() -> Search {
        Search::default()
    }

    pub fn options(&self) -> Options {
        self.options
    }

    /// Change how a query is matched. The extracted text stays: only the fold
    /// and the boundary test depend on these, and both are cheap.
    pub fn set_options(&mut self, options: Options) {
        self.options = options;
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn scanning(&self) -> bool {
        self.scanning
    }

    pub fn matches(&self) -> &[Hit] {
        &self.matches
    }

    /// What the index holds on the heap: every page read, its text and its
    /// fold. Counted as [`crate::stats::INDEX_BYTES`].
    pub fn bytes(&self) -> usize {
        self.held + self.cut_bytes
    }

    /// Put the index down.
    ///
    /// Every page ever scanned is kept, which is what makes stepping through
    /// matches instant and what makes a long book cost tens of megabytes for
    /// as long as it is open. A fair trade while the find bar is up and no
    /// trade at all once it is closed — so the index goes when the bar does,
    /// and reopening it rescans, which is under half a second.
    pub fn forget(&mut self) {
        self.pages.clear();
        self.pages.shrink_to_fit();
        self.held = 0;
        crate::stats::set(&crate::stats::INDEX_BYTES, 0);
        self.clear();
    }

    /// Stop looking, and keep what has been read.
    pub fn clear(&mut self) {
        self.query.clear();
        self.needle.clear();
        self.found.clear();
        self.cut.clear();
        self.cut.shrink_to_fit();
        self.cut_bytes = 0;
        self.counted = 0;
        self.moved = true;
        self.matches.clear();
        self.matches.shrink_to_fit();
        self.listed.take();
        self.queue.clear();
        self.at = None;
        self.preferred = None;
        self.capped = false;
        self.scanning = false;
        self.textless = false;
    }

    /// Start looking for `query`, from the page being read outwards.
    ///
    /// Returns whether there is a scan to run: a query that is nothing but
    /// whitespace, or one that folds away to nothing at all — a string of soft
    /// hyphens — finds nothing rather than matching at every position.
    pub fn find(&mut self, query: &str, from_page: usize, pages: usize) -> bool {
        self.clear();
        self.query = query.to_string();
        if query.trim().is_empty() {
            return false;
        }
        let typed: Vec<char> = query.chars().collect();
        self.needle = fold(&typed, self.options.match_case).text;
        if self.needle.is_empty() {
            return false;
        }
        self.textless = true;
        self.scanning = true;
        // Start at the page being read, then outwards, so the first result is
        // usually the one just below the reader's eyes. Reversed because the
        // queue is drained from the back.
        self.queue = pages_from_here(from_page, pages);
        self.queue.reverse();
        true
    }

    /// The match to stand on once it is found, rather than the first one
    /// near the page the scan started from.
    pub fn prefer(&mut self, hit: Hit) {
        self.preferred = Some(hit);
        self.moved = true;
    }

    /// Whether a page's text is already in hand, so feeding it reads nothing.
    pub fn knows(&self, page: usize) -> bool {
        self.pages.contains_key(&page)
    }

    /// The next page the scan wants, or `None` when it is done.
    pub fn wants(&self) -> Option<usize> {
        self.queue.last().copied()
    }

    /// Hand over the page [`Search::wants`] asked for.
    ///
    /// `text` is only read when the page has not been seen before, so a
    /// caller that already knows the page is indexed may hand over an empty
    /// one — which is what a rescan after a change of options does, and is why
    /// changing "Match case" does not go back to the renderer.
    pub fn feed(&mut self, page: usize, text: impl FnOnce() -> PageText) {
        if self.queue.last() != Some(&page) {
            return;
        }
        self.queue.pop();
        let case = self.options.match_case;
        let fresh = !self.pages.contains_key(&page);
        let indexed = self.pages.entry(page).or_insert_with(|| {
            let mut text = text();
            // Kept as long as the bar is up and never added to, so without
            // the room a `Vec` leaves to grow into — pdfium's characters it
            // skips, the fold's collapsed line breaks.
            text.chars.shrink_to_fit();
            text.boxes.shrink_to_fit();
            Indexed {
                fold: narrow(fold(&text.chars, case)),
                text,
                cased: case,
            }
        });
        let was = if fresh { 0 } else { indexed.bytes() };
        // Brought up to date if the case setting has moved since it was read.
        if indexed.cased != case {
            indexed.fold = narrow(fold(&indexed.text.chars, case));
            indexed.cased = case;
        }
        self.held = self.held + indexed.bytes() - was;
        // A document with nothing to search is a different answer from a
        // document that does not contain what was asked for, and "No matches" says
        // the second when it means the first. One page with a word on it is
        // enough to settle it.
        if indexed.text.chars.iter().any(|c| !c.is_whitespace()) {
            self.textless = false;
        }
        if self.capped {
            return;
        }
        let mut hits = locate(&indexed.fold, &self.needle, page, self.options.whole_words);
        if hits.is_empty() {
            // Past the budget, a page without a match is let go, whether this
            // query read it or an earlier one: search runs on every
            // keystroke, and what "th" matched is most of a book. A page with
            // a match keeps what its matches need, below.
            if self.held > INDEX_BUDGET {
                if let Some(gone) = self.pages.remove(&page) {
                    self.held -= gone.bytes();
                }
            }
            return;
        }
        // Strictly greater: a document with exactly `MATCH_LIMIT` matches has
        // had none of them dropped, and a "+" on an exact count is a lie.
        if self.counted + hits.len() > MATCH_LIMIT {
            hits.truncate(MATCH_LIMIT - self.counted);
            self.capped = true;
            self.queue.clear();
        }
        if !hits.is_empty() {
            self.preferred = self.preferred.or(Some(hits[0]));
            self.counted += hits.len();
            self.moved = true;
            // Past the budget, the page keeps only what its matches need.
            if self.held > INDEX_BUDGET {
                if let Some(gone) = self.pages.remove(&page) {
                    self.held -= gone.bytes();
                    let cuts: Vec<Cut> = (hits.iter())
                        .map(|hit| Cut {
                            quads: gone.text.quads(hit.from, hit.to),
                            line: line(&gone.text.chars, hit),
                        })
                        .collect();
                    self.cut_bytes += cuts.iter().map(Cut::bytes).sum::<usize>();
                    self.cut.insert(page, cuts);
                }
            }
            self.found.insert(page, hits);
        }
    }

    /// Rebuild the ordered list from what has been found so far, keeping the
    /// reader on the match they were on.
    ///
    /// Nothing here reaches into the viewer.
    pub fn publish(&mut self) {
        if self.queue.is_empty() {
            self.scanning = false;
        }
        crate::stats::set(&crate::stats::INDEX_BYTES, self.bytes() as u64);
        // Nothing new: the list as it stands is the list.
        if !std::mem::take(&mut self.moved) {
            return;
        }
        let standing = self
            .at
            .and_then(|at| self.matches.get(at).copied())
            .or(self.preferred);
        self.matches = self.found.values().flatten().copied().collect();
        self.listed.take();
        // Where it was, or the next one after it: a new draft moves words.
        self.at = standing
            .and_then(|hit| {
                self.matches
                    .iter()
                    .position(|&other| other == hit)
                    .or_else(|| {
                        self.matches
                            .iter()
                            .position(|other| (other.page, other.from) >= (hit.page, hit.from))
                    })
            })
            .or(if self.matches.is_empty() {
                None
            } else {
                Some(0)
            });
    }

    /// Move to the next match, or the one before. Wraps, which is what every
    /// find bar does and what makes ⌘G a way of walking a document.
    pub fn step(&mut self, forwards: bool) {
        if self.matches.is_empty() {
            return;
        }
        let count = self.matches.len();
        self.at = Some(match self.at {
            Some(at) if forwards => (at + 1) % count,
            Some(at) => (at + count - 1) % count,
            None => 0,
        });
    }

    /// Go to one result by its place in the list — what a row of the results
    /// tab does when it is clicked.
    pub fn go_to(&mut self, at: usize) {
        if at < self.matches.len() {
            self.at = Some(at);
        }
    }

    pub fn current(&self) -> Option<Hit> {
        self.at.and_then(|at| self.matches.get(at).copied())
    }

    /// Every match on one page, and which of them is the current one, as
    /// rectangles in PDF points from the top left of the page.
    ///
    /// This is the whole of what the viewer needs to paint highlights.
    pub fn quads_on(&self, page: usize) -> Vec<(Rect, bool)> {
        let indexed = self.pages.get(&page);
        let cut = self.cut.get(&page);
        if indexed.is_none() && cut.is_none() {
            return Vec::new();
        }
        let current = self.current();
        let mut out = Vec::new();
        let hits = self.found.get(&page).map(Vec::as_slice).unwrap_or(&[]);
        for (at, hit) in hits.iter().enumerate() {
            let now = current == Some(*hit);
            let quads = match indexed {
                Some(indexed) => indexed.text.quads(hit.from, hit.to),
                None => cut
                    .and_then(|cut| cut.get(at))
                    .map_or(Vec::new(), |cut| cut.quads.clone()),
            };
            out.extend(quads.into_iter().map(|quad| (quad, now)));
        }
        out
    }

    /// The matches, in page order, with a line of the document either side of
    /// each — for a list somebody reads rather than steps through.
    ///
    /// Cut on demand from the text already indexed rather than kept beside
    /// every match, and bounded, because a list of ten thousand results is not
    /// a list.
    pub fn results(&self, limit: usize) -> std::rc::Rc<Vec<Result>> {
        if let Some((cut, listed)) = self.listed.borrow().as_ref() {
            if *cut == limit {
                return listed.clone();
            }
        }
        let mut out = Vec::new();
        for (at, hit) in self.matches.iter().enumerate() {
            if out.len() >= limit {
                break;
            }
            let (before, matched, after) = match self.pages.get(&hit.page) {
                Some(indexed) => line(&indexed.text.chars, hit),
                None => {
                    let on_page = self.found.get(&hit.page).map(Vec::as_slice);
                    let place = on_page.and_then(|hits| hits.iter().position(|h| h == hit));
                    let cut = place.and_then(|place| self.cut.get(&hit.page)?.get(place));
                    match cut {
                        Some(cut) => cut.line.clone(),
                        None => continue,
                    }
                }
            };
            out.push(Result {
                at,
                page: hit.page,
                before,
                hit: matched,
                after,
            });
        }
        let out = std::rc::Rc::new(out);
        *self.listed.borrow_mut() = Some((limit, out.clone()));
        out
    }

    pub fn state(&self) -> State {
        State {
            query: self.query.clone(),
            total: self.matches.len(),
            at: self.at,
            scanning: self.scanning,
            capped: self.capped,
            textless: self.textless && !self.scanning,
        }
    }
}

/// The line a result shows: a little of the page before the match, the
/// match, and more after it.
///
/// Short before, long after. The line is one row of a narrow panel and is
/// cut off at the end, so a match with as much in front of it as behind is a
/// match nobody can see: what is wanted is enough to place it and then the
/// sentence it is in.
pub fn line(chars: &[char], hit: &Hit) -> (String, String, String) {
    let to = hit.to.min(chars.len());
    let from = hit.from.min(to);
    let before = from.saturating_sub(18);
    let after = (to + 70).min(chars.len());
    (
        tidy(&chars[before..from]),
        tidy(&chars[from..to]),
        tidy(&chars[to..after]),
    )
}

/// Whitespace collapsed, because a PDF's own line breaks fall wherever the
/// printer put them and a result should read as a sentence.
fn tidy(chars: &[char]) -> String {
    let mut out = String::with_capacity(chars.len());
    let mut space = false;
    for &character in chars {
        if character.is_whitespace() {
            space = true;
            continue;
        }
        if space {
            out.push(' ');
        }
        space = false;
        out.push(character);
    }
    // A run of whitespace at either end collapses to one space rather than to
    // nothing: the line either side of a match is a cut out of a sentence, and
    // a cut that closes up reads as a word running into the match.
    if space {
        out.push(' ');
    }
    out
}

/// The pages of a document, starting at the one being read.
pub fn pages_from_here(current: usize, count: usize) -> Vec<usize> {
    let current = current.clamp(1, count.max(1));
    let mut order: Vec<usize> = (current..=count).collect();
    order.extend(1..current);
    order
}

/// A page's characters folded, and where each folded character came from.
#[derive(Debug, Default)]
pub struct Fold {
    pub text: Vec<char>,
    /// For each character of `text`, which character of the input it came
    /// from — and one more at the end, so a match running to the last
    /// character has somewhere to point. A `u32` because it is one per
    /// character, and a page is never four billion of them.
    pub origin: Vec<u32>,
}

/// Fold text into the form a search is actually done against, and record where
/// every character of the result came from.
///
/// Three things stand between a typed word and the same word in a PDF, and all
/// three are invisible to the person typing:
///
/// * **Ligatures.** A professionally typeset document does not contain "fi" —
///   it contains "ﬁ", one character. Searching for "find" in a book set in
///   anything but Courier would find nothing at all, which reads as the search
///   being broken rather than as a fact about typography.
/// * **Accents.** Someone typing "resume" means to find "résumé". Decomposing
///   and dropping the combining marks makes both sides the same word.
/// * **Soft hyphens.** A word broken across a line keeps a U+00AD in the
///   extracted text, so "typography" split at the margin is two words to an
///   exact match and one word to a reader.
///
/// `origin` is what keeps the answer usable: folding changes lengths, so a hit
/// at index *i* in the folded text has to be translated back before it can be
/// turned into a range of the page's own characters — and so into boxes.
///
/// Case is the one part of this the reader can turn off. The other three are
/// not offered as choices because nobody types a soft hyphen on purpose.
pub fn fold(input: &[char], case_sensitive: bool) -> Fold {
    let mut text = Vec::with_capacity(input.len());
    // One more than the input for the end, or the last push doubles it.
    let mut origin = Vec::with_capacity(input.len() + 1);
    // A hyphen that was only a line break has just been dropped, so the line
    // break after it goes too: "typo-" and "graphy" are one word.
    let mut joining = false;
    for (source, &character) in input.iter().enumerate() {
        if own_hyphen(input, source) {
            text.push('-');
            origin.push(source as u32);
            joining = true;
            continue;
        }
        // NFKD splits the ligatures into their letters and the accented
        // letters into a letter plus its marks; the marks are then dropped.
        // Done a character at a time so that every piece of the result knows
        // which character of the original it came from.
        unicode_normalization::char::decompose_compatible(character, |piece| {
            if combining(piece) || ignored(piece) {
                joining |= hyphen(piece);
                return;
            }
            // Any run of white space is one space: pdfium ends a line with
            // "\r\n", and a phrase typed with a space has to find itself
            // where the typesetter broke it.
            if piece.is_whitespace() {
                if !joining && text.last() != Some(&' ') {
                    text.push(' ');
                    origin.push(source as u32);
                }
                return;
            }
            joining = false;
            // The "Δ" of a font made for LaTeX is often read as the sign for
            // an increment, and that of other fonts as the Greek letter.
            let piece = if piece == '\u{2206}' { 'Δ' } else { piece };
            if case_sensitive {
                text.push(piece);
                origin.push(source as u32);
            } else {
                for lowered in piece.to_lowercase() {
                    // İ lowers to i plus a combining dot; the dot is a mark
                    // like any other, and "İstanbul" has to find "istanbul".
                    if combining(lowered) {
                        continue;
                    }
                    // A capital sigma lowers to "σ" wherever it stands, and
                    // a word typed in small letters ends in "ς".
                    let lowered = if lowered == 'ς' { 'σ' } else { lowered };
                    // "ß" is "ss" in capitals, so "STRASSE" has to find
                    // "Straße". Both letters point at the "ß".
                    if lowered == 'ß' {
                        text.extend(['s', 's']);
                        origin.extend([source as u32; 2]);
                        continue;
                    }
                    text.push(lowered);
                    origin.push(source as u32);
                }
            }
        });
    }
    // One past the end, so a match that runs to the last character has
    // somewhere to point its end at.
    origin.push(input.len() as u32);
    Fold { text, origin }
}

/// A fold with no room left to grow into, for keeping. See [`Search::feed`].
fn narrow(mut fold: Fold) -> Fold {
    fold.text.shrink_to_fit();
    fold.origin.shrink_to_fit();
    fold
}

/// Combining marks, which are what is left of an accent after NFKD, and the
/// points and cantillation marks of Hebrew and the vowel marks of Arabic.
/// A few characters among the Hebrew points are punctuation, not marks:
/// maqaf (U+05BE), paseq (U+05C0), sof pasuq (U+05C3) and nun hafukha
/// (U+05C6).
fn combining(character: char) -> bool {
    matches!(character as u32,
        0x0300..=0x036f
        | 0x0591..=0x05bd
        | 0x05bf
        | 0x05c1..=0x05c2
        | 0x05c4..=0x05c5
        | 0x05c7
        | 0x064b..=0x065f
        | 0x0670
        | 0x1ab0..=0x1aff
        | 0x1dc0..=0x1dff
        | 0x20d0..=0x20f0
        | 0xfe20..=0xfe2f)
}

/// Characters that are in the text but not in the word: the soft hyphen, and
/// the zero-width joiners that some producers scatter through it.
///
/// U+0002 and U+FFFE are pdfium's: what it reports in place of a hyphen that
/// ends a line.
pub(crate) fn ignored(character: char) -> bool {
    hyphen(character) || matches!(character as u32, 0x200b..=0x200d | 0xfeff)
}

pub(crate) fn hyphen(character: char) -> bool {
    matches!(character as u32, 0x0002 | 0x00ad | 0xfffe)
}

/// Whether the hyphen at `at`, which pdfium takes for one that only ended a
/// line, is the word's own: before a digit it is, as in "COVID-19", since no
/// word is broken there.
pub(crate) fn own_hyphen(chars: &[char], at: usize) -> bool {
    matches!(chars.get(at), Some('\u{2}' | '\u{fffe}'))
        && (chars[at + 1..].iter())
            .find(|c| !c.is_whitespace())
            .is_some_and(char::is_ascii_digit)
}

/// Letters, digits and the underscore: what "whole words" counts as being part
/// of a word, in every alphabet rather than only the Latin one.
fn word(character: char) -> bool {
    character.is_alphanumeric() || character == '_'
}

/// Whether a match has something other than a word character on each side.
///
/// The test is done against the folded text, which is the point of doing it
/// here rather than against the page: a word hyphenated across a line break
/// has already had the soft hyphen taken out of it, so "typo-graphy" at the
/// margin is one whole word by the time this sees it, as it is to a reader.
fn stands_alone(text: &[char], start: usize, end: usize) -> bool {
    if start > 0 && word(text[start - 1]) {
        return false;
    }
    if end < text.len() && word(text[end]) {
        return false;
    }
    true
}

/// Every place `needle` occurs in a folded page, as ranges of the page's own
/// characters.
pub fn locate(page: &Fold, needle: &[char], number: usize, whole_words: bool) -> Vec<Hit> {
    let mut found = Vec::new();
    if needle.is_empty() || page.text.len() < needle.len() {
        return found;
    }
    let mut at = 0;
    while at + needle.len() <= page.text.len() {
        if &page.text[at..at + needle.len()] != needle {
            at += 1;
            continue;
        }
        if whole_words && !stands_alone(&page.text, at, at + needle.len()) {
            // A rejected hit only moves the search on by one: "and" inside
            // "understand" is not a word, but the "and" that ends it is, and
            // it starts one character later.
            at += 1;
            continue;
        }
        // Back from the folded text to the page's own characters. The end has
        // to clear the last character it matched: one source character can
        // fold to several — "ﬁ" is two — so a match ending inside a ligature
        // would otherwise start and end on the same character and highlight
        // nothing.
        let last = at + needle.len() - 1;
        let from = page.origin[at] as usize;
        let to = page.origin[at + needle.len()].max(page.origin[last] + 1) as usize;
        let hit = Hit {
            page: number,
            from,
            to,
        };
        // Both halves of a character that folds to two, as "ß" folds to
        // "ss", find the same character, and it is one match.
        if found.last() != Some(&hit) {
            found.push(hit);
        }
        at += needle.len();
    }
    found
}

/// Where a quoted passage is, starting from the page `near` and working
/// outwards, as its page and the rectangles of its characters, in the
/// page's points from the top left. `text_of` answers a page's text by its
/// index from nought, so that a caller looking for many quotes can read
/// each page once. The reader uses it to put back highlights a rebuilt
/// document lost, and `moonowl annotations add` to mark a list of findings.
///
/// Through [`fold`], which is what makes it work at all: a
/// passage that moved has very often been re-typeset on the way, so its
/// ligatures and soft hyphens are not the ones it had.
///
/// **Whole words first**: "the" is inside "other" long before it is itself,
/// so the nearest occurrence standing on its own wins, and the nearest one
/// inside a longer word is kept only in case there is none.
pub fn find_quote<T: std::borrow::Borrow<PageText>>(
    pages: usize,
    text_of: impl Fn(usize) -> T,
    near: usize,
    quote: &str,
) -> Option<(usize, Vec<Rect>)> {
    let wanted = folded(quote);
    if wanted.is_empty() {
        return None;
    }
    let mut order: Vec<usize> = (1..=pages).collect();
    order.sort_by_key(|page| page.abs_diff(near));
    let mut inside_a_word = None;
    for page in order {
        let text = text_of(page - 1);
        let text = text.borrow();
        if text.chars.is_empty() {
            continue;
        }
        let folded = fold(&text.chars, false);
        // Whitespace is flattened on both sides, because a passage that
        // moved has often been re-broken as well as re-set. Each character
        // of the flattened text remembers where in the folded text it came
        // from, so the answer is still a range of the page's own
        // characters — the trick `fold` plays one level down.
        let mut flat = String::with_capacity(folded.text.len());
        let mut back = Vec::with_capacity(folded.text.len());
        for (at, &character) in folded.text.iter().enumerate() {
            if character.is_whitespace() {
                if flat.ends_with(' ') || flat.is_empty() {
                    continue;
                }
                flat.push(' ');
            } else {
                flat.push(character);
            }
            back.push(at);
        }
        let whole = |at: usize| {
            let before = flat[..at].chars().next_back();
            let after = flat[at + wanted.len()..].chars().next();
            !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
        };
        // Byte offset into character offset, which is what `back` — and
        // through it `origin` — is indexed by.
        let quads_at = |at: usize| {
            let from = flat[..at].chars().count();
            let to = from + wanted.chars().count();
            let (start, end) = (
                *folded.origin.get(*back.get(from)?)? as usize,
                back.get(to)
                    .and_then(|at| folded.origin.get(*at))
                    .map(|&at| at as usize)
                    .unwrap_or(text.chars.len()),
            );
            Some(text.quads(start, end)).filter(|quads| !quads.is_empty())
        };
        let mut found = flat.match_indices(&wanted).map(|(at, _)| at).peekable();
        let Some(&first) = found.peek() else {
            continue;
        };
        if let Some(quads) = found.find(|&at| whole(at)).and_then(quads_at) {
            return Some((page, quads));
        }
        if inside_a_word.is_none() {
            inside_a_word = quads_at(first).map(|quads| (page, quads));
        }
    }
    inside_a_word
}

/// The same text, in the form a passage is looked up by: folded, with its
/// whitespace made single spaces. See [`fold`].
pub fn folded(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    fold(&chars, false)
        .text
        .into_iter()
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::Cell;

    fn chars(text: &str) -> Vec<char> {
        text.chars().collect()
    }

    fn folded(text: &str) -> String {
        fold(&chars(text), false).text.into_iter().collect()
    }

    /// A phrase finds itself over a line break, and a word over a hyphenated
    /// one — pdfium's own marker for it included.
    #[test]
    fn a_line_break_is_a_space_and_a_line_end_hyphen_is_nothing() {
        assert_eq!(folded("needle\r\nagain  and"), "needle again and");
        assert_eq!(folded("typo\u{2}\r\ngraphy"), "typography");
        assert_eq!(folded("typo\u{ad}graphy"), "typography");
        assert_eq!(folded("COVID\u{2}\r\n19 and"), "covid-19 and");
    }

    /// A Greek word is found whether it is in capitals or not, although
    /// the sigma that ends a word in small letters has a shape of its own.
    #[test]
    fn a_final_sigma_is_a_sigma() {
        assert_eq!(folded("ΟΔΟΣ"), folded("οδός"));
    }

    /// The increment sign and the Greek capital look the same on the page.
    #[test]
    fn an_increment_sign_is_a_delta() {
        assert_eq!(folded("\u{2206}x"), folded("\u{394}x"));
        let exact = |text: &str| fold(&chars(text), true).text;
        assert_eq!(exact("\u{2206}x"), exact("\u{394}x"));
    }

    /// The three things that stand between a typed word and the same word in
    /// a PDF.
    #[test]
    fn ligatures_accents_and_soft_hyphens_all_fold_away() {
        assert_eq!(folded("ﬁnd"), "find");
        assert_eq!(folded("ﬄuent"), "ffluent");
        assert_eq!(folded("résumé"), "resume");
        assert_eq!(folded("typo\u{00ad}graphy"), "typography");
        assert_eq!(folded("a\u{200b}b"), "ab");
        assert_eq!(folded("MiXeD"), "mixed");
        // İ lowers to i plus a combining dot, which is a mark like the rest.
        assert_eq!(folded("İstanbul"), "istanbul");
        assert_eq!(
            fold(&chars("MiXeD"), true).text.iter().collect::<String>(),
            "MiXeD"
        );
    }

    /// Hebrew points and Arabic vowel marks fold away as accents do, and
    /// Hebrew punctuation stays.
    #[test]
    fn hebrew_points_and_arabic_vowel_marks_fold_away() {
        // "Shalom" with its points, and without.
        assert_eq!(
            folded("\u{5e9}\u{5c1}\u{5b8}\u{5dc}\u{5d5}\u{5b9}\u{5dd}"),
            "\u{5e9}\u{5dc}\u{5d5}\u{5dd}"
        );
        assert_eq!(folded("\u{5d0}\u{5be}\u{5d1}"), "\u{5d0}\u{5be}\u{5d1}");
        // "Kataba" with its harakat, and without.
        assert_eq!(
            folded("\u{643}\u{64e}\u{62a}\u{64e}\u{628}\u{64e}"),
            "\u{643}\u{62a}\u{628}"
        );
    }

    /// "ß" is "ss" when case is ignored, and each "s" points back at it.
    #[test]
    fn a_sharp_s_is_two_s() {
        assert_eq!(folded("Straße"), folded("STRASSE"));
        assert_eq!(folded("\u{1e9e}"), "ss");
        assert_eq!(fold(&chars("ß"), true).text, vec!['ß']);
        let page = fold(&chars("aßb"), false);
        assert_eq!(page.origin, vec![0, 1, 1, 2, 3]);
        let hits = locate(&page, &chars("as"), 1, false);
        assert_eq!(
            hits,
            vec![Hit {
                page: 1,
                from: 0,
                to: 2
            }]
        );
        // One "s" finds the "ß" once.
        assert_eq!(locate(&page, &chars("s"), 1, false).len(), 1);
    }

    /// Everything above the basic plane goes through whole, because a `char`
    /// is not half of anything.
    #[test]
    fn mathematical_bold_folds_to_the_letters_on_the_keyboard() {
        assert_eq!(folded("\u{1d400}\u{1d401}"), "ab");
    }

    /// `origin` is what makes a hit usable, and the property worth asserting
    /// is that it never lies about lengths: every folded character points at
    /// a real character of the input, and the extra entry at the end points
    /// one past it.
    #[test]
    fn every_folded_character_knows_where_it_came_from() {
        let input = chars("ﬁt\u{00ad}résumé");
        let folded = fold(&input, false);
        assert_eq!(folded.origin.len(), folded.text.len() + 1);
        assert_eq!(*folded.origin.last().unwrap() as usize, input.len());
        assert!(folded.origin.iter().all(|&at| at as usize <= input.len()));
        // Monotonic: folding reorders nothing.
        assert!(folded.origin.windows(2).all(|pair| pair[0] <= pair[1]));
        // "ﬁ" is one character and two folded ones, and both point at it.
        assert_eq!(folded.origin[0], 0);
        assert_eq!(folded.origin[1], 0);
    }

    /// A match that ends inside a ligature still covers the ligature — the
    /// one place the translation back is not simply `origin[end]`.
    #[test]
    fn a_match_ending_inside_a_ligature_covers_it() {
        let page = fold(&chars("aﬁb"), false);
        let hits = locate(&page, &chars("af"), 1, false);
        assert_eq!(
            hits,
            vec![Hit {
                page: 1,
                from: 0,
                to: 2
            }]
        );
    }

    #[test]
    fn whole_words_is_tested_against_the_folded_text() {
        let page = fold(&chars("understand and stand"), false);
        assert_eq!(locate(&page, &chars("and"), 1, false).len(), 3);
        // And a hit rejected for sitting inside a word does not end the scan:
        // the standalone "and" is found after two rejections.
        let whole = locate(&page, &chars("and"), 1, true);
        assert_eq!(whole.len(), 1);
        assert_eq!(whole[0].from, 11);
        // And a word broken across a line is whole again by the time the test
        // sees it, which is the reason the test is done here.
        let broken = fold(&chars("typo\u{00ad}graphy is"), false);
        assert_eq!(locate(&broken, &chars("typography"), 1, true).len(), 1);
    }

    /// Overlapping matches are counted once, which is what advancing by the
    /// length of the needle means and is what the app does: "banana" holds
    /// two "ana"s that share a letter and a reader stepping through them
    /// would visit the same word twice.
    #[test]
    fn overlapping_matches_are_counted_once() {
        let page = fold(&chars("bandana banana"), false);
        let hits = locate(&page, &chars("ana"), 1, false);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].from, 4);
        assert_eq!(hits[1].from, 9);
    }

    #[test]
    fn the_scan_starts_where_the_reader_is_and_comes_round() {
        assert_eq!(pages_from_here(3, 5), vec![3, 4, 5, 1, 2]);
        assert_eq!(pages_from_here(1, 3), vec![1, 2, 3]);
        // A page number out of range is clamped rather than producing
        // nothing: the reader is somewhere.
        assert_eq!(pages_from_here(9, 3), vec![3, 1, 2]);
        assert_eq!(pages_from_here(0, 2), vec![1, 2]);
    }

    /// A page of text, laid out as one line of equal boxes, which is enough
    /// for everything but the joining test below.
    fn page_of(text: &str) -> PageText {
        let chars: Vec<char> = text.chars().collect();
        let boxes = chars
            .iter()
            .enumerate()
            .map(|(at, _)| Cell {
                left: at as f32 * 10.0,
                top: 100.0,
                width: 10.0,
                height: 12.0,
            })
            .collect();
        PageText { chars, boxes }
    }

    fn scan(search: &mut Search, pages: &[&str]) {
        while let Some(page) = search.wants() {
            let text = page_of(pages[page - 1]);
            search.feed(page, || text);
        }
        search.publish();
    }

    /// Twenty-eight bytes a character — four for it, sixteen for its box,
    /// four and four for the fold — and four more for the origin's end. With
    /// `f64` boxes and `usize` origins it would be forty-eight, and a `Vec`
    /// that outgrows its capacity doubles it.
    #[test]
    fn the_index_costs_twenty_eight_bytes_a_character() {
        let words = "the quick brown fox ".repeat(50);
        let mut search = Search::new();
        assert!(search.find("fox", 1, 1));
        scan(&mut search, &[&words]);
        assert_eq!(search.bytes(), 28 * words.chars().count() + 4);
        search.forget();
        assert_eq!(search.bytes(), 0);
    }

    /// Past the budget a page that matches nothing is let go, and one that
    /// matches keeps only its matches' rectangles and result lines, which
    /// are the same as when the page was kept whole.
    #[test]
    fn past_its_budget_the_index_keeps_only_what_the_matches_need() {
        let pages = ["a needle here", "nothing", "needle and needle"];
        let mut whole = Search::new();
        assert!(whole.find("needle", 1, pages.len()));
        scan(&mut whole, &pages);

        let mut search = Search::new();
        search.held = INDEX_BUDGET + 1;
        assert!(search.find("needle", 1, pages.len()));
        scan(&mut search, &pages);
        assert!(!search.knows(1) && !search.knows(2) && !search.knows(3));
        assert_eq!(search.matches().len(), 3);
        assert_eq!(search.quads_on(3), whole.quads_on(3));
        assert_eq!(search.results(RESULT_LIMIT), whole.results(RESULT_LIMIT));
        // What is kept is a little per match, not the page.
        assert!(search.bytes() - (INDEX_BUDGET + 1) < 3 * 300);
        // And a new query lets it go.
        search.clear();
        assert_eq!(search.bytes(), INDEX_BUDGET + 1);
    }

    /// And a page an earlier query matched is let go too, once it matches
    /// nothing, or a short query such as "th" would keep most of the book.
    #[test]
    fn past_its_budget_a_page_an_earlier_query_matched_is_let_go() {
        let pages = ["a needle here", "nothing", "needle and needle"];
        let mut search = Search::new();
        assert!(search.find("nothing", 1, pages.len()));
        scan(&mut search, &pages);
        assert!(search.knows(2));
        search.held += INDEX_BUDGET;
        assert!(search.find("needle", 1, pages.len()));
        scan(&mut search, &pages);
        assert!(!search.knows(2));
    }

    #[test]
    fn a_scan_finds_every_match_and_settles_on_the_first_one_below_the_reader() {
        let pages = ["a needle here", "nothing", "needle and needle"];
        let mut search = Search::new();
        assert!(search.find("needle", 3, 3));
        scan(&mut search, &pages);
        let state = search.state();
        assert_eq!(state.total, 3);
        assert!(!state.scanning);
        assert!(!state.textless);
        // The list is in page order…
        assert_eq!(
            search
                .matches()
                .iter()
                .map(|hit| hit.page)
                .collect::<Vec<_>>(),
            vec![1, 3, 3]
        );
        // …and the reader is on the first match at or after the page they
        // were reading, which is the point of scanning from there.
        assert_eq!(search.current().map(|hit| hit.page), Some(3));
    }

    #[test]
    fn stepping_wraps_in_both_directions() {
        let mut search = Search::new();
        assert!(search.find("a", 1, 2));
        scan(&mut search, &["a a", "a"]);
        assert_eq!(search.state().total, 3);
        assert_eq!(search.state().at, Some(0));
        search.step(true);
        search.step(true);
        assert_eq!(search.state().at, Some(2));
        search.step(true);
        assert_eq!(search.state().at, Some(0));
        search.step(false);
        assert_eq!(search.state().at, Some(2));
    }

    /// A document with nothing in it to search says so, and it is a different
    /// sentence from a document that does not contain the word.
    #[test]
    fn a_document_with_no_text_says_so_and_one_without_the_word_does_not() {
        let mut search = Search::new();
        assert!(search.find("needle", 1, 2));
        scan(&mut search, &["", "   "]);
        assert!(search.state().textless);

        let mut search = Search::new();
        assert!(search.find("needle", 1, 2));
        scan(&mut search, &["haystack", "hay"]);
        assert_eq!(search.state().total, 0);
        assert!(!search.state().textless);
    }

    /// A query of nothing, or of nothing that survives folding, finds nothing
    /// rather than matching at every position.
    #[test]
    fn an_empty_needle_is_refused_rather_than_matching_everywhere() {
        let mut search = Search::new();
        assert!(!search.find("   ", 1, 1));
        assert!(!search.find("\u{00ad}\u{200b}", 1, 1));
        assert_eq!(search.state().total, 0);
    }

    /// Changing "Match case" refolds rather than re-extracting — the trip into
    /// the renderer is the expensive half, so a second scan must not ask for
    /// a page it already has.
    #[test]
    fn changing_the_case_setting_does_not_go_back_to_the_renderer() {
        let mut search = Search::new();
        assert!(search.find("Needle", 1, 1));
        scan(&mut search, &["a Needle and a needle"]);
        assert_eq!(search.state().total, 2);

        search.set_options(Options {
            match_case: true,
            whole_words: false,
        });
        assert!(search.find("Needle", 1, 1));
        while let Some(page) = search.wants() {
            // The page is already indexed, so nothing may be asked of the
            // renderer: a closure that panics is how that is said.
            search.feed(page, || panic!("the renderer was asked again"));
        }
        search.publish();
        assert_eq!(search.state().total, 1);
    }

    /// The reader stays on the match they were on while the scan is still
    /// bringing more in, which is what `publish` is for.
    #[test]
    fn a_reader_stepping_while_the_scan_runs_keeps_their_place() {
        let mut search = Search::new();
        assert!(search.find("x", 1, 3));
        // One page at a time, publishing as the app does.
        let pages = ["x x", "x", "x x"];
        search.feed(1, || page_of(pages[0]));
        search.publish();
        assert!(search.state().scanning);
        search.step(true);
        let standing = search.current().unwrap();
        search.feed(2, || page_of(pages[1]));
        search.publish();
        assert_eq!(search.current(), Some(standing));
        search.feed(3, || page_of(pages[2]));
        search.publish();
        assert_eq!(search.current(), Some(standing));
        assert!(!search.state().scanning);
        assert_eq!(search.state().total, 5);
    }

    /// A match is a few rectangles, one per line, rather than one per
    /// character.
    #[test]
    fn a_match_on_one_line_is_one_rectangle() {
        let mut search = Search::new();
        assert!(search.find("needle", 1, 1));
        scan(&mut search, &["a needle"]);
        let quads = search.quads_on(1);
        assert_eq!(quads.len(), 1);
        let (quad, current) = quads[0];
        assert!(current, "the only match is the current one");
        assert_eq!(quad.left, 20.0);
        assert_eq!(quad.width, 60.0);
        assert_eq!(quad.top, 100.0);
    }

    /// And a match broken across two lines is two, because a single box round
    /// the pair would cover the whole width of the paragraph.
    #[test]
    fn a_match_across_a_line_break_is_two_rectangles() {
        let text = PageText {
            chars: chars("ab"),
            boxes: vec![
                Cell {
                    left: 500.0,
                    top: 100.0,
                    width: 10.0,
                    height: 12.0,
                },
                Cell {
                    left: 20.0,
                    top: 130.0,
                    width: 10.0,
                    height: 12.0,
                },
            ],
        };
        assert_eq!(text.quads(0, 2).len(), 2);
    }

    /// A result reads as a sentence: whitespace collapsed, enough in front to
    /// place it and the line it is in behind.
    #[test]
    fn a_result_is_a_line_of_the_document() {
        let mut search = Search::new();
        assert!(search.find("needle", 1, 1));
        scan(&mut search, &["there is a\n  needle in this   haystack"]);
        let results = search.results(RESULT_LIMIT);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].hit, "needle");
        assert_eq!(results[0].before, "there is a ");
        assert_eq!(results[0].after, " in this haystack");
        assert_eq!(results[0].page, 1);
        // Asked again with nothing new, the same list comes back, not a new
        // one cut again.
        assert!(std::rc::Rc::ptr_eq(&results, &search.results(RESULT_LIMIT)));
        search.clear();
        assert!(search.results(RESULT_LIMIT).is_empty());
    }

    /// Forgetting the index leaves nothing behind, which is what closing the
    /// find bar does and is the whole of the memory policy.
    #[test]
    fn forgetting_puts_the_index_down() {
        let mut search = Search::new();
        assert!(search.find("a", 1, 1));
        scan(&mut search, &["a a a"]);
        assert_eq!(search.state().total, 3);
        search.forget();
        assert_eq!(search.state().total, 0);
        assert!(search.quads_on(1).is_empty());
        assert!(search.results(RESULT_LIMIT).is_empty());
    }
}
