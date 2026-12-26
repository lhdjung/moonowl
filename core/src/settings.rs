//! Settings live in one flat, hand-editable TOML table.
//!
//! Two properties matter here and shape the whole module:
//!
//! * every setting survives a restart, and
//! * settings are independent — writing one never rewrites another.
//!
//! So the file is a map of scalars, and a write is a read-modify-write of a
//! single key. Keys the running version does not know about are carried
//! through untouched instead of being dropped.
//!
//! A read-modify-write is only atomic if nothing else is doing one at the same
//! time. Writes come from the scribe thread and, at the way out, the main
//! one, and the interface writes settings in pairs, so two writes landing
//! together is the normal case rather than the unlucky one. `LOCK` serialises
//! them, and each write's temp file is named for its writer.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::{json, Value};

use crate::atomic_write;

/// Held across read-modify-write, so one write never reads a file another is
/// half way through replacing.
static LOCK: Mutex<()> = Mutex::new(());

pub type Settings = BTreeMap<String, Value>;

/// Changes that could not be written because the file did not parse, by
/// settings directory. The next write that succeeds writes them too, and its
/// own values win over these.
static REFUSED: Mutex<BTreeMap<PathBuf, Settings>> = Mutex::new(BTreeMap::new());

/// Every setting Moonowl knows, with its default. This list is also the
/// whitelist: a write to an unknown key is refused, so a typo in a key's name
/// cannot quietly create a setting that nothing reads.
pub fn defaults() -> Settings {
    let mut s = Settings::new();
    // Reading
    s.insert("theme".into(), json!(super::theme::DEFAULT_LIGHT));
    s.insert("light_theme".into(), json!(super::theme::DEFAULT_LIGHT));
    s.insert("dark_theme".into(), json!(super::theme::DEFAULT_DARK));
    // The last shipped theme worn in each half: where a deleted theme of your
    // own falls back to. See `Store::replacement_for`.
    s.insert(
        "last_built_in_light".into(),
        json!(super::theme::DEFAULT_LIGHT),
    );
    s.insert(
        "last_built_in_dark".into(),
        json!(super::theme::DEFAULT_DARK),
    );
    // On, and on by default: an app that stays white while the machine around
    // it has gone dark at sunset is the one thing every reader now notices.
    // It is a switch rather than a mode — `theme` is still what is in use, and
    // this only says who gets to change it when the system changes its mind.
    // Choosing a theme that disagrees with the system leaves it on: the
    // choice is remembered in `theme_chosen_against` and holds until the
    // system next switches.
    s.insert("follow_system_theme".into(), json!(true));
    // The machine's light or dark a theme was chosen against ("light",
    // "dark", or nothing): that choice holds until the machine next switches,
    // across launches. Not a preference anybody sets — `Store::following`.
    s.insert("theme_chosen_against".into(), json!(""));
    // Continuous scrolling is the default and stays the default: the UI only
    // changes this when the reader picks another mode by hand, and no keyboard
    // shortcut is bound to it.
    s.insert("scroll_mode".into(), json!("continuous"));
    // One page across by default. Two side by side is worth a great deal on a
    // wide screen and is wrong on a narrow one, and only the reader knows
    // which they have.
    s.insert("spread_mode".into(), json!("single"));
    s.insert("fit_mode".into(), json!("width"));
    // Not a choice: whether the fit in force is one a spread made for the
    // moment (see `Viewer::fit_the_pair`), so that the next launch makes it
    // again rather than showing the inner halves of a pair.
    s.insert("spread_fitted".into(), json!(false));
    s.insert("zoom".into(), json!(1.0));
    // The size of the interface — toolbar, menus, windows — and not of the
    // document, which keeps its own zoom. See `Viewer::scale_ui`.
    s.insert("ui_scale".into(), json!(1.0));
    s.insert("page_gap".into(), json!(16.0));
    // Off, and off deliberately. Taking the margins away is the right answer
    // for a scanned book and for anything typeset with an inch of white down
    // each side, and it is a change to what a page looks like — so it is the
    // reader's to ask for rather than something they find has happened.
    s.insert("trim_margins".into(), json!(false));
    // On by default: recolouring keeps a picture's colours, so a photograph
    // does not go to mud and a chart whose series differ only in hue keeps the
    // difference. Off is for wanting a photograph
    // exactly as it was printed, and costs a figure drawn half in pictures and
    // half in lines the agreement between its halves.
    s.insert("keep_colour".into(), json!(true));
    s.insert("remember_position".into(), json!(true));
    // The other half of remembering where you stopped: come back to *what* you
    // were reading, not just to where in it. Only what was open when the app
    // went down — a document the reader closed themselves is one they have
    // finished with, and reopening it would be the app arguing.
    s.insert("reopen_last_document".into(), json!(true));
    // A document opened from outside — the Finder, a second launch — joins
    // the window in front as a tab rather than standing beside it. macOS only;
    // there are no tabs anywhere else.
    s.insert("open_in_tabs".into(), json!(true));
    // **Off by default.** A page count that appears of its own accord over the
    // middle of the page is a message covering the thing it is describing — and
    // where the reader is is answered by the scrollbar, which says where the
    // reader is without saying anything. It still appears while the bar is
    // being dragged, whatever this says: see `Viewer::pill_shown`.
    s.insert("show_page_pill".into(), json!(false));
    // The start screen's title and the line under it in the interface's own
    // type. On, they are set in Cinzel Decorative and a serif.
    s.insert("decorative_title".into(), json!(false));
    // The new zoom, said in the corner while the toolbar is away. With the
    // bar up the zoom chip says it and this never shows.
    s.insert("show_zoom_notice".into(), json!(true));
    // The highlight colours over a selection the moment it is let go of.
    // ⌘⇧H offers them either way.
    s.insert("offer_highlight_on_select".into(), json!(true));
    // A card showing where a link into the document leads, while the pointer
    // rests on the link.
    s.insert("show_link_previews".into(), json!(true));
    // How long the pointer rests on a link before its card goes up, in
    // milliseconds. Shorter, and moving the pointer across a paragraph of
    // citations flashes a card for each one.
    s.insert("link_preview_after".into(), json!(250.0));
    // What a fourth click takes: the paragraph, or the sentence.
    s.insert("fourth_click".into(), json!("paragraph"));
    // A band under the line being read, moved with ↓ and ↑. **Off by
    // default**, and never switched on by a shortcut alone.
    s.insert("reading_line".into(), json!(false));
    // How the text view sets a document: the font, which is the system's own
    // if none is named, the size of the text and the width of the column in
    // pixels, and the height of a line in sizes of the text.
    s.insert("text_font".into(), json!(""));
    s.insert("text_size".into(), json!(18.0));
    s.insert("text_spacing".into(), json!(1.5));
    s.insert("text_width".into(), json!(680.0));
    // How large it is shown, which leaves every line as it is.
    s.insert("text_zoom".into(), json!(1.0));
    // Whether its lines are all as wide as the column, as most documents
    // are printed.
    s.insert("text_justified".into(), json!(true));
    // How fast the page scrolls by itself, in pixels a second, once the
    // View menu has started it.
    s.insert("scroll_by_itself_speed".into(), json!(30.0));
    // The command SyncTeX opens a source file with, with `%file` and
    // `%line` in it. Empty until the reader chooses an editor.
    s.insert("synctex_editor".into(), json!(""));
    // **Off by default.** A cursor that disappears is a cursor somebody looks
    // for, and a reader who has not asked for it would reasonably think the
    // app had lost the pointer. It is here because a pointer left sitting over
    // a paragraph is a mark on the page, which is the one thing this app is
    // trying not to put there — so it is worth having, and worth asking for.
    s.insert("hide_cursor".into(), json!(false));
    // …and how long it waits, which is the reader's too: a hand that rests on
    // the mouse between paragraphs wants longer than a hand that puts it down.
    // Independent of the switch above, so turning the hiding off and on again
    // comes back to the number that was chosen.
    s.insert("hide_cursor_after".into(), json!(3.0));
    // Search. Where a match is looked for is a way of reading, not a property
    // of a document, so these outlive the find bar they are set from and the
    // session they were set in.
    s.insert("search_highlight_all".into(), json!(true));
    s.insert("search_match_case".into(), json!(false));
    s.insert("search_whole_words".into(), json!(false));
    // Chrome
    s.insert("show_toolbar".into(), json!(true));
    s.insert("show_sidebar".into(), json!(false));
    s.insert("search_shows_sidebar".into(), json!(false));
    // Wide enough for the three tabs the panel can carry — Contents, Pages
    // and, while a search is up, Results — without a word being shortened.
    s.insert("sidebar_width".into(), json!(252.0));
    // How wide the page organiser draws each page.
    s.insert("arrange_size".into(), json!(180.0));
    // Window
    s.insert("window_width".into(), json!(1280.0));
    s.insert("window_height".into(), json!(860.0));
    s.insert("window_maximized".into(), json!(true));
    // The launch window's, as its size is: what it was in when it was put
    // down is what it comes back in.
    s.insert("full_screen".into(), json!(false));
    s.insert("presenting".into(), json!(false));
    // How a page is called: by the number printed on it, or by where it
    // falls in the file. See `Viewer::labels`.
    s.insert("page_numbering".into(), json!("printed"));
    // What a document is called: its own title, where it has one worth
    // using, or its file's name. The title, because a downloaded paper's
    // file name is so often a string of digits; the file's name for a reader
    // whose own drafts all carry the same title. See `Store::title`.
    s.insert("name_documents_by".into(), json!("title"));
    // The highlight palette new marks are made in, by the id of its file in
    // the palettes folder. See `palettes.rs`.
    s.insert("highlight_palette".into(), json!(crate::palettes::DEFAULT));
    // What the swatches under a selection make: "highlight", "underline" or
    // "strikeout", chosen beside the swatches.
    s.insert("markup_style".into(), json!("highlight"));
    // Who a highlight or comment says made it, written into the document as
    // its author. The account's full name until the reader says otherwise;
    // emptied, the marks name nobody.
    s.insert("author".into(), json!(account_name()));
    // The colours a comparison report marks words only in A, words only in
    // B, and passages that moved in, chosen before the report is saved.
    let hex = |(r, g, b)| crate::palette::hex([r, g, b]);
    let colours = crate::report::COLOURS;
    s.insert("report_only_in_a".into(), json!(hex(colours.a)));
    s.insert("report_only_in_b".into(), json!(hex(colours.b)));
    s.insert("report_moved".into(), json!(hex(colours.moved)));
    s
}

/// The full name on this account, as Preview signs a comment with it, or
/// nothing where the system keeps none. Asked once: `defaults` is read on
/// every write.
fn account_name() -> &'static str {
    static NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    NAME.get_or_init(|| asked_of_the_system().trim().to_string())
}

#[cfg(target_os = "macos")]
fn asked_of_the_system() -> String {
    use objc2::msg_send;
    use objc2::runtime::AnyObject;
    use std::ffi::{c_char, CStr};

    #[link(name = "Foundation", kind = "framework")]
    extern "C" {
        fn NSFullUserName() -> *mut AnyObject;
    }
    // SAFETY: Foundation hands back an autoreleased NSString or nil, and its
    // UTF-8 is copied out before anything can release it.
    unsafe {
        let name = NSFullUserName();
        if name.is_null() {
            return String::new();
        }
        let utf8: *const c_char = msg_send![name, UTF8String];
        if utf8.is_null() {
            return String::new();
        }
        CStr::from_ptr(utf8).to_string_lossy().into_owned()
    }
}

/// The name in the account's `/etc/passwd` entry: the first part of its
/// comment field, before any office and phone.
// ponytail: /etc/passwd only, so an account from LDAP or systemd-homed gives
// nothing and the reader types it; getpwuid via libc if that matters.
#[cfg(all(unix, not(target_os = "macos")))]
fn asked_of_the_system() -> String {
    let Ok(user) = std::env::var("USER") else {
        return String::new();
    };
    let passwd = fs::read_to_string("/etc/passwd").unwrap_or_default();
    passwd
        .lines()
        .find_map(|line| {
            let mut fields = line.split(':');
            if fields.next()? != user {
                return None;
            }
            let comment = fields.nth(3)?;
            Some(comment.split(',').next().unwrap_or_default().to_string())
        })
        .unwrap_or_default()
}

/// The login name, which is what Windows has to hand without asking a
/// directory service.
#[cfg(windows)]
fn asked_of_the_system() -> String {
    std::env::var("USERNAME").unwrap_or_default()
}

fn path(dir: &Path) -> PathBuf {
    dir.join("settings.toml")
}

/// A setting's value, as JSON. `None` for anything that is not a scalar.
///
/// Stringifying an array, a table or a datetime defeats the shape check below
/// before it runs, because a string passes `same_shape` for every setting whose
/// default is a string: `theme = ["dracula"]` would arrive as the *text*
/// `["dracula"]`.
///
/// Nothing here reads a datetime or a list, so refusing them costs nothing. The
/// key is not lost with the value: `write` leaves alone anything on disk this
/// table does not know about, which is what the downgrade promise in `load` is
/// worth.
fn from_toml(value: toml::Value) -> Option<Value> {
    match value {
        toml::Value::String(s) => Some(json!(s)),
        toml::Value::Integer(i) => Some(json!(i)),
        toml::Value::Float(f) => Some(json!(f)),
        toml::Value::Boolean(b) => Some(json!(b)),
        _ => None,
    }
}

fn to_toml(value: &Value) -> Option<toml::Value> {
    match value {
        Value::String(s) => Some(toml::Value::String(s.clone())),
        Value::Bool(b) => Some(toml::Value::Boolean(*b)),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Some(toml::Value::Integer(i))
            } else {
                n.as_f64().map(toml::Value::Float)
            }
        }
        _ => None,
    }
}

/// Stored values layered over the defaults, so a half-written or partial file
/// still yields a complete, usable set.
///
/// Every value is checked on the way in against the same `same_shape` a write is
/// checked against. Without it, `set_many` refuses a wrong-shaped value and
/// `load` layers whatever the file says straight over the defaults — and this
/// file's header invites hand-editing, so `zoom = "big"` is a thing a person can
/// write where the app expects a number.
///
/// A wrong-shaped value is dropped rather than repaired, so the default stands.
/// Unknown keys are carried through: they belong to a version that is not this
/// one, and dropping them is how a downgrade eats your settings.
pub fn load(dir: &Path) -> Settings {
    let known = defaults();
    let mut settings = known.clone();
    let Ok(table) = read(dir) else {
        return settings;
    };
    for (key, value) in table {
        let Some(value) = from_toml(value) else {
            continue;
        };
        match known.get(&key) {
            Some(default) if !same_shape(default, &value) => continue,
            _ => settings.insert(key, value),
        };
    }
    settings
}

/// Write the table out, over whatever is already there.
///
/// Started from the file rather than from nothing, and that is the whole of
/// what keeps the downgrade promise honest. `load` hands back scalars and only
/// scalars, so a key belonging to a later version that holds a list
/// or a table cannot travel through it — and a write built from `load`'s
/// answer alone would therefore delete it. Read here, left exactly as found,
/// and only the keys named are replaced.
///
/// Safe to read again: `set_many` holds `LOCK` across the load and this write,
/// so nothing else in this process can have moved the file in between.
///
/// **Edited, not rewritten**: the header says "yours to edit too", and a
/// comment the reader wrote beside a key survives the app changing its value.
fn write(dir: &Path, named: &Settings) -> Result<(), String> {
    let source = match fs::read_to_string(path(dir)) {
        Ok(body) => body,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(_) => return Err(UNREADABLE.to_string()),
    };
    // Said in front of what is written rather than parsed in: a document of
    // nothing but a comment keeps it at the end, under every key.
    let header = if source.trim().is_empty() {
        "# Moonowl settings. Edited by the app, but yours to edit too.\n\n"
    } else {
        ""
    };
    let mut document: toml_edit::DocumentMut =
        source.parse().map_err(|_| UNREADABLE.to_string())?;
    // Only what was named. Writing back everything `load` answered would put
    // every default on disk, where a later build's better default could never
    // reach it.
    for (key, value) in named {
        let Some(mut scalar) = to_edit(value) else {
            continue;
        };
        match document.get_mut(key).and_then(|item| item.as_value_mut()) {
            // The value's own decor carries a comment at the end of its line.
            Some(old) => {
                *scalar.decor_mut() = old.decor().clone();
                *old = scalar;
            }
            None => {
                document.insert(key, toml_edit::Item::Value(scalar));
            }
        }
    }

    atomic_write(&path(dir), format!("{header}{document}").as_bytes())
}

/// [`to_toml`], for the editable document.
fn to_edit(value: &Value) -> Option<toml_edit::Value> {
    Some(match to_toml(value)? {
        toml::Value::String(s) => s.into(),
        toml::Value::Boolean(b) => b.into(),
        toml::Value::Integer(i) => i.into(),
        toml::Value::Float(f) => f.into(),
        _ => return None,
    })
}

/// The file as it stands: nothing when there is none, and a refusal when it
/// is there and will not parse.
///
/// **A file that will not parse is left exactly as it is.** It is the
/// reader's, half-way through an edit more often than not, and a write built
/// from nothing would put back only the keys it named, and every other
/// setting would be gone at the next launch. Until it parses, the app runs on defaults and saves
/// nothing; [`problem`] is how the reader hears why.
fn read(dir: &Path) -> Result<toml::Table, String> {
    match fs::read_to_string(path(dir)) {
        Ok(body) => body
            .parse::<toml::Table>()
            .map_err(|_| UNREADABLE.to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(toml::Table::new()),
        Err(_) => Err(UNREADABLE.to_string()),
    }
}

const UNREADABLE: &str =
    "There is a mistake in settings.toml, so settings are not saved until it is fixed.";

/// Why the settings file is not being written to, if it is not.
pub fn problem(dir: &Path) -> Option<String> {
    read(dir).err()
}

/// Whether a value is the kind of thing a setting holds, judged against that
/// setting's default.
///
/// No default is null today; the arm for one is kept because a setting with
/// no sensible default — a window's position, before it has ever been placed
/// — would be written that way, and would still have to be a number when it
/// is offered.
///
/// A number is a number: every numeric setting takes a fraction, because every
/// field in Settings can be typed into with one.
pub(crate) fn same_shape(default: &Value, value: &Value) -> bool {
    match (default, value) {
        (Value::Null, Value::Null) => true,
        (Value::Null, other) => other.is_number(),
        (Value::Bool(_), Value::Bool(_)) => true,
        (Value::Number(_), Value::Number(_)) => true,
        (Value::String(_), Value::String(_)) => true,
        _ => false,
    }
}

/// Several settings at once. Two cases want this: the window geometry saved on
/// quit, which is one observation of one window, and any group the interface
/// changes together — a theme and the light or dark slot it fills, a zoom and
/// the fit mode that goes with it. Writing those as one file write is both
/// cheaper and the only way they can never be seen half-applied.
///
/// Unknown keys and wrong-shaped values are reported rather than silently
/// dropped, so a typo in a key's name still surfaces; the rest are still written.
pub fn set_many(dir: &Path, entries: Vec<(String, Value)>) -> Result<Settings, String> {
    let known = defaults();
    let _guard = crate::config::hold(&LOCK, &path(dir));
    let mut settings = load(dir);
    let mut named = Settings::new();
    let mut refused: Vec<String> = Vec::new();
    for (key, value) in entries {
        match known.get(&key) {
            Some(default) if same_shape(default, &value) => {
                settings.insert(key.clone(), value.clone());
                named.insert(key, value);
            }
            Some(_) => refused.push(format!("{key} does not take that kind of value")),
            None => refused.push(format!("unknown setting {key}")),
        }
    }
    let mut waiting = REFUSED.lock().unwrap_or_else(|e| e.into_inner());
    let named = (waiting.remove(dir).unwrap_or_default().into_iter())
        .chain(named)
        .collect::<Settings>();
    if let Err(why) = write(dir, &named) {
        waiting.insert(dir.to_path_buf(), named);
        return Err(why);
    }
    settings.extend(named);
    if refused.is_empty() {
        Ok(settings)
    } else {
        Err(refused.join("; "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Entries written as JSON, an array of two-element arrays, deserialise
    /// into the `(String, Value)` pairs `set_many` takes.
    #[test]
    fn entries_deserialize_from_pairs() {
        let wire = r#"[["theme", "dracula"], ["zoom", 1.5], ["show_toolbar", false]]"#;
        let entries: Vec<(String, Value)> = serde_json::from_str(wire).expect("entries");
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0], ("theme".to_string(), json!("dracula")));
        assert_eq!(entries[1], ("zoom".to_string(), json!(1.5)));
        assert_eq!(entries[2], ("show_toolbar".to_string(), json!(false)));
    }

    #[test]
    fn a_group_is_written_together_and_read_back() {
        let dir = std::env::temp_dir().join(format!("moonowl-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);

        let after = set_many(
            &dir,
            vec![
                ("theme".into(), json!("dracula")),
                ("dark_theme".into(), json!("dracula")),
            ],
        )
        .expect("write");
        assert_eq!(after.get("theme"), Some(&json!("dracula")));

        // Both halves survive a reload, which is the point of writing them as
        // one file write rather than two.
        let reloaded = load(&dir);
        assert_eq!(reloaded.get("theme"), Some(&json!("dracula")));
        assert_eq!(reloaded.get("dark_theme"), Some(&json!("dracula")));
        // Untouched settings keep their defaults.
        assert_eq!(reloaded.get("scroll_mode"), Some(&json!("continuous")));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_write_keeps_the_readers_comments() {
        let dir = std::env::temp_dir().join(format!("moonowl-notes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a directory");
        std::fs::write(
            path(&dir),
            "# mine\n# for reading at night\ntheme = \"dracula\" # the pink one\n",
        )
        .expect("a hand-written file");

        set_many(
            &dir,
            vec![("theme".into(), json!("nord")), ("zoom".into(), json!(1.5))],
        )
        .expect("write");
        let body = std::fs::read_to_string(path(&dir)).expect("written");
        assert!(
            body.contains("# for reading at night\ntheme = \"nord\" # the pink one"),
            "{body}"
        );
        assert_eq!(load(&dir).get("zoom"), Some(&json!(1.5)));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_bad_key_is_reported_and_the_rest_still_land() {
        let dir = std::env::temp_dir().join(format!("moonowl-bad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);

        let refused = set_many(
            &dir,
            vec![
                ("page_gap".into(), json!(20)),
                ("nonsense".into(), json!(1)),
                ("show_toolbar".into(), json!("not a boolean")),
            ],
        );
        let message = refused.expect_err("should report what it refused");
        assert!(message.contains("nonsense"), "{message}");
        assert!(message.contains("show_toolbar"), "{message}");

        let reloaded = load(&dir);
        assert_eq!(reloaded.get("page_gap"), Some(&json!(20)));
        assert_eq!(reloaded.get("show_toolbar"), Some(&json!(true)));

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A hand-edited file is the one place a setting can be the wrong kind of
    /// thing, and the file's own header invites hand-editing. What `load` hands
    /// back has to be the kind of thing the default is.
    #[test]
    fn a_hand_edited_file_cannot_change_what_a_setting_is() {
        let dir = std::env::temp_dir().join(format!("moonowl-shape-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("settings.toml"),
            r#"
zoom = "big"
scroll_mode = 7
page_gap = 20
sidebar_width = 12.5
something_a_later_version_added = "kept"
"#,
        )
        .unwrap();

        let loaded = load(&dir);
        // Wrong kind: the default stands.
        assert_eq!(loaded.get("zoom"), Some(&json!(1.0)));
        assert_eq!(loaded.get("scroll_mode"), Some(&json!("continuous")));
        // Right kind, fraction or none: taken.
        assert_eq!(loaded.get("sidebar_width"), Some(&json!(12.5)));
        assert_eq!(loaded.get("page_gap"), Some(&json!(20)));
        // Not ours to judge, and dropping it is how a downgrade eats settings.
        assert_eq!(
            loaded.get("something_a_later_version_added"),
            Some(&json!("kept"))
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The shape check is only worth what the conversion in front of it lets
    /// through. Every wrong *scalar* is refused by the shape check; a value
    /// that is not a scalar at all would pass if it were stringified first,
    /// since a string passes for any setting whose default is a string.
    #[test]
    fn a_value_that_is_not_a_scalar_cannot_stand_in_for_one() {
        let dir = std::env::temp_dir().join(format!("moonowl-scalar-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("settings.toml"),
            r#"
theme = ["dracula"]
scroll_mode = 1979-05-27
show_toolbar = { yes = true }
page_gap = 20
"#,
        )
        .unwrap();

        let loaded = load(&dir);
        // Each of these would otherwise arrive as text: `["dracula"]`, and a
        // `scroll_mode` spelled `{ "$__toml_private_datetime" = ... }` under a
        // type that says it is one of two words.
        assert_eq!(loaded.get("theme"), defaults().get("theme"));
        assert_eq!(loaded.get("scroll_mode"), Some(&json!("continuous")));
        assert_eq!(loaded.get("show_toolbar"), Some(&json!(true)));
        // And the line beside them that is perfectly good still lands.
        assert_eq!(loaded.get("page_gap"), Some(&json!(20)));

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A setting belonging to a version that is not this one survives being
    /// written by this one, whatever shape it is in. `load` cannot carry a
    /// list or a table — everything it hands over is a scalar — so the file
    /// itself is what remembers.
    #[test]
    fn a_later_versions_setting_survives_a_write_by_this_one() {
        let dir = std::env::temp_dir().join(format!("moonowl-downgrade-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("settings.toml"),
            "page_gap = 16\nfuture_scalar = \"kept\"\nfuture_list = [1, 2, 3]\n\n[future_table]\na = 1\n",
        )
        .unwrap();

        set_many(&dir, vec![("page_gap".into(), json!(24))]).expect("write");

        let body = std::fs::read_to_string(dir.join("settings.toml")).unwrap();
        let table: toml::Table = body.parse().expect("readable TOML");
        assert_eq!(table["page_gap"].as_integer(), Some(24), "{body}");
        assert_eq!(table["future_scalar"].as_str(), Some("kept"), "{body}");
        assert!(table["future_list"].is_array(), "{body}");
        assert!(table["future_table"].is_table(), "{body}");
        // …and nothing that was not named: a default on disk is one a later
        // build cannot change.
        assert!(!table.contains_key("zoom"), "{body}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Concurrent writers must not lose each other's work. This is the failure
    /// the lock exists for, since writes come from more than one thread.
    #[test]
    fn concurrent_writes_do_not_lose_settings() {
        let dir = std::env::temp_dir().join(format!("moonowl-race-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let keys = ["page_gap", "sidebar_width", "window_width", "window_height"];
        std::thread::scope(|scope| {
            for (n, key) in keys.iter().enumerate() {
                let dir = dir.clone();
                scope.spawn(move || {
                    for _ in 0..20 {
                        set_many(&dir, vec![((*key).into(), json!(100 + n as i64))]).unwrap();
                    }
                });
            }
        });

        let reloaded = load(&dir);
        for (n, key) in keys.iter().enumerate() {
            assert_eq!(
                reloaded.get(*key),
                Some(&json!(100 + n as i64)),
                "{key} was lost by another writer"
            );
        }
        // And nothing was left staged.
        let staged: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp"))
            .collect();
        assert!(staged.is_empty(), "temp files left behind: {staged:?}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A file with a mistake in it is left as it is, not rebuilt from the keys
    /// one write names: everything else in it was the reader's.
    #[test]
    fn a_file_that_will_not_parse_is_not_written_over() {
        let dir = std::env::temp_dir().join(format!("moonowl-test-{}-typo", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        let typo = "theme = \"nord\"\nzoom = 1.5\nfit_mode = \n";
        std::fs::write(path(&dir), typo).expect("write");

        assert!(set_many(&dir, vec![("zoom".into(), json!(2.0))]).is_err());
        assert_eq!(std::fs::read_to_string(path(&dir)).expect("read"), typo);
        assert!(problem(&dir).is_some());

        // Once the file is fixed, the next write saves the refused change too.
        std::fs::write(path(&dir), "theme = \"nord\"\n").expect("write");
        set_many(&dir, vec![("fit_mode".into(), json!("page"))]).expect("written");
        let settings = load(&dir);
        assert_eq!(settings["zoom"], json!(2.0));
        assert_eq!(settings["fit_mode"], json!("page"));
        assert_eq!(settings["theme"], json!("nord"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
