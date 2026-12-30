//! Reading aloud: the system's voice reads the document a sentence at a
//! time, from the selection or from where the reader asked, and the
//! sentence being read is painted as the selection is
//! (`Viewer::selected_areas`). See `crate::speech`.

use super::*;

/// The page, its text, and the sentences found in it.
pub(super) type Sentences = (usize, Rc<PageText>, Rc<Vec<crate::blocks::Sentence>>);

/// Where on a page to begin reading.
#[derive(Clone, Copy)]
enum From {
    /// At the sentence with this place among the page's.
    Sentence(usize),
    /// At this character, in the middle of its sentence or not.
    Character(usize),
    /// At the beginning of the sentence that holds this character.
    Around(usize),
}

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
        let (page, from) = match (here, self.selection) {
            (Some((page, on)), _) => {
                let (x, y) = self.layout.unplace_on(page - 1, on.0, on.1);
                let text = self.text_on(page);
                (page, From::Around(crate::select::caret_at(&text, x, y)))
            }
            (None, Some(sweep)) => {
                let (from, _) = sweep.span();
                (from.page, From::Character(self.character_at(from)))
            }
            (None, None) => (self.page(), From::Sentence(0)),
        };
        // The sentence being read is painted in the selection's place.
        self.clear_selection();
        self.speak_from(page, from);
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
        let Some(aloud) = (self.aloud.as_ref()).filter(|aloud| aloud.token == token) else {
            return;
        };
        match read {
            Ok(()) => {
                let (page, next) = (aloud.page, aloud.nth + 1);
                self.speak_from(page, From::Sentence(next));
            }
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

    /// The sentences of page `page`, in the order they are read in.
    ///
    /// ponytail: a page the text view has not read is taken apart on this
    /// thread, once a page, which takes some 30ms on a dense one. The thread
    /// that reads pages for the text view is the upgrade.
    fn sentences_on(&mut self, page: usize) -> Rc<Vec<crate::blocks::Sentence>> {
        let text = self.text_on(page);
        if text.is_empty() {
            return Rc::default();
        }
        if let Some((on, of, known)) = &self.sentences {
            if *on == page && Rc::ptr_eq(of, &text) {
                return Rc::clone(known);
            }
        }
        let read = self.page_apart(page - 1);
        let found = Rc::new(read.map(|read| read.sentences()).unwrap_or_default());
        self.sentences = Some((page, text, Rc::clone(&found)));
        found
    }

    /// Reads the sentence `from` names on page `page`, or the first one on a
    /// later page, and keeps it in sight. It looks at most [`SILENT_PAGES`]
    /// pages on for one, and stops if they have none.
    fn speak_from(&mut self, mut page: usize, mut from: From) {
        let starting = self.aloud.is_none();
        // The page the last sentence was on, and as many after it.
        let last = self.pages().min(page + SILENT_PAGES);
        while page <= last {
            let sentences = self.sentences_on(page);
            // The one that holds the character, or else the next one after it.
            // A click beside a line is after its last character.
            let holds = |at: usize| {
                let on = |at: usize| {
                    (sentences.iter())
                        .position(|one| (one.runs().iter()).any(|run| (run.0..run.1).contains(&at)))
                };
                on(at)
                    .or_else(|| on(at.checked_sub(1)?))
                    .or_else(|| {
                        let after = |one: &(usize, &crate::blocks::Sentence)| one.1.begins() >= at;
                        let later = sentences.iter().enumerate().filter(after);
                        later.min_by_key(|one| one.1.begins()).map(|one| one.0)
                    })
                    .unwrap_or(sentences.len())
            };
            let nth = match from {
                From::Sentence(nth) => nth,
                From::Around(at) | From::Character(at) => holds(at),
            };
            let Some(sentence) = sentences.get(nth) else {
                (page, from) = (page + 1, From::Sentence(0));
                continue;
            };
            let part = match from {
                From::Character(at) => sentence.from(at),
                _ => None,
            };
            let sentence = part.unwrap_or_else(|| sentence.clone());
            let (words, runs) = (sentence.words(), sentence.runs());
            let text = self.text_on(page);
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
                nth,
                runs: runs.clone(),
                token,
            });
            let band = move |viewer: &Self| {
                let (rect, _) = crate::select::extent(&text, *runs.first()?)?;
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
