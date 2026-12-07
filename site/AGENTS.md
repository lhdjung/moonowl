# Moonowl's website and docs

This folder is the website: a landing page with the downloads, and the
documentation. Zola builds it into static HTML, and `.github/workflows/site.yml`
publishes it on GitHub Pages whenever `site/` changes on `main`.

The brief at the top of the repository's `AGENTS.md`, everything above its
first horizontal rule, applies here too. The site should feel like the app:
calm, friendly and open, with no clutter, nothing that moves unless the
reader acts, and no capitals, small caps or italics used for decoration.

## Layout

```
zola.toml                  the site's settings, including the repository URL
content/_index.md          the landing page's words
content/docs/_index.md     the docs' overview; pages are ordered by `weight`
content/docs/*.md          one page per task
templates/base.html        the bar along the top and the footer
templates/index.html       the landing page: hero, download button, downloads
templates/docs.html        every docs page and the overview, with the page list
templates/components.html  `keys`, the keyboard tables
data/keys.toml             generated; never edit it by hand
static/style.css           all of the CSS
static/owl.svg             a copy of icons/app-icon.svg
static/images/themes/      the landing page's four theme screenshots, as WebP
```

## Rules

- **What the app already knows is generated, never copied.**
  `data/keys.toml` is written by `tests/site.rs` from `src/keymap.rs`, and
  the test fails when the file is out of date. After changing the keymap,
  run `MOONOWL_WRITE_SITE=1 cargo test --test site` and commit the result.
  Anything else the app can state, such as the list of themes or the CLI's
  options, should be generated the same way when a page needs it.
- **A commit that changes a feature updates its docs page** in the same
  commit, if a page describes it.
- **Every word a page quotes from the interface is checked against the
  source.** A menu item, button or setting is named exactly as the app
  spells it. Find the string in `src/` before writing it down.
- **Pages describe tasks**, such as "Boxing in a figure", not menus or
  modules. Give each step the reader takes, and give both platforms' keys:
  "⌘Z (Ctrl+Z on Windows and Linux)".
- **Writing follows the repository's Writing section**: plain, natural
  English in whole sentences, with no metaphors and no marketing language.
- **No frameworks, web fonts, trackers or analytics.** The pages use the
  app's own system font stack and the colours of Moonowl Light. The site has
  no dark mode of its own: that is left to the browser, or to an extension
  such as Dark Reader. JavaScript is used only to put
  the visitor's own system on the download button, and everything works
  without it.
- **The download links never name a version.** They point at
  `releases/latest/download/<file>`, and the file names are the ones
  `bundle.yml` gives the release assets. If a name changes there, change it
  in `templates/index.html` as well.
- **Images are WebP**, at most 1800 pixels wide, with `width` and `height`
  set so that the page does not jump while they load.

## Zola 0.23 and Tera 2

The workflow pins Zola 0.23.6 by version and checksum. That version uses
Tera 2, which differs from most Zola examples online:

- There are no shortcodes. A page calls a component from
  `templates/components.html` with `{{ <name /> }}`.
- A component's output goes through Markdown. A line indented by four
  spaces becomes a code block, so a component writes its HTML without
  indentation and without blank lines inside an element.
- A template that extends another may contain only `extends`, `block` and
  `component` at its top level. Put any `set` inside a block.
- Components see only the arguments they are given, but `load_data` and the
  other global functions work in them.

## Running it

Install Zola 0.23.6, then run `zola serve` in this folder and open the address
it prints. `zola build` writes the site into `public/`, which git ignores.

GitHub Pages must be set to deploy from GitHub Actions (in the repository's
settings, under Pages), or the workflow builds the site and cannot publish it.
