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
    // Nothing is written over.
    assert!(!run(&["annotations", "remove", &notes, &out])
        .status
        .success());
    // An option given after the file is not taken for the copy's name.
    let late = run(&["annotations", "remove", &notes, "--notes"]);
    assert_eq!(late.status.code(), Some(2), "{late:?}");
    assert!(!std::path::Path::new("--notes").exists());
}
