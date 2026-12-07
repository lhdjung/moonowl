//! Signing a document, in the sense almost everybody means by the word.
//!
//! A reader draws their name once, keeps it, and drops it onto a page as a
//! `/Subtype /Ink` annotation — the specification's own annotation for
//! something drawn by hand, with the strokes in `/InkList`.
//!
//! **It is ink, and it proves nothing.** `signing-assessment.md` is the long
//! form: "signing" is two unrelated features wearing one word, and a
//! *cryptographic* signature — a `/Sig` holding a detached CMS blob over a
//! byte range — is the other one. Neither renderer in this repository can
//! write one, and the hard half is not the writing but the trust. The words
//! the window uses say so rather than implying the green tick.
//!
//! A document that already carries a cryptographic signature can still be
//! signed with ink. The ink is appended after the signed bytes as an
//! incremental update (`objects::incremental`), so the signature stays valid.
//! A certified document whose `/DocMDP` is below `/P 3` refuses the ink, and a
//! signed document that cannot be written that way is not written at all.
//!
//! **Ink rather than a stamp**, which is what the assessment reached for and
//! what Preview writes. Three reasons, and the third decided it: it is vector,
//! so a signature read at 400% is drawn from its strokes; it needs no
//! rasteriser, and the only one in this crate is behind the `harness` feature
//! and deliberately not in the binary; and `/Ink` is *the annotation that
//! means this*, so every other reader shows one as what it is and offers to
//! delete it.
//!
//! A signature is kept in the config directory as one TOML file, the way a
//! theme is: a small thing somebody may want to copy to another machine.
//! The strokes are normalised **by height** — y runs 0 to 1 and x runs to
//! however wide the hand made it — so `aspect` is a real number and one
//! multiplication does both axes. Normalising each axis into a unit box
//! throws the shape away: every signature would come back square.

use pdfium_render::prelude::{
    PdfColor, PdfDocument, PdfPageAnnotationCommon, PdfPageObjectCommon, PdfPageObjectsCommon,
    PdfPagePathObject, PdfPoints, PdfRect, PdfiumLibraryBindingsAccessor, FS_POINTF,
};
use serde::{Deserialize, Serialize};

use crate::render::Rect;

/// How wide a stroke is drawn, as a fraction of the signature's height.
///
/// A fraction rather than a number of points, because a signature dropped
/// small and a signature dropped large should look like the same hand. At
/// 1/28th, a signature 40 points tall is drawn with a 1.4pt nib, which is
/// about what a fine liner leaves on paper.
const NIB: f32 = 1.0 / 28.0;

/// The thinnest a nib may get, in points. A signature dropped very small would
/// otherwise be drawn with a stroke pdfium renders as nothing at all.
const THINNEST: f32 = 0.4;

/// What a signature is drawn in, unless the reader says otherwise: the blue of
/// a ballpoint rather than black, which is what people actually sign in and
/// what tells a signature apart from the printing under it at a glance.
pub const INK: &str = "#1c3f94";

/// One signature, as it is kept on disk and as it is drawn.
///
/// The strokes are **normalised by height**: y runs 0 to 1 downwards and x runs
/// 0 to however wide the signature is against its own height, so a name twice as
/// wide as it is tall has x running 0 to 2 and [`Signature::aspect`] answers 2.
///
/// **One scale for both axes** keeps a signature the shape it was written:
/// stretching each axis to 0-1 separately would throw the shape away, and
/// every signature would come back square.
///
/// Height carries the 1 because height is what a reader means by how big a
/// signature should be — see `HAND_HEIGHT` in the app.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Signature {
    /// What the reader calls it. Several are allowed — a full name and a set
    /// of initials is the ordinary pair — so they need telling apart.
    pub name: String,
    /// Its id, which is its file name without the extension. Empty for a
    /// signature that has not been saved yet, which is what [`save`] mints
    /// one for.
    #[serde(default)]
    pub id: String,
    /// The strokes, each a run of points the pointer passed through with the
    /// button down. A stroke of one point is a dot and is kept: a dot over an
    /// i is a stroke of one point.
    #[serde(default)]
    pub strokes: Vec<Vec<[f64; 2]>>,
}

impl Signature {
    /// Whether there is anything to draw. A signature with no strokes is a pad
    /// nobody drew on, and it is refused rather than saved: an empty file in
    /// the list is a row that does nothing when it is chosen.
    pub fn is_empty(&self) -> bool {
        self.strokes.iter().all(|stroke| stroke.is_empty())
    }

    /// The box the strokes actually occupy: left, top, right, bottom. `None`
    /// for a signature with no points in it at all.
    fn bounds(&self) -> Option<(f64, f64, f64, f64)> {
        self.strokes.iter().flatten().fold(None, |bounds, point| {
            let (x, y) = (point[0], point[1]);
            Some(match bounds {
                None => (x, y, x, y),
                Some((left, top, right, bottom)) => {
                    (left.min(x), top.min(y), right.max(x), bottom.max(y))
                }
            })
        })
    }

    /// How wide it is against its height, which is what decides the box it is
    /// dropped into: a signature is drawn to a height and takes whatever width
    /// its own shape asks for.
    ///
    /// One, for a signature with no extent — a single dot, or nothing at all.
    /// A ratio of zero would be a box with no width, and an annotation with no
    /// width is drawn by nothing.
    pub fn aspect(&self) -> f64 {
        match self.bounds() {
            Some((left, top, right, bottom)) if bottom > top && right > left => {
                (right - left) / (bottom - top)
            }
            _ => 1.0,
        }
    }

    /// The strokes moved to the origin and scaled so that they are one unit
    /// tall, keeping their shape.
    ///
    /// This is done on the way *in*, at [`save`], rather than on the way out —
    /// so the file holds a signature already trimmed, and what is on disk is
    /// what will be drawn. A signature normalised on every use would be a file
    /// whose meaning depended on the code reading it.
    ///
    /// **One scale for both axes**, which is the whole of what this function
    /// has to get right. See the note on
    /// [`Signature`].
    pub fn trimmed(&self) -> Signature {
        let Some((left, top, right, bottom)) = self.bounds() else {
            return self.clone();
        };
        let down = bottom - top;
        let across = right - left;
        // A signature that is one straight horizontal line has no height to
        // divide by. It is scaled by its width instead and set on the middle
        // line, which is where a line drawn across a pad belongs — the
        // alternative is dividing by nothing and writing infinities into
        // somebody's file.
        let (scale, middle) = if down > f64::EPSILON {
            (down, 0.0)
        } else if across > f64::EPSILON {
            (across, 0.5)
        } else {
            // A single dot: nothing to scale by, and nothing that needs it.
            (1.0, 0.0)
        };
        Signature {
            strokes: self
                .strokes
                .iter()
                .map(|stroke| {
                    stroke
                        .iter()
                        .map(|point| [(point[0] - left) / scale, (point[1] - top) / scale + middle])
                        .collect()
                })
                .collect(),
            ..self.clone()
        }
    }
}

/// One signature already in a document, as it is read back out of it.
///
/// The neighbour of [`crate::markup::Mark`], identified the same way: the page
/// and where it sits among that page's annotations, good for as long as the
/// document is the one it was read from. Every write is followed by a reopen, so
/// an index never crosses one.
///
/// **The strokes are not read back.** What the interface needs is that there is
/// a signature, where it is, and who it says made it. Nothing draws these — the
/// renderer draws them, because they are in the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Written {
    /// Ink: a name drawn by a hand, in an `/Ink` annotation.
    Hand,
    /// Type: a date or a line of text, in a `/Stamp`. See [`place_text`] for
    /// why a stamp and not the `/FreeText` the specification has for it.
    Line,
    /// A picture, in a `/Stamp` whose `/NM` begins with [`PICTURE_NAME`].
    /// See [`place_picture`].
    Picture,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    /// Which of the two things this reader writes it is.
    pub kind: Written,
    /// One-based, as every page number in this crate is.
    pub page: usize,
    /// Where it sits among the annotations of that page.
    pub index: usize,
    /// Its box, in the page's own points counting from the top left.
    pub at: Rect,
    /// What it is called in the list: for ink, the annotation's creator, which
    /// is the signature's name; for a line, the words themselves. Both are set
    /// by the write and left alone for an annotation this reader did not put
    /// there.
    pub by: String,
}

/* ------------------------------------------------------------ the store */

/// Where the signatures live inside a config directory: one file each, beside
/// the themes.
///
/// **The directory is passed in rather than asked for**, which is the shape
/// `theme::load_all` and `settings::load` already have and is not a matter of
/// taste: `config_dir()` reads an environment variable, one process has one of
/// those, and `cargo test` runs a file's tests on several threads at once. A
/// store that reached for the ambient directory would have every test in this
/// file writing into whichever one the last of them set.
pub fn dir(config: &std::path::Path) -> std::path::PathBuf {
    config.join("signatures")
}

/// Every signature the reader has kept, by name.
///
/// **A file that will not parse is skipped rather than fatal**, which is
/// `theme::load_all`'s rule and is right for the same reason: these are files
/// somebody may have edited by hand, and one bad one must not take the list
/// with it. Sorted by name, because the order of a directory is nobody's
/// intention.
pub fn load_all(config: &std::path::Path) -> Vec<Signature> {
    let Ok(entries) = std::fs::read_dir(dir(config)) else {
        return Vec::new();
    };
    let mut out: Vec<Signature> = entries
        .flatten()
        .filter(|entry| entry.path().extension().is_some_and(|kind| kind == "toml"))
        .filter_map(|entry| {
            let body = std::fs::read_to_string(entry.path()).ok()?;
            let mut signature: Signature = toml::from_str(&body).ok()?;
            // The id is the file name, whatever the file says — the same rule
            // `theme.rs` uses, and for the same reason: a file copied to
            // another machine under a new name is that new signature, and two
            // files claiming one id would be one signature that cannot be
            // deleted.
            signature.id = entry
                .path()
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or_default()
                .to_string();
            (!signature.id.is_empty() && !signature.is_empty()).then_some(signature)
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
    out
}

/// Keep one, trimmed, and answer what it was stored as.
///
/// A signature with no id is given one made from its name, which is what makes
/// the file findable by somebody looking in the directory. Two signatures
/// called the same thing get `-2`, `-3` and so on rather than one quietly
/// replacing the other.
pub fn save(config: &std::path::Path, signature: &Signature) -> Result<Signature, String> {
    let stored = named(config, signature, &[])?;
    write(config, &stored)?;
    Ok(stored)
}

/// The signature as it will be stored — trimmed, named and given an id — with
/// nothing written yet. The half the interface needs an answer to.
///
/// `pending` is what the reader has kept and the scribe may not have written
/// yet: its ids are taken too, or two quick saves under one name would be
/// given the same file.
pub fn named(
    config: &std::path::Path,
    signature: &Signature,
    pending: &[Signature],
) -> Result<Signature, String> {
    if signature.is_empty() {
        return Err("There is nothing drawn to keep.".into());
    }
    let mut stored = signature.trimmed();
    if stored.name.trim().is_empty() {
        stored.name = "Signature".to_string();
    }
    if stored.id.trim().is_empty() {
        stored.id = mint(config, &stored.name, pending);
    }
    Ok(stored)
}

/// …and the half that touches the disk, which the reader runs on the scribe's
/// thread rather than on the one drawing the window.
pub fn write(config: &std::path::Path, stored: &Signature) -> Result<(), String> {
    let body = toml::to_string_pretty(stored).map_err(|e| e.to_string())?;
    let file = dir(config).join(format!("{}.toml", stored.id));
    crate::atomic_write(&file, body.as_bytes())
}

/// Take one off the list, and off the disk.
pub fn forget(config: &std::path::Path, id: &str) -> Result<(), String> {
    let file = named_file(config, id)?;
    std::fs::remove_file(file).map_err(|e| e.to_string())
}

/// The file a signature is kept in, and the refusal of an id that is not one.
/// Asked on the main thread so that the reader is told at once; the removal
/// itself goes to the scribe.
pub fn named_file(config: &std::path::Path, id: &str) -> Result<std::path::PathBuf, String> {
    if id.trim().is_empty() || id.contains(['/', '\\']) || id.contains("..") {
        return Err("That is not a signature.".into());
    }
    Ok(dir(config).join(format!("{id}.toml")))
}

/// A file name from a name: lower case, spaces to hyphens, nothing that is not
/// a letter or a digit, and a number on the end if the name is taken.
fn mint(config: &std::path::Path, name: &str, pending: &[Signature]) -> String {
    let stem: String = name
        .chars()
        .map(|ch| {
            if ch.is_alphanumeric() {
                ch.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .to_string();
    let stem = if stem.is_empty() {
        "signature".to_string()
    } else {
        stem
    };
    let taken = |id: &str| {
        pending.iter().any(|kept| kept.id == id) || dir(config).join(format!("{id}.toml")).exists()
    };
    if !taken(&stem) {
        return stem;
    }
    // Two is where a second one starts, which is how anybody numbers a second
    // copy of anything. The ceiling is there so that a directory somebody has
    // filled by hand cannot spin.
    (2..1000)
        .map(|nth| format!("{stem}-{nth}"))
        .find(|id| !taken(id))
        .unwrap_or(stem)
}

/* ------------------------------------------------- into the document */

/* ------------------------------------- what the document is already signed with */

/// One cryptographic signature the document already carries, as pdfium reads
/// it.
///
/// **The other column of `signing-assessment.md`, read rather than written.**
/// Nothing here can make one; pdfium's whole signature surface is read-only,
/// which is a reason to read them rather than a reason to say nothing.
///
/// **The assessment said the eight getters are enough for "signed by X, and the
/// bytes still match the range that was signed". They are not**, and this is
/// what they are enough for:
///
/// * *There is no name getter.* The signer's name lives in the certificate
///   inside the PKCS#7 blob, and reading it means parsing DER and deciding
///   which of several common names in a chain is the subject's. A guess there
///   is worse than silence, so nothing here guesses.
/// * *There is no digest check.* "The bytes still match" means hashing the
///   byte ranges and comparing against the message digest in the blob, which
///   is the same DER parse plus a hash. Not done, and not claimed.
/// * *Two of the eight getters are unreachable.* `FPDFSignatureObj_GetByteRange`
///   and `GetSubFilter` exist in the bindings and `pdfium-render 0.9.3` wraps
///   neither, and it keeps `PdfSignature`'s handle and `PdfDocument`'s handle
///   both `pub(crate)` — so there is no door onto them from outside the crate.
///   That is what would have answered "was anything appended after this was
///   signed", which is the one useful thing obtainable without any crypto at
///   all.
///
/// What is left is four facts, every one of them certain, and the first is the
/// one worth having.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Seal {
    /// **Whether anything has actually been signed.** A `/FT /Sig` field with
    /// no `/V` is a *place* for a signature — the blank line at the foot of a
    /// contract — and `FPDF_GetSignatureCount` counts it exactly the same as a
    /// signed one. Telling them apart is `/Contents`, and it is the difference
    /// between warning a reader that they are about to break a signature and
    /// warning them about a signature nobody has made.
    pub filled: bool,
    /// When it says it was signed: the `/M` entry, in words. Empty when it
    /// gives none.
    pub when: String,
    /// The same, as a date for a program to read. `None` when it gives none
    /// or it cannot be read.
    pub made: Option<crate::markup::PdfDate>,
    /// Why, in the signer's own words. Empty when they gave none.
    pub reason: String,
    /// The DocMDP level, when it sets one: 1 permits no change at all, 2
    /// permits filling in forms and signing, 3 permits annotations as well.
    /// `None` is the ordinary case and means the signature certifies nothing
    /// beyond itself.
    pub locks: Option<u8>,
}

impl Seal {
    /// The one line the window shows under it. Says only what is known, and
    /// says plainly when that is nothing.
    pub fn says(&self) -> String {
        if !self.filled {
            return "waiting to be signed".to_string();
        }
        let mut said = Vec::new();
        if !self.when.is_empty() {
            said.push(format!("signed {}", self.when));
        }
        if !self.reason.is_empty() {
            said.push(self.reason.clone());
        }
        match self.locks {
            // Worth a sentence of its own: a level 1 certification says the
            // document is not to be changed by anybody, which is a stronger
            // claim than "somebody signed this" and is the one that makes ink
            // on top of it an actual disagreement.
            Some(1) => said.push("permits no changes".to_string()),
            Some(_) => said.push("certified".to_string()),
            None => {}
        }
        if said.is_empty() {
            "it says nothing about when or why".to_string()
        } else {
            said.join(" · ")
        }
    }
}

/// Every seal a document carries, read off the document already open.
///
/// **Not opened again here.** It was, and that is a second load of the whole
/// file under pdfium's one lock — seconds on a scan, in the middle of the
/// gesture that opens the Sign window, and again after every recompile while
/// it is up. See [`crate::render::PageSource::seals`].
pub(crate) fn seals_of(document: &pdfium_render::prelude::PdfDocument) -> Vec<Seal> {
    document
        .signatures()
        .iter()
        .map(|signature| Seal {
            filled: !signature.bytes().is_empty(),
            when: in_words(&signature.signing_date().unwrap_or_default()),
            made: (signature.signing_date()).and_then(|raw| crate::markup::shown_date(&raw)),
            reason: signature.reason().unwrap_or_default(),
            locks: signature
                .modification_detection_permission()
                .ok()
                .map(|level| {
                    use pdfium_render::prelude::PdfSignatureModificationDetectionPermission as Mdp;
                    match level {
                        Mdp::Mdp1 => 1,
                        Mdp::Mdp2 => 2,
                        Mdp::Mdp3 => 3,
                    }
                }),
        })
        .collect()
}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// A PDF date in words: `D:20240314093000+01'00'` becomes `14 March 2024`,
/// on the reader's own clock (see [`crate::markup::shown`]).
///
/// Anything that is not that shape is handed back **unchanged** rather than
/// dropped or guessed at. A date is a fact the document is asserting, and the
/// two wrong answers are showing nothing and showing a date that is not the
/// one written down; showing the string as written is neither.
pub fn in_words(raw: &str) -> String {
    match crate::markup::shown(raw) {
        Some((at, _)) => at.format("%-d %B %Y").to_string(),
        None => raw.to_string(),
    }
}

/// Today, written the way somebody dates a form: `14 March 2024`.
///
/// **In UTC**, and there is no timezone crate here to do better. A date is
/// wrong by a day for a few hours either side of midnight in the far east and
/// the far west, and the answer to that is that it is offered as the *initial*
/// value of a field somebody can type into rather than stamped on their behalf.
/// Reaching for a timezone database to fill in a text field would be the wrong
/// trade.
pub fn today() -> String {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_secs() as i64)
        .unwrap_or(0);
    let (year, month, day) = civil(seconds.div_euclid(86_400));
    format!("{day} {} {year}", MONTHS[(month - 1) as usize])
}

/// Days since the epoch, as a date. Howard Hinnant's `civil_from_days`, which
/// is the standard answer and is exact for every date this will ever be handed.
fn civil(days: i64) -> (i64, u32, u32) {
    // Shifted so that the era begins on 1 March, which is what makes the leap
    // day the last day of the year and the whole thing branchless.
    let shifted = days + 719_468;
    let era = if shifted >= 0 {
        shifted
    } else {
        shifted - 146_096
    } / 146_097;
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let months = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * months + 2) / 5 + 1) as u32;
    let month = if months < 10 { months + 3 } else { months - 9 } as u32;
    (year_of_era + era * 400 + i64::from(month <= 2), month, day)
}

/// Put a signature on a page.
///
/// `at` is where it goes, in the page's own points counting **from the top
/// left** — the space the selection, the links and the marks all work in, and
/// the space this crate flips exactly once, here.
///
/// The width of the box is ignored and computed from the height and the
/// signature's own shape, for the reason [`Signature::aspect`] gives: a
/// signature is drawn to a height and is whatever width its hand makes it.
/// Passing a box whose width is wrong would squash somebody's name.
pub fn place(
    path: &str,
    page: usize,
    at: Rect,
    turn: u32,
    signature: &Signature,
    ink: &str,
) -> Result<(), String> {
    if signature.is_empty() {
        return Err("There is nothing drawn to sign with.".into());
    }
    let [red, green, blue] = crate::palette::read_colour(ink).ok_or("That is not a colour.")?;
    crate::markup::edit(path, |document| {
        ink_one(document, page, at, turn, signature, (red, green, blue))
    })
}

/// One signature on one page, inside the one open the gesture costs.
fn ink_one(
    document: &mut PdfDocument<'static>,
    page: usize,
    at: Rect,
    turn: u32,
    signature: &Signature,
    (red, green, blue): (u8, u8, u8),
) -> Result<(), String> {
    // **The page's height is read first and the page is then let go of**,
    // because a path object is made against the *document* and the document
    // cannot be borrowed while a page out of it is. So: ask the height, build
    // every stroke, and only then take the page mutably to hang them on.
    let space = {
        let page_ref = document
            .pages()
            .get(page.saturating_sub(1) as i32)
            .map_err(|e| format!("page {page}: {e}"))?;
        crate::markup::Space::of(&page_ref)
    };
    let height = at.height.max(1.0);
    // **One scale, and it is the height.** The strokes are height-normalised —
    // see [`Signature::trimmed`] — so x and y are measured in the same unit and
    // multiplying them by different numbers is what squashes a name.
    let width = height * signature.aspect();
    let nib = (height as f32 * NIB).max(THINNEST);
    let colour = PdfColor::new(red, green, blue, 255);

    // A point becomes a point on the page: across from the left edge of the
    // box, and *up* from the bottom of the page, because PDF counts from there
    // and everything else in this crate counts from the top. `at.top` is the
    // top of the box measured down from the top of the page and the point is
    // measured down from the top of the box, so the pair of them come off the
    // page height together.
    //
    // Through [`crate::markup::Space`], a point at a time, so a hand put on a
    // page the file turns is the right way up on the page as it is looked at.
    // On a view the reader has turned, it reads across the page as they see
    // it, from the top left of `at` as they see it, as a line of text does.
    let (right, down) = view_axes(turn);
    let along = |x: f64, y: f64| {
        (
            at.left + right.0 * x + down.0 * y,
            at.top + right.1 * x + down.1 * y,
        )
    };
    let onto = |point: &[f64; 2]| {
        let (x, y) = along(point[0] * height, point[1] * height);
        let (x, y) = space.point_up(x, y);
        (x as f32, y as f32)
    };

    let mut paths = Vec::new();
    let mut ink_list = Vec::new();
    for stroke in &signature.strokes {
        let Some(first) = stroke.first() else {
            continue;
        };
        let mut points: Vec<FS_POINTF> = stroke
            .iter()
            .map(|point| {
                let (x, y) = onto(point);
                FS_POINTF { x, y }
            })
            .collect();
        let (x, y) = onto(first);
        let mut path = PdfPagePathObject::new(
            document,
            PdfPoints::new(x),
            PdfPoints::new(y),
            Some(colour),
            Some(PdfPoints::new(nib)),
            None,
        )
        .map_err(|e| format!("the signature could not be drawn: {e}"))?;
        for point in stroke.iter().skip(1) {
            let (x, y) = onto(point);
            path.line_to(PdfPoints::new(x), PdfPoints::new(y))
                .map_err(|e| format!("a stroke was refused: {e}"))?;
        }
        // **A stroke of one point is a dot, and a path of one point draws
        // nothing.** pdfium emits a `m` with no `l` after it, which is a
        // current point and not a mark. So a lone point is given a second one
        // a hair away, which the round cap turns into the dot it was meant to
        // be.
        if stroke.len() == 1 {
            path.line_to(PdfPoints::new(x + 0.01), PdfPoints::new(y))
                .map_err(|e| format!("a stroke was refused: {e}"))?;
            points.push(FS_POINTF { x: x + 0.01, y });
        }
        paths.push(path);
        ink_list.push(points);
    }

    let mut page_ref = document
        .pages()
        .get(page.saturating_sub(1) as i32)
        .map_err(|e| format!("page {page}: {e}"))?;
    let mut annotation = page_ref
        .annotations_mut()
        .create_ink_annotation()
        .map_err(|e| format!("the signature could not be placed: {e}"))?;
    // An annotation with no bounds is not drawn — the same rule the highlight
    // path found, in the same words.
    annotation
        .set_bounds(box_of(along, height, width, &space))
        .map_err(|e| format!("the signature could not be placed: {e}"))?;
    let _ = annotation.set_creator(&signature.name);
    printed(&mut annotation)?;
    for path in paths {
        annotation
            .objects_mut()
            .add_path_object(path)
            .map_err(|e| format!("a stroke was refused: {e}"))?;
    }
    // **And the strokes as an `/InkList`**, which the specification requires
    // of an ink annotation. The appearance stream is what is drawn, but
    // another reader that edits or flattens the signature works from the
    // list. `pdfium-render` does not write one, so pdfium is asked directly,
    // for the annotation just added, which is the last on the page.
    let bindings = page_ref.bindings();
    let handle = bindings.get_handle_from_page(&page_ref);
    let listed = unsafe {
        let count = bindings.FPDFPage_GetAnnotCount(handle);
        let annot = bindings.FPDFPage_GetAnnot(handle, count - 1);
        if annot.is_null() {
            false
        } else {
            let added = ink_list.iter().all(|points| {
                bindings.FPDFAnnot_AddInkStroke(annot, points.as_ptr(), points.len() as _) >= 0
            });
            bindings.FPDFPage_CloseAnnot(annot);
            added
        }
    };
    if !listed {
        return Err("the signature's strokes could not be listed".into());
    }
    Ok(())
}

/* --------------------------------------------------- a date, and a line of text */

/// How tall a line of text is put down, in points. A signature is 40 and this
/// is deliberately smaller: the name is the thing being said and the date under
/// it is a note about the name.
pub const LINE_HEIGHT: f64 = 11.0;

/// The directions, in the page as it is drawn, of right and of down in a
/// view turned clockwise by `turn` degrees.
pub fn view_axes(turn: u32) -> ((f64, f64), (f64, f64)) {
    match turn {
        90 => ((0.0, -1.0), (1.0, 0.0)),
        180 => ((-1.0, 0.0), (0.0, -1.0)),
        270 => ((0.0, 1.0), (-1.0, 0.0)),
        _ => ((1.0, 0.0), (0.0, 1.0)),
    }
}

/// Put a line of text on a page — a date, a place, a name in type, whatever
/// the form under a signature is asking for.
///
/// `signing-assessment.md` names this beside the drawing and gives the reason
/// in six words: *the form under a signature usually wants both*. A signature
/// on its own is half of what people are actually asked to fill in.
///
/// **It is a `/Stamp` and not a `/FreeText`**, which is the annotation the
/// specification has for exactly this and is unreachable. `pdfium-render`
/// exposes `objects_mut()` on ink and stamp alone, and a free text annotation
/// with nothing in its appearance stream is text no reader draws — pdfium's own
/// included. So the text goes into a stamp's appearance stream as a real text
/// object, which every reader draws because there is nothing to generate. It
/// is in Helvetica, or in a system font put into the file when the line has
/// letters Helvetica lacks.
pub fn place_text(
    path: &str,
    page: usize,
    at: Rect,
    turn: u32,
    line: &str,
    ink: &str,
) -> Result<(), String> {
    let line = line.trim();
    if line.is_empty() {
        return Err("There is nothing typed to put on the page.".into());
    }
    let [red, green, blue] = crate::palette::read_colour(ink).ok_or("That is not a colour.")?;
    let line = line.to_string();
    crate::markup::edit(path, |document| {
        text_one(document, page, at, turn, &line, (red, green, blue))
    })
}

/// One line on one page, inside the one open the gesture costs.
fn text_one(
    document: &mut PdfDocument<'static>,
    page: usize,
    at: Rect,
    turn: u32,
    line: &str,
    (red, green, blue): (u8, u8, u8),
) -> Result<(), String> {
    let space = {
        let page_ref = document
            .pages()
            .get(page.saturating_sub(1) as i32)
            .map_err(|e| format!("page {page}: {e}"))?;
        crate::markup::Space::of(&page_ref)
    };
    let size = at.height.max(1.0);
    // The font is asked for first: `fonts_mut` takes the document mutably and
    // the text object takes it again, so the token has to be out before the
    // second borrow begins. A token is a handle and not a borrow, which is why
    // this works at all.
    //
    // Helvetica is one of the fonts every reader has, so it is not put into
    // the file, but it has only the Western European letters. A line with
    // any other letter in it, "Dvořák" or a name in Cyrillic, is set in a
    // system font that has them all, and that font goes into the file.
    let font = if line.chars().all(in_win_ansi) {
        document.fonts_mut().helvetica()
    } else {
        let bytes = font_for(line).ok_or(
            "No font on this computer has every letter of that line, so it cannot be put on the page.",
        )?;
        // Only the glyphs the line uses go into the file. A whole system
        // font is close to a megabyte, and Arial Unicode is 23.
        let bytes = subset(&bytes, line).unwrap_or(bytes);
        document
            .fonts_mut()
            .load_true_type_from_bytes(&bytes, true)
            .map_err(|e| format!("the font for the text could not be loaded: {e}"))?
    };
    let mut object = pdfium_render::prelude::PdfPageTextObject::new(
        document,
        line,
        font,
        PdfPoints::new(size as f32),
    )
    .map_err(|e| format!("the text could not be set: {e}"))?;
    object
        .set_fill_color(PdfColor::new(red, green, blue, 255))
        .map_err(|e| format!("the text could not be coloured: {e}"))?;
    // Asked of the object rather than guessed from the character count,
    // because Helvetica is proportional and a date is mostly digits and spaces.
    // A refusal falls back to half the size a character, which is about right
    // for type and is only ever the annotation's box. Measured before it is
    // turned: after, `width()` is the turned line's height.
    let width = object
        .width()
        .map(|points| points.value as f64)
        .unwrap_or(size * 0.5 * line.chars().count() as f64);
    // **`at.top` is the top of the line and a text object sits on its
    // baseline**, so the descender's worth of room comes off before the flip.
    // A fifth of the size is Helvetica's, near enough for a date on a form and
    // the difference nobody would see.
    //
    // Turned first, against the page's own `/Rotate`, so the line reads
    // across the page as it is looked at.
    //
    // On a view the reader has turned, the line reads across the page as
    // they see it, from the top left of `at` as they see it.
    let (right, down) = view_axes(turn);
    let along = |x: f64, y: f64| {
        (
            at.left + right.0 * x + down.0 * y,
            at.top + right.1 * x + down.1 * y,
        )
    };
    let (x, baseline) = {
        let (x, y) = along(0.0, size * 0.8);
        space.point_up(x, y)
    };
    let turned = (space.turned() + turn as f32) % 360.0;
    if turned != 0.0 {
        object
            .rotate_counter_clockwise_degrees(turned)
            .map_err(|e| format!("the text could not be placed: {e}"))?;
    }
    object
        .translate(PdfPoints::new(x as f32), PdfPoints::new(baseline as f32))
        .map_err(|e| format!("the text could not be placed: {e}"))?;

    let mut page_ref = document
        .pages()
        .get(page.saturating_sub(1) as i32)
        .map_err(|e| format!("page {page}: {e}"))?;
    let mut annotation = page_ref
        .annotations_mut()
        .create_stamp_annotation()
        .map_err(|e| format!("the text could not be placed: {e}"))?;
    let (one, two) = (along(0.0, -size * 0.3), along(width, size * 1.1));
    annotation
        .set_bounds(space.up(&Rect {
            left: one.0.min(two.0),
            top: one.1.min(two.1),
            width: (one.0 - two.0).abs(),
            height: (one.1 - two.1).abs(),
        }))
        .map_err(|e| format!("the text could not be placed: {e}"))?;
    // What it says, so that the row in the window listing it can show the words
    // rather than "a stamp".
    let _ = annotation.set_contents(line);
    printed(&mut annotation)?;
    annotation
        .objects_mut()
        .add_text_object(object)
        .map_err(|e| format!("the text was refused: {e}"))?;
    Ok(())
}

/* ------------------------------------------------------------ a picture */

/// How the `/NM` of a picture this reader placed begins. See
/// [`Written::Picture`].
pub(crate) const PICTURE_NAME: &str = "moonowl-picture";

/// How large a picture's pixel is on the page, in points, before it is made
/// smaller to fit: a pixel of a screen, at 96 to the inch.
const PICTURE_PIXEL: f64 = 0.75;

/// How many pixels to the inch a picture keeps at the size it is placed
/// at. A picture with more is made smaller before it goes into the file.
const PICTURE_DPI: f64 = 300.0;

/// **Put a picture on a page**: a PNG or a JPEG, from the file at `file`,
/// with its top left at `at` in the page's own points, as large as it is at
/// [`PICTURE_PIXEL`] and no larger than `most`, keeping its shape. `turn`
/// is how the reader has the page turned, as for [`place_text`], so that
/// the picture is upright as they see it, and `most` is its width and
/// height as they see them. A picture that would run off the page is moved
/// onto it.
///
/// It is a `/Stamp` whose appearance is the picture, which every reader
/// draws, and `description` is its `/Contents`, which a screen reader reads
/// out in its place. The picture goes in as the organiser puts one on a
/// page of its own: a JPEG as it is, and a PNG made into a PDF in another
/// process. A picture with more than [`PICTURE_DPI`] at the size it is
/// placed at is made smaller there first, and a JPEG stays a JPEG. That
/// page is then drawn into the stamp as a form.
///
/// With `multiply`, the picture is multiplied into the page, so that the
/// white paper a signature was photographed on is not drawn over the page.
#[allow(clippy::too_many_arguments)]
pub fn place_picture(
    path: &str,
    page: usize,
    at: (f64, f64),
    most: (f64, f64),
    turn: u32,
    file: &str,
    description: &str,
    multiply: bool,
) -> Result<(), String> {
    let pixels = crate::arrange::picture_pixels(file)?;
    let (wide, high) = picture_size(pixels, most);
    let longest = (wide.max(high) * PICTURE_DPI / 72.0).ceil() as u32;
    let picture = crate::arrange::picture_as_pdf(file, longest.max(1))?;
    crate::markup::edit(path, |document| {
        let shape = Shape {
            at,
            most,
            turn,
            pixels,
            multiply,
        };
        picture_one(document, page, shape, &picture, description)
    })
}

/// How large the picture at `file` is put on a page by [`place_picture`]
/// with `most` for its largest, in points, as the reader sees it.
pub fn picture_fits(file: &str, most: (f64, f64)) -> Result<(f64, f64), String> {
    Ok(picture_size(crate::arrange::picture_pixels(file)?, most))
}

/// How large a picture of `pixels` is on the page, in points: as large as
/// it is, and then smaller to fit `most`, keeping its shape. The picture's
/// page keeps its shape but not its size, so the size is the pixels'.
fn picture_size(pixels: (u32, u32), most: (f64, f64)) -> (f64, f64) {
    let (wide, high) = (
        pixels.0.max(1) as f64 * PICTURE_PIXEL,
        pixels.1.max(1) as f64 * PICTURE_PIXEL,
    );
    let scale = (most.0 / wide).min(most.1 / high).min(1.0);
    (wide * scale, high * scale)
}

/// Where a picture goes and how large it is. See [`place_picture`].
struct Shape {
    at: (f64, f64),
    most: (f64, f64),
    turn: u32,
    /// Its width and height in pixels, as it is shown.
    pixels: (u32, u32),
    multiply: bool,
}

fn picture_one(
    document: &mut PdfDocument<'static>,
    page: usize,
    shape: Shape,
    picture: &[u8],
    description: &str,
) -> Result<(), String> {
    let Shape {
        at,
        most,
        turn,
        pixels,
        multiply,
    } = shape;
    let refused = |e: &dyn std::fmt::Display| format!("the picture could not be placed: {e}");
    let source = crate::pdfium::pdfium()?
        .load_pdf_from_byte_slice(picture, None)
        .map_err(|e| refused(&e))?;
    let (across, down) = {
        let first = source.pages().get(0).map_err(|e| refused(&e))?;
        (first.width().value as f64, first.height().value as f64)
    };
    let (wide, high) = picture_size(pixels, most);

    let mut page_ref = document
        .pages()
        .get(page.saturating_sub(1) as i32)
        .map_err(|e| format!("page {page}: {e}"))?;
    let space = crate::markup::Space::of(&page_ref);
    let (right, below) = view_axes(turn);
    // The picture stays on the page: its top left moves in as far as it
    // must, along each side of the page as drawn.
    let at = {
        let reach = [(wide, 0.0), (0.0, high), (wide, high)]
            .map(|(x, y)| (right.0 * x + below.0 * y, right.1 * x + below.1 * y));
        let inside = |at: f64, reach: [f64; 3], room: f64| {
            let (least, most) = reach
                .iter()
                .fold((0.0, 0.0), |(least, most): (f64, f64), &r| {
                    (least.min(r), most.max(r))
                });
            at.min(room - most).max(-least)
        };
        (
            inside(at.0, reach.map(|r| r.0), page_ref.width().value as f64),
            inside(at.1, reach.map(|r| r.1), page_ref.height().value as f64),
        )
    };
    // The corners as the reader sees the page, in its own points, and then
    // in the page's own space.
    let along = |x: f64, y: f64| {
        space.point_up(
            at.0 + right.0 * x + below.0 * y,
            at.1 + right.1 * x + below.1 * y,
        )
    };
    let (top_left, bottom_left, bottom_right) =
        (along(0.0, 0.0), along(0.0, high), along(wide, high));
    let corners = [top_left, bottom_left, bottom_right, along(wide, 0.0)];
    let least = |f: fn(&(f64, f64)) -> f64| corners.iter().map(f).fold(f64::MAX, f64::min);
    let most_of = |f: fn(&(f64, f64)) -> f64| corners.iter().map(f).fold(f64::MIN, f64::max);
    let bounds = PdfRect::new_from_values(
        least(|p| p.1) as f32,
        least(|p| p.0) as f32,
        most_of(|p| p.1) as f32,
        most_of(|p| p.0) as f32,
    );
    let mut annotation = page_ref
        .annotations_mut()
        .create_stamp_annotation()
        .map_err(|e| refused(&e))?;
    annotation.set_bounds(bounds).map_err(|e| refused(&e))?;
    if !description.is_empty() {
        let _ = annotation.set_contents(description);
    }
    printed(&mut annotation)?;

    let bindings = page_ref.bindings();
    let into = bindings.get_handle_from_document(document);
    let from = bindings.get_handle_from_document(&source);
    let handle = bindings.get_handle_from_page(&page_ref);
    let placed = unsafe {
        let count = bindings.FPDFPage_GetAnnotCount(handle);
        let stamp = bindings.FPDFPage_GetAnnot(handle, count - 1);
        if stamp.is_null() {
            false
        } else {
            let name = format!("{PICTURE_NAME}-{}", chrono::Utc::now().timestamp_micros());
            bindings.FPDFAnnot_SetStringValue_str(stamp, "NM", &name);
            let xobject = bindings.FPDF_NewXObjectFromPage(into, from, 0);
            let object = bindings.FPDF_NewFormObjectFromXObject(xobject);
            bindings.FPDF_CloseXObject(xobject);
            let placed = !object.is_null() && {
                // The picture's page, `across` by `down`, onto the three
                // corners: its bottom left, along its bottom, and up its
                // left side.
                let (origin, x, y) = (bottom_left, bottom_right, top_left);
                bindings.FPDFPageObj_Transform(
                    object,
                    (x.0 - origin.0) / across,
                    (x.1 - origin.1) / across,
                    (y.0 - origin.0) / down,
                    (y.1 - origin.1) / down,
                    origin.0,
                    origin.1,
                );
                if multiply {
                    bindings.FPDFPageObj_SetBlendMode(object, "Multiply");
                }
                let appended = bindings.is_true(bindings.FPDFAnnot_AppendObject(stamp, object));
                if !appended {
                    bindings.FPDFPageObj_Destroy(object);
                }
                appended
            };
            bindings.FPDFPage_CloseAnnot(stamp);
            placed
        }
    };
    if !placed {
        return Err("the picture could not be drawn on the page".into());
    }
    Ok(())
}

/// Whether Helvetica, as every reader has it, can show a character: the
/// Windows Western European set, which is Latin-1 and a few more marks.
pub(crate) fn in_win_ansi(character: char) -> bool {
    matches!(character, ' '..='~' | '\u{a0}'..='\u{ff}')
        || "€‚ƒ„…†‡ˆ‰Š‹ŒŽ‘’“”•–—˜™š›œžŸ".contains(character)
}

/// The system fonts a typed line can be set in when Helvetica cannot show
/// it, in the order they are tried. Each has Latin, Greek and Cyrillic.
const SYSTEM_FONTS: &[&str] = &[
    "/System/Library/Fonts/Supplemental/Arial.ttf",
    "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
    "C:\\Windows\\Fonts\\arial.ttf",
    "C:\\Windows\\Fonts\\segoeui.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/TTF/DejaVuSans.ttf",
    "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans.ttf",
    "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
    "/usr/share/fonts/noto/NotoSans-Regular.ttf",
];

/// The first of [`SYSTEM_FONTS`] that has a glyph for every character of
/// `line`, as the bytes of its file.
pub(crate) fn font_for(line: &str) -> Option<Vec<u8>> {
    let mut fonts = SystemFonts::default();
    let found = fonts.for_line(line)?;
    fonts.0[found].take().flatten()
}

/// The files of [`SYSTEM_FONTS`], each read the first time it is asked
/// for: `None` before then, and `Some(None)` for a file that is not there
/// or is not a font.
#[derive(Default)]
pub(crate) struct SystemFonts(Vec<Option<Option<Vec<u8>>>>);

impl SystemFonts {
    /// Which of [`SYSTEM_FONTS`] is the first to have a glyph for every
    /// character of `line`.
    pub(crate) fn for_line(&mut self, line: &str) -> Option<usize> {
        (0..SYSTEM_FONTS.len()).find(|&at| self.lacks(at, line) == Some(0))
    }

    /// Which of [`SYSTEM_FONTS`] has a glyph for the most characters of
    /// `letters`, and the first of them where two have as many.
    /// A font that lacks nothing is taken at once, so the fonts after it are
    /// not read.
    pub(crate) fn most_of(&mut self, letters: &str) -> Option<usize> {
        let mut best: Option<(usize, usize)> = None;
        for at in 0..SYSTEM_FONTS.len() {
            let Some(lacks) = self.lacks(at, letters) else {
                continue;
            };
            if best.is_none_or(|(fewest, _)| lacks < fewest) {
                best = Some((lacks, at));
            }
            if lacks == 0 {
                break;
            }
        }
        best.map(|(_, at)| at)
    }

    /// How many characters of `line` font `at` has no glyph for, or `None`
    /// where the font is not there or is not a font.
    fn lacks(&mut self, at: usize, line: &str) -> Option<usize> {
        self.0.resize(SYSTEM_FONTS.len(), None);
        let bytes = self.0[at].get_or_insert_with(|| std::fs::read(SYSTEM_FONTS[at]).ok());
        let face = ttf_parser::Face::parse(bytes.as_deref()?, 0).ok()?;
        Some(
            line.chars()
                .filter(|&c| !c.is_whitespace() && face.glyph_index(c).is_none())
                .count(),
        )
    }

    /// The bytes of font `at`, taken out, so the others can be let go of.
    pub(crate) fn take(&mut self, at: usize) -> Vec<u8> {
        (self.0.get_mut(at).and_then(|read| read.take().flatten())).unwrap_or_default()
    }

    /// The bytes of the font [`Self::for_line`] answered.
    pub(crate) fn bytes(&self, at: usize) -> &[u8] {
        (self.0.get(at).and_then(|read| read.as_ref()?.as_deref())).unwrap_or_default()
    }
}

/// A format 4 cmap with one segment for each of `basic`, the characters
/// and their glyphs, which ends with U+FFFF. Answers `None` when there are
/// too many for the table's 16-bit length, past about 8,000 characters.
fn format_four(basic: &[(u16, u16)]) -> Option<Vec<u8>> {
    let segments = u16::try_from(basic.len()).ok()?;
    let length = 8u16.checked_mul(segments)?.checked_add(16)?;
    let mut four = Vec::new();
    let search = 2 * (1u16 << (15 - segments.leading_zeros()));
    for value in [4, length, 0, segments * 2, search] {
        four.extend(value.to_be_bytes());
    }
    four.extend(((15 - segments.leading_zeros()) as u16).to_be_bytes());
    four.extend((segments * 2 - search).to_be_bytes());
    four.extend(basic.iter().flat_map(|(c, _)| c.to_be_bytes()));
    four.extend([0, 0]);
    four.extend(basic.iter().flat_map(|(c, _)| c.to_be_bytes()));
    four.extend(
        basic
            .iter()
            .flat_map(|(c, g)| g.wrapping_sub(*c).to_be_bytes()),
    );
    four.extend(basic.iter().flat_map(|_| [0, 0]));
    Some(four)
}

/// A TrueType font cut down to the glyphs that set `line`, with the same
/// outlines, widths and hinting. Answers `None` for a font this cannot read,
/// such as one with CFF outlines, or for more characters than a format 4
/// cmap can hold, and the caller then embeds the whole font.
///
/// The glyphs are numbered afresh, and the cmap is written anew for the
/// characters of the line. Kerning and layout tables are left out, because
/// pdfium sets the line glyph by glyph and never reads them.
pub(crate) fn subset(font: &[u8], line: &str) -> Option<Vec<u8>> {
    use ttf_parser::Tag;
    let face = ttf_parser::Face::parse(font, 0).ok()?;
    let raw = face.raw_face();
    let table = |tag: &[u8; 4]| raw.table(Tag::from_bytes(tag));
    let u16_at = |data: &[u8], at: usize| -> Option<u16> {
        Some(u16::from_be_bytes(data.get(at..at + 2)?.try_into().ok()?))
    };
    let u32_at = |data: &[u8], at: usize| -> Option<u32> {
        Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?))
    };
    let (head, hhea, maxp) = (table(b"head")?, table(b"hhea")?, table(b"maxp")?);
    let (hmtx, loca, glyf) = (table(b"hmtx")?, table(b"loca")?, table(b"glyf")?);
    let long_loca = u16_at(head, 50)? == 1;
    let outline = |glyph: u16| -> Option<&[u8]> {
        let glyph = glyph as usize;
        let (start, end) = if long_loca {
            (
                u32_at(loca, glyph * 4)? as usize,
                u32_at(loca, glyph * 4 + 4)? as usize,
            )
        } else {
            (
                u16_at(loca, glyph * 2)? as usize * 2,
                u16_at(loca, glyph * 2 + 2)? as usize * 2,
            )
        };
        glyf.get(start..end)
    };
    // The components of a composite glyph, as the offsets of their glyph
    // numbers inside its data.
    let components = |data: &[u8]| -> Option<Vec<usize>> {
        let mut found = Vec::new();
        if data.len() < 10 || i16::from_be_bytes([data[0], data[1]]) >= 0 {
            return Some(found);
        }
        let mut at = 10;
        loop {
            let flags = u16_at(data, at)?;
            found.push(at + 2);
            at += 4 + if flags & 0x1 != 0 { 4 } else { 2 };
            at += match flags {
                f if f & 0x80 != 0 => 8,
                f if f & 0x40 != 0 => 4,
                f if f & 0x8 != 0 => 2,
                _ => 0,
            };
            if flags & 0x20 == 0 {
                return Some(found);
            }
        }
    };

    let mut characters: Vec<char> = line.chars().filter(|c| !c.is_control()).collect();
    characters.sort_unstable();
    characters.dedup();
    let mut glyphs = vec![0u16];
    for character in &characters {
        glyphs.push(face.glyph_index(*character)?.0);
    }
    let mut next = 0;
    while next < glyphs.len() {
        let data = outline(glyphs[next])?;
        for at in components(data)? {
            glyphs.push(u16_at(data, at)?);
        }
        next += 1;
    }
    let mut seen = std::collections::HashSet::new();
    glyphs.retain(|glyph| seen.insert(*glyph));
    let renumbered: std::collections::HashMap<u16, u16> = (glyphs.iter().enumerate())
        .map(|(new, old)| (*old, new as u16))
        .collect();
    let count = glyphs.len() as u16;

    let (mut new_glyf, mut new_loca, mut new_hmtx) = (Vec::new(), Vec::new(), Vec::new());
    let metrics = u16_at(hhea, 34)? as usize;
    for glyph in &glyphs {
        new_loca.extend((new_glyf.len() as u32).to_be_bytes());
        let mut data = outline(*glyph)?.to_vec();
        for at in components(&data)? {
            let old = u16_at(&data, at)?;
            data[at..at + 2].copy_from_slice(&renumbered[&old].to_be_bytes());
        }
        new_glyf.extend(data);
        new_glyf.resize(new_glyf.len().next_multiple_of(4), 0);
        let glyph = *glyph as usize;
        let advance = u16_at(hmtx, glyph.min(metrics - 1) * 4)?;
        let bearing = if glyph < metrics {
            u16_at(hmtx, glyph * 4 + 2)?
        } else {
            u16_at(hmtx, metrics * 4 + (glyph - metrics) * 2)?
        };
        new_hmtx.extend(advance.to_be_bytes());
        new_hmtx.extend(bearing.to_be_bytes());
    }
    new_loca.extend((new_glyf.len() as u32).to_be_bytes());

    let mut new_head = head.to_vec();
    new_head[8..12].fill(0);
    new_head[50..52].copy_from_slice(&1u16.to_be_bytes());
    let mut new_hhea = hhea.to_vec();
    new_hhea[34..36].copy_from_slice(&count.to_be_bytes());
    let mut new_maxp = maxp.to_vec();
    new_maxp[4..6].copy_from_slice(&count.to_be_bytes());
    let mut post = table(b"post")?.get(..32)?.to_vec();
    post[..4].copy_from_slice(&0x0003_0000u32.to_be_bytes());

    // A format 4 table for the characters in the Basic Multilingual Plane
    // and a format 12 table for all of them, one segment per character.
    let mapped: Vec<(u32, u16)> = (characters.iter())
        .map(|c| (*c as u32, renumbered[&face.glyph_index(*c).unwrap().0]))
        .collect();
    let basic: Vec<(u16, u16)> = (mapped.iter())
        .filter(|(c, _)| *c < 0xffff)
        .map(|(c, g)| (*c as u16, *g))
        .chain([(0xffff, 0)])
        .collect();
    let four = format_four(&basic)?;
    let mut twelve = Vec::new();
    twelve.extend([0, 12, 0, 0]);
    twelve.extend((16 + 12 * mapped.len() as u32).to_be_bytes());
    twelve.extend([0, 0, 0, 0]);
    twelve.extend((mapped.len() as u32).to_be_bytes());
    for (c, g) in &mapped {
        twelve.extend(c.to_be_bytes());
        twelve.extend(c.to_be_bytes());
        twelve.extend((*g as u32).to_be_bytes());
    }
    let mut cmap = vec![0, 0, 0, 2];
    cmap.extend([0, 3, 0, 1, 0, 0, 0, 20]);
    cmap.extend([0, 3, 0, 10]);
    cmap.extend((20 + four.len() as u32).to_be_bytes());
    cmap.extend(four);
    cmap.extend(twelve);

    let mut tables: Vec<([u8; 4], Vec<u8>)> = vec![
        (*b"cmap", cmap),
        (*b"glyf", new_glyf),
        (*b"head", new_head),
        (*b"hhea", new_hhea),
        (*b"hmtx", new_hmtx),
        (*b"loca", new_loca),
        (*b"maxp", new_maxp),
        (*b"post", post),
    ];
    // Hinting and naming are kept whole: a glyph's instructions call
    // functions in `fpgm`, and they are small.
    for tag in [b"OS/2", b"cvt ", b"fpgm", b"gasp", b"name", b"prep"] {
        if let Some(data) = table(tag) {
            tables.push((*tag, data.to_vec()));
        }
    }
    tables.sort_by_key(|(tag, _)| *tag);
    let checksum = |data: &[u8]| {
        (data.chunks(4)).fold(0u32, |sum, chunk| {
            let mut word = [0; 4];
            word[..chunk.len()].copy_from_slice(chunk);
            sum.wrapping_add(u32::from_be_bytes(word))
        })
    };
    let number = tables.len() as u16;
    let range = 16 * (1u16 << (15 - number.leading_zeros()));
    let mut out = Vec::new();
    out.extend(0x0001_0000u32.to_be_bytes());
    for value in [
        number,
        range,
        (15 - number.leading_zeros()) as u16,
        number * 16 - range,
    ] {
        out.extend(value.to_be_bytes());
    }
    let mut offset = 12 + 16 * tables.len();
    let mut head_at = 0;
    for (tag, data) in &tables {
        if tag == b"head" {
            head_at = offset;
        }
        out.extend(tag);
        out.extend(checksum(data).to_be_bytes());
        out.extend((offset as u32).to_be_bytes());
        out.extend((data.len() as u32).to_be_bytes());
        offset += data.len().next_multiple_of(4);
    }
    for (_, data) in &tables {
        out.extend(data);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    let adjustment = 0xb1b0_afbau32.wrapping_sub(checksum(&out));
    out[head_at + 8..head_at + 12].copy_from_slice(&adjustment.to_be_bytes());
    Some(out)
}

/// **An annotation prints only if its `/F` says so.** The flags start at 0,
/// which every reader honours by leaving it off paper — PDFKit's print sheet
/// and pdfium's `FPDF_PRINTING` alike — so a signed form would print unsigned.
fn printed(annotation: &mut impl PdfPageAnnotationCommon) -> Result<(), String> {
    annotation
        .set_is_printed(true)
        .map_err(|e| format!("the signature could not be marked for print: {e}"))
}

/// The box the signature occupies, flipped into the page's own space.
///
/// It is padded by a nib on every side, because a stroke is drawn *centred* on
/// its path: a signature whose bounds are exactly its strokes has half a nib
/// of itself outside the rectangle, and a viewer that clips an annotation to
/// its `/Rect` — which is what the specification asks for — shaves the edge of
/// somebody's name.
fn box_of(
    along: impl Fn(f64, f64) -> (f64, f64),
    height: f64,
    width: f64,
    space: &crate::markup::Space,
) -> PdfRect {
    let pad = (height * NIB as f64).max(THINNEST as f64);
    let (one, two) = (along(-pad, -pad), along(width + pad, height + pad));
    space.up(&Rect {
        left: one.0.min(two.0),
        top: one.1.min(two.1),
        width: (one.0 - two.0).abs(),
        height: (one.1 - two.1).abs(),
    })
}

#[cfg(test)]
mod tests {
    /// A format 4 cmap holds as many characters as its length can say, and
    /// no more.
    #[test]
    fn a_format_four_cmap_refuses_more_than_it_can_hold() {
        let table = |count: u16| -> Vec<(u16, u16)> {
            (0..count - 1)
                .map(|c| (c + 32, c))
                .chain([(0xffff, 0)])
                .collect()
        };
        let most = super::format_four(&table(8189)).expect("a table");
        assert_eq!(u16::from_be_bytes([most[2], most[3]]) as usize, most.len());
        assert!(super::format_four(&table(8190)).is_none());
    }

    /// A cut-down font sets every character of the line exactly as the whole
    /// font does, and is a small part of its size.
    #[test]
    fn a_subset_keeps_the_glyphs_of_its_line() {
        let whole = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../tests/fonts/DejaVuSans.ttf"
        ))
        .expect("the test font");
        let line = "Antonín Dvořák, Чайковский ǅ";
        let cut = super::subset(&whole, line).expect("a subset");
        assert!(
            cut.len() * 20 < whole.len(),
            "{} of {}",
            cut.len(),
            whole.len()
        );
        let (whole, cut) = (
            ttf_parser::Face::parse(&whole, 0).unwrap(),
            ttf_parser::Face::parse(&cut, 0).expect("the subset reads"),
        );
        assert!(
            cut.glyph_index('x').is_none(),
            "a letter the line lacks is gone"
        );
        for character in line.chars() {
            let (was, is) = (
                whole.glyph_index(character).unwrap(),
                cut.glyph_index(character)
                    .expect("every letter of the line is there"),
            );
            assert_eq!(
                whole.glyph_hor_advance(was),
                cut.glyph_hor_advance(is),
                "{character}"
            );
            assert_eq!(
                whole.glyph_bounding_box(was),
                cut.glyph_bounding_box(is),
                "{character}"
            );
        }
    }
}
