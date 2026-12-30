//! The Viewer's search: the find bar, the index behind it, and stepping
//! through its matches.

use super::*;

/// Said of a match in a running head, or in anything else on a page that the
/// text view does not show.
const LEFT_OUT: &str = "This match is only on the page, in a part that Reflow leaves out.";

impl Viewer {
    /* ------------------------------------------------------- the search */

    /// Put the find bar up. Nothing is searched for until something is typed —
    /// unless the bar went down with a query in it, which comes back and is
    /// looked for again where the reader is, on the same match if they are
    /// still on its page, moving nothing until ⌘G or a keystroke asks; the
    /// token is the scan's, for [`rescan`].
    pub fn open_find(&mut self) -> Option<u64> {
        // The colour popover is about a passage, and somebody opening the
        // find bar has moved on from it. Closing it here rather than leaving
        // Escape to do it keeps that key's order the one it claims to be:
        // outward, in the order the reader arrived — and the bar was arrived
        // at second.
        self.markup_at = None;
        // A menu and the bar do not stand up together; see `show_menu`.
        self.close_menu();
        self.find_open = true;
        self.find_asked += 1;
        if self.sidebar_open && !self.search.query().is_empty() {
            self.show_results_tab();
        }
        if self.find_query.is_empty() {
            return None;
        }
        // The match the bar went down on, while the reader is still on its
        // page or the one beside it; read on past it and the nearest one to where they are is ⌘G's.
        let page = self.page();
        let was = (self.find_left.take())
            .or(self.search.current())
            .filter(|hit| self.layout.row_of(hit.page - 1).contains(&(page - 1)));
        self.find_again(was)
    }

    /// Show the list behind the count.
    ///
    /// **The count in the find bar is the way through to the results**: "3 of
    /// 128" answers *is it in here* and not *which one did I mean*, and the
    /// second is what somebody searching a long document is usually asking. An
    /// empty count leads nowhere and does not look pressable.
    ///
    /// A second press puts a panel the count borrowed back down: the way
    /// through is also the way back.
    pub fn show_results(&mut self) {
        if self.search.state().total == 0 {
            return;
        }
        if self.results_borrowed {
            self.results_borrowed = false;
            self.set_sidebar(false, false);
            self.leave_results_tab();
            return;
        }
        if !self.sidebar_open {
            self.set_sidebar(true, false);
            self.results_borrowed = true;
        }
        self.show_results_tab();
    }

    /// Take the find bar down, and the index with it.
    ///
    /// **The index goes when the bar does**: every page scanned is kept, so a
    /// long book costs tens of megabytes for as long as it is open — a fair
    /// trade while somebody is searching and none once they have stopped.
    /// Reopening rescans, in under half a second. See [`Search::forget`].
    /// The query itself stays, so that reopening looks for the same thing.
    pub fn close_find(&mut self) {
        self.put_find_away();
        self.search.forget();
    }

    /// The bar down and its scan stopped, and the pages it has read kept.
    pub(super) fn put_find_away(&mut self) {
        // The match it went down on, for ⌘F to come back to. See `open_find`.
        self.find_left = self.search.current();
        self.find_open = false;
        self.search_noted = false;
        self.scan += 1;
        // A panel that came up to hold the results goes back down with them,
        // so that one Escape undoes the whole of what one search did. See
        // `results_borrowed`, which is what keeps this from shutting a panel
        // the reader had open before any of this started.
        if self.results_borrowed {
            self.results_borrowed = false;
            self.set_sidebar(false, false);
        }
        self.leave_results_tab();
    }

    /// Back to the tab the reader had, not to whichever one the document
    /// has: Pages, searched and put away, came back as Contents.
    fn leave_results_tab(&mut self) {
        if self.tab == Tab::Results {
            self.tab = self
                .tab_before_results
                .take()
                .unwrap_or(if self.headings.is_empty() {
                    Tab::Pages
                } else {
                    Tab::Contents
                });
        }
    }

    /// The panel on its results, remembering the tab it was on.
    fn show_results_tab(&mut self) {
        if self.tab != Tab::Results {
            self.tab_before_results = Some(self.tab);
        }
        self.tab = Tab::Results;
    }

    /// Look for what is in the field. Returns the token of the scan it
    /// started, or `None` when there is nothing to scan — which is what the
    /// caller needs to know before spawning a task to drive it.
    pub fn find(&mut self, query: &str) -> Option<u64> {
        self.revealed = false;
        self.offered_results = false;
        self.look_for(query)?;
        if self.sidebar_open {
            self.show_results_tab();
        }
        Some(self.scan)
    }

    /// The query in the bar looked for again, **without moving the reader**:
    /// a new draft under an open bar, or the bar brought back with last
    /// time's words in it. Nobody typed, so nothing is revealed and the
    /// sidebar is left on its tab; the match the reader was on, `was`, stays
    /// theirs if it is still there.
    pub(super) fn find_again(&mut self, was: Option<crate::search::Hit>) -> Option<u64> {
        self.revealed = true;
        let query = self.find_query.clone();
        let token = self.look_for(&query)?;
        if let Some(hit) = was {
            self.search.prefer(hit);
        }
        Some(token)
    }

    fn look_for(&mut self, query: &str) -> Option<u64> {
        self.find_query = query.to_string();
        self.scan += 1;
        let (page, pages) = (self.page(), self.pages());
        self.search.find(query, page, pages).then_some(self.scan)
    }

    /// Read pages until the slice is up. Returns whether there is more to do.
    ///
    /// The whole of the streaming, here rather than in [`crate::search`]
    /// because it is the only part needing a clock and a document. The reason
    /// there is a slice at all is a book and not a page: pdfium reads a page
    /// in 0.18-1.3ms, so what is worth hiding is the 498ms a 376-page book of
    /// typeset mathematics takes.
    pub fn scan_slice(&mut self, token: u64) -> bool {
        if token != self.scan {
            return false;
        }
        let began = std::time::Instant::now();
        while let Some(page) = self.search.wants() {
            if self.search.knows(page) {
                self.search.feed(page, PageText::default);
            } else {
                // **Never waited for past the slice**: pdfium's one lock is
                // the renderer's for the whole of a page, which on a scan is
                // hundreds of milliseconds of a window that does not answer.
                // A page it is holding is asked for again until the slice is
                // up — not at once in the next, which would spin a core
                // redrawing the window for as long as the render took.
                let Some(text) = self.document.try_text_of(page - 1) else {
                    if began.elapsed().as_secs_f64() * 1000.0 > crate::search::SLICE_MS {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(1));
                    continue;
                };
                self.search.feed(page, || text);
            }
            if began.elapsed().as_secs_f64() * 1000.0 > crate::search::SLICE_MS {
                break;
            }
        }
        self.search.publish();
        // The first result to arrive is the one the reader is taken to, and
        // only the first: after that they are moved by asking rather than by
        // the scan catching up with them somewhere else in the book.
        if !self.revealed && self.search.current().is_some() {
            self.revealed = true;
            self.reveal_match();
        }
        self.show_the_matches();
        self.search.wants().is_some()
    }

    /// **A search puts its results in the panel, as soon as there are any.**
    ///
    /// With the first match rather than with the bar, so a search for
    /// something that is not in the document does not open a panel to say so.
    /// [`Viewer::show_results`] is the same door opened by hand.
    ///
    /// The panel is *borrowed*: it goes down with the bar that opened it, and
    /// one the reader had open before any of this is one they keep. See
    /// [`Viewer::close_find`].
    fn show_the_matches(&mut self) {
        // Once per search, and that is what the flag is for rather than
        // tidiness: a scan is dozens of slices, and a panel reopened on every
        // one of them is a panel the reader cannot close while the book is
        // still being read.
        if self.offered_results || !self.find_open || self.search.state().total == 0 {
            return;
        }
        // The reader's to turn off: the count in the bar still opens it.
        if !self.store.flag("search_shows_sidebar") {
            return;
        }
        self.offered_results = true;
        if !self.sidebar_open {
            self.set_sidebar(true, false);
            self.results_borrowed = true;
        }
        self.show_results_tab();
    }

    /// Move to the next match, or the one before, and go there.
    pub fn step_match(&mut self, forwards: bool) {
        // Nothing to step through, and nothing to say about it: "No matches"
        // on a start screen is an answer to a question nobody asked. ⌘G, ⌘⇧G
        // and ⌘F are all about a document.
        if self.empty() {
            return;
        }
        if self.search.matches().is_empty() {
            // Not yet is not none: the count says "Searching…", and the first
            // match to arrive is where the scan takes the reader anyway.
            if self.search.scanning() {
                return;
            }
            self.notice = if self.search.state().textless {
                "There is no text in this document to search.".into()
            } else {
                "No matches".into()
            };
            return;
        }
        // The match the bar came back with is chosen and counted, and the
        // reader has not been taken to it. That comes first, unless it is on
        // the screen already.
        if forwards && self.match_shown != self.search.current() {
            let from = (self.scroll_top, self.across);
            self.reveal_match();
            if from != (self.scroll_top, self.across) {
                return;
            }
        }
        self.search.step(forwards);
        self.reveal_match();
    }

    /// Go to one result by its place in the list — a row of the Results tab.
    pub fn go_to_result(&mut self, at: usize) {
        self.search.go_to(at);
        self.reveal_match();
    }

    /// Bring the match the reader is on into view.
    ///
    /// A match is a range of characters and a character knows its box, so this
    /// is arithmetic: the top of the page, plus where the match is on it, less
    /// a third of a screen so there is something above it to read into.
    ///
    /// **A search's first move is a jump**, filed once per time the bar is up
    /// so that ⌘[ goes back to where the reader was before they searched, not
    /// through every match they stepped over.
    pub fn reveal_match(&mut self) {
        self.match_shown = self.search.current();
        let from = self.layout.anchor(self.scroll_top);
        self.show_match();
        if !self.search_noted {
            self.search_noted = self.note_jump(from);
        }
    }

    fn show_match(&mut self) {
        match self.search.current().map(|hit| hit.page) {
            Some(page) if self.unset(page) => self.land_later(page, text::Landing::Match),
            _ => self.place_match(false),
        }
    }

    /// Scroll to the match Find is at. One already on screen stays where it
    /// is, unless the window was only put at the top of its page to wait for
    /// the page to be set (`landing`).
    pub(super) fn place_match(&mut self, landing: bool) {
        let Some(hit) = self.search.current() else {
            return;
        };
        // Said of the last match, and not of this one.
        if self.notice == LEFT_OUT {
            self.notice.clear();
        }
        let page = match self.layout.box_of(hit.page - 1) {
            Some(page) => page,
            // Paged mode lays out one page and leaves the rest of `boxes`
            // empty, so a match anywhere else is a page to turn to first: the
            // other pages have no place on the strip at all. **And then it is
            // a place on the page** — turning to it and stopping would leave a
            // match at the foot of a tall page off the bottom of the window.
            None => {
                self.go_to(Anchor {
                    page: hit.page,
                    offset: 0.0,
                });
                match self.layout.box_of(hit.page - 1) {
                    Some(page) => page,
                    None => return,
                }
            }
        };
        // Where the match lands on the *page as it is being shown*, which a
        // quad in the page's own points is not once the reader has turned or
        // trimmed it. One call rather than a multiplication by the scale —
        // see [`Layout::place_on`].
        let (top, bottom, left, right) = self
            .search
            .quads_on(hit.page)
            .into_iter()
            .filter(|(_, current)| *current)
            .flat_map(|(quad, _)| self.layout.places_on(hit.page - 1, quad))
            .fold(
                (
                    f64::INFINITY,
                    f64::NEG_INFINITY,
                    f64::INFINITY,
                    f64::NEG_INFINITY,
                ),
                |(top, bottom, left, right), rect| {
                    (
                        top.min(rect.top),
                        bottom.max(rect.top + rect.height),
                        left.min(rect.left),
                        right.max(rect.left + rect.width),
                    )
                },
            );
        // Across first, on a page wider than the window: a match in the
        // column out of sight is not on screen however far down it is.
        if left.is_finite() {
            self.reveal_across(page.left + left, page.left + right);
        }
        // A match already on screen stays where it is: stepping through a
        // paragraph of them jumped the page for every one, and each jump is
        // the reader finding their place again.
        let height = self.layout.viewport.height;
        if !landing
            && top.is_finite()
            && page.top + top >= self.scroll_top
            && page.top + bottom <= self.scroll_top + height
        {
            return;
        }
        let target = if top.is_finite() {
            page.top + top - height * REVEAL
        } else {
            // A match nothing drew — pdfium generates characters the printer
            // never put on the page — is still on a page. So is one in the
            // running heads and the other parts that the text view leaves
            // out, and there is nothing to see of it there.
            if self.as_text() {
                self.notice = LEFT_OUT.into();
            }
            page.top
        };
        self.scroll_to(target);
    }

    /// Change one of the two switches that decide what is found, and look
    /// again with it.
    ///
    /// The extracted text stays: only the fold and the boundary test depend on
    /// these, so a rescan asks the renderer for nothing —
    /// `changing_the_case_setting_does_not_go_back_to_the_renderer` says so.
    pub fn set_find_options(&mut self, options: Find) -> Option<u64> {
        let was = self.search.options();
        self.search.set_options(options);
        if options.match_case != was.match_case {
            self.store
                .set_find_switch("search_match_case", options.match_case);
        }
        if options.whole_words != was.whole_words {
            self.store
                .set_find_switch("search_whole_words", options.whole_words);
        }
        // The reader stays on the match they were on, if it is still found.
        let was = self.search.current();
        if was.is_some() {
            return self.find_again(was);
        }
        let query = self.find_query.clone();
        self.find(&query)
    }

    /// A setting changed, here or in another window: draw again, set reflowed
    /// text anew if it is one of that, and take up the find bar's switches,
    /// looking again if they moved.
    pub fn settings_changed(&mut self) -> Option<u64> {
        self.generation += 1;
        self.set_text_anew();
        let options = Find {
            match_case: self.store.flag("search_match_case"),
            whole_words: self.store.flag("search_whole_words"),
        };
        if options == self.search.options() {
            return None;
        }
        self.search.set_options(options);
        // Matches found the other way are let go of, and looked for again
        // under an open bar. The text read stays: only the fold changed.
        let was = self.search.current();
        self.search.clear();
        if self.find_open {
            self.find_again(was)
        } else {
            None
        }
    }

    /// Paint every match, or only the one the reader is on.
    pub fn toggle_highlight_all(&mut self) {
        self.highlight_all = !self.highlight_all;
        self.store.set(vec![(
            "search_highlight_all".into(),
            json!(self.highlight_all),
        )]);
    }

    /// The highlights kept beside the document on a page, placed on its box.
    ///
    /// pdfium draws the ones in the file; these it has never heard of, and
    /// without this a reader who highlighted in a read-only or encrypted
    /// document would be told "Highlighted" and see nothing on the page.
    ///
    /// **Not one a rebuild lost**: its place is the old version's, and drawn
    /// there it would light up whatever words had moved under it. It waits in the
    /// sidebar until it is put back.
    pub fn kept_areas(&self, page: usize) -> Vec<(Rect, String)> {
        let Some(index) = page.checked_sub(1) else {
            return Vec::new();
        };
        if self.layout.box_of(index).is_none() {
            return Vec::new();
        }
        let height = self.document.size_of(index).height;
        self.markup_adrift()
            .into_iter()
            .filter(|held| held.page as usize == page && !held.lost)
            .flat_map(|held| {
                (crate::markup::unflat(&held.quads, height).into_iter())
                    .flat_map(|rect| self.layout.places_on(index, rect))
                    .map(|area| (area, held.color.clone()))
            })
            .collect()
    }

    /// What to paint over one page, in CSS pixels from its top left.
    ///
    /// `(rectangle, is the one the reader is on)`. Empty when the find bar is
    /// down, because a highlight that outlives the bar that made it is a mark
    /// on the page nobody asked for.
    pub fn highlights(&self, page: usize) -> Vec<(Rect, bool)> {
        if !self.find_open {
            return Vec::new();
        }
        if self.layout.box_of(page - 1).is_none() {
            return Vec::new();
        }
        self.search
            .quads_on(page)
            .into_iter()
            .filter(|(_, current)| self.highlight_all || *current)
            .flat_map(|(quad, current)| {
                (self.layout.places_on(page - 1, quad).into_iter()).map(move |area| (area, current))
            })
            .collect()
    }

    /// What the find bar says beside the field: where the reader is in the
    /// matches, or why there are none.
    pub fn find_count(&self) -> String {
        let state = self.search.state();
        if state.query.trim().is_empty() {
            return String::new();
        }
        if state.total == 0 {
            return if state.scanning {
                "Searching…".into()
            } else if state.textless {
                "No text to search".into()
            } else {
                "No matches".into()
            };
        }
        let at = state.at.map(|at| at + 1).unwrap_or(0);
        let more = if state.capped {
            "+"
        } else if state.scanning {
            "…"
        } else {
            ""
        };
        format!("{at} of {}{more}", state.total)
    }
}

impl Viewer {
    /* ------------------------------------ references with no link behind */

    /// A click with ⌘ (Ctrl elsewhere) at `on`, in CSS pixels from the top
    /// left of page `page`'s box. If it is on a reference with no link
    /// behind it, such as "[12]" or "Figure 3", the pages are read on a
    /// thread, from this one onwards, for the line that begins with it, and
    /// the reader is taken there. Answers whether the click was on such a
    /// reference.
    pub fn follow_reference(&mut self, page: usize, on: (f64, f64)) -> bool {
        let Some((reference, _)) = self.reference_at(page, on, true) else {
            return false;
        };
        let (landing, page) = self.look_up_line(page, &reference, Event::ReferenceFound);
        self.reference_reading = Some((landing, reference, page, self.opened));
        true
    }

    /// The reference with no link behind it at `on`, in CSS pixels from the
    /// top left of page `page`'s box, and the box its characters fill, in
    /// the page's points. With `wait` false, nothing where the page's text
    /// has not been read yet: see [`Viewer::text_known`].
    pub(super) fn reference_at(
        &self,
        page: usize,
        on: (f64, f64),
        wait: bool,
    ) -> Option<(crate::refs::Reference, Rect)> {
        let index = page.checked_sub(1)?;
        // A real link takes the click itself.
        let inside = |area: &Rect| {
            (area.left..=area.left + area.width).contains(&on.0)
                && (area.top..=area.top + area.height).contains(&on.1)
        };
        if self.link_areas(page).iter().any(|(area, _)| inside(area)) {
            return None;
        }
        let (x, y) = self.layout.unplace_on(index, on.0, on.1);
        let text = match wait {
            true => self.text_on(page),
            false => self.text_known(page)?,
        };
        if text.chars.is_empty() {
            return None;
        }
        let caret = crate::select::caret_at(&text, x, y);
        let reference = crate::refs::at(&text, caret)?;
        // The nearest character is not always under the pointer: a click in
        // the margin has one too.
        let slack = 2.0;
        let glyphs: Vec<Rect> = (reference.from..reference.to)
            .map(|at| text.glyph(at))
            .filter(|glyph| glyph.width > 0.0)
            .collect();
        let under = glyphs.iter().any(|glyph| {
            (glyph.left - slack..=glyph.left + glyph.width + slack).contains(&x)
                && (glyph.top - slack..=glyph.top + glyph.height + slack).contains(&y)
        });
        if !under {
            return None;
        }
        let (left, top) = glyphs.iter().fold((f64::MAX, f64::MAX), |(l, t), g| {
            (l.min(g.left), t.min(g.top))
        });
        let (right, bottom) = glyphs.iter().fold((f64::MIN, f64::MIN), |(r, b), g| {
            (r.max(g.left + g.width), b.max(g.top + g.height))
        });
        let area = Rect {
            left,
            top,
            width: right - left,
            height: bottom - top,
        };
        Some((reference, area))
    }

    /// Read the pages on a thread, from page `page` onwards, for the line
    /// `reference` leads to, and send `event` when it is found or not. The
    /// slot the answer lands in, and the page the look began on.
    pub(super) fn look_up_line(
        &self,
        page: usize,
        reference: &crate::refs::Reference,
        event: Event,
    ) -> (Landing<Leads>, usize) {
        // On a thread of its own, which nothing waits for: a long book
        // can take seconds to read, and a highlight made meanwhile lets go
        // of the document, which ends the reading. A later look takes
        // the slot, which ends this one too.
        let document = self.document.clone();
        let page = page.min(document.pages()).max(1);
        let order = crate::search::pages_from_here(page, document.pages());
        let wanted = reference.clone();
        let landing = Landing::new();
        let post = self.post.clone();
        let reading = crate::stats::Reading::begin();
        let slot = landing.clone();
        std::thread::spawn(move || {
            let _reading = reading;
            let look = || {
                // A line that begins with "[12]" and has no others like it
                // on its page may be a sentence that wrapped there, so it
                // is gone to only if no bibliography has the entry.
                let mut alone = None;
                for at in order {
                    // The app is ending, or the window asked again.
                    if crate::export::GIVE_UP.load(std::sync::atomic::Ordering::Relaxed)
                        || slot.abandoned()
                    {
                        return Err(String::new());
                    }
                    let Some(text) = document.text_aside(at - 1) else {
                        return Err(crate::export::CLOSED_WHILE_READ.to_string());
                    };
                    // The reference itself is not where it leads, as when
                    // the reader clicks "[12]" in the bibliography.
                    let found = (crate::refs::leads_to(&text, &wanted).into_iter())
                        .filter(|&found| at != page || found != wanted.from);
                    for found in found {
                        if !wanted.word.is_empty() || crate::refs::listed(&text, found) {
                            return Ok(Some((at, text.glyph(found))));
                        }
                        alone.get_or_insert((at, text.glyph(found)));
                    }
                }
                Ok(alone)
            };
            slot.land(look(), &post, event);
        });
        (landing, page)
    }

    /// A look begun before the document was let go of for a write, or
    /// before a reload, begun again on the document as it is now, which is
    /// the draft that came back or the one that failed to replace it. Its
    /// answer, if it is still to come, lands where nobody reads it.
    /// `moved` says where the pages went, and a look from a page that went
    /// is dropped.
    pub(super) fn look_up_again(&mut self, moved: Option<&crate::arrange::Moved>) {
        let Some((_, reference, page, opened)) = self.reference_reading.take() else {
            return;
        };
        if opened != self.opened {
            return;
        }
        let page = match moved {
            Some(moved) => match moved.page(page) {
                Some(page) => page,
                None => return,
            },
            None => page,
        };
        let (landing, page) = self.look_up_line(page, &reference, Event::ReferenceFound);
        self.reference_reading = Some((landing, reference, page, self.opened));
    }

    /// The line [`Viewer::follow_reference`] looked for, if that look is
    /// the latest and has ended. A look at a document since put away for
    /// another ends with nothing said. One cut short because the document
    /// was let go of for a write waits, and [`Viewer::look_up_again`] begins
    /// it again once the document is back.
    pub fn reference_landed(&mut self) {
        let landed = (self.reference_reading.as_ref()).and_then(|(landing, ..)| landing.take());
        let Some(leads) = landed else {
            return;
        };
        if leads.is_err() && self.document.released() {
            return;
        }
        let Some((_, reference, _, opened)) = self.reference_reading.take() else {
            return;
        };
        if opened != self.opened {
            return;
        }
        match leads {
            Ok(Some((page, line))) => self.reveal_line(page, line, reference.word == "Figure"),
            Ok(None) => {
                self.notice = format!("No line in this document begins with {}.", reference.said())
            }
            Err(said) => self.notice = said,
        }
    }

    /// Go to a line on a page, as a jump with the way back offered. The line
    /// lands a third of the way down the window, or two thirds for a
    /// figure's caption, which is usually under the figure.
    pub(super) fn reveal_line(&mut self, page: usize, line: Rect, figure: bool) {
        let from = self.layout.anchor(self.scroll_top);
        let lead = if figure { 2.0 / 3.0 } else { REVEAL };
        let placed = move |viewer: &Self| Some(viewer.layout.place_on(page - 1, line));
        self.show_on(page, placed, 0.0, lead);
        if self.note_jump(from) {
            self.offer_back();
        }
    }

    /// Scroll to a band of page `page`, which `band` finds once the page has
    /// its place, in CSS pixels from the top left of the page's box. The
    /// band is put `lead` of the way down the window, unless all of it is
    /// already between the top of the window and `reach` of the way down.
    /// Paged mode has a place only for the page being shown, so the page is
    /// gone to first if it has none.
    pub(super) fn show_on(
        &mut self,
        page: usize,
        band: impl FnOnce(&Self) -> Option<Rect> + 'static,
        reach: f64,
        lead: f64,
    ) {
        if self.unset(page) {
            let band = text::Landing::Band(Box::new(band), reach, lead);
            return self.land_later(page, band);
        }
        if self.layout.box_of(page - 1).is_none() {
            self.go_to(Anchor { page, offset: 0.0 });
        }
        let (Some(area), Some(band)) = (self.layout.box_of(page - 1), band(self)) else {
            return;
        };
        let top = area.top + band.top;
        let height = self.layout.viewport.height;
        if top < self.scroll_top || top + band.height > self.scroll_top + height * reach {
            self.scroll_to(top - height * lead);
        }
    }
}
