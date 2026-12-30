//! The Viewer and the page organiser: opening it, its keys, the drag, the
//! file dialogs, and saving. [`crate::organiser`] holds the draft.

use super::pages::{same_file, NO_CHAPTERS};
use super::*;
use crate::arrange::{Edit, Layout};
use crate::layout::Size;
use crate::organiser::BLANK;
use crate::organiser::{Organiser, Popup, Source};

/// How far a pressed page moves before it is a drag rather than a click,
/// in pixels.
const DRAG_THRESHOLD: f64 = 6.0;

/// How near the top or bottom of the grid the pointer has to be for a drag
/// to scroll it, in pixels.
const EDGE: f64 = 40.0;

/// A file opened for the organiser on a thread: the file, where its pages
/// are read from, the document, and the PDF made from a picture, if it is
/// one.
type Taken = (String, String, Arc<dyn PageSource>, Option<Made>);

/// A PDF made for the organiser in the temporary directory. It is removed
/// when it is dropped before a source takes it over, as it is when the
/// window goes while the file is being made.
struct Made(Option<String>);

impl Made {
    /// Handed to the source that removes the file when it goes.
    fn taken(mut self) -> bool {
        self.0 = None;
        true
    }
}

impl Drop for Made {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// The path and password of the window's document, when the draft takes
/// pages from it, and every file the draft reads.
type Reads = (
    Option<(String, Option<String>)>,
    Vec<String>,
    Vec<(String, Option<crate::render::Stamp>)>,
);

impl Viewer {
    /// How large the organiser draws its pages: a setting.
    fn organiser_size(&self) -> f64 {
        match self.store.number("arrange_size") {
            size if size > 0.0 => size.clamp(crate::organiser::SMALLEST, crate::organiser::LARGEST),
            _ => 180.0,
        }
    }

    /// The organiser's grid: the window under its bar.
    fn organiser_room(&self) -> (f64, f64) {
        (
            self.window_width,
            (self.window_height - crate::organiser::BAR).max(100.0),
        )
    }

    /// An organiser for the window as it is, with the pages of `sources`.
    fn new_organiser(&self, sources: Vec<Source>) -> Organiser {
        let (width, height) = self.organiser_room();
        let mut organiser = Organiser::new(sources, width, height, self.organiser_size());
        organiser.call_by(self.numbering_printed());
        organiser
    }

    /// "Arrange pages…": the organiser on the document, with `page` (one-
    /// based) selected and in view.
    pub fn open_organiser(&mut self, page: usize) {
        self.close_menu();
        if self.empty() || self.organiser.is_some() {
            return;
        }
        // Words typed into a form field or a comment are written first. The
        // organiser keeps every press from the page, so they would not be
        // written while it is open, and its save would close the field.
        if self.keeps_typed_words() {
            return;
        }
        // An organiser opened while a write goes into the document would be
        // put away, with anything put into it, when the write lands.
        if self.writing.is_some() {
            self.busy();
            return;
        }
        // The document being opened would take this one's place under the
        // organiser, and Save would write this one's pages into it.
        if self.opening.is_some() {
            self.notice = "This window is still opening a document. Try again when it has.".into();
            return;
        }
        let own = Source::new(
            self.document.path().to_string(),
            self.document.path().to_string(),
            true,
            self.document.password().map(str::to_string),
            self.document.clone(),
            Chosen::new(self.palette()),
            false,
        );
        let mut organiser = self.new_organiser(vec![own]);
        if (1..=organiser.sheets.len()).contains(&page) {
            organiser.open_at(page - 1);
        }
        // Areas boxed to black out, or a drawing the document refused.
        self.drawing = None;
        self.organiser = Some(organiser);
    }

    /// "Combine files…": the organiser with nothing in it, and the files
    /// asked for at once.
    pub fn combine_files(&mut self) {
        self.close_menu();
        // The files would be refused once they were chosen.
        if self.refuses_job(super::Reads::Nothing) {
            return;
        }
        self.organiser = Some(self.new_organiser(Vec::new()));
        self.choose.ask(Choosing::AddFiles, None);
    }

    pub fn add_files(&mut self) {
        if self.refuses_job(super::Reads::Nothing) {
            return;
        }
        self.choose.ask(Choosing::AddFiles, None);
    }

    /// The organiser goes. With changes in it, it asks first.
    pub fn close_organiser(&mut self) {
        self.discarding(|_| {});
    }

    /// The organiser goes and `then` is done. A draft with changes in it
    /// asks first, and nothing happens if the reader keeps arranging. A
    /// draft being saved stays until it is, so that a failed save can still
    /// give it back.
    pub(super) fn discarding(&mut self, then: impl FnOnce(&mut Viewer) + 'static) {
        self.keep_typed_name();
        let saving = (self.organiser.as_ref())
            .is_some_and(|o| o.busy || (o.own().is_some() && self.writing.is_some()));
        if saving {
            self.notice = self.why_busy().into();
            return;
        }
        if !self.organiser.as_ref().is_some_and(|o| o.changed()) {
            self.organiser = None;
            then(self);
            return;
        }
        self.asking = Some(Asking {
            title: "Close without saving?".into(),
            says: "The pages as they are arranged here are not saved anywhere yet.".into(),
            go: "Close without saving",
            of_document: false,
            other: Other::Keep("Keep arranging"),
            then: Box::new(move |viewer| {
                viewer.organiser = None;
                then(viewer);
            }),
        });
    }

    /// Escape in the organiser: a menu or field, then a drag, then the
    /// selection, and then the organiser itself.
    pub fn organiser_escape(&mut self) {
        let Some(organiser) = self.organiser.as_mut() else {
            return;
        };
        if organiser.popup.take().is_some() {
            return;
        }
        if organiser.drag.take().is_some() {
            organiser.press = None;
            organiser.roll = None;
            organiser.dragged = true;
            return;
        }
        if !organiser.picked.is_empty() {
            organiser.picked.clear();
            return;
        }
        self.close_organiser();
    }

    /// Answer `action` in the organiser, if it is one of the organiser's.
    pub fn organiser_action(&mut self, action: Action) -> bool {
        if action != Action::Dismiss {
            self.keep_typed_name();
        }
        let Some(organiser) = self.organiser.as_mut() else {
            return false;
        };
        match action {
            Action::Dismiss => self.organiser_escape(),
            Action::SelectPage => organiser.pick_all(),
            Action::RemovePages => self.remove_sheets(),
            // The organiser shows pages as the file has them, so the keys
            // that turn the view turn the selected pages there instead.
            Action::TurnPagesLeft | Action::RotateLeft => self.turn_sheets(-1),
            Action::TurnPagesRight | Action::RotateRight => self.turn_sheets(1),
            Action::DuplicatePages => self.duplicate_sheets(),
            Action::ZoomIn => self.grow_sheets(true),
            Action::ZoomOut => self.grow_sheets(false),
            // The keys that scroll the document scroll the grid.
            Action::ScrollDown => organiser.scroll_by(LINE),
            Action::ScrollUp => organiser.scroll_by(-LINE),
            Action::HalfScreenDown => organiser.scroll_by((organiser.height - OVERLAP) / 2.0),
            Action::HalfScreenUp => organiser.scroll_by((OVERLAP - organiser.height) / 2.0),
            Action::ScreenDown => organiser.scroll_by(organiser.height - OVERLAP),
            Action::ScreenUp => organiser.scroll_by(OVERLAP - organiser.height),
            Action::FirstPage => organiser.scroll = 0.0,
            Action::LastPage => organiser.scroll = organiser.max_scroll(),
            Action::Undo if !organiser.busy && !organiser.reading => {
                organiser.undo();
            }
            Action::Redo if !organiser.busy && !organiser.reading => {
                organiser.redo();
            }
            Action::Undo | Action::Redo => {}
            _ => return false,
        }
        true
    }

    /// Whether the organiser hears the window's keys: it is open, and no
    /// question or Settings is over it.
    pub fn organiser_hears(&self) -> bool {
        self.organiser.is_some() && self.asking.is_none() && self.pane.is_none()
    }

    /// A key the organiser answers before the keymap sees it: the arrows
    /// move the selection, and with Shift grow it; Enter is "Save as…".
    /// Answers whether the key was one of those. A field that has the
    /// keyboard keeps these keys itself, so they never arrive here.
    pub fn organiser_key(&mut self, key: &Key, shift: bool) -> bool {
        let Some(organiser) = self.organiser.as_mut() else {
            return false;
        };
        // The Split and Select menus have the keyboard. A page's menu goes
        // away; its page field keeps the keys it is typed with itself, so
        // they never arrive here.
        match organiser.popup {
            None | Some(Popup::Sheet(..)) => {}
            Some(_) => return false,
        }
        let (dx, dy) = match key {
            Key::ArrowLeft => (-1, 0),
            Key::ArrowRight => (1, 0),
            Key::ArrowUp => (0, -1),
            Key::ArrowDown => (0, 1),
            // With a page's menu open and none of its items focused, Enter
            // is not about saving.
            Key::Enter if organiser.popup.is_some() => return true,
            Key::Enter => {
                self.save_arranged();
                return true;
            }
            _ => return false,
        };
        organiser.popup = None;
        if let Some(to) = organiser.step_to(dx, dy, shift) {
            organiser.reveal(to);
        }
        true
    }

    /// Whether the draft is being saved, into a new file or into the
    /// document, or its chapters read, which it then says: the draft does
    /// not change until then, since a page added or moved meanwhile would go
    /// with the organiser, or be cut in the wrong place.
    fn saving_pages(&mut self) -> bool {
        let busy = (self.organiser.as_ref())
            .is_some_and(|o| o.busy || o.reading || (o.own().is_some() && self.writing.is_some()));
        if busy {
            self.notice = self.why_busy().into();
        }
        busy
    }

    /// A file's name being typed is kept, as Enter keeps it. Only Escape
    /// drops it.
    fn keep_typed_name(&mut self) {
        if matches!(
            self.organiser.as_ref().and_then(|o| o.popup.as_ref()),
            Some(Popup::Name(_))
        ) {
            self.name_section();
        }
    }

    /// Whatever is open over the grid is put away.
    pub fn close_popup(&mut self) {
        self.keep_typed_name();
        if let Some(organiser) = self.organiser.as_mut() {
            organiser.popup = None;
        }
    }

    /// `popup` opened, or put away if it was the one open.
    pub fn toggle_popup(&mut self, popup: Popup) {
        self.keep_typed_name();
        if let Some(organiser) = self.organiser.as_mut() {
            organiser.popup = match organiser.popup == Some(popup.clone()) {
                true => None,
                false => Some(popup),
            };
        }
    }

    /// How "Save as…" puts the pages on the sheets of the new file.
    pub fn lay_out_sheets(&mut self, layout: crate::arrange::Layout) {
        if let Some(organiser) = self.organiser.as_mut() {
            organiser.layout = layout;
            organiser.popup = None;
        }
    }

    /// A right-click on page `at`: its menu, over the selection, which
    /// becomes that page alone unless it is part of it.
    pub fn open_sheet_menu(&mut self, at: usize, pointer: (f64, f64)) {
        self.keep_typed_name();
        if let Some(organiser) = self.organiser.as_mut() {
            organiser.press = None;
            organiser.own_selection();
            if !organiser.picked.contains(&at) {
                organiser.click(at, false, false);
            }
            organiser.popup = Some(Popup::Sheet(at, pointer));
        }
    }

    /// A page's menu asked for with a key: at the middle of the first page
    /// selected, which is brought into view.
    pub fn open_picked_menu(&mut self) {
        let Some(organiser) = self.organiser.as_mut() else {
            return;
        };
        let Some(&at) = organiser.picked.first() else {
            return;
        };
        organiser.reveal(at);
        let place = organiser.grid.places[at];
        let down = place.y + place.height / 2.0 - organiser.scroll;
        let middle = (place.x + place.width / 2.0, crate::organiser::BAR + down);
        self.open_sheet_menu(at, middle);
    }

    /// A double-click on page `at`: the reader goes to it. A draft with
    /// changes in it asks first, as closing does.
    pub fn read_sheet(&mut self, at: usize) {
        let Some(organiser) = self.organiser.as_ref() else {
            return;
        };
        let Some(own) = organiser.own() else {
            return;
        };
        let Some(sheet) = organiser.sheets.get(at).filter(|sheet| sheet.source == own) else {
            return;
        };
        let page = sheet.page + 1;
        self.discarding(move |viewer| viewer.go_to_page(page));
    }

    /// The Select menu: every page, or the odd or even ones.
    pub fn pick_sheets(&mut self, odd: Option<bool>) {
        if let Some(organiser) = self.organiser.as_mut() {
            organiser.popup = None;
            match odd {
                None => organiser.pick_all(),
                Some(odd) => organiser.pick_parity(odd),
            }
        }
    }

    /// "Pages …" in the Select menu: the pages typed.
    pub fn pick_typed_sheets(&mut self) {
        let Some(organiser) = self.organiser.as_mut() else {
            return;
        };
        let typed = organiser.typed.clone();
        match organiser.pick_typed(&typed) {
            Ok(()) => {
                organiser.popup = None;
                if let Some(&first) = organiser.picked.first() {
                    organiser.reveal(first);
                }
            }
            Err(missing) => self.notice = no_such_pages(&missing, "select"),
        }
    }

    /// "Keep only" beside the pages typed in the Select menu: the draft
    /// becomes those pages.
    pub fn keep_typed_sheets(&mut self) {
        if self.saving_pages() {
            return;
        }
        let Some(organiser) = self.organiser.as_mut() else {
            return;
        };
        let typed = organiser.typed.clone();
        match organiser.pick_typed(&typed) {
            Ok(()) => {
                organiser.popup = None;
                organiser.keep_only();
            }
            Err(missing) => self.notice = no_such_pages(&missing, "keep"),
        }
    }

    /// The page typed in a page's menu: the selection moves there.
    pub fn move_typed_sheets(&mut self) {
        if self.saving_pages() {
            return;
        }
        let Some(organiser) = self.organiser.as_mut() else {
            return;
        };
        let to = organiser.page_called(&organiser.moving_to);
        if to.is_some_and(|at| organiser.move_to_page(at + 1)) {
            organiser.popup = None;
            organiser.moving_to.clear();
            if let Some(&first) = organiser.picked.first() {
                organiser.reveal(first);
            }
        } else if let Some((first, last)) = organiser.moves_between() {
            // Pages taken out leave gaps in the numbers, so one between the
            // two can be missing.
            let missing = match organiser.moving_to.trim() {
                typed if to.is_none() && !typed.is_empty() => {
                    format!("There is no page {typed} here. ")
                }
                _ => String::new(),
            };
            self.notice =
                format!("{missing}Type the page to move them to, from {first} to {last}.");
        }
    }

    /// A click on a file's heading: a field with its name.
    pub fn open_name_field(&mut self, first: usize) {
        self.keep_typed_name();
        if let Some(organiser) = self.organiser.as_mut() {
            organiser.naming = (organiser.sheets.get(first))
                .and_then(|sheet| sheet.begins.clone())
                .unwrap_or_default();
            organiser.popup = Some(Popup::Name(first));
        }
    }

    /// Enter in that field: the name typed.
    pub fn name_section(&mut self) {
        if self.saving_pages() {
            return;
        }
        if let Some(organiser) = self.organiser.as_mut() {
            if let Some(Popup::Name(first)) = organiser.popup.take() {
                let name = organiser.naming.clone();
                organiser.name(first, &name);
            }
        }
    }

    pub fn duplicate_sheets(&mut self) {
        if self.saving_pages() {
            return;
        }
        if let Some(organiser) = self.organiser.as_mut() {
            organiser.popup = None;
            organiser.duplicate();
        }
    }

    pub fn keep_sheets(&mut self) {
        if self.saving_pages() {
            return;
        }
        if let Some(organiser) = self.organiser.as_mut() {
            organiser.popup = None;
            organiser.keep_only();
        }
    }

    pub fn reverse_sheets(&mut self) {
        if self.saving_pages() {
            return;
        }
        if let Some(organiser) = self.organiser.as_mut() {
            organiser.popup = None;
            organiser.reverse();
        }
    }

    pub fn interleave_sheets(&mut self) {
        if self.saving_pages() {
            return;
        }
        if let Some(organiser) = self.organiser.as_mut() {
            organiser.popup = None;
            organiser.interleave();
        }
    }

    /// Files dropped on the window: the organiser opens if it is not open,
    /// on the document if there is one, and the files go into it together.
    pub fn take_dropped(&mut self, paths: Vec<String>) {
        if self.saving_pages() {
            return;
        }
        // The answer could put the draft away, and the files with it.
        if self.asking.is_some() {
            self.notice = "Answer the question first, and then drop the files again.".into();
            return;
        }
        if self.organiser.is_none() {
            if self.empty() {
                self.organiser = Some(self.new_organiser(Vec::new()));
            } else {
                self.open_organiser(self.page());
            }
        }
        self.take_files(paths);
    }

    /// "Add a blank page after", from the menu of page `at`: a page put in
    /// after the selection, the size of the page it follows, as it is shown.
    pub fn add_blank(&mut self, at: usize) {
        if self.saving_pages() {
            return;
        }
        let Some(organiser) = self.organiser.as_mut() else {
            return;
        };
        organiser.popup = None;
        let follows = organiser.picked.last().copied().unwrap_or(at);
        let Some(sheet) = organiser.sheets.get(follows) else {
            return;
        };
        let size = organiser.sources[sheet.source].document.size_of(sheet.page);
        let (width, height) = match sheet.turn % 2 {
            0 => (size.width, size.height),
            _ => (size.height, size.width),
        };
        // A blank page of this size made before is a source already, and
        // another page of it is enough.
        let same =
            |size: Size| (size.width - width).abs() < 0.5 && (size.height - height).abs() < 0.5;
        let blank = (organiser.sources.iter())
            .position(|source| source.file == BLANK && same(source.document.size_of(0)));
        if let Some(blank) = blank {
            organiser.add_from(blank);
            return;
        }
        let palette = self.palette();
        let taken = self.on_thread_without_document(
            move || made_for_organiser(crate::arrange::blank_pdf(width, height), BLANK),
            move |viewer, opened| {
                let Some(organiser) = viewer.organiser.as_mut().filter(|o| o.adding) else {
                    opened.into_iter().for_each(let_go);
                    return;
                };
                organiser.adding = false;
                match opened {
                    Ok((file, path, document, made)) => {
                        let mut source = Source::new(
                            file,
                            path,
                            false,
                            None,
                            document,
                            Chosen::new(palette),
                            made.is_some_and(Made::taken),
                        );
                        source.name = "Blank page".into();
                        organiser.add(vec![source]);
                    }
                    Err(said) => viewer.notice = said,
                }
            },
        );
        if let Some(organiser) = self.organiser.as_mut().filter(|_| taken) {
            organiser.adding = true;
        }
    }

    /// Keep the grid fitted to the window.
    pub(super) fn relay_organiser(&mut self) {
        let (width, height) = self.organiser_room();
        if let Some(organiser) = self.organiser.as_mut() {
            if organiser.width != width || organiser.height != height {
                organiser.resize(width, height);
            }
        }
    }

    pub fn scroll_organiser(&mut self, delta: f64) {
        if let Some(organiser) = self.organiser.as_mut() {
            organiser.scroll_by(delta);
        }
    }

    /* ---------------------------------------------------------- editing */

    /// A click on page `at` of the grid, unless it is the release that ended
    /// a drag. The keys and the right-click select pages through
    /// [`Organiser::click`], so that a drag before them does not matter.
    pub fn click_sheet(&mut self, at: usize, adding: bool, extending: bool) {
        if let Some(organiser) = self.organiser.as_mut() {
            if !std::mem::take(&mut organiser.dragged) {
                organiser.click(at, adding, extending);
            }
        }
    }

    pub fn remove_sheets(&mut self) {
        if self.saving_pages() {
            return;
        }
        if let Some(organiser) = self.organiser.as_mut() {
            if !organiser.remove() {
                self.notice = "A document needs at least one page.".into();
            }
        }
    }

    pub fn turn_sheets(&mut self, quarters: i32) {
        if self.saving_pages() {
            return;
        }
        // A page's menu stays open for this, unlike for the rest of what is
        // in it, since a page upside down is turned twice.
        if let Some(organiser) = self.organiser.as_mut() {
            organiser.turn(quarters);
        }
    }

    pub fn cut_sheets(&mut self) {
        if self.saving_pages() {
            return;
        }
        if let Some(organiser) = self.organiser.as_mut() {
            organiser.popup = None;
            organiser.cut();
        }
    }

    pub fn join_sheets(&mut self, first: usize) {
        self.keep_typed_name();
        if self.saving_pages() {
            return;
        }
        if let Some(organiser) = self.organiser.as_mut() {
            organiser.join(first);
        }
    }

    pub fn grow_sheets(&mut self, larger: bool) {
        if let Some(organiser) = self.organiser.as_mut() {
            let size = organiser.grow(larger);
            self.store.set(vec![("arrange_size".into(), json!(size))]);
        }
    }

    /// "Every … pages": the number typed.
    pub fn split_every(&mut self) {
        if self.saving_pages() {
            return;
        }
        let Some(organiser) = self.organiser.as_mut() else {
            return;
        };
        match organiser.every.trim().parse::<usize>() {
            // The files there are would become one again, which is no split.
            Ok(every) if every >= organiser.pages() => {
                self.notice = match organiser.pages() {
                    1 => "There is only 1 page here.".into(),
                    n => format!("There are only {n} pages here. Type a smaller number."),
                };
            }
            Ok(every) if every > 0 => {
                organiser.popup = None;
                organiser.split_every(every);
            }
            _ => self.notice = "Type how many pages each file has, like 10.".into(),
        }
    }

    /// "At each chapter": whether a chapter's first page also ends the
    /// chapter before is read off the pages' text on a thread, and the
    /// draft is cut when it has been.
    pub fn split_at_chapters(&mut self) {
        if self.saving_pages() {
            return;
        }
        let Some(organiser) = self.organiser.as_mut() else {
            return;
        };
        organiser.popup = None;
        let split: Vec<_> = (organiser.with_chapters().into_iter())
            .map(|at| {
                let source = &organiser.sources[at];
                (at, source.document.clone(), source.chapters.clone())
            })
            .collect();
        if split.is_empty() {
            self.notice = NO_CHAPTERS.into();
            return;
        }
        organiser.reading = true;
        let taken = self.on_thread(
            move || {
                (split.into_iter())
                    .map(|(at, document, chapters)| {
                        (at, crate::arrange::cuts(&*document, chapters))
                    })
                    .collect::<Vec<_>>()
            },
            |viewer, chapters| {
                // An organiser closed meanwhile, or opened again since, is
                // not the one that asked.
                if let Some(organiser) = viewer.organiser.as_mut().filter(|o| o.reading) {
                    organiser.reading = false;
                    organiser.split_at(&chapters);
                }
            },
        );
        if !taken {
            if let Some(organiser) = self.organiser.as_mut() {
                organiser.reading = false;
            }
        }
    }

    /// The files "Add files…" asked for, opened on a thread and added to
    /// the draft. A picture is made into a PDF of one page first.
    pub(super) fn take_files(&mut self, paths: Vec<String>) {
        if self.saving_pages() {
            return;
        }
        if self.organiser.is_none() {
            return;
        }
        let taken = self.on_thread_without_document(
            move || {
                // Asked of every file at once, so that the wait that tells a
                // whole file from one being written is one wait.
                let whole = crate::watch::all_whole(
                    &paths
                        .iter()
                        .map(|path| std::path::Path::new(path.as_str()))
                        .collect::<Vec<_>>(),
                );
                (paths.iter().zip(whole))
                    .map(|(path, whole)| open_for_organiser(path, whole))
                    .collect::<Vec<Result<Taken, String>>>()
            },
            |viewer, opened| {
                let palette = viewer.palette();
                let Some(organiser) = viewer.organiser.as_mut().filter(|o| o.adding) else {
                    opened.into_iter().flatten().for_each(let_go);
                    return;
                };
                organiser.adding = false;
                let mut refused = Vec::new();
                let mut sources = Vec::new();
                for opened in opened {
                    match opened {
                        Ok((file, path, document, made)) => sources.push(Source::new(
                            file,
                            path,
                            false,
                            None,
                            document,
                            Chosen::new(palette),
                            made.is_some_and(Made::taken),
                        )),
                        Err(said) => refused.push(said),
                    }
                }
                // Every file chosen together is selected together.
                if !sources.is_empty() {
                    organiser.add(sources);
                    if let Some(&first) = organiser.picked.first() {
                        organiser.reveal(first);
                    }
                }
                if !refused.is_empty() {
                    viewer.notice = refused.join(" ");
                }
            },
        );
        if let Some(organiser) = self.organiser.as_mut().filter(|_| taken) {
            organiser.adding = true;
        }
    }

    /* ------------------------------------------------------ the drag */

    pub fn press_sheet(&mut self, at: usize, pointer: (f64, f64)) {
        if let Some(organiser) = self.organiser.as_mut() {
            organiser.dragged = false;
            organiser.press = Some((at, pointer));
        }
    }

    pub fn pressed_on_sheet(&self) -> bool {
        self.organiser.as_ref().is_some_and(|o| o.press.is_some())
    }

    /// The pointer carried with a page pressed. Past a few pixels the pages
    /// lift, and where they would land is worked out from the grid; near
    /// the top or bottom of the grid, the grid scrolls.
    pub fn drag_sheets(&mut self, pointer: (f64, f64)) {
        let bottom = self.window_height;
        let Some(organiser) = self.organiser.as_mut() else {
            return;
        };
        let Some((at, from)) = organiser.press else {
            return;
        };
        if organiser.drag.is_none() {
            if (pointer.0 - from.0).hypot(pointer.1 - from.1) < DRAG_THRESHOLD {
                return;
            }
            if !organiser.picked.contains(&at) {
                organiser.click(at, false, false);
            }
        }
        let inside = pointer.1 >= crate::organiser::BAR && pointer.1 <= bottom;
        let landing = inside.then(|| {
            organiser.grid.landing(
                pointer.0,
                pointer.1 - crate::organiser::BAR + organiser.scroll,
            )
        });
        organiser.drag = Some(crate::organiser::Drag {
            at: pointer,
            landing,
        });
        if organiser.roll.is_none() && self.sheet_speed().is_some() {
            self.sheet_rolls += 1;
            if let Some(organiser) = self.organiser.as_mut() {
                organiser.roll = Some(self.sheet_rolls);
            }
            crate::emit::after(
                STILL_TICK,
                self.post.clone(),
                crate::emit::Event::SheetTick(self.sheet_rolls),
            );
        }
    }

    /// How far the grid scrolls in one step under a drag held at its edge.
    fn sheet_speed(&self) -> Option<f64> {
        let y = self.organiser.as_ref()?.drag.as_ref()?.at.1;
        let (top, bottom) = (crate::organiser::BAR, self.window_height);
        let past = if y < top + EDGE {
            y - top - EDGE
        } else if y > bottom - EDGE {
            y - bottom + EDGE
        } else {
            return None;
        };
        Some((past * 0.4).clamp(-24.0, 24.0))
    }

    /// One step of that clock. Answers whether it goes on.
    pub fn roll_sheets(&mut self, token: u64) -> bool {
        let rolling = self
            .organiser
            .as_ref()
            .is_some_and(|o| o.roll == Some(token));
        let speed = rolling.then(|| self.sheet_speed()).flatten();
        let at = (self.organiser.as_ref())
            .and_then(|o| o.drag.as_ref())
            .map(|drag| drag.at);
        let (Some(speed), Some(at)) = (speed, at) else {
            if let Some(organiser) = self.organiser.as_mut().filter(|o| o.roll == Some(token)) {
                organiser.roll = None;
            }
            return false;
        };
        self.scroll_organiser(speed);
        self.drag_sheets(at);
        true
    }

    /// The button came up where the window did not hear it, beyond its
    /// edge, so the pages being dragged go back where they were.
    pub(super) fn sheets_let_go_outside(&mut self) {
        if let Some(drag) = (self.organiser.as_mut()).and_then(|o| o.drag.as_mut()) {
            drag.landing = None;
        }
    }

    /// The pages let go of: they move to where the line is. Let go outside
    /// the grid, they stay where they were.
    pub(super) fn drop_sheets(&mut self) {
        let Some(organiser) = self.organiser.as_mut() else {
            return;
        };
        organiser.press = None;
        organiser.roll = None;
        let Some(drag) = organiser.drag.take() else {
            return;
        };
        organiser.dragged = true;
        if let Some((before, leads)) = drag
            .landing
            .filter(|_| !organiser.busy && !organiser.reading)
        {
            organiser.move_to(before, leads);
        }
    }

    /* ----------------------------------------------------------- saving */

    /// "Save as…": one file, or a folder for several.
    pub fn save_arranged(&mut self) {
        if self.waits_for_reload() {
            return;
        }
        if self.organiser.as_ref().is_some_and(|o| o.busy || o.reading) {
            return;
        }
        // Asked before the dialog, which would otherwise be answered with
        // a refusal: a file may still be being added.
        if self.refuses_job(super::Reads::Document) {
            return;
        }
        let Some(organiser) = self.organiser.as_ref() else {
            return;
        };
        if organiser.sheets.is_empty() {
            return;
        }
        // A new file has no password, even when its pages come from a
        // document that opens only with one.
        let locked =
            (drawn_from(organiser).into_iter()).any(|at| organiser.sources[at].password.is_some());
        if !locked {
            self.choose_where_to_save();
            return;
        }
        let says = match organiser.parts().len() {
            1 => "The new file",
            _ => "Each new file",
        };
        self.asking = Some(Asking {
            title: "Save without a password?".into(),
            says: format!(
                "This document opens only with a password. {says} opens without one, so \
                 anybody who has it can read these pages."
            ),
            go: "Save without a password",
            of_document: true,
            other: Other::Keep("Cancel"),
            then: Box::new(|viewer| viewer.choose_where_to_save()),
        });
    }

    /// The dialog that asks where the draft is saved.
    fn choose_where_to_save(&mut self) {
        let Some(organiser) = self.organiser.as_ref() else {
            return;
        };
        if organiser.parts().len() > 1 {
            self.choose.ask(Choosing::SaveParts, None);
            return;
        }
        let files = drawn_from(organiser);
        let named = named_after(organiser);
        let distinct: std::collections::BTreeSet<&str> = (files.iter())
            .map(|&at| organiser.sources[at].file.as_str())
            .collect();
        let how = match distinct.len() {
            0 | 1 => "arranged",
            _ => "combined",
        };
        let how = match organiser.layout {
            Layout::One => how,
            Layout::Two => "two to a sheet",
            Layout::Booklet => "booklet",
        };
        let suggested = named.map(|at| crate::arrange::beside(&organiser.sources[at].file, how));
        self.choose.ask(Choosing::SaveArranged, suggested);
    }

    /// Whether the draft takes pages from the window's document while it
    /// is reloaded, and says so. The draft's pages are those of the file
    /// that is going, and the file on disk is already the new one.
    fn waits_for_reload(&mut self) -> bool {
        let waits = self.reloading && (self.organiser.as_ref()).is_some_and(|o| o.own().is_some());
        if waits {
            self.notice = Self::RELOADING.into();
        }
        waits
    }

    /// What `assemble` needs to read the window's document, if the draft
    /// takes pages from it, and every file the draft reads.
    fn organiser_reads(&mut self) -> Option<Reads> {
        if self.waits_for_reload() {
            return None;
        }
        let organiser = self.organiser.as_ref()?;
        let document = (organiser.own()).map(|own| {
            let source = &organiser.sources[own];
            (source.path.clone(), source.password.clone())
        });
        let files = organiser.sources.iter().map(|s| s.file.clone()).collect();
        let drafted = (organiser.sources.iter())
            .map(|source| (source.path.clone(), source.document.stamp()))
            .collect();
        Some((document, files, drafted))
    }

    /// The draft written to a new file at `to`.
    pub(super) fn write_arranged(&mut self, to: String) {
        let Some((document, files, drafted)) = self.organiser_reads() else {
            return;
        };
        let Some(organiser) = self.organiser.as_mut() else {
            return;
        };
        let sheets = organiser.arranged(0..organiser.sheets.len());
        let layout = organiser.layout;
        let count = layout.sheets(sheets.len()).len();
        organiser.busy = true;
        let taken = self.on_thread(
            {
                let to = to.clone();
                move || {
                    if files.iter().any(|file| same_file(file, &to)) {
                        return Err("Choose a new name. The pages cannot be saved over a \
                                    file they come from."
                            .to_string());
                    }
                    let document = (document.as_ref()).map(|(p, w)| (p.as_str(), w.as_deref()));
                    crate::arrange::assemble_drafted(document, &sheets, layout, &to, &drafted)
                }
            },
            move |viewer, saved| match saved {
                Ok(lost) => {
                    // An organiser opened since, after the document changed
                    // on disk, is not the one that saved.
                    if viewer.organiser.as_ref().is_some_and(|o| o.busy) {
                        viewer.organiser = None;
                    }
                    let name = crate::store::file_name(&to);
                    let pages = if count == 1 { "page" } else { "pages" };
                    let lost = left_behind(lost);
                    // A window with nothing in it opens the new file, which
                    // says what happened by itself, but not what was lost.
                    if viewer.empty() {
                        if !lost.is_empty() {
                            let to = crate::config::absolute(&to);
                            viewer.said_once_open = Some((to, format!("Saved {name}.{lost}")));
                        }
                        viewer.open_here(&to);
                    } else {
                        let said = format!("Saved {name}, {count} {pages}.{lost}");
                        viewer.offer_open(said, to);
                    }
                }
                Err(said) => {
                    if let Some(organiser) = viewer.organiser.as_mut() {
                        organiser.busy = false;
                    }
                    viewer.notice = said;
                }
            },
        );
        if !taken {
            if let Some(organiser) = self.organiser.as_mut() {
                organiser.busy = false;
            }
        }
    }

    /// Every file of the draft written into `folder`, named after its
    /// chapter, or numbered. Nothing in the folder is written over.
    pub(super) fn write_parts(&mut self, folder: String) {
        let Some((document, _, drafted)) = self.organiser_reads() else {
            return;
        };
        let Some(organiser) = self.organiser.as_mut() else {
            return;
        };
        let parts = organiser.parts();
        let names = organiser.part_names();
        let named = (parts.iter()).any(|part| {
            (organiser.sheets[part.start].begins.as_ref()).is_some_and(|name| !name.is_empty())
        });
        let first = organiser.sources[named_after(organiser).unwrap_or(0)]
            .file
            .clone();
        let digits = parts.len().to_string().len();
        let written: Vec<(Vec<crate::arrange::Sheet>, String, String)> = (parts.iter().zip(&names))
            .enumerate()
            .map(|(at, (part, name))| {
                let file = match named {
                    true => {
                        let mut title = crate::arrange::file_safe(name);
                        if title.is_empty() {
                            title = "Chapter".into();
                        }
                        format!("{:0digits$}-{title}.pdf", at + 1)
                    }
                    false => crate::store::file_name(&crate::arrange::beside(&first, name)),
                };
                let to = std::path::Path::new(&folder).join(file);
                let title = organiser.sheets[part.start].begins.clone();
                (
                    organiser.arranged(part.clone()),
                    to.to_string_lossy().into_owned(),
                    title.unwrap_or_default(),
                )
            })
            .collect();
        organiser.busy = true;
        let layout = organiser.layout;
        let count = written.len();
        let into = crate::store::file_name(&folder);
        let taken = self.on_thread(
            move || {
                // A file the pages come from is in the folder too, so this
                // finds it.
                if let Some((_, taken, _)) =
                    (written.iter()).find(|(_, to, _)| std::path::Path::new(to).exists())
                {
                    return Err(format!(
                        "{} is already in that folder. Choose another folder.",
                        crate::store::file_name(taken)
                    ));
                }
                let document = (document.as_ref()).map(|(p, w)| (p.as_str(), w.as_deref()));
                let mut lost = crate::arrange::Lost::default();
                for (saved, (sheets, to, title)) in written.iter().enumerate() {
                    let title = Some(title.as_str());
                    // Never over a file, even one put in the folder while
                    // the set is written, which would then be taken away
                    // with the rest.
                    match crate::arrange::assemble_new(
                        document, sheets, layout, to, &drafted, title,
                    ) {
                        Ok(left) => lost |= left,
                        // The files written before this one go again, so
                        // that no half of the set is left in the folder and
                        // the draft can be saved into it again.
                        Err(said) => {
                            for (_, to, _) in &written[..saved] {
                                let _ = std::fs::remove_file(to);
                            }
                            return Err(said);
                        }
                    }
                }
                Ok::<_, String>(lost)
            },
            move |viewer, saved| {
                // A failure keeps the draft, so it can be saved again.
                match &saved {
                    Ok(_) if viewer.organiser.as_ref().is_some_and(|o| o.busy) => {
                        viewer.organiser = None
                    }
                    Ok(_) => {}
                    Err(_) => {
                        if let Some(organiser) = viewer.organiser.as_mut() {
                            organiser.busy = false;
                        }
                    }
                }
                viewer.notice = match saved {
                    Ok(lost) => {
                        let lost = left_behind(lost);
                        format!("Saved {count} files in {into}.{lost}")
                    }
                    Err(said) => said,
                };
            },
        );
        if !taken {
            if let Some(organiser) = self.organiser.as_mut() {
                organiser.busy = false;
            }
        }
    }

    /// Why "Save" cannot write the draft into the document, and what can:
    /// the document takes no page edit, or the draft is not one of it.
    pub fn why_not_into(&self) -> Option<String> {
        let organiser = self.organiser.as_ref()?;
        organiser.own()?;
        let why =
            (self.pages_refused()).or_else(|| Some(format!("{}.", organiser.only_new_files()?)))?;
        let label = match organiser.parts().len() {
            0 | 1 => "Save as…".to_string(),
            n => format!("Save as {n} files…"),
        };
        Some(format!("{why} Use “{label}” instead."))
    }

    /// "Save": the draft written into the document itself,
    /// with undo in the reading view.
    pub fn save_into_document(&mut self) {
        let Some(organiser) = (self.organiser.as_ref()).filter(|o| !o.busy && !o.reading) else {
            return;
        };
        if let Some(why) = self.why_not_into() {
            self.notice = why;
            return;
        }
        // A draft that differs only in a file's name writes nothing into
        // the document, so Save closes the organiser as it does unchanged.
        let edit = Edit::Arrange(organiser.arranged(0..organiser.sheets.len()));
        if edit.moves_nothing(self.document.pages()) {
            self.organiser = None;
            return;
        }
        // A file still being added would land after the draft was written.
        if self.making.is_some() {
            self.notice = Self::STILL_BUSY.into();
            return;
        }
        if self.may_edit(&edit) {
            self.edit_in_place(edit, false);
        }
    }
}

/// What the Select menu says about pages typed to `select` or `keep` that
/// are not in the draft: `missing` is the part that names none.
fn no_such_pages(missing: &str, what: &str) -> String {
    let number = missing.contains(|c: char| c.is_ascii_digit());
    match (number, missing.contains('-')) {
        (true, false) => format!("There is no page {missing} here."),
        (true, true) => format!("Pages {missing} are not all here."),
        _ => format!("Type which pages to {what}, like 3, 5-8 or 10-."),
    }
}

/// The files the draft's pages come from. A blank page comes from none,
/// and a file whose pages were all taken out does not count.
fn drawn_from(organiser: &Organiser) -> std::collections::BTreeSet<usize> {
    (organiser.sheets.iter())
        .map(|sheet| sheet.source)
        .filter(|&at| organiser.sources[at].file != BLANK)
        .collect()
}

/// The file a new file of the draft is named after: the window's document
/// if the draft has pages of it, or else the first file it has pages of.
/// A draft of blank pages only is named after the window's document, and
/// with no document there is none.
fn named_after(organiser: &Organiser) -> Option<usize> {
    let files = drawn_from(organiser);
    (organiser.own())
        .filter(|own| files.contains(own))
        .or_else(|| files.first().copied())
        .or(organiser.own())
}

/// A file added to the organiser, opened on a thread; `whole` says whether
/// it is a whole PDF (`watch::whole`). A picture is made into a PDF of one
/// page in the temporary directory, which the organiser removes when it
/// goes.
fn open_for_organiser(path: &str, whole: bool) -> Result<Taken, String> {
    let name = crate::store::file_name(path);
    let opened = |read: &str| {
        crate::render::open_with(read, None).map_err(|refused| match refused {
            crate::render::Refusal::Locked => {
                format!("{name} is encrypted, so its pages cannot be copied.")
            }
            crate::render::Refusal::Said(said) => format!("{name} could not be opened: {said}"),
        })
    };
    if whole {
        return Ok((path.to_string(), path.to_string(), opened(path)?, None));
    }
    made_for_organiser(crate::arrange::as_pdf(path), path)
}

/// `bytes`, a PDF made for the organiser, written to the temporary
/// directory and opened; the organiser removes the file when it goes.
/// `file` is what the source is said to come from.
fn made_for_organiser(bytes: Result<Vec<u8>, String>, file: &str) -> Result<Taken, String> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static MADE: AtomicUsize = AtomicUsize::new(0);
    let bytes = bytes?;
    let made = std::env::temp_dir().join(format!(
        "moonowl-{}-made-{}.pdf",
        std::process::id(),
        MADE.fetch_add(1, Ordering::Relaxed)
    ));
    crate::atomic_write(&made, &bytes)?;
    let made = made.to_string_lossy().into_owned();
    let kept = Made(Some(made.clone()));
    match crate::render::open_with(&made, None) {
        Ok(document) => Ok((file.to_string(), made, document, Some(kept))),
        Err(_) => {
            drop(kept);
            Err(format!(
                "{} could not be made into a page.",
                crate::store::file_name(file)
            ))
        }
    }
}

/// A file opened for an organiser that went before it arrived: it is put
/// down, and a PDF made for it is removed, as `Source` does when it goes.
fn let_go((_, _, document, _made): Taken) {
    document.release();
}

/// What a save says when something on the pages did not come along.
fn left_behind(lost: crate::arrange::Lost) -> String {
    let mut said = String::new();
    if lost.links {
        said += " Links to pages that were left out do not work.";
    }
    if lost.fields {
        said += " The form fields could not be brought along.";
    }
    if lost.files {
        said += " The attached files were left out.";
    }
    said
}

#[cfg(test)]
mod tests {
    use super::Made;

    /// A PDF made for the organiser is removed unless a source takes it.
    #[test]
    fn a_made_file_no_source_took_is_removed() {
        let dir = std::env::temp_dir().join(format!("moonowl-made-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        let (dropped, taken) = (dir.join("dropped.pdf"), dir.join("taken.pdf"));
        for path in [&dropped, &taken] {
            std::fs::write(path, b"%PDF-").expect("written");
        }
        drop(Made(Some(dropped.to_string_lossy().into_owned())));
        assert!(Made(Some(taken.to_string_lossy().into_owned())).taken());
        assert!(!dropped.exists() && taken.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
