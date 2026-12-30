//! The Viewer and the edits written into the open document, and the
//! document saved in other forms: a page as a picture, its text.
//! `crate::arrange` writes the edits; this decides when, and what the
//! reader is told. The organiser's own saving is `organise.rs`.

use super::*;
use crate::arrange::Edit;
use crate::render::Stamp;

impl Viewer {
    /* ------------------------------------------- new files from old ones */

    /// A file dialog has answered: one the organiser or an export opened.
    pub fn chosen(&mut self, choosing: Choosing, paths: Vec<String>) {
        let Some(first) = paths.first().cloned() else {
            return;
        };
        // Nothing is saved over a document a window is reading: the window
        // would reload it under its reader, and only a write of the
        // reader's own has undo.
        let writes = !matches!(
            choosing,
            Choosing::AddFiles
                | Choosing::ReportFile(_)
                | Choosing::SaveParts
                | Choosing::PlacePicture(..)
                | Choosing::SignaturePicture(_)
        );
        // The window's own document is open by its resolved path, so only
        // the chosen one is resolved.
        let key = crate::windows::same_file_key;
        if writes
            && (self.shown_elsewhere(&first)
                || (!self.empty()
                    && (self.document.path() == first
                        || key(self.document.path()) == key(&crate::config::absolute(&first)))))
        {
            self.notice = "Choose a new name. That document is open in a window, so it \
                           cannot be saved over."
                .into();
            return;
        }
        if writes && self.compared_with(&first) {
            self.notice = "Choose a new name. The document is being compared with that file, \
                           so it cannot be saved over."
                .into();
            return;
        }
        // A long document takes a while to be written, so the start is said
        // too. A job that says something of its own keeps its words.
        let name = crate::store::file_name(&first);
        let saving = match choosing {
            Choosing::SaveParts => format!("Saving the files into {name}…"),
            _ => format!("Saving {name}…"),
        };
        let writes = writes || matches!(choosing, Choosing::SaveParts);
        let starts = writes && self.making.is_none();
        let before = std::mem::take(&mut self.notice);
        self.make(choosing, first, paths);
        if self.notice.is_empty() {
            self.notice = match starts && self.making.is_some() {
                true => saving,
                false => before,
            };
        }
    }

    /// What was asked for with [`Self::chosen`]'s file.
    fn make(&mut self, choosing: Choosing, first: String, paths: Vec<String>) {
        match choosing {
            Choosing::ExportHighlights => self.write_highlights(first),
            Choosing::SavePicture(page) => self.write_picture(page, first),
            Choosing::SaveFigure(page, at, stamp) => self.write_figure(page, at, stamp, first),
            Choosing::SaveText => self.write_text(first),
            Choosing::SaveFlattened => self.write_flattened(first),
            Choosing::SaveClean => self.write_clean(first),
            Choosing::SaveUnlocked => self.write_unlocked(first),
            Choosing::SaveSmaller => self.write_smaller(first),
            Choosing::SaveProtected(password) => self.write_protected(first, password.0),
            Choosing::SaveRecognised => self.write_recognised(first),
            Choosing::SaveAttachment(carried, name) => self.write_attachment(carried, &name, first),
            Choosing::AddFiles => self.take_files(paths),
            Choosing::SaveArranged => self.write_arranged(first),
            Choosing::SaveParts => self.write_parts(first),
            Choosing::SaveReport => self.write_report(first),
            Choosing::ReportFile(side) => self.report_side_chosen(side, first),
            // A place chosen on a page is a place in the document as it was.
            Choosing::PlacePicture(_, _, stamp) | Choosing::SignaturePicture(stamp)
                if self.document.stamp() != stamp =>
            {
                self.sign_here = None;
                self.notice = "The document changed while the picture was being chosen, \
                               so it was not placed. Add it again."
                    .into();
            }
            Choosing::PlacePicture(page, at, _) => self.describe_picture(page, at, first),
            Choosing::SignaturePicture(_) => self.sign_with_picture(first),
            Choosing::SaveRedacted(areas, read) => self.write_redacted(areas, read, first),
        }
    }

    /// "Save the page as a picture…": asks where page `page` (one-based)
    /// goes.
    pub fn save_picture(&mut self, page: usize) {
        self.close_menu();
        if self.refuses_job(Reads::Document) {
            return;
        }
        let suggested =
            crate::arrange::beside(self.document.path(), &format!("page {}", self.label(page)));
        let suggested = std::path::Path::new(&suggested).with_extension("png");
        self.choose.ask(
            Choosing::SavePicture(page),
            Some(suggested.to_string_lossy().into_owned()),
        );
    }

    /// "Save this picture…" on a page's right-click: asks where picture
    /// `at` on page `page` (one-based) goes. `stamp` is the document's when
    /// the right-click found the picture.
    pub fn save_figure(&mut self, page: usize, at: usize, stamp: Option<Stamp>) {
        self.close_menu();
        if self.refuses_job(Reads::Document) {
            return;
        }
        let suggested = crate::arrange::beside(
            self.document.path(),
            &format!("picture on page {}", self.label(page)),
        );
        let suggested = std::path::Path::new(&suggested).with_extension("png");
        self.choose.ask(
            Choosing::SaveFigure(page, at, stamp),
            Some(suggested.to_string_lossy().into_owned()),
        );
    }

    /// "Copy the page as a picture" on a page's right-click: the whole page,
    /// turned as the reader has it.
    pub fn copy_page(&mut self, page: usize, clip: Clip) {
        self.close_menu();
        let view = crate::layout::View {
            rotation: self.layout.rotation,
            crop: None,
        };
        let done = format!("Copied page {} as a picture.", self.label(page));
        self.copy_drawn(page, view, clip, done);
    }

    /// ⌘C, or Copy, over a boxed area: the area as a picture, which is how
    /// a figure drawn as lines rather than as one picture is copied. False
    /// when no area is boxed.
    pub fn copy_area(&mut self, clip: &Clip) -> bool {
        let Some((page, rect)) = self.area.filter(|_| self.markup_at.is_some()) else {
            return false;
        };
        let view = crate::layout::View {
            rotation: self.layout.rotation,
            crop: Some(self.layout.turned_crop(page - 1, rect)),
        };
        self.copy_drawn(
            page,
            view,
            clip.clone(),
            "Copied the area as a picture.".into(),
        );
        true
    }

    fn copy_drawn(&mut self, page: usize, view: crate::layout::View, clip: Clip, done: String) {
        if self.refuses_job(Reads::Document) {
            return;
        }
        let document = self.document.clone();
        self.on_thread(
            move || crate::export::copied(&*document, page - 1, view),
            move |viewer, drawn| {
                viewer.notice = match drawn {
                    Ok((rgba, width, height)) => clip.put(
                        Clipped::Picture {
                            width,
                            height,
                            rgba: &rgba,
                        },
                        &done,
                    ),
                    Err(said) => said,
                }
            },
        );
    }

    /// "Copy this picture" on a page's right-click: picture `at` on page
    /// `page` (one-based) at its own resolution. `stamp` is the document's
    /// when the right-click found the picture.
    pub fn copy_figure(&mut self, page: usize, at: usize, stamp: Option<Stamp>, clip: Clip) {
        self.close_menu();
        if self.refuses_job(Reads::Document) {
            return;
        }
        // A picture is known by its place among the page's pictures, which
        // is another picture once the file has changed.
        if self.document.stamp() != stamp {
            self.notice =
                "The document changed since the menu opened, so nothing was copied.".into();
            return;
        }
        let document = self.document.clone();
        self.on_thread(
            move || document.picture_aside(page - 1, at),
            move |viewer, picture| {
                viewer.notice = match picture {
                    Ok((rgba, width, height)) => clip.put(
                        Clipped::Picture {
                            width,
                            height,
                            rgba: &rgba,
                        },
                        "Copied the picture.",
                    ),
                    Err(said) => said,
                }
            },
        );
    }

    fn write_figure(&mut self, page: usize, at: usize, stamp: Option<Stamp>, to: String) {
        // A picture is known by its place among the page's pictures, which
        // is another picture once the file has changed.
        if self.document.stamp() != stamp {
            self.notice = crate::export::FIGURE_CHANGED.into();
            return;
        }
        let document = self.document.clone();
        self.on_thread(
            {
                let to = to.clone();
                move || crate::export::save_figure(&*document, page - 1, at, &to)
            },
            move |viewer, saved| match saved {
                Ok(()) => {
                    let name = crate::store::file_name(&to);
                    viewer.notice = format!("Saved the picture as {name}.");
                }
                Err(said) => viewer.notice = said,
            },
        );
    }

    fn write_picture(&mut self, page: usize, to: String) {
        let document = self.document.clone();
        let label = self.label(page);
        self.on_thread(
            {
                let to = to.clone();
                move || crate::export::save_picture(&*document, page - 1, &to, false)
            },
            move |viewer, saved| match saved {
                Ok(()) => {
                    let name = crate::store::file_name(&to);
                    viewer.notice = format!("Saved page {label} as {name}.");
                }
                Err(said) => viewer.notice = said,
            },
        );
    }

    /// "Save the text as a file…": asks where the text goes.
    pub fn save_text(&mut self) {
        self.close_menu();
        if self.refuses_job(Reads::Document) {
            return;
        }
        let suggested = crate::arrange::beside(self.document.path(), "text");
        let suggested = std::path::Path::new(&suggested).with_extension("txt");
        self.choose.ask(
            Choosing::SaveText,
            Some(suggested.to_string_lossy().into_owned()),
        );
    }

    /// The text of every page written to `to`. It is read on the thread
    /// that writes it, since reading a long book's text takes a while.
    fn write_text(&mut self, to: String) {
        let document = self.document.clone();
        self.on_thread(
            {
                let to = to.clone();
                move || {
                    let text = crate::export::text(&*document)?;
                    if text.is_empty() {
                        return Err(NO_TEXT.to_string());
                    }
                    crate::atomic_write(std::path::Path::new(&to), text.as_bytes())
                }
            },
            move |viewer, saved| match saved {
                Ok(()) => {
                    let name = crate::store::file_name(&to);
                    viewer.notice = format!("Saved the text as {name}.");
                }
                Err(said) => viewer.notice = said,
            },
        );
    }

    /// The Document menu's "Flattened": where to save a copy with its
    /// annotations drawn into the pages.
    pub fn save_flattened(&mut self) {
        self.close_menu();
        if self.document.encrypted() {
            self.notice = crate::export::ENCRYPTED_FLAT.into();
            return;
        }
        if self.refuses_job(Reads::Nothing) {
            return;
        }
        let suggested = crate::arrange::beside(self.document.path(), "flattened");
        self.choose.ask(Choosing::SaveFlattened, Some(suggested));
    }

    /// The Document menu's "Clean copy": where to save a copy without its
    /// highlights, notes and comments, for sharing.
    pub fn save_clean(&mut self) {
        self.close_menu();
        if self.document.encrypted() {
            self.notice = "This document is locked with a password, so a clean copy of it \
                           cannot be made."
                .into();
            return;
        }
        if self.refuses_signed("a clean copy") || self.refuses_job(Reads::Nothing) {
            return;
        }
        let suggested = crate::arrange::beside(self.document.path(), "clean");
        self.choose.ask(Choosing::SaveClean, Some(suggested));
    }

    /// The Document menu's "Smaller copy": where to save a copy with its
    /// large pictures scaled down.
    pub fn save_smaller(&mut self) {
        self.close_menu();
        if self.document.encrypted() {
            self.notice = crate::export::ENCRYPTED_SMALLER.into();
            return;
        }
        if self.refuses_signed("a smaller copy") || self.refuses_job(Reads::Nothing) {
            return;
        }
        let suggested = crate::arrange::beside(self.document.path(), "smaller");
        self.choose.ask(Choosing::SaveSmaller, Some(suggested));
    }

    /// The smaller copy written to `to`, on a thread. See
    /// [`crate::export::smaller`].
    fn write_smaller(&mut self, to: String) {
        let document = self.document.clone();
        self.on_thread_without_document(
            {
                let to = to.clone();
                move || crate::export::smaller(&*document, &to)
            },
            move |viewer, saved| match saved {
                Ok(Some((was, now))) => {
                    let name = crate::store::file_name(&to);
                    let words = crate::report::size_in_words;
                    viewer.offer_open(
                        format!(
                            "Saved a copy of {}, down from {}, as {name}.",
                            words(now),
                            words(was)
                        ),
                        to.clone(),
                    );
                }
                Ok(None) => {
                    viewer.notice =
                        "This document cannot be made smaller, so no copy was saved.".into()
                }
                Err(said) => viewer.notice = said,
            },
        );
    }

    /// Whether a signed document refuses `copy`, which is written whole,
    /// and says so before anything is asked. See
    /// [`crate::export::keeps_no_signature`].
    pub(super) fn refuses_signed(&mut self, copy: &str) -> bool {
        match crate::export::keeps_no_signature(&*self.document, copy) {
            Ok(()) => false,
            Err(said) => {
                self.notice = said;
                true
            }
        }
    }

    /// The Document menu's "With a password": the window that asks for the
    /// password.
    pub fn begin_protecting(&mut self) {
        self.close_menu();
        if self.refuses_signed("a copy with a password") || self.refuses_job(Reads::Nothing) {
            return;
        }
        self.protecting = Some(Protecting::default());
    }

    pub fn stop_protecting(&mut self) -> bool {
        self.protecting.take().is_some()
    }

    /// What has been typed into the window's first field, or into its
    /// second when `again`.
    pub fn type_protecting(&mut self, typed: &str, again: bool) {
        if let Some(protecting) = &mut self.protecting {
            match again {
                true => protecting.again = typed.to_string(),
                false => protecting.typed = typed.to_string(),
            }
        }
    }

    /// Save in the window: where the copy goes, once the password has been
    /// typed the same way twice.
    pub fn protect(&mut self) {
        let Some(protecting) = &mut self.protecting else {
            return;
        };
        if protecting.typed.is_empty() {
            return;
        }
        if let Some(refused) = crate::export::password_refused(&protecting.typed) {
            self.notice = refused.into();
            return;
        }
        // The second field is emptied, to be typed again.
        protecting.differ = protecting.typed != protecting.again;
        if protecting.differ {
            protecting.again.clear();
            return;
        }
        let password = crate::emit::Password(protecting.typed.clone());
        self.protecting = None;
        let suggested = crate::arrange::beside(self.document.path(), "with password");
        self.choose
            .ask(Choosing::SaveProtected(password), Some(suggested));
    }

    /// The copy with a password written to `to`, on a thread. See
    /// [`crate::export::protected`].
    fn write_protected(&mut self, to: String, password: String) {
        let document = self.document.clone();
        self.on_thread_without_document(
            {
                let to = to.clone();
                move || crate::export::protected(&*document, &password, &to)
            },
            move |viewer, saved| match saved {
                Ok(()) => {
                    let name = crate::store::file_name(&to);
                    viewer.notice = format!("Saved a copy that opens with the password as {name}.");
                }
                Err(said) => viewer.notice = said,
            },
        );
    }

    /// The Document menu's "Unlocked copy", offered for an encrypted
    /// document: where to save a copy with no password.
    pub fn save_unlocked(&mut self) {
        self.close_menu();
        if self.refuses_signed("an unlocked copy") || self.refuses_job(Reads::Nothing) {
            return;
        }
        let suggested = crate::arrange::beside(self.document.path(), "unlocked");
        self.choose.ask(Choosing::SaveUnlocked, Some(suggested));
    }

    /// The unlocked copy written to `to`, on a thread. See
    /// [`crate::export::unlocked`].
    fn write_unlocked(&mut self, to: String) {
        let document = self.document.clone();
        self.on_thread_without_document(
            {
                let to = to.clone();
                move || crate::export::unlocked(&*document, &to)
            },
            move |viewer, saved| match saved {
                Ok(()) => {
                    let name = crate::store::file_name(&to);
                    viewer.offer_open(
                        format!("Saved a copy without a password as {name}."),
                        to.clone(),
                    );
                }
                Err(said) => viewer.notice = said,
            },
        );
    }

    /// The clean copy written to `to`, on a thread. See
    /// [`crate::markup::copy_without`].
    fn write_clean(&mut self, to: String) {
        let (from, read) = (self.document.path().to_string(), self.document.stamp());
        self.on_thread_without_document(
            {
                let to = to.clone();
                move || {
                    let all = crate::markup::Leaving::ALL;
                    crate::markup::copy_without(&from, &to, all, false, read)
                }
            },
            move |viewer, saved| {
                viewer.notice = match saved {
                    Ok(0) => "This document has no highlights, notes or comments to leave out, \
                              so no copy was saved."
                        .into(),
                    Ok(count) => {
                        let name = crate::store::file_name(&to);
                        let left = match count {
                            1 => "1 annotation".to_string(),
                            n => format!("{n} annotations"),
                        };
                        format!("Saved a copy without {left} as {name}.")
                    }
                    Err(said) => said,
                }
            },
        );
    }

    /// The flattened copy written to `to`, on a thread.
    fn write_flattened(&mut self, to: String) {
        let document = self.document.clone();
        self.on_thread_without_document(
            {
                let to = to.clone();
                move || crate::export::flattened(&*document, &to)
            },
            move |viewer, saved| match saved {
                Ok(flat) => {
                    let name = crate::store::file_name(&to);
                    let mut said = format!("Saved a flattened copy as {name}.");
                    if flat.form_kept {
                        said.push_str(
                            " Its form could not be taken out, so another program may still \
                             list the fields that are now drawn into its pages.",
                        );
                    }
                    if flat.links_lost {
                        said.push_str(" Some of its links to other pages now lead nowhere.");
                    }
                    match flat.left_out {
                        0 => {}
                        1 => said.push_str(
                            " 1 link was left out, since the copy keeps only links to pages \
                             and addresses.",
                        ),
                        n => said.push_str(&format!(
                            " {n} links were left out, since the copy keeps only links to \
                             pages and addresses."
                        )),
                    }
                    viewer.offer_open(said, to.clone());
                }
                Err(said) => viewer.notice = said,
            },
        );
    }

    /// The files the sidebar lists: the document's own, then those attached
    /// to its pages, each with its page (one-based).
    pub fn attached_files(&self) -> Vec<(String, Option<usize>)> {
        let own = (self.document.attachments().iter()).map(|name| (name.clone(), None));
        let on_pages = (self.attached.iter()).map(|file| (file.name.clone(), Some(file.page)));
        own.chain(on_pages).collect()
    }

    /// A file the document carries, at `index` in
    /// [`Viewer::attached_files`], from the sidebar: where to save it. The
    /// dialog suggests its own name, beside the document.
    pub fn save_attachment(&mut self, index: usize) {
        if self.refuses_job(Reads::Nothing) {
            return;
        }
        let Some((listed, _)) = self.attached_files().into_iter().nth(index) else {
            return;
        };
        // Only the name: a path inside it is the document's, not the disk's.
        let name = std::path::Path::new(&listed)
            .file_name()
            .map_or_else(|| "attachment".into(), |name| name.to_string_lossy());
        let folder = std::path::Path::new(self.document.path())
            .parent()
            .unwrap_or(std::path::Path::new(""));
        let suggested = folder.join(&*name).to_string_lossy().into_owned();
        let own = self.document.attachments().len();
        let carried = match index.checked_sub(own).and_then(|at| self.attached.get(at)) {
            Some(file) => crate::objects::Carried::OnPage {
                page: file.page,
                index: file.index,
            },
            None => crate::objects::Carried::Own(index),
        };
        self.choose
            .ask(Choosing::SaveAttachment(carried, listed), Some(suggested));
    }

    /// The file kept as `carried`, named `name`, written to `to`, on a
    /// thread. It is read from the disk, by the lopdf process or, where
    /// there is none, by pdfium, so a highlight may be written meanwhile.
    /// The list may have changed while the dialog was open, as it does when
    /// the document is reloaded, and a file not in its place any more is
    /// not written.
    fn write_attachment(&mut self, carried: crate::objects::Carried, name: &str, to: String) {
        use crate::objects::Carried;
        // The files on pages are listed again once a reload's read lands.
        // Until then the file is looked for in its place on the disk, and
        // written only if it has the same name there.
        let listed = match carried {
            Carried::Own(index) => {
                self.document.attachments().get(index) == Some(&name.to_string())
            }
            Carried::OnPage { page, index } => {
                self.markup_reading.is_some()
                    || (self.attached.iter()).any(|file| {
                        (file.page, file.index, file.name.as_str()) == (page, index, name)
                    })
            }
        };
        if !listed {
            self.notice = "The file is gone.".into();
            return;
        }
        let document = self.document.clone();
        let name = name.to_string();
        self.on_thread_without_document(
            {
                let to = to.clone();
                move || {
                    let (path, password) = (document.path(), document.password());
                    let save = || {
                        if crate::objects::save_attachment(path, password, carried, &name, &to)? {
                            return Ok(());
                        }
                        let opened = crate::render::open_with(path, password)
                            .map_err(|refused| refused.to_string())?;
                        let bytes = match carried {
                            Carried::OnPage { page, index } => {
                                opened.attached_file(page, index, &name)?
                            }
                            Carried::Own(index)
                                if opened.attachments().get(index) == Some(&name) =>
                            {
                                opened.attachment(index)?
                            }
                            Carried::Own(_) => return Err("The file is gone.".to_string()),
                        };
                        crate::atomic_write(std::path::Path::new(&to), &bytes)
                    };
                    save()?;
                    crate::config::carry_quarantine(path.as_ref(), to.as_ref());
                    Ok(())
                }
            },
            move |viewer, saved| match saved {
                Ok(()) => {
                    let name = crate::store::file_name(&to);
                    let said = format!("Saved {name}.");
                    if to.to_lowercase().ends_with(".pdf") {
                        viewer.offer_open(said, to.clone());
                    } else {
                        viewer.notice = said;
                    }
                }
                Err(said) => viewer.notice = said,
            },
        );
    }

    /// Say `notice`, with a button beside it that opens `path` in a window
    /// of its own.
    pub(super) fn offer_open(&mut self, notice: String, path: String) {
        self.notice = notice.clone();
        self.notice_opens = Some((notice, path));
        self.offer_aged = false;
    }

    /// The file the notice offers to open, while that notice is up.
    pub fn notice_offers(&self) -> Option<String> {
        (self.notice_opens.as_ref())
            .filter(|(said, _)| *said == self.notice)
            .map(|(_, path)| path.clone())
    }

    /// The notice has been up for its four seconds, and goes. One with an
    /// Open button stays until the reader does something, since a long job
    /// often ends while nobody is looking ([`put_offer_away`]). And what a
    /// long job says comes back once another notice has had its time.
    pub(super) fn notice_over(&mut self) {
        match self.notice_offers() {
            Some(_) => self.offer_aged = true,
            None => self.notice = self.progress.clone(),
        }
    }

    /// Say what a long job is doing, on the notice line until the job is
    /// done ([`Viewer::shelved`]). A notice about something else has its
    /// time first.
    pub(super) fn say_progress(&mut self, said: String) {
        if self.notice.is_empty() || self.notice == self.progress {
            self.notice = said.clone();
        }
        self.progress = said;
    }

    /// The text of page `page` is being recognised.
    pub(super) fn recognising(&mut self, page: usize) {
        if self.runs(Stoppable::Recognising) {
            let pages = self.document.pages();
            self.say_progress(format!("Recognising text on page {page} of {pages}…"));
        }
    }

    /// The notice's Open button.
    pub fn open_offered(&mut self) {
        if let Some(path) = self.notice_offers() {
            self.notice.clear();
            self.notice_opens = None;
            self.frame.ask(Ask::NewWindowOn(path));
        }
    }
}

/// Take down a notice that offers to open a file, if it has been up for as
/// long as any notice is: the reader has just scrolled, pressed somewhere or
/// used a shortcut, so they have seen it.
pub(super) fn put_offer_away(mut viewer: Signal<Viewer>) {
    let seen = {
        let held = viewer.read();
        held.offer_aged && held.notice_offers().is_some()
    };
    if seen {
        viewer.write().notice.clear();
    }
}

impl Viewer {
    /* ------------------------------------------- edits of the document */

    /// The thumbnail menu's "Number pages from here…": the field it opens,
    /// holding what the page clicked is called now. That is its label even
    /// while positions are shown, since the label is what the field changes.
    pub fn open_number_field(&mut self) {
        let clicked = self.pages_menu.as_ref().map(|(_, page)| *page);
        self.numbering = clicked.map(|page| self.own_label(page));
    }

    /// What `page` (one-based) is called by the document, or by the numbers
    /// printed on its pages, and its position where neither says.
    fn own_label(&self, page: usize) -> String {
        (self.labels.get(page - 1))
            .filter(|label| !label.is_empty())
            .cloned()
            .unwrap_or_else(|| page.to_string())
    }

    pub fn type_number(&mut self, typed: &str) {
        self.numbering = Some(typed.to_string());
    }

    /// Enter in that field: the pages numbered from the page clicked on, as
    /// the label typed begins. A label left as it was changes nothing.
    pub fn commit_number(&mut self) {
        let clicked = self.pages_menu.as_ref().map(|(_, page)| *page);
        let (Some(page), Some(typed)) = (clicked, self.numbering.clone()) else {
            return;
        };
        let typed = typed.trim().to_string();
        if typed.is_empty() {
            self.notice = "Type what this page is called, like 1, iv or A-1.".into();
            return;
        }
        self.close_menu();
        if typed == self.own_label(page) {
            return;
        }
        let printed = self.labels.first().and_then(|label| label.parse().ok());
        let edit = Edit::Number(page, typed, printed);
        if self.may_edit(&edit) {
            self.edit_in_place(edit, false);
        }
    }

    /// A right-click on a thumbnail: its menu, at the pointer.
    pub fn open_pages_menu(&mut self, page: usize, at: (f64, f64)) {
        if self.empty() {
            return;
        }
        self.close_menu();
        self.pages_menu = Some((at, page));
        self.menu = Some(Menu::Pages);
    }

    /// Whether `edit` can be written at all, said when it cannot.
    pub(super) fn may_edit(&mut self, edit: &Edit) -> bool {
        if self.empty() || self.busy() {
            return false;
        }
        if edit.moves_nothing(self.document.pages()) {
            return false;
        }
        if let Some(why) = self.pages_refused() {
            self.notice = why;
            return false;
        }
        true
    }

    /// Why the pages of the document cannot be changed, if they cannot. No
    /// certification allows a page edit, so nothing is asked about one.
    pub(super) fn pages_refused(&self) -> Option<String> {
        let standing = &self.standing;
        let why = if self.document.certified().is_some() {
            crate::markup::CERTIFIED_BY
        } else if self.markup_reading.is_some() && standing.refused.is_empty() {
            // Until the highlights are read, nothing is known about whether
            // the document can be changed, and [`Viewer::busy`] asks to wait.
            return None;
        } else if !standing.into_file || standing.large || self.document.encrypted() {
            &standing.refused
        } else {
            return None;
        };
        Some(format!("{why}, so its pages cannot be changed."))
    }

    /// An edit into the document itself, with what is asked first: whether
    /// to break a signature, and whether to take out many pages at once,
    /// since undo lasts only until the window closes.
    pub(super) fn edit_in_place(&mut self, edit: Edit, asked: bool) {
        if !self.standing.into_file {
            self.notice = format!("{}, so its pages cannot be changed.", self.standing.refused);
            return;
        }
        // Numbering changes no page, and is added after the signed bytes as
        // a highlight is, so it asks nothing.
        let numbering = matches!(edit, Edit::Number(..));
        let breaks = self.standing.signed && !self.said_standing && !numbering;
        let removed = match &edit {
            Edit::Arrange(sheets) => {
                // A page of the document kept twice is one page kept.
                let kept: std::collections::BTreeSet<usize> = (sheets.iter())
                    .filter(|sheet| sheet.from.is_none())
                    .map(|sheet| sheet.page)
                    .collect();
                self.document.pages().saturating_sub(kept.len())
            }
            Edit::Number(..) => 0,
        };
        let many = removed > crate::arrange::ASK_BEYOND && !asked;
        // Both things to ask are asked in one question.
        if breaks || many {
            let mut says = String::new();
            if breaks {
                says += CHANGING_BREAKS_A_SIGNATURE;
            }
            if many {
                let (name, undo) = (self.store.title(), self.chord_for(Action::Undo));
                if breaks {
                    says += " ";
                }
                says += &format!(
                    "The pages are taken out of {name} itself. {undo} puts them back until this window is closed."
                );
            }
            let (title, go) = match (breaks, many) {
                (true, true) => (
                    format!("Remove {removed} pages from a signed document?"),
                    "Remove pages",
                ),
                (true, false) => (
                    "Change the pages of a signed document?".to_string(),
                    "Change anyway",
                ),
                _ => (format!("Remove {removed} pages?"), "Remove pages"),
            };
            self.asking = Some(Asking {
                title,
                says,
                other: Other::Keep("Cancel"),
                go,
                of_document: true,
                then: Box::new(move |viewer| {
                    viewer.said_standing |= breaks;
                    viewer.edit_in_place(edit, true);
                }),
            });
            return;
        }
        self.write_edit(edit);
    }

    /// The write into the document this window shows.
    fn write_edit(&mut self, edit: Edit) {
        let said = self.what_edit_did(&edit);
        let headings = self.headings_on(&edit);
        let labels = matches!(edit, Edit::Arrange(_)) && self.has_own_numbering();
        let them = "removed pages";
        if let Some(organiser) = self.organiser.as_mut() {
            organiser.busy = true;
        }
        let writing = edit.clone();
        // The other files the organiser's draft takes pages from must still
        // be those it showed.
        let drafted: Vec<_> = (self.organiser.iter())
            .flat_map(|organiser| &organiser.sources)
            .map(|source| (source.path.clone(), source.document.stamp()))
            .collect();
        let wrote = Arc::new(Mutex::new(crate::arrange::Wrote::default()));
        let writes = Arc::clone(&wrote);
        // Numbering moves no page, so the reopen reads marks off only the
        // pages that have one, as a highlight's does. An arrangement moves
        // pages and brings new ones, so every page is read.
        let touched = match &edit {
            Edit::Number(..) => Some(self.marked_pages(std::iter::empty())),
            Edit::Arrange(_) => None,
        };
        self.write_step_on(
            touched,
            self.store.journal().to_vec(),
            Paging::Edit(edit),
            move |path| {
                *writes.lock().unwrap() = writing.write_drafted(path, &drafted)?;
                Ok(())
            },
            move |viewer, written| {
                let wrote = *wrote.lock().unwrap();
                // The organiser that saved this goes once it is written.
                match &written {
                    Ok(()) => viewer.organiser = None,
                    Err(_) => {
                        if let Some(organiser) = viewer.organiser.as_mut() {
                            organiser.busy = false;
                        }
                    }
                }
                viewer.notice = match written {
                    Ok(()) => {
                        let mut said = said;
                        // The headings taken out are counted as they are
                        // written. Where none could be, the headings the
                        // reader saw on those pages now lead nowhere.
                        said += &match (headings, wrote.forgot) {
                            (0, 0) => String::new(),
                            (_, 1) => format!(
                                " The heading that pointed at {them} is taken out of the contents."
                            ),
                            (1, 0) => {
                                format!(" A heading pointed at {them} and now leads nowhere.")
                            }
                            (n, 0) => {
                                format!(" {n} headings pointed at {them} and now lead nowhere.")
                            }
                            (_, taken) => format!(
                                " The {taken} headings that pointed at {them} are taken out of the contents."
                            ),
                        };
                        if labels && !wrote.labels_kept {
                            said += " Page labels in this document did not move with the pages.";
                        }
                        if wrote.links_lost {
                            said += LINKS_BETWEEN_PAGES;
                        }
                        if wrote.links_left_behind {
                            said += LINKS_TO_PAGES_LEFT_OUT;
                        }
                        if wrote.fields_lost {
                            said += " The form fields on the pages put in could not be brought along.";
                        }
                        said
                    }
                    Err(refused) => refused,
                };
            },
        );
    }

    /// What the notice says once `edit` is written: what happened and how to
    /// take it back.
    fn what_edit_did(&self, edit: &Edit) -> String {
        let undo = self.chord_for(Action::Undo);
        match edit {
            Edit::Arrange(sheets) => {
                let count = self.document.pages();
                let kept = sheets.iter().filter(|sheet| sheet.from.is_none()).count();
                let turned = (sheets.iter()).filter(|sheet| sheet.turn % 4 != 0).count();
                // A blank page is read from a file the organiser made, and
                // comes from no other file.
                let blank: Vec<&str> = (self.organiser.iter())
                    .flat_map(|organiser| &organiser.sources)
                    .filter(|source| source.file == crate::organiser::BLANK)
                    .map(|source| source.path.as_str())
                    .collect();
                let blanks = (sheets.iter())
                    .filter(|sheet| {
                        sheet
                            .from
                            .as_deref()
                            .is_some_and(|from| blank.contains(&from))
                    })
                    .count();
                let added = sheets.len() - kept - blanks;
                let pages = |n: usize| {
                    if n == 1 {
                        "1 page".to_string()
                    } else {
                        format!("{n} pages")
                    }
                };
                let mut parts = Vec::new();
                if kept < count {
                    parts.push(format!("removed {}", pages(count - kept)));
                }
                if turned > 0 {
                    parts.push(format!("turned {}", pages(turned)));
                }
                if added > 0 {
                    parts.push(format!("added {} from other files", pages(added)));
                }
                match blanks {
                    0 => {}
                    1 => parts.push("added 1 blank page".into()),
                    n => parts.push(format!("added {n} blank pages")),
                }
                let did = match parts.as_slice() {
                    [] => "put its pages in a new order".to_string(),
                    [one] => one.clone(),
                    [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
                };
                format!(
                    "Arranged {}: {did}. {undo} puts it back.",
                    crate::store::file_name(self.document.path())
                )
            }
            Edit::Number(page, typed, _) => {
                let mut said = format!("Page {} is now called {typed}", self.label(*page));
                said += match crate::labels::numbers_on(typed) {
                    true => ", and the pages after it are numbered on from there.",
                    false => ".",
                };
                if !self.numbering_printed() {
                    said += " To see it, set Page numbers to \u{201c}As printed\u{201d}.";
                }
                said
            }
        }
    }

    /// How many headings lead to the pages `edit` removes.
    fn headings_on(&self, edit: &Edit) -> usize {
        let Edit::Arrange(sheets) = edit else {
            return 0;
        };
        let gone: Vec<usize> = (1..=self.document.pages())
            .filter(|&page| {
                !(sheets.iter()).any(|sheet| sheet.from.is_none() && sheet.page == page)
            })
            .collect();
        (self.headings.iter())
            .filter(|heading| heading.page.is_some_and(|page| gone.contains(&page)))
            .count()
    }

    /// The reader's own records of the pages, moved with them: bookmarks
    /// and the journal. Whatever was on a page that went goes with it.
    pub(super) fn follow_pages(&mut self, moved: &crate::arrange::Moved) {
        let journal = (self.store.journal().iter())
            .filter_map(|held| {
                let page = moved.page(held.page as usize)?;
                Some(crate::library::Highlight {
                    page: page as u32,
                    ..held.clone()
                })
            })
            .collect();
        self.store.set_journal(journal);
        self.store.set_marks(self.marks_moved(moved).0);
    }

    /// The bookmarks moved with the pages, in the order of the pages, and
    /// the bookmarks on pages that go nowhere, as they are.
    pub(super) fn marks_moved(
        &self,
        moved: &crate::arrange::Moved,
    ) -> (Vec<crate::library::Mark>, Vec<crate::library::Mark>) {
        let (mut kept, mut gone) = (Vec::new(), Vec::new());
        for mark in self.store.marks().iter().cloned() {
            match moved.page(mark.page as usize) {
                Some(page) => kept.push(crate::library::Mark {
                    page: page as u32,
                    ..mark
                }),
                None => gone.push(mark),
            }
        }
        kept.sort_by_key(|mark| mark.page);
        (kept, gone)
    }
}

/// Said after pages from another file come in: pdfium copies a page
/// without the pages its links point at.
const LINKS_BETWEEN_PAGES: &str = " Links from one of those pages to another do not work here.";

/// Said when pages put in from another file link to pages of it that were
/// left out.
const LINKS_TO_PAGES_LEFT_OUT: &str =
    " Links on the pages put in that lead to pages left out do not work.";

/// Said when the contents give no chapters to save as files.
pub(super) const NO_CHAPTERS: &str = "The contents have no chapters to split at.";

/// What "Save the text as a file…" says about a document with no text.
const NO_TEXT: &str = "This document has no text to save. A scan has none until it has \
                       been through text recognition.";

/// Whether two paths name the same file, as far as the disk can say.
pub(super) fn same_file(one: &str, other: &str) -> bool {
    let real = |path: &str| std::fs::canonicalize(path).unwrap_or_else(|_| path.into());
    real(one) == real(other)
}

impl Viewer {
    /// "Recognise text…" in the Document menu: where to save a copy of the
    /// document with the words on its scanned pages written into them, so
    /// that they can be searched and selected. The document itself is left
    /// as it is. A thread looks for a scanned page first, so that no name is
    /// asked for a copy that is never saved. See `crate::ocr`.
    pub fn recognise_text(&mut self) {
        self.close_menu();
        // While it runs, the menu offers to stop it instead.
        if matches!(
            self.stoppable,
            Some((Stoppable::Looking | Stoppable::Recognising, _))
        ) {
            self.stop_job();
            return;
        }
        if self.refuses_job(Reads::Edition) {
            return;
        }
        // Asked of the document, not of `standing`, which says "signed"
        // only of a document it would write into.
        if let Some(refused) = crate::ocr::refused(&*self.document) {
            self.notice = refused;
            return;
        }
        let document = self.document.clone();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (stopping, stopped) = (Arc::clone(&stop), Arc::clone(&stop));
        let taken = self.on_thread_reading(
            move || crate::ocr::has_scans(&*document, &stopping),
            move |viewer, scans| match scans {
                // Stop came after the thread had looked.
                Ok(_) if stopped.load(std::sync::atomic::Ordering::Relaxed) => {
                    viewer.notice = crate::ocr::STOPPED.into()
                }
                Ok(true) => {
                    let path = viewer.document.path();
                    let suggested = crate::arrange::beside(path, "searchable");
                    (viewer.choose).ask(Choosing::SaveRecognised, Some(suggested));
                }
                Ok(false) => viewer.notice = crate::ocr::NO_SCANS.into(),
                Err(said) => viewer.notice = said,
            },
        );
        if taken {
            let says = "Looking for scanned pages…";
            self.long_job(Stoppable::Looking, stop, says.into());
        }
    }

    /// The words found on a thread, a page at a time, and then the copy
    /// written to `to` on another. The notice says which page it has come to.
    fn write_recognised(&mut self, to: String) {
        let document = self.document.clone();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (stopping, stopped) = (Arc::clone(&stop), Arc::clone(&stop));
        let post = self.post.clone();
        let at = move |page| {
            post.send(crate::emit::News {
                event: Event::Recognising(page),
                target: None,
            })
        };
        let taken = self.on_thread_reading(
            move || crate::ocr::recognise_telling(&*document, &stopping, at),
            move |viewer, found| match found {
                Err(said) => viewer.notice = said,
                Ok(_) if stopped.load(std::sync::atomic::Ordering::Relaxed) => {
                    viewer.notice = crate::ocr::STOPPED.into()
                }
                Ok(found) if found.pages.iter().all(|(_, words)| words.is_empty()) => {
                    viewer.notice = match found.failed {
                        0 => crate::ocr::nothing_found(&found).into(),
                        1 => "No text was recognised, and 1 page could not be read.".into(),
                        n => format!("No text was recognised, and {n} pages could not be read."),
                    }
                }
                Ok(found) => viewer.write_recognised_copy(found, to),
            },
        );
        if taken {
            let says = "Recognising the text of the scanned pages…";
            self.long_job(Stoppable::Recognising, stop, says.into());
        }
    }

    /// The copy itself, from the file the words were found in. A file
    /// changed on disk since then is not written from, since the words may
    /// be in other places on its pages.
    fn write_recognised_copy(&mut self, found: crate::ocr::Found, to: String) {
        let failed = found.failed;
        let found = found.pages;
        let pages = found.iter().filter(|(_, words)| !words.is_empty()).count();
        let from = self.document.path().to_string();
        let read = self.document.stamp();
        let saving = format!("Saving {}…", crate::store::file_name(&to));
        let taken = self.on_thread(
            {
                let to = to.clone();
                move || crate::ocr::write(&from, read, &found, &to, false)
            },
            move |viewer, saved| match saved {
                Ok(()) => {
                    let name = crate::store::file_name(&to);
                    let mut said = match pages {
                        1 => format!("Saved {name}, with the text of 1 page recognised."),
                        n => format!("Saved {name}, with the text of {n} pages recognised."),
                    };
                    match failed {
                        0 => {}
                        1 => said.push_str(" 1 page could not be read."),
                        n => said.push_str(&format!(" {n} pages could not be read.")),
                    }
                    viewer.offer_open(said, to.clone());
                }
                Err(said) => viewer.notice = said,
            },
        );
        if taken {
            self.say_progress(saving);
        }
    }
}
