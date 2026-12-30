//! The Viewer's ink: the Sign window, a signature put on a page, and
//! drawing on the pages with the pen or the highlighter.

use super::*;

impl Viewer {
    /* --------------------------------------------------------------- ink */

    /// Open the Sign window, or say why it cannot be.
    ///
    /// The refusals are asked *here* rather than when the signature is placed,
    /// which is the opposite of markup and right for the opposite reason: a
    /// mark is one gesture and may as well try and report, where signing is a
    /// window, a drawing and a click.
    pub fn open_signing(&mut self) -> bool {
        // The menu comes down whichever way this goes: a refusal is a notice,
        // and a notice under an open menu is one nobody reads.
        self.menu = None;
        self.sign_here = None;
        if self.empty() {
            return false;
        }
        // The answer the markup read worked out on a thread when the
        // document opened. Asked again here, it probed the disk beside the
        // document on the thread that draws, which stalls on a syncing folder.
        if self.markup_reading.is_some() {
            self.notice = "Still reading this document. Try again in a moment.".into();
            return false;
        }
        if !self.standing.into_file {
            self.notice = format!("{}, so it cannot be signed.", self.standing.refused);
            return false;
        }
        self.back_to_pages();
        self.signing = Some(Signing {
            kept: self.signatures(),
            // The pad opens empty and the name opens empty with it. A default
            // of "Signature" is what `sign::save` falls back to, and putting
            // it in the field would mean a reader who types their own name has
            // to clear somebody else's word out of the way first.
            ..Default::default()
        });
        // Read once per draft: the lists already read of this document are
        // still its, and a read still on its way lands in the window now
        // open. Only a document not yet read is read, on a thread.
        let known = self
            .signed_known
            .as_ref()
            .filter(|(of, _)| {
                of.upgrade().is_some_and(|of| {
                    std::ptr::addr_eq(Arc::as_ptr(&of), Arc::as_ptr(&self.document))
                })
            })
            .map(|(_, read)| read.clone());
        match known {
            Some((signed_here, seals)) => {
                if let Some(signing) = self.signing.as_mut() {
                    signing.signed_here = signed_here;
                    signing.seals = seals;
                }
            }
            None if self.signed_reading.is_none() => self.read_signed(),
            None => {}
        }
        true
    }

    /// Take it down. `false` when it was not up, which is what lets Escape go
    /// on to the next thing it means.
    pub fn close_signing(&mut self) -> bool {
        self.signing.take().is_some()
    }

    /// A press beside the window: it closes one with nothing in it, and
    /// leaves one holding a drawing or words — a hand signing a name runs off
    /// the pad more often than not, and one stray press would lose the lot. Escape
    /// and the window's own × still close it.
    pub fn close_signing_unless_drawn(&mut self) {
        let started = self.signing.as_ref().is_some_and(|pad| {
            !pad.strokes.is_empty() || !pad.name.trim().is_empty() || !pad.line.trim().is_empty()
        });
        if !started {
            self.close_signing();
        }
    }

    /// Where the signatures are kept, which is the config directory this
    /// reader was given rather than the ambient one. See [`crate::sign::dir`].
    pub fn signatures(&self) -> Vec<crate::sign::Signature> {
        crate::sign::load_all(self.store.dir())
    }

    /// A press on the pad: begin a stroke, and note where the pad is.
    ///
    /// The difference between `on` (inside the pad) and `client` (in the
    /// window) is the pad's top left corner, which a later move needs and
    /// cannot ask for. `begin_sweep` records the same number for the same
    /// reason.
    pub fn draw_from(&mut self, on: (f64, f64), client: (f64, f64), pad: (f64, f64)) {
        let Some(signing) = self.signing.as_mut() else {
            return;
        };
        signing.pad = pad;
        signing.origin = (client.0 - on.0, client.1 - on.1);
        signing.drawing = true;
        signing.strokes.push(vec![[on.0, on.1]]);
    }

    /// The pointer moved in the window with the button down, while a stroke is
    /// running. Taken into the pad's own space and clamped to it: a hand that
    /// runs off the edge should stop at the edge rather than write a signature
    /// whose box is the whole window.
    pub fn draw_on_pad(&mut self, client: (f64, f64)) {
        let Some((origin, pad)) = self
            .signing
            .as_ref()
            .filter(|signing| signing.drawing)
            .map(|signing| (signing.origin, signing.pad))
        else {
            return;
        };
        self.draw_to((
            (client.0 - origin.0).clamp(0.0, pad.0),
            (client.1 - origin.1).clamp(0.0, pad.1),
        ));
    }

    /// One point onto the stroke that is running, in the pad's own space.
    pub fn draw_to(&mut self, at: (f64, f64)) {
        let Some(signing) = self.signing.as_mut() else {
            return;
        };
        if !signing.drawing {
            return;
        }
        let Some(stroke) = signing.strokes.last_mut() else {
            return;
        };
        // A point that has not moved is a point that says nothing, and a
        // signature drawn slowly would otherwise be a thousand of them. Half a
        // pixel is below what anybody can see and above what a jittering
        // trackpad reports while a finger rests.
        if stroke
            .last()
            .is_some_and(|last| (last[0] - at.0).abs() < 0.5 && (last[1] - at.1).abs() < 0.5)
        {
            return;
        }
        stroke.push([at.0, at.1]);
    }

    /// And the button let go. A stroke of one point is kept: a dot over an i
    /// is a stroke of one point, and [`crate::sign::place`] knows what to do
    /// with one.
    pub fn draw_done(&mut self) {
        if let Some(signing) = self.signing.as_mut() {
            signing.drawing = false;
        }
    }

    /// Throw away what is on the pad, leaving the window up. The thing anybody
    /// wants after the first attempt at signing with a trackpad.
    pub fn clear_pad(&mut self) {
        if let Some(signing) = self.signing.as_mut() {
            signing.strokes.clear();
            signing.drawing = false;
        }
    }

    /// Keep what is on the pad, and answer whether it was kept.
    ///
    /// **The strokes go across as drawn**, in the pad's own pixels, and
    /// `sign::save` normalises them — one division rather than two. Dividing
    /// x by the pad's width and y by its height would scale the axes
    /// differently, so a wide name would arrive narrow. A pad pixel is square,
    /// so handing over pixels loses nothing.
    pub fn keep_signature(&mut self) -> bool {
        let Some(signing) = self.signing.clone() else {
            return false;
        };
        if signing.strokes.iter().all(|stroke| stroke.is_empty()) {
            self.notice = "Draw a signature first, and this keeps it.".into();
            return false;
        }
        let drawn = crate::sign::Signature {
            name: signing.name.trim().to_string(),
            id: String::new(),
            strokes: signing.strokes.clone(),
        };
        // Named here and written by the scribe: the answer — what it was
        // stored as — is wanted now, and the file is not on this thread's
        // account. See [`crate::store::later`].
        let pending = signing.kept.clone();
        match crate::sign::named(self.store.dir(), &drawn, &pending) {
            Ok(stored) => {
                // A write the disk refuses is said on the notice line, over
                // the "Kept" this says now. See `store::refused`.
                let (dir, writing) = (self.store.dir().to_path_buf(), stored.clone());
                crate::store::later(move || {
                    crate::store::refused(&dir, "signatures", crate::sign::write(&dir, &writing));
                });
                self.notice = format!("Kept {}. Click it under Kept to place it.", stored.name);
                // The pad is cleared rather than the window closed: keeping a
                // signature and using one are two things, and a reader who has
                // just drawn one very often wants to draw the initials too.
                self.clear_pad();
                // The list with it in, rather than the directory read again:
                // the file is the scribe's to write and is not there yet, and
                // neither is the last save's. Read off the disk, the third of
                // three quick saves would take the first one's name and
                // replace its file.
                let mut kept = pending;
                kept.push(stored.clone());
                kept.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
                if let Some(signing) = self.signing.as_mut() {
                    signing.name.clear();
                    signing.kept = kept;
                }
                true
            }
            Err(why) => {
                self.notice = why;
                false
            }
        }
    }

    /// Take one off the list, and off the disk.
    pub fn forget_signature(&mut self, id: &str) {
        match crate::sign::named_file(self.store.dir(), id) {
            Ok(file) => {
                let dir = self.store.dir().to_path_buf();
                crate::store::later(move || {
                    let removed = match std::fs::remove_file(&file) {
                        // Gone already is what was asked for.
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                        removed => removed.map_err(|e| e.to_string()),
                    };
                    crate::store::refused(&dir, "signatures", removed);
                });
            }
            Err(why) => {
                self.notice = why;
                return;
            }
        }
        // The list without it, rather than the directory read again: the file
        // is the scribe's to remove and has not gone yet.
        if let Some(signing) = self.signing.as_mut() {
            signing.kept.retain(|kept| kept.id != id);
        }
    }

    /// **Read on a thread** what is already in the document this window is
    /// showing: every signature on its pages, which loads every page, and
    /// what it is *digitally* signed with (see [`crate::sign::Seal`]). On the
    /// thread that draws, opening the Sign window on a book is seconds of a
    /// frozen window. The lists fill in when [`Viewer::signed_landed`] takes
    /// them. A read, not a write: quit waits for writes and not for this.
    pub(super) fn read_signed(&mut self) {
        // An index is a place in the draft before: a row still holding one
        // would take the wrong annotation out of the file.
        if let Some(signing) = self.signing.as_mut() {
            signing.signed_here.clear();
        }
        self.signed_known = None;
        let landing = Landing::new();
        self.signed_reading = Some(landing.clone());
        let (document, post) = (self.document.clone(), self.post.clone());
        let reading = crate::stats::Reading::begin();
        std::thread::spawn(move || {
            let _reading = reading;
            let read = (document.signatures(), document.seals());
            landing.land((Arc::downgrade(&document), read), &post, Event::SignedRead);
        });
    }

    /// The read [`Viewer::read_signed`] started, if it is the latest: one for
    /// a draft since replaced landed in a slot nobody holds any more.
    pub fn signed_landed(&mut self) {
        let Some((of, (signed_here, seals))) = self.signed_reading.as_ref().and_then(Landing::take)
        else {
            return;
        };
        self.signed_reading = None;
        if let Some(signing) = self.signing.as_mut() {
            signing.signed_here = signed_here.clone();
            signing.seals = seals.clone();
        }
        self.signed_known = Some((of, (signed_here, seals)));
    }

    /// **Take a signature back out of the document.**
    ///
    /// It comes out through `FPDFPage_RemoveAnnot`, the same call a highlight
    /// comes out through. A signature on the wrong page
    /// is the ordinary case, not the corner.
    ///
    /// Written off the main thread, as everything that writes the document
    /// is. See [`Viewer::write_step`].
    pub fn unsign(&mut self, page: usize, index: usize, kind: crate::sign::Written) {
        if self.busy() {
            return;
        }
        if !self.standing.into_file {
            self.notice = format!(
                "{}, so nothing can be taken out of it.",
                self.standing.refused
            );
            return;
        }
        let called = self.label(page);
        self.write_step(
            self.store.journal().to_vec(),
            move |path| crate::markup::remove(path, page, index).map(drop),
            move |viewer, taken| match taken {
                Ok(()) => {
                    viewer.notice = match kind {
                        crate::sign::Written::Hand => {
                            format!("Signature removed from page {called}.")
                        }
                        crate::sign::Written::Line => format!("Text removed from page {called}."),
                        crate::sign::Written::Picture => {
                            format!("Picture removed from page {called}.")
                        }
                    }
                }
                Err(refused) => viewer.notice = refused,
            },
        );
    }

    /// Choose a signature and go looking for somewhere to put it.
    ///
    /// The window closes, because the next question is *where* and the answer
    /// to it is on the page the window is covering.
    pub fn sign_with(&mut self, signature: crate::sign::Signature) {
        self.signing = None;
        self.placing = Some(Placing::Hand(signature));
        self.notice = "Click on the page where the signature should go.".into();
        self.place_where_asked();
    }

    /// "Use a picture…" in the Sign window: asks for a picture of a
    /// signature, a photograph or a scan of one signed on paper.
    pub fn choose_signature_picture(&mut self) {
        let stamp = self.document.stamp();
        self.choose.ask(Choosing::SignaturePicture(stamp), None);
    }

    /// The picture of a signature has been chosen: it is placed as a drawn
    /// one is, where the next click on a page is. It is multiplied into the
    /// page, so the paper it was signed on is not drawn over the page.
    pub fn sign_with_picture(&mut self, file: String) {
        self.signing = None;
        self.placing = Some(Placing::Picture(file));
        self.notice = "Click on the page where the signature should go.".into();
        self.place_where_asked();
    }

    /// Where "Sign here…" was chosen, the click on the page has been made
    /// already.
    fn place_where_asked(&mut self) {
        match self.sign_here.take() {
            Some((page, point, edition)) if edition == self.text_edition => {
                self.sign_on(page, point)
            }
            // A reload or a page edit since may have moved what was there.
            Some(_) => {
                self.notice = "The document changed while the Sign window was open. \
                               Click on the page where it should go."
                    .into()
            }
            None => {}
        }
    }

    /// "Sign here…": the Sign window, and wherever the right-click was is
    /// where what is chosen in it goes.
    pub fn open_signing_at(&mut self, page: usize, on: (f64, f64)) {
        let on = match self.as_text() {
            true => self.back_to_pages_at(page, on),
            false => on,
        };
        if self.open_signing() {
            let point = self.layout.unplace_on(page.saturating_sub(1), on.0, on.1);
            self.sign_here = Some((page, point, self.text_edition));
        }
    }

    /// The same, for a date or a line of text. One gesture and one armed
    /// slot, because a reader placing something on a page is doing one thing
    /// whichever of the two it is.
    pub fn type_with(&mut self, line: String) {
        if line.trim().is_empty() {
            self.notice = "There is nothing typed to put on the page.".into();
            return;
        }
        self.signing = None;
        self.placing = Some(Placing::Line(line));
        self.notice = "Click on the page where the text should go.".into();
        self.place_where_asked();
    }

    /// Put it down again unsigned. `false` when nothing was armed, which is
    /// what lets Escape go on to the next thing it means.
    pub fn put_down(&mut self) -> bool {
        if let Some(placing) = self.placing.take() {
            self.notice = match placing {
                Placing::Line(_) => "Cancelled. The text was not put on the page.",
                Placing::Hand(_) | Placing::Picture(_) => {
                    "Cancelled. The signature was not put on the page."
                }
            }
            .into();
            true
        } else {
            false
        }
    }

    /// **The click that signs.** `on` is where the pointer landed on the page,
    /// in the screen pixels a page is laid out in; `unplace_on` takes it the
    /// rest of the way, through the crop and the rotation, into the page's own
    /// points.
    ///
    /// The point is the *middle of the left edge* of the signature, not its
    /// top left: what a reader clicking on a line is aiming at is the line, so
    /// the signature sits on it rather than hanging below it.
    ///
    /// Written off the main thread. See [`Viewer::write_step`].
    pub fn sign_at(&mut self, page: usize, on: (f64, f64)) {
        let Some(index) = page.checked_sub(1) else {
            return;
        };
        let point = self.layout.unplace_on(index, on.0, on.1);
        self.sign_on(page, point);
    }

    /// The same, at a point already in the page's own points — which is how
    /// "Sign here…" keeps it while the Sign window is up.
    fn sign_on(&mut self, page: usize, (x, y): (f64, f64)) {
        if self.placing.is_none() || self.busy() {
            return;
        }
        // The Sign window stays open through a reload, which can take the
        // page away.
        if page == 0 || page > self.document.pages() {
            self.placing = None;
            self.notice =
                format!("Page {page} is no longer in the document, so nothing was signed.");
            return;
        }
        let Some(placing) = self.placing.take() else {
            return;
        };
        // A hand is drawn to a height it chose and a line of type to a
        // smaller one: the name is the thing being said, and a date under it
        // is a note about the name.
        let height = match &placing {
            Placing::Hand(_) | Placing::Picture(_) => HAND_HEIGHT,
            Placing::Line(_) => crate::sign::LINE_HEIGHT,
        };
        // Upright as the reader has the page turned, with the middle of its
        // left edge, as they see it, at the point.
        let turn = self.layout.rotation;
        let (_, down) = crate::sign::view_axes(turn);
        let top_left = move |high: f64| (x - down.0 * high / 2.0, y - down.1 * high / 2.0);
        let (left, top) = top_left(height);
        let at = Rect {
            left,
            top,
            width: 0.0,
            height,
        };
        // A picture of a signature is no taller than a drawn one, and no
        // wider than the room to the page's right edge as the reader sees it.
        let size = self.document.size_of(page - 1);
        let room = match turn {
            90 => y,
            180 => x,
            270 => size.height - y,
            _ => size.width - x,
        };
        let most = (room.max(height), height);

        let done = match &placing {
            Placing::Hand(_) | Placing::Picture(_) => {
                format!("Signed on page {}.", self.label(page))
            }
            Placing::Line(_) => format!("Written on page {}.", self.label(page)),
        };
        self.write_step(
            self.store.journal().to_vec(),
            move |path| match &placing {
                Placing::Hand(signature) => {
                    crate::sign::place(path, page, at, turn, signature, crate::sign::INK)
                }
                Placing::Line(line) => {
                    crate::sign::place_text(path, page, at, turn, line, crate::sign::INK)
                }
                // A picture smaller than a drawn hand is centred on the
                // point too.
                Placing::Picture(file) => {
                    let (_, high) = crate::sign::picture_fits(file, most)?;
                    let at = top_left(high);
                    crate::sign::place_picture(path, page, at, most, turn, file, "Signature", true)
                }
            },
            move |viewer, written| match written {
                Ok(()) => viewer.notice = done,
                // Nothing is kept beside the document, where a mark would be.
                // A highlight in the journal is still a passage the reader
                // marked; a signature that did not reach the file is not a
                // signature, and a list of them would be a promise this
                // reader cannot keep.
                Err(refused) => viewer.notice = refused,
            },
        );
    }

    /* ----------------------------------------------------------- drawing */

    /// Take out the pen. While it is out, a drag on a page draws, and the
    /// strokes are written into the document as one `/Ink` per page when the
    /// drawing is finished (see [`Viewer::finish_drawing`]). Answers whether
    /// it is out.
    pub fn begin_drawing(&mut self) -> bool {
        self.close_menu();
        if self.empty() {
            return false;
        }
        if self.drawing.as_ref().is_some_and(|drawing| !drawing.redact) {
            return true;
        }
        // Areas boxed to black out are never put away unasked.
        if (self.drawing.as_ref()).is_some_and(|drawing| !drawing.strokes.is_empty()) {
            self.notice = "Save the redacted copy, or press Escape to put the areas away, \
                           before drawing."
                .into();
            return false;
        }
        if self.markup_reading.is_some() {
            self.notice = "Still reading this document. Try again in a moment.".into();
            return false;
        }
        // A drawing on its way into the file comes back to the pen if the
        // write is refused, so no other is begun meanwhile.
        if self.busy() {
            return false;
        }
        // Nothing is kept beside the document, as for a signature: only the
        // file can carry the strokes.
        if !self.standing.into_file {
            self.notice = format!("{}, so nothing can be drawn on it.", self.standing.refused);
            return false;
        }
        // Redaction with no areas boxed yet is put away.
        self.finish_drawing();
        self.selection = None;
        self.markup_at = None;
        self.mark_open = None;
        self.area = None;
        self.placing = None;
        let colour = self.colour_for(self.last_nib);
        self.back_to_pages();
        self.drawing = Some(Drawing {
            nib: self.last_nib,
            colour,
            ..Drawing::default()
        });
        true
    }

    /// "Redact…": a drag on a page then boxes an area to black out, and
    /// "Save redacted copy…" writes a copy with the areas blacked out. The
    /// document itself is not changed. See [`crate::redact`].
    pub fn begin_redacting(&mut self) -> bool {
        self.close_menu();
        // Chosen again, it goes on with the areas boxed already.
        if self.drawing.as_ref().is_some_and(|drawing| drawing.redact) {
            return true;
        }
        if self.empty() {
            return false;
        }
        if self.document.encrypted() {
            self.notice = "This document is encrypted, so a redacted copy cannot be made.".into();
            return false;
        }
        if self.refuses_signed("a redacted copy") || self.busy() {
            return false;
        }
        // Strokes drawn with the pen are written first, and the areas are
        // boxed once they have been.
        if (self.drawing.as_ref())
            .is_some_and(|drawing| !drawing.redact && !drawing.strokes.is_empty())
        {
            self.finish_drawing();
            self.notice = "Writing the drawing. Try again in a moment.".into();
            return false;
        }
        self.drawing = None;
        self.selection = None;
        self.markup_at = None;
        self.mark_open = None;
        self.area = None;
        self.placing = None;
        self.back_to_pages();
        self.drawing = Some(Drawing {
            colour: "#000000".into(),
            redact: true,
            ..Drawing::default()
        });
        true
    }

    /// "Save redacted copy…": asks where the copy goes. The boxes stay on
    /// the page until it has been written. Nothing is copied while a write
    /// of our own is under way, and the copy is made only from the file as
    /// it is shown now.
    pub fn save_redacted(&mut self) {
        if !self.drawing.as_ref().is_some_and(|drawing| drawing.redact)
            || self.refuses_job(Reads::Edition)
        {
            return;
        }
        let Some(areas) = self.redacting() else {
            return;
        };
        let suggested = crate::arrange::beside(self.document.path(), "redacted");
        let read = self.document.stamp();
        self.choose
            .ask(Choosing::SaveRedacted(areas, read), Some(suggested));
    }

    /// The areas boxed to black out, by page, while the drawing is for
    /// redaction.
    fn redacting(&self) -> Option<Vec<(usize, Rect)>> {
        let drawing = self.drawing.as_ref().filter(|drawing| drawing.redact)?;
        let areas = (drawing.strokes.iter()).filter_map(|(page, corners, ..)| match corners[..] {
            [[x0, y0], [x1, y1]] => Some((
                *page,
                Rect {
                    left: x0.min(x1),
                    top: y0.min(y1),
                    width: (x1 - x0).abs(),
                    height: (y1 - y0).abs(),
                },
            )),
            _ => None,
        });
        Some(areas.collect())
    }

    /// The redacted copy written to `to`, on a thread, from the file `read`
    /// stamps.
    pub(super) fn write_redacted(
        &mut self,
        areas: Vec<(usize, Rect)>,
        read: Option<crate::render::Stamp>,
        to: String,
    ) {
        if self.refuses_job(Reads::Edition) {
            return;
        }
        let from = self.document.path().to_string();
        let sent = areas.clone();
        self.on_thread_without_document(
            {
                let to = to.clone();
                move || crate::redact::copy(&from, read, &areas, &to)
            },
            move |viewer, written| match written {
                Ok(crate::redact::Redacted {
                    pages,
                    hidden,
                    kept,
                }) => {
                    // Only the boxes that went into the copy are put away.
                    // Boxes drawn while it was written stay, to be saved.
                    if viewer.redacting().is_some_and(|areas| areas == sent) {
                        viewer.drawing = None;
                    }
                    let name = crate::store::file_name(&to);
                    let pages = match pages {
                        1 => "1 page".to_string(),
                        pages => format!("{pages} pages"),
                    };
                    let mut said = format!("Saved a copy with {pages} redacted as {name}.");
                    if hidden {
                        said += " Text that could not be seen on its pages, such as the \
                                  recognised text of a scan, was left out, and “Recognise \
                                  text…” can find it again.";
                    }
                    if let Some(last) = kept.last() {
                        let listed = match &kept[..kept.len() - 1] {
                            [] => last.clone(),
                            rest => format!("{} and {last}", rest.join(", ")),
                        };
                        said += &format!(
                            " The copy still has {listed}, as they were. Check that none \
                             of them says what was blacked out."
                        );
                    }
                    viewer.offer_open(said, to.clone());
                }
                Err(said) => viewer.notice = said,
            },
        );
    }

    /// The pointer went down on a page while the pen is out: a stroke begins
    /// there. `on` is in the page box's pixels, as for [`Viewer::begin_area`].
    pub fn pen_down(&mut self, page: usize, on: (f64, f64)) {
        let Some(index) = page.checked_sub(1) else {
            return;
        };
        let (x, y) = self.layout.unplace_on(index, on.0, on.1);
        if let Some(drawing) = self.drawing.as_mut() {
            let (colour, nib) = (drawing.colour.clone(), drawing.nib);
            drawing.strokes.push((page, vec![[x, y]], colour, nib));
            drawing.running = true;
            drawing.refused = false;
        }
    }

    /// Whether a stroke is being drawn.
    pub fn pen_running(&self) -> bool {
        self.drawing.as_ref().is_some_and(|drawing| drawing.running)
    }

    /// The pointer moved, in the window's coordinates, while a stroke is
    /// running. The stroke stays on the page it began on, and stops at its
    /// edges.
    pub fn pen_to(&mut self, client: (f64, f64)) {
        let Some(page) = (self.drawing.as_ref())
            .filter(|drawing| drawing.running)
            .and_then(|drawing| drawing.strokes.last())
            .map(|(page, ..)| *page)
        else {
            return;
        };
        let index = page - 1;
        let Some(on) = self.on_page(index, client) else {
            return;
        };
        let (x, y) = self.layout.unplace_on(index, on.0, on.1);
        let size = self.document.size_of(index);
        let at = [x.clamp(0.0, size.width), y.clamp(0.0, size.height)];
        let redact = self.drawing.as_ref().is_some_and(|drawing| drawing.redact);
        let Some((_, stroke, ..)) =
            (self.drawing.as_mut()).and_then(|drawing| drawing.strokes.last_mut())
        else {
            return;
        };
        // A box to black out keeps only its first corner and its last.
        if redact {
            stroke.truncate(1);
            stroke.push(at);
            return;
        }
        // A point that has not moved says nothing, as on the signature pad.
        if stroke
            .last()
            .is_some_and(|last| (last[0] - at[0]).abs() < 0.5 && (last[1] - at[1]).abs() < 0.5)
        {
            return;
        }
        stroke.push(at);
    }

    /// The button came up: the stroke is finished, and the next press begins
    /// another.
    pub fn pen_up(&mut self) {
        if let Some(drawing) = self.drawing.as_mut() {
            drawing.running = false;
            // A click is not a box to black out.
            if drawing.redact
                && (drawing.strokes.last()).is_some_and(|(_, corners, ..)| match corners[..] {
                    [[x0, y0], [x1, y1]] => (x1 - x0).abs() < 2.0 || (y1 - y0).abs() < 2.0,
                    _ => true,
                })
            {
                drawing.strokes.pop();
            }
        }
    }

    /// Take back the last stroke of a drawing not yet written. `false` when
    /// there is none, which lets Undo go on to the last write. A stroke
    /// taken back while it is being drawn ends there, and the pointer draws
    /// nothing more until it is pressed again.
    pub fn undo_stroke(&mut self) -> bool {
        let Some(drawing) = self.drawing.as_mut() else {
            return false;
        };
        drawing.running = false;
        drawing.strokes.pop().is_some()
    }

    /// The colours the bar offers for `nib`: the pen's dark inks, and those
    /// of the palette in use.
    pub fn nib_colours(&self, nib: crate::markup::Nib) -> Vec<String> {
        use crate::markup::{Nib, PEN_INKS};
        let mut offered = match nib {
            Nib::Pen => PEN_INKS.map(String::from).to_vec(),
            Nib::Highlighter => Vec::new(),
        };
        for colour in self.markup_colors(nib.offered_as()) {
            if !offered.iter().any(|had| had.eq_ignore_ascii_case(&colour)) {
                offered.push(colour);
            }
        }
        offered
    }

    /// The colour `nib` draws in until another is chosen: the last one used,
    /// as this nib is offered it, or else the first it is offered.
    fn colour_for(&self, nib: crate::markup::Nib) -> String {
        let offered = self.nib_colours(nib);
        (self.last_colour.as_deref())
            .and_then(|last| {
                (offered
                    .iter()
                    .find(|colour| colour.eq_ignore_ascii_case(last))
                    .cloned())
                .or_else(|| self.offered_as(last, nib.offered_as()))
            })
            .or_else(|| offered.into_iter().next())
            .unwrap_or_else(|| crate::sign::INK.to_string())
    }

    /// Draw the next strokes with the pen or the highlighter. Remembered for
    /// the next drawing while the window is open.
    pub fn choose_nib(&mut self, nib: crate::markup::Nib) {
        self.last_nib = nib;
        let colour = self.colour_for(nib);
        if let Some(drawing) = self.drawing.as_mut() {
            drawing.nib = nib;
            drawing.colour = colour;
        }
    }

    /// Draw the next strokes in this colour.
    pub fn choose_ink(&mut self, colour: &str) {
        self.last_colour = Some(colour.to_string());
        if let Some(drawing) = self.drawing.as_mut() {
            drawing.colour = colour.to_string();
        }
    }

    /// **Put the pen away, and write what was drawn.** The strokes on a page
    /// in one colour with one nib go in as one `/Ink`, all in one write with
    /// undo, as a highlight does.
    /// Answers `false` when the pen was not out, which lets Escape go on to
    /// the next thing it means.
    ///
    /// Until pdfium draws the strokes, they are shown over the page, so the
    /// drawing does not go and come back while the file is written.
    pub fn finish_drawing(&mut self) -> bool {
        let Some(drawing) = self.drawing.as_ref() else {
            return false;
        };
        // Redaction writes nothing into the document: putting it away
        // puts the boxes away.
        if drawing.strokes.is_empty() || drawing.redact {
            self.drawing = None;
            return true;
        }
        // The pen stays out, and `busy` has said why.
        if self.busy() {
            return true;
        }
        let Some(drawing) = self.drawing.take() else {
            return false;
        };
        let mut drawings: Vec<crate::markup::Drawn> = Vec::new();
        for (page, stroke, colour, nib) in drawing.strokes.iter().cloned() {
            let alike = |(on, _, by, with): &&mut crate::markup::Drawn| {
                *on == page && *by == colour && *with == nib
            };
            match drawings.iter_mut().find(alike) {
                Some((_, strokes, ..)) => strokes.push(stroke),
                None => drawings.push((page, vec![stroke], colour, nib)),
            }
        }
        // Beside a drawing written before whose page has not been drawn
        // again yet, which would otherwise go off the page until it is.
        self.inked.extend(drawings.iter().cloned());
        self.inked_until += 1;
        let mine = drawings.clone();
        let author = self.author();
        let drawn_on = self.document.stamp();
        self.write_step(
            self.store.journal().to_vec(),
            move |path| crate::markup::add_drawing(path, &drawings, &author),
            move |viewer, written| match written {
                // Nothing said: the drawing on the page is the answer.
                Ok(()) => viewer.ink_until_drawn(),
                // A new draft on disk, read in before this answer: the
                // strokes are places on the pages of the one that has gone,
                // so they go too.
                Err(_) if viewer.document.stamp() != drawn_on => {
                    viewer.inked_off(&mine);
                    viewer.notice = "The document changed on disk, so what was drawn and not yet written was put away.".into();
                }
                // Only the file can carry the strokes, so the pen comes out
                // again with them, for Done to try again.
                Err(refused) => {
                    viewer.inked_off(&mine);
                    viewer.drawing = Some(Drawing {
                        refused: true,
                        ..drawing
                    });
                    viewer.notice = format!("{refused} The drawing is still on the page.");
                }
            },
        );
        true
    }

    /// The strokes written are shown over their pages until each page has
    /// been drawn with them, and for [`INK_STAYS`] at most.
    fn ink_until_drawn(&mut self) {
        let event = Event::InkDrawn(self.inked_until);
        self.inked_by = crate::emit::now() + INK_STAYS;
        crate::emit::after(INK_STAYS, self.post.clone(), event.clone());
        (self.chosen).tell_landing(Some((self.post.clone(), event)));
    }

    /// The strokes of a drawing that was not written taken off the pages,
    /// and no more news of pages landing asked for once none are left. Those
    /// of a drawing written before it are waited for again, since the news
    /// they waited for carries a token this drawing replaced.
    fn inked_off(&mut self, drawings: &[crate::markup::Drawn]) {
        self.inked.retain(|drawn| !drawings.contains(drawn));
        match self.inked.is_empty() {
            true => self.chosen.tell_landing(None),
            false => self.ink_until_drawn(),
        }
    }

    /// Whether a drawing just written, with this token, is still shown over
    /// a page.
    pub(super) fn ink_waits(&self, token: u64) -> bool {
        token == self.inked_until && !self.inked.is_empty()
    }

    /// A page has been drawn from the document as it now stands, or
    /// [`INK_STAYS`] has passed since a drawing was written. The strokes
    /// over a page go once the page is on screen with the drawing in it, and
    /// all of them after [`INK_STAYS`], as a page scrolled away is not drawn
    /// again.
    pub fn ink_drawn(&mut self) {
        if crate::emit::now() >= self.inked_by {
            self.inked.clear();
        }
        let chosen = &self.chosen;
        self.inked.retain(|(page, ..)| !chosen.landed(page - 1));
        if self.inked.is_empty() {
            self.chosen.tell_landing(None);
        }
    }

    /// The strokes to show over page `page` (one-based): the drawing being
    /// made, and one on its way into the file. Each is its colour, its width
    /// in the page box's pixels, whether it is the highlighter's, and its
    /// points in the page box's pixels.
    pub(super) fn ink_on(&self, page: usize) -> Vec<Stroke> {
        let Some(index) = page.checked_sub(1) else {
            return Vec::new();
        };
        if self.layout.box_of(index).is_none() {
            return Vec::new();
        }
        let point = |x: f64, y: f64| {
            let placed = self.layout.place_on(
                index,
                Rect {
                    left: x,
                    top: y,
                    width: 0.0,
                    height: 0.0,
                },
            );
            (placed.left, placed.top)
        };
        // One point of the page, on screen.
        let unit = self.layout.place_on(
            index,
            Rect {
                left: 0.0,
                top: 0.0,
                width: 1.0,
                height: 1.0,
            },
        );
        let scale = unit.width.max(unit.height);
        let redact = self.drawing.as_ref().is_some_and(|drawing| drawing.redact);
        let drawing = (self.drawing.iter()).flat_map(|drawing| {
            (drawing.strokes.iter())
                .filter(|(on, ..)| *on == page)
                .map(|(_, stroke, colour, nib)| (stroke, colour, *nib, redact))
        });
        let going = (self.inked.iter()).filter(|(on, ..)| *on == page).flat_map(
            |(_, strokes, colour, nib)| {
                strokes
                    .iter()
                    .map(move |stroke| (stroke, colour, *nib, false))
            },
        );
        going
            .chain(drawing)
            .map(|(stroke, colour, nib, filled)| Stroke {
                colour: colour.clone(),
                width: nib.width() * scale,
                highlighter: nib == crate::markup::Nib::Highlighter,
                filled,
                points: match (filled, stroke.as_slice()) {
                    // A box to black out, from corner to corner.
                    (true, &[[x0, y0], .., [x1, y1]]) => {
                        vec![point(x0, y0), point(x1, y0), point(x1, y1), point(x0, y1)]
                    }
                    _ => (stroke.iter()).map(|&[x, y]| point(x, y)).collect(),
                },
            })
            .collect()
    }
}

/// How long a drawing written into the file is shown over its pages at the
/// most, if a page is not drawn again with it before then.
const INK_STAYS: std::time::Duration = std::time::Duration::from_secs(3);

/// A stroke's points as an `<svg>` polyline's. A single point is drawn as a
/// dot, from a second point a hair away.
pub(super) fn polyline(points: &[(f64, f64)]) -> String {
    let mut said: Vec<String> = (points.iter())
        .map(|(x, y)| format!("{x:.2},{y:.2}"))
        .collect();
    if let [(x, y)] = points {
        said.push(format!("{:.2},{y:.2}", x + 0.01));
    }
    said.join(" ")
}

/// **The pen's bar**, along the bottom of the document while the pen is
/// out: the pen and the highlighter, their colours, Undo while there is a
/// stroke to take back, and Done, which writes the drawing. Escape is Done
/// too.
#[component]
pub(super) fn DrawBar(
    viewer: Signal<Viewer>,
    nib: crate::markup::Nib,
    colour: String,
    drawn: bool,
    /// Whether the boxes are areas to black out. See
    /// [`Viewer::begin_redacting`].
    redact: bool,
    /// Each colour as written, and as the page shows it.
    colours: Vec<(String, String)>,
    ink: String,
) -> Element {
    use crate::markup::Nib;
    if redact {
        return rsx! {
            div { class: "draw-line",
                div {
                    class: "draw-bar",
                    onmousedown: move |event| event.stop_propagation(),
                    span { class: "draw-hint", "Drag over what to black out." }
                    span { class: "markup-divider" }
                    if drawn {
                        button {
                            class: "chip draw-undo",
                            onclick: move |_| { viewer.write().undo_stroke(); },
                            Icon { name: "undo", stroke: ink.clone() }
                            "Undo"
                        }
                    }
                    button {
                        class: "chip draw-cancel",
                        onclick: move |_| { viewer.write().finish_drawing(); },
                        Icon { name: "close", stroke: ink.clone() }
                        "Cancel"
                    }
                    if drawn {
                        button {
                            class: "chip action primary draw-redact",
                            onclick: move |_| viewer.write().save_redacted(),
                            "Save redacted copy…"
                        }
                    }
                }
            }
        };
    }
    rsx! {
        div { class: "draw-line",
            div {
                class: "draw-bar",
                // A press on the bar is not a stroke on the page under it.
                onmousedown: move |event| event.stop_propagation(),
                for (kind, icon, word) in [(Nib::Pen, "edit", "Pen"), (Nib::Highlighter, "highlighter", "Highlighter")] {
                    button {
                        key: "{word}",
                        class: if nib == kind { "chip draw-nib on" } else { "chip draw-nib" },
                        "data-nib": "{word}",
                        "aria-pressed": "{nib == kind}",
                        onclick: move |_| viewer.write().choose_nib(kind),
                        Icon { name: icon, stroke: ink.clone() }
                        "{word}"
                    }
                }
                span { class: "markup-divider" }
                for (written, shown) in colours {
                    button {
                        key: "{written}",
                        class: if written.eq_ignore_ascii_case(&colour) { "draw-swatch on" } else { "draw-swatch" },
                        "data-colour": "{written}",
                        "aria-label": "Draw in {written}",
                        style: "background: {shown};",
                        onclick: {
                            let written = written.clone();
                            move |_| viewer.write().choose_ink(&written)
                        },
                    }
                }
                span { class: "markup-divider" }
                if drawn {
                    button {
                        class: "chip draw-undo",
                        onclick: move |_| { viewer.write().undo_stroke(); },
                        Icon { name: "undo", stroke: ink.clone() }
                        "Undo"
                    }
                }
                button {
                    class: "chip draw-done",
                    onclick: move |_| { viewer.write().finish_drawing(); },
                    Icon { name: "check", stroke: ink.clone() }
                    "Done"
                }
            }
        }
    }
}

/// One stroke shown over a page. See [`Viewer::ink_on`].
#[derive(Clone, Debug, PartialEq)]
pub struct Stroke {
    pub colour: String,
    pub width: f64,
    pub highlighter: bool,
    /// A box to black out, filled, rather than a line. See
    /// [`Drawing::redact`].
    pub filled: bool,
    pub points: Vec<(f64, f64)>,
}
