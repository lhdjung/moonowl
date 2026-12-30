//! The panel on the left: the document's own table of contents, the pages the
//! reader has pinned, a column of thumbnails, and — while the find bar is up —
//! the search results.
//!
//! **The thumbnail cache is the mounting window**: there is no separate
//! cache. A thumbnail is a [`crate::page::PageWidget`] on a node, so it lives
//! as long as the node, and the node exists only while its row is in view.
//! Scrolling away gives the texture back through `Drop`.
//!
//! It is the only design available: every widget in
//! the document is painted every frame whether it is on screen or not, so an
//! unmounted row is the difference between a column that costs nothing and one
//! that costs four hundred pdfium renders. Caching would buy little anyway —
//! a thumbnail is a fiftieth of a page's pixels.
//!
//! A thumbnail wears the theme for free: it is the same widget reading the
//! same [`crate::page::Chosen`], so the column and the page cannot disagree
//! about what theme is on.

use std::rc::Rc;

use dioxus::html::geometry::WheelDelta;
use dioxus::prelude::*;
use dioxus_native::CustomWidgetAttr;

use crate::app::{ChangeRow, Icon, Viewer};
use crate::layout::Size;
use crate::page::{Chosen, PageWidget};

/// **The current row of a list is brought into view**, once, when it becomes
/// current. The Contents and Results lists and the Theme menu's list are CSS
/// scrollers, and nothing else sets their offset: in a long outline the
/// heading being read would be below the fold, and stepping through three
/// hundred matches would walk the current one out of sight. A component cannot scroll a box — its handles reach the document
/// from inside the borrow it is rendered under — so the row asks with
/// `data-reveal`, and the shell answers after every event, as it places a
/// caret (see [`crate::app::place_carets`]); the harness does in `settle`.
/// The attribute comes off once answered, and Dioxus does not write a value
/// that has not changed, so a list the reader scrolls away stays where they
/// put it until another row is current.
pub const REVEAL: &str = "[data-reveal]";

/// Room left above or below a row brought into view, so it is not on the edge.
const MARGIN: f64 = 24.0;

/// Scroll every asking row's list just far enough to show it. `true` when one
/// moved, which is a frame to draw.
pub fn reveal_rows(doc: &mut blitz_dom::BaseDocument) -> bool {
    let Ok(asking) = doc.query_selector_all(REVEAL) else {
        return false;
    };
    let mut moved = false;
    for row in asking {
        // A row that has just been added has no place until the next layout,
        // and keeps asking until then.
        if doc
            .get_node(row)
            .is_some_and(|row| row.final_layout().size.height == 0.0)
        {
            continue;
        }
        if let Some(element) = doc
            .get_node_mut(row)
            .and_then(|node| node.element_data_mut())
        {
            let name = element
                .attrs
                .iter()
                .find(|attr| &*attr.name.local == "data-reveal")
                .map(|attr| attr.name.clone());
            if let Some(name) = name {
                element.attrs.remove(&name);
            }
        }
        // The list is the nearest box that scrolls.
        let mut list = doc.get_node(row).and_then(|node| node.parent);
        while let Some(id) = list {
            let node = doc.get_node(id);
            if node.is_some_and(|node| {
                node.attr(blitz_dom::LocalName::from("class"))
                    .is_some_and(|class| {
                        class.split(' ').any(|word| {
                            ["panel", "theme-list", "font-list", "settings-pane"].contains(&word)
                        })
                    })
            }) {
                break;
            }
            list = node.and_then(|node| node.parent);
        }
        let (Some(list), Some(at)) = (list, doc.get_node(row)) else {
            continue;
        };
        let Some(frame) = doc.get_node(list) else {
            continue;
        };
        // Where the row is in the list's own content: Blitz places a scroller
        // by its own offset too, so the difference of the two is that
        // already, whatever the list is scrolled to.
        let top = (at.absolute_position(0.0, 0.0).y - frame.absolute_position(0.0, 0.0).y) as f64;
        let bottom = top + at.final_layout().size.height as f64;
        let room = frame.final_layout().size.height as f64;
        let scrolled = *frame.scroll_offset();
        let to = if top < scrolled.y {
            top - MARGIN
        } else if bottom > scrolled.y + room {
            bottom - room + MARGIN
        } else {
            continue;
        };
        doc.scroll_to(
            list,
            scrolled.x,
            to.max(0.0),
            blitz_dom::ScrollBehavior::Instant,
        );
        moved = true;
    }
    moved
}

/// What the panel can be showing.
///
/// Three: Contents, Pages, and — only while the find bar is
/// up — Results. The third comes and goes with the bar rather than sitting
/// there empty, which is why `sidebar_width`'s default is wide enough for
/// three words and why the panel has to be able to fall back to one of the
/// other two when it goes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Contents,
    Pages,
    Results,
    /// The Differences tab: where the document's words differ from another
    /// file's, while the two are being compared. See `Viewer::compare_with`.
    Changes,
}

/// How narrow and how wide the panel may be dragged. The default of 252 sits
/// between them.
pub const MIN_WIDTH: f64 = 160.0;
pub const MAX_WIDTH: f64 = 480.0;

/// The panel width at which the tabs still have room for their words.
///
/// Three tabs of a 15px icon, a 6px gap, a word of about fifty and twelve of
/// padding, with 4px between them and eight either side: 250 is where
/// "Contents" stops fitting, which is why the default width is 252. Narrower
/// than this and the strip is three icons — see the note on `.tabs` in
/// `styles.rs` for why fading the word out instead is worse.
const TAB_LABELS_FIT: f64 = 250.0;

/// …and the width at which all *three* of them do, which is the same sum with
/// one more tab in it.
///
/// This is not what decides whether the words are shown — [`TAB_LABELS_FIT`]
/// is, and it is deliberately the two-tab number, because a Results tab that
/// arrives should not take the words off the two that were already there.
/// It decides whether the word is *faded at its end*, which is this reader's
/// stand-in for the `text-overflow: ellipsis` Blitz has not got. A fade said
/// unconditionally is a fade over every word that fits, such as `Contents` in
/// a panel with room for it twice over.
const TAB_LABELS_ROOMY: f64 = 273.0;

/// …and the width at which the Differences tab has room for its word beside
/// the other two. It is longer than "Results", and the panel's default width
/// would cut both it and "Contents". Narrower than this, only the open tab
/// says its word while two documents are compared.
const TAB_DIFFERENCES_FIT: f64 = 340.0;

/// What is left for a picture once the column has its padding, and the space
/// under one for its page number.
pub const PAD: f64 = 10.0;
const LABEL: f64 = 18.0;
const GAP: f64 = 10.0;

/// How tall the tab strip is: `.tabs` is 8px above a 28px `.tab` and 6px
/// below it.
///
/// **The panel is the sidebar less this, and that is what the column has to
/// be scrolled against.** `layout.viewport.height` is the whole height of
/// the row the sidebar and the document share, and scrolled against that,
/// `max_scroll` would be forty-two pixels short and the last thumbnail's
/// foot and its number could not be reached. Stated rather than measured because `get_client_rect` panics
/// inside the borrow every handler holds; see `Reader`'s own note on the
/// viewport.
pub const TABS: f64 = 42.0;

/// How much of a screen of thumbnails is kept mounted either side of the one
/// being looked at. `OVERSCAN` in `layout.rs` is 0.6 of a viewport and does
/// the same job for the document; this is smaller because a row is cheap to
/// draw and there are a great many of them in a screen.
const OVERSCAN: f64 = 0.4;

/// Where every thumbnail sits in the column.
///
/// The document's layout in miniature, and deliberately not the same code:
/// `Layout` is about fit modes, spreads, zoom and a page gap in CSS pixels,
/// and a column of thumbnails has none of those. What it does share is the
/// shape that matters — positions worked out once and binary-searched, rather
/// than a walk over four hundred rows on every frame of a scroll.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Column {
    /// How wide a picture is drawn, in CSS pixels.
    pub width: f64,
    /// The top of each row, in order.
    tops: Vec<f64>,
    /// How tall each picture is. The row is this plus [`LABEL`].
    heights: Vec<f64>,
    total: f64,
}

impl Column {
    /// Lay a column of `sizes` out for a panel this wide.
    pub fn new(sizes: &[Size], panel_width: f64) -> Column {
        let width = (panel_width - PAD * 2.0).max(40.0);
        let mut tops = Vec::with_capacity(sizes.len());
        let mut heights = Vec::with_capacity(sizes.len());
        let mut y = PAD;
        for size in sizes {
            // A page with no height in it is a document being awkward rather
            // than a row that should be zero pixels tall.
            let ratio = if size.width > 0.0 {
                size.height / size.width
            } else {
                1.414
            };
            let height = (width * ratio).max(1.0);
            tops.push(y);
            heights.push(height);
            y += height + LABEL + GAP;
        }
        Column {
            width,
            tops,
            heights,
            total: y - GAP + PAD,
        }
    }

    pub fn pages(&self) -> usize {
        self.tops.len()
    }

    pub fn total(&self) -> f64 {
        self.total
    }

    /// The top of a row and the height of its picture, by zero-based index.
    pub fn row(&self, index: usize) -> Option<(f64, f64)> {
        Some((*self.tops.get(index)?, self.heights[index]))
    }

    pub fn max_scroll(&self, height: f64) -> f64 {
        (self.total - height).max(0.0)
    }

    /// Which rows are in the DOM: everything in view, plus [`OVERSCAN`] of a
    /// panel either side of it. Zero-based, in order.
    ///
    /// The band is asked for by binary search rather than by scanning, for the
    /// same reason `first_box_ending_after` is a binary search: this runs on
    /// every frame of a scroll and a book has as many rows as it has pages.
    pub fn mounted(&self, scroll: f64, height: f64) -> Vec<usize> {
        if self.tops.is_empty() {
            return Vec::new();
        }
        let margin = height * OVERSCAN;
        let top = scroll - margin;
        let bottom = scroll + height + margin;
        let first = self.first_row_ending_after(top);
        (first..self.tops.len())
            .take_while(|&index| self.tops[index] <= bottom)
            .collect()
    }

    /// The first row whose bottom edge is below `y`.
    fn first_row_ending_after(&self, y: f64) -> usize {
        let (mut low, mut high) = (0usize, self.tops.len());
        while low < high {
            let middle = (low + high) / 2;
            if self.tops[middle] + self.heights[middle] + LABEL < y {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        low.min(self.tops.len().saturating_sub(1))
    }

    /// Where to scroll the column so that a page is on screen — and `None`
    /// when it already is.
    ///
    /// Returning nothing when there is nothing to do is the whole behaviour:
    /// the column follows the document as it is read, and a column that
    /// re-centred on every page turn would take a reader who had scrolled it
    /// somewhere else straight back.
    pub fn reveal(&self, index: usize, scroll: f64, height: f64) -> Option<f64> {
        let (top, picture) = self.row(index)?;
        let bottom = top + picture + LABEL;
        if top >= scroll && bottom <= scroll + height {
            return None;
        }
        // Centred, and clamped.
        let wanted = top - (height - (bottom - top)) / 2.0;
        Some(wanted.clamp(0.0, self.max_scroll(height)))
    }
}

/// Everything the panel shows, read off the viewer.
///
/// A memo of this is what the panel renders from, as the toolbar renders from
/// `Bar`: the reader renders on every scroll frame, and the panel renders only
/// when something here has changed — a new page, a new heading, a new result.
#[derive(Clone, PartialEq)]
struct Panel {
    tab: Tab,
    width: f64,
    page: usize,
    opened: u64,
    colours: String,
    ink: String,
    ink_on: String,
    faint: String,
    danger: String,
    headings: Outline,
    /// The pages with a bookmark, as (page, its label, the bookmark's name).
    marks: Vec<(usize, String, String)>,
    markup: Vec<crate::app::MarkRow>,
    markup_labels: Vec<String>,
    marked_up: bool,
    /// The names of the files the document carries, each with its page's
    /// label when it is attached to a page.
    attachments: Vec<(String, Option<String>)>,
    arming: Option<crate::app::Arming>,
    adrift: usize,
    column: Column,
    current_heading: Option<usize>,
    thumb_scroll: f64,
    panel_height: f64,
    searching: bool,
    labelled: bool,
    tight: bool,
    /// Whether only the open tab says its word. See [`TAB_DIFFERENCES_FIT`].
    crowded: bool,
    results: Rc<Vec<crate::search::Result>>,
    result_labels: Vec<String>,
    result_at: Option<usize>,
    result_total: usize,
    /// What the find bar says of a search with no matches, which the
    /// Results tab says too.
    nothing: String,
    rows: Vec<(usize, f64, f64, String)>,
    /// The other version's name, how many changes there are, the number of
    /// the first the Differences tab lists and the rows from there on, and
    /// the change gone to last, in full.
    comparing: Option<Comparison>,
}

/// What the Differences tab shows. See [`Panel::comparing`].
type Comparison = (
    String,
    usize,
    usize,
    Rc<Vec<crate::app::ChangeRow>>,
    Option<usize>,
    Option<Rc<crate::app::OpenChange>>,
);

/// The document's outline, compared by which list it is rather than by
/// every heading in it: an outline can be twenty thousand headings long, and
/// a new one is always a new `Rc`. Two empty ones are equal, because the
/// empty one is made afresh on every read while the tab is not showing.
#[derive(Clone, Default)]
struct Outline(Rc<Vec<crate::render::Heading>>);

impl PartialEq for Outline {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0) || (self.0.is_empty() && other.0.is_empty())
    }
}

impl std::ops::Deref for Outline {
    type Target = [crate::render::Heading];
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Panel {
    fn of(held: &Viewer) -> Panel {
        let tab = held.tab;
        let width = held.sidebar_width;
        let page = held.page();
        // Which document a thumbnail is of is in its key; the colours it wears
        // are not. A new theme, like a new draft, is drawn in place over the old
        // texture — see `ensure` in `page.rs` — where a re-key would be a blank
        // column.
        let opened = held.opened;
        // What a tab's icon is drawn in. See `Icon` in `app.rs`: an inline `<svg>`
        // reaches usvg with no cascade behind it, so the shade has to travel with
        // it rather than being inherited from the button.
        //
        // If the theme sets a colour for the bars, the sidebar uses the same
        // palette and background colour as the menu bar.
        let window = held.palette();
        let wearing = window.on_bars();
        let colours = if wearing == window {
            String::new()
        } else {
            format!(
                "{} background: {};",
                crate::styles::variables(&wearing),
                crate::palette::hex(wearing.background)
            )
        };
        let (ink, ink_on) = (
            crate::palette::hex(wearing.muted()),
            // The colour of the selected tab's word. See `.tab.on`.
            crate::palette::hex(wearing.accent_ink()),
        );
        let faint = crate::palette::hex(wearing.faint());
        let danger = crate::palette::hex(wearing.negative());
        // Each tab's rows are read only while it is the one showing: this is
        // read on every scroll frame, and an outline can be twenty thousand
        // headings long.
        let contents = tab == Tab::Contents;
        let headings = if contents {
            Outline(held.headings.clone())
        } else {
            Outline::default()
        };
        let marks: Vec<(usize, String, String)> = held
            .store
            .marks()
            .iter()
            .filter(|_| contents)
            .map(|mark| {
                let page = mark.page as usize;
                let label = held.label(page);
                let title = if mark.title.is_empty() {
                    format!("Page {label}")
                } else {
                    mark.title.clone()
                };
                (page, label, title)
            })
            .collect();
        // Every mark in the document, and whatever the journal is holding beside
        // it. See `Viewer::markup_rows`.
        let markup = if contents {
            held.markup_rows()
        } else {
            Vec::new()
        };
        // What each row's page is called, for a row with no words of its own.
        let markup_labels: Vec<String> = markup.iter().map(|row| held.label(row.page)).collect();
        let marked_up = !markup.is_empty();
        // The files the document carries, each saved with a click.
        let attachments: Vec<(String, Option<String>)> = if contents {
            (held.attached_files().into_iter())
                .map(|(name, page)| (name, page.map(|page| held.label(page))))
                .collect()
        } else {
            Vec::new()
        };
        let arming = held.arming.clone();
        // How many passages the journal is holding that the document itself has
        // lost — a paper recompiled by LaTeX is a new file and the annotations
        // went with it. The offer is a button and never a thing that happens on
        // its own. See [`crate::app::Viewer::restore_markup`].
        let adrift = held.restorable();
        let column = held.column.clone();
        // Worked out once rather than per row: the answer is the same for every
        // one of them, and a document's outline can be long.
        // A heading's place is said of the whole page as it was made, so the
        // reader's place is too, and not of the page trimmed or turned.
        let here = held.layout.kept(held.layout.anchor(held.scroll_top));
        let current_heading = heading_for(&headings, here.page, here.offset, held.picked_heading);
        let thumb_scroll = held.thumb_scroll;
        let panel_height = held.thumb_panel();
        // A window put away holds no thumbnails, as it holds no pages.
        let mounted = match held.put_away {
            true => Vec::new(),
            false => column.mounted(thumb_scroll, panel_height),
        };
        // The third tab is here only while the find bar is: a Results tab with
        // nothing behind it is a tab that answers a question nobody asked.
        let searching = held.find_open;
        // The Differences tab is here only while the document is compared with
        // another version: its name, every change as (where, the other
        // file's words, the document's), and the one gone to last.
        let comparing = held.comparing.as_ref().map(|comparing| {
            (
                comparing.name.clone(),
                comparing.changes.len(),
                comparing.listed,
                comparing.rows.clone(),
                comparing.at,
                comparing.open.clone(),
            )
        });
        // See the note on `.tabs` below: an icon and a word, or an icon. Four
        // tabs never have room for their words.
        let labelled = width >= TAB_LABELS_FIT && !(searching && comparing.is_some());
        // Whether a word could be cut: three tabs in a panel narrow enough that
        // they do not all fit. See [`TAB_LABELS_ROOMY`].
        let tight = searching && width < TAB_LABELS_ROOMY;
        let crowded = comparing.is_some() && width < TAB_DIFFERENCES_FIT;
        let results = if searching && tab == Tab::Results {
            held.search.results(crate::search::RESULT_LIMIT)
        } else {
            Rc::default()
        };
        // **What a page is called, not where it is in the file**, which is the
        // whole point of a document that numbers its own front matter: a match on the
        // third page of a book that calls it iii is cited as iii. Taken here
        // rather than in the row, because the rows are built after the reader is
        // let go of.
        let result_labels: Vec<String> = results
            .iter()
            .map(|result| held.label(result.page))
            .collect();
        let result_at = held.search.state().at;
        let result_total = held.search.state().total;

        let nothing = match held.find_count() {
            said if said.is_empty() || said.ends_with('…') => said,
            said => format!("{said}."),
        };
        // A thumbnail is numbered as the toolbar numbers the page: "iii" in a
        // book that calls its third page that.
        let rows: Vec<(usize, f64, f64, String)> = mounted
            .iter()
            .filter_map(|&index| {
                column
                    .row(index)
                    .map(|(top, height)| (index, top, height, held.label(index + 1)))
            })
            .collect();
        Panel {
            tab,
            width,
            page,
            opened,
            colours,
            ink,
            ink_on,
            faint,
            danger,
            headings,
            marks,
            markup,
            markup_labels,
            marked_up,
            attachments,
            arming,
            adrift,
            column,
            current_heading,
            thumb_scroll,
            panel_height,
            searching,
            labelled,
            tight,
            crowded,
            results,
            result_labels,
            result_at,
            result_total,
            nothing,
            rows,
            comparing,
        }
    }
}

/// The panel itself.
///
/// It takes the whole `Viewer` signal rather than fifteen props, which the
/// reader's other components do not need to and this one does: it draws four
/// lists that are each a different slice of the same state and changes six
/// things about it. Passing them one at a time would be the same coupling
/// written out longer.
#[component]
pub fn Sidebar(mut viewer: Signal<Viewer>, chosen: Chosen) -> Element {
    crate::stats::add(&crate::stats::SIDEBAR_RENDERS, 1);
    let panel = use_memo(move || Panel::of(&viewer.read()));
    let Panel {
        tab,
        width,
        page,
        opened,
        colours,
        ink,
        ink_on,
        faint,
        danger,
        headings,
        marks,
        markup,
        markup_labels,
        marked_up,
        attachments,
        arming,
        adrift,
        column,
        current_heading,
        thumb_scroll,
        panel_height,
        searching,
        labelled,
        tight,
        crowded,
        results,
        result_labels,
        result_at,
        result_total,
        nothing,
        rows,
        comparing,
    } = panel.read().clone();
    let worded = |this: Tab| labelled && (!crowded || tab == this);

    rsx! {
        div { class: "sidebar", style: "width: {width}px; {colours}",
            // The edge, picked up to widen or narrow the panel. It cannot
            // track its own drag — widening moves the pointer out from under
            // it — so `onmousedown` only starts one; `app.rs` puts the
            // `onmousemove` and `onmouseup` on the root, which is the one
            // ancestor the pointer cannot leave.
            div {
                class: "sidebar-resize",
                // Not a press past the find bar, which the root would answer
                // by closing it — and a panel the search borrowed with it,
                // mid-drag. Widening the results is the search seen larger.
                onmousedown: move |event| {
                    if viewer.read().find_open {
                        event.stop_propagation();
                    }
                    let x = event.client_coordinates().x;
                    viewer.write().start_resize_sidebar(x);
                },
            }
            // **The word goes before the icon does**, decided by a number
            // rather than by `text-overflow`. Three tabs of an icon, a gap and
            // a word need about 250px between them; below that a fading mask
            // would fade the whole word, and three tabs reading "C", "P", "R"
            // are three tabs nobody can tell apart. An
            // icon on its own is still the thing it is a drawing of.
            div { class: if tight { "tabs tight" } else if crowded { "tabs crowded" } else { "tabs" },
                button {
                    class: if tab == Tab::Contents { "tab on" } else { "tab" },
                    "data-tab": "contents",
                    // Said even when the tabs are too narrow for their labels.
                    "aria-label": "Contents",
                    // Before the root's own press, which closes the find bar
                    // and a borrowed panel with it. Contents and Pages are the
                    // reader's own tabs, so they keep the panel open for good.
                    onmousedown: move |_| viewer.write().adopt_sidebar(),
                    onclick: move |_| viewer.write().show_tab(Tab::Contents),
                    Icon { name: "contents", stroke: if tab == Tab::Contents { ink_on.clone() } else { ink.clone() } }
                    if worded(Tab::Contents) { span { class: "tab-label", "Contents" } }
                }
                button {
                    class: if tab == Tab::Pages { "tab on" } else { "tab" },
                    "data-tab": "pages",
                    "aria-label": "Pages",
                    onmousedown: move |_| viewer.write().adopt_sidebar(),
                    onclick: move |_| viewer.write().show_tab(Tab::Pages),
                    Icon { name: "pages", stroke: if tab == Tab::Pages { ink_on.clone() } else { ink.clone() } }
                    if worded(Tab::Pages) { span { class: "tab-label", "Pages" } }
                }
                if searching {
                    button {
                        class: if tab == Tab::Results { "tab on" } else { "tab" },
                        "data-tab": "results",
                        "aria-label": "Results",
                        // A press here does not reach the root's `onmousedown`
                        // in `app.rs`, which closes the find bar. This tab and
                        // the panel under it show the search at a larger size,
                        // so a press in either is not a press away from it.
                        onmousedown: move |event| event.stop_propagation(),
                        onclick: move |_| viewer.write().show_tab(Tab::Results),
                        Icon { name: "search", stroke: if tab == Tab::Results { ink_on.clone() } else { ink.clone() } }
                        if worded(Tab::Results) { span { class: "tab-label", "Results" } }
                    }
                }
                if comparing.is_some() {
                    button {
                        class: if tab == Tab::Changes { "tab on" } else { "tab" },
                        "data-tab": "changes",
                        "aria-label": "Differences",
                        onmousedown: move |_| viewer.write().lend_sidebar_to_changes(),
                        onclick: move |_| viewer.write().show_tab(Tab::Changes),
                        Icon { name: "edit", stroke: if tab == Tab::Changes { ink_on.clone() } else { ink.clone() } }
                        if worded(Tab::Changes) { span { class: "tab-label", "Differences" } }
                    }
                }
            }
            if let (Tab::Changes, Some((name, total, listed, rows, at, open))) = (tab, comparing) {
                // Over the list rather than in it, so that the buttons stay
                // where they are while the list scrolls.
                div { class: "changes-head",
                    p { class: "results-count",
                        if total > rows.len() {
                            "{listed + 1} to {listed + rows.len()} of {total} differences from {name}"
                        } else if total == 1 {
                            "1 difference from {name}"
                        } else {
                            "{total} differences from {name}"
                        }
                    }
                    if total > 1 {
                        div { class: "changes-steps",
                            button {
                                class: "chip action changes-previous",
                                onclick: move |_| viewer.write().step_change(false),
                                Icon { name: "up", stroke: ink.clone() }
                                "Previous"
                            }
                            button {
                                class: "chip action changes-next",
                                onclick: move |_| viewer.write().step_change(true),
                                Icon { name: "down", stroke: ink.clone() }
                                "Next"
                            }
                        }
                    }
                    button {
                        class: "chip action changes-stop",
                        onclick: move |_| viewer.write().stop_comparing(),
                        "Stop comparing"
                    }
                    button {
                        class: "chip action changes-report",
                        onclick: move |_| viewer.write().save_report(),
                        "Save as a report…"
                    }
                }
                div { class: "panel results changes",
                    if listed > 0 {
                        button {
                            class: "chip action changes-earlier",
                            onclick: move |_| viewer.write().go_to_change(listed - 1),
                            "Go to difference {listed}"
                        }
                    }
                    for (number, ChangeRow { page, label: named, there, here, moved }) in (listed..).zip(rows.iter().cloned()) {
                        button {
                            key: "{number}",
                            class: if at == Some(number) { "result change-row current" } else { "result change-row" },
                            "data-reveal": (at == Some(number)).then_some("current"),
                            "data-change": "{number}",
                            "data-page": "{page}",
                            onclick: move |_| viewer.write().go_to_change(number),
                            span { class: "result-page", "{named}" }
                            span { class: "result-line",
                                if moved {
                                    span { class: "change-moved", "Moved: " }
                                }
                                if !there.is_empty() {
                                    span { class: "change-removed", "{there}" }
                                }
                                if !there.is_empty() && !here.is_empty() {
                                    " "
                                }
                                if !here.is_empty() {
                                    span { class: "change-added", "{here}" }
                                }
                            }
                        }
                        // The change gone to, in full, with what each file
                        // has there.
                        if let Some(open) = open.as_ref().filter(|_| at == Some(number)) {
                            div { key: "open-{number}", class: "change-open",
                                p { class: "change-side",
                                    "{name}, page {open.label_there}"
                                }
                                if open.there.is_empty() {
                                    p { class: "change-none", "No words here." }
                                } else {
                                    p { class: "change-text change-removed", "{open.there}" }
                                }
                                p { class: "change-side",
                                    "This document, page {open.label}"
                                }
                                if open.here.is_empty() {
                                    p { class: "change-none", "No words here." }
                                } else {
                                    p { class: "change-text change-added", "{open.here}" }
                                }
                                button {
                                    class: "chip action change-swap",
                                    onclick: move |_| viewer.write().swap_comparison(),
                                    "Show in {name}"
                                }
                            }
                        }
                    }
                    if listed + rows.len() < total {
                        button {
                            class: "chip action changes-later",
                            onclick: move |_| viewer.write().go_to_change(listed + rows.len()),
                            "Go to difference {listed + rows.len() + 1}"
                        }
                    }
                }
            } else
            if tab == Tab::Results {
                div { class: "panel results",
                    // As on the Results tab above, a press here does not
                    // reach the root's `onmousedown` in `app.rs`. Picking a
                    // result would otherwise close the search that
                    // found it, and the list with it.
                    onmousedown: move |event| event.stop_propagation(),
                    if results.is_empty() {
                        p { class: "sidebar-empty", "{nothing}" }
                    } else {
                        // The count is above the list rather than in it,
                        // because a list that is longer than it says is a
                        // list somebody scrolls to the end of to find out.
                        p { class: "results-count",
                            if result_total > results.len() {
                                "{results.len()} of {result_total} matches"
                            } else if result_total == 1 {
                                "1 match"
                            } else {
                                "{result_total} matches"
                            }
                        }
                        for (row, result) in results.iter().enumerate() {
                            {
                                let at = result.at;
                                let current = result_at == Some(at);
                                let (page, before, hit, after) = (
                                    result.page,
                                    result.before.clone(),
                                    result.hit.clone(),
                                    result.after.clone(),
                                );
                                let named = result_labels[row].clone();
                                rsx! {
                                    button {
                                        key: "{at}",
                                        class: if current { "result current" } else { "result" },
                                        "data-reveal": current.then_some("current"),
                                        "data-result": "{at}",
                                        "data-page": "{page}",
                                        onclick: move |_| viewer.write().go_to_result(at),
                                        span { class: "result-page", "{named}" }
                                        span { class: "result-line",
                                            span { class: "result-before", "{before}" }
                                            span { class: "result-hit", "{hit}" }
                                            span { class: "result-after", "{after}" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            } else if tab == Tab::Contents {
                div { class: "panel contents",
                    // The reader's own marks, above the document's contents.
                    // Above rather than beside, because there are never
                    // many, and a section
                    // of four over a chapter list of two hundred is the right
                    // way round.
                    if !marks.is_empty() {
                        div { class: "marks",
                            p { class: "marks-title", "Bookmarks" }
                            for (marked, label, title) in marks {
                                div { class: "mark",
                                    button {
                                        class: "mark-go",
                                        onclick: move |_| viewer.write().go_to_page(marked),
                                        "{title}"
                                    }
                                    button {
                                        class: "mark-drop",
                                        "aria-label": "Remove the bookmark on page {label}",
                                        onclick: move |_| { viewer.write().mark_page(marked); },
                                        Icon { name: "close", stroke: faint.clone(), class: "rest" }
                                        Icon { name: "close", stroke: danger.clone(), class: "hot" }
                                    }
                                }
                            }
                        }
                    }
                    // The passages the reader has marked, under the pages
                    // they pinned and above the document's own contents,
                    // because there are never many, and this is
                    // the reader's own account of the document rather than
                    // the document's.
                    if marked_up {
                        div { class: "markup",
                            p { class: "marks-title", "Highlights" }
                            if adrift > 0 {
                                button {
                                    class: "markup-restore",
                                    onclick: move |_| {
                                        viewer.write().restore_markup();
                                    },
                                    if adrift == 1 {
                                        "Restore 1 highlight"
                                    } else {
                                        "Restore {adrift} highlights"
                                    }
                                }
                            }
                            for (row, label) in markup.into_iter().zip(markup_labels) {
                                {
                                    let (page, colour) = (row.page, row.color.clone());
                                    let quote = if row.quote.is_empty() {
                                        format!("Page {label}")
                                    } else {
                                        row.quote.clone()
                                    };
                                    let beside = matches!(row.key, crate::app::MarkKey::Beside(_));
                                    let key = row.key.clone();
                                    let going = row.key.clone();
                                    let armed = arming == Some(crate::app::Arming::Mark(key.clone()));
                                    // Through the parser: a row held beside the
                                    // document is whatever `library.toml` says.
                                    let dot = crate::palette::read_colour(&colour)
                                        .map(crate::palette::hex)
                                        .unwrap_or_default();
                                    rsx! {
                                        div { class: "mark markup-row", key: "{row.key:?}",
                                            span {
                                                class: "markup-dot",
                                                style: "background: {dot};",
                                            }
                                            button {
                                                class: "mark-go",
                                                "data-page": "{page}",
                                                onclick: move |_| viewer.write().go_to_mark(page, &going),
                                                "{quote}"
                                                if !row.note.is_empty() {
                                                    span { class: "markup-note", "{row.note}" }
                                                }
                                                // What the file cannot carry
                                                // says so on the row rather
                                                // than in a section of its
                                                // own: to a reader it is one
                                                // kind of thing, and this is
                                                // the one fact about it worth
                                                // knowing.
                                                if beside {
                                                    span { class: "markup-beside", "Only in Moonowl" }
                                                }
                                            }
                                            if armed {
                                                button {
                                                    class: "mark-drop armed",
                                                    onclick: move |_| {
                                                        viewer.write().arming = None;
                                                        viewer.write().remove_markup(&key);
                                                    },
                                                    "Remove"
                                                }
                                            } else {
                                                button {
                                                    class: "mark-drop",
                                                    "aria-label": "Remove this highlight",
                                                    onclick: move |_| {
                                                        viewer.write().arm(crate::app::Arming::Mark(key.clone()));
                                                    },
                                                    Icon { name: "close", stroke: faint.clone(), class: "rest" }
                                                    Icon { name: "close", stroke: danger.clone(), class: "hot" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            // Every highlight at once, which asks first. At
                            // the foot of the list, beside what it takes out.
                            button {
                                class: "markup-clear",
                                "data-item": "unmark-all",
                                onclick: move |_| viewer.write().ask_remove_all_markup(),
                                Icon { name: "trash", stroke: faint.clone(), class: "rest" }
                                Icon { name: "trash", stroke: danger.clone(), class: "hot" }
                                span { "Remove all highlights" }
                            }
                        }
                    }
                    if !attachments.is_empty() {
                        div { class: "attachments",
                            p { class: "marks-title", "Attached files" }
                            for (at, (name, page)) in attachments.into_iter().enumerate() {
                                button {
                                    key: "{at}",
                                    class: "mark-go attachment",
                                    title: "Save {name}…",
                                    onclick: move |_| viewer.write().save_attachment(at),
                                    Icon { name: "document", stroke: ink.clone() }
                                    span { class: "attachment-name", "{name}" }
                                    if let Some(page) = page {
                                        span { class: "attachment-page", "Page {page}" }
                                    }
                                    span { class: "attachment-save", "Save…" }
                                }
                            }
                        }
                    }
                    if headings.is_empty() && !marked_up {
                        p { class: "sidebar-empty", "This document has no table of contents." }
                    } else if headings.is_empty() {
                    } else {
                        // **An entry that leads nowhere is greyed out**, and
                        // every run of them starts with a sentence that says
                        // why, so a run met halfway down the list explains
                        // itself. An extract often keeps the contents of the
                        // whole it was cut from, and its entries for the rest
                        // point to nothing in the file.
                        // Each item is a heading's index and a flag. The
                        // flag is `true` for the "Not in this file:" line,
                        // which is a row of its own before a run's first
                        // entry.
                        for (at, note) in headings.iter().enumerate().flat_map(|(at, heading)| {
                            let run_starts = heading.page.is_none()
                                && (at == 0 || headings[at - 1].page.is_some());
                            run_starts.then_some((at, true)).into_iter().chain([(at, false)])
                        }) {
                            {
                                let heading = &headings[at];
                                let indent = 8.0 + heading.depth as f64 * 14.0;
                                let target = heading.page;
                                let current = current_heading == Some(at);
                                let title = heading.title.clone();
                                if note {
                                    rsx! {
                                        p {
                                            key: "n{at}",
                                            class: "outline-nowhere",
                                            style: "padding-left: {indent}px;",
                                            "Not in this file:"
                                        }
                                    }
                                } else if target.is_none() {
                                    // Not a button, since it does nothing. The
                                    // sentence under it shows while the
                                    // pointer is on it: see `.outline-tip`.
                                    rsx! {
                                        div {
                                            key: "{at}",
                                            class: "outline-item nowhere",
                                            style: "padding-left: {indent}px;",
                                            span { class: "outline-title", "{title}" }
                                            span {
                                                class: "outline-tip",
                                                style: "left: {indent}px; max-width: calc(100% - {indent}px - 8px);",
                                                "Grey entries lead to sections missing from this file."
                                            }
                                        }
                                    }
                                } else {
                                    rsx! {
                                        button {
                                            key: "{at}",
                                            class: if current { "outline-item current" } else { "outline-item" },
                                            "data-reveal": current.then_some("current"),
                                            style: "padding-left: {indent}px;",
                                            "data-page": "{target.unwrap_or(0)}",
                                            onclick: move |_| {
                                                viewer.write().go_to_heading(at);
                                            },
                                            span { class: "outline-words", "{title}" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            } else {
                div {
                    // Not `.pages`, which is the document's own container and
                    // is what the harness reads the scroll offset off. Two
                    // nodes answering one selector is a test that silently
                    // asks the wrong one.
                    class: "panel thumb-column",
                    "data-thumb-scroll": "{thumb_scroll}",
                    onwheel: move |event| {
                        let delta = -match event.delta() {
                            WheelDelta::Pixels(delta) => delta.y,
                            WheelDelta::Lines(delta) => delta.y * 60.0,
                            WheelDelta::Pages(delta) => delta.y * panel_height,
                        };
                        viewer.write().scroll_thumbs(delta);
                    },
                    div {
                        class: "thumbs",
                        style: "height: {column.total()}px;",
                        for (index, top, height, label) in rows {
                            Thumb {
                                // The page and the document — not the theme
                                // (see `opened` above), and not
                                // the size, for the reason the document's own
                                // pages leave it out: the widget redraws at a
                                // new size over the old texture (`ensure` in
                                // `page.rs`), where a re-key is a blank row
                                // and a fresh pdfium job on every pixel of a
                                // sidebar drag.
                                key: "{index}:{opened}",
                                chosen: chosen.clone(),
                                viewer,
                                index,
                                top: top - thumb_scroll,
                                left: PAD,
                                width: column.width,
                                height,
                                current: index + 1 == page,
                                label,
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Which heading the reader is under: the last one at or before this place
/// — a page, and how far down it (1.0 for anywhere on the page).
///
/// `picked` is the heading last clicked: of several at one height, it is
/// the one the reader asked for.
pub fn heading_for(
    headings: &[crate::render::Heading],
    page: usize,
    offset: f64,
    picked: Option<usize>,
) -> Option<usize> {
    // A heading just landed on sits exactly at the top of the window; the
    // allowance is for the rounding between there and here.
    let here = (page, offset + 0.01);
    let mut best: Option<(usize, (usize, f64))> = None;
    for (at, heading) in headings.iter().enumerate() {
        let Some(target) = heading.page else { continue };
        let target = (target, heading.offset);
        // The first of a tie: two columns put headings at one height, and
        // the one on the left is the one read first. An entry under the
        // first wins the tie, though: a "Part I" with no page of its own
        // leads to its first chapter, and the chapter is what is being read.
        let wins = match best {
            None => true,
            Some((first, best)) => {
                target > best
                    || target == best
                        && headings[first + 1..=at]
                            .iter()
                            .all(|below| below.depth > headings[first].depth)
            }
        };
        if target <= here && wins {
            best = Some((at, target));
        }
    }
    let (at, (page, offset)) = best?;
    match picked.and_then(|picked| Some((picked, headings.get(picked)?))) {
        Some((picked, heading)) if heading.page == Some(page) && heading.offset == offset => {
            Some(picked)
        }
        _ => Some(at),
    }
}

/// One thumbnail, in its place.
#[component]
fn Thumb(
    chosen: Chosen,
    mut viewer: Signal<Viewer>,
    index: usize,
    top: f64,
    left: f64,
    width: f64,
    height: f64,
    current: bool,
    label: String,
) -> Element {
    // The same write-once attribute the document's pages use, for the same
    // reason: a widget is handed to Blitz once and cannot be given new props,
    // so `use_hook` is what keeps a row that merely moved from building a
    // second one.
    let widget = use_hook(|| {
        let shell = dioxus_core::try_consume_context::<
            std::sync::Arc<dyn blitz_traits::shell::ShellProvider>,
        >();
        // `View::WHOLE`: a thumbnail is the page as the document has it,
        // not as the reader has turned or trimmed it: the column is a map of
        // the file, and a map that turns with the reader is one they have to
        // re-learn.
        CustomWidgetAttr::new(
            PageWidget::new(
                index,
                std::rc::Rc::new(std::cell::Cell::new(crate::layout::View::WHOLE)),
                chosen.clone(),
                shell,
            )
            .plain(),
        )
    });
    let number = index + 1;
    let class = if current { "thumb current" } else { "thumb" };

    rsx! {
        button {
            class,
            "data-thumb": "{number}",
            style: "position: absolute; top: {top}px; left: {left}px; width: {width}px;",
            onclick: move |_| viewer.write().go_to_page(number),
            // A right-click is the page's menu, opened on the press as the
            // document's own menu is.
            onmousedown: move |event| {
                if crate::app::asks_for_context(&event) {
                    let at = event.client_coordinates();
                    event.stop_propagation();
                    event.prevent_default();
                    viewer.write().open_pages_menu(number, (at.x, at.y));
                }
            },
            // The keys that open such a menu open it at the middle of the
            // thumbnail.
            onkeydown: move |event| {
                if crate::app::asks_for_menu(&event) {
                    event.stop_propagation();
                    let mut viewer = viewer.write();
                    let (above, panel) = (viewer.chrome() + TABS, viewer.thumb_panel());
                    let down = (top + height / 2.0).clamp(0.0, panel);
                    viewer.open_pages_menu(number, (left + width / 2.0, above + down));
                }
            },
            div {
                class: "thumb-picture",
                style: "width: {width}px; height: {height}px;",
                object {
                    "data": widget,
                    // A widget laid out at 0×0 is a blank window with nothing
                    // to say why, which is what `display: block` costs to
                    // avoid. See `page.rs`.
                    //
                    // **And `pointer-events: none`, without which a thumbnail
                    // could not be clicked.** A press does land on a widget —
                    // that is how a sweep over a page begins — but Blitz never
                    // turns one into a click, so the button around the picture
                    // would hear nothing and only the number under it would
                    // answer. Made transparent to the pointer,
                    // the press lands on `.thumb-picture` and the click
                    // reaches the button, which is the whole row.
                    style: "display: block; pointer-events: none; width: {width}px; height: {height}px;",
                }
            }
            span { class: "thumb-number", "{label}" }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sizes(pages: usize) -> Vec<Size> {
        (0..pages)
            .map(|_| Size {
                width: 612.0,
                height: 792.0,
            })
            .collect()
    }

    /// Several headings on one page are told apart by how far down it they
    /// are — and in two columns a tie goes to the one read first.
    #[test]
    fn a_heading_is_found_by_where_on_its_page_it_is() {
        let heading = |title: &str, page, offset| crate::render::Heading {
            title: title.into(),
            depth: 1,
            page: Some(page),
            offset,
            spot: None,
        };
        let headings = [
            heading("2.6", 3, 0.87),
            heading("2.7", 4, 0.067),
            heading("2.8", 4, 0.25),
            heading("2.11.2", 4, 0.067),
            heading("2.13", 4, 0.58),
        ];
        assert_eq!(heading_for(&headings, 4, 0.0, None), Some(0));
        assert_eq!(heading_for(&headings, 4, 0.067, None), Some(1));
        assert_eq!(heading_for(&headings, 4, 0.3, None), Some(2));
        assert_eq!(heading_for(&headings, 4, 1.0, None), Some(4));
        // The one clicked wins its tie, and only its tie.
        assert_eq!(heading_for(&headings, 4, 0.067, Some(3)), Some(3));
        assert_eq!(heading_for(&headings, 4, 0.3, Some(3)), Some(2));
    }

    /// An entry with no page of its own takes its first chapter's place, and
    /// the chapter, not the entry, is the one being read there.
    #[test]
    fn a_tie_with_an_entry_above_goes_to_the_entry_below() {
        let heading = |title: &str, depth, page| crate::render::Heading {
            title: title.into(),
            depth,
            page: Some(page),
            offset: 0.0,
            spot: None,
        };
        let headings = [
            heading("Part I", 0, 5),
            heading("Chapter 1", 1, 5),
            heading("Chapter 2", 1, 30),
        ];
        assert_eq!(heading_for(&headings, 10, 0.0, None), Some(1));
        assert_eq!(heading_for(&headings, 10, 0.0, Some(0)), Some(0));
        assert_eq!(heading_for(&headings, 30, 0.0, None), Some(2));
    }

    /// The band that is mounted holds every row in view and nothing far from
    /// it, which is the one property in this file worth asserting directly.
    #[test]
    fn the_mounted_band_covers_the_view_and_stops() {
        let column = Column::new(&sizes(400), 252.0);
        let height = 800.0;
        for scroll in [0.0, 1_000.0, 40_000.0, column.max_scroll(height)] {
            let mounted = column.mounted(scroll, height);
            assert!(!mounted.is_empty(), "nothing mounted at {scroll}");
            // Every row that is actually in view is in the band.
            for index in 0..column.pages() {
                let (top, picture) = column.row(index).expect("a row");
                let visible = top < scroll + height && top + picture > scroll;
                if visible {
                    assert!(
                        mounted.contains(&index),
                        "row {index} is in view at {scroll}"
                    );
                }
            }
            // And nothing more than a screen of overscan either side of it.
            let reach = height * (1.0 + OVERSCAN * 2.0) + 200.0;
            for &index in &mounted {
                let (top, picture) = column.row(index).expect("a row");
                assert!(
                    top + picture > scroll - reach && top < scroll + reach,
                    "row {index} is nowhere near the view at {scroll}",
                );
            }
            // Contiguous and in order, which is what makes it a band.
            assert!(mounted.windows(2).all(|pair| pair[1] == pair[0] + 1));
        }
    }

    /// A column of four hundred rows mounts a few tens of them, whatever the
    /// document is. This is the memory claim in the module comment, stated as
    /// a number.
    #[test]
    fn a_long_document_mounts_a_screenful() {
        let column = Column::new(&sizes(400), 252.0);
        let mounted = column.mounted(20_000.0, 800.0);
        assert!(mounted.len() < 20, "{} rows mounted", mounted.len());
    }

    /// The column follows the document only when it has to.
    #[test]
    fn revealing_a_row_already_in_view_does_nothing() {
        let column = Column::new(&sizes(50), 252.0);
        let height = 800.0;
        assert_eq!(column.reveal(0, 0.0, height), None);
        let far = column
            .reveal(40, 0.0, height)
            .expect("row 40 is not in view");
        assert!(far > 0.0 && far <= column.max_scroll(height));
        // And once it is there, it stays.
        assert_eq!(column.reveal(40, far, height), None);
    }

    /// A page with nothing in it does not take the column apart, which a
    /// document being awkward is entitled to try.
    #[test]
    fn a_page_of_no_size_still_gets_a_row() {
        let column = Column::new(
            &[Size {
                width: 0.0,
                height: 0.0,
            }],
            252.0,
        );
        let (_, height) = column.row(0).expect("a row");
        assert!(height > 0.0);
        assert!(column.total() > 0.0);
    }
}
