//! `moonowl`: what the Moonowl reader does to documents, from the command
//! line. Every command is a thin layer over `moonowl-core`, which is the
//! same code the reader runs.

use moonowl_core::{
    arrange, blocks, compare, config, export, markup, objects, ocr, render, report, search, select,
    synctex,
};
use serde_json::{json, Value};
use std::process::ExitCode;

const USAGE: &str = "\
moonowl: read, combine, split and compare PDFs, and make scanned ones searchable.

Usage:
  moonowl text IN.pdf [PAGES]              The text of the document, or of the
                                           pages named, for example 1-3,7.
      --blocks                             As headings, paragraphs, captions,
                                           footnotes and pictures.
  moonowl search IN.pdf WORDS              Every place the words are, with the
                                           page and the sentence around them.
                                           Accents, ligatures and case are
                                           ignored, as in the reader's Find.
      --match-case                         Tell capitals from small letters.
      --whole-words                        Find whole words only.
  moonowl info IN.pdf                      The pages, details, contents,
                                           signatures and attached files.
  moonowl render IN.pdf PAGE OUT.png       Save a page as a picture, at 150 dpi.
  moonowl combine OUT.pdf IN.pdf...        Put the pages of several files into one.
  moonowl pages IN.pdf PAGES OUT.pdf       Save some pages as a new file, for
                                           example PAGES = 1-3,7,10-.
  moonowl split --chapters IN.pdf FOLDER   Save each chapter as a file of its own,
                                           as the reader's organiser does.
  moonowl compare A.pdf B.pdf REPORT.pdf   Compare two versions word by word and
                                           save the report as a PDF.
  moonowl ocr IN.pdf|FOLDER...             Save a copy of each file whose scanned
                                           pages have searchable text, beside it
                                           as IN-searchable.pdf. A folder means
                                           every PDF in it. Several files are
                                           recognised at once.
      --to OUT.pdf                         The copy's name, for one file.
      --into FOLDER                        Where the copies go, for any number.
      --skip-existing                      Pass over files that have a copy
                                           already, as after new scans are added
                                           to a folder.
  moonowl annotations list IN.pdf          Every highlight, underline, strike-out,
                                           boxed area and drawing with its words
                                           and comment, and every sticky note,
                                           text box and note on a shape, by
                                           page.
  moonowl annotations remove IN.pdf OUT.pdf
                                           Save a copy without highlights, notes
                                           and comments, as the reader's Clean
                                           copy does. Links, form fields and
                                           signatures stay.
      --highlights                         Take out only the marks: highlights,
                                           underlines, strike-outs, areas and
                                           drawings.
      --notes                              Take out only the notes: sticky
                                           notes, text boxes, and comments other
                                           programs left on shapes.
  moonowl annotations add IN.pdf FINDINGS.json OUT.pdf
                                           Save a copy with each passage in
                                           FINDINGS.json highlighted, with its
                                           comment, for checking them in a
                                           reader. FINDINGS.json is a list of
                                           {\"quote\": \"t(28) = 2.20, p = .036\",
                                           \"page\": 7, \"comment\": \"p should be
                                           .037\", \"color\": \"#f2b8b0\"}, where
                                           only the quote is needed. A quote is
                                           looked for from its page outwards,
                                           as search finds words. Other fields
                                           are ignored. moonowl skill describes
                                           the file in full.
  moonowl synctex IN.pdf PAGE X Y          The source line that made a place on a
                                           page (PAGE from 1, X and Y in points
                                           from the top left).
  moonowl synctex IN.pdf FILE.tex LINE     The place in the document that a
                                           source line made.
  moonowl skill                            Instructions for AI agents such as
                                           Claude Code, as a SKILL.md file.

Options for every command:
  --                                       Every word after it is a name, even
                                           one that begins with -.
Options for every command but ocr:
  --json                                   Print one JSON object, also when the
                                           command fails. With --help, the usage
                                           is {\"usage\": ...}.
Options for text, search, info, render and annotations list:
  --password-env NAME                      Open a locked document with the
                                           password in the environment variable
                                           NAME, which other users cannot see
                                           as they can see a command line.

No command writes over an existing file.

Exit codes:
  0  The command did what it was asked. A search that finds nothing has
     still done that, and so has annotations remove on a document with
     nothing to remove, which saves no copy.
  1  The command failed, for example on a page the document does not
     have, or because pdfium, which this tool reads documents with, is
     missing.
  2  The command was not given in a form this tool reads, for example with
     a page that is not a number.
  3  A document could not be found or read, as when it is damaged or is
     not a PDF.
  4  A document needs a password, or the password is wrong.
  5  The file to be written exists already.
When ocr recognises several files and they fail in different ways, the
code is 1.";

/// What a command has to say: a sentence, or data that `--json` prints as
/// it is and that is otherwise printed as `text`.
enum Out {
    Said(String),
    Data { text: String, json: Value },
}

/// Why a command failed, and the exit code that says what kind of failure
/// it was. See the exit codes in [`USAGE`].
#[derive(Debug, PartialEq)]
struct Failure {
    code: u8,
    said: String,
}

const FAILED: u8 = 1;
const MISUSED: u8 = 2;
const UNREADABLE: u8 = 3;
const LOCKED: u8 = 4;
const EXISTS: u8 = 5;

impl From<String> for Failure {
    fn from(said: String) -> Self {
        Failure { code: FAILED, said }
    }
}

impl From<&str> for Failure {
    fn from(said: &str) -> Self {
        said.to_string().into()
    }
}

fn misused(said: impl Into<String>) -> Failure {
    Failure {
        code: MISUSED,
        said: said.into(),
    }
}

/// Refuses `out` if a file is there already, since no command writes over
/// one. A link counts as a file even when what it names is gone.
fn new_file(out: &str) -> Result<(), Failure> {
    match std::fs::symlink_metadata(out).is_ok() {
        true => Err(Failure {
            code: EXISTS,
            said: format!("{out} already exists."),
        }),
        false => Ok(()),
    }
}

/// Why a write failed, with the exit code for a file that is there
/// already when the write was refused because one appeared at its name
/// while the command worked. `new_file` checked before the command began.
fn written(said: String) -> Failure {
    match said.contains(config::TAKEN) {
        true => Failure { code: EXISTS, said },
        false => said.into(),
    }
}

/// The password `--password-env` named, read once in `main`.
static PASSWORD: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// Whether the command can open a locked document, which only the
/// commands that read one can.
static TAKES_PASSWORD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The agents' instructions that `moonowl skill` prints.
const SKILL: &str = include_str!("../SKILL.md");

fn main() -> ExitCode {
    let given: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let Some(mut args) = (given.iter().map(|arg| arg.to_str())).collect::<Option<Vec<&str>>>()
    else {
        let json = (given.iter())
            .take_while(|arg| *arg != "--")
            .any(|arg| arg == "--json");
        let said = "A file name is not valid Unicode, which this tool cannot read.";
        return finish(Err(misused(said)), json);
    };
    // The reader runs lopdf's work in a second copy of its own executable,
    // and so does this tool.
    if args.first() == Some(&objects::APART) {
        return match objects::serve() {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        };
    }
    if let Ok(executable) = this_program() {
        objects::work_apart(executable);
    }
    // After `--`, every word is a name, even one that begins with a dash.
    // `ocr` reads its own `--`.
    let ocr_first = |args: &[&str]| args.first() == Some(&"ocr");
    let names_after: Vec<&str> = match args.iter().position(|arg| *arg == "--") {
        Some(at) if !ocr_first(&args) => args.split_off(at).into_iter().skip(1).collect(),
        _ => Vec::new(),
    };
    // `--json` and `--password-env` go anywhere after the command. `ocr`
    // reads its own options, and takes neither. The password's variable is
    // read first, so that `--password-env --json` is refused rather than
    // taking the word after `--json` as the variable's name.
    let password = match ocr_first(&args) {
        true => Ok(None),
        false => take_value(&mut args, "--password-env"),
    };
    let json = !ocr_first(&args) && take_flag(&mut args, "--json");
    let finish = |done: Result<Out, Failure>| finish(done, json);
    // Help is an answer, also as JSON.
    let asks_help = (args.iter())
        .take_while(|arg| **arg != "--")
        .any(|arg| matches!(*arg, "--help" | "-h"));
    if asks_help || args == ["help"] {
        return finish(Ok(Out::Data {
            text: USAGE.to_string(),
            json: json!({ "usage": USAGE }),
        }));
    }
    // Either option given before `ocr` was taken out above.
    let ocr = ocr_first(&args);
    if ocr && (json || matches!(password, Ok(Some(_)))) {
        return finish(Err(misused("ocr takes neither --json nor --password-env.")));
    }
    let reads = matches!(
        args.as_slice(),
        ["text" | "search" | "info" | "render", ..] | ["annotations", "list", ..]
    );
    TAKES_PASSWORD.store(reads, std::sync::atomic::Ordering::Relaxed);
    match password {
        Ok(None) => {}
        Ok(Some(name)) => {
            if !reads {
                return finish(Err(misused(
                    "--password-env is an option of text, search, info, render and annotations list.",
                )));
            }
            match std::env::var(name) {
                Ok(password) => {
                    _ = PASSWORD.set(password);
                    // Taken out of the environment, so that the second
                    // process this tool starts does not inherit it. No
                    // thread has been started yet.
                    std::env::remove_var(name);
                }
                Err(_) => {
                    return finish(Err(misused(format!(
                        "The environment variable {name} holds no password."
                    ))))
                }
            }
        }
        Err(why) => return finish(Err(why)),
    }
    // A word that begins with a dash is an option, and never taken as a
    // file's name, so that `-o out.pdf` or `--to out.pdf` given to the
    // wrong command writes no file called `-o` or `--to`. A name that
    // begins with a dash goes after `--`.
    let options: &[&str] = match args[..] {
        ["split", ..] => &["--chapters"],
        ["annotations", "remove", ..] => &["--highlights", "--notes"],
        ["search", ..] => &["--match-case", "--whole-words"],
        ["text", ..] => &["--blocks"],
        _ => &[],
    };
    let stray = (args.iter()).position(|arg| arg.starts_with('-') && !options.contains(arg));
    if let (Some(at), false) = (stray, ocr) {
        let command = match args[..] {
            ["annotations", which, ..] if at > 1 => format!("annotations {which}"),
            _ => args[0].to_string(),
        };
        let said = match at {
            0 => format!("{} is not a command. The command comes first.", args[0]),
            _ => format!("{} is not an option of {command}.", args[at]),
        };
        return finish(Err(misused(said)));
    }
    // The options left, which the stray check let through, are taken out
    // of the names, since they go anywhere among them.
    let flags: Vec<&str> = match ocr {
        true => Vec::new(),
        false => {
            let flags = args
                .iter()
                .copied()
                .filter(|arg| arg.starts_with("--"))
                .collect();
            args.retain(|arg| !arg.starts_with("--"));
            args.extend(names_after);
            flags
        }
    };
    let said = |done: Result<String, Failure>| done.map(Out::Said);
    let done = match args.as_slice() {
        ["text", input] if flags.is_empty() => text(input, None),
        ["text", input, pages] if flags.is_empty() => text(input, Some(pages)),
        ["text", input] => blocks_of(input, None),
        ["text", input, pages] => blocks_of(input, Some(pages)),
        ["search", input, words] => {
            let options = search::Options {
                match_case: flags.contains(&"--match-case"),
                whole_words: flags.contains(&"--whole-words"),
            };
            find(input, words, options)
        }
        ["search", ..] => Err(misused(
            "search needs the document and the words, in quotes if there are several.",
        )),
        ["info", input] => info(input),
        ["render", input, page, out] => said(render_page(input, page, out)),
        ["skill"] => Ok(Out::Data {
            text: SKILL.trim_end().to_string(),
            json: json!({ "skill": SKILL }),
        }),
        ["combine", out, inputs @ ..] if !inputs.is_empty() => said(combine(out, inputs)),
        ["pages", input, pages, out] => said(pages_of(input, pages, out)),
        ["split", input, folder] if flags == ["--chapters"] => {
            said(split_at_chapters(input, folder))
        }
        ["compare", a, b, out] => said(compare_into(a, b, out)),
        ["ocr", rest @ ..] => said(ocr_command(rest)),
        ["annotations", "list", input] if flags.is_empty() => list_annotations(input),
        ["annotations", "remove", input, out] => {
            let leaving = match flags.is_empty() {
                true => markup::Leaving::ALL,
                false => markup::Leaving {
                    highlights: flags.contains(&"--highlights"),
                    notes: flags.contains(&"--notes"),
                },
            };
            said(remove_annotations(input, out, leaving))
        }
        ["annotations", "remove", ..] => Err(misused(
            "annotations remove needs the document and the name of the copy.",
        )),
        ["annotations", "add", input, findings, out] => add_annotations(input, findings, out),
        ["annotations", "add", ..] => Err(misused(
            "annotations add needs the document, the findings and the name of the copy.",
        )),
        ["synctex", pdf, tex, line] => said(synctex_forward(pdf, tex, line)),
        ["synctex", pdf, page, x, y] => said(synctex_inverse(pdf, page, x, y)),
        _ => Err(misused("")),
    };
    finish(done)
}

/// Prints what a command said, or why it failed, and answers the exit
/// code. With `json`, standard output holds one JSON object either way.
fn finish(done: Result<Out, Failure>, json: bool) -> ExitCode {
    let (text, code) = match (done, json) {
        (Ok(Out::Said(said)), false) | (Ok(Out::Data { text: said, .. }), false) => (said, 0),
        (Ok(Out::Said(said)), true) => (json!({ "said": said }).to_string(), 0),
        (Ok(Out::Data { json, .. }), true) => (json.to_string(), 0),
        (Err(Failure { code, said }), true) => {
            let said = match said.is_empty() {
                true => "This is not a command moonowl knows. Run moonowl --help.".to_string(),
                false => said,
            };
            (json!({ "error": said, "code": code }).to_string(), code)
        }
        (Err(Failure { code, said }), false) => {
            // A command given in a form this tool does not read is answered
            // with the usage too.
            let mut lines = Vec::new();
            if !said.is_empty() {
                lines.push(format!("moonowl: {said}"));
            }
            if code == MISUSED {
                lines.push(USAGE.to_string());
            }
            say(&lines.join("\n\n"));
            return ExitCode::from(code);
        }
    };
    if !text.is_empty() {
        put(&format!("{text}\n"), code);
    }
    ExitCode::from(code)
}

/// Writes `text` to standard output. When whatever reads it has stopped,
/// as `head` does, the tool stops too, quietly, with the exit code `code`
/// it would have had: `println!` would panic.
fn put(text: &str, code: u8) {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    if let Err(e) = out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        let code = match e.kind() {
            std::io::ErrorKind::BrokenPipe => code,
            _ => code.max(FAILED),
        };
        std::process::exit(code.into());
    }
}

/// Writes `text` and a newline to standard error. Nothing is said when it
/// is closed, as it is behind `2>&1 | head`: `eprintln!` would panic.
fn say(text: &str) {
    use std::io::Write;
    let _ = writeln!(std::io::stderr().lock(), "{text}");
}

/// Takes `flag` out of `args`, and says whether it was there.
fn take_flag(args: &mut Vec<&str>, flag: &str) -> bool {
    let before = args.len();
    args.retain(|arg| *arg != flag);
    args.len() < before
}

/// Takes `option` and the word after it out of `args`, and answers the word.
fn take_value<'a>(args: &mut Vec<&'a str>, option: &str) -> Result<Option<&'a str>, Failure> {
    let Some(at) = args.iter().position(|arg| *arg == option) else {
        return Ok(None);
    };
    match args.get(at + 1) {
        Some(value) if !value.starts_with("--") => {
            let value = *value;
            args.drain(at..at + 2);
            match args.contains(&option) {
                true => Err(misused(format!("{option} is given twice."))),
                false => Ok(Some(value)),
            }
        }
        _ => Err(misused(format!(
            "{option} needs the name of an environment variable."
        ))),
    }
}

/// The document at `path`, opened with the password `--password-env`
/// named, or what kept it from opening.
fn open(path: &str) -> Result<std::sync::Arc<dyn render::PageSource>, Failure> {
    // A broken install fails every command, and is not the document's fault.
    moonowl_core::pdfium::pdfium().map_err(|said| Failure { code: FAILED, said })?;
    let password = PASSWORD.get().map(String::as_str);
    render::open_with(path, password).map_err(|refused| match refused {
        render::Refusal::Locked => Failure {
            code: LOCKED,
            said: match password {
                Some(_) => format!("{path}: That password does not open this document."),
                None if TAKES_PASSWORD.load(std::sync::atomic::Ordering::Relaxed) => {
                    format!("{path}: This document needs a password. Give it with --password-env.")
                }
                None => format!(
                    "{path}: This document needs a password, and this command cannot open a \
                     locked document. Only text, search, info, render and annotations list can."
                ),
            },
        },
        render::Refusal::Said(said) => Failure {
            code: UNREADABLE,
            said: format!("{path}: {said}"),
        },
    })
}

/// A date as a program reads it: RFC 3339, with no offset where the
/// document gave no zone, and the day alone where it gave no time.
fn rfc3339(made: Option<markup::PdfDate>) -> Option<String> {
    made.map(|made| made.rfc3339())
}

/// How `page` is named in the document: its label where it has labels, or
/// else its number, counted from 1.
fn label(labels: &[String], page: usize) -> String {
    (labels.get(page - 1).cloned()).unwrap_or_else(|| page.to_string())
}

/// The text of the pages `wanted` names, or of every page, in reading
/// order. As text, the pages are separated by a blank line, and a page
/// with no text adds nothing. As JSON, every page named is listed, with an
/// empty text when it has none, as a scan does.
fn text(input: &str, wanted: Option<&str>) -> Result<Out, Failure> {
    let document = open(input)?;
    let count = document.pages();
    let pages = match wanted {
        Some(wanted) => page_list(wanted, count)?,
        None => (1..=count).collect(),
    };
    let labels = document.labels();
    let mut texts = Vec::new();
    let mut listed = Vec::new();
    for page in pages {
        let words = document.text_of(page - 1);
        let words = select::quote(&words, 0, words.chars.len());
        let words = words.trim();
        if !words.is_empty() {
            texts.push(words.to_string());
        }
        listed.push(json!({ "page": page, "label": label(&labels, page), "text": words }));
    }
    Ok(Out::Data {
        text: texts.join("\n\n"),
        json: json!({ "file": input, "pages": listed }),
    })
}

/// The pages `wanted` names, or every page, taken apart into headings,
/// paragraphs, captions, footnotes and pictures in the order they are read
/// in. A picture is a part of the page that has no text to give, or whose
/// text may be wrong, so its place is given instead.
fn blocks_of(input: &str, wanted: Option<&str>) -> Result<Out, Failure> {
    let document = open(input)?;
    let count = document.pages();
    let pages = match wanted {
        Some(wanted) => page_list(wanted, count)?,
        None => (1..=count).collect(),
    };
    let labels = document.labels();
    let mut texts = Vec::new();
    let mut listed = Vec::new();
    for page in pages {
        let page_read = blocks::read(document.as_ref(), page - 1)
            .ok_or_else(|| Failure::from(format!("Page {page} could not be read.")))?;
        let mut here = Vec::new();
        for block in page_read.blocks {
            let sides = |area: &render::Rect| {
                [area.left, area.top, area.width, area.height]
                    .map(|side| (side * 10.0).round() / 10.0)
            };
            let area = sides(&block.area);
            let printed: Vec<_> = block.printed.iter().map(|part| sides(&part.area)).collect();
            let said = block.text();
            texts.push(match block.kind {
                blocks::Kind::Picture => format!(
                    "[Picture on page {page}, {} by {} points at {}, {}]",
                    area[2], area[3], area[0], area[1]
                ),
                _ => said.clone(),
            });
            here.push(json!({ "kind": block.kind.name(), "area": area, "text": said, "printed": printed }));
        }
        let size = document.size_of(page - 1);
        listed.push(json!({
            "page": page, "label": label(&labels, page),
            "width": size.width, "height": size.height, "blocks": here,
        }));
    }
    Ok(Out::Data {
        text: texts.join("\n\n"),
        json: json!({ "file": input, "pages": listed }),
    })
}

/// Every place `words` occur in the document, as the reader's Find finds
/// them, with the page and the sentence around each.
fn find(input: &str, words: &str, options: search::Options) -> Result<Out, Failure> {
    let typed: Vec<char> = words.chars().collect();
    let needle = search::fold(&typed, options.match_case).text;
    if words.trim().is_empty() || needle.is_empty() {
        return Err(misused("search needs some words to look for."));
    }
    let document = open(input)?;
    let labels = document.labels();
    let (mut lines, mut found) = (Vec::new(), Vec::new());
    for page in 1..=document.pages() {
        let text = document.text_of(page - 1);
        let folded = search::fold(&text.chars, options.match_case);
        for hit in search::locate(&folded, &needle, page, options.whole_words) {
            let (before, hit, after) = search::line(&text.chars, &hit);
            let label = label(&labels, page);
            lines.push(format!("p. {label}: {before}[{hit}]{after}"));
            found.push(json!({
                "page": page, "label": label, "before": before, "match": hit, "after": after,
            }));
        }
    }
    let text = match lines.is_empty() {
        true => format!("“{words}” is not in {input}."),
        false => lines.join("\n"),
    };
    Ok(Out::Data {
        text,
        json: json!({ "file": input, "words": words, "count": found.len(), "matches": found }),
    })
}

/// What the document says about itself: its title and details, whether it
/// is encrypted, its contents, its signatures and the files it carries.
fn info(input: &str) -> Result<Out, Failure> {
    let document = open(input)?;
    let pages = document.pages();
    let title = document.title();
    let details = document.details();
    let [created, changed] = document.dates();
    let encrypted = document.encrypted();
    let outline = document.outline();
    let seals = document.seals();
    let attachments = document.attachments();
    let first = (pages > 0).then(|| document.size_of(0));

    let mut text = vec![format!("File: {input}")];
    if !title.is_empty() {
        text.push(format!("Title: {title}"));
    }
    text.extend(
        details
            .iter()
            .map(|(name, value)| format!("{name}: {value}")),
    );
    text.push(format!(
        "Encrypted: {}",
        if encrypted { "yes" } else { "no" }
    ));
    for seal in &seals {
        text.push(format!("Signature: {}", seal.says()));
    }
    for name in attachments {
        text.push(format!("Attached file: {name}"));
    }
    let labels = document.labels();
    if !outline.is_empty() {
        text.push("Contents:".to_string());
        for heading in &outline {
            let indent = "  ".repeat(heading.depth + 1);
            let page = (heading.page).map_or(String::new(), |page| {
                format!(", p. {}", label(&labels, page))
            });
            text.push(format!("{indent}{}{page}", heading.title));
        }
    }
    let json = json!({
        "file": input,
        "title": (!title.is_empty()).then_some(&title),
        "pages": pages,
        "page_size": first.map(|size| json!({ "width": size.width, "height": size.height })),
        // Under the names a program reads, rather than the Information
        // window's words. The pages, the page size and the dates are given
        // above and below as numbers and dates.
        "details": (details.into_iter())
            .filter_map(|(name, value)| {
                let key = match name.as_str() {
                    "Author" => "author",
                    "Subject" => "subject",
                    "Keywords" => "keywords",
                    "Made with" => "creator",
                    "Written by" => "producer",
                    "PDF version" => "pdf_version",
                    _ => return None,
                };
                Some((key.to_string(), Value::String(value)))
            })
            .collect::<serde_json::Map<_, _>>(),
        "created": rfc3339(created),
        "changed": rfc3339(changed),
        "encrypted": encrypted,
        "signatures": seals.iter().map(|seal| json!({
            "signed": seal.filled, "when": rfc3339(seal.made), "reason": seal.reason,
            "certifies": seal.locks, "says": seal.says(),
        })).collect::<Vec<_>>(),
        "attachments": attachments,
        "outline": outline.iter().map(|heading| json!({
            "title": heading.title, "depth": heading.depth, "page": heading.page,
            "label": heading.page.map(|page| label(&labels, page)),
        })).collect::<Vec<_>>(),
    });
    Ok(Out::Data {
        text: text.join("\n"),
        json,
    })
}

/// Page `page` of `input` saved as a PNG at `out`, in the document's own
/// colours.
fn render_page(input: &str, page: &str, out: &str) -> Result<String, Failure> {
    new_file(out)?;
    let document = open(input)?;
    let pages = page_list(page, document.pages())?;
    let [page] = pages.as_slice() else {
        return Err(misused("render saves one page at a time."));
    };
    export::save_picture(&*document, page - 1, out, true).map_err(written)?;
    Ok(format!("Saved page {page} as {out}."))
}

/// Every page of every file in `inputs`, in order, written to `out`.
fn combine(out: &str, inputs: &[&str]) -> Result<String, Failure> {
    let mut sheets = Vec::new();
    for input in inputs {
        let pages = open(input)?.pages();
        sheets.extend((1..=pages).map(|page| sheet(input, page)));
    }
    write_new(&sheets, out)
}

/// The pages `wanted` names, of the file at `input`, written to `out`.
fn pages_of(input: &str, wanted: &str, out: &str) -> Result<String, Failure> {
    let count = open(input)?.pages();
    let sheets: Vec<arrange::Sheet> = (page_list(wanted, count)?.into_iter())
        .map(|page| sheet(input, page))
        .collect();
    write_new(&sheets, out)
}

/// Page `page` of `input`, as it is.
fn sheet(input: &str, page: usize) -> arrange::Sheet {
    arrange::Sheet {
        from: Some(input.to_string()),
        page,
        turn: 0,
    }
}

const FIELDS_LOST: &str = " The form fields could not be brought along.";
const FILES_LOST: &str = " The attached files were left out.";

fn write_new(sheets: &[arrange::Sheet], out: &str) -> Result<String, Failure> {
    new_file(out)?;
    let lost = arrange::assemble_new(None, sheets, arrange::Layout::One, out, &[], None)
        .map_err(written)?;
    let pages = sheets.len();
    let mut said = format!("Saved {pages} page{} as {out}.", plural(pages));
    if lost.links {
        said += " Some links led to pages that were left out, and lead nowhere now.";
    }
    if lost.fields {
        said += FIELDS_LOST;
    }
    if lost.files {
        said += FILES_LOST;
    }
    Ok(said)
}

/// Pages as a reader types them: "3", "1-4", "10-" (to the end), joined by
/// commas, numbered from 1. Answers the page numbers in the order given.
fn page_list(wanted: &str, count: usize) -> Result<Vec<usize>, Failure> {
    // A page that is not a number is a mistake in the command, and a page
    // the document does not have is a failure of it.
    let number = |text: &str| -> Result<usize, Failure> {
        match text.trim().parse::<usize>() {
            Ok(page) if (1..=count).contains(&page) => Ok(page),
            Ok(_) => {
                Err(format!("\"{text}\" is not a page of this document, which has {count}.").into())
            }
            Err(_) => Err(misused(format!("\"{text}\" is not a page number."))),
        }
    };
    let mut pages = Vec::new();
    for part in wanted.split(',') {
        match part.split_once('-') {
            Some((first, last)) => {
                let first = number(first)?;
                let last = if last.trim().is_empty() {
                    count
                } else {
                    number(last)?
                };
                if first > last {
                    return Err(misused(format!("\"{part}\" runs backwards.")));
                }
                pages.extend(first..=last);
            }
            None => pages.push(number(part)?),
        }
    }
    Ok(pages)
}

/// Each chapter of `input` written to `folder` as a file of its own, named
/// as the reader names them: its number and its title. A page where one
/// chapter ends and the next begins goes into both files.
fn split_at_chapters(input: &str, folder: &str) -> Result<String, Failure> {
    let document = open(input)?;
    let chapters = arrange::chapters(&document.outline(), document.pages());
    if chapters.len() < 2 {
        return Err(format!("{input} has no chapters in its contents to split at.").into());
    }
    let cuts = arrange::cuts(&*document, chapters.clone());
    document.release();
    let digits = chapters.len().to_string().len();
    let parts: Vec<(Vec<arrange::Sheet>, std::path::PathBuf, &str)> = (chapters.iter().enumerate())
        .map(|(at, chapter)| {
            let mut pages = chapter.pages.clone();
            if let Some((_, first, true)) = cuts.get(at + 1) {
                pages.push(*first);
            }
            let sheets = pages.into_iter().map(|page| sheet(input, page)).collect();
            let mut title = arrange::file_safe(&chapter.title);
            if title.is_empty() {
                title = "Chapter".into();
            }
            let name = format!("{:0digits$}-{title}.pdf", at + 1);
            let to = std::path::Path::new(folder).join(name);
            (sheets, to, chapter.title.as_str())
        })
        .collect();
    if let Some((_, taken, _)) = parts
        .iter()
        .find(|(_, to, _)| to.symlink_metadata().is_ok())
    {
        new_file(&taken.to_string_lossy())?;
    }
    std::fs::create_dir_all(folder).map_err(|e| format!("{folder}: {e}"))?;
    let mut lost = arrange::Lost::default();
    for (made, (sheets, to, title)) in parts.iter().enumerate() {
        let to = to.to_string_lossy();
        match arrange::assemble_new(None, sheets, arrange::Layout::One, &to, &[], Some(title)) {
            Ok(left) => lost |= left,
            // No half of the set is left behind.
            Err(said) => {
                for (_, done, _) in &parts[..made] {
                    let _ = std::fs::remove_file(done);
                }
                return Err(written(said));
            }
        }
    }
    let count = parts.len();
    let mut said = format!("Saved {count} chapters in {folder}.");
    if lost.links {
        said += " Some links led to other chapters, and lead nowhere now.";
    }
    if lost.fields {
        said += FIELDS_LOST;
    }
    if lost.files {
        said += FILES_LOST;
    }
    Ok(said)
}

/// Every mark in `input`, with the words under it and its comment,
/// and then every note another program left, each under its page.
fn list_annotations(input: &str) -> Result<Out, Failure> {
    let document = open(input)?;
    let labels = document.labels();
    let mut marks = document.markup();
    marks.sort_by(|a, b| {
        let begins = a.begins().partial_cmp(&b.begins());
        a.page
            .cmp(&b.page)
            .then(begins.unwrap_or(std::cmp::Ordering::Equal))
    });
    let (mut out, mut listed) = (Vec::new(), Vec::new());
    for mark in &marks {
        use markup::Style;
        let kind = mark.style.kind();
        let quote = markup::quote_of(&document.text_of(mark.page - 1), mark);
        let made = mark
            .made
            .map(|made| made.local().format("%-d %b %Y").to_string());
        let page = label(&labels, mark.page);
        let mut cite = vec![format!("p. {page}")];
        if mark.style != Style::Highlight {
            cite.push(kind.to_string());
        }
        cite.push(mark.color.clone());
        cite.extend(made.clone());
        let mut block = cite.join(" · ");
        if let Some(quote) = &quote {
            block += &format!("\n“{quote}”");
        }
        if !mark.note.is_empty() {
            block += &format!("\n{}", mark.note);
        }
        out.push(block);
        listed.push(json!({
            "kind": kind, "page": mark.page, "label": page, "color": mark.color,
            "created": rfc3339(mark.made), "quote": quote, "comment": mark.note,
        }));
    }
    for index in 0..document.pages() {
        for note in document
            .notes_of(index)
            .into_iter()
            // Every note but a highlight's comment, which is listed with
            // its highlight, as the reader's own export lists them.
            .filter(|note| !note.marked)
        {
            let page = label(&labels, index + 1);
            let cite = [format!("p. {page}"), note.by.clone(), note.when.clone()];
            let cite: Vec<&str> = (cite.iter().map(String::as_str))
                .filter(|part| !part.is_empty())
                .collect();
            // A note with no words is listed by where it is and who left
            // it, since a clean copy takes it out too.
            let words = match note.text.is_empty() {
                true => "(no words)".to_string(),
                false => note.text.clone(),
            };
            out.push(format!("{}\n{words}", cite.join(" · ")));
            listed.push(json!({
                "kind": if note.boxed { "text box" } else { "note" }, "page": index + 1, "label": page, "author": (!note.by.is_empty()).then_some(&note.by),
                "created": rfc3339(note.dates[0]), "changed": rfc3339(note.dates[1]),
                "text": note.text,
            }));
        }
    }
    let text = match out.is_empty() {
        true => format!("{input} has no highlights or notes."),
        false => out.join("\n\n"),
    };
    Ok(Out::Data {
        text,
        json: json!({ "file": input, "annotations": listed }),
    })
}

/// A copy of `input` without the annotations `leaving` names, as `out`.
fn remove_annotations(input: &str, out: &str, leaving: markup::Leaving) -> Result<String, Failure> {
    new_file(out)?;
    // Opened first, so that a missing or locked document has its own exit
    // code and words, as in every other command.
    open(input)?.release();
    match markup::copy_without(input, out, leaving, true, None).map_err(written)? {
        0 => Ok(format!(
            "{input} has nothing to remove, so no copy was saved."
        )),
        count => Ok(format!(
            "Saved a copy without {count} annotation{} as {out}.",
            plural(count)
        )),
    }
}

/// The colour a finding is highlighted in when it names none: the first
/// colour of the reader's own palette, Soft.
const FINDING_COLOUR: &str = "#f7df8b";

/// A copy of `input` as `out`, with every passage that `findings`, a JSON
/// file, quotes highlighted, and its comment on the highlight. A passage
/// that is not found is said, and the copy is saved with the rest; when
/// none is found, no copy is saved.
fn add_annotations(input: &str, findings: &str, out: &str) -> Result<Out, Failure> {
    new_file(out)?;
    let read = std::fs::read_to_string(findings).map_err(|e| Failure {
        code: UNREADABLE,
        said: format!("{findings}: {e}"),
    })?;
    let listed: Value = serde_json::from_str(&read).map_err(|e| Failure {
        code: UNREADABLE,
        said: format!("{findings} is not JSON: {e}"),
    })?;
    let Some(listed) = listed.as_array() else {
        return Err(misused(format!(
            "{findings} is not a list. It needs to be a list of findings, each with a quote."
        )));
    };
    // Every finding is read before the document is, so that a mistake in
    // the tenth is said before any work is done.
    let mut wanted = Vec::with_capacity(listed.len());
    for (at, finding) in listed.iter().enumerate() {
        let number = at + 1;
        let field = |name: &str| finding.get(name).filter(|value| !value.is_null());
        let text = |name: &str| -> Result<Option<&str>, Failure> {
            match field(name) {
                None => Ok(None),
                Some(value) => value
                    .as_str()
                    .map(Some)
                    .ok_or_else(|| misused(format!("Finding {number}: its {name} is not text."))),
            }
        };
        let quote = text("quote")?.filter(|quote| !search::folded(quote).is_empty());
        let Some(quote) = quote else {
            return Err(misused(format!("Finding {number} has no quote.")));
        };
        let page = match field("page") {
            None => None,
            Some(page) => match page.as_u64() {
                Some(page) if page >= 1 => Some(page as usize),
                _ => {
                    return Err(misused(format!(
                        "Finding {number}: its page is not a number from 1."
                    )))
                }
            },
        };
        let comment = text("comment")?.unwrap_or("");
        let color = text("color")?.unwrap_or(FINDING_COLOUR);
        if moonowl_core::palette::read_colour(color).is_none() {
            return Err(misused(format!(
                "Finding {number}: {color} is not a colour. Give it as #rrggbb."
            )));
        }
        wanted.push((quote, page, comment, color));
    }
    let document = open(input)?;
    let pages = document.pages();
    if let Some((at, (_, Some(page), ..))) =
        (wanted.iter().enumerate()).find(|(_, (_, page, ..))| page.is_some_and(|page| page > pages))
    {
        return Err(format!(
            "Finding {}: {input} has no page {page}. It has {pages}.",
            at + 1
        )
        .into());
    }
    // Each page is read once, however many quotes are looked for on it.
    let texts: Vec<render::PageText> = (0..pages).map(|index| document.text_of(index)).collect();
    let labels = document.labels();
    document.release();
    let (mut marks, mut lines, mut found) = (Vec::new(), Vec::new(), Vec::new());
    for (at, (quote, page, comment, color)) in wanted.iter().enumerate() {
        let place = search::find_quote(pages, |index| &texts[index], page.unwrap_or(1), quote);
        match place {
            Some((page, quads)) => {
                found.push(json!({
                    "quote": quote, "page": page, "label": label(&labels, page),
                }));
                marks.push((
                    page,
                    quads,
                    color.to_string(),
                    comment.to_string(),
                    markup::Style::Highlight,
                ));
            }
            None => {
                lines.push(format!("Not found: finding {}, “{quote}”.", at + 1));
                found.push(json!({ "quote": quote, "page": null, "label": null }));
            }
        }
    }
    let count = marks.len();
    let copy = match count {
        0 => None,
        _ => {
            copy_new(input, out)?;
            if let Err(why) = markup::add_each(out, &marks, "") {
                let _ = std::fs::remove_file(out);
                return Err(written(why));
            }
            Some(out)
        }
    };
    let said = match copy {
        None => format!("None of the passages quoted is in {input}, so no copy was saved."),
        Some(out) => format!(
            "Highlighted {count} of {} finding{} in {out}.",
            wanted.len(),
            plural(wanted.len())
        ),
    };
    lines.insert(0, said);
    Ok(Out::Data {
        text: lines.join("\n"),
        json: json!({
            "file": input, "copy": copy, "highlighted": count, "findings": found,
        }),
    })
}

/// `input` copied to `out`, which must not exist, even if a file appears
/// there while the command works.
fn copy_new(input: &str, out: &str) -> Result<(), Failure> {
    let mut from = std::fs::File::open(input).map_err(|e| format!("{input}: {e}"))?;
    let mut to = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(out)
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::AlreadyExists => Failure {
                code: EXISTS,
                said: format!("{out} already exists."),
            },
            _ => format!("{out}: {e}").into(),
        })?;
    if let Err(e) = std::io::copy(&mut from, &mut to) {
        let _ = std::fs::remove_file(out);
        return Err(format!("{out}: {e}").into());
    }
    Ok(())
}

/// `a` and `b` compared word by word, and the report saved as `out`.
fn compare_into(a: &str, b: &str, out: &str) -> Result<String, Failure> {
    new_file(out)?;
    let (there, here) = (open(a)?, open(b)?);
    let (changes, bare) = compare::compare_until(&*here, &*there, &Default::default())?;
    let (mut there_file, mut here_file) = (report::File::of(&*there), report::File::of(&*here));
    [here_file.bare, there_file.bare] = bare;
    there.release();
    here.release();
    let lacking = report::save(report::Asked {
        there: there_file,
        here: here_file,
        changes: changes.clone(),
        colours: report::COLOURS,
        to: out.to_string(),
        new: true,
    })
    .map_err(written)?;
    let count = changes.len();
    let nothing = compare::nothing_to_compare(bare[0], bare[1]);
    let bare = compare::bare_said((b, bare[0]), (a, bare[1]));
    let bare = bare.map_or(String::new(), |said| said + " ");
    let found = match count {
        _ if nothing => String::new(),
        0 => format!("No differences found. {} ", compare::MAY_DIFFER),
        n => format!("{n} difference{}. ", plural(n)),
    };
    Ok(format!(
        "{found}{bare}Saved the comparison as {out}{}",
        lacking.said()
    ))
}

/// `moonowl ocr`: the files and folders named, and where each copy goes.
/// A copy is called `IN-searchable.pdf`, the name the reader suggests,
/// beside its file or in the folder `--into` names, unless `--to` names
/// the copy of a single file.
fn ocr_command(args: &[&str]) -> Result<String, Failure> {
    // One of several files, recognised by a copy of this program that
    // `recognise_all` started.
    if let [ALONE, "--", input, out] = args {
        return recognise(input, out, true);
    }
    let (mut inputs, mut to, mut into, mut skip) = (Vec::new(), None, None, false);
    let mut options = true;
    let mut given = args.iter().copied();
    // The word after an option that takes one, which is not another option.
    fn value<'a>(
        given: &mut impl Iterator<Item = &'a str>,
        said: &str,
    ) -> Result<&'a str, Failure> {
        (given.next())
            .filter(|value| !value.starts_with("--"))
            .ok_or_else(|| misused(said))
    }
    while let Some(arg) = given.next() {
        match arg {
            path if !options => inputs.extend(pdfs_in(path)?),
            "--" => options = false,
            "--to" if to.is_some() => return Err(misused("--to is given twice.")),
            "--into" if into.is_some() => return Err(misused("--into is given twice.")),
            "--to" => to = Some(value(&mut given, "--to needs the name of the copy.")?),
            "--into" => into = Some(value(&mut given, "--into needs a folder.")?),
            "--skip-existing" => skip = true,
            flag if flag.starts_with('-') => {
                return Err(misused(format!("{flag} is not an option of ocr.")))
            }
            path => inputs.extend(pdfs_in(path)?),
        }
    }
    // A file named twice, or under two spellings, is recognised once.
    let mut named = std::collections::HashSet::new();
    inputs.retain(|input| {
        named.insert(std::fs::canonicalize(input).unwrap_or_else(|_| input.into()))
    });
    // macOS and Windows do not tell names apart by case.
    let key = |name: &str| match cfg!(any(target_os = "macos", target_os = "windows")) {
        true => name.to_lowercase(),
        false => name.to_string(),
    };
    // A copy an earlier run made, named beside its file, as a folder or a
    // shell's `*.pdf` names both, is not recognised again. The two are
    // compared as the file system names them, as duplicates are above.
    let base = |input: &str| {
        let path = std::fs::canonicalize(input).unwrap_or_else(|_| input.into());
        key(&path.with_extension("").to_string_lossy())
    };
    let bases: std::collections::HashSet<String> = inputs.iter().map(|input| base(input)).collect();
    let named = inputs.len();
    inputs.retain(|input| {
        let base = base(input);
        !(base.strip_suffix("-searchable")).is_some_and(|original| bases.contains(original))
    });
    let copies = match named - inputs.len() {
        0 => String::new(),
        1 => "Passed over 1 file that is the copy of another file named.".into(),
        n => format!("Passed over {n} files that are the copies of other files named."),
    };
    if inputs.is_empty() {
        return Err(misused("Name the files or folders to recognise."));
    }
    if to.is_some() && (into.is_some() || inputs.len() > 1) {
        return Err(misused(
            "--to names the copy of one file. For several, use --into FOLDER.",
        ));
    }
    let jobs: Vec<(String, String)> = (inputs.into_iter())
        .map(|input| {
            let beside = arrange::beside(&input, "searchable");
            let out = match (to, into) {
                (Some(to), _) => to.to_string(),
                (None, Some(folder)) => {
                    let name = std::path::Path::new(&beside)
                        .file_name()
                        .unwrap_or_default();
                    std::path::Path::new(folder)
                        .join(name)
                        .to_string_lossy()
                        .into_owned()
                }
                (None, None) => beside,
            };
            (input, out)
        })
        .collect();
    let mut taken = std::collections::HashSet::new();
    if let Some((_, out)) = jobs.iter().find(|(_, out)| !taken.insert(key(out))) {
        return Err(misused(format!("Two files would both be saved as {out}.")));
    }
    if let Some(folder) = into {
        std::fs::create_dir_all(folder).map_err(|e| format!("{folder}: {e}"))?;
    }
    let count = jobs.len();
    let jobs: Vec<(String, String)> = (jobs.into_iter())
        .filter(|(_, out)| !(skip && std::path::Path::new(out).symlink_metadata().is_ok()))
        .collect();
    let skipped = match count - jobs.len() {
        0 => String::new(),
        1 => "Skipped 1 file that has a copy already.".into(),
        n => format!("Skipped {n} files that have a copy already."),
    };
    let said = match jobs.as_slice() {
        [] => Ok(String::new()),
        [(input, out)] => recognise(input, out, false),
        _ => recognise_all(&jobs),
    };
    let also = [copies, skipped]
        .into_iter()
        .filter(|line| !line.is_empty());
    let also = also.collect::<Vec<_>>().join("\n");
    let said = said.map_err(|why| match also.is_empty() {
        true => why,
        false => Failure {
            said: format!("{}\n{also}", why.said),
            ..why
        },
    })?;
    Ok([said, also]
        .into_iter()
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n"))
}

/// The PDFs `path` names: the file itself, or every PDF directly in a
/// folder, in order of name. A file whose name is not valid Unicode is
/// passed over, and said.
fn pdfs_in(path: &str) -> Result<Vec<String>, String> {
    let folder = std::path::Path::new(path);
    if !folder.is_dir() {
        return Ok(vec![path.to_string()]);
    }
    let entries = std::fs::read_dir(folder).map_err(|e| format!("{path}: {e}"))?;
    let mut found: Vec<String> = (entries.flatten())
        .map(|entry| entry.path())
        .filter(|file| file.is_file())
        .filter(|file| {
            file.extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("pdf"))
        })
        // Hidden files, such as the `._` files macOS leaves on other disks.
        .filter(|file| {
            !(file.file_name()).is_some_and(|name| name.to_string_lossy().starts_with('.'))
        })
        .filter_map(|file| match file.to_str() {
            Some(name) => Some(name.to_string()),
            None => {
                say(&format!(
                    "moonowl: passing over {}, whose name is not valid Unicode.",
                    file.display()
                ));
                None
            }
        })
        .collect();
    found.sort();
    if found.is_empty() {
        return Err(format!("{path} has no PDFs in it."));
    }
    Ok(found)
}

/// A copy of `input` with the words on its scanned pages written in, as
/// `out`. `alone` is for one file of several, which reads one page at a
/// time, since the other files use the other cores.
fn recognise(input: &str, out: &str, alone: bool) -> Result<String, Failure> {
    new_file(out)?;
    let document = open(input)?;
    if let Some(refused) = ocr::refused(&*document) {
        return Err(format!("{input}: {refused}").into());
    }
    let read = document.stamp();
    let found = match alone {
        true => ocr::recognise_alone(&*document, &Default::default()),
        false => ocr::recognise(&*document, &Default::default()),
    }
    .map_err(|why| format!("{input}: {why}"))?;
    document.release();
    let pages = (found.pages.iter())
        .filter(|(_, words)| !words.is_empty())
        .count();
    // A copy with pages missing is not saved, so that running the command
    // again, with --skip-existing too, tries those pages again.
    if found.failed > 0 {
        let n = found.failed;
        return Err(format!(
            "{input}: {n} page{} could not be read, so no copy was saved.",
            plural(n)
        )
        .into());
    }
    if pages == 0 {
        return Ok(format!("{input}: {}", ocr::nothing_found(&found)));
    }
    ocr::write(input, read, &found.pages, out, true)
        .map_err(|why| written(format!("{input}: {why}")))?;
    Ok(format!(
        "Recognised text on {pages} page{}, saved as {out}.",
        plural(pages)
    ))
}

/// This program, to start copies of. On Linux that is /proc/self/exe,
/// which still names it after an install replaces its file during a long
/// run; the name the file had would then be "moonowl (deleted)".
fn this_program() -> std::io::Result<std::path::PathBuf> {
    match std::path::Path::new("/proc/self/exe") {
        linux if cfg!(target_os = "linux") && linux.exists() => Ok(linux.to_path_buf()),
        _ => std::env::current_exe(),
    }
}

/// Said to a copy of this program to recognise one file of several.
const ALONE: &str = "--one-of-several";

/// Each file of `jobs` recognised into its copy by a copy of this program
/// of its own, as many at once as the machine has cores, up to four, since
/// each holds its file in memory several times while it writes. Processes rather
/// than threads, because pdfium answers one call at a time in each
/// process. What each copy says is passed on as it finishes.
fn recognise_all(jobs: &[(String, String)]) -> Result<String, Failure> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let program = this_program().map_err(|e| format!("this program: {e}"))?;
    let at_once = std::thread::available_parallelism()
        .map_or(1, |cores| cores.get())
        .clamp(1, 4);
    // The exit code of each copy that failed.
    let (next, failed) = (AtomicUsize::new(0), std::sync::Mutex::new(Vec::new()));
    let fail = |code: u8| failed.lock().unwrap_or_else(|e| e.into_inner()).push(code);
    std::thread::scope(|scope| {
        for _ in 0..at_once.min(jobs.len()) {
            scope.spawn(|| {
                while let Some((input, out)) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                    // Each copy reads one page at a time, and the files
                    // use the cores between them, so each Tesseract it
                    // starts uses one thread.
                    let ran = std::process::Command::new(&program)
                        // After `--`, a file named `-h` is not a question.
                        .args(["ocr", ALONE, "--", input, out])
                        .env("OMP_THREAD_LIMIT", "1")
                        .output();
                    match ran {
                        Ok(ran) => {
                            // Not `put`: a reader that has stopped, as
                            // `head` does, must not end this process while
                            // copies of it are still writing.
                            use std::io::Write;
                            let _ = std::io::stdout().lock().write_all(&ran.stdout);
                            let _ = std::io::stderr().lock().write_all(&ran.stderr);
                            if !ran.status.success() {
                                let code = ran.status.code().and_then(|c| u8::try_from(c).ok());
                                // A copy that panicked exits with 101, which
                                // is not one of the codes SKILL.md lists.
                                fail(
                                    code.filter(|c| (FAILED..=EXISTS).contains(c))
                                        .unwrap_or(FAILED),
                                );
                            }
                        }
                        Err(e) => {
                            say(&format!("moonowl: {input}: {e}"));
                            fail(FAILED);
                        }
                    }
                }
            });
        }
    });
    // Failures of one kind keep its exit code, and mixed ones are 1.
    let failed = failed.into_inner().unwrap_or_else(|e| e.into_inner());
    match failed.first() {
        None => Ok(String::new()),
        Some(&code) => Err(Failure {
            code: match failed.iter().all(|&c| c == code) {
                true => code,
                false => FAILED,
            },
            said: "Some files were not recognised.".into(),
        }),
    }
}

fn synctex_inverse(pdf: &str, page: &str, x: &str, y: &str) -> Result<String, Failure> {
    there(pdf)?;
    let number = |text: &str, what: &str| -> Result<f64, Failure> {
        (text.parse::<f64>().ok().filter(|n| n.is_finite()))
            .ok_or_else(|| misused(format!("\"{text}\" is not a number for {what}.")))
    };
    let page = match page.parse::<usize>() {
        // A page the document does not have, as in every other command.
        Ok(0) => {
            return Err(Failure {
                code: FAILED,
                said: "\"0\" is not a page of this document: pages are numbered from 1.".into(),
            })
        }
        Ok(page) => page,
        Err(_) => return Err(misused(format!("\"{page}\" is not a page number."))),
    };
    let (file, line) = synctex::line_at(pdf, page, number(x, "x")?, number(y, "y")?)?;
    Ok(format!("{}:{line}", file.display()))
}

/// Refuses a document that is not there with the code for a file that
/// cannot be read. SyncTeX reads only the file beside it, which would
/// otherwise be all that is said to be missing.
fn there(pdf: &str) -> Result<(), Failure> {
    std::fs::metadata(pdf).map(drop).map_err(|e| Failure {
        code: UNREADABLE,
        said: format!("{pdf}: {e}"),
    })
}

fn synctex_forward(pdf: &str, tex: &str, line: &str) -> Result<String, Failure> {
    there(pdf)?;
    let line: u32 = line
        .parse()
        .map_err(|_| misused(format!("\"{line}\" is not a line number.")))?;
    match synctex::place_of(pdf, tex, line)? {
        Some((page, x, y)) => Ok(format!("page {page} at {x:.1} {y:.1}")),
        None => Err(format!("Line {line} of {tex} made nothing in {pdf}.").into()),
    }
}

fn plural(count: usize) -> &'static str {
    if count == 1 {
        ""
    } else {
        "s"
    }
}

#[cfg(test)]
mod tests {
    use super::page_list;

    /// **A write refused because its file appeared meanwhile exits with
    /// 5**, as a file there from the start does. Any other failure exits
    /// with 1, even when a file is at the name afterwards, as one is when
    /// the other process wrote it and was then ended.
    #[test]
    fn a_file_that_appeared_while_writing_is_said_as_one() {
        let dir = std::env::temp_dir().join(format!("moonowl-cli-appeared-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("out.pdf");
        let refused = moonowl_core::config::atomic_write_with(&out, true, &mut |file| {
            std::fs::write(&out, b"meanwhile")?;
            std::io::Write::write_all(file, b"ours")
        })
        .unwrap_err();
        assert_eq!(super::written(refused).code, super::EXISTS);
        let other = dir.join("other.pdf");
        let failed = moonowl_core::config::atomic_write_with(&other, true, &mut |_| {
            std::fs::write(&other, b"theirs")?;
            Err(std::io::Error::other("ended"))
        })
        .unwrap_err();
        assert_eq!(super::written(failed).code, super::FAILED);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Three chapters. The first ends above the second's heading on page 3,
    /// so page 3 is in both files. The third begins under nothing but the
    /// running head on page 5, so page 5 is in its file alone.
    #[test]
    fn a_document_is_split_at_its_chapters() {
        let book = moonowl_core::fixture::midpage_chapters_pdf();
        let folder = std::env::temp_dir().join(format!("moonowl-cli-split-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let said = super::split_at_chapters(&book, folder.to_str().unwrap()).unwrap();
        assert!(said.starts_with("Saved 3 chapters"), "{said}");
        let pages = |name: &str| {
            moonowl_core::render::open(folder.join(name).to_str().unwrap())
                .unwrap()
                .pages()
        };
        assert_eq!(
            [
                pages("1-Opening.pdf"),
                pages("2-Middle.pdf"),
                pages("3-End.pdf")
            ],
            [3, 2, 2]
        );
        // A second time, nothing is written over.
        let again = super::split_at_chapters(&book, folder.to_str().unwrap()).unwrap_err();
        assert_eq!(again.code, super::EXISTS, "{again:?}");
        // A link counts as a file, even when what it names is gone, and is
        // found before anything is written.
        #[cfg(unix)]
        {
            std::fs::remove_dir_all(&folder).unwrap();
            std::fs::create_dir_all(&folder).unwrap();
            std::os::unix::fs::symlink(folder.join("gone.pdf"), folder.join("2-Middle.pdf"))
                .unwrap();
            let refused = super::split_at_chapters(&book, folder.to_str().unwrap()).unwrap_err();
            assert!(
                refused.said.ends_with("2-Middle.pdf already exists."),
                "{refused:?}"
            );
            assert!(!folder.join("1-Opening.pdf").exists());
        }
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn pages_are_read_as_a_reader_types_them() {
        assert_eq!(page_list("1-3,7,9-", 10), Ok(vec![1, 2, 3, 7, 9, 10]));
        assert_eq!(page_list(" 2 ", 10), Ok(vec![2]));
        assert!(page_list("0", 10).is_err());
        assert!(page_list("11", 10).is_err());
        assert!(page_list("5-3", 10).is_err());
    }
}
