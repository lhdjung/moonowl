//! `moonowl ocr` with several files, run as the program itself, since each
//! file is recognised by a copy of it.

/// Whether this machine can recognise text: Vision on macOS, Windows' own
/// text recognition where it reads one of the user's languages, and
/// Tesseract where it is installed.
fn engine() -> bool {
    cfg!(target_os = "macos") || windows_reads() || has_tesseract()
}

/// Whether Windows' own text recognition reads one of the user's
/// languages. Never on another system.
fn windows_reads() -> bool {
    cfg!(windows)
        && std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "$null = [Windows.Media.Ocr.OcrEngine, Windows.Foundation, ContentType = WindowsRuntime]; \
                 if ($null -eq [Windows.Media.Ocr.OcrEngine]::TryCreateFromUserProfileLanguages()) { exit 3 }",
            ])
            .output()
            .is_ok_and(|out| out.status.success())
}

/// Whether Tesseract is installed. Where `MOONOWL_NEEDS_TESSERACT` is set,
/// as it is on Linux in CI, a machine without it fails the test instead of
/// skipping it.
fn has_tesseract() -> bool {
    let found = std::process::Command::new(moonowl_core::ocr::tesseract_program())
        .arg("--version")
        .output()
        .is_ok();
    assert!(
        found || std::env::var_os("MOONOWL_NEEDS_TESSERACT").is_none(),
        "no tesseract, and MOONOWL_NEEDS_TESSERACT is set"
    );
    found
}

/// **Every file gets its searchable copy beside it**, and none is written
/// over when the command is run again.
#[test]
fn several_files_are_recognised_at_once() {
    if !engine() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("moonowl-cli-ocr-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let scan = moonowl_core::fixture::scanned_pdf();
    let files: Vec<String> = ["a", "b"]
        .iter()
        .map(|name| {
            let to = dir.join(format!("{name}.pdf"));
            std::fs::copy(&scan, &to).unwrap();
            to.to_string_lossy().into_owned()
        })
        .collect();
    let run = || {
        std::process::Command::new(env!("CARGO_BIN_EXE_moonowl-cli"))
            .arg("ocr")
            .args(&files)
            .output()
            .unwrap()
    };
    let ran = run();
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    for name in ["a", "b"] {
        let copy = dir.join(format!("{name}-searchable.pdf"));
        let pages = moonowl_core::render::open(copy.to_str().unwrap())
            .unwrap()
            .pages();
        assert_eq!(pages, 6);
    }
    let again = run();
    assert_eq!(again.status.code(), Some(5));
    assert!(String::from_utf8_lossy(&again.stderr).contains("already exists"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// **A folder means every PDF in it**, leaving out copies an earlier run
/// made; `--into` puts the copies elsewhere, and `--to` names the copy of
/// one file only.
#[test]
fn a_folder_and_the_names_of_the_copies() {
    if !engine() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("moonowl-cli-folder-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (scans, copies) = (dir.join("scans"), dir.join("copies"));
    std::fs::create_dir_all(&scans).unwrap();
    let scan = moonowl_core::fixture::scanned_pdf();
    // `a-searchable.pdf` is a copy an earlier run made of `a.pdf`, and
    // `x-searchable.pdf`, with no `x.pdf` beside it, is a file of its own.
    for name in ["a.pdf", "a-searchable.pdf", "b.PDF", "x-searchable.pdf"] {
        std::fs::copy(&scan, scans.join(name)).unwrap();
    }
    std::fs::write(scans.join("notes.txt"), "not a PDF").unwrap();
    // What macOS leaves beside a file on a disk of another kind.
    std::fs::write(scans.join("._a.pdf"), "not a PDF").unwrap();
    let run = |args: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_moonowl-cli"))
            .arg("ocr")
            .args(args)
            .output()
            .unwrap()
    };
    let ran = run(&[scans.to_str().unwrap(), "--into", copies.to_str().unwrap()]);
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    let said = String::from_utf8_lossy(&ran.stdout);
    assert!(
        said.contains("Passed over 1 file that is the copy"),
        "{said}"
    );
    let mut made: Vec<String> = std::fs::read_dir(&copies)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    made.sort();
    assert_eq!(
        made,
        [
            "a-searchable.pdf",
            "b-searchable.pdf",
            "x-searchable-searchable.pdf"
        ]
    );

    let named = dir.join("named.pdf");
    let a = scans.join("a.pdf");
    let ran = run(&[a.to_str().unwrap(), "--to", named.to_str().unwrap()]);
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    assert!(named.exists());

    // Run again with a new scan in the folder: only the new one is read.
    std::fs::copy(&scan, scans.join("c.pdf")).unwrap();
    let skipping = run(&[
        scans.to_str().unwrap(),
        "--into",
        copies.to_str().unwrap(),
        "--skip-existing",
    ]);
    assert!(
        skipping.status.success(),
        "{}",
        String::from_utf8_lossy(&skipping.stderr)
    );
    let said = String::from_utf8_lossy(&skipping.stdout);
    assert!(said.contains("c-searchable.pdf"), "{said}");
    assert!(said.contains("Skipped 3 files"), "{said}");
    // The files named one by one, as a shell's `scans/*.pdf` names them:
    // the copy an earlier run made is still not recognised again.
    let mut each: Vec<String> = std::fs::read_dir(&scans)
        .unwrap()
        .map(|entry| entry.unwrap().path().to_string_lossy().into_owned())
        .filter(|path| path.to_lowercase().ends_with(".pdf") && !path.contains("._"))
        .collect();
    each.sort();
    // The earlier copy is named under another spelling than its file.
    for path in &mut each {
        if path.ends_with("a-searchable.pdf") {
            *path = scans
                .join(".")
                .join("a-searchable.pdf")
                .to_string_lossy()
                .into_owned();
        }
    }
    let mut args: Vec<&str> = each.iter().map(String::as_str).collect();
    args.extend(["--into", copies.to_str().unwrap(), "--skip-existing"]);
    let globbed = run(&args);
    let said = String::from_utf8_lossy(&globbed.stdout);
    assert!(
        globbed.status.success(),
        "{}",
        String::from_utf8_lossy(&globbed.stderr)
    );
    assert!(said.contains("Skipped 4 files"), "{said}");
    assert!(!copies.join("a-searchable-searchable.pdf").exists());
    let again = run(&[scans.to_str().unwrap(), "--into", copies.to_str().unwrap()]);
    assert_eq!(
        again.status.code(),
        Some(5),
        "without it, a copy there is refused"
    );

    let two = run(&[scans.to_str().unwrap(), "--to", "x.pdf"]);
    assert_eq!(two.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&two.stderr).contains("--into"));

    // Two files of one name for one folder are a mistake in the command.
    let (a, b) = (dir.join("a"), dir.join("b"));
    for folder in [&a, &b] {
        std::fs::create_dir_all(folder).unwrap();
        std::fs::copy(moonowl_core::fixture::scanned_pdf(), folder.join("x.pdf")).unwrap();
    }
    let same = run(&[
        a.join("x.pdf").to_str().unwrap(),
        b.join("x.pdf").to_str().unwrap(),
        "--into",
        copies.to_str().unwrap(),
    ]);
    assert_eq!(same.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&same.stderr).contains("both be saved"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// **A signed document gets no copy**, since its signature would not hold
/// in one, and the command says so and fails.
#[test]
fn a_signed_document_is_not_recognised() {
    let dir = std::env::temp_dir().join(format!("moonowl-cli-ocr-{}-signed", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let signed = dir.join("signed.pdf");
    std::fs::copy(moonowl_core::fixture::signed_pdf(), &signed).unwrap();
    let ran = std::process::Command::new(env!("CARGO_BIN_EXE_moonowl-cli"))
        .arg("ocr")
        .arg(&signed)
        .output()
        .unwrap();
    assert!(!ran.status.success());
    assert!(String::from_utf8_lossy(&ran.stderr).contains("signed"));
    assert!(!dir.join("signed-searchable.pdf").exists());
}

/// **A command ocr cannot read exits with 2**, as for every other command,
/// so that an agent fixes the command rather than the document.
#[test]
fn a_misused_ocr_exits_with_2() {
    for args in [
        &["ocr"][..],
        &["ocr", "a.pdf", "--to"],
        &["ocr", "a.pdf", "--to", "x.pdf", "--to", "y.pdf"],
        &["ocr", "a.pdf", "--into", "x", "--into", "y"],
        &["ocr", "a.pdf", "--json"],
        &["--json", "ocr", "a.pdf"],
    ] {
        let ran = std::process::Command::new(env!("CARGO_BIN_EXE_moonowl-cli"))
            .args(args)
            .output()
            .unwrap();
        assert_eq!(ran.status.code(), Some(2), "{args:?}");
        assert!(ran.stdout.is_empty() || args[0] == "--json", "{args:?}");
    }
}

/// **`--skip-existing` passes over a file whose copy's name is a link**,
/// even one to nothing, as a link there is a file to every command.
#[cfg(unix)]
#[test]
fn a_link_at_the_copys_name_is_a_copy_there() {
    let dir = std::env::temp_dir().join(format!("moonowl-cli-ocr-{}-link", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let scan = dir.join("scan.pdf");
    std::fs::copy(moonowl_core::fixture::scanned_pdf(), &scan).unwrap();
    std::os::unix::fs::symlink(dir.join("gone.pdf"), dir.join("scan-searchable.pdf")).unwrap();
    let ran = std::process::Command::new(env!("CARGO_BIN_EXE_moonowl-cli"))
        .arg("ocr")
        .arg(&scan)
        .arg("--skip-existing")
        .output()
        .unwrap();
    assert!(ran.status.success(), "{ran:?}");
    assert!(String::from_utf8_lossy(&ran.stdout).contains("Skipped 1 file"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// **A file named like an option is recognised among several**, by the
/// copy of this program that reads it, and not taken for a question.
#[test]
fn a_file_named_like_help_is_recognised() {
    if !engine() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("moonowl-cli-ocr-{}-dash", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["-h", "a.pdf"] {
        std::fs::copy(moonowl_core::fixture::scanned_pdf(), dir.join(name)).unwrap();
    }
    let ran = std::process::Command::new(env!("CARGO_BIN_EXE_moonowl-cli"))
        .args(["ocr", "--", "-h", "a.pdf"])
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(ran.status.success(), "{ran:?}");
    assert!(dir.join("-h-searchable.pdf").exists(), "{ran:?}");
    let _ = std::fs::remove_dir_all(&dir);
}
