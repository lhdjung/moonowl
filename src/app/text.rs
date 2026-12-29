//! The text view: the document as one column of text in the reader's font,
//! in place of its pages. The interface calls it "Reflow".
//!
//! The pages near the window are taken apart on a thread (`crate::blocks`)
//! and set there too (`crate::typeset`). The [`Layout`] holds where the
//! letters went and answers for the text view as it does for pages, so the
//! selection, Find, the highlights and the links are the ones pages have.

use super::*;
use crate::blocks::InOrder;
use crate::flow::Picture;
use crate::layout::Column as TextColumn;
use crate::typeset::{Leaf, Style};

/// How many pages are kept as text, unless more than that are mounted, which
/// `MOUNTED_MOST` limits. A page is some 200KB of letters.
const LEAVES_KEPT: usize = 16;

/// How many pages wait to be read. A drag through a long book asks for every
/// page it passes, and only the newest are worth reading.
const LEAVES_QUEUED: usize = 8;

/// How many pages the words of are kept in order for a selection, once they
/// are not kept as text any more. A page is some 70KB.
const ORDERS_KEPT: usize = 64;

/// Where the first line shown stands below the top of the window.
const HEADROOM: f64 = 24.0;

/// The sizes the text can have, in CSS pixels, and the other two measures.
pub const TEXT_SIZES: (f64, f64) = (11.0, 40.0);
pub const TEXT_SPACINGS: (f64, f64) = (1.0, 2.5);
pub const TEXT_WIDTHS: (f64, f64) = (320.0, 1400.0);

/// A page as text.
struct Kept {
    page: Arc<crate::blocks::Page>,
    order: Rc<InOrder>,
    /// The page as it was set, and at the zoom in force.
    set: Rc<Leaf>,
    leaf: Rc<Leaf>,
    /// The draft of the document it was read from. See [`Viewer::edition`].
    edition: u64,
}

/// What the text view holds.
#[derive(Default)]
pub(super) struct TextView {
    kept: HashMap<usize, Kept>,
    /// The pages read for a selection only, the newest last, with the draft
    /// each was read from. See [`Viewer::in_order`].
    orders: RefCell<Vec<(usize, u64, Rc<InOrder>)>>,
    reads: Arc<Mutex<Reads>>,
    /// Where to go once a page has been set.
    landing: Option<Waiting>,
    /// Where the reader was before the switch. Switching again without having
    /// scrolled goes back there, and not only to the same sentence.
    left: Option<Left>,
}

/// A place in the pages or in the text that the switch led away from.
struct Left {
    /// The character it was at, with its page.
    spot: (usize, usize),
    /// How far down the pages it was, for a switch back to them.
    pages: Option<Anchor>,
    /// Where the switch has put the window.
    arrived: f64,
}

/// Finds a rectangle on a page, once the page has been set.
type Finds = Box<dyn FnOnce(&Viewer) -> Option<Rect>>;

/// A place to go to once its page has been set.
struct Waiting {
    /// The page's number, one-based.
    page: usize,
    landing: Landing,
    /// Where the window has been put until then.
    arrived: f64,
}

/// A place on a page that has not been set yet.
pub(super) enum Landing {
    Character(usize),
    /// How far down the printed page it is, as a fraction.
    Down(f64),
    /// What [`Viewer::show_on`] was asked to show, and how far down the
    /// window.
    Band(Finds, f64, f64),
    /// The match Find is at.
    Match,
    /// The end of the document, which moves until every page near it has
    /// been set.
    End,
}

/// The pages being read, shared with the thread that reads them.
#[derive(Default)]
struct Reads {
    /// Goes up when the document changes, so that the thread stops and what
    /// it has read is not taken.
    epoch: u64,
    /// The style to set the pages in.
    style: Option<Style>,
    queue: Vec<usize>,
    /// The pages in the queue, being read, or arrived and not yet taken.
    asked: std::collections::HashSet<usize>,
    arrived: Vec<(usize, crate::blocks::Page, Leaf)>,
    running: bool,
}

/// A page nobody could take apart, which is shown as it is printed.
fn as_printed(document: &dyn PageSource, index: usize) -> crate::blocks::Page {
    let size = document.size_of(index);
    crate::blocks::Page {
        text: PageText::default(),
        set: Vec::new(),
        blocks: vec![crate::blocks::Block {
            kind: crate::blocks::Kind::Picture,
            area: Rect {
                left: 0.0,
                top: 0.0,
                width: size.width,
                height: size.height,
            },
            letters: Vec::new(),
            printed: Vec::new(),
            runs: Vec::new(),
            depth: 0,
        }],
        body: 10.0,
    }
}

impl Viewer {
    /// Whether the document is shown as text.
    pub fn as_text(&self) -> bool {
        self.layout.column.is_some()
    }

    /// Show the document as text, or as its pages again. The sentence at the
    /// top of the window stays there.
    pub fn show_as_text(&mut self, on: bool) {
        if on == self.as_text() || (on && self.empty()) {
            return;
        }
        // What is being drawn, placed or typed is somewhere on a page.
        if on && (self.drawing.is_some() || self.placing.is_some()) {
            self.notice = "Finish what you are putting on the page first.".into();
            return;
        }
        if !self.save_comment() {
            return;
        }
        if on {
            self.save_field();
        }
        self.close_menu();
        let spot = self.spot_at_top();
        self.carry_selection(on);
        let after = self.scroll_top;
        let pages = on.then(|| self.layout.anchor(after));
        self.begin_text(on);
        self.markup_at = None;
        self.mark_open = None;
        let left = (self.text.left.take()).filter(|left| (left.arrived - after).abs() < 0.5);
        let (page, at) = left.as_ref().map_or(spot, |left| left.spot);
        match left.and_then(|left| left.pages).filter(|_| !on) {
            Some(anchor) => self.go_to(anchor),
            None => self.go_to_character(page, at),
        }
        self.text.left = Some(Left {
            spot: (page, at),
            pages,
            arrived: self.scroll_top,
        });
        self.relaid_at = self.scroll_top;
        self.generation += 1;
        self.remember_place();
    }

    /// Lay the document out as text or as pages, without going anywhere.
    pub(super) fn begin_text(&mut self, on: bool) {
        self.forget_leaves();
        self.layout.column = on.then(|| {
            let zoom = self.store.number("text_zoom");
            let zoom = zoom.clamp(ZOOMS[0], ZOOMS[ZOOMS.len() - 1]);
            TextColumn::new(self.stored_text_width(), zoom, self.layout.pages())
        });
        self.layout.relayout();
        // A window that opened in the text view had no pages to fit yet.
        if !on && self.store.flag("spread_fitted") {
            self.fit_the_pair();
        }
    }

    /// Go to a picture of the text view on the page it was cut from.
    pub fn show_picture(&mut self, page: usize, area: Rect) {
        // The end of a drag over a picture, not a click, or a click that put
        // a menu away, stopped the scrolling, or opened a mark on the picture.
        if self.has_selection() || self.pressed_to_dismiss || self.mark_open.is_some() {
            return;
        }
        self.show_as_text(false);
        let placed = move |viewer: &Self| Some(viewer.layout.place_on(page - 1, area));
        self.show_on(page, placed, 1.0, 0.2);
    }

    /// Whether the text view is on, which has none of `what`. Says so.
    pub(super) fn only_on_pages(&mut self, what: &str) -> bool {
        if self.as_text() {
            self.notice = format!("{what} is for pages, and this document is reflowed.");
        }
        self.as_text()
    }

    /// Go back to the pages for something only they have, such as the pen.
    pub(super) fn back_to_pages(&mut self) {
        if self.as_text() {
            self.show_as_text(false);
            self.notice = "Back to the pages.".into();
        }
    }

    /// The same for something that goes where the click at `on` of page `page`
    /// was. Answers where that is on the page as it is printed.
    pub(super) fn back_to_pages_at(&mut self, page: usize, on: (f64, f64)) -> (f64, f64) {
        if !self.as_text() {
            return on;
        }
        let index = page.saturating_sub(1);
        let (left, top) = self.layout.unplace_on(index, on.0, on.1);
        self.back_to_pages();
        let point = Rect {
            left,
            top,
            width: 0.0,
            height: 0.0,
        };
        let placed = self.layout.place_on(index, point);
        self.show_on(page, move |_| Some(placed), 1.0, 0.3);
        (placed.left, placed.top)
    }

    /// Every page as text, forgotten: another document, or pages.
    pub(super) fn forget_leaves(&mut self) {
        self.text.kept.clear();
        self.text.orders.borrow_mut().clear();
        self.text.landing = None;
        let mut held = self.text.reads.lock().unwrap_or_else(|e| e.into_inner());
        *held = Reads {
            epoch: held.epoch + 1,
            ..Reads::default()
        };
    }

    /// The document has been written or has changed on disk. The pages shown
    /// stay until they have been read again, unless they are other pages now,
    /// and the others go.
    pub(super) fn leaves_changed(&mut self, same_pages: bool) {
        if !same_pages {
            self.forget_leaves();
            if self.as_text() {
                self.begin_text(true);
            }
            return;
        }
        let mut held = self.text.reads.lock().unwrap_or_else(|e| e.into_inner());
        *held = Reads {
            epoch: held.epoch + 1,
            ..Reads::default()
        };
        drop(held);
        // A page out of sight is let go of, or a place on it would be looked
        // for in the lines that the last draft had.
        let mounted = self.mounted();
        self.text.kept.retain(|index, _| mounted.contains(index));
        if let Some(column) = &mut self.layout.column {
            column.pages.retain(|index, _| mounted.contains(index));
            self.layout.relayout();
        }
    }

    fn stored_text_width(&self) -> f64 {
        (self.store.number("text_width")).clamp(TEXT_WIDTHS.0, TEXT_WIDTHS.1)
    }

    /// How the reader has the text set.
    pub fn text_style(&self) -> Style {
        Style {
            font: self.store.text("text_font"),
            size: (self.store.number("text_size")).clamp(TEXT_SIZES.0, TEXT_SIZES.1),
            spacing: (self.store.number("text_spacing")).clamp(TEXT_SPACINGS.0, TEXT_SPACINGS.1),
            width: self.layout.text_width(),
            justified: self.store.flag("text_justified"),
            turned: self.layout.rotation,
        }
    }

    /// Page `index` taken apart: as the text view has it, or read now.
    pub(super) fn page_apart(&self, index: usize) -> Option<Arc<crate::blocks::Page>> {
        let known = self.text.kept.get(&index);
        (known.filter(|kept| kept.edition == self.edition))
            .map(|kept| Arc::clone(&kept.page))
            .or_else(|| crate::blocks::read(self.document.as_ref(), index).map(Arc::new))
    }

    /// The words of page `page` in the order the text view shows them.
    ///
    /// A selection is asked for its words on every frame that its popover is
    /// up, also when its pages are not kept any more, so they are read once.
    ///
    /// ponytail: they are read on this thread, some 30ms each, so a selection
    /// over hundreds of pages takes seconds to copy. Read them on a thread if
    /// anybody makes one.
    fn in_order(&self, page: usize) -> Rc<InOrder> {
        let index = page.saturating_sub(1);
        if let Some(kept) = self.text.kept.get(&index) {
            return Rc::clone(&kept.order);
        }
        let mut orders = self.text.orders.borrow_mut();
        orders.retain(|&(_, edition, _)| edition == self.edition);
        if let Some((.., order)) = orders.iter().find(|&&(known, ..)| known == index) {
            return Rc::clone(order);
        }
        let Some(apart) = self.page_apart(index) else {
            return Rc::default();
        };
        let order = Rc::new(apart.in_order());
        if orders.len() == ORDERS_KEPT {
            orders.remove(0);
        }
        orders.push((index, self.edition, Rc::clone(&order)));
        order
    }

    /// The words of page `page` as the selection counts them: in the file's
    /// order on the pages, and in the order they are shown in as text.
    pub(super) fn swept_text(&self, page: usize) -> Rc<PageText> {
        match self.as_text() {
            true => Rc::clone(&self.in_order(page).text),
            false => self.text_on(page),
        }
    }

    /// A range of the page's characters as the selection counts them, from
    /// the first to the last of them that is shown.
    pub(super) fn swept_range(
        &self,
        page: usize,
        from: usize,
        to: usize,
    ) -> Option<(usize, usize)> {
        match self.as_text() {
            true => self.in_order(page).around((from..to).map(|at| at as u32)),
            false => Some((from, to)),
        }
    }

    /// The character of the page that a place in the selection is at.
    pub(super) fn character_at(&self, spot: Spot) -> usize {
        if !self.as_text() {
            return spot.index;
        }
        let order = self.in_order(spot.page);
        let last = || order.at.last().map_or(0, |&at| at as usize + 1);
        (order.at.get(spot.index)).map_or_else(last, |&at| at as usize)
    }

    /// The word, line, sentence or paragraph at a point of a page's box.
    pub(super) fn unit_at(&self, page: usize, on: (f64, f64), unit: Unit) -> (usize, usize) {
        let index = page.saturating_sub(1);
        let (x, y) = self.layout.unplace_on(index, on.0, on.1);
        let text = self.swept_text(page);
        let caret = crate::select::caret_at(&text, x, y);
        // The lines and the paragraphs are not the printed ones here.
        let shown = self.layout.flow(index).and_then(|flow| {
            let order = self.in_order(page);
            match unit {
                Unit::Line => order.around(flow.line_at(on.1)?),
                Unit::Paragraph => order.paragraph(caret),
                Unit::Sentence => {
                    let paragraph = order.paragraph(caret)?;
                    Some(crate::select::sentence_in(&text, caret, paragraph))
                }
                Unit::Char | Unit::Word => None,
            }
        });
        shown.unwrap_or_else(|| crate::select::unit_around(&text, caret, unit))
    }

    /// Keep the selection over a switch to text, or with `on` false to pages,
    /// if the same words follow each other there too.
    fn carry_selection(&mut self, on: bool) {
        let Some((from, to)) = self.selection.take().map(|sweep| sweep.span()) else {
            return;
        };
        if from.page != to.page {
            return;
        }
        let page = from.page;
        let (order, text) = (self.in_order(page), self.text_on(page));
        let shown = |text: &PageText, from: usize, to: usize| -> Vec<char> {
            let chars = text.chars.get(from..to).unwrap_or_default();
            (chars.iter().copied())
                .filter(|&c| !crate::select::blank(c))
                .collect()
        };
        let there = match on {
            true => order.around((from.index..to.index).map(|at| at as u32)),
            false => {
                let at = order.at.get(from.index..to.index).unwrap_or_default();
                let first = at.iter().min().map(|&at| at as usize);
                first.zip(at.iter().max().map(|&at| at as usize + 1))
            }
        };
        let Some((first, end)) = there else { return };
        let (before, after) = match on {
            true => (&text, &order.text),
            false => (&order.text, &text),
        };
        if shown(before, from.index, to.index) == shown(after, first, end) {
            self.selection = Some(Selection {
                anchor: Spot { page, index: first },
                head: Spot { page, index: end },
            });
        }
    }

    /// Page `index` as text, as it was last set. Asks for it, and for the
    /// pages beside it, if they have not been read.
    pub(super) fn leaf_on(&self, index: usize) -> Option<Rc<Leaf>> {
        if !self.as_text() {
            return None;
        }
        self.ask_leaf(index);
        self.text.kept.get(&index).map(|kept| Rc::clone(&kept.leaf))
    }

    /// Page `index` taken apart, for a screen reader, once it has been read.
    pub(super) fn blocks_on(&self, index: usize) -> Option<Arc<crate::blocks::Page>> {
        self.ask_leaf(index);
        self.text
            .kept
            .get(&index)
            .map(|kept| Arc::clone(&kept.page))
    }

    /// Have page `index` read, unless it has been or is being. The pages
    /// beside it are asked for first, so that it is read before them.
    fn ask_leaf(&self, index: usize) {
        let beside = [index.checked_sub(1), Some(index + 1), Some(index)];
        let mut held = self.text.reads.lock().unwrap_or_else(|e| e.into_inner());
        for page in beside.into_iter().flatten() {
            let known =
                (self.text.kept.get(&page)).is_some_and(|kept| kept.edition == self.edition);
            if known || page >= self.layout.pages() {
                continue;
            }
            if held.asked.insert(page) {
                held.queue.push(page);
            } else if page == index {
                // Asked for as a page beside another, and on screen now.
                if let Some(at) = held.queue.iter().position(|&queued| queued == page) {
                    held.queue.remove(at);
                    held.queue.push(page);
                }
            }
        }
        while held.queue.len() > LEAVES_QUEUED {
            let passed = held.queue.remove(0);
            held.asked.remove(&passed);
        }
        held.style = Some(self.text_style());
        if held.running || held.queue.is_empty() || self.document.released() {
            return;
        }
        held.running = true;
        let epoch = held.epoch;
        drop(held);
        let (document, reads, post) = (
            self.document.clone(),
            Arc::clone(&self.text.reads),
            self.post.clone(),
        );
        let working = crate::stats::Reading::begin();
        std::thread::spawn(move || {
            let _working = working;
            loop {
                let (index, style) = {
                    let mut held = reads.lock().unwrap_or_else(|e| e.into_inner());
                    if held.epoch != epoch {
                        return;
                    }
                    let next = held.queue.pop().zip(held.style.clone());
                    let Some(next) = next else {
                        held.running = false;
                        return;
                    };
                    next
                };
                // A page that cannot be read is shown as it is printed, and
                // the pages after it are still read.
                let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let page = crate::blocks::read(document.as_ref(), index)?;
                    let mut fonts = crate::typeset::shared()
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    let leaf = fonts.set(&page, &style);
                    Some((page, leaf))
                }));
                let read = match read {
                    Ok(Some(read)) => read,
                    // Let go of for a write: the reopen asks again.
                    _ if document.released() => {
                        let mut held = reads.lock().unwrap_or_else(|e| e.into_inner());
                        if held.epoch == epoch {
                            held.running = false;
                            held.asked.clear();
                            held.queue.clear();
                        }
                        return;
                    }
                    _ => {
                        let page = as_printed(document.as_ref(), index);
                        let mut fonts = crate::typeset::shared()
                            .lock()
                            .unwrap_or_else(|e| e.into_inner());
                        let leaf = fonts.set(&page, &style);
                        (page, leaf)
                    }
                };
                {
                    let mut held = reads.lock().unwrap_or_else(|e| e.into_inner());
                    if held.epoch != epoch {
                        return;
                    }
                    held.arrived.push((index, read.0, read.1));
                }
                post.send(crate::emit::News {
                    event: Event::TextRead,
                    target: None,
                });
            }
        });
    }

    /// Pages have been read and set. They take their places, and what is at
    /// the top of the window stays there although the pages above it turn out
    /// to be taller or shorter than they were taken to be.
    pub fn text_read(&mut self) {
        let arrived = {
            let mut held = self.text.reads.lock().unwrap_or_else(|e| e.into_inner());
            let arrived = std::mem::take(&mut held.arrived);
            for (index, ..) in &arrived {
                held.asked.remove(index);
            }
            arrived
        };
        if arrived.is_empty() {
            return;
        }
        let style = self.text_style();
        let anchor = self.layout.anchor(self.scroll_top);
        let top = self.scroll_top;
        let mut news = false;
        for (index, page, leaf) in arrived {
            // The reader changed the font while the page was being read.
            let leaf = match leaf.style == style {
                true => leaf,
                false => crate::typeset::shared()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .set(&page, &style),
            };
            news |= self.keep_leaf(index, Arc::new(page), leaf, self.edition);
        }
        // The pages mounted are each asked for with the pages beside them.
        // One of those let go of would be read again at once, for ever.
        let mounted = self.mounted();
        let (first, last) = (
            mounted.first().map_or(0, |first| first.saturating_sub(1)),
            mounted.last().map_or(0, |last| last + 1),
        );
        while self.text.kept.len() > LEAVES_KEPT {
            let far = (self.text.kept.keys().copied())
                .filter(|index| !(first..=last).contains(index))
                .max_by_key(|&index| first.abs_diff(index));
            let Some(far) = far else { break };
            self.text.kept.remove(&far);
            if let Some(column) = &mut self.layout.column {
                column.pages.remove(&far);
            }
        }
        if news {
            self.layout.relayout();
            self.scroll_top = self.layout.scroll_target(anchor);
            self.relaid_at = self.scroll_top;
        }
        self.generation += 1;
        // The reader has not scrolled; the pages above have found their sizes.
        let moved = |arrived: &mut f64| {
            if (*arrived - top).abs() < 0.5 {
                *arrived = self.scroll_top;
            }
        };
        if let Some(waiting) = &mut self.text.landing {
            moved(&mut waiting.arrived);
        }
        let stayed = (self.text.left.as_ref()).is_some_and(|left| (left.arrived - top).abs() < 0.5);
        self.land_in_text(anchor.page);
        if let Some(left) = self.text.left.as_mut().filter(|_| stayed) {
            left.arrived = self.scroll_top;
        }
    }

    /// Keep a page as it has been set, `edition` being the draft it was read
    /// from.
    fn keep_leaf(
        &mut self,
        index: usize,
        page: Arc<crate::blocks::Page>,
        leaf: Leaf,
        edition: u64,
    ) -> bool {
        let set = Rc::new(leaf);
        // Without a column the page was read for a screen reader.
        let zoom = (self.layout.column.as_ref()).map_or(1.0, |column| column.zoom);
        let leaf = set.scaled(zoom);
        let news = (self.layout.column.as_mut())
            .is_some_and(|column| column.set(index, set.flow.height, Arc::clone(&leaf.flow)));
        self.text.kept.insert(
            index,
            Kept {
                order: Rc::new(page.in_order()),
                page,
                set,
                leaf,
                edition,
            },
        );
        news
    }

    /// Go to the place that waited for its page to be set, if the reader is
    /// still on that page, `on` being the one they are on, or has not moved:
    /// a scroll since was a decision. One of the last pages may have been too
    /// short, before it was set, to reach the top of the window.
    fn land_in_text(&mut self, on: usize) {
        let Some(waiting) = self.text.landing.take() else {
            return;
        };
        let stayed = (waiting.arrived - self.scroll_top).abs() < 0.5;
        if matches!(waiting.landing, Landing::End) {
            if stayed {
                self.go_to_end_of_text();
            }
            return;
        }
        if self.unset(waiting.page) {
            self.text.landing = Some(waiting);
            return;
        }
        let Waiting { page, landing, .. } = waiting;
        if page != on && !stayed {
            return;
        }
        match landing {
            Landing::Character(at) => self.go_to_character(page, at),
            Landing::Down(down) => {
                let kept = Anchor { page, offset: down };
                self.go_to(self.layout.from_kept(kept));
            }
            Landing::Band(band, reach, lead) => self.show_on(page, band, reach, lead),
            Landing::Match => self.place_match(true),
            Landing::End => {}
        }
        self.relaid_at = self.scroll_top;
        // It was not written while the page was waited for, and at the top of
        // the page nothing has been scrolled since.
        self.remember_place();
    }

    /// Go to the end of the text, and again as the pages there are set.
    pub(super) fn go_to_end_of_text(&mut self) {
        self.scroll_to(self.layout.max_scroll());
        self.relaid_at = self.scroll_top;
        let page = self.pages().max(1);
        if self.mounted().iter().any(|index| self.unset(index + 1)) {
            self.text.landing = Some(Waiting {
                page,
                landing: Landing::End,
                arrived: self.scroll_top,
            });
        }
    }

    /// Whether page `page` is shown as text and has not been set, so that no
    /// place on it is known yet.
    pub(super) fn unset(&self, page: usize) -> bool {
        self.as_text() && self.layout.flow(page.saturating_sub(1)).is_none()
    }

    /// Go to page `page` and, once it has been set, to `landing` on it.
    pub(super) fn land_later(&mut self, page: usize, landing: Landing) {
        self.go_to(Anchor { page, offset: 0.0 });
        self.text.landing = Some(Waiting {
            page,
            landing,
            arrived: self.scroll_top,
        });
    }

    /// Whether a place on page `page` waits for the page to be set.
    pub(super) fn text_lands_on(&self, page: usize) -> bool {
        (self.text.landing.as_ref()).is_some_and(|waiting| waiting.page == page)
    }

    /// The bar that stands where words were removed since the other version,
    /// before character `at` of page `page`, in the text view.
    pub(super) fn bar_as_text(&self, page: usize, at: usize) -> Option<Rect> {
        let place = self.layout.flow(page - 1)?.place_of(at)?;
        Some(Rect {
            left: place.left - 1.0,
            width: 2.0,
            ..place
        })
    }

    /// Put character `at` of page `page` at the top of the window.
    pub(super) fn go_to_character(&mut self, page: usize, at: usize) {
        if self.unset(page) {
            return self.land_later(page, Landing::Character(at));
        }
        let index = page.saturating_sub(1);
        if at == 0 {
            return self.go_to(Anchor { page, offset: 0.0 });
        }
        if self.layout.mode_now() == Mode::Paged {
            self.go_to(Anchor { page, offset: 0.0 });
        }
        let Some(place) = self.layout.box_of(index) else {
            return;
        };
        let down = match self.layout.flow(index) {
            Some(flow) => flow.down_to(at),
            None => {
                let text = self.text_on(page);
                match at < text.chars.len() {
                    true => self.layout.place_on(index, text.glyph(at)).top,
                    false => 0.0,
                }
            }
        };
        self.scroll_to(place.top + down - HEADROOM);
    }

    /// The character at the top of the window, with its page: the first one
    /// read of the lines that begin there. On a page with two columns that is
    /// the left one's, unless something is selected in the window.
    pub(super) fn spot_at_top(&self) -> (usize, usize) {
        let anchor = self.layout.anchor(self.scroll_top);
        let index = anchor.page - 1;
        let Some(place) = self.layout.box_of(index) else {
            return (anchor.page, 0);
        };
        // Where the switch puts the first line, so that asking again after it
        // names the same one.
        let y = self.scroll_top + HEADROOM - 2.0 - place.top;
        if self.as_text() {
            let Some(flow) = self.layout.flow(index) else {
                return (anchor.page, 0);
            };
            let shows = |picture: &Picture| picture.place.top + picture.place.height > y;
            // Under the last line of the page is on the page after it.
            if y > flow.foot() && anchor.page < self.pages() && !flow.pictures.iter().any(shows) {
                return (anchor.page + 1, 0);
            }
            return (anchor.page, flow.first_at(y).unwrap_or(0));
        }
        if let Some((from, _)) =
            (self.selection.filter(|sweep| !sweep.is_empty())).map(|s| s.span())
        {
            let text = self.text_on(from.page);
            let shown = self
                .layout
                .box_of(from.page - 1)
                .filter(|_| from.index < text.chars.len());
            if let Some(on) = shown {
                let top = on.top
                    + self
                        .layout
                        .place_on(from.page - 1, text.glyph(from.index))
                        .top;
                if (self.scroll_top..self.scroll_top + self.layout.viewport.height).contains(&top) {
                    return (from.page, from.index);
                }
            }
        }
        if self.scroll_top <= place.top + 1.0 {
            return (anchor.page, 0);
        }
        let text = self.text_on(anchor.page);
        let first = (0..text.chars.len()).find(|&at| {
            text.boxes[at].height > 0.0
                && !text.chars[at].is_whitespace()
                && self.layout.place_on(index, text.glyph(at)).top >= y - 1.0
        });
        match first {
            Some(at) => (anchor.page, at),
            // Under the last line of the page is on the page after it.
            None if text.is_empty() => (anchor.page, 0),
            None if anchor.page < self.pages() => (anchor.page + 1, 0),
            None => (anchor.page, text.chars.len() - 1),
        }
    }

    /// Set the pages anew, after the font, the size, the spacing or the width
    /// of the column has changed.
    pub(super) fn set_text_anew(&mut self) {
        let Some(column) = &self.layout.column else {
            return;
        };
        let (width, zoom) = (self.stored_text_width(), column.zoom);
        let style = self.text_style();
        let set = (self.text.kept.values()).all(|kept| kept.leaf.style == style);
        if set && column.width == width {
            return;
        }
        let (page, at) = self.spot_at_top();
        let at_top = self.layout.anchor(self.scroll_top).offset == 0.0;
        self.layout.column = Some(TextColumn::new(width, zoom, self.layout.pages()));
        let style = self.text_style();
        let kept = std::mem::take(&mut self.text.kept);
        {
            let mut fonts = crate::typeset::shared()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            for (index, was) in kept {
                let leaf = fonts.set(&was.page, &style);
                self.keep_leaf(index, was.page, leaf, was.edition);
            }
        }
        self.layout.relayout();
        self.go_to_character(page, if at_top { 0 } else { at });
        self.relaid_at = self.scroll_top;
        self.generation += 1;
    }

    /// Change one of the settings of the text view.
    pub fn set_text_setting(&mut self, key: &str, value: serde_json::Value) {
        self.store.set_text_setting(key, value);
        self.set_text_anew();
    }

    /// Show the text at another zoom, around a point in the window or by the
    /// line at its top. Every line keeps its words.
    pub(super) fn zoom_text(&mut self, zoom: f64, at: Option<(f64, f64)>) {
        for kept in self.text.kept.values_mut() {
            kept.leaf = kept.set.scaled(zoom);
        }
        let pages = (self.text.kept.iter())
            .map(|(&index, kept)| (index, Arc::clone(&kept.leaf.flow)))
            .collect();
        self.keeping_point(at, |layout| {
            if let Some(column) = &mut layout.column {
                column.zoom = zoom;
                column.pages = pages;
            }
        });
    }

    /// The zoom of the text typed or reset, rather than stepped.
    pub fn set_text_zoom(&mut self, zoom: f64) {
        self.end_zoom();
        let zoom = zoom.clamp(ZOOMS[0], ZOOMS[ZOOMS.len() - 1]);
        self.zoom_text(zoom, None);
        self.store.set(vec![("text_zoom".into(), json!(zoom))]);
    }
}
