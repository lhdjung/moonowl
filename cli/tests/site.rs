//! The website's page about the command line, `site/content/docs/command-line.md`,
//! ends with the usage that `moonowl --help` prints, read from
//! `site/data/cli-usage.txt`. This test writes that file and fails when it
//! is out of date. Run it again with `MOONOWL_WRITE_SITE=1` to rewrite the
//! file, and commit the result.
//!
//! It also fails when the page does not mention a command or an option
//! that the usage lists, so that every one of them is described in words.

const USAGE_FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../site/data/cli-usage.txt");
const PAGE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../site/content/docs/command-line.md"
);

fn usage() -> String {
    let ran = std::process::Command::new(env!("CARGO_BIN_EXE_moonowl-cli"))
        .arg("--help")
        .output()
        .unwrap();
    assert!(ran.status.success());
    String::from_utf8(ran.stdout).unwrap()
}

#[test]
fn the_usage_on_the_website_is_the_tools_own() {
    let fresh = usage();
    if std::env::var_os("MOONOWL_WRITE_SITE").is_some() {
        std::fs::write(USAGE_FILE, &fresh).expect("site/data/cli-usage.txt is writable");
        return;
    }
    let written = std::fs::read_to_string(USAGE_FILE).unwrap_or_default();
    assert!(
        written == fresh,
        "site/data/cli-usage.txt is out of date. \
         Run `MOONOWL_WRITE_SITE=1 cargo test -p moonowl-cli --test site`."
    );
}

#[test]
fn the_website_describes_every_command_and_option() {
    let usage = usage();
    let page = std::fs::read_to_string(PAGE).unwrap();
    // Each command as the usage writes it, such as `moonowl annotations
    // add`, and each option, such as `--whole-words`.
    let commands = (usage.lines())
        .filter_map(|line| line.trim_start().strip_prefix("moonowl "))
        .map(|rest| {
            let words: Vec<&str> = rest.split_whitespace().collect();
            match words[..] {
                ["annotations", which, ..] => format!("moonowl annotations {which}"),
                [command, ..] => format!("moonowl {command}"),
                [] => unreachable!(),
            }
        });
    let options = (usage.split(|c: char| c.is_whitespace() || c == '|'))
        .filter(|word| word.starts_with("--") && word.len() > 2)
        .map(|word| {
            word.trim_end_matches(|c: char| !c.is_alphanumeric())
                .to_string()
        });
    let missing: Vec<String> = (commands.chain(options))
        .filter(|name| !page.contains(name.as_str()))
        .collect();
    assert!(
        missing.is_empty(),
        "command-line.md does not describe {missing:?}"
    );
}
