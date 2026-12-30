//! The Viewer and "Compare with…": another version of the document read
//! and compared on a thread, the changes painted on the pages, and the
//! Differences tab that lists them. `crate::compare` does the comparing.

use super::*;

/// The other file, and where the document's words differ from its words.
/// Neither is taken to be the earlier one: the other file may be a later
/// version, or not a version of the document at all.
pub struct Comparing {
    /// The other file's name, as the Differences tab says it.
    pub name: String,
    /// The other file, and what it says about itself.
    other: crate::report::File,
    /// How many pages of the document have no text.
    bare: crate::compare::Bare,
    pub changes: Vec<crate::compare::Change>,
    /// The change the reader went to last, from the list.
    pub at: Option<usize>,
    /// That change in full, as the Differences tab shows it under its row.
    pub open: Option<Rc<OpenChange>>,
    /// What the Differences tab lists, made once, since the sidebar is worked
    /// out again on every scroll frame, and the number of the change it
    /// begins with.
    pub rows: Rc<Vec<ChangeRow>>,
    pub listed: usize,
    /// Each page's changes, as (change, from, to), so that drawing a page
    /// looks only at its own.
    on_page: HashMap<usize, Vec<(usize, usize, usize)>>,
}

/// A row of the Differences tab: the page (one-based), what the page is
/// called, and the words of the other file and of the document, cut short.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeRow {
    pub page: usize,
    pub label: String,
    pub there: String,
    pub here: String,
    /// Whether its words moved, rather than being only in one file.
    pub moved: bool,
}

/// The change gone to, as the Differences tab shows it in full: each side's
/// words and what its page is called.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenChange {
    pub here: String,
    pub there: String,
    pub label: String,
    pub label_there: String,
}

/// A comparison to make once the other file has opened in this window: the
/// file that opens, the file it is compared with and the password that
/// file was opened with, and the place in it of the change to go to. See
/// [`Viewer::swap_comparison`] and [`Viewer::show_differences`].
pub(super) struct Swap {
    open: String,
    compare_with: String,
    password: Option<String>,
    at: Option<(usize, usize, usize)>,
    /// The differences, where the two have been compared already, seen from
    /// the file that opens: they, that file, and the other one.
    found: Option<(
        Vec<crate::compare::Change>,
        crate::report::File,
        crate::report::File,
    )>,
}

/// What the reader chooses in the comparison window: the two files, and
/// the colours a report marks them in. See [`Viewer::compare_with`].
#[derive(Clone, Debug, PartialEq)]
pub struct ReportOptions {
    /// The files compared, A first and B second. A side is empty until a
    /// file is chosen for it, and either can be replaced by another file.
    pub files: [Option<ReportFile>; 2],
    /// The colours of words only in A, words only in B, and passages that
    /// moved, as hex.
    pub colours: [String; 3],
}

/// One of the two files a report compares: its path, and the password it
/// was opened with, if it has one.
#[derive(Clone, Debug, PartialEq)]
pub struct ReportFile {
    pub path: String,
    pub password: Option<String>,
}

/// Why a comparison, or a report of one, was not made.
enum Unmade {
    /// The file at this path is locked, and the password it was opened with,
    /// if any, is not the right one.
    Locked(String),
    /// What the reader is told.
    Said(String),
}

impl From<String> for Unmade {
    fn from(said: String) -> Self {
        Unmade::Said(said)
    }
}

/// The file at `path`, opened to be compared with another, or why it cannot
/// be opened.
fn open_to_compare(
    path: &str,
    password: Option<&str>,
) -> Result<Arc<dyn crate::render::PageSource>, Unmade> {
    // On Windows a file held open cannot be replaced, so there the file is
    // read into memory, and a highlight written meanwhile does not wait.
    // Elsewhere pdfium reads from the disk as it needs to, since a whole
    // book read into memory stays with the process on macOS once freed.
    let opened = match cfg!(windows) {
        true => crate::pdfium::Document::open_in_memory(path, password),
        false => crate::pdfium::Document::open_with(path, password),
    };
    let opened = opened.map(|document| Arc::new(document) as Arc<dyn crate::render::PageSource>);
    opened.map_err(|refused| match refused {
        crate::render::Refusal::Locked => Unmade::Locked(path.to_string()),
        refused => Unmade::Said(refused.to_string()),
    })
}

/// The settings that keep the report's colours, in the order of
/// [`ReportOptions::colours`].
pub(super) const REPORT_COLOURS: [&str; 3] =
    ["report_only_in_a", "report_only_in_b", "report_moved"];

/// Said when saving a comparison is stopped.
const REPORT_STOPPED: &str = "Saving the comparison was stopped, so no report was saved.";

/// How many changes the Differences tab lists at once, around the one gone
/// to. The pages show every one.
const CHANGE_ROWS: usize = 500;

/// How many characters of each side a row shows. The change gone to shows
/// all that was kept.
const ROW_SHOWN: usize = 200;

/// `words` cut short after [`ROW_SHOWN`] characters.
fn row_shown(words: &str) -> String {
    match words.char_indices().nth(ROW_SHOWN) {
        Some((at, _)) => format!("{}\u{2026}", &words[..at]),
        None => words.to_string(),
    }
}

impl Viewer {
    /// Whether `path` is the file the document is being compared with. A
    /// save must not replace it, since the report reads it again.
    pub(super) fn compared_with(&self, path: &str) -> bool {
        let key = |path: &str| crate::windows::same_file_key(&crate::config::absolute(path));
        (self.comparing.as_ref()).is_some_and(|comparing| key(&comparing.other.path) == key(path))
    }

    /// Whether the two files compared are still as they were compared.
    fn comparison_holds(&self) -> bool {
        let same = |path: &str, stamp| crate::render::stamp_of(path) == stamp;
        (self.comparing.as_ref()).is_some_and(|comparing| {
            same(&comparing.other.path, comparing.other.stamp)
                && same(self.document.path(), self.document.stamp())
        })
    }

    /// "Compare with…" in the Document menu: opens the comparison window,
    /// with the document as B and A still to be chosen.
    pub fn compare_with(&mut self) {
        self.close_menu();
        // While a comparison runs, the menu offers to stop it instead.
        if matches!(
            self.stoppable,
            Some((Stoppable::Comparing | Stoppable::Reporting, _))
        ) {
            self.stop_job();
            return;
        }
        if !self.empty() && !self.refuses_job(Reads::Edition) {
            let document = ReportFile {
                path: self.document.path().to_string(),
                password: self.document.password().map(str::to_string),
            };
            self.open_comparison([None, Some(document)]);
        }
    }

    /// "Compare documents…" on the start screen: opens the comparison
    /// window with both files still to be chosen.
    pub fn compare_documents(&mut self) {
        self.close_menu();
        self.open_comparison([None, None]);
    }

    /// The comparison window, open on `files`, in the colours of the last
    /// report saved.
    fn open_comparison(&mut self, files: [Option<ReportFile>; 2]) {
        self.report_options = Some(ReportOptions {
            files,
            colours: REPORT_COLOURS.map(|key| self.store.text(key)),
        });
    }

    /// "Show differences" in the comparison window: the two files compared
    /// in this window, with the differences on the pages and in the
    /// Differences tab. One of them must be the document in this window,
    /// or, in a window with no document, B opens in it.
    pub fn show_differences(&mut self) {
        let Some([Some(a), Some(b)]) = (self.report_options.as_ref()).map(|o| o.files.clone())
        else {
            return;
        };
        let key = crate::windows::same_file_key;
        let document = key(self.document.path());
        if self.empty() {
            if self.shown_elsewhere(&b.path) {
                self.notice = format!(
                    "{} is open in another window. Compare it there, with Compare with… in the \
                     Document menu.",
                    crate::store::file_name(&b.path)
                );
                return;
            }
            self.report_options = None;
            self.swapping = Some(Swap {
                open: b.path.clone(),
                compare_with: a.path,
                password: a.password,
                at: None,
                found: None,
            });
            self.open_here_with(&b.path, b.password.as_deref());
            if self.opening.is_none() {
                self.swapping = None;
            }
            return;
        }
        let other = if key(&b.path) == document {
            a
        } else if key(&a.path) == document {
            b
        } else {
            self.notice = format!(
                "Choose {} as A or B to see the differences in this window, or save a report \
                 of the two files.",
                crate::store::file_name(self.document.path())
            );
            return;
        };
        let options = self.report_options.take();
        // The two already compared are not compared again, unless one of
        // them has changed since.
        if !self.compared_with(&other.path) || !self.comparison_holds() {
            self.compare_going(other.path, other.password, None, options);
        }
    }

    /// The comparison window again, with what was chosen in it, and over it
    /// the question for the password of the file at `path`, which is locked.
    /// `then` goes on once it is typed ([`Self::unlock_compared`]).
    fn ask_to_compare(&mut self, path: String, options: ReportOptions, then: Compares) {
        let key = crate::windows::same_file_key;
        let wrong = (options.files.iter().flatten())
            .any(|file| key(&file.path) == key(&path) && file.password.is_some());
        self.report_options = Some(options);
        // An empty window with a question in it is not one to open a
        // document in. See [`Viewer::opened`].
        if self.empty() {
            self.frame.ask(Ask::Showing {
                path: path.clone(),
                title: crate::store::called(&path, ""),
            });
        }
        self.locked = Some(Locked {
            path,
            typed: String::new(),
            wrong,
            compares: Some(then),
        });
    }

    /// The password of a file being compared has been typed: the comparison
    /// goes on with it, and asks again if it is not the right one.
    pub(super) fn unlock_compared(&mut self, path: &str, password: String, then: Compares) {
        self.stop_unlocking();
        let key = crate::windows::same_file_key;
        for file in (self.report_options.iter_mut()).flat_map(|o| o.files.iter_mut().flatten()) {
            if key(&file.path) == key(path) {
                file.password = Some(password.clone());
            }
        }
        match then {
            Compares::Show => self.show_differences(),
            Compares::Report(to) => self.write_report(to),
        }
    }

    /// Compare the document with the file at `path`, opened with
    /// `password`, on a thread, and show the changes in the Differences tab,
    /// going to the change at `at` in the document once they are found. If
    /// a file cannot be opened, the comparison window comes back with
    /// `options`.
    ///
    /// The thread opens the document from the disk, as it opens the other
    /// file, so a highlight or a form filled in meanwhile is written without
    /// waiting for it. Its answer is dropped if the text changes meanwhile.
    pub(super) fn compare_going(
        &mut self,
        path: String,
        password: Option<String>,
        at: Option<(usize, usize, usize)>,
        options: Option<ReportOptions>,
    ) {
        let path = crate::config::absolute(&path);
        let key = crate::windows::same_file_key;
        if key(&path) == key(self.document.path()) {
            self.notice = "That is this document. Choose another version of it.".into();
            return;
        }
        if self.refuses_job(Reads::Edition) {
            return;
        }
        let here = self.document.path().to_string();
        let password_here = self.document.password().map(str::to_string);
        let options = options.unwrap_or_else(|| {
            let file = |path: &str, password: &Option<String>| {
                Some(ReportFile {
                    path: path.to_string(),
                    password: password.clone(),
                })
            };
            ReportOptions {
                files: [file(&path, &password), file(&here, &password_here)],
                colours: REPORT_COLOURS.map(|key| self.store.text(key)),
            }
        });
        let name = crate::store::file_name(&path);
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stopping = Arc::clone(&stop);
        let (text_edition, opened) = (self.text_edition, self.opened);
        let work = {
            let path = path.clone();
            move || {
                let document = open_to_compare(&here, password_here.as_deref())?;
                let other = open_to_compare(&path, password.as_deref())?;
                let changes = crate::compare::compare_until(&*document, &*other, &stopping);
                let mut about = crate::report::File::of(&*other);
                document.release();
                other.release();
                let (changes, [bare, about_bare]) = changes?;
                about.bare = about_bare;
                Ok((changes, about, bare))
            }
        };
        let then = {
            let stop = Arc::clone(&stop);
            let name = name.clone();
            move |viewer: &mut Viewer,
                  changes: Result<
                (
                    Vec<crate::compare::Change>,
                    crate::report::File,
                    crate::compare::Bare,
                ),
                Unmade,
            >| {
                // The document compared has been put down.
                if viewer.opened != opened {
                    return;
                }
                if viewer.text_edition != text_edition {
                    viewer.notice = Self::CHANGED_WHILE_READ.into();
                    return;
                }
                if stop.load(std::sync::atomic::Ordering::Relaxed) {
                    viewer.notice = "Comparing was stopped, so no differences are shown.".into();
                    return;
                }
                match changes {
                    Ok((changes, about, bare)) => {
                        viewer.show_changes(name, about, changes, bare);
                        if let Some(at) = at {
                            viewer.go_to_change_at(at);
                        }
                    }
                    Err(Unmade::Locked(path)) => {
                        viewer.ask_to_compare(path, options, Compares::Show)
                    }
                    Err(Unmade::Said(said)) => {
                        viewer.report_options = Some(options);
                        viewer.notice = said;
                    }
                }
            }
        };
        let taken = self.on_thread_without_document(work, then);
        if taken {
            self.long_job(
                Stoppable::Comparing,
                stop,
                format!("Comparing with {name}…"),
            );
        }
    }

    fn show_changes(
        &mut self,
        name: String,
        other: crate::report::File,
        changes: Vec<crate::compare::Change>,
        bare: crate::compare::Bare,
    ) {
        let found = match changes.len() {
            _ if crate::compare::nothing_to_compare(bare, other.bare) => String::new(),
            0 => format!(
                "No differences from {name}. {} ",
                crate::compare::MAY_DIFFER
            ),
            1 => format!("1 difference from {name}. "),
            n => format!("{n} differences from {name}. "),
        };
        let bare_said = crate::compare::bare_said(("This document", bare), (&name, other.bare))
            .unwrap_or_default();
        self.notice = (found + &bare_said).trim_end().into();
        if changes.is_empty() {
            self.stop_comparing();
            return;
        }
        let rows = self.change_rows(&changes, 0);
        let mut on_page: HashMap<usize, Vec<(usize, usize, usize)>> = HashMap::new();
        for (number, change) in changes.iter().enumerate() {
            for &(page, from, to) in &change.places {
                on_page.entry(page).or_default().push((number, from, to));
            }
        }
        self.comparing = Some(Comparing {
            name,
            other,
            bare,
            changes,
            at: None,
            open: None,
            rows: Rc::new(rows),
            listed: 0,
            on_page,
        });
        // A panel the search brought up is this comparison's to shut now.
        let shut = !self.sidebar_open || std::mem::take(&mut self.results_borrowed);
        if self.tab != Tab::Changes {
            let tab = match self.tab {
                Tab::Results => self.tab_before_results.unwrap_or(self.opening_tab()),
                tab => tab,
            };
            self.before_changes = Some((tab, shut));
        }
        self.set_sidebar(true, false);
        self.tab = Tab::Changes;
    }

    /// The rows for [`CHANGE_ROWS`] of `changes`, from number `from` on.
    fn change_rows(&self, changes: &[crate::compare::Change], from: usize) -> Vec<ChangeRow> {
        (changes.iter().skip(from).take(CHANGE_ROWS))
            .map(|change| ChangeRow {
                page: change.page(),
                label: self.label(change.page()),
                there: row_shown(&change.there),
                here: row_shown(&change.here),
                moved: change.moved.is_some(),
            })
            .collect()
    }

    /// Put the comparison away: the bands go, and so does the tab.
    pub fn stop_comparing(&mut self) {
        self.comparing = None;
        self.report_options = None;
        let before = self.before_changes.take();
        if self.tab == Tab::Changes {
            self.tab = match before {
                // The document may have no contents by now.
                Some((tab, _)) if tab != Tab::Contents => tab,
                _ => self.opening_tab(),
            };
        }
        if before.is_some_and(|(_, shut)| shut) {
            // Results on screen are the search's to shut.
            match self.tab == Tab::Results {
                true => self.results_borrowed = true,
                false => self.set_sidebar(false, false),
            }
        }
    }

    /// What changed on page `page`, in CSS pixels from the top left of its
    /// box, each with its class and its number: the words added, and a bar
    /// where words were removed. The change the reader went to last is
    /// `current` as well.
    pub fn change_areas(&self, page: usize) -> Vec<(Rect, &'static str, usize)> {
        let Some(comparing) = &self.comparing else {
            return Vec::new();
        };
        if self.layout.box_of(page - 1).is_none() {
            return Vec::new();
        }
        let Some(here) = comparing.on_page.get(&page) else {
            return Vec::new();
        };
        // Drawn on every frame, so the text is not waited for: a page whose
        // text cannot be read now shows its changes once it has been read.
        let Some(text) = self.text_or_ask(page) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for &(number, from, to) in here {
            let current = comparing.at == Some(number);
            let moved = comparing.changes[number].moved.is_some();
            if from < to {
                let class = match (moved, current) {
                    (false, false) => "added",
                    (false, true) => "added current",
                    (true, false) => "moved",
                    (true, true) => "moved current",
                };
                for quad in text.quads(from, to) {
                    let areas = self.layout.places_on(page - 1, quad).into_iter();
                    out.extend(areas.map(|area| (area, class, number)));
                }
            } else if let Some(bar) = crate::compare::bar(&text, from) {
                let class = match (moved, current) {
                    (false, false) => "removed",
                    (false, true) => "removed current",
                    (true, false) => "moved bar",
                    (true, true) => "moved bar current",
                };
                out.extend((self.bar_as_text(page, from)).map(|bar| (bar, class, number)));
                if !self.as_text() {
                    out.push((self.layout.place_on(page - 1, bar), class, number));
                }
            }
        }
        out
    }

    /// Make change number `number` the current one: the Differences tab
    /// shows it in full, among the rows around it.
    fn open_change(&mut self, number: usize) {
        let Some(comparing) = &self.comparing else {
            return;
        };
        let Some(change) = comparing.changes.get(number) else {
            return;
        };
        let listed = comparing.listed..comparing.listed + comparing.rows.len();
        let relisted = (!listed.contains(&number)).then(|| {
            let from = number.saturating_sub(CHANGE_ROWS / 2);
            (from, self.change_rows(&comparing.changes, from))
        });
        let page_there = change.page_there();
        let label_there = comparing.other.label(page_there);
        let open = OpenChange {
            here: change.here.clone(),
            there: change.there.clone(),
            label: self.label(change.page()),
            label_there,
        };
        if let Some(comparing) = self.comparing.as_mut() {
            comparing.at = Some(number);
            comparing.open = Some(Rc::new(open));
            if let Some((from, rows)) = relisted {
                (comparing.listed, comparing.rows) = (from, Rc::new(rows));
            }
        }
    }

    /// Go to the next difference or the one before, round from the last to
    /// the first. The first press goes to the one nearest the page in view.
    pub fn step_change(&mut self, forwards: bool) {
        let page = self.page();
        let Some(comparing) = &self.comparing else {
            return;
        };
        let changes = &comparing.changes;
        let last = changes.len().saturating_sub(1);
        let next = match (comparing.at, forwards) {
            (Some(at), true) if at < last => at + 1,
            (Some(_), true) => 0,
            (Some(at), false) => at.checked_sub(1).unwrap_or(last),
            (None, true) => (changes.iter())
                .position(|change| change.page() >= page)
                .unwrap_or(0),
            (None, false) => (changes.iter())
                .rposition(|change| change.page() < page)
                .unwrap_or(last),
        };
        self.go_to_change(next);
    }

    /// A click on change number `number` on its page: the Differences tab
    /// shows it, and the page stays where it is.
    ///
    /// Opening the sidebar moves the page, so a sidebar that is shut waits
    /// until the click cannot be the first of two, which select the word.
    pub fn show_change(&mut self, number: usize) {
        self.open_change(number);
        self.tab = Tab::Changes;
        if let (false, Some((when, _, _, 1))) = (self.sidebar_open, self.pressed) {
            let left = DOUBLE_CLICK.saturating_sub(since(when));
            crate::emit::after(left, self.post.clone(), Event::ChangeClicked);
        }
    }

    /// The sidebar for a change clicked with [`Viewer::show_change`], unless
    /// the reader has pressed on a page again since, or the click has opened
    /// a highlight's colours, which would move away with the page.
    pub fn open_clicked_change(&mut self) {
        let alone = (self.pressed)
            .is_some_and(|(when, _, _, count)| count == 1 && since(when) >= DOUBLE_CLICK);
        if self.sidebar_open || self.comparing.is_none() || self.mark_open.is_some() || !alone {
            return;
        }
        self.set_sidebar(true, false);
        // It is shut again with the comparison, like one that brought it up.
        if let Some((_, shut)) = self.before_changes.as_mut() {
            *shut = true;
        }
    }

    /// Go to change number `number`, from the Differences tab.
    pub fn go_to_change(&mut self, number: usize) {
        let Some(comparing) = &self.comparing else {
            return;
        };
        let Some(change) = comparing.changes.get(number) else {
            return;
        };
        let first = comparing.at.is_none();
        let &(page, from, to) = &change.places[0];
        self.open_change(number);
        let text = self.text_on(page);
        let line = text
            .quads(from, to)
            .first()
            .copied()
            .or_else(|| crate::compare::bar(&text, from));
        let from_here = self.layout.anchor(self.scroll_top);
        let placed = move |viewer: &Self| Some(viewer.layout.place_on(page - 1, line?));
        self.show_on(page, placed, 0.8, REVEAL);
        // The first change gone to is a jump, so that ⌘[ goes back to where
        // the reader was before they began going through them.
        if first {
            self.note_jump(from_here);
        }
    }

    /// Go to the change that begins at `at` in the document, or failing
    /// that the nearest one after it: where a change seen in the other file
    /// is, once the two have changed places.
    fn go_to_change_at(&mut self, at: (usize, usize, usize)) {
        let Some(comparing) = &self.comparing else {
            return;
        };
        let begins = |change: &crate::compare::Change| change.places[0];
        let found = (comparing
            .changes
            .iter()
            .position(|change| begins(change) == at))
        .or_else(|| {
            let (page, from, _) = at;
            (comparing.changes.iter())
                .position(|change| (begins(change).0, begins(change).1) >= (page, from))
        })
        .unwrap_or(comparing.changes.len().saturating_sub(1));
        self.go_to_change(found);
    }

    /// "Show in …" under the change gone to: this window shows the other
    /// file instead, compared with the document it showed, at the same
    /// change. What one file has and the other does not is then on the
    /// pages, whichever file it is in.
    pub fn swap_comparison(&mut self) {
        // A report being written still reads the document this would put
        // down.
        if self.comparing.is_none() || self.refuses_job(Reads::Document) {
            return;
        }
        let Some(comparing) = &self.comparing else {
            return;
        };
        let other = comparing.other.path.clone();
        let other_password = comparing.other.password.clone();
        let at = (comparing.at)
            .and_then(|at| comparing.changes.get(at))
            .map(|change| change.places_there[0]);
        // A file open in another window comes forward instead, as it does
        // for any open.
        if !self.shown_elsewhere(&other) {
            let mut here = crate::report::File::of(&*self.document);
            here.bare = comparing.bare;
            let changes = crate::compare::swapped(comparing.changes.clone());
            self.swapping = Some(Swap {
                open: other.clone(),
                compare_with: self.document.path().to_string(),
                password: self.document.password().map(str::to_string),
                at,
                found: Some((changes, comparing.other.clone(), here)),
            });
        }
        self.open_here_with(&other, other_password.as_deref());
        if self.opening.is_none() {
            self.swapping = None;
        }
    }

    /// "Save as a report…" in the Differences tab: opens the comparison
    /// window on the two files compared, the other file as A.
    pub fn save_report(&mut self) {
        if let Some(files) = self.compared_files() {
            self.open_comparison(files.map(Some));
        }
    }

    /// The two files compared in this window, the other file first.
    fn compared_files(&self) -> Option<[ReportFile; 2]> {
        let comparing = self.comparing.as_ref()?;
        Some([
            ReportFile {
                path: comparing.other.path.clone(),
                password: comparing.other.password.clone(),
            },
            ReportFile {
                path: self.document.path().to_string(),
                password: self.document.password().map(str::to_string),
            },
        ])
    }

    /// Put the report window away, or the colour picker open in it first.
    pub fn close_report_options(&mut self) -> bool {
        if self.report_options.is_none() {
            return false;
        }
        // The question for a password is over the window, and goes first.
        if (self.locked.as_ref()).is_some_and(|locked| locked.compares.is_some()) {
            return self.stop_unlocking();
        }
        if self.picking.take().is_none() {
            self.report_options = None;
        }
        true
    }

    /// The names of A and B, as the comparison window shows them, where a
    /// file has been chosen.
    pub fn report_files(&self) -> Option<[Option<String>; 2]> {
        let files = &self.report_options.as_ref()?.files;
        Some(
            files
                .each_ref()
                .map(|file| (file.as_ref()).map(|file| crate::store::file_name(&file.path))),
        )
    }

    /// Whether "Show differences" in the comparison window would show
    /// nothing new: the two files are those already compared here, and
    /// neither has changed since.
    pub fn report_files_shown(&self) -> bool {
        let (Some(options), Some(compared)) = (&self.report_options, self.compared_files()) else {
            return false;
        };
        let key = crate::windows::same_file_key;
        let mut chosen: Vec<String> = (options.files.iter().flatten())
            .map(|file| key(&file.path))
            .collect();
        let mut compared: Vec<String> = compared.iter().map(|file| key(&file.path)).collect();
        chosen.sort();
        compared.sort();
        chosen == compared && self.comparison_holds()
    }

    /// "Swap" in the report window.
    pub fn swap_report_files(&mut self) {
        if let Some(options) = &mut self.report_options {
            options.files.swap(0, 1);
        }
    }

    /// A press on A's file (`side` 0) or B's (`side` 1) in the report
    /// window: asks for another file to take its place.
    pub fn choose_report_side(&mut self, side: usize) {
        if self.report_options.is_some() {
            self.choose.ask(Choosing::ReportFile(side), None);
        }
    }

    /// The file chosen for A or B in the comparison window. A file that is
    /// the other side's is refused, since a file compared with itself shows
    /// nothing.
    pub(super) fn report_side_chosen(&mut self, side: usize, path: String) {
        let path = crate::config::absolute(&path);
        let key = crate::windows::same_file_key;
        // A file this window already has open keeps the password it was
        // opened with.
        let known = (self.comparing.iter())
            .map(|comparing| (&comparing.other.path, &comparing.other.password))
            .chain(self.report_options.iter().flat_map(|options| {
                (options.files.iter().flatten()).map(|file| (&file.path, &file.password))
            }))
            .find(|(known, _)| key(known) == key(&path))
            .and_then(|(_, password)| password.clone())
            .or_else(|| {
                (key(self.document.path()) == key(&path))
                    .then(|| self.document.password().map(str::to_string))
                    .flatten()
            });
        let Some(options) = &mut self.report_options else {
            return;
        };
        if side > 1 {
            return;
        }
        if (options.files[1 - side].as_ref()).is_some_and(|file| key(&file.path) == key(&path)) {
            self.notice = format!(
                "That file is already {}. Choose a different one.",
                ["A", "B"][1 - side]
            );
            return;
        }
        options.files[side] = Some(ReportFile {
            path,
            password: known,
        });
    }

    /// One of the report's three colours, as `hex`.
    pub fn set_report_colour(&mut self, index: usize, hex: String) {
        if let Some(colour) = (self.report_options.as_mut()).and_then(|o| o.colours.get_mut(index))
        {
            *colour = hex;
        }
    }

    /// "Default colours" in the report window.
    pub fn default_report_colours(&mut self) {
        if let Some(options) = &mut self.report_options {
            let colours = crate::report::COLOURS;
            options.colours = [colours.a, colours.b, colours.moved]
                .map(|(r, g, b)| crate::palette::hex([r, g, b]));
        }
    }

    /// "Save…" in the report window: keeps the colours for the next report
    /// and asks where this one goes. The window stays up until the report
    /// is being written, so that a save dialog put away returns to it.
    pub fn choose_report_file(&mut self) {
        let Some([Some(a), Some(b)]) = self.report_options.as_ref().map(|o| &o.files) else {
            return;
        };
        let stem = |path: &str| {
            let path = std::path::Path::new(path);
            (path.file_stem()).map_or_else(String::new, |stem| stem.to_string_lossy().into_owned())
        };
        // Named for B, compared with A, beside the document, or beside B
        // where the window has none.
        let beside = if self.empty() {
            &b.path
        } else {
            self.document.path()
        };
        let named_for = std::path::Path::new(beside).with_file_name(
            std::path::Path::new(&b.path)
                .file_name()
                .unwrap_or_default(),
        );
        let suggested = crate::arrange::beside(
            &named_for.to_string_lossy(),
            &format!("compared with {}", stem(&a.path)),
        );
        self.choose.ask(Choosing::SaveReport, Some(suggested));
    }

    /// The two files written to `to` as a report, on a thread, as the
    /// report window says. Files that are the two compared, in either
    /// order, are reported with the changes already found; any other pair
    /// is compared first.
    pub(super) fn write_report(&mut self, to: String) {
        // A save that cannot start keeps the report window and its choices,
        // and keeps no colours.
        if self.refuses_job(Reads::Document) {
            return;
        }
        // A report saved with the window put away is of the two files
        // compared, in the colours of the last report.
        let (files, colours) = match &self.report_options {
            Some(ReportOptions {
                files: [Some(a), Some(b)],
                colours,
            }) => ([a.clone(), b.clone()], colours.clone()),
            Some(_) => return,
            None => match self.compared_files() {
                Some(files) => (files, REPORT_COLOURS.map(|key| self.store.text(key))),
                None => return,
            },
        };
        let options = ReportOptions {
            files: files.clone().map(Some),
            colours: colours.clone(),
        };
        let key = crate::windows::same_file_key;
        if (files.iter()).any(|file| key(&file.path) == key(&crate::config::absolute(&to))) {
            self.notice = "Choose a new name. The report compares that file, so it cannot \
                           be saved over."
                .into();
            return;
        }
        // The colours chosen in the report window are kept once a report is
        // saved in them, not when the save dialog is only opened, or when
        // the report is refused.
        let kept: Vec<_> = (REPORT_COLOURS.iter().zip(&colours))
            .filter(|(_, hex)| crate::palette::read_colour(hex).is_some())
            .map(|(key, hex)| (key.to_string(), json!(hex)))
            .collect();
        let defaults = crate::report::COLOURS;
        let colour = |at: usize, default: crate::report::Colour| {
            crate::palette::read_colour(&colours[at]).map_or(default, |[r, g, b]| (r, g, b))
        };
        let colours = crate::report::Colours {
            a: colour(0, defaults.a),
            b: colour(1, defaults.b),
            moved: colour(2, defaults.moved),
        };
        // The report is written without a password, so the reader is told
        // when a file it shows has one.
        let locked: Vec<String> = (files.iter())
            .filter(|file| file.password.is_some())
            .map(|file| crate::store::file_name(&file.path))
            .collect();
        let compared = self.comparing.as_ref().and_then(|comparing| {
            let other = comparing.other.clone();
            let mut here = crate::report::File::of(&*self.document);
            here.bare = comparing.bare;
            let [a, b] = [&files[0].path, &files[1].path];
            if (a, b) == (&other.path, &here.path) {
                Some((other, here, comparing.changes.clone()))
            } else if (a, b) == (&here.path, &other.path) {
                let changes = crate::compare::swapped(comparing.changes.clone());
                Some((here, other, changes))
            } else {
                None
            }
        });
        self.report_options = None;
        self.picking = None;
        let saving = format!("Saving the comparison as {}…", crate::store::file_name(&to));
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stopping = Arc::clone(&stop);
        let stopped = Arc::clone(&stop);
        let again = Compares::Report(to.clone());
        // The thread reads the files from the disk, and the report checks
        // that each is still the file that was compared. A highlight written
        // meanwhile would make it refuse, so a highlight waits for it.
        let taken = self.on_thread(
            {
                let to = to.clone();
                move || {
                    let stopped = || stopping.load(std::sync::atomic::Ordering::Relaxed);
                    let (there, here, changes) = match compared {
                        // The changes are marked on the words each file had
                        // when it was compared, and its pages are read
                        // again from the disk.
                        Some((there, here, changes)) => {
                            for file in [&there, &here] {
                                file.unchanged(crate::render::stamp_of(&file.path))?;
                            }
                            (there, here, changes)
                        }
                        None => {
                            let [a, b] = &files;
                            let there = open_to_compare(&a.path, a.password.as_deref())?;
                            let here = open_to_compare(&b.path, b.password.as_deref())?;
                            let changes = crate::compare::compare_until(&*here, &*there, &stopping);
                            let mut files = (
                                crate::report::File::of(&*there),
                                crate::report::File::of(&*here),
                            );
                            there.release();
                            here.release();
                            if stopped() {
                                return Err(Unmade::Said(REPORT_STOPPED.into()));
                            }
                            let (changes, [bare_here, bare_there]) = changes?;
                            (files.0.bare, files.1.bare) = (bare_there, bare_here);
                            (files.0, files.1, changes)
                        }
                    };
                    if stopped() {
                        return Err(Unmade::Said(REPORT_STOPPED.into()));
                    }
                    let saved = crate::report::save(crate::report::Asked {
                        there,
                        here,
                        changes,
                        colours,
                        to: to.clone(),
                        new: false,
                    })?;
                    // The save itself cannot be stopped, so a report saved
                    // after Stop is taken away again, as the menu promised.
                    // It is done here, so that it is done even when the
                    // window that asked has closed.
                    if stopped() {
                        let _ = std::fs::remove_file(&to);
                        return Err(Unmade::Said(REPORT_STOPPED.into()));
                    }
                    Ok(saved)
                }
            },
            move |viewer, saved| match saved {
                // Stop came after the thread had looked, so the report is
                // taken away here, off the window's thread.
                Ok(_) if stopped.load(std::sync::atomic::Ordering::Relaxed) => {
                    let working = crate::stats::Writing::begin();
                    std::thread::spawn(move || {
                        let _ = std::fs::remove_file(&to);
                        drop(working);
                    });
                    viewer.notice = REPORT_STOPPED.into();
                }
                // The report opens as a document from outside does: in a
                // tab or a window, as the setting says.
                Ok(unfinished) => {
                    if !kept.is_empty() {
                        viewer.store.set(kept);
                    }
                    let name = crate::store::file_name(&to);
                    viewer.notice = format!("Saved the comparison as {name}{}", unfinished.said());
                    if !locked.is_empty() {
                        viewer.notice += &format!(
                            " It has no password, though {} {} one.",
                            crate::report::in_a_list(&locked),
                            if locked.len() == 1 { "has" } else { "have" }
                        );
                    }
                    viewer.frame.ask(Ask::SendOn(to));
                }
                Err(Unmade::Locked(path)) => viewer.ask_to_compare(path, options, again),
                Err(Unmade::Said(said)) => viewer.notice = said,
            },
        );
        if taken {
            self.long_job(Stoppable::Reporting, stop, saving);
        }
    }

    /// The comparison [`Viewer::swap_comparison`] asked for, once the file
    /// at `path` has opened in this window. The two are compared again only
    /// if one of them has changed since.
    pub(super) fn swapped(&mut self, path: &str) {
        let Some(swap) = self.swapping.take().filter(|swap| swap.open == path) else {
            return;
        };
        let holds = |file: &crate::report::File, stamp| file.stamp == stamp;
        let found = (swap.found).filter(|(_, opened, other)| {
            holds(opened, self.document.stamp())
                && holds(other, crate::render::stamp_of(&other.path))
        });
        match found {
            Some((changes, opened, other)) => {
                self.show_changes(other.name(), other, changes, opened.bare);
                if let Some(at) = swap.at {
                    self.go_to_change_at(at);
                }
            }
            None => self.compare_going(swap.compare_with, swap.password, swap.at, None),
        }
    }
}
