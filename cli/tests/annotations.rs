//! `moonowl annotations`, run as the program itself.

fn run(args: &[&str]) -> std::process::Output {
    std::process::Command::new(env!("CARGO_BIN_EXE_moonowl-cli"))
        .args(args)
        .output()
        .unwrap()
}

/// **Highlights and notes are listed by page, and a copy can leave out
/// either or both.**
#[test]
fn notes_are_listed_and_taken_out() {
    let dir = std::env::temp_dir().join(format!("moonowl-cli-notes-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let notes = moonowl_core::fixture::notes_pdf();
    let listed = run(&["annotations", "list", &notes]);
    assert!(listed.status.success());
    let listed = String::from_utf8(listed.stdout).unwrap();
    assert!(listed.starts_with("p. 1"), "{listed}");
    // As JSON, a date is one a program reads.
    let dated = dir.join("dated.pdf").to_string_lossy().into_owned();
    std::fs::copy(moonowl_core::fixture::prose_pdf(), &dated).unwrap();
    moonowl_core::markup::add_pinned(&dated, 1, (100.0, 100.0), "Dated.", "").unwrap();
    let json = run(&["annotations", "list", &dated, "--json"]);
    let json: serde_json::Value = serde_json::from_slice(&json.stdout).unwrap();
    let note = (json["annotations"].as_array().unwrap().iter())
        .find(|listed| listed["kind"] == "note")
        .unwrap_or_else(|| panic!("{json}"));
    // A sticky note is made and changed at once.
    let created = note["created"].as_str().unwrap_or_else(|| panic!("{json}"));
    assert!(
        chrono::DateTime::parse_from_rfc3339(created).is_ok(),
        "{created}"
    );
    assert!(note["changed"].is_string(), "{json}");

    let out = dir.join("clean.pdf").to_string_lossy().into_owned();
    let removed = run(&["annotations", "remove", "--notes", &notes, &out]);
    assert!(removed.status.success(), "{removed:?}");
    let again = String::from_utf8(run(&["annotations", "list", &out]).stdout).unwrap();
    assert!(
        listed.contains("A Reader") && !again.contains("A Reader"),
        "{again}"
    );
    assert!(
        again.contains("“Page 1 of the fixture.”"),
        "the highlight stays: {again}"
    );
    let bare = dir.join("bare.pdf").to_string_lossy().into_owned();
    assert!(run(&["annotations", "remove", &notes, &bare])
        .status
        .success());
    let none = String::from_utf8(run(&["annotations", "list", &bare]).stdout).unwrap();
    assert!(none.ends_with("has no highlights or notes.\n"), "{none}");
    // Nothing to remove is not a failure, and no copy is saved.
    let again = dir.join("again.pdf").to_string_lossy().into_owned();
    let nothing = run(&["annotations", "remove", &bare, &again]);
    assert!(nothing.status.success(), "{nothing:?}");
    assert!(String::from_utf8_lossy(&nothing.stdout).contains("nothing to remove"));
    assert!(!std::path::Path::new(&again).exists());
    // Nothing is written over.
    assert!(!run(&["annotations", "remove", &notes, &out])
        .status
        .success());
    // An option given after the file is not taken for the copy's name, and
    // may come after both names.
    let late = run(&["annotations", "remove", &notes, "--notes"]);
    assert!(!late.status.success(), "{late:?}");
    assert!(!std::path::Path::new("--notes").exists());
    let after = dir.join("after.pdf").to_string_lossy().into_owned();
    let after = run(&["annotations", "remove", &notes, &after, "--notes"]);
    assert!(after.status.success(), "{after:?}");
}

/// **No command takes an option for a file's name**, and `--help` is an
/// answer, not a mistake.
#[test]
fn options_are_never_names_and_help_is_an_answer() {
    let notes = moonowl_core::fixture::notes_pdf();
    for args in [
        &["combine", "--to", &notes][..],
        &["compare", &notes, &notes, "--into"],
        &["pages", &notes, "1", "--out"],
    ] {
        let ran = run(args);
        assert_eq!(ran.status.code(), Some(2), "{args:?}");
        assert!(String::from_utf8_lossy(&ran.stderr).contains("is not an option"));
    }
    assert!(!std::path::Path::new("--to").exists() && !std::path::Path::new("--into").exists());
    // A word with one dash is an option too, and so is one before the
    // command.
    let dir = std::env::temp_dir().join(format!("moonowl-cli-dash-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for args in [
        &["pages", &notes, "1", "-o"][..],
        &["--frobnicate", "text", &notes],
        &["ocr", &notes, "-o"],
    ] {
        let ran = std::process::Command::new(env!("CARGO_BIN_EXE_moonowl-cli"))
            .args(args)
            .current_dir(&dir)
            .output()
            .unwrap();
        assert_eq!(ran.status.code(), Some(2), "{args:?}");
    }
    assert!(!dir.join("-o").exists());
    let help = run(&["--help"]);
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).starts_with("moonowl:"));
}

/// **A missing or locked document has the exit code SKILL.md gives it**
/// in `annotations remove` and `synctex`, as in every other command.
#[test]
fn a_missing_or_locked_document_has_its_exit_code() {
    let dir = std::env::temp_dir().join(format!("moonowl-cli-codes-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join("out.pdf").to_string_lossy().into_owned();
    let code = |args: &[&str]| run(args).status.code();
    assert_eq!(
        code(&["annotations", "remove", "no-such.pdf", &out]),
        Some(3)
    );
    let locked = moonowl_core::fixture::locked_pdf();
    let ran = run(&["annotations", "remove", &locked, &out]);
    assert_eq!(ran.status.code(), Some(4));
    assert!(String::from_utf8_lossy(&ran.stderr).contains("needs a password"));
    assert_eq!(code(&["synctex", "no-such.pdf", "a.tex", "1"]), Some(3));
    assert_eq!(code(&["synctex", "no-such.pdf", "1", "2", "3"]), Some(3));
    // A page is a whole number, and a place a finite one.
    let document = moonowl_core::fixture::contents_pdf();
    // Page 0 is a page the document does not have, as in every command.
    assert_eq!(code(&["synctex", &document, "0", "2", "3"]), Some(1));
    for page in ["2.7", "inf", "NaN"] {
        assert_eq!(
            code(&["synctex", &document, page, "2", "3"]),
            Some(2),
            "{page}"
        );
    }
    assert_eq!(code(&["synctex", &document, "1", "inf", "3"]), Some(2));
}

/// **Every note another program left is listed**, as the reader's own
/// export lists them, and not only sticky notes: here, words on a square.
#[test]
fn every_note_another_program_left_is_listed() {
    let dir = std::env::temp_dir().join(format!("moonowl-cli-theirs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut file = lopdf::Document::load(moonowl_core::fixture::notes_pdf()).unwrap();
    let square = (file.objects.values_mut())
        .filter_map(|object| object.as_dict_mut().ok())
        .find(|dict| dict.get(b"Subtype").and_then(|s| s.as_name()).ok() == Some(b"Square"))
        .expect("a square");
    square.set("Contents", lopdf::Object::string_literal("Theirs."));
    let path = dir.join("theirs.pdf");
    file.save(&path).unwrap();
    let listed = run(&["annotations", "list", path.to_str().unwrap(), "--json"]);
    let listed: serde_json::Value = serde_json::from_slice(&listed.stdout).unwrap();
    let texts: Vec<&str> = (listed["annotations"].as_array().unwrap().iter())
        .filter(|listed| listed["kind"] == "note")
        .filter_map(|listed| listed["text"].as_str())
        .collect();
    assert!(texts.contains(&"Theirs."), "{listed}");
    // What is listed as a note is what a copy without notes leaves out.
    let clean = dir.join("clean.pdf").to_string_lossy().into_owned();
    let removed = run(&[
        "annotations",
        "remove",
        "--notes",
        path.to_str().unwrap(),
        &clean,
    ]);
    assert!(removed.status.success(), "{removed:?}");
    let left = run(&["annotations", "list", &clean]);
    assert!(left.status.success(), "the copy is written: {left:?}");
    let left = String::from_utf8(left.stdout).unwrap();
    assert!(!left.contains("Theirs."), "{left}");
}

/// **After `--`, every word is a name**, in every command, so that words
/// and files that begin with `--` can be given. `--help` anywhere before it
/// is an answer.
#[test]
fn a_double_dash_ends_the_options_and_help_is_an_answer_anywhere() {
    let dir = std::env::temp_dir().join(format!("moonowl-cli-dashes-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(moonowl_core::fixture::notes_pdf(), dir.join("--draft.pdf")).unwrap();
    let in_dir = |args: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_moonowl-cli"))
            .args(args)
            .current_dir(&dir)
            .output()
            .unwrap()
    };
    assert!(in_dir(&["text", "--", "--draft.pdf"]).status.success());
    let found = in_dir(&[
        "search",
        "--json",
        "--match-case",
        "--",
        "--draft.pdf",
        "--verbose",
    ]);
    assert!(found.status.success(), "{found:?}");
    let found: serde_json::Value = serde_json::from_slice(&found.stdout).unwrap();
    assert_eq!(found["count"], 0, "{found}");
    for args in [&["ocr", "--help"][..], &["text", "-h"]] {
        let help = run(args);
        assert!(help.status.success(), "{args:?}");
        assert!(String::from_utf8_lossy(&help.stdout).starts_with("moonowl:"));
    }
}

/// **With `--json`, standard output is one JSON object**, also for help
/// and for an argument this tool cannot read.
#[test]
fn json_is_always_one_object() {
    for args in [
        &["--help", "--json"][..],
        &["help", "--json"],
        &["--json", "text", "-h"],
    ] {
        let ran = run(args);
        assert!(ran.status.success(), "{args:?}");
        let said: serde_json::Value = serde_json::from_slice(&ran.stdout).unwrap();
        assert!(said["usage"].as_str().unwrap().starts_with("moonowl:"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let ran = std::process::Command::new(env!("CARGO_BIN_EXE_moonowl-cli"))
            .args(["text", "--json"])
            .arg(std::ffi::OsStr::from_bytes(b"\xff.pdf"))
            .output()
            .unwrap();
        assert_eq!(ran.status.code(), Some(2));
        let said: serde_json::Value = serde_json::from_slice(&ran.stdout).unwrap();
        assert_eq!(said["code"], 2, "{said}");
    }
}

/// **Each mark is listed as the kind it is**, and a drawing has no quote,
/// since the words its strokes cross are not words it marks.
#[test]
fn each_mark_is_listed_as_its_kind() {
    use moonowl_core::markup;
    let dir = std::env::temp_dir().join(format!("moonowl-cli-kinds-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("kinds.pdf").to_string_lossy().into_owned();
    std::fs::copy(moonowl_core::fixture::prose_pdf(), &path).unwrap();
    let line = moonowl_core::render::Rect {
        left: 72.0,
        top: 72.0,
        width: 200.0,
        height: 14.0,
    };
    let underline = markup::Style::Underline;
    markup::add_noted(&path, &[(1, vec![line])], "#ff0000", underline, "", "").unwrap();
    let strokes = vec![vec![[100.0, 300.0], [200.0, 320.0]]];
    markup::add_drawing(
        &path,
        &[(2, strokes, "#3a7bd5".into(), markup::Nib::Pen)],
        "",
    )
    .unwrap();
    let listed = run(&["annotations", "list", &path, "--json"]);
    let listed: serde_json::Value = serde_json::from_slice(&listed.stdout).unwrap();
    let kinds: Vec<(&str, bool)> = (listed["annotations"].as_array().unwrap().iter())
        .map(|mark| (mark["kind"].as_str().unwrap(), mark["quote"].is_string()))
        .collect();
    assert_eq!(kinds, [("underline", true), ("drawing", false)], "{listed}");
    let text = String::from_utf8(run(&["annotations", "list", &path]).stdout).unwrap();
    assert!(text.starts_with("p. 1 · underline · #ff0000"), "{text}");
    // `--highlights` takes out every kind of mark, not only highlights.
    let clean = dir.join("clean.pdf").to_string_lossy().into_owned();
    let removed = run(&["annotations", "remove", "--highlights", &path, &clean]);
    assert!(removed.status.success(), "{removed:?}");
    let left = String::from_utf8(run(&["annotations", "list", &clean]).stdout).unwrap();
    assert!(left.ends_with("has no highlights or notes.\n"), "{left}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// **A text box is listed as one**, since a copy without notes leaves it
/// out too: a form filled in with a text tool would otherwise lose its
/// words with nothing listed.
#[test]
fn a_text_box_is_listed() {
    use lopdf::{dictionary, Object};
    let dir = std::env::temp_dir().join(format!("moonowl-cli-box-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut file = lopdf::Document::load(moonowl_core::fixture::prose_pdf()).unwrap();
    let boxed = file.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "FreeText",
        "Rect" => vec![100.into(), 100.into(), 300.into(), 130.into()],
        "DA" => Object::string_literal("/Helv 12 Tf 0 g"),
        "Contents" => Object::string_literal("Jane Doe"),
    });
    let page = *file.get_pages().get(&1).unwrap();
    (file.get_dictionary_mut(page).unwrap()).set("Annots", vec![Object::Reference(boxed)]);
    let path = dir.join("filled.pdf");
    file.save(&path).unwrap();
    let listed = run(&["annotations", "list", path.to_str().unwrap(), "--json"]);
    let listed: serde_json::Value = serde_json::from_slice(&listed.stdout).unwrap();
    let boxes: Vec<&str> = (listed["annotations"].as_array().unwrap().iter())
        .filter(|listed| listed["kind"] == "text box")
        .filter_map(|listed| listed["text"].as_str())
        .collect();
    assert_eq!(boxes, ["Jane Doe"], "{listed}");
    let clean = dir.join("clean.pdf").to_string_lossy().into_owned();
    let removed = run(&[
        "annotations",
        "remove",
        "--notes",
        path.to_str().unwrap(),
        &clean,
    ]);
    assert!(removed.status.success(), "{removed:?}");
    let left = run(&["annotations", "list", &clean]);
    assert!(left.status.success(), "the copy is written: {left:?}");
    assert!(!String::from_utf8(left.stdout).unwrap().contains("Jane Doe"));
}

/// **A sticky note with no words is listed**, since `remove --notes` takes
/// it out and counts it.
#[test]
fn an_empty_note_is_listed() {
    let dir = std::env::temp_dir().join(format!("moonowl-cli-empty-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("empty.pdf").to_string_lossy().into_owned();
    std::fs::copy(moonowl_core::fixture::prose_pdf(), &path).unwrap();
    moonowl_core::markup::add_pinned(&path, 1, (100.0, 100.0), "", "").unwrap();
    let listed = run(&["annotations", "list", &path, "--json"]);
    let json: serde_json::Value = serde_json::from_slice(&listed.stdout).unwrap();
    let listed = json["annotations"].as_array().unwrap();
    assert_eq!(listed.len(), 1, "{json}");
    assert_eq!(
        (&listed[0]["kind"], &listed[0]["text"]),
        (&"note".into(), &"".into())
    );
    let text = String::from_utf8(run(&["annotations", "list", &path]).stdout).unwrap();
    assert!(
        text.starts_with("p. 1") && text.ends_with("\n(no words)\n"),
        "{text}"
    );
    let out = dir.join("clean.pdf").to_string_lossy().into_owned();
    let removed = run(&["annotations", "remove", "--notes", &path, &out]);
    assert!(
        String::from_utf8_lossy(&removed.stdout).contains("without 1 annotation "),
        "{removed:?}"
    );
}

/// **An option of `annotations remove` given to `annotations list`** is
/// named as not being one of its options.
#[test]
fn list_names_an_option_it_does_not_take() {
    let notes = moonowl_core::fixture::notes_pdf();
    let listed = run(&["annotations", "list", &notes, "--notes"]);
    assert_eq!(listed.status.code(), Some(2));
    let said = String::from_utf8_lossy(&listed.stderr);
    assert!(
        said.contains("--notes is not an option of annotations list"),
        "{said}"
    );
}

/// **A sticky note with no size is listed** too, since `remove --notes`
/// takes it out and counts it.
#[test]
fn a_note_with_no_size_is_listed() {
    use lopdf::dictionary;
    let dir = std::env::temp_dir().join(format!("moonowl-cli-sizeless-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("sizeless.pdf").to_string_lossy().into_owned();
    let mut document = lopdf::Document::load(moonowl_core::fixture::prose_pdf()).unwrap();
    let page = *document.get_pages().get(&1).unwrap();
    let note = document.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Text", "P" => page,
        "Rect" => vec![0.into(), 0.into(), 0.into(), 0.into()],
        "Contents" => lopdf::Object::string_literal("Nowhere"),
    });
    (document.get_dictionary_mut(page).unwrap()).set("Annots", vec![note.into()]);
    document.save(&path).unwrap();
    let listed = run(&["annotations", "list", &path, "--json"]);
    let json: serde_json::Value = serde_json::from_slice(&listed.stdout).unwrap();
    let listed = json["annotations"].as_array().unwrap();
    assert_eq!(listed.len(), 1, "{json}");
    assert_eq!(listed[0]["text"], "Nowhere");
}

/// **A list of findings is highlighted in a copy**, each found from its
/// page outwards and carrying its comment, and a quote that is not there
/// is said.
#[test]
fn findings_are_highlighted_in_a_copy() {
    let dir = std::env::temp_dir().join(format!("moonowl-cli-findings-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let document = moonowl_core::fixture::links_pdf();
    let findings = dir.join("findings.json");
    std::fs::write(
        &findings,
        r##"[
            {"quote": "Page 5 of the fixture.", "comment": "Checked."},
            {"quote": "Page 2 of the  fixture", "page": 6, "color": "#b3d4ef"},
            {"quote": "Not in this document"}
        ]"##,
    )
    .unwrap();
    let findings = findings.to_string_lossy().into_owned();
    let out = dir.join("marked.pdf").to_string_lossy().into_owned();
    let added = run(&["annotations", "add", &document, &findings, &out, "--json"]);
    assert!(added.status.success(), "{added:?}");
    let json: serde_json::Value = serde_json::from_slice(&added.stdout).unwrap();
    assert_eq!(json["highlighted"], 2, "{json}");
    assert_eq!(json["findings"][0]["page"], 5, "{json}");
    assert_eq!(
        json["findings"][1]["page"], 2,
        "found away from its page: {json}"
    );
    assert!(json["findings"][2]["page"].is_null(), "{json}");

    let listed = run(&["annotations", "list", &out, "--json"]);
    let listed: serde_json::Value = serde_json::from_slice(&listed.stdout).unwrap();
    let marks = listed["annotations"].as_array().unwrap();
    assert_eq!(marks.len(), 2, "{listed}");
    assert_eq!(marks[0]["page"], 2);
    assert_eq!(marks[1]["page"], 5);
    assert_eq!(marks[1]["comment"], "Checked.");
    assert_eq!(marks[1]["quote"], "Page 5 of the fixture.");

    // The copy is not written over, and a finding with no quote is a
    // mistake in the command, said before the document is read.
    let again = run(&["annotations", "add", &document, &findings, &out]);
    assert_eq!(again.status.code(), Some(5));
    let bad = dir.join("bad.json");
    std::fs::write(&bad, r#"[{"comment": "No quote."}]"#).unwrap();
    let other = dir.join("other.pdf").to_string_lossy().into_owned();
    let refused = run(&[
        "annotations",
        "add",
        &document,
        &bad.to_string_lossy(),
        &other,
    ]);
    assert_eq!(refused.status.code(), Some(2));
    assert!(!std::path::Path::new(&other).exists());
    let _ = std::fs::remove_dir_all(&dir);
}
