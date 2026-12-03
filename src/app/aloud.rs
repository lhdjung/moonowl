//! Reading aloud: the system's voice reads the document a sentence at a
//! time, from the selection or from where the reader asked, and the
//! sentence being read is painted as the selection is
//! (`Viewer::selected_areas`). See `crate::speech`.

use super::*;

impl Viewer {
    /// "Read aloud" in the Document menu, from the selection or from the
    /// top of the page in view, and "Read aloud from here" on a page's
    /// right-click, from the start of the sentence clicked. Chosen again while the voice is
    /// reading, it stops.
    pub fn read_aloud(&mut self, here: Option<(usize, (f64, f64))>) {
        self.close_menu();
        if self.stop_reading_aloud() || self.empty() {
            return;
        }
        let (page, index) = match (here, self.selection) {
            (Some((page, on)), _) => {
                let (x, y) = self.layout.unplace_on(page - 1, on.0, on.1);
                let text = self.text_on(page);
                let caret = crate::select::caret_at(&text, x, y);
                (page, crate::select::sentence_around(&text, caret).0)
            }
            (None, Some(sweep)) => {
                let (from, _) = sweep.span();
                (from.page, from.index)
            }
            (None, None) => (self.page(), 0),
        };
        // The sentence being read is painted in the selection's place.
        self.clear_selection();
        self.speak_from(page, index);
    }

    /// Stops the voice. `false` when it was not reading.
    pub fn stop_reading_aloud(&mut self) -> bool {
        if self.aloud.take().is_none() {
            return false;
        }
        let _ = self.voice.say(None, 0);
        true
    }

    /// The voice has read the sentence with this token: on to the next.
    /// If it failed to read it, it stops, since it would fail on every
    /// sentence after it as quickly, and says why.
    pub fn spoken(&mut self, token: u64, read: Result<(), String>) {
        let Some(aloud) = self.aloud.filter(|aloud| aloud.token == token) else {
            return;
        };
        match read {
            Ok(()) => self.speak_from(aloud.page, aloud.to),
            Err(why) if !why.is_empty() => {
                self.stop_reading_aloud();
                self.notice = why;
            }
            Err(_) => {
                self.stop_reading_aloud();
                // speech-dispatcher says the same when another program, such as
                // a screen reader, interrupts the sentence.
                let or = match cfg!(any(target_os = "macos", target_os = "windows")) {
                    true => "",
                    false => ", or another program interrupted it",
                };
                self.notice = format!(
                    "Reading aloud stopped, because {} could not read the sentence{or}.",
                    crate::speech::VOICE
                );
            }
        }
    }

    /// Reads the first sentence that begins at character `index` of page
    /// `page` or after it, on that page or a later one, and keeps it in
    /// sight. It looks at most [`SILENT_PAGES`] pages on for one, and stops
    /// if they have none.
    ///
    /// ponytail: those pages are read on this thread, which a long scan
    /// makes wait a moment. A thread is the upgrade if the window ever
    /// shows it.
    fn speak_from(&mut self, mut page: usize, mut index: usize) {
        let starting = self.aloud.is_none();
        // The page the last sentence was on, and as many after it.
        let last = self.pages().min(page + SILENT_PAGES);
        while page <= last {
            let text = self.text_on(page);
            let Some((from, to)) = crate::speech::sentence_from(&text, index) else {
                (page, index) = (page + 1, 0);
                continue;
            };
            let words = crate::select::quote_on_one_line(&text, from, to);
            // A token is never given twice, so that a voice still answering
            // for a reading that was stopped is not taken for this one.
            static TOKENS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
            let token = TOKENS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if let Err(said) = self.voice.say(Some(words), token) {
                self.aloud = None;
                self.notice = said;
                return;
            }
            self.aloud = Some(Aloud {
                page,
                from,
                to,
                token,
            });
            let band = move |viewer: &Self| {
                let (rect, _) = crate::select::extent(&text, (from, to))?;
                Some(viewer.layout.place_on(page - 1, rect))
            };
            self.show_on(page, band, 0.9, REVEAL);
            return;
        }
        self.stop_reading_aloud();
        self.notice = if starting {
            "There is no text here to read aloud; the pages may be scans."
        } else if page <= self.pages() {
            "Reading aloud stopped, because the pages that follow have no text."
        } else {
            "Read aloud to the end of the document."
        }
        .into();
    }
}

/// How many pages reading aloud looks through for the next sentence.
const SILENT_PAGES: usize = 20;
