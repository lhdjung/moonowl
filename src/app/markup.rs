//! The Viewer's marks: highlights and their comments, the highlight colours,
//! and undoing a write to the document.

use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

/// How many replies a write on its thread took out, for the notice when it
/// lands.
type Replies = std::sync::Arc<AtomicUsize>;

/// What a mark in the file looked like: its lines, its style and its
/// colour. See [`Viewer::mark_seen`].
pub(super) type MarkSeen = (Vec<Rect>, crate::markup::Style, String);

/// The smallest box, in points on each side, that is an area rather than a
/// click.
const AREA_LEAST: f64 = 6.0;

impl Viewer {
    /* ------------------------------------------------------------- markup */

    /// Read the document's own markup, ask the disk where a new mark could
    /// go, and bring the journal into line with both. Called at open and
    /// after every reload.
    /// **Read on a thread**, as a write's reopen reads it: a probe file
    /// written beside the document and the words under every mark, which on
    /// a syncing volume would stall the window at every ⌘O. The marks of the
    /// document before are gone at once; a write waits for the answer (see
    /// [`Viewer::busy`]), which [`Viewer::markup_landed`] takes up.
    pub(super) fn read_markup(&mut self) {
        self.markup.clear();
        self.attached.clear();
        self.quotes.clear();
        self.columns.clear();
        let landing = Landing::new();
        self.markup_reading = Some(landing.clone());
        let (document, post) = (self.document.clone(), self.post.clone());
        let working = crate::stats::Writing::begin();
        std::thread::spawn(move || {
            let _working = working;
            landing.land(
                MarkupRead::caught(&*document, None),
                &post,
                Event::MarkupRead,
            );
        });
    }

    /// The read [`Viewer::read_markup`] started, if it is the latest and has
    /// landed: one for a document since put down landed in a slot nobody
    /// holds any more.
    pub fn markup_landed(&mut self) {
        let Some(read) = self.markup_reading.as_ref().and_then(Landing::take) else {
            return;
        };
        self.take_markup(read);
        // A comment finished while the highlights were being read waited
        // for them.
        if std::mem::take(&mut self.comment_owed) {
            self.save_comment();
        }
        self.write_owed_fields();
    }

    pub(super) fn take_markup(&mut self, read: MarkupRead) {
        // A reload's read is newer than one still on its way.
        self.markup_reading = None;
        // The walk that read these loaded every page, so every heading can
        // now be placed on its own.
        self.place_headings();
        self.markup = read.marks;
        self.attached = read.files;
        // The panel may have listed the marks before the read landed, and a
        // journal that comes back the same does not say the list is stale.
        *self.mark_rows.borrow_mut() = None;
        self.quotes = read.quotes;
        self.columns = read.columns;
        self.standing = read.standing;
        // Said once, on the reload that lost them: they are no longer drawn,
        // and the sidebar is where they wait.
        let lost = self.sync_journal();
        if lost > 0 {
            self.notice = match lost {
                1 => "This version of the document lost a highlight. The sidebar can put it back.".into(),
                n => format!("This version of the document lost {n} highlights. The sidebar can put them back."),
            };
        }
        // The first comment makes room for itself, and the last gives it back.
        // Before the window has a size, its first resize does this.
        if self.window_width > 0.0 {
            self.resize(self.window_width, self.layout.viewport.height);
        }
    }

    /// The journal, rebuilt from what the file says.
    ///
    /// **This is where a recompile is survived**, and the one job the journal
    /// has that a document cannot do for itself: a paper rebuilt by LaTeX is a
    /// new file and every annotation went with it, but the words are usually
    /// still there. So each mark is written down with the passage it covers,
    /// and [`Viewer::restore_markup`] looks the quotes up again.
    ///
    /// The rule is **everything is thrown away and rebuilt from the file**,
    /// and what survives is only what the file cannot carry: a mark beside a
    /// document that could not be written, and a mark a rebuild lost.
    ///
    /// A mark is the same mark when its colour and its words are the same —
    /// not its page and not its index, because a rebuild moves a passage
    /// (which is the case this exists for) and an index shifts whenever an
    /// earlier annotation is added or taken away. **Each mark in the file
    /// answers for one entry**: last time's readings of the file go first,
    /// then marks a rebuild lost, which a mark made again on the passage
    /// replaces. A mark that was never in the file is another mark, and
    /// stays, whatever its words: [`Viewer::restore_markup`] takes out the
    /// ones it puts back.
    ///
    /// The quotes are read once, with the marks: the folded copy compares,
    /// the plain one is written. Answers how many marks this reading lost.
    pub(super) fn sync_journal(&mut self) -> usize {
        // A drawing is not journalled: its strokes are only in the file, so
        // a rebuild that takes it leaves nothing to put back.
        let inside: Vec<(String, String, crate::markup::Mark)> = self
            .markup
            .iter()
            .zip(&self.quotes)
            .filter(|(mark, _)| mark.style != crate::markup::Style::Ink)
            .map(|(mark, quote)| (mark.color.to_lowercase(), quote.clone(), mark.clone()))
            .collect();
        let mut next = Vec::new();
        let mut lost_now = 0;
        let journal = self.store.journal();
        let mut free = vec![true; inside.len()];
        let mut known = vec![false; journal.len()];
        for from_file in [true, false] {
            for (at, held) in journal.iter().enumerate() {
                if held.annotation_id.is_some() != from_file || !(from_file || held.lost) {
                    continue;
                }
                let slot = inside
                    .iter()
                    .zip(&free)
                    .position(|((colour, quote, _), free)| {
                        *free
                            && *colour == held.color.to_lowercase()
                            && folded(quote) == folded(&held.quote)
                    });
                if let Some(slot) = slot {
                    free[slot] = false;
                    known[at] = true;
                }
            }
        }
        // Whether any passage the file carried a mark on last time still
        // carries one, in any colour, since the journal knows a mark by its
        // colour and a recolour changes it. A
        // rebuild takes them all, even when the new file brings highlights
        // of its own.
        let any_kept = (self.store.journal().iter()).any(|held| {
            held.annotation_id.is_some()
                && (inside.iter()).any(|(_, quote, _)| folded(quote) == folded(&held.quote))
        });
        for (held, known) in journal.iter().zip(known) {
            if known {
                // In the file, so the file's own entry below is the one to
                // keep — this copy is last time's reading of it.
                continue;
            }
            // Was in the file and is not, while others the file carried are
            // still there: taken off in another app, not lost to a rebuild.
            // ponytail: the last one taken off elsewhere still reads as a
            // rebuild; a file id across rebuilds would tell them apart.
            if held.annotation_id.is_some() && any_kept {
                continue;
            }
            // Not in the file. Either it never was, or it went with a
            // rebuild, and **`annotation_id` is what says so**: `None` is the
            // app's own mark for a highlight the document is not carrying,
            // and it is what the panel reads to know which rows to list and
            // which passages it can offer to put back.
            let mut lost = held.clone();
            if lost.annotation_id.take().is_some() {
                lost.lost = true;
                lost_now += 1;
                // Its id names its place in the file, which a mark in the new
                // file may now have, and the library keeps one entry per id.
                let now = (std::time::SystemTime::now())
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default();
                lost.id = format!("{}-lost-{:x}-{lost_now}", lost.id, now.as_nanos());
            }
            next.push(lost);
        }
        for (_, quote, mark) in &inside {
            let height = self.document.size_of(mark.page.saturating_sub(1)).height;
            next.push(crate::store::Store::markup_entry(
                mark.page,
                crate::markup::flat(&mark.quads, height),
                &mark.color,
                quote,
                &mark.note,
                mark.style,
                Some(format!("{}:{}", mark.page, mark.index)),
            ));
        }
        self.store.set_journal(next);
        lost_now
    }

    /// The marks the journal is holding that are not in the document: the
    /// ones a rebuild lost, and the ones a document that cannot be written
    /// never took.
    pub fn markup_adrift(&self) -> Vec<&crate::library::Highlight> {
        self.store
            .journal()
            .iter()
            .filter(|held| held.annotation_id.is_none())
            .collect()
    }

    /// How many of those could be put back, which is what the offer says.
    pub fn restorable(&self) -> usize {
        if !self.standing.into_file {
            return 0;
        }
        self.markup_adrift()
            .iter()
            .filter(|held| can_be_found(held))
            .count()
    }

    /// Look the lost passages up again and write back the ones still there.
    ///
    /// **A guess, and never a thing that happens on its own** — a button,
    /// because this reader does not write to somebody's file without being
    /// asked.
    ///
    /// The lookup starts on the page the passage used to be on and works
    /// outwards. What it does not find is left in the journal and counted out
    /// loud: a passage that was rewritten is not a passage that moved.
    pub fn restore_markup(&mut self) {
        let wanted: Vec<crate::library::Highlight> = self
            .markup_adrift()
            .into_iter()
            .filter(|held| can_be_found(held))
            .cloned()
            .collect();
        if wanted.is_empty() || !self.standing.into_file || self.busy() {
            return;
        }
        // Looked up on the thread, off the document as it is on disk: a
        // passage that was rewritten is a read of every page's text, which
        // is the stall `Viewer::write_step` exists to keep out of the window. The
        // journal is left as it is until the write lands, and then the
        // passages back in the file are taken out of it; one that was not
        // found stays adrift.
        let password = self.document.password().map(str::to_string);
        let author = self.author();
        let counted = Arc::new(Mutex::new((0usize, 0usize, Vec::<String>::new())));
        let counting = Arc::clone(&counted);
        self.write_step_on(
            None,
            self.store.journal().to_vec(),
            Paging::Same,
            move |path| {
                let document = crate::render::open_with(path, password.as_deref())
                    .map_err(|e| e.to_string())?;
                let (mut found, mut back) = (Vec::new(), Vec::new());
                let mut lost = 0;
                for held in &wanted {
                    // A box is put back where it was drawn, since it marks a
                    // place on the page and not words. Over a scan there are
                    // no words to look for.
                    let page = held.page as usize;
                    let place = if held.style == crate::markup::Style::Area {
                        (1..=document.pages()).contains(&page).then(|| {
                            let height = document.size_of(page - 1).height;
                            (page, crate::markup::unflat(&held.quads, height))
                        })
                    } else {
                        crate::search::find_quote(
                            document.pages(),
                            |index| document.text_of(index),
                            page,
                            &held.quote,
                        )
                    };
                    match place {
                        Some((page, quads)) => {
                            found.push((
                                page,
                                quads,
                                held.color.clone(),
                                held.note.clone(),
                                held.style,
                            ));
                            back.push(held.id.clone());
                        }
                        None => lost += 1,
                    }
                }
                drop(document);
                if found.is_empty() {
                    return Err(format!(
                        "{} could not be found in this document.",
                        said_of(lost, "highlight", "highlights"),
                    ));
                }
                // One save for every passage, whatever its colour: a save
                // per colour that failed part of the way left the file
                // changed with no step to undo it.
                crate::markup::add_each(path, &found, &author)?;
                *counting.lock().unwrap_or_else(|e| e.into_inner()) = (found.len(), lost, back);
                Ok(())
            },
            move |viewer, written| {
                let (wrote, lost, back) =
                    std::mem::take(&mut *counted.lock().unwrap_or_else(|e| e.into_inner()));
                if written.is_ok() && !back.is_empty() {
                    // The reading of the file has already added the marks
                    // put back, and one that lands on its old page at its
                    // old index has its old id: only the journal's own
                    // entries are taken out.
                    let kept = (viewer.store.journal().iter())
                        .filter(|held| held.annotation_id.is_some() || !back.contains(&held.id))
                        .cloned()
                        .collect();
                    viewer.store.set_journal(kept);
                }
                viewer.notice = match written {
                    Err(refused) => refused,
                    Ok(()) if lost == 0 => {
                        format!("{} restored.", said_of(wrote, "highlight", "highlights"))
                    }
                    Ok(()) => format!(
                        "{} restored. {} could not be found in this document.",
                        said_of(wrote, "highlight", "highlights"),
                        said_of(lost, "highlight", "highlights"),
                    ),
                };
            },
        );
    }

    /// Every mark the panel lists: the document's own first, in reading
    /// order, then whatever the journal is holding.
    ///
    /// One list, because to a reader they are one thing. They are told apart
    /// by a word on the row rather than by a section of their own.
    /// Whether [`Self::markup_rows`] has any, without making them.
    pub fn has_highlights(&self) -> bool {
        !self.markup.is_empty()
            || (self.store.journal().iter()).any(|held| held.annotation_id.is_none())
    }

    pub fn markup_rows(&self) -> Vec<MarkRow> {
        // Built once per reading of the document and of the journal, because
        // the panel asks on every scroll frame.
        let (edition, journal) = (self.edition, self.store.journal_rev());
        if let Some((for_edition, for_journal, rows)) = self.mark_rows.borrow().as_ref() {
            if *for_edition == edition && *for_journal == journal {
                return rows.clone();
            }
        }
        let rows = self.build_markup_rows();
        *self.mark_rows.borrow_mut() = Some((edition, journal, rows.clone()));
        rows
    }

    fn build_markup_rows(&self) -> Vec<MarkRow> {
        let mut inside: Vec<_> = self.markup.iter().zip(&self.quotes).collect();
        inside.sort_by(|(a, _), (b, _)| {
            (a.page, a.begins())
                .partial_cmp(&(b.page, b.begins()))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let mut rows: Vec<MarkRow> = inside
            .into_iter()
            .map(|(mark, quote)| MarkRow {
                page: mark.page,
                color: mark.color.clone(),
                quote: quote.clone(),
                note: mark.note.clone(),
                made: mark.made,
                style: mark.style,
                key: MarkKey::InFile(mark.page, mark.index),
            })
            .collect();
        // Only the ones the file is not already showing: the journal mirrors
        // every mark in the document as well, so that a rebuild has the
        // quotes to look up — see [`Viewer::sync_journal`] — and listing both
        // copies would list every mark twice.
        rows.extend(self.markup_adrift().into_iter().map(|held| {
            MarkRow {
                page: held.page as usize,
                color: held.color.clone(),
                quote: held.quote.clone(),
                note: held.note.clone(),
                // The journal keeps seconds since 1970, and nothing for a
                // highlight written before it kept them.
                made: (held.at > 0)
                    .then(|| chrono::DateTime::from_timestamp(held.at, 0))
                    .flatten()
                    .map(|at| crate::markup::PdfDate {
                        at: at.with_timezone(&chrono::Local).fixed_offset(),
                        zoned: true,
                        timed: true,
                    }),
                style: held.style,
                key: MarkKey::Beside(held.id.clone()),
            }
        }));
        rows
    }

    /// "Highlights" under Export: asks where the list of highlights goes.
    /// The name typed decides the format; see [`HighlightFormat::of`].
    pub fn export_highlights(&mut self) {
        self.close_menu();
        // While the highlights are read from the file, or a write changes
        // them, the rows are not yet the document's.
        if self.busy() {
            return;
        }
        if self.refuses_job(Reads::Nothing) {
            return;
        }
        let suggested = crate::arrange::beside(self.document.path(), "highlights");
        let suggested = std::path::Path::new(&suggested).with_extension("md");
        self.choose.ask(
            Choosing::ExportHighlights,
            Some(suggested.to_string_lossy().into_owned()),
        );
    }

    /// The highlights written to `to`, and the notes other programs left,
    /// which are read from every page on the thread that writes them. See
    /// [`highlights_as`].
    pub(super) fn write_highlights(&mut self, to: String) {
        // The document may have been reloaded while the reader chose where
        // the list goes.
        if self.busy() {
            return;
        }
        let format = HighlightFormat::of(&to);
        let rows: Vec<(MarkRow, String)> = (self.markup_rows().into_iter())
            .map(|row| {
                let label = self.label(row.page);
                (row, label)
            })
            .collect();
        let file = crate::store::file_name(self.document.path());
        let title = Some(self.store.title())
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| file.clone());
        let labels: Vec<String> = (1..=self.document.pages())
            .map(|page| self.label(page))
            .collect();
        let document = self.document.clone();
        self.on_thread(
            {
                let to = to.clone();
                move || {
                    // Only notes of their own with words in them: a
                    // highlight's comment is in its row, and a text box says
                    // its words on the page.
                    let notes: Vec<(crate::render::Note, usize, String)> = (0..document.pages())
                        .flat_map(|index| {
                            let label = labels.get(index).cloned().unwrap_or_default();
                            (document.notes_of(index).into_iter())
                                .filter(|note| !note.marked && !note.boxed && !note.text.is_empty())
                                .map(move |note| (note, index + 1, label.clone()))
                        })
                        .collect();
                    if rows.is_empty() && notes.is_empty() {
                        return Err("This document has no highlights or notes to export.".into());
                    }
                    let written = highlights_as(format, &title, &file, &rows, &notes);
                    crate::atomic_write(std::path::Path::new(&to), written.as_bytes())
                        .map(|()| (rows.len(), notes.len()))
                }
            },
            move |viewer, wrote| match wrote {
                Ok((highlights, notes)) => {
                    let name = crate::store::file_name(&to);
                    let count = |n: usize, one: &str, many: &str| match n {
                        1 => format!("1 {one}"),
                        n => format!("{n} {many}"),
                    };
                    let what = match (highlights, notes) {
                        (_, 0) => count(highlights, "highlight", "highlights"),
                        (0, _) => count(notes, "note", "notes"),
                        _ => format!(
                            "{} and {}",
                            count(highlights, "highlight", "highlights"),
                            count(notes, "note", "notes")
                        ),
                    };
                    viewer.notice = format!("Exported {what} to {name}.");
                }
                Err(said) => viewer.notice = said,
            },
        );
    }

    /// Put the colour popover up over the selection, or say why not.
    ///
    /// Answers whether it opened, so that the gesture that opens it by
    /// itself — letting go of a sweep — can stay silent while the key says
    /// something.
    pub fn open_markup(&mut self) -> bool {
        // Where the sweep *ends*, which is where the reader's pointer is: the
        // last rectangle of the range, not the first. That is on the last page
        // the sweep has words on, since a sweep can end at the very start of
        // the next page.
        let target = |viewer: &Self| {
            let sweep = viewer.selection.filter(|sweep| !sweep.is_empty())?;
            sweep
                .pages()
                .rev()
                .find_map(|page| Some((page, viewer.selected_areas(page).last().copied()?)))
        };
        if target(self).is_none() {
            return false;
        }
        // Words typed into a comment or a note are written before the
        // popover takes the field's place. While a write is under way they
        // are owed, and the field stays. A comment written onto the
        // selection as a new mark takes the selection with it, and then
        // there is nothing to put the popover over.
        if !self.save_comment() {
            return false;
        }
        let Some((page, area)) = target(self) else {
            return false;
        };
        self.menu = None;
        self.mark_open = None;
        self.close_comment();
        self.area = None;
        self.markup_at = Some((page, area));
        self.markup_styles = false;
        true
    }

    /* ------------------------------------------------------------ comments */

    /// "Comment" in either popover: the field comes up in it, holding the
    /// mark's comment if it has one. A comment is the mark's `/Contents`, so
    /// it goes where marks go into the file, and nowhere else.
    pub fn begin_comment(&mut self) {
        // Until the highlights are read, the reader does not know whether a
        // comment can be written into this document.
        if self.markup_reading.is_some() {
            self.notice = "Still reading this document. Try again in a moment.".into();
            return;
        }
        if !self.standing.into_file {
            self.notice = format!(
                "{}, so a comment cannot be written into it.",
                self.standing.refused
            );
            return;
        }
        let had = match &self.mark_open {
            Some((_, _, MarkKey::InFile(page, index), _)) => self.note_of(*page, *index),
            Some((_, _, MarkKey::Beside(_), _)) => {
                self.notice =
                    "This highlight is only in Moonowl, not in the document, so it cannot take a comment.".into();
                return;
            }
            None => String::new(),
        };
        self.pinning = None;
        self.commenting = Some(had);
    }

    /* -------------------------------------------------------- sticky notes */

    /// "Add a note here…" on a page's right-click: the comment card comes up
    /// where the click was, and Done pins a sticky note there. `on` is in
    /// the page's box, as the right-click gives it.
    pub fn add_note_at(&mut self, page: usize, on: (f64, f64)) {
        self.close_menu();
        if !self.may_pin() || !self.save_comment() {
            return;
        }
        let (x, y) = self.layout.unplace_on(page.saturating_sub(1), on.0, on.1);
        // The icon's top left on the page, chosen so that its top left as
        // the page is turned on screen is where the click was.
        let side = crate::markup::NOTE_SIDE;
        let at = match self.layout.rotation {
            90 => (x, y - side),
            180 => (x - side, y - side),
            270 => (x - side, y),
            _ => (x, y),
        };
        self.note_open = None;
        self.markup_at = None;
        self.mark_open = None;
        self.pinning = Some(Pinning::New { page, at });
        self.commenting = Some(String::new());
    }

    /// Edit on a sticky note's card: its words, in the same card.
    pub fn edit_pinned(&mut self, page: usize, note: crate::render::Note) {
        if !self.may_pin() || !self.save_comment() {
            return;
        }
        self.note_open = None;
        self.commenting = Some(note.text.clone());
        self.pinning = Some(Pinning::Kept { page, note });
    }

    /// Remove on a sticky note's card. ⌘Z puts it back.
    pub fn remove_pinned(&mut self, page: usize, note: &crate::render::Note) {
        self.note_open = None;
        let kept = Pinning::Kept {
            page,
            note: note.clone(),
        };
        self.write_pinned(kept, String::new(), false);
    }

    /// Puts the comment field away, and with it the words a write refused
    /// for good, which belong to that field alone. Left behind, they would
    /// keep the same words typed into another field from being written.
    /// The sticky note the field was for goes too: if it stayed, the next
    /// comment on a highlight would be written as that note.
    pub(super) fn close_comment(&mut self) {
        self.commenting = None;
        self.refused_comment = None;
        self.pinning = None;
    }

    /// Says what was taken out along with a mark or a note, and the chord
    /// that puts it back.
    pub(super) fn say_also_removed(&mut self, said: &str) {
        let undo = self.chord_for(Action::Undo);
        self.notice = if undo.is_empty() {
            said.into()
        } else {
            format!("{said}\nPress {undo} to undo.")
        };
    }

    /// Whether a sticky note can be written into this document, said when
    /// it cannot.
    fn may_pin(&mut self) -> bool {
        if self.markup_reading.is_some() {
            self.notice = "Still reading this document. Try again in a moment.".into();
            return false;
        }
        if !self.standing.into_file {
            self.notice = format!(
                "{}, so a note cannot be written into it.",
                self.standing.refused
            );
            return false;
        }
        true
    }

    /// The sticky note being written on page `page`, if there is one: where
    /// its icon is in the page's box, and its words.
    ///
    /// The last is whether the card is a picture's, whose words are its
    /// description: the card is then put under the point the picture goes
    /// at. See [`Viewer::add_picture_at`].
    pub fn pinning_on(&self, page: usize) -> Option<(Rect, String, bool)> {
        let draft = self.commenting.clone()?;
        let pinning = self.pinning.as_ref()?;
        let rect = match pinning {
            Pinning::New { page: on, at } if *on == page => Rect {
                left: at.0,
                top: at.1,
                width: crate::markup::NOTE_SIDE,
                height: crate::markup::NOTE_SIDE,
            },
            Pinning::Kept { page: on, note } if *on == page => note.rect,
            Pinning::Picture { page: on, at, .. } if *on == page => Rect {
                left: at.0,
                top: at.1,
                width: 0.0,
                height: 0.0,
            },
            _ => return None,
        };
        let picture = matches!(pinning, Pinning::Picture { .. });
        Some((self.layout.place_on(page - 1, rect), draft, picture))
    }

    /// "Add a picture here…" on a page's right-click: asks which picture.
    /// Its top left goes where the click was. See [`Viewer::describe_picture`].
    pub fn add_picture_at(&mut self, page: usize, on: (f64, f64)) {
        self.close_menu();
        if self.markup_reading.is_some() {
            self.notice = "Still reading this document. Try again in a moment.".into();
            return;
        }
        if !self.standing.into_file {
            self.notice = format!(
                "{}, so a picture cannot be put on it.",
                self.standing.refused
            );
            return;
        }
        let on = self.back_to_pages_at(page, on);
        let at = self.layout.unplace_on(page.saturating_sub(1), on.0, on.1);
        let stamp = self.document.stamp();
        self.choose
            .ask(Choosing::PlacePicture(page, at, stamp), None);
    }

    /// The picture for "Add a picture here…" has been chosen: the card
    /// asks for a description of it, which a screen reader reads out in its
    /// place, and Place puts it on the page.
    pub fn describe_picture(&mut self, page: usize, at: (f64, f64), file: String) {
        // `save_comment` has said why the other card stays.
        if !self.save_comment() {
            self.notice
                .push_str(" The picture was not placed; add it again then.");
            return;
        }
        self.note_open = None;
        self.markup_at = None;
        self.mark_open = None;
        self.pinning = Some(Pinning::Picture { page, at, file });
        self.commenting = Some(String::new());
    }

    /// Escape in the card, or the document or its window going: a picture
    /// chosen and not yet placed is not placed. Answers whether there was
    /// one.
    pub(super) fn drop_picture(&mut self) -> bool {
        if !matches!(self.pinning, Some(Pinning::Picture { .. })) {
            return false;
        }
        self.close_comment();
        true
    }

    /// A sticky note written into the document: a new one with `text`, or a
    /// kept one changed to say it, or taken out when `text` is empty. Words
    /// whose write is refused are put back into the card, or said in the
    /// notice if another card is open by then. With `emptied`,
    /// the reader took its words out rather than choosing Remove, and is
    /// told that the note went with them.
    fn write_pinned(&mut self, pinning: Pinning, text: String, emptied: bool) {
        if self.busy() {
            self.notice = "Still writing to this document. Try again in a moment.".into();
            return;
        }
        // A picture is chosen in a file dialog, and a reload while it is
        // open can take the page away.
        if let Pinning::Picture { page, .. } = &pinning {
            if *page == 0 || *page > self.document.pages() {
                self.notice = format!(
                    "Page {page} is no longer in the document, so the picture was not placed."
                );
                return;
            }
        }
        let author = self.author();
        // A picture is at most this large: two fifths of its page each way,
        // as the reader has the page turned.
        let turn = self.layout.rotation;
        let most = match &pinning {
            Pinning::Picture { page, .. } => {
                let size = self.document.size_of(page - 1);
                let (wide, high) = (size.width * 0.4, size.height * 0.4);
                if turn % 180 == 90 {
                    (high, wide)
                } else {
                    (wide, high)
                }
            }
            _ => (0.0, 0.0),
        };
        let (writing, words) = (pinning.clone(), text.clone());
        let replies = Replies::default();
        let counted = replies.clone();
        self.write_step(
            self.store.journal().to_vec(),
            move |path| match writing {
                Pinning::New { page, at } => {
                    crate::markup::add_pinned(path, page, at, &text, &author)
                }
                Pinning::Picture { page, at, file } => {
                    crate::sign::place_picture(path, page, at, most, turn, &file, &text, false)
                }
                Pinning::Kept { page, note } => {
                    let taken = crate::markup::set_pinned(path, page, &note, &text, &author)?;
                    counted.store(taken, Ordering::Relaxed);
                    Ok(())
                }
            },
            move |viewer, written| {
                let picture = matches!(pinning, Pinning::Picture { .. });
                let Err(refused) = written else {
                    // The picture on the page is the answer.
                    if picture {
                        return;
                    }
                    // An edit of this same note, begun during this write,
                    // read the words the note had before it. It is saved
                    // over the words just written, which the note now has.
                    // If its field still holds the old words untouched, it
                    // holds the new ones, so that a press elsewhere does not
                    // write the old words back.
                    if let (
                        Pinning::Kept { page, note },
                        Some(Pinning::Kept {
                            page: on,
                            note: owed,
                        }),
                    ) = (&pinning, &mut viewer.pinning)
                    {
                        if page == on
                            && note.index == owed.index
                            && note.rect == owed.rect
                            && note.text == owed.text
                        {
                            owed.text = words.clone();
                            if viewer.commenting.as_ref() == Some(&note.text) {
                                viewer.commenting = Some(words.clone());
                            }
                        }
                    }
                    // So does a card opened on it during this write, as a
                    // click on its icon while its words were edited opens
                    // one.
                    if let (Pinning::Kept { page, note }, Some((on, open))) =
                        (&pinning, &mut viewer.note_open)
                    {
                        if page == on
                            && note.index == open.index
                            && note.rect == open.rect
                            && note.text == open.text
                        {
                            open.text = words.clone();
                        }
                    }
                    let replied = replies.load(Ordering::Relaxed) > 0;
                    let said = match (emptied && words.is_empty(), replied) {
                        (false, false) => return,
                        (true, false) => "With its words taken out, the note was removed.",
                        (false, true) => "Replies also removed.",
                        (true, true) => {
                            "With its words taken out, the note and its replies were removed."
                        }
                    };
                    viewer.say_also_removed(said);
                    return;
                };
                let for_now = crate::markup::refused_for_now(&refused);
                viewer.notice = refused;
                if (picture || !words.is_empty()) && viewer.commenting.is_none() {
                    viewer.pinning = Some(pinning);
                    viewer.refused_comment = (!for_now).then(|| words.clone());
                    viewer.commenting = Some(words);
                    viewer
                        .notice
                        .push_str(" Your words are still in the field.");
                } else {
                    viewer.say_unwritten(&words);
                }
            },
        );
    }

    pub fn type_comment(&mut self, typed: &str) {
        if let Some(draft) = &mut self.commenting {
            *draft = typed.to_string();
        }
    }

    /// ⌘Enter, Done, Escape, or a press anywhere else: onto the mark
    /// clicked, or onto the selection as a new mark in the colour last
    /// highlighted in, or the palette's first. The mark's menu goes with the
    /// field, changed or not.
    ///
    /// **Words are never thrown away.** While another write is under way the
    /// field stays up with the words in it, and the notice says why; `false`
    /// then, so that a press elsewhere does not go on to put the mark away
    /// under it. The comment is saved when that write lands. Words whose
    /// write is refused are put back into the field ([`Viewer::note_markup`]),
    /// or said in the notice if another field is open by then.
    /// Words refused for good are not written again: the reader was told,
    /// and had the field open to copy them, so the field is put away.
    pub fn save_comment(&mut self) -> bool {
        let Some(typed) = &self.commenting else {
            return true;
        };
        if self.refused_comment.take().as_ref() == Some(typed) {
            self.close_comment();
            self.mark_open = None;
            return true;
        }
        let note = typed.trim().to_string();
        // A sticky note's words go into the note.
        if let Some(pinning) = self.pinning.clone() {
            let writes = match &pinning {
                Pinning::New { .. } => !note.is_empty(),
                Pinning::Kept { note: was, .. } => was.text != note,
                // A picture is placed with no description, if none is
                // typed.
                Pinning::Picture { .. } => true,
            };
            self.comment_owed = writes && self.busy();
            if self.comment_owed {
                return false;
            }
            self.close_comment();
            if writes {
                self.write_pinned(pinning, note, true);
            }
            return true;
        }
        let writes = match &self.mark_open {
            Some((_, _, MarkKey::InFile(page, index), _)) => self.note_of(*page, *index) != note,
            _ => self.markup_at.is_some() && !note.is_empty(),
        };
        self.comment_owed = writes && self.busy();
        if self.comment_owed {
            return false;
        }
        self.close_comment();
        let open = self.mark_open.take();
        if let Some((_, _, MarkKey::InFile(page, index), _)) = open {
            self.note_markup(page, index, note, open);
        } else if self.markup_at.is_some() && !note.is_empty() {
            // The last colour only if the palette still has it: another
            // palette chosen since names the colours new marks are made in.
            let style = self.marking_style();
            let colour = (self.last_colour.as_deref())
                .and_then(|last| self.offered_as(last, style))
                .or_else(|| self.markup_colors(style).into_iter().next());
            self.mark_noted(colour.as_deref().unwrap_or("#ffd60a"), &note);
        }
        true
    }

    /// Whether a comment is offered on selected words. Until the highlights are
    /// read, nothing is known about whether the document takes one, so it is
    /// offered and asks to wait.
    pub(super) fn offers_comment(&self) -> bool {
        self.standing.into_file || self.markup_reading.is_some()
    }

    /// "Remove comment": the mark stays, its words go.
    pub fn remove_comment(&mut self) {
        if let Some((_, _, MarkKey::InFile(page, index), _)) = self.mark_open.clone() {
            self.note_markup(page, index, String::new(), None);
        }
    }

    /// The name new marks and comments are signed with, or nothing. See
    /// `author` in `settings.rs`.
    pub fn author(&self) -> String {
        self.store.text("author").trim().to_string()
    }

    /// The name typed into Settings, kept once the typing stops.
    pub fn set_author(&mut self, name: String) {
        self.store.set_soon(vec![("author".into(), json!(name))]);
    }

    /// Who wrote a mark's comment and when, as its card says it: from the
    /// note the page has for it. Empty while the page's notes are not in.
    pub(super) fn byline_of(&self, page: usize, index: usize) -> String {
        let Some(at) = page.checked_sub(1) else {
            return String::new();
        };
        self.notes_on(at)
            .iter()
            .find(|note| {
                matches!(self.mark_of_note(page, note.rect),
                    Some((MarkKey::InFile(_, of), _)) if of == index)
            })
            .map(byline)
            .unwrap_or_default()
    }

    /// The comment on the mark at `index` on `page`, or nothing.
    pub fn note_of(&self, page: usize, index: usize) -> String {
        self.markup
            .iter()
            .find(|mark| mark.page == page && mark.index == index)
            .map(|mark| mark.note.clone())
            .unwrap_or_default()
    }

    /// A comment written onto a mark already in the file, or taken off it
    /// when empty. `typed` is the mark's menu as it was while the words
    /// were typed, which is opened again with the words in its field if
    /// the write is refused.
    fn note_markup(
        &mut self,
        page: usize,
        index: usize,
        note: String,
        typed: Option<(usize, Rect, MarkKey, String)>,
    ) {
        let was = self.note_of(page, index);
        if was == note || self.busy() {
            return;
        }
        self.mark_open = None;
        let words = note.clone();
        let author = self.author();
        // The file may be read again before the refusal arrives, which can
        // move the mark in the page's list, so it is found again by what it
        // looked like.
        let seen = self.mark_seen(page, index);
        let replies = Replies::default();
        let counted = replies.clone();
        self.write_step(
            self.store.journal().to_vec(),
            move |path| {
                let taken = crate::markup::set_note(path, page, index, &note, &author)?;
                counted.store(taken, Ordering::Relaxed);
                Ok(())
            },
            move |viewer, written| {
                let Err(refused) = written else {
                    // A comment opened on this mark during this write read
                    // the words it had before. If its field still holds
                    // them untouched, it holds the words just written, so
                    // that a press elsewhere does not write the old words
                    // back.
                    if let Some(open) = viewer.mark_open.clone() {
                        let ours = (open.0, open.1, MarkKey::InFile(page, index), String::new());
                        let ours = viewer.mark_again(ours, seen.clone()).map(|ours| ours.2);
                        if ours == Some(open.2) && viewer.commenting.as_ref() == Some(&was) {
                            viewer.commenting = Some(words.clone());
                        }
                    }
                    if replies.load(Ordering::Relaxed) > 0 {
                        viewer.say_also_removed("Replies also removed.");
                    }
                    return;
                };
                let for_now = crate::markup::refused_for_now(&refused);
                viewer.notice = refused;
                let free = viewer.mark_open.is_none() && viewer.commenting.is_none();
                let typed = typed.filter(|_| free);
                match typed.and_then(|open| viewer.mark_again(open, seen)) {
                    Some(open) => {
                        viewer.mark_open = Some(open);
                        viewer.refused_comment = (!for_now).then(|| words.clone());
                        viewer.commenting = Some(words);
                        viewer
                            .notice
                            .push_str(" Your words are still in the field.");
                    }
                    None => viewer.say_unwritten(&words),
                }
            },
        );
    }

    /// Words whose write was refused, and that have no field to go back
    /// into because another is open, are said in the notice, so that they
    /// can still be copied.
    pub(super) fn say_unwritten(&mut self, words: &str) {
        if !words.is_empty() {
            self.notice
                .push_str(&format!(" Your words were not written: “{words}”"));
        }
    }

    /// The lines, style and colour of the mark at `index` on `page`, by
    /// which [`Viewer::mark_again`] finds it after the file is read again.
    pub(super) fn mark_seen(&self, page: usize, index: usize) -> Option<MarkSeen> {
        (self.markup.iter())
            .find(|mark| mark.page == page && mark.index == index)
            .map(|mark| (mark.quads.clone(), mark.style, mark.color.clone()))
    }

    /// A mark's row in the sidebar was chosen: the reader goes to its first
    /// line, and Back goes to where they were. A mark whose place is not
    /// known, or not in the text view, has the top of its page instead.
    pub fn go_to_mark(&mut self, page: usize, key: &MarkKey) {
        let lines = match key {
            MarkKey::InFile(page, index) => self.mark_seen(*page, *index).map(|seen| seen.0),
            // One that a new draft lost has the place it had in the old one.
            MarkKey::Beside(id) => (self.markup_adrift().into_iter())
                .find(|held| held.id == *id && !held.lost)
                .map(|held| {
                    let height = self.document.size_of(page - 1).height;
                    crate::markup::unflat(&held.quads, height)
                }),
        };
        let Some(line) = lines.and_then(|lines| lines.first().copied()) else {
            return self.go_to_page(page);
        };
        let band = move |viewer: &Self| viewer.layout.places_on(page - 1, line).first().copied();
        let known = !self.unset(page) && self.layout.box_of(page - 1).is_some();
        if known && band(self).is_none() {
            return self.go_to_page(page);
        }
        let from = self.layout.anchor(self.scroll_top);
        self.show_on(page, band, 0.8, REVEAL);
        self.note_jump(from);
    }

    /// `open` with the index of its mark as it is now. A mark made again or
    /// taken out moves every mark after it in the page's list, so the mark
    /// is found by its lines and its style (`seen`). Of two marks over the
    /// same lines, the one in the same colour is taken, and then the one
    /// nearer its old place in the list. `None` when the mark is gone.
    pub(super) fn mark_again(
        &self,
        mut open: (usize, Rect, MarkKey, String),
        seen: Option<MarkSeen>,
    ) -> Option<(usize, Rect, MarkKey, String)> {
        if let MarkKey::InFile(page, index) = &mut open.2 {
            let (quads, style, color) = seen?;
            let same = |mark: &crate::markup::Mark| {
                mark.style == style
                    && mark.quads.len() == quads.len()
                    && (mark.quads.iter().zip(&quads)).all(|(a, b)| {
                        [
                            a.left - b.left,
                            a.top - b.top,
                            a.width - b.width,
                            a.height - b.height,
                        ]
                        .iter()
                        .all(|d| d.abs() < 0.01)
                    })
            };
            *index = (self.markup.iter())
                .filter(|mark| mark.page == *page && same(mark))
                .min_by_key(|mark| (mark.color != color, mark.index.abs_diff(*index)))?
                .index;
        }
        Some(open)
    }

    /// Take it down again. `false` when it was not up, which is what lets
    /// Escape go on to the next thing it means.
    pub fn close_markup(&mut self) -> bool {
        self.area = None;
        self.markup_styles = false;
        self.markup_at.take().is_some()
    }

    /// The popover's eye button, which switches whether selecting text
    /// offers the colours, as the switch in Settings does. Switched off, the
    /// popover goes, and the notice says how to bring it up again. Switched
    /// on, which is only possible while ⌘⇧H has brought it up, it stays.
    pub fn toggle_offering_markup(&mut self) {
        let on = !self.store.flag("offer_highlight_on_select");
        self.set_flag("offer_highlight_on_select", on);
        if on {
            self.notice = "The menu appears again when you select text.".into();
            return;
        }
        self.close_markup();
        let chord = self.chord_for(crate::keymap::Action::Markup);
        let back = if chord.is_empty() {
            "Settings turns it back on.".to_string()
        } else {
            format!("Press {chord} to show it. The eye button or Settings turns it back on.")
        };
        self.notice = format!("The menu no longer appears when you select text.\n{back}");
    }

    /* ---------------------------------------------------------- an area */

    /// The pointer went down with ⌥ (Alt) held: a box is drawn from here
    /// rather than words selected, for a figure or a scan, which have no
    /// words to select. Letting go offers the colours, and a colour writes
    /// the box into the document as a `/Square`.
    pub fn begin_area(&mut self, page: usize, on: (f64, f64)) {
        let Some(index) = page.checked_sub(1) else {
            return;
        };
        if self.only_on_pages("Boxing an area") || !self.save_comment() {
            return;
        }
        let (x, y) = self.layout.unplace_on(index, on.0, on.1);
        self.selection = None;
        self.markup_at = None;
        self.mark_open = None;
        self.arming = None;
        self.area_from = Some((x, y));
        self.area = Some((
            page,
            Rect {
                left: x,
                top: y,
                width: 0.0,
                height: 0.0,
            },
        ));
    }

    /// True while an area is being boxed.
    pub fn boxing(&self) -> bool {
        self.area_from.is_some()
    }

    /// The pointer moved while boxing: the box runs from where it began to
    /// here, and stops at the edges of its page.
    pub fn area_to(&mut self, client: (f64, f64)) {
        let (Some((x0, y0)), Some((page, _))) = (self.area_from, self.area) else {
            return;
        };
        let index = page - 1;
        let Some(on) = self.on_page(index, client) else {
            return;
        };
        let (x, y) = self.layout.unplace_on(index, on.0, on.1);
        let size = self.document.size_of(index);
        let (x, y) = (x.clamp(0.0, size.width), y.clamp(0.0, size.height));
        self.area = Some((
            page,
            Rect {
                left: x.min(x0),
                top: y.min(y0),
                width: (x - x0).abs(),
                height: (y - y0).abs(),
            },
        ));
    }

    /// The pointer came up: a box big enough to mean something is offered
    /// the colours, and anything smaller was a click.
    pub(super) fn end_area(&mut self) {
        self.area_from = None;
        match self.area {
            Some((page, rect)) if rect.width >= AREA_LEAST && rect.height >= AREA_LEAST => {
                self.markup_at = Some((page, self.layout.place_on(page - 1, rect)));
            }
            _ => self.area = None,
        }
    }

    /// The box on this page, in the page box's space, while it is being
    /// drawn or its colours are offered.
    pub(super) fn area_box(&self, page: usize) -> Option<Rect> {
        let (on, rect) = self.area?;
        (on == page && (self.boxing() || self.markup_at.is_some()))
            .then(|| self.layout.place_on(page - 1, rect))
    }

    /* --------------------------------------------- the highlight colours */

    /// The window that edits the six colours, over whatever is open. The
    /// swatches stay up underneath so that a colour chosen in the window can
    /// be used on the passage the reader has just swept.
    pub fn open_markup_colours(&mut self) {
        self.colours_open = true;
        self.recolour_to = None;
        self.begin_palette();
    }

    /// Take it down. `false` when it was not up, which is what lets Escape
    /// go on to the next thing it means.
    pub fn close_markup_colours(&mut self) -> bool {
        if !self.colours_open {
            return false;
        }
        // A picker open inside it goes first: Escape means the thing on top.
        if self.picking.take().is_some() {
            return true;
        }
        // **A palette being edited is saved with the window closing**, as a
        // theme is with Settings: a stray click beside the window must not
        // lose the work. A save refused keeps the window up, with why. Over a
        // highlight the change was the highlight's: see `palette_kept`.
        if self.palette_kept() {
            self.save_palette_and(|viewer| {
                viewer.close_markup_colours();
            });
            return true;
        }
        self.colours_open = false;
        self.palette_draft = None;
        self.palette_from = None;
        if let (Some(hex), Some((_, _, key, _))) = (self.recolour_to.take(), self.mark_open.clone())
        {
            self.recolour_markup(&key, &hex);
        }
        true
    }

    /// "Apply" in the colours window: the mark it was opened over takes this
    /// colour now, and the window goes, its question answered.
    pub fn use_markup_colour(&mut self, hex: &str) {
        self.colours_open = false;
        self.picking = None;
        self.recolour_to = None;
        // The colour was the mark's, so the palette is left as it was saved.
        self.palette_draft = None;
        self.palette_from = None;
        if let Some((_, _, key, _)) = self.mark_open.clone() {
            self.recolour_markup(&key, hex);
        }
    }

    /// One of the six, changed in the draft, as it would go into the file —
    /// [`crate::palette::legible`] — so that the field, the palette's file and
    /// the document all say the same colour. `at` is one-based.
    pub fn set_markup_color(&mut self, at: usize, hex: String) {
        let Some(rgb) = crate::palette::read_colour(&hex) else {
            return;
        };
        let hex = crate::palette::hex(crate::palette::legible(rgb));
        if self.mark_open.is_some() {
            self.recolour_to = Some(hex.clone());
        }
        if self.palette_draft.is_none() {
            self.begin_palette();
        }
        if let Some(slot) = self
            .palette_draft
            .as_mut()
            .and_then(|draft| draft.colors.get_mut(at.wrapping_sub(1)))
        {
            *slot = hex;
        }
    }

    /// The draft's name, as typed.
    pub fn set_palette_name(&mut self, name: String) {
        if let Some(draft) = self.palette_draft.as_mut() {
            draft.name = name;
        }
    }

    /// Begin editing the palette chosen, putting down any draft there was.
    fn begin_palette(&mut self) {
        let chosen = self.store.highlight_palette().clone();
        self.palette_from = Some(chosen.clone());
        self.palette_draft = Some(chosen);
    }

    /// Whether the draft has been changed since the editing began.
    fn palette_changed(&self) -> bool {
        self.palette_draft != self.palette_from
    }

    /// Whether the draft is to be saved without Save being pressed: changed,
    /// and not opened over a highlight. There a colour changed is that
    /// highlight's, and the palette keeps it only when asked — or recolouring
    /// one mark would write a copy of a shipped palette and make every mark
    /// after it in that.
    pub(super) fn palette_kept(&self) -> bool {
        self.palette_changed() && self.mark_open.is_none()
    }

    /// Whether the draft differs from its file: changed, or a new palette
    /// that has no file yet.
    pub fn palette_unsaved(&self) -> bool {
        self.palette_draft
            .as_ref()
            .is_some_and(|draft| draft.id.is_empty() || self.palette_changed())
    }

    /// Begin a palette of the reader's own, from the colours of the one in
    /// use. Untouched, it is put down again when the window closes, as a new
    /// theme is: opening the editor and leaving makes nothing.
    pub fn new_palette(&mut self) {
        use crate::palettes::HighlightPalette;
        if self.palette_kept() {
            self.save_palette_and(Self::new_palette);
            return;
        }
        self.recolour_to = None;
        let draft = HighlightPalette {
            id: String::new(),
            name: HighlightPalette::free_name(self.store.palettes(), "New palette"),
            colors: self.store.highlight_palette().colors.clone(),
            built_in: false,
        };
        self.palette_from = Some(draft.clone());
        self.palette_draft = Some(draft);
    }

    /// Make another palette the one new marks are made in. A draft with
    /// changes in it is saved first, for the window's own reason: a click
    /// must not lose the work.
    pub fn choose_palette(&mut self, id: &str) {
        if self.palette_kept() {
            let id = id.to_string();
            self.save_palette_and(move |viewer| viewer.choose_palette(&id));
            return;
        }
        self.recolour_to = None;
        self.store
            .set(vec![("highlight_palette".into(), json!(id))]);
        self.begin_palette();
    }

    /// Write the draft to its file and make it the palette in use. A shipped
    /// palette is not written over: changed, it is saved as a copy — named
    /// for it, unless the reader named it — which is what editing a built-in
    /// theme does. When the checks or the disk refuse it, the reason goes on
    /// the notice line.
    pub fn save_palette(&mut self) {
        self.save_palette_and(|_| {});
    }

    /// The same, then `after` once it is saved.
    /// The draft as it is written: a changed built-in palette is saved as a
    /// copy of the reader's own, named "… copy" unless they renamed it.
    pub(super) fn palette_to_save(&self) -> Option<crate::palettes::HighlightPalette> {
        use crate::palettes::HighlightPalette;
        let (mut draft, from) = (self.palette_draft.clone()?, self.palette_from.as_ref()?);
        if draft.built_in {
            if draft.name.trim() == from.name.trim() {
                draft.name = HighlightPalette::free_name(
                    self.store.palettes(),
                    &format!("{} copy", from.name),
                );
            }
            draft.place(String::new(), false);
        }
        Some(draft)
    }

    fn save_palette_and(&mut self, after: impl FnOnce(&mut Viewer) + 'static) {
        use crate::palettes::HighlightPalette;
        let Some(draft) = self.palette_to_save() else {
            return after(self);
        };
        let (dir, settings) = (
            self.store.palettes_dir().to_path_buf(),
            self.store.dir().to_path_buf(),
        );
        let saving = self.on_disk(
            move || {
                let saved = save_palette_file(&dir, &settings, &draft);
                (saved, HighlightPalette::load_all(&dir))
            },
            |viewer, (saved, palettes)| match saved {
                Ok(saved) => {
                    viewer.saving_palette = false;
                    viewer.store.set_palettes(palettes);
                    // The file is named for the palette, so saving one
                    // renamed or copied moves it: the setting goes with it.
                    viewer
                        .store
                        .set(vec![("highlight_palette".into(), json!(saved.id))]);
                    viewer.notice = format!("Saved {}.", saved.name);
                    viewer.palette_from = Some(saved.clone());
                    viewer.palette_draft = Some(saved);
                    after(viewer);
                }
                Err(said) => {
                    viewer.saving_palette = false;
                    viewer.notice = said;
                }
            },
        );
        // A save refused because the last is still going leaves that one
        // in flight.
        if saving {
            self.saving_palette = true;
        }
    }

    /// Put the changes down and go back to the palette as saved — and, over a
    /// highlight, the colour it was to take with them. Whenever the draft is
    /// put down, so is `recolour_to`: the highlight takes only a colour the
    /// window still shows.
    pub fn discard_palette(&mut self) {
        self.picking = None;
        self.recolour_to = None;
        match &self.palette_from {
            Some(from) if !from.id.is_empty() => self.palette_draft = Some(from.clone()),
            // A new palette has nothing to go back to but the one in use.
            _ => self.begin_palette(),
        }
    }

    /// Ask whether to delete the palette being edited, which is only ever
    /// one of the reader's own.
    pub fn ask_delete_palette(&mut self) {
        let Some(from) = self.palette_from.clone().filter(|one| !one.built_in) else {
            return;
        };
        self.asking = Some(Asking {
            title: format!("Delete {}?", from.name),
            says: "This cannot be undone.".into(),
            other: Other::Keep("Keep it"),
            go: "Delete palette",
            of_document: false,
            then: Box::new(move |viewer| viewer.delete_palette(&from)),
        });
    }

    /// Delete one, and go back to the shipped default.
    fn delete_palette(&mut self, gone: &crate::palettes::HighlightPalette) {
        use crate::palettes::HighlightPalette;
        let dir = self.store.palettes_dir().to_path_buf();
        let gone = gone.clone();
        self.on_disk(
            move || {
                let deleted = HighlightPalette::delete(&dir, &gone.id);
                (gone, deleted, HighlightPalette::load_all(&dir))
            },
            |viewer, (gone, deleted, palettes)| match deleted {
                Ok(()) => {
                    viewer.store.set_palettes(palettes);
                    viewer.store.set(vec![(
                        "highlight_palette".into(),
                        json!(crate::palettes::DEFAULT),
                    )]);
                    viewer.begin_palette();
                    viewer.notice = format!("Deleted {}.", gone.name);
                }
                Err(said) => viewer.notice = said,
            },
        );
    }

    /// The palettes as the folder now has them: a file saved here, in
    /// another window, or by hand. A draft with nothing changed in it follows
    /// its file; one with changes is the reader's and is left alone.
    pub fn palettes_changed(&mut self, palettes: Vec<crate::palettes::HighlightPalette>) {
        self.store.set_palettes(palettes);
        if self.palette_draft.is_some() && !self.palette_unsaved() {
            self.begin_palette();
        }
    }

    /// The six colours the popover offers for a mark in `style`, in the
    /// order the swatches show them: the palette being edited, else the one
    /// in use. Each is given as it goes into the file. A highlight lies
    /// under the words, so its colours are made light enough to read them
    /// through ([`crate::palette::offered`]). A line or a box is offered
    /// each colour as it is.
    pub fn markup_colors(&self, style: crate::markup::Style) -> Vec<String> {
        self.palette_draft
            .as_ref()
            .unwrap_or_else(|| self.store.highlight_palette())
            .colors
            .iter()
            .map(|colour| match crate::palette::read_colour(colour) {
                Some(rgb) => crate::palette::hex(crate::markup::written(rgb, style)),
                None => colour.clone(),
            })
            .collect()
    }

    /// `colour`, as one kind of mark is offered it, as a mark in `style` is
    /// offered the same colour of the palette. A dark colour is offered
    /// lighter for a highlight than for a line, and here the two are one
    /// colour. Nothing if the palette does not have it.
    pub fn offered_as(&self, colour: &str, style: crate::markup::Style) -> Option<String> {
        use crate::markup::Style;
        let at = [Style::Highlight, Style::Underline]
            .into_iter()
            .find_map(|kind| {
                (self.markup_colors(kind).iter())
                    .position(|offered| offered.eq_ignore_ascii_case(colour))
            })?;
        self.markup_colors(style).get(at).cloned()
    }

    /// What the swatches mark now: the boxed area, while its colours are
    /// up, else the selection in the chosen style. See
    /// [`Viewer::mark_selection`].
    pub fn marking_style(&self) -> crate::markup::Style {
        match self.area.is_some() && self.markup_at.is_some() {
            true => crate::markup::Style::Area,
            false => self.markup_style(),
        }
    }

    /* ------------------------------------------------------ highlighting */

    /// What the swatches make: a highlight, or a line under or through the
    /// words.
    pub fn markup_style(&self) -> crate::markup::Style {
        serde_json::from_value(json!(self.store.text("markup_style"))).unwrap_or_default()
    }

    /// Choose what the swatches make, from the popover's row of styles,
    /// and put the row away again.
    pub fn choose_markup_style(&mut self, style: crate::markup::Style) {
        self.store.set(vec![("markup_style".into(), json!(style))]);
        self.markup_styles = false;
    }

    /// Mark what is selected, in this colour.
    ///
    /// The whole gesture in order: the quads come off the selection, the
    /// document is let go of, the write goes in, and the document is reopened
    /// through the path a recompile uses. There is no pending layer and no
    /// markup revision in any cache key — saving immediately makes the
    /// deferred machinery unnecessary rather than merely delayed, and a reload
    /// rebuilds every cache there is.
    ///
    /// The write and the reopen are on a thread of their own, and the second
    /// half of this runs when they land. See [`Viewer::write_step`].
    pub fn mark_selection(&mut self, color: &str) {
        self.mark_noted(color, "");
    }

    /// [`Viewer::mark_selection`], with a comment on the mark.
    fn mark_noted(&mut self, color: &str, note: &str) {
        // A mark kept only beside the document does not wait for a thread
        // reading it.
        let waits = match self.standing.into_file {
            true => self.busy(),
            false => self.busy_beside(),
        };
        if waits {
            return;
        }
        // A boxed area, while its colours are up, is what they mark.
        let area = self.area.take().filter(|_| self.markup_at.is_some());
        self.markup_at = None;
        let (runs, quote, style) = if let Some((page, rect)) = area {
            let quote = crate::markup::quote_under(&self.text_on(page), &[rect]);
            (vec![(page, vec![rect])], quote, crate::markup::Style::Area)
        } else {
            let Some(sweep) = self.selection.filter(|sweep| !sweep.is_empty()) else {
                // Two different sentences, and the difference is the point.
                // A scan has no text in it at all, so no amount of selecting
                // will help; an area can still be boxed.
                self.notice = if self.text_on(self.page()).is_empty() {
                    format!(
                        "There is no text on this page to highlight. Hold {} and drag to mark an area.",
                        if cfg!(target_os = "macos") { "⌥" } else { "Alt" }
                    )
                } else {
                    "Select something first, and this highlights it.".into()
                };
                return;
            };
            let runs: Vec<(usize, Vec<Rect>)> = sweep
                .pages()
                .filter_map(|page| {
                    let text = self.swept_text(page);
                    let (from, to) = sweep.range_on(page, text.chars.len())?;
                    let quads = text.quads(from, to);
                    (!quads.is_empty()).then_some((page, quads))
                })
                .collect();
            if runs.is_empty() {
                self.notice = "There is nothing there to highlight.".into();
                return;
            }
            (runs, self.selected_text(), self.markup_style())
        };
        self.last_colour = Some(color.to_string());
        if !self.standing.into_file {
            let kept = self.beside(&runs, &quote, color, style);
            return self.keep_beside(kept);
        }
        // **Let go of the file before writing it, and reopen whatever
        // happens.** pdfium keeps the file open for the life of the document,
        // and on Windows nothing can rename over it or truncate it while it
        // does. The reopen is unconditional because a released document draws
        // nothing, so a failed write must still leave the reader looking at
        // their document. See [`crate::render::PageSource::release`], which
        // [`Viewer::write_step`] calls.
        self.selection = None;
        // Worked out now, off the document the passage was chosen in: a
        // refused write lands after the reopen, and a draft that has since
        // lost pages would make this an index past the end of it.
        let mut kept = self.beside(&runs, &quote, color, style);
        // The comment is kept with the mark, on its first page.
        if let Some(first) = kept.first_mut() {
            first.note = note.to_string();
        }
        // Kept by the thread itself if the write is refused for good, rather
        // than only while the document was changing: the window may
        // have closed by the time the refusal lands, or the app be quitting.
        self.unwritten = Some(Box::new(self.store.keeper(kept.clone())));
        if let Some(rgb) = crate::palette::read_colour(color) {
            self.marking = runs
                .iter()
                .map(|(page, quads)| {
                    let runs = crate::markup::abutting(style, quads);
                    let inked = crate::page::Inked::new(style, rgb);
                    (
                        *page,
                        crate::markup::painted(style, &runs),
                        None,
                        Some(inked),
                    )
                })
                .collect();
        }
        let writing = runs;
        let (colour, note, author) = (color.to_string(), note.to_string(), self.author());
        let note_empty = note.is_empty();
        let kept_as = if note_empty {
            "The highlight is kept"
        } else {
            "The highlight and its comment are kept"
        };
        self.write_step(
            self.store.journal().to_vec(),
            move |path| crate::markup::add_noted(path, &writing, &colour, style, &author, &note),
            move |viewer, written| {
                viewer.show_markup_panel();
                match written {
                    // Nothing said: the mark on the page is the answer.
                    Ok(()) => {}
                    // The document was changing on disk, and the reopen has
                    // read it as it is now, so the passage can be marked
                    // again. Nothing is kept beside the document, or marking
                    // it again would mark the passage twice. A mark with a
                    // comment is kept beside it, as below: the reload that
                    // follows takes the passage away, and the words with it.
                    Err(refused) if crate::markup::refused_for_now(&refused) && note_empty => {
                        viewer.notice = refused;
                    }
                    Err(refused) => {
                        // The file is as it was, so there is nothing to put
                        // back. The mark is kept beside the document instead,
                        // which is the answer a read-only file gets and for
                        // the same reason: a passage the reader marked is not
                        // lost because the disk said no.
                        viewer.keep_beside(kept);
                        viewer.notice = format!("{refused} {kept_as} only in Moonowl.");
                    }
                }
            },
        );
    }

    /// A passage as the journal holds it: per page, its quads flattened
    /// against that page's height, and the words on it.
    fn beside(
        &self,
        runs: &[(usize, Vec<Rect>)],
        quote: &str,
        color: &str,
        style: crate::markup::Style,
    ) -> Vec<crate::library::Highlight> {
        runs.iter()
            .enumerate()
            .map(|(n, (page, quads))| {
                let height = self.document.size_of(page.saturating_sub(1)).height;
                // Each page keeps the words on it: a passage is looked for a
                // page at a time, and the whole of one that runs over two is
                // on neither.
                let own = if runs.len() > 1 {
                    crate::markup::quote_under(&self.text_on(*page), quads)
                } else {
                    quote.to_string()
                };
                let quads = crate::markup::flat(quads, height);
                crate::store::beside(*page, &quads, color, style, &own, n)
            })
            .collect()
    }

    /// Keep a mark beside the document rather than in it, and say so once.
    fn keep_beside(&mut self, kept: Vec<crate::library::Highlight>) {
        let journal = self.store.journal().to_vec();
        self.did(Step {
            journal,
            file: None,
            marks: Vec::new(),
            moved: None,
        });
        self.store.keep_markup(kept);
        self.selection = None;
        self.show_markup_panel();
        let why = self.standing.refused.clone();
        self.notice = if self.said_standing || why.is_empty() {
            "Highlighted, only in Moonowl.".into()
        } else {
            self.said_standing = true;
            format!("Highlighted. {why}, so the highlight is kept only in Moonowl.")
        };
    }

    /// A document with a passage marked has something to show in the Contents
    /// panel after all — [`Viewer::mark_page`]'s rule, and as narrow: only
    /// when the panel is already open and the tab it is on has nothing on it.
    /// Taking a reader off the thumbnails they were looking at is the panel
    /// arguing.
    fn show_markup_panel(&mut self) {
        if self.sidebar_open && self.tab == Tab::Pages && self.headings.is_empty() {
            self.tab = Tab::Contents;
        }
    }

    /// **A removal is two presses.** The first turns the small × or bin into
    /// the word for what it does, and the second does it: a highlight taken
    /// out of the file or a signature deleted is gone for good, and the
    /// buttons are small and sit right beside the row they belong to.
    /// Answers whether this press is the one that acts.
    pub fn arm(&mut self, what: Arming) -> bool {
        if self.arming.as_ref() == Some(&what) {
            self.arming = None;
            true
        } else {
            self.arming = Some(what);
            false
        }
    }

    /// Take one mark out, wherever it is being kept.
    ///
    /// **A mark in the document comes out of the document**:
    /// `FPDFPage_RemoveAnnot`, a reopen, and it is gone from the file for
    /// every reader of it. See [`crate::markup`].
    pub fn remove_markup(&mut self, key: &MarkKey) {
        match key {
            MarkKey::Beside(id) => {
                // Waits for a write as a mark in the file does: a refused
                // write puts back the journal as it was when it began, and a
                // change made in between would come undone with it.
                if self.busy_beside() {
                    return;
                }
                let journal = self.store.journal().to_vec();
                self.did(Step {
                    journal,
                    file: None,
                    marks: Vec::new(),
                    moved: None,
                });
                // Nothing said: the mark going from the page is the answer.
                self.store.drop_markup(id);
            }
            MarkKey::InFile(page, index) => {
                if self.busy() {
                    return;
                }
                // Asked here as it is asked before a mark goes in: an
                // encrypted or read-only document cannot have one taken out
                // either, and finding that out from a failed write costs the
                // reader the document on screen.
                if !self.standing.into_file {
                    self.notice = format!(
                        "{}, so the highlight cannot be taken out of it.",
                        self.standing.refused
                    );
                    return;
                }
                // **The journal has to be told first**, or the reload cannot
                // tell "the reader took this off" from "a rebuild lost it" —
                // the mark is gone from the file either way, and the second
                // reading offers it straight back.
                // By the annotation it is the reading of, which `sync_journal`
                // wrote down: the same words in the same colour kept beside
                // the document is another mark, and stays.
                let taking = format!("{page}:{index}");
                let journal = self.store.journal().to_vec();
                let keeping: Vec<crate::library::Highlight> = self
                    .store
                    .journal()
                    .iter()
                    .filter(|held| held.annotation_id.as_deref() != Some(taking.as_str()))
                    .cloned()
                    .collect();
                self.store.set_journal(keeping);
                let (page, index) = (*page, *index);
                // The comment goes with it, and nothing on the page shows
                // that it went: said, with the way back.
                let noted = !self.note_of(page, index).is_empty();
                // Off the page this frame, not when the rewrite lands. See
                // [`crate::page::Ramped::marking`].
                self.marking = self
                    .markup
                    .iter()
                    .filter(|mark| mark.page == page && mark.index == index)
                    .filter_map(|mark| {
                        let inked = crate::page::Inked::read(mark.style, &mark.color)?;
                        let painted = crate::markup::painted(mark.style, &mark.quads);
                        Some((page, painted, Some(inked), None))
                    })
                    .collect();
                // Replies to it go too, and only the file knows of them.
                let replies = Replies::default();
                let counted = replies.clone();
                self.write_step(
                    journal,
                    move |path| {
                        let taken = crate::markup::remove(path, page, index)?;
                        counted.store(taken, Ordering::Relaxed);
                        Ok(())
                    },
                    move |viewer, taken| {
                        if let Err(refused) = taken {
                            viewer.notice = refused;
                            return;
                        }
                        let replied = replies.load(Ordering::Relaxed) > 0;
                        let said = match (noted, replied) {
                            (false, false) => return,
                            (true, false) => "Comment also removed.",
                            (false, true) => "Replies also removed.",
                            (true, true) => "Comment and replies also removed.",
                        };
                        viewer.say_also_removed(said);
                    },
                );
            }
        }
    }

    /// Give one mark another colour, wherever it is being kept. The popover
    /// goes: the colour on the page is the answer.
    pub fn recolour_markup(&mut self, key: &MarkKey, colour: &str) {
        match key {
            MarkKey::Beside(id) => {
                // See the same wait in [`Viewer::remove_markup`].
                if self.busy_beside() {
                    return;
                }
                let journal = self.store.journal().to_vec();
                let changed = journal
                    .iter()
                    .cloned()
                    .map(|mut held| {
                        if held.id == *id {
                            held.color = colour.to_string();
                        }
                        held
                    })
                    .collect();
                self.did(Step {
                    journal,
                    file: None,
                    marks: Vec::new(),
                    moved: None,
                });
                self.store.set_journal(changed);
            }
            MarkKey::InFile(page, index) => {
                if self.busy() {
                    return;
                }
                let Some(mark) = self
                    .markup
                    .iter()
                    .find(|mark| mark.page == *page && mark.index == *index)
                    .cloned()
                else {
                    return;
                };
                if mark.color.eq_ignore_ascii_case(colour) {
                    self.mark_open = None;
                    return;
                }
                if !self.standing.into_file {
                    self.notice = format!(
                        "{}, so the highlight cannot be changed in it.",
                        self.standing.refused
                    );
                    return;
                }
                // The journal needs nothing: the mark's entry in its old
                // colour is last time's reading of a file that still carries
                // marks, which `sync_journal` lets go of, and the mark is
                // read in again in its new colour.
                self.marking = vec![(
                    mark.page,
                    crate::markup::painted(mark.style, &mark.quads),
                    crate::page::Inked::read(mark.style, &mark.color),
                    crate::page::Inked::read(mark.style, colour),
                )];
                let (page, index, colour) = (*page, *index, colour.to_string());
                self.write_step(
                    self.store.journal().to_vec(),
                    move |path| crate::markup::recolour(path, page, index, &colour),
                    |viewer, changed| {
                        if let Err(refused) = changed {
                            viewer.notice = refused;
                        }
                    },
                );
            }
        }
        self.mark_open = None;
    }

    /// Make one mark a highlight, an underline or a strike-out, wherever it
    /// is being kept. It keeps its colour and its comment. The menu goes, as
    /// it does when the colour changes.
    pub fn restyle_markup(&mut self, key: &MarkKey, style: crate::markup::Style) {
        match key {
            MarkKey::Beside(id) => {
                // See the same wait in [`Viewer::remove_markup`].
                if self.busy_beside() {
                    return;
                }
                let journal = self.store.journal().to_vec();
                // A mark that is already of that kind keeps no undo step.
                if !journal
                    .iter()
                    .any(|held| held.id == *id && held.style != style)
                {
                    self.mark_open = None;
                    return;
                }
                let changed = journal
                    .iter()
                    .cloned()
                    .map(|mut held| {
                        if held.id == *id {
                            held.style = style;
                        }
                        held
                    })
                    .collect();
                self.did(Step {
                    journal,
                    file: None,
                    marks: Vec::new(),
                    moved: None,
                });
                self.store.set_journal(changed);
            }
            MarkKey::InFile(page, index) => {
                if self.busy() {
                    return;
                }
                let Some(mark) = self
                    .markup
                    .iter()
                    .find(|mark| mark.page == *page && mark.index == *index)
                    .cloned()
                else {
                    return;
                };
                if mark.style == style {
                    self.mark_open = None;
                    return;
                }
                if !self.standing.into_file {
                    self.notice = format!(
                        "{}, so the highlight cannot be changed in it.",
                        self.standing.refused
                    );
                    return;
                }
                // The old mark painted back to plain page, and the new one
                // painted on, until the new draft is drawn.
                self.marking = vec![
                    (
                        mark.page,
                        crate::markup::painted(mark.style, &mark.quads),
                        crate::page::Inked::read(mark.style, &mark.color),
                        None,
                    ),
                    (
                        mark.page,
                        crate::markup::painted(style, &mark.quads),
                        None,
                        crate::palette::read_colour(&mark.color).map(|rgb| {
                            crate::page::Inked::new(style, crate::markup::written(rgb, style))
                        }),
                    ),
                ];
                let (page, index) = (*page, *index);
                self.write_step(
                    self.store.journal().to_vec(),
                    move |path| crate::markup::restyle(path, page, index, style),
                    |viewer, changed| {
                        if let Err(refused) = changed {
                            viewer.notice = refused;
                        }
                    },
                );
            }
        }
        self.mark_open = None;
    }

    /// "Remove all highlights", asked first: every mark on this document,
    /// the ones kept beside it too.
    pub fn ask_remove_all_markup(&mut self) {
        self.menu = None;
        let beside = self
            .store
            .journal()
            .iter()
            .filter(|held| held.annotation_id.is_none())
            .count();
        let count = self.markup.len() + beside;
        if count == 0 {
            self.notice = "There are no highlights in this document.".into();
            return;
        }
        // Said now rather than after a yes that could not be kept.
        if !self.markup.is_empty() && !self.standing.into_file {
            self.notice = format!(
                "{}, so its highlights cannot be taken out of it.",
                self.standing.refused
            );
            return;
        }
        let mut says = if count == 1 {
            "This removes the one highlight in this document, and its comment if it has one."
                .to_string()
        } else {
            format!(
                "This removes all {count} highlights in this document, and any comments and replies on them."
            )
        };
        let undo = self.chord_for(Action::Undo);
        if !undo.is_empty() {
            says = format!("{says} Press {undo} to undo.");
        }
        self.asking = Some(Asking {
            title: "Remove all highlights?".into(),
            says,
            other: Other::Keep("Keep them"),
            go: "Remove all",
            of_document: true,
            then: Box::new(|viewer| viewer.remove_all_markup()),
        });
    }

    /// The yes to [`Viewer::ask_remove_all_markup`]: the journal emptied and,
    /// if the file has any, one write that takes them all out of it.
    fn remove_all_markup(&mut self) {
        // With only marks kept beside the document too: a write still under
        // way puts its own journal back when it lands.
        if self.busy() {
            return;
        }
        // The journal first, as [`Viewer::remove_markup`] says why.
        let journal = self.store.journal().to_vec();
        self.store.set_journal(Vec::new());
        if self.markup.is_empty() {
            return self.did(Step {
                journal,
                file: None,
                marks: Vec::new(),
                moved: None,
            });
        }
        let mut pages: Vec<usize> = self.markup.iter().map(|mark| mark.page).collect();
        pages.sort_unstable();
        pages.dedup();
        self.marking = self
            .markup
            .iter()
            .filter_map(|mark| {
                let inked = crate::page::Inked::read(mark.style, &mark.color)?;
                let painted = crate::markup::painted(mark.style, &mark.quads);
                Some((mark.page, painted, Some(inked), None))
            })
            .collect();
        self.write_step(
            journal,
            move |path| crate::markup::remove_all(path, &pages),
            |viewer, taken| {
                if let Err(refused) = taken {
                    viewer.notice = refused;
                }
            },
        );
    }

    /* ------------------------------------------------------ undo and redo */

    /// A write of our own made: kept to be taken back, and whatever was taken
    /// back before it is no longer there to redo.
    pub(super) fn did(&mut self, step: Step) {
        self.redo.clear();
        self.undo.push(step);
        let bytes = |step: &Step| step.file.as_ref().map_or(0, crate::markup::Before::bytes);
        while self.undo.len() > 1
            && (self.undo.len() > UNDO_DEPTH
                || self.undo.iter().map(bytes).sum::<u64>() > UNDO_BYTES)
        {
            self.undo.remove(0);
        }
    }

    pub(super) fn forget_steps(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }

    /// ⌘Z: the last change to the file taken back — a signature, or a mark made, taken off,
    /// recoloured, or every mark taken off at once.
    pub fn undo(&mut self) {
        self.step_back(false);
    }

    /// ⌘⇧Z: the last one taken back, made again.
    pub fn redo(&mut self) {
        self.step_back(true);
    }

    /// **The file is put back whole**, from the copy taken before the change
    /// went in, rather than the change worked backwards: a mark taken off and
    /// made again would lose its note, its author and its replies. A change
    /// to the file by anybody else forgets every step (see
    /// [`Viewer::document_changed`]), and the stamp
    /// check in [`Viewer::write_file`] catches the one that lands meanwhile.
    fn step_back(&mut self, redoing: bool) {
        if self.busy() {
            return;
        }
        let taking = if redoing {
            &mut self.redo
        } else {
            &mut self.undo
        };
        let Some(step) = taking.pop() else {
            self.notice = if redoing {
                "Nothing to redo.".into()
            } else {
                "Nothing to undo.".into()
            };
            return;
        };
        self.mark_open = None;
        self.markup_at = None;
        // Told first, as [`Viewer::remove_markup`] says why.
        let now = self.store.journal().to_vec();
        // Marked before the step, after it, or now: the pages the file put
        // back can hold a mark on. A page edit put back moves the pages, so
        // every page is read.
        let touched =
            (step.moved.is_none()).then(|| self.marked_pages(now.iter().chain(&step.journal)));
        // What the step put back, to keep it if the write is refused.
        let (journal, step_marks) = (step.journal.clone(), step.marks.clone());
        self.store.set_journal(step.journal);
        // A page edit put back moves the bookmarks with the pages. The ones
        // on pages it takes out go to the other side of the step, and the
        // ones that side holds come back with their pages.
        let marks_now = self.store.marks().to_vec();
        let mut marks = Vec::new();
        if let Some(moved) = &step.moved {
            let (mut kept, gone) = self.marks_moved(moved);
            kept.extend(step.marks);
            kept.sort_by_key(|mark| mark.page);
            self.store.set_marks(kept);
            marks = gone;
        }
        let Some(before) = step.file else {
            return self.opposite(redoing, now, None, marks, None);
        };
        let after = crate::markup::Before::make(self.store.dir());
        let keeping = after.keeper();
        // Shared with the write's thread, which lets go of it when the write
        // is done, so that a refused step can be kept with its copy.
        let before = Arc::new(before);
        let putting = Arc::clone(&before);
        // A page edit put back is the whole file. The reader's place, the
        // selection and the history follow the pages, which are measured
        // again.
        let paging = match &step.moved {
            Some(moved) => Paging::Back(moved.clone()),
            None => Paging::Same,
        };
        let moved = step.moved;
        self.write_file(
            touched,
            paging,
            move |path| {
                keeping.take(path)?;
                putting.put_back(path)
            },
            move |viewer, written| match written {
                Ok(()) => {
                    // The way back again, for a document of the pages there
                    // are now.
                    let back = moved.map(|moved| moved.inverse(viewer.document.pages()));
                    viewer.opposite(redoing, now, Some(after), marks, back)
                }
                Err(refused) => {
                    viewer.store.set_journal(now);
                    if moved.is_some() {
                        viewer.store.set_marks(marks_now);
                    }
                    // A document that changed on disk can never take the
                    // step, and neither can a copy that has gone. Any other
                    // refusal keeps it, and every step before it, to be
                    // tried again.
                    let lost =
                        refused == crate::markup::CHANGED || refused == crate::markup::NO_COPY;
                    match Arc::try_unwrap(before) {
                        Ok(before) if !lost => {
                            let (kept, done) = match redoing {
                                true => (&mut viewer.redo, "redone"),
                                false => (&mut viewer.undo, "undone"),
                            };
                            kept.push(Step {
                                journal,
                                file: Some(before),
                                marks: step_marks,
                                moved,
                            });
                            viewer.notice =
                                format!("{refused} Nothing was {done}, and it can be tried again.");
                        }
                        _ => {
                            viewer.forget_steps();
                            viewer.notice = refused;
                        }
                    }
                }
            },
        );
    }

    /// What undoing leaves to redo, and redoing to undo.
    fn opposite(
        &mut self,
        redoing: bool,
        journal: Vec<crate::library::Highlight>,
        file: Option<crate::markup::Before>,
        marks: Vec<crate::library::Mark>,
        moved: Option<crate::arrange::Moved>,
    ) {
        let other = if redoing {
            &mut self.undo
        } else {
            &mut self.redo
        };
        other.push(Step {
            journal,
            file,
            marks,
            moved,
        });
    }
}

/// Whether a mark the journal holds can be put back: a box always, since it
/// goes back where it was drawn, and any other mark only if it has words to
/// look for.
fn can_be_found(held: &crate::library::Highlight) -> bool {
    held.style == crate::markup::Style::Area || !held.quote.trim().is_empty()
}

/// Write a palette draft and make it the one new marks are made in. This runs
/// on the scribe, for Save and for a window that closes, so the setting
/// follows a palette renamed or copied even when no window is left to hear
/// that the save landed.
pub(super) fn save_palette_file(
    palettes: &std::path::Path,
    settings: &std::path::Path,
    draft: &crate::palettes::HighlightPalette,
) -> Result<crate::palettes::HighlightPalette, String> {
    let saved = crate::palettes::HighlightPalette::save(palettes, draft)?;
    let chosen = vec![("highlight_palette".to_string(), json!(saved.id))];
    crate::store::refused(
        settings,
        "settings",
        crate::settings::set_many(settings, chosen),
    );
    Ok(saved)
}

/// The formats highlights are exported in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HighlightFormat {
    Markdown,
    Text,
    Json,
}

impl HighlightFormat {
    /// The format a file's name asks for: JSON for `.json`, plain text for
    /// `.txt`, and Markdown for anything else.
    pub fn of(path: &str) -> HighlightFormat {
        let extension = (std::path::Path::new(path).extension())
            .map(|extension| extension.to_string_lossy().to_lowercase());
        match extension.as_deref() {
            Some("json") => HighlightFormat::Json,
            Some("txt") => HighlightFormat::Text,
            _ => HighlightFormat::Markdown,
        }
    }
}

/// The rows of the Highlights panel, each with its page's label, as a file.
/// Every format gives each mark's quote, page, date, comment, its kind if
/// it is not a highlight, and whether it is only in Moonowl. JSON gives the
/// kind of every mark, with the names the command line uses, and its
/// colour, which is of use to a program but not to a person reading the
/// notes.
pub fn highlights_as(
    format: HighlightFormat,
    title: &str,
    file: &str,
    rows: &[(MarkRow, String)],
    notes: &[(crate::render::Note, usize, String)],
) -> String {
    if format == HighlightFormat::Json {
        let notes: Vec<serde_json::Value> = (notes.iter())
            .map(|(note, page, label)| {
                serde_json::json!({
                    "page": page,
                    "label": label,
                    "author": note.by,
                    "created": note.dates[0].or(note.dates[1]).map(|made| made.rfc3339()),
                    "text": note.text,
                })
            })
            .collect();
        let highlights: Vec<serde_json::Value> = (rows.iter())
            .map(|(row, label)| {
                // Through the parser: a row held beside the document is
                // whatever `library.toml` says.
                let colour = crate::palette::read_colour(&row.color)
                    .map(crate::palette::hex)
                    .unwrap_or_default();
                let created = row.made.map(|made| made.rfc3339());
                serde_json::json!({
                    "kind": row.style.kind(),
                    "page": row.page,
                    "label": label,
                    "quote": row.quote,
                    "comment": row.note,
                    "created": created,
                    "color": colour,
                    "in_file": matches!(row.key, MarkKey::InFile(..)),
                })
            })
            .collect();
        let whole = serde_json::json!({
            "title": title,
            "file": file,
            "highlights": highlights,
            "notes": notes,
        });
        return serde_json::to_string_pretty(&whole).unwrap_or_default() + "\n";
    }
    let markdown = format == HighlightFormat::Markdown;
    // In Markdown, the reader's words are shown as they are, never as marks.
    // A line may end in a carriage return, as Acrobat ends them, and is
    // written ending in a newline alone.
    let words = |text: &str| {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        match markdown {
            true => markdown_escaped(&text),
            false => text,
        }
    };
    // A heading is one line.
    let mut out = if markdown {
        let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
        format!("# {}\n", words(&title))
    } else {
        format!("{title}\n")
    };
    for (row, label) in rows {
        // The page, the kind of mark if it is not a highlight, the date in
        // the reader's own time zone, and a word for a mark the file does
        // not have.
        let mut cite = vec![format!("p. {label}")];
        if row.style != crate::markup::Style::Highlight {
            cite.push(row.style.kind().into());
        }
        cite.extend(
            row.made
                .map(|made| made.local().format("%-d %b %Y").to_string()),
        );
        if matches!(row.key, MarkKey::Beside(_)) {
            cite.push("only in Moonowl".into());
        }
        let cite = words(&cite.join(" · "));
        out.push('\n');
        match (markdown, row.quote.is_empty()) {
            (_, true) => out += &format!("{cite}\n"),
            (true, false) => {
                let quote = words(&row.quote).replace('\n', "\n> ");
                out += &format!("> {quote}\n>\n> — {cite}\n");
            }
            (false, false) => out += &format!("“{}” — {cite}\n", words(&row.quote)),
        }
        if !row.note.is_empty() {
            if markdown {
                out.push('\n');
            }
            out += &format!("{}\n", words(&row.note));
        }
    }
    // The notes other programs left, after the highlights, with who left
    // each and when.
    if !notes.is_empty() {
        out += if markdown {
            "\n## Notes\n"
        } else {
            "\nNotes\n"
        };
    }
    for (note, _, label) in notes {
        let cite = [format!("p. {label}"), note.by.clone(), note.when.clone()];
        let cite: Vec<&str> = (cite.iter().map(String::as_str))
            .filter(|part| !part.is_empty())
            .collect();
        out += &format!("\n{}\n", words(&cite.join(" · ")));
        if markdown {
            out.push('\n');
        }
        out += &format!("{}\n", words(&note.text));
    }
    out
}

/// `text` as Markdown that shows it as it is. The characters that mark
/// emphasis, code, links, tables, fences and HTML are escaped, and so is the start of a
/// line that would begin a heading, a quotation or a list. Each line stays
/// a line of its own, and its indentation is dropped, since four spaces
/// would make it code.
fn markdown_escaped(text: &str) -> String {
    let lines: Vec<String> = (text.lines().map(str::trim_start))
        .map(|line| {
            let mut out = String::with_capacity(line.len());
            for c in line.chars() {
                if matches!(
                    c,
                    '\\' | '*' | '_' | '`' | '[' | ']' | '<' | '|' | '~' | '&' | '#'
                ) {
                    out.push('\\');
                }
                out.push(c);
            }
            let start = out.len() - out.trim_start().len();
            let rest = &out[start..];
            let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
            let mark = if rest.starts_with(['>', '-', '+', '=']) {
                Some(start)
            } else if digits > 0 && rest[digits..].starts_with(['.', ')']) {
                Some(start + digits)
            } else {
                None
            };
            if let Some(at) = mark {
                out.insert(at, '\\');
            }
            out
        })
        .collect();
    // A backslash at the end of a line breaks the line there; between
    // paragraphs, the blank line is the break.
    let mut out = String::new();
    for (at, line) in lines.iter().enumerate() {
        out += line;
        match lines.get(at + 1) {
            None => {}
            Some(next) if line.is_empty() || next.is_empty() => out.push('\n'),
            Some(_) => out += "\\\n",
        }
    }
    out
}
