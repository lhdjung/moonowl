//! The Viewer and the disk: a document opened, written, reloaded when it
//! changes, and put down.

use super::*;

impl Viewer {
    /* ------------------------------------- what changed on the disk */

    /// A theme file was written — by hand, by an LLM, or by this app.
    ///
    /// The set is replaced and whatever is in use is put back on from the new
    /// files, so editing a theme beside the reader shows up in it. Nothing is
    /// written down: nobody chose a theme, and an editor saving every few
    /// seconds must not rewrite `settings.toml` every few seconds.
    ///
    /// A theme whose file has *gone* takes the reader somewhere else, and that
    /// one *is* remembered, because it is a choice made on their behalf.
    ///
    /// A theme being composed in the editor is the live theme and has no id,
    /// so every save would otherwise read as "the theme you are reading in has
    /// been deleted". The first branch below is the guard.
    pub fn themes_changed(&mut self, themes: Vec<crate::theme::Theme>) {
        // Without this a draft, which is in no file, would read as deleted,
        // and the reader would be moved to another theme *and that would be
        // written down*, from under the open editor.
        if self.editing.is_some() && self.pane.is_some() {
            self.store.set_themes(themes);
            self.preview_draft();
            return;
        }
        let before = self.store.theme().clone();
        let mut themes = themes;
        // **Missing is not gone.** A theme saved from an editor with a typo in
        // it does not parse, and is not in the list — but its file is there,
        // and treating it as deleted moved the reader to another theme and
        // wrote that down, so fixing the typo brought the theme back with
        // nothing pointing at it. The last good copy stays on until the file
        // reads again.
        let unreadable = !before.id.is_empty()
            && !themes.iter().any(|theme| theme.id == before.id)
            && self
                .store
                .themes_dir()
                .join(format!("{}.toml", before.id))
                .exists();
        if unreadable {
            self.notice = format!(
                "{}.toml could not be read, so the last version that could is still on.",
                before.id
            );
            themes.push(before.clone());
        }
        self.store.set_themes(themes);
        let still_there = self
            .store
            .themes()
            .iter()
            .any(|theme| theme.id == before.id);
        if still_there {
            // Unconditional: a theme that came back unchanged costs one
            // comparison in the widget and nothing else.
            self.chosen.set(self.store.palette());
            // Said only when there is something to say, or a theme file saved
            // elsewhere would wipe whatever the notice line was holding.
            if let Some(complaint) = self.store.complaint.clone() {
                self.notice = complaint;
            }
        } else if let Some(index) = self
            .renamed_elsewhere()
            .or_else(|| self.store.replacement_for(&before))
        {
            let worn = self.store.wear(index);
            self.chosen.set(self.store.palette());
            self.notice = format!("{} is gone. Now reading in {}.", before.name, worn.name);
        }
        self.generation += 1;
    }

    /// Where the worn theme went if another window renamed it: that window
    /// moved the settings to the new name a moment before this news arrived,
    /// and replacing the theme here wrote the replacement over its choice.
    /// One small read, and only when the worn theme has gone.
    fn renamed_elsewhere(&self) -> Option<usize> {
        let settings = crate::settings::load(self.store.dir());
        let id = settings.get("theme")?.as_str()?;
        self.store.themes().iter().position(|theme| theme.id == id)
    }

    /// The open document was rewritten underneath the reader.
    ///
    /// A paper recompiled by LaTeX is the case this exists for, and the reader
    /// stays where they were. Where that is comes off the layout rather than
    /// out of the library: the library has the last position *written down*,
    /// and this is the one moment the two can differ by a whole scroll.
    ///
    /// What goes is everything read out of the old file — outline, labels,
    /// links, index, crop — and everything pointing into it, which is the
    /// history. What stays is the reader's own: fit, zoom, spread, rotation,
    /// panel, theme.
    ///
    /// Answers the token of the scan it restarted, or `None`; a task is the
    /// caller's to spawn.
    pub fn document_changed(&mut self, path: &str) -> Option<u64> {
        if path != self.document.path() {
            return None;
        }
        // A question about the document asks about the old one. Answered,
        // it would write over the file while the new one is read.
        self.close_asking_of_document();
        // A write or reload in flight may have read the file before this
        // draft arrived, so it is owed another when it lands: dropped, a
        // compiler's second draft stayed off screen until its third.
        if self.writing.is_some() {
            self.reload_owed = true;
            return None;
        }
        // Somebody else's draft: putting ours back would take theirs away.
        self.forget_steps();
        // On a thread, like a write: a reopen parses the file, which is
        // long on a scanned volume. The document in hand is
        // kept until the new one is ready, so nothing goes blank meanwhile.
        self.offload(
            false,
            None,
            None,
            Paging::Unknown,
            |_| Ok(()),
            |viewer, _| {
                // Still asked, because asking is what *renames* the document.
                // What is not done with the answer is announce it: a reader
                // watching a paper recompile sees the page redraw and the title
                // change, and "Reloaded — the document changed on disk" only
                // worries somebody who did not know what a reload is.
                if viewer.store.renamed(&viewer.document.title()) {
                    // The window's own title is the shell's to set, and it is
                    // only ever told through `Showing`. Same path: the desk,
                    // the restore list and the watch all find nothing to do.
                    viewer.frame.ask(Ask::Showing {
                        path: viewer.document.path().to_string(),
                        title: viewer.store.title().to_string(),
                    });
                }
            },
        );
        None
    }

    /// **Whether the document may be put down**, for whatever `going` says.
    /// Closing the window or the file, quitting, and opening another
    /// document all ask here, so that none of them loses what another keeps.
    /// If it may not go yet, the notice or a question says why.
    ///
    /// - Words typed and not yet written, and a drawing, are written first.
    /// - A write under way is waited for. If it is refused, it gives the
    ///   words back to this window, and a window that has gone keeps
    ///   nothing.
    /// - Text being recognised is asked about, since the copy is lost with
    ///   the document. A comparison is only stopped, in
    ///   [`Viewer::take_up`].
    /// - Details typed into the Information window and not saved are asked
    ///   about.
    /// - Pages arranged and not saved are asked about, and `going` is done
    ///   once the reader closes them without saving. Files being combined
    ///   are not the document's, so only closing the window asks about them.
    ///
    /// A reload does not ask, since the draft on screen has gone from the
    /// disk already. [`Viewer::adopt`] keeps what it can of the same things.
    pub(super) fn may_put_down(&mut self, going: Going) -> bool {
        // Another document that has opened is no change of mind about a Quit
        // the reader was promised.
        if !matches!(going, Going::Opened) {
            self.quits_after = None;
        }
        // Before the words typed are written, which stops the recognition.
        if self.runs(Stoppable::Recognising) {
            // As with the details below, an answer would have nothing to go
            // on with.
            if matches!(going, Going::Opened) {
                self.notice = self.still_busy().into();
                return false;
            }
            self.asking = Some(Asking {
                title: "Stop recognising text?".into(),
                says: format!(
                    "The text of {} is still being recognised. If you stop now, no copy is saved.",
                    crate::store::file_name(self.document.path())
                ),
                go: "Stop recognising text",
                of_document: true,
                other: Other::Keep("Keep going"),
                then: Box::new(move |viewer| {
                    if viewer.runs(Stoppable::Recognising) {
                        viewer.stop_job();
                    }
                    if viewer.may_put_down(going.clone()) {
                        going.go(viewer);
                    }
                }),
            });
            return false;
        }
        let typed = self.keeps_typed_words();
        if typed || (self.writing.is_some() && !self.reloading) {
            if !typed {
                self.notice = Self::WRITING.into();
            }
            // Nobody should have to quit twice because a highlight, or the
            // words just typed, were still being written. See `landed`.
            if let Going::Leave(quit @ (Ask::Quit | Ask::QuitAnswered)) = going {
                if self.writing.is_some() {
                    self.notice = Self::QUITS.into();
                    self.quits_after = Some(quit);
                }
            }
            return false;
        }
        if self.details_unsaved() {
            // The other document is let go of when this one stays, so there
            // would be nothing for an answer to go on with.
            if matches!(going, Going::Opened) {
                self.notice =
                    "The details typed in the Information window are not saved yet.".into();
                return false;
            }
            self.asking = Some(Asking {
                title: "Close without saving?".into(),
                says: "The details typed in the Information window are not saved yet.".into(),
                go: "Close without saving",
                of_document: true,
                other: Other::Keep("Keep editing"),
                then: Box::new(move |viewer| {
                    viewer.close_details();
                    if viewer.may_put_down(going.clone()) {
                        going.go(viewer);
                    }
                }),
            });
            return false;
        }
        let leaving = matches!(going, Going::Leave(_));
        let Some(organiser) =
            (self.organiser.as_ref()).filter(|organiser| leaving || organiser.own().is_some())
        else {
            return true;
        };
        // A draft being saved is waited for, or a set of files would be
        // left half written. Chapters being read are not: the cuts are then
        // not made.
        if organiser.busy || organiser.changed() {
            self.discarding(move |viewer| going.go(viewer));
            return false;
        }
        if !leaving {
            self.organiser = None;
        }
        true
    }

    pub(super) fn busy(&mut self) -> bool {
        self.busy_with(true)
    }

    /// [`Self::busy`] for a change that is kept only beside the document,
    /// in the journal: it never lets go of the document, so a thread that
    /// reads it is no reason to wait.
    pub(super) fn busy_beside(&mut self) -> bool {
        self.busy_with(false)
    }

    fn busy_with(&mut self, into_file: bool) -> bool {
        if self.markup_reading.is_some() {
            self.notice = "Still reading this document's highlights. Try again in a moment.".into();
            return true;
        }
        // A write lets go of the document, and a thread reading it for the
        // reader, such as recognising text or exporting it, would then stop
        // halfway with nothing to show for it. A thread that only writes a
        // file of its own, such as an attachment, does not hold it up.
        if into_file && self.making.is_some() && self.making_reads != Reads::Nothing {
            self.notice = self.still_busy().into();
            return true;
        }
        if self.writing.is_some() {
            self.notice = match self.reloading {
                true => Self::RELOADING,
                false => Self::WRITING,
            }
            .into();
        }
        self.writing.is_some()
    }

    /// A change into the file — a highlight, a signature, marks found again
    /// — with the file as it was kept for undo. The step is only kept when the
    /// write is.
    pub(super) fn write_step(
        &mut self,
        journal: Vec<crate::library::Highlight>,
        work: impl FnOnce(&str) -> Result<(), String> + Send + 'static,
        done: impl FnOnce(&mut Viewer, Result<(), String>) + 'static,
    ) {
        let touched = self.marked_pages(std::iter::empty());
        self.write_step_on(Some(touched), journal, Paging::Same, work, done);
    }

    /// [`Viewer::write_step`] naming the pages the reopen reads marks off,
    /// or `None` for all of them: a passage put back lands wherever it is
    /// found.
    ///
    /// `paging` is what the write does to the pages.
    pub(super) fn write_step_on(
        &mut self,
        touched: Option<Vec<usize>>,
        journal: Vec<crate::library::Highlight>,
        paging: Paging,
        work: impl FnOnce(&str) -> Result<(), String> + Send + 'static,
        done: impl FnOnce(&mut Viewer, Result<(), String>) + 'static,
    ) {
        let before = crate::markup::Before::make(self.store.dir());
        let keeping = before.keeper();
        // Undo takes a page edit back: each page goes back to where it was.
        let edited = match &paging {
            Paging::Edit(edit) => Some(edit.moved(self.document.pages())),
            _ => None,
        };
        let marks = (edited.as_ref()).map_or(Vec::new(), |moved| self.marks_moved(moved).1);
        self.write_file(
            touched,
            paging,
            move |path| {
                keeping.take(path)?;
                work(path)
            },
            move |viewer, written| {
                if written.is_ok() {
                    let pages = viewer.document.pages();
                    viewer.did(Step {
                        journal,
                        file: Some(before),
                        marks,
                        moved: edited.map(|moved| moved.inverse(pages)),
                    });
                } else {
                    // A removal empties the journal before it writes. When
                    // the write fails, the journal is put back and read
                    // against the file again, or the marks kept only in
                    // Moonowl are lost with no step to undo.
                    viewer.store.set_journal(journal);
                    viewer.sync_journal();
                }
                done(viewer, written);
            },
        );
    }

    /// The pages (one-based) that can hold a highlight after a write: those
    /// with a mark now, those one is being written on ([`Viewer::marking`]
    /// and [`Viewer::inked`]),
    /// those `journals` name — for undo, the journal of either side of
    /// the step — and those with a file attached. The reopen after a write reads only these — see
    /// [`MarkupRead::of`].
    pub(super) fn marked_pages<'a>(
        &self,
        journals: impl Iterator<Item = &'a crate::library::Highlight>,
    ) -> Vec<usize> {
        let pages: std::collections::BTreeSet<usize> = (self.markup.iter())
            .map(|mark| mark.page)
            .chain(self.marking.iter().map(|(page, ..)| *page))
            .chain(self.inked.iter().map(|(page, ..)| *page))
            .chain(journals.map(|mark| mark.page as usize))
            // A page with a file attached is read again, or the file would
            // leave the sidebar's list.
            .chain(self.attached.iter().map(|file| file.page))
            .collect();
        pages.into_iter().collect()
    }

    /// The write itself: the half that [`Viewer::write_step`] and undo go
    /// through. `touched` is the pages the reopen reads marks off, and
    /// `None` is all of them.
    ///
    /// It writes the document on a thread of its own and carries on when the
    /// write lands.
    ///
    /// `work` is the whole file read, rewritten by `FPDF_SaveAsCopy` and
    /// written back, and the reopen after it loads every page for its size —
    /// invisible on a paper and seconds on a scanned volume, which on the
    /// window's thread would freeze the window. Both are on the thread; `done`
    /// is the caller's second half, run by [`Viewer::landed`] once the
    /// mailbox says `Event::DocumentWritten`.
    ///
    /// **The file is let go of first, and reopened whatever happens**: pdfium
    /// holds it open, and on Windows nothing can rename over it while it does.
    /// See [`crate::render::PageSource::release`].
    ///
    /// The watch is told the burst on its way is ours from the thread, right
    /// after the write and before the reopen — inside its settle window, or it
    /// would reload the document a second time. See
    /// [`crate::watch::Watching::wrote`]. **Not said on the way through
    /// `document_changed`**: `wrote` retakes the baseline from the disk, and a
    /// compiler's next draft landing in that moment would become the baseline
    /// and never be reported.
    // ponytail: pdfium's one lock is held for the length of the save, so a
    // page mounted for the first time in that moment still waits for it.
    pub(super) fn write_file(
        &mut self,
        touched: Option<Vec<usize>>,
        paging: Paging,
        work: impl FnOnce(&str) -> Result<(), String> + Send + 'static,
        done: impl FnOnce(&mut Viewer, Result<(), String>) + 'static,
    ) {
        // **Only into the draft on screen.** A mark is a page and an index or
        // a set of quads in *this* file; applied to one Zotero or a compiler
        // wrote since, it takes out or covers something else. Refused, the
        // reopen below still runs and brings the new draft in.
        let unwritten = self.unwritten.take();
        let expected = self.left.take().or_else(|| self.document.stamp());
        // **A file that is no longer there is not let go of.** pdfium's
        // handle is then the only thing keeping it readable: released for a
        // write that could only fail, a document moved in the Finder while it
        // was open would go blank on every page. The refusal still lands as
        // any other does. Given at once, it would put the reader's words back
        // while the press that saved them is still closing their field.
        let gone = expected.is_some() && !std::path::Path::new(self.document.path()).exists();
        let work = move |path: &str| {
            if gone {
                return Err("The document is no longer where it was opened from, so nothing was written into it.".into());
            }
            if expected.is_some() && crate::render::stamp_of(path) != expected {
                return Err(crate::markup::CHANGED.into());
            }
            crate::markup::into_draft(expected, || work(path))
        };
        if !gone {
            self.document.release();
        }
        self.offload(true, touched, unwritten, paging, work, done);
    }

    /// The thread under [`Viewer::write_step`], which [`Viewer::document_changed`]
    /// shares for the reopen alone: `ours` is whether the watch is to be told
    /// the burst on its way is this reader's.
    fn offload(
        &mut self,
        ours: bool,
        touched: Option<Vec<usize>>,
        unwritten: Option<Box<dyn FnOnce() + Send>>,
        paging: Paging,
        work: impl FnOnce(&str) -> Result<(), String> + Send + 'static,
        done: impl FnOnce(&mut Viewer, Result<(), String>) + 'static,
    ) {
        let path = self.document.path().to_string();
        let password = self.document.password().map(str::to_string);
        let before = self.document.clone();
        let landing = Landing::new();
        self.writing = Some((landing.clone(), Box::new(done)));
        self.reloading = !ours;
        let (watching, window, post) = (
            self.watching.clone(),
            self.window.clone(),
            self.post.clone(),
        );
        let writing = crate::stats::Writing::begin();
        std::thread::spawn(move || {
            let _writing = writing;
            // A write that panicked is a write that failed: until one lands,
            // the window refuses every change and cannot be closed.
            let written = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&path)))
                .unwrap_or_else(|_| Err("Something went wrong, and nothing was written.".into()));
            // A write refused only because the document was changing keeps
            // nothing beside it: the reader can make the change again once the
            // document has reloaded.
            if let (Err(refused), Some(keep)) = (&written, unwritten) {
                if !crate::markup::refused_for_now(refused) {
                    keep();
                }
            }
            // The rest is caught too, so that the write always lands. A
            // reopening that panicked is a document that could not be
            // reopened.
            let rest = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let left = (ours && written.is_ok())
                    .then(|| crate::render::stamp_of(&path))
                    .flatten();
                // Only a write that happened is a burst of ours: a refused one
                // left the disk to whoever wrote it last, and taking the baseline
                // from that would swallow their next draft.
                if let Some(watching) = watching.filter(|_| ours && written.is_ok()) {
                    watching.wrote(&window, std::path::Path::new(&path));
                }
                // A document that `write_file` did not let go of has no file
                // to open again, and goes on being read as it is.
                let reopened = match ours && !before.released() {
                    true => Ok(before.clone()),
                    false => crate::render::open_with(&path, password.as_deref()),
                };
                // A write that failed moved nothing, and a compiler's draft is
                // another document, whose pages are its own.
                let paging = match paging {
                    _ if !ours => Paging::Unknown,
                    _ if written.is_err() => Paging::Same,
                    paging => paging,
                };
                // Known without the document, so that the reader's records
                // follow the pages even when it does not reopen.
                let paged = match &paging {
                    Paging::Same => Paged::Same,
                    Paging::Edit(edit) => Paged::Moved(edit.moved(before.pages())),
                    Paging::Back(moved) => Paged::Back(moved.clone()),
                    Paging::Unknown => Paged::Unknown,
                };
                let markup = reopened.as_ref().ok().map(|document| {
                    // What the document before knew of its pages' spaces, this
                    // one knows too, moved with the pages: relearning them is the
                    // walk opening just paid for.
                    let (pages, spaces) = (document.pages(), before.spaces());
                    match &paging {
                        Paging::Same => document.learn_spaces(&spaces),
                        Paging::Edit(edit) => document.learn_spaces(&edit.spaces(&spaces, pages)),
                        _ => {}
                    }
                    MarkupRead::caught(&**document, touched.as_deref())
                });
                (left, reopened, markup, paged)
            }));
            let (left, reopened, markup, paged) = rest.unwrap_or_else(|_| {
                let said = "Something went wrong while the document was reopened.";
                (
                    None,
                    Err(crate::render::Refusal::Said(said.into())),
                    None,
                    Paged::Unknown,
                )
            });
            let landed = (written, left, reopened, markup, paged);
            landing.land(landed, &post, Event::DocumentWritten);
        });
    }

    /// A write of this reader's own has landed: take up the document it left
    /// and run the second half of whatever asked for it.
    ///
    /// Nothing happens for a write nobody is waiting for any more — the
    /// reader opened another document in the meantime, which forgot it.
    ///
    /// Answers the token of the scan it restarted, as `document_changed` does.
    pub fn landed(&mut self) -> Option<u64> {
        let (landing, _) = self.writing.as_ref()?;
        let (written, left, reopened, markup, paged) = landing.take()?;
        let (_, done) = self.writing.take()?;
        self.left = left.filter(|_| reopened.is_err());
        // A document that did not reopen after a write of the reader's own
        // is read again, as one changed on disk is. Until it is, the
        // highlights listed and the pages' sizes are the old file's, and a
        // change made by the place a highlight has in that list would be
        // made to another one. A reload that fails is not tried again.
        let unread = reopened.is_err();
        if unread && !self.reloading {
            self.reload_owed = true;
        }
        let wrote = written.is_ok();
        // Whether the document read again is another program's draft, and
        // not the one this window wrote, or had before a write that failed.
        let had = if wrote { left } else { self.document.stamp() };
        let theirs = reopened.as_ref().is_ok_and(|now| now.stamp() != had);
        // A write refused because of that draft brought it in, as a reload
        // does, and what is a place in the draft before it goes as well.
        self.reloading |= theirs && !wrote;
        let earlier = std::mem::take(&mut self.notice);
        let restarted = self.adopt(reopened, markup, paged);
        // The page keeps it in its texture until the new draft is drawn.
        self.marking.clear();
        let adopted = std::mem::take(&mut self.notice);
        done(self, written.map_err(plainly));
        // Undo puts a whole file back, which would take their draft away.
        // After `done`, which adds the step of a write that went in.
        if theirs {
            self.forget_steps();
        }
        // The reload that follows forgets every step, so what the write
        // says, which may offer undo, gives way to why it is reloaded.
        if (unread && wrote) || self.notice.is_empty() {
            self.notice = match adopted.is_empty() {
                true => earlier,
                false => adopted,
            };
        } else if theirs && !adopted.is_empty() {
            // What went with the draft before is said beside the refusal.
            self.notice = format!("{} {adopted}", self.notice);
        }
        if std::mem::take(&mut self.reload_owed) {
            let path = self.document.path().to_string();
            self.document_changed(&path);
        }
        if std::mem::take(&mut self.comment_owed) {
            self.save_comment();
        }
        self.write_owed_fields();
        // The first starts a write, and the others wait for it in turn.
        for (page, spot) in std::mem::take(&mut self.clicks_owed) {
            self.fill_field(page, spot, crate::forms::Fill::Click);
        }
        // After everything owed has begun, so that it is waited for too. A
        // refusal leaves the reader's words in this document, or only in
        // the notice, so the other document does not take its place.
        if self.opening.is_some() {
            match wrote {
                true => self.opened(),
                false => self.gives_up_opening(),
            }
        }
        if self.forward_owed.take().is_some() {
            self.take_forward();
        }
        // The reader quit while this was being written. If it was refused, the
        // window stays, and says why.
        match wrote {
            true => self.quits_now(),
            false => self.quits_after = None,
        }
        restarted
    }

    /// The Quit that waited for a write goes, if there is one and nothing
    /// else keeps the document.
    fn quits_now(&mut self) {
        if let Some(quit) = self.quits_after.take() {
            if self.may_put_down(Going::Leave(quit.clone())) {
                self.frame.ask(quit);
            }
        }
    }

    /// The second half of a reopen, for a document [`Viewer::offload`]'s
    /// thread opened: a write of this reader's own, or a rebuild's.
    fn adopt(
        &mut self,
        reopened: Result<Arc<dyn PageSource>, crate::render::Refusal>,
        markup: Option<MarkupRead>,
        paged: Paged,
    ) -> Option<u64> {
        // A zoom, a resize or the toolbar moves the scroll position but
        // keeps the page in view, so only a page turned lets the place lapse.
        let shown = self.layout.anchor(self.scroll_top).page;
        let owed = (self.place_owed.take())
            .filter(|&(_, page)| page == shown)
            .map(|(at, _)| at);
        let mut at = owed.unwrap_or_else(|| self.layout.anchor(self.scroll_top));
        // Where that is printed, while the pages are still in their places.
        let mut printed = self.layout.kept(at);
        // The reader stays on the page they were reading, wherever it went;
        // on a page that went, they land at the top of the page after it.
        if let Some(moved) = paged.moved() {
            match moved.page(at.page) {
                Some(page) => at.page = page,
                None => {
                    at.page = moved.landing(at.page);
                    (at.offset, printed.offset) = (0.0, 0.0);
                }
            }
        }
        let reopened = match reopened {
            Ok(document) => document,
            // A compiler that is still writing is what `whole()` in `watch.rs`
            // is there to rule out, so this is the genuinely broken file —
            // and the document already open is the better thing to be looking
            // at than an empty window. If it was let go of for a write that
            // then failed, it is taken up again, or every page is blank until
            // ⌘O.
            Err(refused) => {
                // The pages were written, so the bookmarks and the journal
                // go with them.
                if let Paged::Moved(moved) = &paged {
                    self.follow_pages(moved);
                }
                // So does the reader, once the document is read again.
                if paged.moved().is_some() || owed.is_some() {
                    self.place_owed = Some((at, shown));
                }
                self.document.retake();
                self.look_up_again(None);
                // Whatever was asked of it while it was let go of was
                // answered with nothing, and cached.
                self.forget_annotations();
                self.forget_texts();
                self.notice = format!("The document could not be reopened. {refused}");
                return None;
            }
        };
        // An organiser open on this document arranges pages of the draft
        // that has just gone, so it goes too. A document reopened as it was,
        // after a write that failed, is the same pages, and the organiser
        // goes on arranging them.
        let unchanged =
            self.document.stamp().is_some() && self.document.stamp() == reopened.stamp();
        if let Some(organiser) = self.organiser.as_mut().filter(|o| o.own().is_some()) {
            if unchanged {
                organiser.reopened(reopened.clone());
            } else {
                self.organiser = None;
                self.notice =
                    "The document changed on disk, so the pages being arranged were put away."
                        .into();
            }
        }
        // The document put down is let go of now, not when its last holder
        // goes: a thread still reading its links would otherwise load page
        // after page of it, each one ahead of a page of this one being drawn.
        // A thread reading it for the reader, such as one saving its text,
        // keeps it until it is done. A thread whose answer is dropped once
        // the document has changed, such as one recognising its text, is
        // stopped instead: it would only keep every write waiting.
        let reads = self.making.as_ref().map(|_| self.making_reads);
        if reads == Some(Reads::Edition) {
            if let Some((_, stop)) = &self.stoppable {
                stop.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        }
        if !Arc::ptr_eq(&self.document, &reopened) && reads != Some(Reads::Document) {
            self.document.release();
        }
        let details_kept = self.details_unsaved();
        self.document = reopened;
        if !details_kept {
            self.details_draft = self.given_details();
        }
        self.chosen.show(self.document.clone());
        // A comparison is a list of places in the text that was there. Only
        // a write of the reader's own that moved nothing, such as a
        // highlight, leaves the text as it was. A comparison still being
        // made is of the text that has gone, so it is stopped.
        let text_changed = self.reloading || !matches!(paged, Paged::Same);
        if text_changed {
            self.text_edition += 1;
            if let Some((Stoppable::Comparing, stop)) = &self.stoppable {
                stop.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        }
        if self.comparing.is_some() && text_changed {
            self.stop_comparing();
            self.notice = "The document changed, so the comparison was put away.".into();
        }
        self.headings = Rc::new(self.document.outline());
        self.picked_heading = None;
        self.labels = self.document.labels();
        self.forget_annotations();
        // And the text with them, along with whatever was selected: both are
        // indices into a document that no longer exists. The markup journal is
        // where a passage *does* survive a rebuild, and it survives as a quote
        // to be looked up again rather than as a range.
        //
        self.forget_texts();
        // **A comment being typed outlives any change that moved no page,
        // as long as its mark is still in the file.** A write of our own
        // changed a mark and never a word, and another program may have
        // written the file without touching the mark. The mark's index may
        // have changed, because a mark made again or taken out moves every
        // mark after it in the page's list, so the mark is found again by
        // its lines and its style. A recompile leaves no mark to find.
        // The passage of a new mark is a place in the text, so it outlives
        // only a write of our own.
        let own = !self.reloading && matches!(paged, Paged::Same);
        let typing = (own || self.reloading) && self.commenting.is_some();
        let kept_mark = (self.mark_open.clone()).filter(|_| typing).map(|open| {
            let old = match open.2 {
                MarkKey::InFile(page, index) => self.mark_seen(page, index),
                MarkKey::Beside(_) => None,
            };
            (old, open)
        });
        let kept_passage = (own && typing).then(|| (self.markup_at, self.selection.take()));
        // Before the marks are read off the new file, which matches the
        // journal against them.
        if let Paged::Moved(moved) = &paged {
            self.follow_pages(moved);
        }
        match markup {
            Some(read) => self.take_markup(read),
            None => self.read_markup(),
        }
        // An annotation's index is its place in a list that was just
        // rewritten: a popover or a Sign window still holding one would take
        // the wrong annotation out of the file.
        self.mark_open = kept_mark.and_then(|(old, open)| self.mark_again(open, old));
        self.markup_at = None;
        self.close_asking_of_document();
        // And a Remove waiting for its second press: the row it was armed on
        // is now whichever annotation took that index, and one click would
        // take that out of the file.
        self.arming = None;
        if self.signing.is_some() {
            self.read_signed();
        }
        self.selection = None;
        self.sweep_from = None;
        if let Some((at, selection)) = kept_passage.filter(|(at, _)| at.is_some()) {
            self.markup_at = at;
            self.selection = selection;
        }
        // A sticky note's words, and the card of a note being read, follow
        // its page when the pages moved, and stay otherwise: a new note has
        // its place still, and one already in the document is found again
        // by its rectangle and its words (see `markup::set_pinned`), which
        // says so if the note has gone. If its page went, the note has nowhere to stand.
        let pages = self.document.pages();
        let follow = |page: usize| {
            match paged.moved() {
                Some(moved) => moved.page(page),
                None => Some(page),
            }
            .filter(|&now| now <= pages)
        };
        if let Some(
            Pinning::New { page, .. } | Pinning::Kept { page, .. } | Pinning::Picture { page, .. },
        ) = &mut self.pinning
        {
            match follow(*page) {
                Some(now) => *page = now,
                None => self.pinning = None,
            }
        }
        if let Some((page, _)) = &mut self.note_open {
            match follow(*page) {
                Some(now) => *page = now,
                None => self.note_open = None,
            }
        }
        // If the comment's mark or passage did not survive, the field has
        // nowhere to stand, so the draft goes and the reader is told.
        if self.commenting.is_some()
            && self.mark_open.is_none()
            && self.markup_at.is_none()
            && self.pinning.is_none()
        {
            let words = self.commenting.clone().unwrap_or_default();
            self.close_comment();
            self.comment_menu = false;
            self.notice = "The document changed while a comment was being written, so the comment was not saved.".into();
            self.say_unwritten(&words);
        }
        // The reading line, and boxes clicked while a write was under way,
        // are places in the draft that was there. The line goes back under
        // the first line in the window.
        // ponytail: after a recompile the band could stay at its height on
        // its page rather than go back to the top of the window.
        if self.reloading || !matches!(paged, Paged::Same) {
            if !std::mem::take(&mut self.clicks_owed).is_empty() {
                self.notice =
                    "The document changed before the boxes clicked could be written, so they were not.".into();
            }
            self.reading = None;
            self.stop_reading_aloud();
        }
        // Strokes and areas boxed are places on the pages of the draft that
        // has gone, and on another draft they would land on something else.
        // A redo of a page edit moves the pages under them as well.
        if (self.reloading && !unchanged) || paged.moved().is_some() {
            if let Some(drawing) = (self.drawing).take_if(|drawing| !drawing.strokes.is_empty()) {
                let why = match self.reloading && !unchanged {
                    true => "The document changed on disk",
                    false => "The pages moved",
                };
                self.notice = match drawing.redact {
                    true => format!("{why}, so the areas boxed to black out were put away."),
                    false => format!("{why}, so what was drawn and not yet written was put away."),
                };
            }
        }
        // Words typed into a field outlive a change that moved no page, if
        // the field has a name and its page is still there. The write finds
        // the field by its name and its rectangle, so it cannot go into
        // another field, and it is refused if the field has gone, which
        // leaves the words in the field. A field with no name, and a line
        // to be written on the page, are places in the draft that has gone.
        let (pages, reloading) = (self.document.pages(), self.reloading);
        let stays = |filling: &super::forms::Filling| {
            let named =
                matches!(&filling.goes, super::forms::Goes::Field(field) if field.spot.field != 0);
            reloading && named && filling.page <= pages
        };
        let pages_stayed = paged.moved().is_none();
        let typed = self.filling.is_some() || !self.fields_owed.is_empty();
        if typed && (self.reloading || !pages_stayed) {
            let before = self.fields_owed.len() + usize::from(self.filling.is_some());
            let filling = self.filling.take().filter(|f| pages_stayed && stays(f));
            let owed: Vec<_> = std::mem::take(&mut self.fields_owed)
                .into_iter()
                .filter(|f| pages_stayed && stays(f))
                .collect();
            if owed.len() + usize::from(filling.is_some()) < before {
                self.notice = "The document changed while a field was being filled in, so the words were not saved.".into();
            }
            (self.filling, self.fields_owed) = (filling, owed);
        }
        // A rebuild's pages are not the ones the history was taken on. A write
        // of our own changed a mark, never a page, and following a reference,
        // marking it and stepping back is the whole of reading one.
        // A page edit moves the history with the pages, and a place on a
        // page that went goes with it.
        match paged.moved() {
            None if matches!(paged, Paged::Same) && !self.reloading => {}
            Some(moved) => {
                let follow = |places: &mut Vec<Been>| {
                    places.retain_mut(|place| {
                        let Some(page) = moved.page(place.on_pages.page) else {
                            return false;
                        };
                        place.on_pages.page = page;
                        if let Some(at) = &mut place.in_text {
                            at.page = page;
                        }
                        true
                    })
                };
                follow(&mut self.past);
                follow(&mut self.future);
                self.landing = None;
            }
            _ => {
                self.past.clear();
                self.future.clear();
            }
        }
        let sizes = (0..self.document.pages())
            .map(|index| self.document.size_of(index))
            .collect();
        let same_pages = paged.moved().is_none() && self.layout.pages() == self.document.pages();
        self.layout.replace_sizes(sizes);
        self.leaves_changed(same_pages);
        // The thumbnail column is laid out from those sizes, and a draft of a
        // different length leaves it a page short or a page long. `resize`
        // rebuilds it for a window that changed, and the window did not.
        self.relay_column();
        if self.trimming {
            // Measured again rather than kept: the margins are a fact about
            // the file, and this is a different file.
            self.measure_crop();
        }
        self.edition += 1;
        self.generation += 1;
        // A reference looked up while the document was let go of, or while
        // the draft was being replaced.
        self.look_up_again(paged.moved());
        // Clamped by `go_to`, so a draft that lost its last chapter lands on
        // the end of what is left rather than nowhere.
        match self.unset(at.page) {
            true => self.land_later(at.page, text::Landing::Down(printed.offset)),
            false => self.go_to(at),
        }
        // A new draft under the reader is not the reader scrolling.
        self.relaid_at = self.scroll_top;
        // Forgotten whether or not the bar is up: a menu puts the bar away
        // and keeps the index for the ⌘G after it, and that ⌘G would have
        // searched the draft before this one.
        let was = self.search.current();
        self.search.forget();
        if self.find_open {
            self.find_again(was)
        } else {
            None
        }
    }

    /// A different document, in this window. ⌘O, and the menu item under it.
    ///
    /// **⌘O replaces the document in the window it was pressed in** and ⇧⌘O
    /// asks for a window: ⌘O is the reader saying
    /// *this one instead*.
    ///
    /// Everything [`Viewer::document_changed`] clears is cleared, **and the
    /// library entry with it**: a recompile is the same document and this is a
    /// different one, so the marks, the title and the remembered place all
    /// move. What stays is the reader's own — fit, zoom, spread, rotation,
    /// panel, theme — because a setting is not a property of a document.
    ///
    /// Answers whether it opened; a document that would not open leaves this
    /// window showing the one it had. The find bar is closed rather than
    /// searched again, which is where this parts company with
    /// `document_changed`: a query asked of a paper is not a query asked of
    /// the next book.
    pub fn open_here(&mut self, path: &str) {
        self.open_here_with(path, None);
    }

    /// The same, with the password for a document that wants one.
    ///
    /// **Locked is not an error here, it is a question**, and this is the one
    /// place that turns it into one: [`Locked`] goes up and the window keeps
    /// what it had. The answer comes back through [`Self::unlock`].
    ///
    /// Whether the sentence says "it needs a password" or "that one was not
    /// right" is decided here rather than by pdfium, which reports both as
    /// `FPDF_ERR_PASSWORD`: the difference is whether this call supplied
    /// one.
    ///
    /// The document is opened on a thread, because opening parses the file,
    /// which takes seconds on a large scanned volume. [`Viewer::opened`] is
    /// the second half.
    pub(super) fn open_here_with(&mut self, path: &str, password: Option<&str>) {
        // The picker, a drop and a handover all arrive here; the command line
        // and the socket were made absolute at the door. See `config::absolute`.
        let path = &crate::config::absolute(path);
        if path == self.document.path() {
            self.notice = "That document is already open here.".into();
            return;
        }
        // Open in another window: that one comes forward, through the same
        // door a second launch uses. Two windows on one document each write
        // the whole of its marks, and the last one wins.
        if self.shown_elsewhere(path) {
            self.notice = "That document is open in another window.".into();
            self.frame.ask(Ask::NewWindowOn(path.clone()));
            // An empty tab that was opened for it is a dead end beside the
            // tab that has it. A window of its own stays: a whole window
            // going is a surprise.
            if self.empty() && self.locked.is_none() && self.tabs.get() {
                self.frame.ask(Ask::Close);
            }
            return;
        }
        let going = Going::Open(path.clone(), password.map(str::to_string));
        if !self.may_put_down(going) {
            return;
        }
        let landing = Landing::new();
        self.opening = Some(landing.clone());
        // An empty window that is opening a document is showing it, as far
        // as the desk is concerned, as one asking for a password is. Down
        // as empty, it is where the desk sends the next document handed
        // over, which this window sends back until the first has opened.
        if self.empty() && self.locked.is_none() {
            self.frame.ask(Ask::Showing {
                path: path.to_string(),
                title: crate::store::called(path, ""),
            });
        }
        let (path, password) = (path.clone(), password.map(str::to_string));
        let post = self.post.clone();
        let working = crate::stats::Writing::begin();
        std::thread::spawn(move || {
            let _working = working;
            let opened = crate::render::open_with(&path, password.as_deref());
            let with_password = password.is_some();
            let answer = Opened {
                path,
                with_password,
                opened,
            };
            landing.land(answer, &post, Event::DocumentOpened);
        });
    }

    /// A document [`Viewer::open_here_with`] opened on its thread: taken up,
    /// or the reason it was not said. One that an open asked for later has
    /// taken the place of is let go of.
    pub fn opened(&mut self) {
        let Some(landing) = self.opening.take() else {
            return;
        };
        let Some(Opened {
            path,
            with_password,
            opened,
        }) = landing.take()
        else {
            // The news of an earlier open, whose result this one replaced.
            self.opening = Some(landing);
            return;
        };
        let path = &path;
        let opened = match opened {
            Ok(document) => document,
            Err(crate::render::Refusal::Locked) => {
                self.locked = Some(Locked {
                    path: path.to_string(),
                    typed: String::new(),
                    wrong: with_password,
                    compares: None,
                });
                // **An empty window that is asking is showing, as far as the
                // desk is concerned.** A window down as empty is where the
                // next document handed over goes, and this one would send it
                // on — back to the desk, back to this window, for ever. See
                // `stop_unlocking`. A window with a document keeps it on the
                // desk and in the watch, since that is what it still shows.
                if self.empty() {
                    self.frame.ask(Ask::Showing {
                        path: path.to_string(),
                        title: crate::store::called(path, ""),
                    });
                }
                return;
            }
            Err(refused) => {
                // Through `stop_unlocking`, which tells the desk: otherwise a
                // prompt given up here would leave it believing this window
                // shows the locked document, and send anybody opening it here.
                // An empty window that was opening it shows nothing again.
                if !self.stop_unlocking() && self.empty() {
                    self.frame.ask(Ask::Showing {
                        path: String::new(),
                        title: self.store.title().to_string(),
                    });
                }
                crate::synctex::forget_for(path);
                self.notice = refused.to_string();
                // What was to be said or done once the file opened is not
                // when it opens later.
                self.said_once_open = None;
                self.swapping = None;
                return;
            }
        };
        // The reader went on in this document while the other was opening.
        // What they typed or changed is written first, and the other
        // document is taken up when the write lands, in `landed`. Asked only
        // now that the other one is sure to take this one's place: one that
        // is still opening, or did not open, is no reason to put down what
        // the reader is doing here.
        if !self.may_put_down(Going::Opened) {
            landing.put_back(Opened {
                path: path.clone(),
                with_password,
                opened: Ok(opened),
            });
            self.opening = Some(landing);
            match self.writing.is_some() {
                true => {
                    self.notice = match self.quits_after {
                        Some(_) => Self::QUITS,
                        None => "The other document opens once the last change is written.",
                    }
                    .into();
                }
                // Nothing will land to go on with it: the document is busy,
                // and the notice says with what.
                false => self.gives_up_opening(),
            }
            return;
        }
        // Another document opened instead of the one that asked for its
        // password: an editor's request for that one is not taken up.
        if let Some(locked) = self.locked.take().filter(|locked| locked.path != *path) {
            crate::synctex::forget_for(&locked.path);
        }
        // Where the reader was in the document being put down, written before
        // the store stops pointing at it. `remember` hands it to the scribe,
        // which keeps one place per document — so this cannot be skipped on
        // the grounds that the scroll has not moved since the last one.
        self.write_place();
        let declared = opened.title();
        if self.document.path() != path.as_str() {
            self.forget_forward();
        }
        if !Arc::ptr_eq(&self.document, &opened) {
            self.document.release();
        }
        self.document = opened;
        // Before the desk's own word to the watch, which does not know
        // which draft this window opened.
        if let Some(watching) = &self.watching {
            watching.opened(&self.window, path, self.document.stamp());
        }
        let place = self.store.opened(path, &declared);
        self.take_up(place);
        if let Some((_, said)) = self.said_once_open.take().filter(|(to, _)| to == path) {
            self.notice = said;
        }
        self.frame.ask(Ask::Showing {
            path: path.clone(),
            title: self.store.title().to_string(),
        });
        self.take_forward();
        self.swapped(path);
        // A reload the Quit waited for was forgotten with the document put
        // down, so it never lands.
        self.quits_now();
    }

    /// A document being opened is let go of, and this one stays, because
    /// something of the reader's could not be written into it.
    fn gives_up_opening(&mut self) {
        if let Some(Opened { path, .. }) = self.opening.take().and_then(|landing| landing.take()) {
            crate::synctex::forget_for(&path);
        }
        // What was to be said or done once the file opened is not when it
        // opens later.
        self.said_once_open = None;
        self.swapping = None;
        self.notice.push_str(" The other document was not opened.");
    }

    /// The document is put down and this window is showing none.
    ///
    /// **The gesture the app calls Close**, which is not closing the window:
    /// the window stays, the toolbar keeps what is not about a document, and
    /// the start screen is what is in front of the reader. It is also the one
    /// gesture that empties the restore list — a window that goes because the
    /// app is quitting was open at the end, and a document the reader put down
    /// is one they have finished with — and that is the caller's to say,
    /// because the list belongs to the process.
    ///
    /// Everything [`Viewer::open_here`] clears is cleared, and what takes the
    /// document's place is [`crate::render::Nothing`].
    pub fn close_document(&mut self) {
        if self.empty() || !self.may_put_down(Going::CloseFile) {
            return;
        }
        // Where they got to, written while the store still points at the file
        // it is about. Exactly as `open_here` does it, and for the same
        // reason: this is the last moment either half is true.
        self.write_place();
        // **Written now rather than eventually**, which is the one place in
        // this reader that waits for the scribe: the screen about to go up
        // says, on its first row, where the reader stopped in the document
        // they are putting down. Read before the file has caught up, that is
        // the page they were on when they last *opened* it — stale exactly
        // when it is most looked at.
        crate::store::flush();
        self.forget_forward();
        self.document.release();
        self.document = crate::render::nothing();
        self.store.closed();
        self.take_up(None);
        // Nothing to say. The screen that arrives says what it is.
        self.notice = String::new();
    }

    /// The sidebar tab a document opens on. The Contents tab lists the
    /// headings and the files the document carries, so a document with
    /// neither opens on its pages rather than on an empty list.
    pub(super) fn opening_tab(&self) -> Tab {
        if self.headings.is_empty() && self.document.attachments().is_empty() {
            Tab::Pages
        } else {
            Tab::Contents
        }
    }

    /// Whether this window has a document in it.
    ///
    /// Asked in the two places it decides something: what the toolbar carries,
    /// and whether the body is the document or the start screen. Everything
    /// else goes on being written for a document, because a document of no
    /// pages answers every question already — see [`crate::render::Nothing`].
    pub fn empty(&self) -> bool {
        self.document.pages() == 0
    }

    /// The last few documents read, for the start screen and the Open menu,
    /// with the one already open left out — reopening it here would be a
    /// no-op, and opening it in a *second* window is what the title menu is
    /// for. Six; the menu takes what it wants.
    pub fn recents(&self) -> Vec<crate::store::Recent> {
        let open = self.document.path();
        self.store
            .recents()
            .into_iter()
            .filter(|entry| entry.path != open)
            .take(6)
            .collect()
    }

    /// Take a document off the recently-read list, and off the shelf.
    pub fn forget(&mut self, path: &str) {
        // Forgetting is losing the marks and the place, and a window reading
        // the document would go on writing them into an entry that is gone.
        if self.shown_elsewhere(path) {
            self.notice = "That document is open in another window.".into();
            return;
        }
        self.store.forget(path);
        self.generation += 1;
    }

    /// Ask whether to empty the recently read list. The start screen and the
    /// Open menu both ask this way.
    pub fn ask_clear_recents(&mut self) {
        self.menu = None;
        // Positions are only kept while the app remembers them at all.
        let says = if self.store.flag("remember_position") {
            "The files are only taken off the list. Their bookmarks, highlights, and reading positions are kept."
        } else {
            "The files are only taken off the list. Their bookmarks and highlights are kept."
        };
        self.asking = Some(Asking {
            title: "Clear the recently read list?".into(),
            says: says.into(),
            other: Other::Keep("Cancel"),
            go: "Clear list",
            of_document: false,
            then: Box::new(|viewer| {
                viewer.store.clear_recents();
                viewer.generation += 1;
            }),
        });
    }

    /// Whether another window of this process is showing the document.
    pub(super) fn shown_elsewhere(&self, path: &str) -> bool {
        self.desk
            .as_ref()
            .and_then(|desk| desk.shown_by(path))
            .is_some_and(|label| label != self.window)
    }

    /// Everything a window has to put down when the document under it changes,
    /// and everything it has to pick up again.
    ///
    /// Shared by [`Viewer::open_here`] and [`Viewer::close_document`] because
    /// the list is the part that is easy to get wrong: a cache left pointing
    /// into the document that was there a moment ago is a rectangle drawn over
    /// the wrong page.
    fn take_up(&mut self, place: Option<crate::layout::Anchor>) {
        // A reload still in flight was of the document put down, and what it
        // lands as is nothing this one wants. A write of our own never gets
        // here: see [`Viewer::may_put_down`].
        self.writing = None;
        self.marking.clear();
        self.stop_reading_job();
        // A drawing just written was on the pages of the document put down.
        self.inked.clear();
        self.chosen.tell_landing(None);
        self.reload_owed = false;
        self.left = None;
        self.forget_steps();
        self.headings = Rc::new(self.document.outline());
        // An index into the outline just replaced, and a spot on a page of it.
        self.picked_heading = None;
        self.landing = None;
        self.labels = self.document.labels();
        // A different document has different markup, and its own answer to
        // whether it can be written — and `said_standing` goes with it,
        // because "said once" means once per document.
        self.forget_annotations();
        // Before the markup is read, which reads its quotes off this text.
        self.forget_texts();
        self.read_markup();
        self.said_standing = false;
        // Until its highlights are read, nothing is known about this one.
        self.standing = crate::markup::Standing::default();
        self.close_asking_of_document();
        // Its Save would write the last document's details into this one.
        self.close_details();
        self.markup_at = None;
        self.mark_open = None;
        self.close_comment();
        self.comment_menu = false;
        self.close_menu();
        self.cancel_page();
        self.across = None;
        self.arming = None;
        self.signing = None;
        self.sign_here = None;
        self.protecting = None;
        // Strokes and areas drawn while the document opened were drawn on
        // the one put down.
        self.drawing = None;
        // A signature armed for the last document would land on the first
        // click in this one, with nothing on screen saying it was armed.
        self.placing = None;
        self.note_open = None;
        self.selection = None;
        self.sweep_from = None;
        self.reading = None;
        self.stop_reading_aloud();
        self.filling = None;
        self.clicks_owed.clear();
        self.fields_owed.clear();
        self.fields_locked.clear();
        self.place_owed = None;
        // A source looked up in the document put down is not this one's.
        self.source_reading = None;
        self.source_owed = None;
        // The report window goes with the comparison, or it would stay open
        // out of sight and hold the keyboard.
        self.stop_comparing();
        // A page scrolling by itself, or held still, would go on in the new
        // document with nothing on screen saying why.
        self.stop_still();
        self.past.clear();
        self.future.clear();
        self.search.forget();
        self.close_find();
        // This document's own margins as they were last measured, or nothing
        // until the answer: a different document laid out under the last
        // one's margins is every page drawn once wrong and once right, and
        // one opened whole and trimmed a moment later visibly shrinks.
        self.layout.crop = if self.trimming {
            self.remembered_crop()
        } else {
            None
        };
        let sizes = (0..self.document.pages())
            .map(|index| self.document.size_of(index))
            .collect();
        self.layout.column = None;
        self.layout.replace_sizes(sizes);
        // Each document is opened as it was last read, as text or as pages.
        self.begin_text(self.store.as_text().is_some() && !self.empty());
        if self.trimming {
            self.measure_crop();
        }
        self.tab = self.opening_tab();
        self.edition += 1;
        self.text_edition += 1;
        self.opened += 1;
        self.generation += 1;
        self.chosen.show(self.document.clone());
        self.scroll_top = 0.0;
        // The place is kept as a fraction of the whole upright page, and
        // this window may be turned, or have the margins the document was
        // last trimmed by in already.
        self.go_to_kept(place.unwrap_or(crate::layout::Anchor {
            page: 1,
            offset: 0.0,
        }));
        self.relaid_at = self.scroll_top;
        self.relay_column();
        self.revealed = false;
        self.match_shown = None;
        self.reveal_thumb();
        // A report being saved goes on, and says so.
        self.notice = self.progress.clone();
    }
}

impl Viewer {
    /// Work on the themes or palettes directory, done on the scribe so it
    /// keeps its order with every other write, and `then` given the answer
    /// on this thread. One at a time: asked while one is out, this does
    /// nothing, says why, and answers `false`, so a second press of Save
    /// cannot make a second file.
    pub(super) fn on_disk<T: Send + 'static>(
        &mut self,
        work: impl FnOnce() -> T + Send + 'static,
        then: impl FnOnce(&mut Viewer, T) + 'static,
    ) -> bool {
        self.shelve(work, then, false)
    }

    /// Said when a file cannot be written because the last one is still
    /// being written.
    pub(super) const BUSY: &str = "Still saving the last file. Try again in a moment.";
    /// Said when a change is being written into the document.
    pub(super) const WRITING: &str =
        "Still writing the last change into the document. Try again in a moment.";
    /// Said when the reader quits during such a write.
    const QUITS: &str = "Moonowl quits once the last change is written.";
    /// Said when the document is being reloaded.
    pub(super) const RELOADING: &str = "The document is being reloaded. Try again in a moment.";

    /// What to say when the draft cannot be saved or changed yet: that a
    /// change is being written into the document, or that it is being
    /// reloaded, if either is so, or else that the last file is still being
    /// saved.
    pub(super) fn why_busy(&self) -> &'static str {
        match (self.writing.is_some(), self.reloading) {
            (true, true) => Self::RELOADING,
            (true, false) => Self::WRITING,
            (false, _) => Self::BUSY,
        }
    }

    /// Said when a job waits for the job that is running, and the reader
    /// is told how to stop it if it can be stopped.
    fn still_busy(&self) -> &'static str {
        match self.stoppable.as_ref().map(|(job, _)| job) {
            Some(Stoppable::Looking) => {
                "Still looking for scanned pages. Try again when it is done, or stop it in the \
                 Document menu."
            }
            Some(Stoppable::Recognising) => {
                "Still recognising text. Try again when it is done, or stop it in the Document \
                 menu."
            }
            Some(Stoppable::Comparing) => {
                "Still comparing. Try again when it is done, or stop it in the Document menu."
            }
            Some(Stoppable::Reporting) => {
                "Still saving the comparison. Try again when it is done, or stop it in the \
                 Document menu."
            }
            None => Self::STILL_BUSY,
        }
    }

    /// Said when the answer of a thread that read the document comes after
    /// the document changed.
    pub(super) const CHANGED_WHILE_READ: &str =
        "The document changed while it was being read, so nothing was done. Try again.";

    /// Whether a job on a thread that reads `reads` would be refused now,
    /// as [`Self::on_thread`] and its kin would refuse it, and why. Asked
    /// before a file dialog, which would otherwise be answered with a
    /// refusal.
    pub(super) fn refuses_job(&mut self, reads: Reads) -> bool {
        let refused = if self.making.is_some() {
            Some(self.still_busy())
        } else if self.writing.is_some()
            && match reads {
                Reads::Nothing => false,
                Reads::Document => !self.reloading,
                Reads::Edition => true,
            }
        {
            Some(match self.reloading {
                true => Self::RELOADING,
                false => Self::WRITING,
            })
        } else {
            None
        };
        if let Some(refused) = refused {
            self.notice = refused.into();
        }
        refused.is_some()
    }

    /// Said when something read on a thread waits for a file being saved.
    pub(super) const STILL_BUSY: &str =
        "Moonowl is still busy with the last file. Try again in a moment.";

    /// [`Self::on_disk`] for a file the reader asked for, such as pages
    /// saved or a document's text, on a thread of its own. Such a file
    /// keeps no order with the app's own writes, and reading a long book
    /// for it would hold up every write behind it on the scribe. Quitting
    /// still waits for it. One at a time, as [`Self::on_disk`] is, but
    /// apart from it.
    pub(super) fn on_thread<T: Send + 'static>(
        &mut self,
        work: impl FnOnce() -> T + Send + 'static,
        then: impl FnOnce(&mut Viewer, T) + 'static,
    ) -> bool {
        // A write lets go of the document until it lands, and a thread
        // that reads it meanwhile would find it gone. A reload keeps it.
        if self.writing.is_some() && !self.reloading {
            self.notice = Self::WRITING.into();
            return false;
        }
        let taken = self.shelve(work, then, true);
        if taken {
            self.making_reads = Reads::Document;
        }
        taken
    }

    /// [`Self::on_thread`] for work that does not read the open document,
    /// such as saving an attachment through
    /// the lopdf process. A highlight or a form filled in meanwhile does
    /// not wait for it.
    pub(super) fn on_thread_without_document<T: Send + 'static>(
        &mut self,
        work: impl FnOnce() -> T + Send + 'static,
        then: impl FnOnce(&mut Viewer, T) + 'static,
    ) -> bool {
        let taken = self.shelve(work, then, true);
        if taken {
            self.making_reads = Reads::Nothing;
        }
        taken
    }

    /// [`Self::on_thread`] for work on the document being read, such as
    /// comparing it or recognising its text. An answer that is ready only
    /// after the document was reloaded is about pages that may not be there
    /// any more, so it is dropped, and the reader is told. For the same
    /// reason, nothing is started while the document reloads. One about a
    /// document put down since is dropped without a word.
    pub(super) fn on_thread_reading<T: Send + 'static>(
        &mut self,
        work: impl FnOnce() -> T + Send + 'static,
        then: impl FnOnce(&mut Viewer, T) + 'static,
    ) -> bool {
        if self.writing.is_some() {
            self.notice = match self.reloading {
                true => Self::RELOADING,
                false => Self::WRITING,
            }
            .into();
            return false;
        }
        let (edition, opened) = (self.edition, self.opened);
        let taken = self.on_thread(work, move |viewer, answer| {
            // The document it was about has been put down, which the reader
            // did, or agreed to, themselves.
            if viewer.opened != opened {
                return;
            }
            if viewer.edition != edition {
                viewer.notice = Self::CHANGED_WHILE_READ.into();
                return;
            }
            then(viewer, answer)
        });
        if taken {
            self.making_reads = Reads::Edition;
        }
        taken
    }

    /// [`Self::on_disk`], on a thread of its own when `apart`.
    fn shelve<T: Send + 'static>(
        &mut self,
        work: impl FnOnce() -> T + Send + 'static,
        then: impl FnOnce(&mut Viewer, T) + 'static,
        apart: bool,
    ) -> bool {
        let held = match apart {
            true => &self.making,
            false => &self.shelving,
        };
        if held.is_some() {
            self.notice = match apart {
                true => self.still_busy(),
                false => Self::BUSY,
            }
            .into();
            return false;
        }
        let landing = Landing::new();
        let (slot, post) = (landing.clone(), self.post.clone());
        let working = crate::stats::Writing::begin();
        // What a job that panicked answers with. It still answers, because
        // until it does the window refuses every change as busy.
        struct Failed;
        let job = move || {
            let _working = working;
            let answer: Box<dyn std::any::Any + Send> =
                match std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)) {
                    Ok(answer) => Box::new(answer),
                    Err(_) => Box::new(Failed),
                };
            slot.land(answer, &post, Event::Shelved);
        };
        match apart {
            true => drop(std::thread::spawn(job)),
            false => crate::store::later(job),
        }
        let shelving: Shelving = (
            landing,
            Box::new(move |viewer, answer| match answer.downcast::<T>() {
                Ok(answer) => then(viewer, *answer),
                Err(_) => {
                    viewer.notice = "Something went wrong, and that was not done.".into();
                    // Whatever waits for a job's answer, which a job that
                    // panicked never gives, stops waiting.
                    // ponytail: every such flag is cleared here; give each
                    // job its own cleanup if one of them ever must not be.
                    match apart {
                        true => {
                            // A page edit being written into the document
                            // keeps the organiser busy until it lands; no
                            // job of the organiser's own runs during one.
                            let writing = viewer.writing.is_some();
                            if let Some(organiser) = viewer.organiser.as_mut() {
                                organiser.busy &= writing;
                                organiser.reading = false;
                                organiser.adding = false;
                            }
                        }
                        false => {
                            viewer.saving_theme = false;
                            viewer.saving_palette = false;
                        }
                    }
                }
            }),
        );
        match apart {
            true => self.making = Some(shelving),
            false => self.shelving = Some(shelving),
        }
        true
    }

    /// The answers [`Self::on_disk`] and [`Self::on_thread`] waited for,
    /// those that have landed.
    pub fn shelved(&mut self) {
        for apart in [false, true] {
            let held = match apart {
                true => &mut self.making,
                false => &mut self.shelving,
            };
            // The news may be of the other job, and this one still running:
            // it is let go of only once its answer has landed.
            let Some(answer) = (held.as_ref()).and_then(|(landing, _)| landing.take()) else {
                continue;
            };
            if let Some((_, then)) = held.take() {
                if apart {
                    // A job that could be stopped was running only if this
                    // was its thread.
                    self.stoppable = None;
                    let said = std::mem::take(&mut self.progress);
                    if self.notice == said {
                        self.notice.clear();
                    }
                }
                then(self, answer);
                // A comment typed while the thread was reading waited for it.
                if apart && std::mem::take(&mut self.comment_owed) {
                    self.save_comment();
                }
                if apart {
                    self.write_owed_fields();
                    // The first starts a write, and the others wait for it.
                    for (page, spot) in std::mem::take(&mut self.clicks_owed) {
                        self.fill_field(page, spot, crate::forms::Fill::Click);
                    }
                    if self.forward_owed.take().is_some() {
                        self.take_forward();
                    }
                }
            }
        }
    }
}

impl Viewer {
    /// A long job has begun: the Document menu offers to stop it, with
    /// `stop`, and the notice line says `says` until it is done.
    pub(super) fn long_job(
        &mut self,
        job: Stoppable,
        stop: Arc<std::sync::atomic::AtomicBool>,
        says: String,
    ) {
        self.stoppable = Some((job, stop));
        self.notice.clear();
        self.say_progress(says);
    }

    /// Stop that job. Its thread answers a moment later.
    pub(super) fn stop_job(&mut self) {
        if let Some((_, stop)) = &self.stoppable {
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
            self.notice.clear();
            self.say_progress("Stopping…".into());
        }
    }

    /// Stop a comparison or text being recognised, since the document it
    /// reads is put down or the window goes, and its answer with it. A
    /// report is left to finish: it is a file the reader asked for, and its
    /// thread writes it without the window.
    pub(super) fn stop_reading_job(&mut self) {
        let job = (self.stoppable).take_if(|(job, _)| *job != Stoppable::Reporting);
        if let Some((_, stop)) = job {
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
            self.progress.clear();
        }
    }

    /// Whether `job` is under way and has not been told to stop.
    pub(super) fn runs(&self, job: Stoppable) -> bool {
        (self.stoppable.as_ref()).is_some_and(|(running, stop)| {
            *running == job && !stop.load(std::sync::atomic::Ordering::Relaxed)
        })
    }
}

/// A long job on a thread that the Document menu offers to stop.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Stoppable {
    /// Looking for a scanned page, before a copy is given a name.
    Looking,
    /// Recognising the text of scanned pages.
    Recognising,
    /// Comparing the document with another file.
    Comparing,
    /// Saving a comparison as a report.
    Reporting,
}

/// What the thread in [`Viewer::making`] reads of the open document.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Reads {
    /// Nothing, such as a thread writing an attachment out.
    Nothing,
    /// The document, kept across a reload until the thread is done, such
    /// as for saving its text.
    Document,
    /// The document, for an answer that is dropped once the document has
    /// changed, such as recognised text. A reload stops it.
    Edition,
}
