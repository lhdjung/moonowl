//! The website's generated data: what the docs say that the app also says.
//!
//! The keyboard reference on the website is drawn from `site/data/keys.toml`,
//! and this test writes that file from the keymap. If the file is out of
//! date, the test fails. Run it again with `MOONOWL_WRITE_SITE=1` to rewrite
//! the file, and commit the result.

use moonowl::keymap::{default_keys, describe_binding, every, GROUPS};
use toml::{Table, Value};

const KEYS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/site/data/keys.toml");

fn shown(keys: Vec<&str>, mac: bool) -> Value {
    Value::Array(
        keys.into_iter()
            .map(|binding| Value::String(describe_binding(binding, mac)))
            .collect(),
    )
}

/// Every action in the order the Keyboard page shows it, grouped, with its
/// default keys as a Mac shows them and as Windows and Linux show them.
fn keys_toml() -> String {
    let groups = GROUPS
        .iter()
        .map(|group| {
            let actions = every()
                .filter(|spec| spec.group == *group)
                .map(|spec| {
                    let mut row = Table::new();
                    row.insert("action".into(), spec.id.as_str().into());
                    row.insert("label".into(), spec.label.into());
                    row.insert("mac".into(), shown(default_keys(spec, true), true));
                    row.insert("other".into(), shown(default_keys(spec, false), false));
                    Value::Table(row)
                })
                .collect();
            let mut table = Table::new();
            table.insert("name".into(), group.as_str().into());
            table.insert("action".into(), Value::Array(actions));
            Value::Table(table)
        })
        .collect();
    let mut root = Table::new();
    root.insert("group".into(), Value::Array(groups));
    format!(
        "# Written by tests/site.rs from src/keymap.rs. Do not edit it by hand:\n\
         # run `MOONOWL_WRITE_SITE=1 cargo test --test site` instead.\n\n{}",
        toml::to_string(&root).expect("the table serialises")
    )
}

#[test]
fn the_keyboard_reference_matches_the_keymap() {
    let fresh = keys_toml();
    if std::env::var_os("MOONOWL_WRITE_SITE").is_some() {
        std::fs::write(KEYS, &fresh).expect("site/data/keys.toml is writable");
        return;
    }
    let written = std::fs::read_to_string(KEYS).unwrap_or_default();
    assert!(
        written == fresh,
        "site/data/keys.toml is out of date. Run `MOONOWL_WRITE_SITE=1 cargo test --test site`."
    );
}
