//! The words of the pages, for a screen reader. A page is a picture to
//! Blitz, so each paragraph on it is also an empty box over the place where
//! it is printed, named by its words. The boxes are there only once a screen
//! reader has asked what is in the window ([`Event::ReadOut`]).

use super::*;

/// What a screen reader reads on one page.
#[derive(Clone)]
pub(super) struct PageWords {
    /// The text and the view this was made from, which say when to make it
    /// again.
    text: Rc<PageText>,
    view: crate::layout::View,
    label: String,
    /// Where each paragraph is, as fractions of the page's box, and its
    /// words.
    paragraphs: Rc<Vec<([f32; 4], String)>>,
}

/// The same words are the same value, so a page that only moves does not
/// render them again.
impl PartialEq for PageWords {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.paragraphs, &other.paragraphs) && self.label == other.label
    }
}

impl Viewer {
    /// The pages that are in the window, or near enough to it to be drawn
    /// ahead. For a screen reader the next one is there too, though it is not
    /// drawn: where a page's words end far above its foot, there would be
    /// nothing after them to go on to.
    pub(super) fn mounted(&self) -> Vec<usize> {
        let mut mounted = self.layout.mounted(self.scroll_top);
        let after = mounted.last().map_or(0, |last| last + 1);
        if self.read_out && after < self.layout.pages() {
            let next = self.layout.row_of(after).into_iter();
            mounted.extend(next.filter(|&index| self.layout.box_of(index).is_some()));
        }
        mounted
    }

    /// Whether a mounted page is only there for its words.
    pub(super) fn is_ahead(&self, index: usize) -> bool {
        self.read_out && !self.layout.mounted(self.scroll_top).contains(&index)
    }

    /// What a screen reader reads on page `page`: nothing until one has
    /// asked, or until the page's text has been read.
    pub(super) fn words_on(&self, page: usize) -> Option<PageWords> {
        if !self.read_out {
            return None;
        }
        let Some(text) = self.text_known(page) else {
            // It may have been read and let go of since, as the reader went
            // on through the document.
            self.ask_text(page);
            return None;
        };
        let view = crate::layout::View {
            rotation: self.layout.rotation,
            crop: self.layout.crop,
        };
        let label = self.label(page);
        let mut held = self.words.borrow_mut();
        if let Some(words) = held.get(&page) {
            if Rc::ptr_eq(&words.text, &text) && words.view == view && words.label == label {
                return Some(words.clone());
            }
        }
        let mut paragraphs: Vec<_> = crate::select::paragraphs(&text)
            .into_iter()
            .filter_map(|(from, to)| {
                let words = crate::select::quote_on_one_line(&text, from, to);
                let (rect, _) = crate::select::extent(&text, (from, to))?;
                let place = self.layout.shown_fractions(page - 1, rect);
                (!words.is_empty()).then_some((place, words))
            })
            .collect();
        if paragraphs.is_empty() {
            let said = "This page has no text. It may be a scan.";
            paragraphs.push(([0.0, 0.0, 1.0, 1.0], said.into()));
        }
        let words = PageWords {
            text,
            view,
            label,
            paragraphs: Rc::new(paragraphs),
        };
        // Only the pages that are mounted keep theirs.
        let mounted = self.mounted();
        held.retain(|page, _| mounted.contains(&(page - 1)));
        held.insert(page, words.clone());
        Some(words)
    }

    /// Scroll to what a screen reader is on, unless it is in sight already.
    pub fn show_band(&mut self, page: usize, band: Rect) {
        self.show_on(page, |_| Some(band), 1.0, REVEAL);
    }
}

/// The boxes. The page's number is a heading, so that a screen reader's own
/// command for the next heading goes from page to page.
#[component]
pub(super) fn PageSays(words: PageWords) -> Element {
    rsx! {
        div {
            class: "says",
            role: "heading",
            "aria-level": "1",
            "aria-label": "Page {words.label}",
            style: "top: 0; left: 0; width: 100%; height: 1px;",
        }
        for (at, ([left, top, right, bottom], said)) in words.paragraphs.iter().enumerate() {
            div {
                key: "{at}",
                class: "says",
                role: "text",
                "aria-label": "{said}",
                style: "left: {left * 100.0}%; top: {top * 100.0}%; width: {(right - left) * 100.0}%; height: {(bottom - top) * 100.0}%;",
            }
        }
    }
}

/// The page that an element is on and its place in the page's box, for one
/// that a screen reader wants in sight. The pages are scrolled by the
/// Viewer and not by Blitz, so Blitz cannot do it.
pub fn place_on_page(
    doc: &blitz_dom::BaseDocument,
    element: blitz_dom::NodeId,
) -> Option<(usize, Rect)> {
    let mut at = Some(element);
    let (node, page) = loop {
        let node = doc.get_node(at?)?;
        let attr = |name| node.attr(blitz_dom::LocalName::from(name));
        // The sidebar's rows name a page too.
        if attr("class") == Some("page") {
            break (node.id, attr("data-page")?.parse().ok()?);
        }
        at = node.parent;
    };
    let (outer, inner) = (
        doc.get_client_bounding_rect(node)?,
        doc.get_client_bounding_rect(element)?,
    );
    Some((
        page,
        Rect {
            left: inner.x - outer.x,
            top: inner.y - outer.y,
            width: inner.width,
            height: inner.height,
        },
    ))
}
