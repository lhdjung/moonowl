//! `moonowl text`, `search`, `info` and `render`, `--json`, the exit codes
//! and `--password-env`, run as the program itself.

use serde_json::Value;

fn run(args: &[&str]) -> std::process::Output {
    std::process::Command::new(env!("CARGO_BIN_EXE_moonowl-cli"))
        .args(args)
        .env(
            "MOONOWL_TEST_PASSWORD",
            moonowl_core::fixture::LOCKED_PASSWORD,
        )
        .env("MOONOWL_TEST_WRONG", "not it")
        .output()
        .unwrap()
}

/// What a command printed with `--json`, and its exit code.
fn json(args: &[&str]) -> (Value, i32) {
    let ran = run(&[args, &["--json"]].concat());
    let out = String::from_utf8(ran.stdout).unwrap();
    let value = serde_json::from_str(&out).unwrap_or_else(|_| panic!("not JSON: {out}"));
    (value, ran.status.code().unwrap())
}

/// **A document is read by page, searched as Find searches it, and
/// described with its contents.**
#[test]
fn a_document_is_read_searched_and_described() {
    let document = moonowl_core::fixture::contents_pdf();

    let (text, code) = json(&["text", &document, "2-3"]);
    assert_eq!(code, 0);
    let pages = text["pages"].as_array().unwrap();
    assert_eq!(pages.len(), 2);
    assert_eq!(pages[0]["page"], 2);
    assert!(pages[0]["text"]
        .as_str()
        .unwrap()
        .contains("Page 2 of the fixture."));
    let plain = String::from_utf8(run(&["text", &document, "1"]).stdout).unwrap();
    assert!(plain.starts_with("Page 1 of the fixture."), "{plain}");

    // Case is ignored unless asked for.
    let (found, code) = json(&["search", &document, "PAGE 12"]);
    assert_eq!((code, found["count"].as_u64()), (0, Some(1)), "{found}");
    assert_eq!(found["matches"][0]["page"], 12);
    assert_eq!(found["matches"][0]["match"], "Page 12");
    let (found, _) = json(&["search", &document, "PAGE 12", "--match-case"]);
    assert_eq!(found["count"], 0);
    // "Page 1" stands alone only on page 1, not inside "Page 10".
    let (found, _) = json(&["search", &document, "--whole-words", "Page 1"]);
    assert_eq!(found["count"], 1, "{found}");

    let (info, code) = json(&["info", &document]);
    assert_eq!(code, 0);
    assert_eq!(info["pages"], 12);
    assert_eq!(info["encrypted"], false);
    let outline = info["outline"].as_array().unwrap();
    assert_eq!(outline[0]["title"], "Front matter");
    assert!(outline
        .iter()
        .any(|heading| heading["title"] == "Chapter One"
            && heading["page"] == 3
            && heading["label"] == "3"));
}

/// **A page in columns is given as its heading and its columns, one after the
/// other, and a scan as a picture with its place.**
#[test]
fn a_page_is_given_as_blocks() {
    let columns = moonowl_core::fixture::columns_pdf();
    let (told, code) = json(&["text", "--blocks", &columns, "1"]);
    assert_eq!(code, 0, "{told}");
    let page = &told["pages"][0];
    let kinds: Vec<_> = (page["blocks"].as_array().unwrap().iter())
        .map(|block| block["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["heading", "text", "text"], "{told}");
    assert_eq!(page["blocks"][0]["area"].as_array().unwrap().len(), 4);
    assert!(page["width"].as_f64().unwrap() > 0.0);

    let scan = moonowl_core::fixture::scanned_pdf();
    let plain = String::from_utf8(run(&["text", "--blocks", &scan, "1"]).stdout).unwrap();
    assert!(plain.starts_with("[Picture on page 1, "), "{plain}");
}

/// **A page is saved as a picture, and nothing is written over.**
#[test]
fn a_page_is_saved_as_a_picture() {
    let document = moonowl_core::fixture::contents_pdf();
    let dir = std::env::temp_dir().join(format!("moonowl-cli-render-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join("page.png").to_string_lossy().into_owned();
    assert!(run(&["render", &document, "3", &out]).status.success());
    let png = std::fs::read(&out).unwrap();
    assert_eq!(&png[1..4], b"PNG");
    assert_eq!(
        run(&["render", &document, "3", &out]).status.code(),
        Some(5)
    );
    let (said, code) = json(&[
        "render",
        &document,
        "1-2",
        &dir.join("two.png").to_string_lossy(),
    ]);
    assert_eq!(code, 2, "{said}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// **Each kind of failure has its own exit code, and `--json` reports it
/// as JSON.**
#[test]
fn failures_have_their_exit_codes() {
    let locked = moonowl_core::fixture::locked_pdf();
    let (said, code) = json(&["info", &locked]);
    assert_eq!(code, 4);
    assert!(
        said["error"].as_str().unwrap().contains("password"),
        "{said}"
    );
    let (_, code) = json(&["info", &locked, "--password-env", "MOONOWL_TEST_WRONG"]);
    assert_eq!(code, 4);
    let (info, code) = json(&["info", &locked, "--password-env", "MOONOWL_TEST_PASSWORD"]);
    assert_eq!(
        (code, &info["encrypted"]),
        (0, &Value::Bool(true)),
        "{info}"
    );
    // `--password-env` with no name before `--json` takes neither `--json`
    // nor the document as the name.
    let ran = run(&["info", "--password-env", "--json", &locked]);
    assert_eq!(ran.status.code(), Some(2));
    let said: Value = serde_json::from_slice(&ran.stdout).unwrap();
    assert!(
        said["error"].as_str().unwrap().contains("needs the name"),
        "{said}"
    );
    // A password goes only to the commands that read.
    let (_, code) = json(&[
        "compare",
        &locked,
        &locked,
        "x.pdf",
        "--password-env",
        "MOONOWL_TEST_PASSWORD",
    ]);
    assert_eq!(code, 2);
    // A command that cannot open a locked document does not suggest a
    // password.
    let (said, code) = json(&["pages", &locked, "1", "x.pdf"]);
    assert_eq!(code, 4);
    assert!(
        !said["error"].as_str().unwrap().contains("--password-env"),
        "{said}"
    );

    let missing = std::env::temp_dir().join("moonowl-cli-no-such-file.pdf");
    let (_, code) = json(&["text", &missing.to_string_lossy()]);
    assert_eq!(code, 3);
    let (said, code) = json(&["no-such-command"]);
    assert_eq!(code, 2);
    assert!(said["error"].is_string());
    assert_eq!(
        run(&["search", "a.pdf", "words", "--fuzzy"]).status.code(),
        Some(2)
    );
    // A page out of range is a failure of the command.
    let document = moonowl_core::fixture::contents_pdf();
    assert_eq!(run(&["text", &document, "13"]).status.code(), Some(1));
    // A page that is not a number is a mistake in the command.
    assert_eq!(run(&["text", &document, "abc"]).status.code(), Some(2));
    // A reader that stops reading ends the command quietly.
    let mut piped = std::process::Command::new(env!("CARGO_BIN_EXE_moonowl-cli"))
        .args(["text", &document])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    drop(piped.stdout.take());
    let piped = piped.wait_with_output().unwrap();
    assert_eq!(piped.status.code(), Some(0), "{piped:?}");
    assert!(piped.stderr.is_empty(), "{piped:?}");
    // A failure keeps its code when nothing reads what it says.
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let failed = std::process::Command::new(env!("CARGO_BIN_EXE_moonowl-cli"))
        .args(["text", &missing.to_string_lossy(), "--json"])
        .stdout(writer)
        .status()
        .unwrap();
    assert_eq!(failed.code(), Some(3));
}

/// **A closed standard error does not change the exit code**, as behind
/// `2>&1 | head`, where what reads the messages has stopped.
#[test]
fn a_closed_standard_error_keeps_the_exit_code() {
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_moonowl-cli"))
        .args(["text", "no-such-file.pdf"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stderr.take());
    assert_eq!(child.wait().unwrap().code(), Some(3));
}

/// **`info --json` gives its dates in RFC 3339**, as `annotations list`
/// does, and not in the words the reader's Information window shows.
#[test]
fn info_gives_its_dates_in_rfc_3339() {
    let (info, code) = json(&["info", &moonowl_core::fixture::signed_pdf()]);
    assert_eq!(code, 0);
    assert_eq!(info["signatures"][0]["when"], "2024-03-14T09:30:00+01:00");
    // A date with no zone is given with no offset, as the document wrote it.
    let (info, _) = json(&["info", &moonowl_core::fixture::dated_pdf()]);
    assert_eq!(info["created"], "2024-03-14T09:30:00+01:00", "{info}");
    assert_eq!(info["changed"], "2024-01-01T12:00:00", "{info}");
    assert_eq!(
        info["details"],
        serde_json::json!({
            "author": "A Writer", "creator": "TeX", "producer": "pdfTeX", "pdf_version": "1.7",
        })
    );
}

/// **A document locked with a password says when it was changed**: the
/// date is read through pdfium, decrypted, and not out of the file's bytes.
#[test]
fn a_locked_document_says_when_it_was_changed() {
    let dir = std::env::temp_dir().join(format!("moonowl-cli-locked-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let locked = dir.join("locked.pdf").to_string_lossy().into_owned();
    let dated = moonowl_core::render::open(&moonowl_core::fixture::dated_pdf()).unwrap();
    moonowl_core::export::protected(
        dated.as_ref(),
        moonowl_core::fixture::LOCKED_PASSWORD,
        &locked,
    )
    .expect("a locked copy");
    let (info, code) = json(&["info", &locked, "--password-env", "MOONOWL_TEST_PASSWORD"]);
    assert_eq!(code, 0, "{info}");
    assert_eq!(info["changed"], "2024-01-01T12:00:00", "{info}");
}

/// **A link at the name to be written is a file there already**, even
/// when what it names is gone, and is answered with exit code 5.
#[cfg(unix)]
#[test]
fn a_dangling_link_is_a_file_there_already() {
    let dir = std::env::temp_dir().join(format!("moonowl-cli-link-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let link = dir.join("page.png");
    std::os::unix::fs::symlink(dir.join("gone.png"), &link).unwrap();
    let document = moonowl_core::fixture::contents_pdf();
    let ran = run(&["render", &document, "1", link.to_str().unwrap()]);
    assert_eq!(ran.status.code(), Some(5), "{ran:?}");
}
