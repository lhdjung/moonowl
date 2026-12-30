# Moonowl, a smooth reading experience

Note: everything down to the horizontal rule describes what the project SHOULD be like. Below it, "Architecture of the built app" describes what it currently is.

## General
Moonowl is a PDF reader written in Rust, drawn by Dioxus Native rather than
by a webview. Cross-plattform, ergonomic, with a calm UI, and efficient: fast with no lags, little memory and CPU consumption, and a small binary.

Importantly, all settings are preserved throughout sessions, and all of them are independent of each other: changing one setting does not change any other setting.

## UI
The UI is clean and sleek. It is close to full-screen by default. In particular, the app should reserve much or most or all of the vertical axis for the document, as there is likely more room to the sides. No clunky or overbearing UI covers the document. However, true full-screen – no UI elements at all – is easily toggleable, and leaving it should be at least as easy and obvious.

Page progression is continuous scrolling by default, and it's a strong default: it changes only when the user chooses another mode in a menu or in Settings, never through a shortcut, because continuous scrolling is so much better than the alternatives, and hitting such a keybind by accident would be frustrating.

There is no clutter in the UI. All elements are nice, modern, polished, and look straight out of professional web design. However, they should not have the typical vibe coded look, i.e., small caps (or caps in general), italics, exotic fonts, and a kind of dead, technical, sterile look. Two exceptions: the start screen's hint, "Or drop a PDF here", is italic, and the decorative title, which is off by default, is set in the capitals of Cinzel Decorative. On the contrary, the look should be friendly and open; fresh and lively but in a subtle way.

UI elements might include symbols but they are definitely not just symbols, and not just tiny symbols. For each element, a combination of one symbol and one succinct text label would probably be good. When the window is too narrow for the labels, the toolbar's controls fold down to their symbols alone; that is intended.

No animations unless the user takes an action. No pop-up windows that get into people's way. Small pop-ups that appear where the reader is already looking, as part of what they are doing, are fine when they help: selecting text offers the highlight colours right under the selection, and resting the pointer on a link previews where it leads. Each is on by default, and each can be switched off from the pop-up itself as well as in Settings.

## Theme settings
The app has dark mode that is easy to toggle (via UI or shortcuts) and that has a customizable definition: text, background, accent, and link colors can be any color chosen by the user, but with sensible defaults. It isn't black by default because the contrast would be too high. The text selection color should be customizable in the same way, and harmonize with each individual theme.

The app supports multiple themes, where each theme is a text-background color combination. Some themes are preinstalled, but users can define and name their own themes. Each theme has a name.

I guess, but I'm not certain, that themes are stored in some kind of config files (one per theme). Possible advantage: easily LLM-able if people want to create a theme but don't want to get in the technical weeds. If we do go this way, choose a good config file format, like TOML or whatever Ghostty uses.

## Preinstalled themes
Ignoring some settings, we have:
- Moonowl Light: the default light theme, and the overall default theme. Doesn't change colors at all.
- Moonowl Dark: the default dark theme. Text is white. Background is a dark grey, with maybe a tint of slate blue.
- Glamour: cool and glamorous dark theme inspired by the Charm / Bubble Tea aesthetic.
- Dracula: off-white text on a dark blue-grey background, with pink accents and cyan links.
- Gruvbox, for the oldies.
- Sepia: background is sepia, text is dark. Use whatever good sepia themes use.
- Dim Paper: a cool grey light theme that recolours the page, so a white PDF does not glare. Dimmer than Sepia, and not warm.
- Amber Night: amber on near-black with no blue in it, for late reading.
- Bay Brown: warm yellow ink on a deep brown ground, with a coral accent. Its colours are final: never change any of them, even for contrast.
- Dark Forest: cozy and warm — glowing yellow ink on a dark green ground, with ember orange and coral for the rest.
- High contrast: background is perfect black, text is white.
- Green Screen: the green phosphor of an old terminal, softened for reading.
- Nord: the arctic, north-bluish palette — dark slate background, frost blue accents.
- Solarized Light and Solarized Dark: Ethan Schoonover's palette, both halves.
- Tokyo Night: the darker of the palette's variants.
- Catppuccin Mocha and Catppuccin Latte: the palette's darkest and its light flavour.
- Rosé Pine: dark, with a muted rose accent against a deep plum background.
- Rosé Pine Dawn: its light variant, on a warm paper.
- Professional: sober greys and one navy, with the document shown exactly as printed.


---


# Architecture of the built app

Everything above is the brief. What follows is the app as it stands: the rules
and the traps, not the history. `plans/dormant/experiments/PROGRESS.md` is the
record of the port from the retired Tauri/TypeScript/pdf.js app.

## Shape

**One Rust binary.** [Dioxus] Native draws the interface — [Blitz] laying out
real HTML and CSS with Stylo, Parley and Taffy, composited by `vello-hybrid` —
and pages are rasterised by **pdfium** through `pdfium-render`. No webview, no
JavaScript, no framework beyond Dioxus's own signals. **lopdf** (default
features off) reads and writes PDF objects where pdfium cannot; it runs only
inside an edit, never while reading — see "Page edits".

**Parley and Blitz come from our forks**, named in
`Cargo.toml`: the `moonowl-2` branches of `lhdjung/parley` (`trak` read at the
CSS size — see `body` in styles.rs) and `lhdjung/blitz`, which sit on
upstream main (`blitz-paint` paints a selection, in a field or not, in
`--selection-background`/`--selection-color`; two or three presses on text
select a word or a paragraph; an anonymous block is restyled with the node
that owns it, so bare text in a button follows a theme; a text input undoes and redoes
its own typing, and reads ⌘Z, ⌘C, ⌘X, ⌘V and ⌘A off the physical key where
the layout types no Latin letter; a drag over `user-select: text` selects — upstream only ever
started one over `auto`; an attribute Dioxus sets is in no namespace, or no
`[data-…]` selector matches it; a textarea starts from its `value`; measuring
text leaves the lines it is painted in as they were; a cursor style that
changes under a still pointer reaches the window; hit testing skips a node
removed since the last layout; a click goes to the nearest element that holds
both the press and the release; the AccessKit tree has names, places and
states, and a press asked for by a screen reader is made — see "Screen
readers"). Bumping a
pin means rebasing the branch and moving the rev; the older `moonowl`
branches stay, so older commits still build.

[Dioxus]: https://dioxuslabs.com
[Blitz]: https://github.com/DioxusLabs/blitz

**Two crates in one workspace.** `core/` is `moonowl-core`: the documents,
the settings and the themes, with no interface crate in it (no Dioxus,
Blitz, winit or wgpu). `src/` is the app, which depends on it and re-exports
each of its modules under its own name, so `crate::layout` means the same
module in both and the tests reach everything as `moonowl::…`. A module that
needs the interface stays in `src/`; anything the core needs from the app is
a doc comment naming it in words, never a `use`.

`cli/` is the command-line tool, `moonowl`, a third member that depends
on the core alone. It is built as `moonowl-cli`, since it shares the
target folder with the app's `Moonowl` and macOS does not tell the two
names apart. Each release carries it as an archive per platform, with
pdfium beside it (`bundle.yml`), and `scripts/install-cli.sh` (or `.ps1`)
builds and installs it as `moonowl` from the source.

```
src/              the app: the interface, the windows, the keyboard
  main.rs         the process: the shell, the first window, the socket
  lib.rs          the app's modules, and the core's re-exported
  app.rs          the Viewer: state, menus, keyboard, every window   ← the heart
  app/            the Viewer's halves that stand alone: menus.rs, actions.rs
                  (`perform`), listen.rs (the mailbox), toolbar.rs,
                  dialogs.rs (Details, the report window, Sign, the password), ink.rs,
                  markup.rs, forms.rs, search.rs, synctex.rs, reading.rs (the
                  reading line), aloud.rs (reading aloud), compare.rs, disk.rs, pages.rs (writing page edits),
                  organise.rs (the organiser's Viewer half), focus.rs
                  (the keyboard and the focus after a click), words.rs (the
                  pages' words for a screen reader), text.rs (the document as
                  text) — child
                  modules, so they see the Viewer's private fields
  launch.rs       what the command line asks for
  keymap.rs       every action, its default chords, and event → chord
  page.rs         the page widget: pdfium into a texture, or into ImageData
  typeset.rs      a page's blocks set in lines, in the reader's font
  leaf.rs         the widget that draws them, with pictures cut from the page
  gpu.rs          the shader that recolours, selects and draws links:
                  core/src/recolor.wgsl for a page, regions.wgsl for its runs
  styles.rs       all of the CSS, as one string
  icons.rs        the hand-drawn icon set
  organiser.rs    the page organiser: the draft, its grid, and its view
  sidebar.rs      contents, marks, thumbnails, search results
  prefs.rs        the Settings window and the theme editor
  shell.rs        the window, the menus and the cascade
  windows.rs      what a second window is, and what closing one means (the
                  deciding half); session.rs is the acting half
  single.rs       one process per user, over a Unix socket
  openfiles.rs dock.rs tabs.rs print.rs
                  the macOS/AppKit corners — see "Platform corners"
  steady.rs       the renderer, with a failed frame's scene cleared, which
                  upstream does not do
  nav.rs          which links may open, and how (upstream keeps its own
                  provider private)
  harness.rs      the reader driven with no window and no screen
build.rs          the app's icon in the Windows executable
core/src/         moonowl-core: documents, settings and themes
  lib.rs          the core's modules, and `atomic_write`
  layout.rs       where each page sits, and what is on screen
  render.rs       the renderer trait pdfium sits behind
  pdfium.rs       the one pdfium instance, behind the one lock it needs
  recolor.rs      the recolouring on the CPU — the reference, and the
                  half the screenshot tests read; it puts its constants in
                  front of recolor.wgsl and regions.wgsl
  palette.rs      a theme's colours resolved, and the chrome shades derived
  crop.rs         trimmed margins, measured off a sample
  select.rs       selecting words on a page
  blocks.rs       a page as headings, paragraphs, captions, notes and
                  pictures in reading order; what it is not sure of is a
                  picture of that part of the page
  flow.rs         a page as text laid out: where each letter went, and
                  rectangles translated between the page and the column
  store.rs        the library: where you were, what was open, what you marked
  markup.rs       highlights written into the document, and taken back out
  objects.rs      the file's own objects through lopdf, after pdfium has saved:
                  incremental updates, smaller files, the document's details
  outline.rs      the outline kept true when pages change, through lopdf
  labels.rs       page labels kept with their pages, and numbered by the reader
  arrange.rs      page edits: one `Edit::Arrange` for the document, and
                  `assemble` for new files
  search.rs       the full-document index, the fold, and match stepping
  refs.rs         "[12]" and "Figure 3" with no link, and the line each
                  leads to (⌘-click, `Viewer::follow_reference`; resting
                  on one shows the link preview, `Viewer::hover_reference`)
  compare.rs      two versions compared word by word ("Compare with…")
  report.rs       a comparison saved as a PDF: both files' pages side by
                  side, marked, and every difference in words
  forms.rs        form fields filled in through pdfium's form-fill
                  environment
  ocr.rs          words recognised on scanned pages (Vision, Windows' own,
                  or Tesseract),
                  written in as text that is not drawn
  synctex.rs      LaTeX's SyncTeX file, read both ways, the editor started,
                  and `--synctex-forward` across the socket
  export.rs       a page or one of its pictures saved as a PNG, the
                  document's text, and the smaller, unlocked and
                  password copies
  sign.rs         a drawn signature as the specification's own /Ink annotation
  speech.rs       the system's voice, and the sentences it reads
  redact.rs       a copy with areas blacked out, the safe way
  config.rs       the config directory and `atomic_write`
  stats.rs        counters for what a session costs
  fixture.rs      every test PDF, written in Rust
  emit.rs         news, and the mailbox each window reads it out of
  shelf.rs        a folder of named TOML files with a shipped set: the rules
                  themes and highlight palettes share, as one trait
  palettes.rs     highlight palettes, kept on the shelf
  theme.rs settings.rs keys.rs library.rs watch.rs
cli/              the `moonowl` command: the core's reading, page
                  edits, comparisons, text recognition and SyncTeX, with
                  `--json` and an agents' SKILL.md
core/build.rs     the shipped theme and palette tables, generated from
                  themes/ and palettes/ and checked
themes/*.toml     the packaged themes, embedded with include_str!
palettes/*.toml   the packaged highlight palettes, likewise
keys.toml         the commented template a new install gets, include_str!
icons/            generated from the two SVGs by scripts/icons.sh; never edited
tests/            `cargo test`; one test file per thing the reader does
examples/         `fixture.rs` from the command line — packaging's smoke document
core/examples/    `blocks.rs` prints a folder of papers as `blocks.rs` takes them
                  apart, with the words it leaves out. Run it before and after
                  a change to `blocks.rs`, and read the difference
site/             the website and its docs, built by Zola; it has its own
                  AGENTS.md. A commit that changes a feature also changes
                  the docs page that describes it
plans/            the tour (ARCHITECTURE.md), the overview for readers
                  (ABOUT.md), the assessments, reviews, and the
                  roadmap of features not yet built
  dormant/        what is finished: the port's PROGRESS.md and Phase 0
                  spikes, the audit
```

## Settings, themes and the disk

**Anything that touches the disk stays off the thread that draws the window.**
Position is remembered on every pause in a scroll; a whole-file rewrite there
lands in the middle of the gesture this app exists to make smooth. Because
writes can then overlap, `settings.rs` and `library.rs` hold locks
(`config::hold`: a mutex, and a lock file across processes) and
`atomic_write` gives every write its own temp file. A settings or library
file that does not parse is never written over: writes are refused and the
reader is told. Settings changed meanwhile are held, and the first write
after the file is fixed writes them too (`settings::REFUSED`), but not the
theme worn because the system is dark, which the reader did not choose. Marks, signatures, themes and palettes are
written off the main thread too.

**Every window shares one settings table** (`store::shared`); a theme worn
in one is sent to the rest as `Event::ThemeWorn`, a setting of reflowed text as
`Event::SettingsChanged`, a Reload of `keys.toml` as `Event::KeysReloaded`, and a write the disk refuses is
said once as `Event::DiskRefused`.

**Settings are written a group at a time.** A write changes only the keys it
names and leaves unknown keys alone; the defaults table in `settings.rs` is
also the whitelist. Changes are queued and flushed together (a theme comes with
its light/dark slot); continuously moving values like
zoom wait 700ms (the scribe's `SETTLE`). Anything queued is flushed before the window goes.
No setting writes another: a theme chosen against the system while following
it holds until the system next switches; a zoom over a page Settings fits
is for the moment, and only the zoom is written, so the next window fits the
page again; and a spread too wide for a fixed zoom is fitted for the moment —
the zoom is not written, only that the fit is the pair's (`spread_fitted`), so
the next launch fits it again.

**Themes are files.** The built-ins are rewritten into the user's themes
directory on every run: embedded copies are authoritative, a built-in edited in
place is overwritten (each file carries a banner saying so), and editing one
through the app saves a copy under its own id, which is never touched. A theme
is colours plus a `recolor` flag; `selection_area` is derived from the accent
when absent, `selection_text` from `selection_area`, and `surround` (around the
page) from the background. `palette.rs` derives every chrome shade from those,
which is why a five-line file is enough.

**The page shows a theme's colours as named; only the app's own words are
kept readable.** Any surround goes with any paper: where the ink cannot be read
on the surround (a light theme on a dark one, `Palette::inks_surround`), what
stands on the surround — the start screen, the scrollbar — swaps ink and paper
(`Palette::on_surround`), and an accent the surround swallows gives way to the
ink. Selected text in the interface is the selection
pair moved until it reads (`Palette::selected`); the page — selected words,
search bands — shows the pair exactly as chosen, since the editor is WYSIWYG.
While the reader behind a window is a preview (the theme editor, the highlight
colours), the scrim is clear: a wash of the surround is a colour the theme
does not put on the page.

**Highlight palettes are kept as themes are**, by the same code: `shelf.rs` is
the folder's rules, generic over `Kept`, and `theme.rs` and `palettes.rs` are
only the type, its check, its file form and its words. A palette is a name and
six colours; `highlight_palette` names the one new marks are made in, and a
mark already in a document keeps its colour. The Highlight colours window
edits a draft that the swatches offer at once, saved by Save or by the window
closing — a picker reports every move of a drag, and a save can move the file.
Opened over a highlight, a colour changed is that highlight's, and the
palette keeps it only on Save.

**The shipped set is the directory.** `core/build.rs` globs `themes/` and
`palettes/` and *checks* them: a file that does not parse or names an
unreadable colour is a build failure. The menu's order is each folder's
`order` file, one id per line; a file it does not list, or an id with no file,
fails the build. `themes/order` lists the light themes and then the dark ones,
each led by Moonowl's own and then the strongest first; a test checks that no
light theme is listed among the dark ones.
The Theme menu shows the reader's own themes first, by name, and then the
built-ins under Light and Dark, told apart by how light the page is. Adding a
theme is adding a file and a line in its place.

**A theme's colours are hex and nothing else** — `#abc`, `#abcd`, `#aabbcc`,
`#aabbccdd`, checked against the alphabet, alpha dropped. Anything else is
refused and reported, never guessed. Nothing may show a theme colour without
going through the parser: a swatch that hands a raw string to CSS shows a
colour the renderer cannot read.

**`watch.rs` follows the themes and palettes directories and each window's
document.**
- A file is watched through its *directory*, filtered by name — atomic writes
  and compilers replace files by rename, and a file watch follows the inode.
  `follow` counts what wants a directory; two papers in one folder is normal.
- A change is a burst: events are collected until the followed files are
  quiet for `SETTLE`. Other files in the same folder, such as a log being
  written, do not hold it back.
- A document is not believed until `whole()` sees `%PDF-`, `%%EOF`, and a
  stable size — otherwise a mid-compile reload takes the document away.
- Theme reloads are decided by comparing loaded themes against what the app
  has, never by "something moved" (the app writes there itself).
- `follow` on the document already followed does nothing; remaking the watch or
  retaking the baseline swallows a draft that arrived during the reload. The
  watch is told about our own write only *after* writing.
- `keys.toml` is deliberately not watched (the config dir is written several
  times a minute); the Keyboard page has a Reload button.

**`library.toml`: plain keys before tables.** `Library.open` is serialised
before `file`, and `Entry.marks` last in an entry; a plain key written after an
array of tables lands inside the last table. Two tests say so.

## The viewer (`layout.rs`, `page.rs`)

- *Fit width computes against the full width*; `PAD_X` frames only modes where
  the page is narrower than the window. `PAD_Y` is unconditional.
- *The layout is rows*: one page, two side by side, or two with the first
  alone. Everything downstream works in rows. A spread's gap comes off the room
  *before* the scale is computed — it is screen distance, not paper.
- *Landing on a page means landing on the space above it*, recorded on the box
  at layout time (the gap, or `PAD_Y` at the start; not read off the previous
  box, which in a spread is its neighbour).
- *Every page is measured when the document opens, by index* — size and
  label without loading a page, because loading one parses all of it (a pass
  that did was three seconds on a 1,700-page book). A page's space is kept
  when something loads that page: the markup walk after open loads every
  one, a page at a time behind `library_when_free`, which yields pdfium's
  lock to any page being drawn; links and text are read as a page comes into
  view. Nothing loads a page to *place* something on it: a heading or a link
  into a page not yet known jumps to the page's top and lands on its spot
  once the page has been read (`land_on`, `PageSource::place`). A reopen
  after a write of our own takes the spaces over (`learn_spaces`) and reads
  marks off only the pages that can hold one (`markup_on`). A document put
  down is `release`d at once, so a thread still reading it stops loading its
  pages.
  `boxes` is ordered, and scroll lookups binary-search it.
- *In paged mode `boxes` has holes* — every page but one. The binary searches,
  current-page tracking (`page_at`) and mounting all know; read that block
  before touching relayout.
- *Only pages near the viewport are mounted* (`OVERSCAN`), at most
  `MOUNTED_MOST` of them, rendered nearest-the-middle first.
- *A page is drawn whole up to `WHOLE_MOST`, and past it at `MAX_PIXELS`
  with only what is on screen sharp*: a second widget per page (`PageWidget::detail`) draws the
  visible part plus a margin at full size, as a tighter crop, over the page
  stretched. It keeps its part until the next lands, and renders after every
  whole page in the queue. `Ramped::shown` is what it reads.
- *A page's number is not its position*: toolbar, pill, thumbnails and go-to
  speak in `/PageLabels` where they exist; the library records positions.

**Recolouring maps lightness, and keeps hue.** Luma places a pixel on the ramp
between the theme's ink and paper; a pixel with colour of its own keeps its hue
and saturation (HSL, chroma rescaled to the room at the new lightness, so
nothing clips). `COLOUR_FLOOR` is where keeping colour begins, so plain type is
identical either way. `duotone` — the flat mapping — is for links and selected
words, which must take the theme's colour. `WHITE_POINT` (235) calls everything
above it paper: it kills hyperref's bright cages and a scan's warm tint, at the
cost of 4%-grey code blocks merging into the background. The constant in
`recolor.rs` is the only place to change that trade: `recolor::shader` and
`recolor::regions` put it, and `COLOUR_FLOOR`, in front of the WGSL. The GPU
and CPU paths must agree; `tests/recolor.rs` says so, and CI runs it on Linux
on Mesa's software Vulkan. "Keep colours in pictures" is on by default.

**Selected words and links are painted from the page's own pixels** by the
shader — real glyphs through the duotone ramp — never from a text layer.

**Trimmed margins are measured over a sample, not per page** (`crop.rs`): eight
pages (first, last, evenly spaced), union, padded, never more than a third off
a side, probed on white so the answer does not move with the theme. Per-page
crops make a continuous scroll breathe.

**Memory: every place that holds pages needs a cap.** The viewer's mounted
pages and the thumbnail column (only its mounted band of rows) hold pixels; the search index
holds text (`search::INDEX_BUDGET`; past it, a page with matches keeps only
what its matches need), and the
pages waiting for their links and notes are a queue (`ANNOTATIONS_QUEUED`),
and at most `ANNOTATED_KEPT` pages keep theirs. A window that cannot be seen
(minimised, covered, or a tab not chosen) mounts no pages once it has been
hidden for `emit::HIDDEN_FOR`, a minute (`Viewer::hide`): a page at a
maximised window's size is about 50MB of graphics memory. macOS and X11 say
when a window is covered (`WindowEvent::Occluded`), and macOS also when one
is minimised; on Windows and X11 the shell asks whether the window is
minimised when it moves or its focus changes. Wayland tells a window
neither, and a window there keeps its pages. `stats.rs` and
`tests/cost.rs` are the instruments — measure with the Pages tab open and
scrolled.

**A page's pixels exist once.** `PageSource::render` *lends* the pixels
(pdfium's `scratch` buffer, for the length of the call); anything that has to
keep them or send them to another thread uses `render_owned`, which pdfium
draws straight into a buffer the caller keeps. That buffer is a
`render::Pixels`, mapped from the system and unmapped when dropped, and never
a `Vec`: macOS keeps a freed block the size of a page as dirty
`MALLOC_LARGE (empty)` for the life of the process, and with a `Vec` per page
drawn that was 80 to 140MB after opening a paper. A fresh mapping costs about
5ms a page in page faults, against a render of about 70ms. Trace a block
left behind with `MallocStackLogging=1` and `malloc_history <pid> <address>`
on the debug build (release is stripped).

## Windows

- **Opening a document never displaces one.** `hand_over` looks for an empty
  window (the focused one first), else makes an empty one and hands it the
  document, which it opens on a thread as it would a dropped one. The window
  is claimed immediately, so two simultaneous opens do not share it. Only the
  launch opens a document on the main thread, before anything is drawn. "Empty" is trusted from the
  read handle, not the bookkeeping. If no window can be made, the document goes
  into the one that exists rather than nowhere.
- File handle and document watch are keyed per window; news for one window is
  addressed to it (`emit.rs`).
- **Geometry belongs to the launch window.** Only it saves its size (not its place);
  others cascade straight down off the window in front (same left, right and
  bottom edges). Letting the last-moved window own it drifts. Full screen
  and presenting are the launch window's too, remembered as switches; a new
  window adopts full screen from the window itself without remembering it.
- **A window is made, placed and drawn in one turn of the shell**, so
  nothing sees it before it is where it belongs (`shell.rs`).
- **`library.open` is one path per window; a launch reopens one** — the one read
  or opened last (`store::reopening`), maximized. `Desk::leaving` separates
  "closed by the reader" (forget it) from "open at quit" (keep it), and is
  raised by every path that ends the app. A close never writes an *empty* list, since closing
  the last window is how most people quit. This write goes through the
  scribe, in order, so racing closes cannot leave the stalest list.
- **One function says whether a document may be put down**
  (`Viewer::may_put_down`): closing the window or the file, quitting, and
  opening another document all ask it, and it is told what for (`Going`).
  Words typed are written first, a write under way is waited for, and pages
  arranged and not saved are asked about, as are details typed into the
  Information window and text still being recognised. A Quit during a write
  goes by itself once the write lands, unless it was refused. Anything new
  that a window must not lose is added there, never in one of the callers. A
  reload does not ask, since the draft on screen has gone from the disk
  already, and `Viewer::adopt` keeps what it can.
- **The close button and the application menu's Quit ask the window
  first** (`Shell::on_closing`, `Event::CloseAsked`): the window answers
  with `Ask::Close` or `Ask::QuitAnswered` when it may go, so a draft of
  arranged pages is asked about whichever way the window is closed. A Quit
  asks every window in turn, the one in front (or the one that heard ⌘Q)
  first, and the app ends once each has answered (`windows::Quitting`). A
  window that keeps its draft ends the round, and the next Quit asks every
  window again: the keymap's sends `Ask::Quit`, never an answer.
- Windows other than the first are made after the launch window reports ready,
  not during setup (on macOS an early window is "visible" and not on screen).

## Reflow, the text view (`app/text.rs`, `typeset.rs`, `leaf.rs`)

"Reflow" in the toolbar (⇧⌘R) shows the document as one column in the reader's
font, and as its pages again. `blocks::read` takes a page apart, `typeset.rs`
sets it with Parley, and `leaf.rs` draws the letters.

- **Wrong text is never shown as if it were right.** What `blocks.rs` is not
  sure of, down to one letter in a word, is a picture of that part of the page
  (`Kind::Picture`, `PRINTED`). So is a letter that no font has, once the
  lines are set (`Page::shown_as_printed`). Lines are put together from left to right, so
  a page written from right to left is one picture, whose words keep the
  file's order. A word that is struck out is shown as printed too: the line
  through it is looked for on the page drawn without its text
  (`PageSource::bare_aside`, `struck`).
  So is a quote or a list that columns run around (`set_into_columns`).
  Lines that follow the outline of a photo are in its picture as well, and
  stay text (`lines_around`).
  Short texts beside each other, such as the entries of a timeline, are read
  one by one if the file has them one by one (`short_texts`). A table has its
  rows line by line there, or its cells right under each other.
  Left out are running heads, page numbers, text that the page does not show
  (`unseen`), the numbers of numbered lines (`line_numbers`), and the pieces
  that the lines leave of a photo behind them (`without_backdrop`).
  What annotations put on the page (`PageSource::added_to`:
  filled-in fields, words, pictures, signatures) is a figure as anything
  drawn is, and keeps its labels. A PDF does not say whether a hyphen at a line's
  end is the word's own; `Words::hyphen_between` goes by the other words on the
  page.
- **A place is still a rectangle in the page's own points.** `Layout::column`
  holds a `Flow` for each page, and `Layout::places_on` and `unplace_on`
  translate, by the letters printed inside the rectangle. So the selection,
  Find, links, highlights and comments are the ones pages have, and there is
  one way to write a mark. Use `places_on` for anything over words: a line of
  the page may be on two lines here. `place_on` is the box around them.
- **A selection counts the words in the order they are shown**
  (`blocks::InOrder`), which is often not the file's. A `Spot`'s index is a
  place in `Viewer::swept_text`, never in `text_on`, so go through
  `swept_text`, `swept_range` and `character_at` for anything to do with the
  selection. The third click takes the line shown and the fourth the
  paragraph. A switch to the pages or back keeps the selection only if its
  words follow each other there too (`carry_selection`).
- **Only the pages near the window are set**, on a thread (`ask_leaf`), and
  at most `LEAVES_KEPT` of them are kept, or as many as are mounted. The others have a guessed height, and
  what is at the top of the window stays there when a page above it finds its
  own (`text_read`). A place on a page not set yet waits for it
  (`land_later`), unless the reader scrolls first. Anything new that goes to
  a place asks `unset` before it does.
- **The place shared with the pages is a character** (`spot_at_top`,
  `go_to_character`). The library keeps it as `Entry.text`, and that it is
  there says the document was last read as text. Back and Forward keep a place
  as both views show it (`Been`).
- The font, size, line spacing, width and justification are settings of their own,
  and changing one sets the lines anew. **Zooming never does**: ⌘+, ⌘− and a
  pinch change `text_zoom`, which is not the zoom of the pages. The page is
  set once, at a zoom of 1 (`Kept::set`), and `Leaf::scaled` makes the leaf
  and its `Flow` as large as they are shown, so everything that asks a `Flow`
  for a place gets one on the screen. A sheet wider than the window scrolls
  sideways, and shows the beginning of its lines until the reader moves it
  (`Viewer::scroll_left`).
- **A justified line is not pulled apart without limit**
  (`typeset::LOOSEST`): one with few words ends short of the edge.
- **Each page is a sheet on the surround**, as tall as its text, with the
  space between pages that Settings gives. The box of a page in `Layout` is
  its text alone, and the sheet is an element of its own under it (`.text-sheet`),
  `layout::SHEET` larger on every side, or as little as `SHEET_LEAST` in a
  window that has no room for more beside the lines. A theme that leaves pages as printed
  has black text on white there, and its pictures as they are
  (`Palette::as_text`).
- **A font is asked whether it can be drawn** (`typeset::drawable`), since
  the renderer panics over one without a `head` table, and a panic over a
  setting comes back at every launch. A family whose files do not say which
  of them is italic is told by the angle of the letters
  (`Typesetter::family`).
- **A turn of the pages turns the pictures**, and the lines stay upright
  (`Style::turned`, `flow::Picture::turned`). A page that is all pictures, as
  a scan is, is turned as one.
- **A box or a drawing by the pen is shown on words as well**
  (`Viewer::marked_around`), which are in other lines here: a frame around the
  lines of a box, and a bar in the right margin beside those of a drawing. What
  the highlighter went over is a highlight.
- What needs the page, such as the pen, goes back to it (`back_to_pages`).
- The harness sets the text in its one font through `typeset::PINNED`.

## Markup (`markup.rs`, `plans/markup-assessment.md`)

A mark is a real `/Subtype /Highlight` with `/QuadPoints`, `/C` and an
appearance stream, readable by Preview, Acrobat and Zotero. The popover's
Underline and Strike out make the swatches write `/Underline` or
`/StrikeOut` instead (`markup_style`), and a drag with ⌥ (Alt) held boxes
an area, for a figure or a scan, which the swatches write as a `/Square`
(`Viewer::begin_area`), and which Copy or ⌘C puts on the clipboard as a
picture at 200 dpi (`Viewer::copy_area`, `export::copied`). A page's
right-click copies the page, or a picture on it, the same way. All four text markups, squiggly included, and the
square are read, listed, recoloured and removed alike (`markup::style_of`).
A square counts only if its `/NM` begins `moonowl-area`; another program's
square is a review comment, not one of the reader's marks.

"Draw" in the Document menu and a page's right-click takes out the pen
(`Viewer::begin_drawing`): while it is out, a drag on a page draws, and a
bar along the bottom offers the pen, the highlighter, the palette's colours
(for the pen, three dark inks before them: `markup::PEN_INKS`), Undo and Done. Nothing is written until Done or Escape, which writes the
strokes on a page with one colour and nib as one `/Ink` (`markup::add_drawing`), whose
`/NM` begins `moonowl-ink-pen` or `moonowl-ink-highlighter`; other ink is
a signature. Its appearance is drawn by us with round ends and corners, and
the highlighter's multiplied into the page, since pdfium's own appearance
for ink has mitred corners that spike on a wide stroke; a recolour therefore
makes it again from its `/InkList` rather than letting pdfium draw it. It is
read as boxes along its strokes (`markup::ink_runs`), so a click opens it
only near them. A drawing is never journalled: only the file can carry it.
A drawing the file refuses goes back to the pen, to be written again, and
a new draft on disk puts away one not yet written, since its places are on
the pages that went.
Until pdfium has drawn it, the strokes are an `<svg>` over the page
(`Viewer::inked`), taken off each page once the page is on screen with the
drawing in it (`Chosen::landed`, which sends `Event::InkDrawn` as each page
lands), and off every page after `INK_STAYS`.

- **pdfium writes it, and the save is a full rewrite** (`FPDF_SaveAsCopy`,
  flags 0). A signed document is the exception: `objects::incremental`
  compares pdfium's save with the file object by object (pdfium keeps every
  object's number, though it writes every generation as 0, which
  `objects::generations` puts back) and appends only what changed, so the
  signed bytes stay as they were. A signed document that cannot be written
  that way is not written at all, and neither is a certified one whose
  `/DocMDP` does not allow the change: highlights and drawn signatures
  need `/P 3`, and no certification allows anything else (`objects::Update`).
  What pdfium saved is opened again before it replaces the document
  (`markup::reads_back`): its table of objects must be intact and its pages
  as many as they were, or nothing is written. Removal is `FPDFPage_RemoveAnnot`. The file is released before it
  is written, nothing is left beside the document, and the write reloads the
  document through the same path a recompile uses — so there is no
  pending-markup layer. That round trip is ~0.5s on a paper, so the page
  paints a stand-in (`Ramped::marking`) from the click until the new draft's
  pixels replace it — a removal too, painted back to plain page; its ramp is solved through the shown paper and ink, with
  ends past a byte (`recolor::End`), so it is the real mark's colour.
- **A comment is the highlight's own `/Contents`** — what Preview and
  Acrobat write — so it exists only in the file, never beside it.
- **A note pinned to a point** ("Add a note here…" on a page's
  right-click) is a sticky note (`/Text`), written by
  `markup::add_pinned` and edited or removed from its card by
  `markup::set_pinned`, which also takes other programs' sticky notes.
  Its words are typed in the comment card (`Viewer::pinning`).
- **Undo puts the whole file back** from a copy taken before the change
  (`markup::Before`, in the config dir), with the journal as it was. Every
  write of the reader's own — highlights, signatures, passages put back —
  goes through `write_step`; a change on disk forgets every step, and so
  does a write refused because of one (`Viewer::landed`).
- **The journal (`Highlight` in `library.rs`) is a cache and recovery log,
  never an authority.** It is rebuilt from the file on open; what survives is
  only what the file cannot carry, held with `annotation_id: null` and marked
  in the sidebar as not in the document.
- **Edges, each said once in one line:** encrypted, certified with a
  `/P` below 3, read-only (asked of the
  disk by opening for write — the only true answer) or over
  `markup::IN_FILE_LIMIT` (100MB) → journal only. Signed → appended after
  the signed bytes, without a question; only a page edit asks, and
  numbering pages is not one. Adobe's usage rights (`/Perms /UR3`) are
  appended after as well, so Reader still allows filling in, but a change
  that cannot be appended is written whole without them, since their
  broken signature would make Reader say the document was changed
  (`markup::usage_rights`). A certified document refuses a page edit at
  once, since no certification allows one (`PageSource::certified`). A page with no text (a scan, a figure) → "there is no text on
  this page to highlight". A syncing folder gets no warning yet.
- **A rebuilt document loses its annotations**; `find_quote` re-finds each
  quote through `search::fold` (ligatures split, soft hyphens dropped), outward
  from its old page, and writes the lot in one go. Offered as a button, never
  automatic: this app does not write to somebody's file without being asked.
  What is not found stays in the journal and is counted out loud.
- **A clean copy** ("Clean copy" under Export, `markup::copy_without`) is
  a copy for sharing without the reader's marks and the notes in the
  document (sticky notes, text boxes, and words another program left on a
  shape, `markup::is_note`, which the CLI lists by too, and the sidebar
  but for text boxes, whose words are on the page),
  with their popups and replies. Links, form fields,
  drawn and typed signatures and every other annotation stay. It is
  always written whole, into a new file, since an appended copy keeps the
  earlier version and what was left out with it: a signed document is
  refused, and usage rights are taken out where lopdf can read the copy.
  pdfium's save keeps the annotations left out as objects nothing refers
  to, and a tagged document names each one in its structure tree, so lopdf
  takes both out, and an action that names one (a `/Hide` action, say)
  stops naming it, and a copy it cannot write is not made at all.
  `Leaving` chooses highlights,
  notes or both; the menu offers both.

## Forms (`forms.rs`, `app/forms.rs`)

A form is filled in through pdfium's form-fill environment, as typing or a
click would fill it, never by writing `/V`: pdfium then draws the field's
appearance and turns off the rest of a radio group. Each change is a
`write_step` of its own (`Update::Fields`), so it has undo, and a signed
document gets an incremental update. `Standing::fills` is `into_file`, and
also true where a certification allows form filling but not annotations.
The fields are read with a page's links and notes (`PageSource::fields_of`).
A drop-down list or a list box opens its choices under it (`FormList`), as a
`Filling` with the places picked in it. One choice is written at once, and
several when the list closes. A choice is written by its place and its label
(`Fill::Choose`), and refused if the list has another label there. A list
that takes other words offers "Something else…", which makes it a text field.
A field is named by its place in the page's `/Annots`, its rectangle and
its field's name (`render::Spot`), and the write finds it by the rectangle
and the name when the place has moved, as it does when a highlight before
it is taken out. Words being
typed, in a field or a comment, are written before the window, the file or
the app goes (`Viewer::keeps_typed_words`, asked by `Viewer::may_put_down`).
"Add text here…" in a page's right-click menu opens the same field where
the click was, and writes the words as the Sign window's typed line
(`sign::place_text`), for a form that is only a scan or a flat page.
"Add a picture here…" asks for a PNG or a JPEG and then, in the sticky
note's card (`Pinning::Picture`), for a description, which is the stamp's
`/Contents` and what a screen reader reads out. Place, or a press
elsewhere, puts it on the page; Escape, or the document or its window
going, puts it away unplaced (`Viewer::drop_picture`). `sign::place_picture`
makes the picture a page as the organiser does and draws that page into a
`/Stamp` as a form, at three quarters of a point a pixel and at most two
fifths of the page as the reader has it turned, moved onto the page where
it would run off. A picture with more than 300 pixels to the inch at that
size is made smaller in the other process first (`arrange::picture_as_pdf`),
and a JPEG stays a JPEG. A JPEG that cannot be made smaller goes in as it
is, and a PNG that cannot is refused. Its `/NM` begins `moonowl-picture`, so the Sign window
lists it. "Use a picture…" in the Sign window places a picture of a
signature as a drawn one is, multiplied into the page so that the paper
it was signed on does not cover the page.

## Reading aloud (`speech.rs`, `app/aloud.rs`)

"Read aloud" in the Document menu reads from the selection, or from the
top of the page in view, and "Read aloud from here" on a page's
right-click reads from the start of the sentence clicked. The system's
voice reads one sentence at a time (`say` on macOS, PowerShell's
`System.Speech` on Windows, which has not been run yet, and
speech-dispatcher on Linux), and the next begins when it ends
(`Event::Spoken`). A sentence the voice fails to read stops the reading, with a notice, and so do
twenty pages in a row with no text (`aloud::SILENT_PAGES`), since they
are read on the window's thread. The sentence
being read is painted as the selection is (`Viewer::aloud`, read by
`selected_areas`) and kept in sight. The voice is a door (`Voice`), which
the harness replaces with a list of what it was asked to read. Escape, the
menu item, a new document, a new draft on disk or a page edit stops it,
and so does the window going.

On Linux each window's voice is a connection of its own to
speech-dispatcher's socket (`speech::Speaker`, in `speech/ssip.rs`),
speaking its protocol, SSIP, on a thread: `$SPEECHD_ADDRESS` if it names
a Unix socket (a network address there refuses reading at once), else `speech-dispatcher/speechd.sock` in
`$XDG_RUNTIME_DIR` (or the cache directory, as GLib falls back). If
nothing listens there, it starts `speech-dispatcher --spawn` and connects
again, at most once for each sentence asked for, since only a sentence
connects. A start that has not finished within five seconds is ended and
counts as failed. If that fails too, the reading stops and says that
speech-dispatcher could not be started or reached; where it is not
installed, reading is refused at once. A
stop is `CANCEL self`, so a screen reader's speech is never cancelled,
and the window going cancels and closes the connection, waiting up to a
second for the cancel so that quitting does not leave it reading. The
words travel only inside SPEAK's block of text, with a line that begins
with a dot given a second one. A sentence another program cancels (a
screen reader speaks at a higher priority) stops the reading too. The
module is compiled on macOS as well, so that its tests, against a fake
speech-dispatcher on a Unix socket, run there.

The sentences are those of `blocks::Page::sentences`, so columns are read
one after the other, and tables, equations, page numbers and running heads
are left out. Where a page is all picture, as a scan with recognised text is,
they are in the order the text was written.

## Screen readers (`app/words.rs`)

Blitz builds an AccessKit tree of the DOM when something asks for it, and
again after each change, which takes well under a millisecond. A button is
named by the text inside it, and by its `aria-label` where the toolbar can
fold it down to its icon. `tests/screen_reader.rs` goes through the screens
and fails on anything that can be pressed or typed into and has no name.

- **A page is a picture to Blitz, so its words are boxes over it**: a heading
  with the page's number and an empty box for each paragraph, in the order
  `blocks.rs` reads them, once a thread has taken the page apart
  (`Viewer::words_on`, `words::PageSays`). They are there only once a screen
  reader has asked for the tree (`Shell::on_read_out`, `Event::ReadOut`). On
  macOS any program that reads windows asks, such as one that arranges them,
  and nothing says when it stops.
- **The page after the last one mounted is there for its words alone**
  (`Viewer::mounted`, `unseen`) and is not drawn. A page whose words end far
  above its foot would otherwise be the last thing a screen reader finds.
- **Pages are brought into sight by the Viewer** (`Event::ShowOnPage`), since
  Blitz does not scroll them. Everything else, it does itself: a press is a
  press and a release over the middle of the element, so it does what a click
  does, and nothing if something covers the element.
- A control in a `prefs::Field` takes its name from the field. One outside of
  a field is given a `label`.
- macOS and Windows only. On Linux it needs AccessKit's D-Bus crates, which
  are not taken. Only the macOS half has been tried, through the
  Accessibility API. Neither the caret nor the selection in a text field is
  said.

## Redaction (`redact.rs`)

"Redact…" in the Document menu and a page's right-click is the drawing
mode with `Drawing::redact` set: a drag boxes an area, shown black over
the page, and "Save redacted copy…" writes a new file
(`Choosing::SaveRedacted`). The document is never changed, and the copy
is made only from the file the areas were drawn on: one that has changed
on disk since is refused, and nothing is copied while a write of our own
is under way. Each page with
an area is drawn by pdfium at 300 dpi (less for a page larger than
`redact::MOST_PIXELS` allows) without its annotations, the areas
are filled black in the picture, and the picture replaces every object the
page drew. pdfium holds each picture whole until it saves, about 25MB a
page, so the copy is saved and read again every eight pages
(`redact::AT_ONCE`), which compresses them. The page's own words wholly outside the areas go back in as
text that is not drawn, through `ocr::put_words`; a character with no
size counts by where it begins. Words the crop box hides do not, and
neither does text that cannot be seen: the page is drawn with its text
and without it, and a character whose glyph changes nothing is left out
(`redact::seen`). That is a scan's recognised text, which may be offset
from the picture, and text under a box drawn over it, the colour of the
page or clipped away. Where such text was outside the areas, the
notice says that "Recognise text…" can find it again. Annotations in an area,
by where they are drawn as well as by their rectangle in the file (a
sticky note stays upright on a turned page), are taken out, and a form
field in one refuses the copy. lopdf then
gives every page of the copy only the resources its content uses, and
the page tree none to hand down, since a dictionary shared with a
redacted page would keep its picture. Every form, pattern, soft mask and
Type3 font drawn is cut down the same way, since one can name the shared
dictionary as its own. It takes out the redacted pages'
thumbnails, metadata, associated files and actions, every program's private data (`/PieceInfo`), and the document's
structure tree, with every bookmark or action that leads into it, and XMP metadata (`objects::Work::redacted`), and compacts the file, so nothing the pages no longer use stays in it; a
copy lopdf cannot do that for is not saved. A page whose content lopdf
cannot read keeps all its resources, and if they still reach a picture,
form or tiling pattern a redacted page could draw, found by its object number in the
document read again, or name the redacted page's marked content, whose
alternate text can repeat its words, the copy is refused. So it is when
lopdf counts the pages differently from pdfium (a page the page tree
counts but the file does not have), and when lopdf had to rebuild the
file's table of objects, since its numbers may then not be pdfium's. pdfium rewrites only the content streams it took
something out of. Any other stream of the original that is still on a
redacted page is replaced by one with only its `q`, `Q` and `cm`
operators, which place the page's picture (`objects::only_state_kept`):
what it draws nothing with can still name the words, such as text shown by
an operator in the next stream, or `/ActualText`. If the stream is as it
was and draws something, pdfium could not parse it, and the copy is
refused.
The copy is read back, and refused if a character lies in an area or an
annotation is drawn over one. What is outside the pages' content is left
as it was: the headings, the document's details, the words of comments
and notes outside the areas, the names on marks, the addresses of links,
form fields, attached files, scripts, the
names of layers and of places, page labels, pages kept as templates, and
the titles of articles. Any of them can repeat what was blacked out and only the reader can tell, so the
notice names those the copy has (`redact::Redacted::kept`). Encrypted and
signed documents are refused, as for the other copies written whole.

## Recognising text (`ocr.rs`)

"Recognise text…" in the Document menu saves a copy of the document with
the words on its scanned pages written into them as text that is not drawn
(render mode 3), each word stretched over its place in the picture, as
ocrmypdf does. The document itself is never changed. A page is recognised if
it has no text and is not blank, or if pictures cover a tenth of it or more, and only the
words where the page has no text of its own are kept (`ocr::recognise`):
a scan with a stamped line, one recognised only in part, or a table pasted
in as a picture. The words are found on a
thread first: the pages are drawn there one at a time through
`grey_aside`, which holds pdfium's lock only while it draws, and read by
the engine on up to four threads at once (`ocr::engines`), each Tesseract
limited to one thread of its own. The notice line says which page it has
come to until it is done (`Viewer::say_progress`), as it does for every long
job. On 40 scanned pages the four threads took Tesseract
from 13 seconds to 4, and Vision, which shares the Neural Engine, from 7
to 5.4. The copy is then written on another thread, from the file only if it has not changed on disk
since, and compacted, which takes Adobe's usage rights out of it. Where
lopdf cannot compact it, the copy is written with them, as qpdf and
pikepdf write a copy unless asked to take them out: Adobe Reader then turns off only the extra
features the rights gave, and says so, and the recognised text matters
more. The engine is Vision on macOS (through `objc2`, with no
crate of its own), `Windows.Media.Ocr` on Windows, through Windows
PowerShell, in the reader's own languages (`ocr::windows_ocr`, which has
not been run yet), and the `tesseract` command elsewhere, or on a Windows
with no recognition for the reader's languages. Tesseract is asked for the
languages of the system's locales and for English, as far as they are
installed (`ocr::languages_for`); a box is the word's width
and its line's height on all three. CI installs Tesseract on Linux and sets
`MOONOWL_NEEDS_TESSERACT`, so that its half is tested and a missing
Tesseract fails the tests rather than skipping them. A signed document is refused,
since the text changes its pages. So is a document with a page whose
`/Type` is not `/Page`, here and in redaction: pdfium counts such a page
but will not load it, and writing the content of any page of that
document stops the process (`pdfium::mistyped`, found at open as
`PageSource::mistyped`). Annotations do not rewrite a page's content and
are written as usual.

## Page edits (`arrange.rs`, `organiser.rs`, `app/organise.rs`, `app/pages.rs`, `plans/page-edits.md`)

- **Every page edit happens in the page organiser** ("Arrange pages…" in
  the Document menu and the thumbnail menu, "Combine or split…" on the
  start screen and "Combine or split files…" in the Open menu), a view over the whole window like Settings. It holds a draft
  (`Organiser::sheets`, with its own undo) and writes nothing until Save.
  The reading view has no page tools: the thumbnail column goes to pages
  and selects nothing, and its menu has only "Arrange pages…" and "Number
  pages from here…". Delete, Duplicate and the turn actions are the organiser's
  (`Viewer::organiser_action`) and do nothing outside it, and ⌘A selects
  every page there instead of the page's text; its arrows and
  Enter are read off the key before the keymap (`Viewer::organiser_key`),
  since Shift with an arrow is not a chord of its own. The actions that
  scroll the document scroll the grid, and so does the scrollbar
  (`Viewer::rolled` says which of the two it moves). A file dropped on
  the window while the organiser is open is added to the draft, and a
  picture dropped with no organiser open opens one with the picture in it
  (`shell::is_document` accepts PNG and JPEG for that).
- **A file begins at a page** (`Sheet::begins`, with the file's name): the
  grid shows each file that will be written as a section. "Save as…"
  writes one file, or one per section into a folder (`assemble`, on a
  thread, writing over nothing). "Save", which writes one `Edit::Arrange`
  into the document, is always in the bar of an organiser opened on one, and
  grey when `Viewer::why_not_into` has a reason: the document takes no page
  edit, or the draft is not one file with each page of the document once.
- **A page is typed as the number shown under it** (`Organiser::call_pages`),
  in "Pages" and in "Move to page". While the draft is one file's pages in
  their order, that is what the page is called in its file, as the setting
  for page numbers says. Otherwise the pages are numbered from 1, since a
  file's own numbers could then name two pages, with their own number
  beside it. Anything new that takes a typed page asks
  `Organiser::page_called`.
- **The page being read is selected as the organiser opens, but the reader
  did not select it** (`Organiser::given`): files added go to the end until
  they do.
- **A new file made from one document keeps its title, author and subject**
  (`arrange::details_of`), and one of several files has its chapter's name
  for a title. Files attached to the document are left out, since sharing
  some of its pages should not share them too, and the notice says so
  (`Lost::files`). A new file has no password, so "Save as…" asks first when
  the document was opened with one.
- **`Edit::Arrange` is every change at once**: removed, turned, moved and
  added pages. It is written in two passes, because pdfium-render keeps a
  document's handle to itself: pdfium-render copies in the other files'
  pages (one import call per file), turns pages and deletes the unused
  ones; then lopdf puts every page in place (`arrange::put_in_order`),
  straight under the root of the page tree and with what it inherited from
  the nodes above it, since a page `FPDF_MovePages` puts under another node
  takes that node's box, turn and fonts. Where lopdf cannot read the file,
  an edit that moves pages is refused and nothing is saved. A new file's
  pages all sit under the root, so `arrange::reorder` puts them in order
  with `FPDF_MovePages` through the raw bindings.
- **A page edit is a write like a highlight**: `write_step_on` with a
  `Paging::Edit`, so it has undo, the stamp check and the reopen. Its thread
  works out an `arrange::Moved` (where every old page went) and `adopt`
  follows it: the reader's place, the way back, the bookmarks and the
  journal move with the pages, and the pages' spaces are carried over
  (`Edit::spaces`). A failed write moved nothing. Undo puts the whole file
  back and the journal with it (`Paging::Back`). The step
  carries the edit's `Moved` inverted, so the reader's place, the
  history and the bookmarks follow the pages back, and one set since the
  edit stays. The step also holds the bookmarks that were on removed pages. The pages are measured again. A removal
  of more than `arrange::ASK_BEYOND` pages asks first. An organiser open on
  the document is put away when the document changes on disk.
- Both ways of putting pages in order keep each page the same object, so
  headings still find their pages.
- pdfium writes neither the outline nor `/PageLabels`; `outline.rs` writes
  the outline through lopdf after pdfium has saved. A removal takes out
  every heading and link that led to a removed page (a heading's own
  headings take its place), and any other destination that led there,
  such as a named one, is made to lead nowhere. The structure tree
  forgets the page too: a part of it whose content was all on removed
  pages is taken out. A form field whose widgets were all on removed
  pages leaves the form, and an article's bead no longer names the
  page. Then nothing keeps the page in the file. Saved pages, combined files
  and pages put into the document from another file carry their headings
  (the last go among the document's own, `outline::add`), and a
  heading that only groups others comes along while one of them does. Where lopdf cannot read the file, the
  outline is left as pdfium wrote it, and the notice says a heading now
  leads nowhere.
  The form fields on those pages come along too (`forms::carry`): pdfium
  copies only the boxes, so lopdf reads the other file and brings the form
  and the fields the boxes belong to. A name the document has already is
  numbered, and a signature's field stays behind.
  `labels.rs` gives every page the label it had (a page from another file
  is numbered on from the labelled page before it), in a new file too
  (`labels::give`), unless every file it was made from labels its pages 1
  to n or not at all, and "Number pages from here…" in the thumbnail menu numbers
  the pages as a typed first label begins ("iv", "A-1") up to the next
  range. Where lopdf cannot read the file, labels stay with the places,
  and the notice says so.
- pdfium copies a link without its destination. `arrange::links_kept`
  reads each link's page before the copy, and `outline::relink` points it
  there again afterwards, by its place in the page's `/Annots`, which pdfium
  keeps. Only a link to a page that did not come along is lost, and said.
- **A file stays open until what was copied from it is saved**
  (`Arranged::sources`). pdfium leaves the `/Parent` of a copied annotation
  pointing into the file it came from, and follows it as it saves.
- **One import call per new file.** pdfium shares fonts and pictures only
  within a call, so a call per page or per run copies them once each.
- **Two pages to a sheet, or a booklet** (the organiser's Layout menu,
  `arrange::Layout`) is a step after `assemble`: `lay_out` draws each
  flattened page onto half a sheet as a form XObject, so the sheets carry
  no headings or links. pdfium copies each page with everything it uses,
  so the file is then written with identical objects merged
  (`objects::merge_twins`). Otherwise a font that every page uses would
  be in the file once for every page.
  A half is the size most of the pages are.
- New files are written with `atomic_write`, never through `write_step`.
  File dialogs go through the `Choose` door.
- **Split at each chapter** (the organiser's Split menu, `arrange::chapters`,
  `arrange::cuts`, `Organiser::split_at`) starts a new file at each
  chapter, and the reader sees the cuts before anything is written.
  - The chapters are the headings at the top level of the contents. Where
    the top level has only one heading, usually the document's title, the
    headings under it are the chapters. A heading that leads nowhere in
    the document, such as a web link or a folder of them, is not counted;
    one that only groups others leads where the first of them in the
    document does.
    Two chapters that begin on the
    same page are one, under the first one's name. The pages before the
    first chapter are "Front matter".
  - A chapter runs to the page before the next one begins. It also takes
    that page when there is text above the next chapter's heading there.
    A line does not count if one of the two pages before or after it has
    the same words at the same height (within 2pt), comparing without
    digits or spaces, since running heads and page numbers repeat. A line
    with only a page number does not count: one set as a page number, as
    "– 12 –" or "Page 12" is, a bare "12" near the top or the foot of the
    page, or one level with a page number on the pages around it. A bare
    "12" further down may end a sentence, so it counts.
  - A page where the heading's place is not known yet goes into both
    chapters, since a page saved twice loses nothing and a page left out
    does. On a page with no text, such as a scan, the page goes into both
    when the heading is more than 15% of the way down.
  - A page in both chapters is in the draft twice. The text is read off
    the window's thread, and the cuts appear when it has been read.
- **A new file is slimmed by lopdf** (`arrange::slim_pages`). Many producers give
  every page one resource dictionary naming every font and picture, and
  pdfium copies a page with all of it: four pages of a 68-page paper came
  out at 4.4MB, and slimmed they are 250KB. Each page keeps only the names
  its content uses, and objects nothing refers to are dropped. Anything
  unsure is left as pdfium wrote it: a page whose content does not decode,
  or that draws a form, a Type3 font or an annotation appearance with no
  resources of its own, keeps its dictionary,
  and a file lopdf cannot read, or that comes out no smaller, is written as
  it was. Tests check that each page is drawn exactly as before. It runs
  outside pdfium's lock and holds the new file in memory for the length of
  the save. lopdf cost the release binary 485KB.
- **Every page edit and new file is compacted** (`objects::compact`):
  unreferenced objects dropped (pdfium keeps a removed page's), streams
  compressed, objects packed into object streams, and the result read back
  and compared before it is used. Pages inserted from another file are
  slimmed too; the document's own pages never are, since a wrong decision
  there would be written into the reader's file. Highlights are not
  compacted, so marking stays quick.

**What lopdf does.** pdfium reads and draws but writes little; lopdf can
change any object in the file, and does so after pdfium has saved:
- *The outline* after page edits, and "split by chapter" (`outline.rs`).
- *`/PageLabels`*, kept with their pages and typed by the reader
  (`labels.rs`).
- *Links between copied pages*, pointed at their pages again
  (`outline::relink`).
- *Incremental updates* for signed documents (`objects::incremental`), by
  comparing pdfium's save with the file. Marking a large file is no
  faster, since pdfium still loads and saves all of it; an annotation
  written by lopdf alone would be.
- *Smaller files*: page edits and new files, and "Smaller copy" under
  Export, which scales pictures down to 150 dpi of the longest page and
  writes them as JPEG (`Work::shrink`).
- *A copy with a password* (`export::protected`): AES-256, with the
  password typed twice, and at most 127 bytes, since other readers use no
  more. It is read back with the password, and every object must decrypt
  to what it was. An unlocked copy is pdfium's (`FPDF_REMOVE_SECURITY`), and must open
  with no password and as many pages before it is written. A signed
  document gets no smaller, unlocked or password copy, since each is
  written whole and the signature would not hold in it. Usage rights are
  taken out of them, except where lopdf cannot read the copy. A copy
  too large for lopdf in the app's own process, when the other process
  cannot be started, is refused rather than written with them.
- *The document's details*: Title, Author and Subject in the Information
  window write `/Info` (`objects::write_details`). XMP is left alone.
- *A PNG made into a page* for the organiser's "Add files…" (`arrange::picture_pdf`),
  with its transparency as a soft mask, decoded in the other process (`objects::picture`). A JPEG goes in through
  pdfium as it is, and its EXIF orientation is the image's matrix, so it is
  never decoded or encoded again.
- *A file the document carries*, saved from the sidebar
  (`objects::save_attachment`): the other process reads the document from
  the disk and writes the file, so pdfium's lock is not held while it is
  decoded. pdfium writes it where there is no other process, or where
  lopdf cannot read the document at all.
- lopdf is less forgiving than pdfium with a broken file, so every path
  through it falls back to pdfium's bytes (`objects::rework`), except a
  page edit that moves pages, which is refused (see above). A result is
  read back before it is used: every object must be as lopdf wrote it, the
  page count as it was, and no more references may lead to objects that
  are not there (`objects::Shape`). That catches a bad write, not a wrong
  decision, such as a resource slimmed away; those are the tests' job.
- **lopdf runs in a process of its own.** The memory it uses stays with
  the process that used it once freed, and handing it back to the system
  frees none of it: a 14MB book left the app 240MB larger. So the app runs
  its own executable with `objects::APART`, sends it an `objects::Work`
  (plain data: what to slim, which labels to follow, which links to point
  where) and the document over a pipe, and reads the result back. Anything
  new lopdf does goes into `Work`, never into a closure. Where the helper
  cannot be started, and under `cargo test`, the work is done in the app's
  own process, and only up to `objects::LIMIT` (10MB), except for the
  incremental update of a signed document, which has no other way to be
  written. The same process makes a flattened copy
  (`objects::flatten`), a comparison report (`objects::report`) and the
  copies Export writes whole (clean, unlocked, smaller and with a
  password: `objects::copy`) with a pdfium of its own, since pdfium holds
  its lock for the whole save, and a large book takes it a second. It
  reads the document and writes each copy to the disk itself, so the app
  never holds either. It also saves a picture from a page
  (`objects::figure`), which can take hundreds of megabytes while it is
  converted.
  `tests/apart.rs` drives the real binary.

## The keyboard (`keymap.rs`, `keys.rs`)

Every key is an **action** with a name; a chord is a lookup, never an ordered
`if` chain, so a collision is reported rather than decided by branch order.

- An event offers several spellings, best first: the key's character, then the
  physical key; non-letters also with and without Shift. That is what makes
  ⌥⌘G work (Option turns G into ©) and ⇧Space differ from Space. Shift is never
  dropped for a letter.
- `mod` is ⌘ on a Mac and Ctrl elsewhere; a literal `ctrl` is normalised to
  `mod` off the Mac — why Vim's ⌃D/⌃U do not ship (half-screen is `d`/`u`).
- `keys.toml` replaces per action and never adds: unnamed actions keep their
  defaults, an empty list unbinds. Nothing in that path throws; bad chords,
  unknown actions and double claims are reported on the Keyboard page and the
  rest of the file still lands.
- Sequences exist for `g g`. A chord that both acts and begins a sequence is a
  conflict and the shorter keeps the key — hence the page field on `p`.
- The Keyboard page is drawn from the keymap, never from a list of its own.
- **Tab moves the focus from button to button** (Blitz does that), and the
  shell answers the rest before the document hears the key
  (`app::keys_on_controls`): Enter or Space on a focused button is a press
  and release over its middle, and ↑/↓ move through an open menu. The
  harness asks the same function, so tests see what the window does. On a
  thumbnail, the menu key, Shift+F10 and ⌃Enter open its menu. The
  outline is `button:focus`: Blitz never matches `:focus-visible`.
- A plain key typed in a text field is also a shortcut unless the field stops
  it: the page, find and password fields' `onkeydown` handles its own Enter
  and Escape and hands the rest to `field_keeps`; the comment field keeps
  every plain key and Enter itself, since a newline there is typing.

## Things that will bite

**`use_effect`'s closure is replaced on every render, so nothing it captures
survives one.** A `let mut` captured by `move` compares against its initial
value for ever; three such effects once cost a render and full paint per frame
— 100% of a core, idle, with identical frames. What an effect remembers goes in
a `use_hook` (`Cell`/`RefCell`) beside it. `tests/settle.rs` asserts
`stats::RENDERS` stops climbing.

**A component that reads `Signal<Viewer>` renders on every scroll frame.**
`Reader` does, and that is the one it can afford. The toolbar reads `Bar`, a
`use_memo` of what it shows, and renders only when that changes;
`tests/frames.rs` counts `stats::TOOLBAR_RENDERS` across a scroll.

**A press lands on a custom widget; a click never comes out of one.** Blitz
delivers the press to the `object` and makes no `click`. `pointer-events: none`
on the widget lets the click reach the button around it.

**A click goes to the nearest element that holds both the press and the
release**, in our fork; upstream sends it to whatever is under the release. A
drag that stays inside one element, such as a page, is still a click on it, so
the root's `onmouseup` prevents the click when `Viewer::let_go` says something
was dragged. A new kind of drag has to be counted there. A press that did
something of its own on the page, such as placing a signature, sets
`Viewer::press_used`, and its release is not a click either.

**Blitz hit-testing.** A z-indexed child is only hit-tested inside its stacking
context's union, and `z-index: 0` is not a layer. The union is measured before the
frame's layout, so a box that has just appeared is 0×0 in it — `.hit-layer`
keeps `.body`'s union the whole window. Blitz also shrinks a flex
item past its own padding and does not hit-test what overflows a parent —
`.doc-title` went to 0px, and at 16px was painted but unclickable.

**Nothing in this window scrolls the window.** An unspent wheel chains out to
the viewport. `.root` is `overflow: hidden`, `.window-pane` scrolls on one axis;
everything that scrolls has a box of its own.

**A wgpu device is not a key.** Each window has its own instance, adapter and
device, and `wgpu::Device` compares by an id that repeats across instances —
a second window drew through the first's pipeline and the app died.
`Recolorer::shared` keys on `wgpu::Instance`. Anything cached per device wants
the same key.

**A stepper is a field.** Typed values are clamped to the range, never snapped
to the step. The unit sits *outside* the field, unselectable ("16 px" plus a
typed 30 was "3016 px"). A click selects the contents (`select_on_arrival`), a
second click places the caret, Tab arrives with the caret after the number
(`caret_on_arrival`). A stepper never asks for the keyboard (`data-keyboard`):
the innermost asker wins every event.

**Escape and menus.** While a menu is open the app-level handler stands down
for `dismiss`. A menu's handler sees every key first, so arrows, Home and End
are handed back when the target is a field; Escape and Tab stay the menu's.
Clicking the button that opened a menu closes it.

**The find bar is not a popover.** It holds the keyboard and a query;
A press that stops at the find card, the Results tab or the results panel
does not reach the root's `onmousedown`, which closes it. "Match
case" is a parameter to `fold`; "Whole words" is tested against the *folded*
text (so a word hyphenated across a line is one word); "Highlight all" only
changes what is painted. All three are settings. A case change refolds, never
re-extracts.

**Running a dev build beside the installed app.** The single-instance socket
routes the dev launch into the running app and exits 0 — every change appears
to do nothing. `pgrep -fl Moonowl`, or `MOONOWL_CONFIG=/tmp/hcfg` (short path:
the socket dies past ~104 characters).

**Builds are expensive.** One cargo run at a time, in the foreground.

## Testing

**`cargo test` is the first thing to run and the first thing to add to.**
`harness.rs` builds the reader's DOM, resolves style and layout against a stated
viewport, delivers real pointer and key events, and draws through `vello_cpu` —
no GPU, no window, three platforms.

- The CPU path is real code: a widget that draws through wgpu needs its
  `Software` half kept working, or screenshot tests stop covering what is seen.
- Wait for the condition (`settle()`, or `settled()` with a question), never
  the clock: `settle` waits for every thread the reader started and for its
  news. Only the test with the real file watcher waits on a clock
  (`wait_until`). The reader's timers
  count on a clock the harness stops (`emit::now`, `emit::after`), so a test
  moves it with `Reader::later` instead of sleeping.
- **The harness lays out in one font on every platform**
  (`tests/fonts/DejaVuSans.ttf`, no system fonts), because SF Pro, DejaVu and
  Segoe UI set the same words 10% apart and every width tuned on a Mac then
  failed on Windows. `Options::system_font` opts out, and only
  `tests/tracking.rs` does, on macOS: it pins one width as a number, so if it
  fails on one platform, the font is not pinned there.
- The suite cannot cover the window itself — shell, cascade, full screen, Dock,
  socket. `windows.rs` states those rules in one place so the testable part is.
- Reading with the app is still the only instrument for answers that are
  correct but wrongly placed, coloured or timed.

## Platform corners

- **What the app writes is private, and what it unpacks is marked.** On Unix
  the config folder is 0700 (`single::claim`), since it holds signatures,
  undo copies and the passages marked. An attachment saved out of a document
  carries the document's download mark (macOS quarantine, Windows
  Zone.Identifier) through `config::carry_quarantine`, since it can be any
  kind of file. A staging file, and the copy a fill in place sets aside, is
  always made new (`create_new`), never opened through a name already there.
- **The toolbar is the menu bar, on every platform.** There is no native menu
  bar anywhere: Open, recents, Print, Settings and the shortcut list are the
  toolbar's, and Copy is the selection popover's. macOS keeps the application
  menu winit installs (Hide, Quit) because that menu is the system's furniture;
  it has no Edit or Window menu, so ⌘W and ⌘C are the keymap's.
- **pdfium is a shared library, not in the binary or the repo.**
  `library_dir()` in `pdfium.rs` checks `Contents/Frameworks` (.app),
  `/usr/lib/Moonowl` (.deb) and the executable's directory (.msi), and only
  then `MOONOWL_PDFIUM` — an installed app never takes a library from the
  environment. For bundling it lives in `pdfium/`.
- **A Finder double-click is an Apple Event, not an argument.** `openfiles.rs`
  sets an application delegate of its own before the event loop starts
  (winit sets none); `NSAppleEventManager` loses the cold-launch document.
- **Printing** (`print.rs`): macOS runs PDFKit's `NSPrintOperation` as a
  *sheet* (a modal run loop inside a Dioxus handler re-enters the window).
  Windows is `PrintDlg` plus pdfium's `FPDF_RenderPage` into the DC, on a
  thread, one page per lock — behind `pdfium_use_win32`; compiled from a Mac,
  not yet run on Windows. Linux hands off to the system.
- **Tabs** (`tabs.rs`): `allowsAutomaticWindowTabbing` is turned off at startup
  so ⌘N is always a window; "New tab" is explicit (`addTabbedWindow:ordered:`).
  ⌘1–⌘9 choose a tab and ⌘W closes one; the zoom modes are ⌥⌘1/⌥⌘2 on macOS.
- **Dock "New Window"** (`dock.rs`): AppKit's `dockMenu` with a runtime-built
  ObjC target. The window is made on its own thread, because the item fires on
  the main thread, which making a window needs to question. It is the one place
  spelled in title case — the Dock is the system's furniture.
- **Windows is still one process per launch**: the single-instance socket
  wants a named pipe.
- `mupdf` is AGPL; that is a licensing decision, not a technical one.

## Running it

```
cargo run                          # the app
cargo run -- FILE                  # …opened on a document
cargo test                         # the whole interface, headlessly, and the core
cargo test -p moonowl-core         # the core alone, in seconds
cargo clippy --all-targets -- -D warnings
sh scripts/time-to-page.sh FILE    # how long a launch takes to show a page
cargo about generate --locked about.hbs -o licenses/rust-crates.txt
cargo packager --release           # the installers, into target/release
```

There is deliberately no `cargo fmt --check`: the keymap is one row per action
so that it can be read down, and rustfmt explodes it.

## Writing

Comments, theme files and text in the interface are written in plain,
natural English, in whole sentences. No creative metaphors ("the theme as the
toolbar wears it") and no clipped phrasing ("Absent means the background").
Write "If the theme does not set it, the toolbar uses the background colour."
Much of the existing code does not follow this yet; do not copy its style.

## Git

Make a separate commit for every fix or new feature. Before committing, run
`cargo fmt`.

## CI and releasing

`checks.yml` (the suite, three platforms) and `bundle.yml` (installers) are
*reusable*, because a push and a release both need them. `ci.yml` runs checks
on PRs; `nightly.yml` runs them on a push to main, beside a build into a
`nightly-next` draft, and swaps that in for the rolling `nightly` release once
every bundle is there and the checks have passed;
`release.yml` is the only thing that names a version and is
`workflow_dispatch` only. `weekly.yml` fails, and GitHub sends the owner a
mail, when the pinned pdfium is more than 60 days behind the newest or
`cargo audit` finds a vulnerability in `Cargo.lock`.

**Everything downloaded is pinned.** Actions by commit SHA (the version in a
comment beside it), `cargo-packager` and `cargo-about` by version, and pdfium by tag *and*
checksum: `scripts/pdfium.sha256` holds the archives' SHA-256 sums, checked
before unpacking. The tools cargo-packager makes the AppImage with are pinned
the same way, in `scripts/appimage.sha256`, and `scripts/appimage.sh` puts
them in its cache before it runs, so it does not fetch its own. Moving pdfium means the tag in `checks.yml`, `bundle.yml`,
`scripts/pdfium.sh` and `scripts/pdfium.ps1`, and new sums.

**To release:** main green → Actions → Release → Run workflow, branch `main`,
version `0.1.0` (three numbers, no `v`). The run does checks, then `tag`
(writes the version into `Cargo.toml` and `Cargo.lock`, commits, tags, opens a
*draft*), four bundles in parallel, then publishes — so nobody downloads half a
set. Dispatching the version the tree is already at is fine.

- *A bundle failed:* dispatch the same version again; it reuses the tag and
  the draft, as long as main has not moved since. Only a published release refuses.
- *Wrong version:* delete release and tag, `git push origin :refs/tags/vX`,
  revert the "Release X" commit if there is one.
- *`git push` 403:* Settings → Actions → Workflow permissions → read and write.
- `tag` refuses any branch but `main`.

**Assets carry no version in their names** (`Moonowl-macos-arm64.dmg`,
`-macos-x64.dmg`, `-linux-x86_64.AppImage`, `-linux-amd64.deb`,
`-linux-x86_64.rpm`, `-windows-setup.exe`, `-windows.msi`, and the
command-line tool's `moonowl-cli-macos-arm64.tar.gz`, `-macos-x64.tar.gz`,
`-linux-x86_64.tar.gz` and `-windows-x64.zip`), so the notes'
download table, the README's and the website's
`releases/latest/download/<name>` links never need editing. The table is in the notes because GitHub collapses assets.

**Runner images are decisions.** Both macOS builds run on Apple silicon (Intel
cross-compiles); two DMGs, not a universal one, for size. Linux builds on
`ubuntu-22.04` for its old glibc — when that image goes (unsupported April
2027), build in an old-glibc container; do not just bump the label.

**macOS signing: ad-hoc, and two traps.** `signing-identity = "-"` seals the
whole bundle; an unsigned `.app` around a linker-signed binary fails
`codesign --verify` and Gatekeeper offers no *Open Anyway* at all.
cargo-packager always signs with the hardened runtime, which refuses an ad-hoc
`libpdfium.dylib` — hence `disable-library-validation` in `entitlements.plist`.
That is for the ad-hoc signature only: with a real certificate the bundler
signs the library under the same team, and the entitlement should then go
(the comment in `Cargo.toml` says so). Nothing is certificate-signed
or notarised; the README tells readers the first-launch steps. The `APPLE_*`
secrets are promoted under other names, because an absent secret arrives as an
empty string and a bundler goes by *presence*.

**Icons.** `icons/app-icon.svg` is the source; `document-icon.svg` is the
owl's head alone for small sizes. `scripts/icons.sh` generates everything else.
macOS documents wear `document.icns` via `Info.plist`; on Windows `build.rs`
compiles `icon.ico` into the exe with `winresource` (the bundler only puts it
on the installer); Linux ships `32x32.png` only — a file's icon there comes
from the MIME theme, and installing our own would dress every PDF on the machine.

## The licence

`MIT OR Apache-2.0`. **One `LICENSE` file carrying both texts**, not the usual
pair, because a bundler takes one path. There is deliberately no
`license-file` in `Cargo.toml` (see the comment there). `THIRD-PARTY.md` says
what is bundled and where each licence lives; adding a bundled component means
a row there and a licence text that ships. The Rust crates' notices are
generated for every bundle by `cargo about` into `licenses/rust-crates.txt`
(`about.toml`, `about.hbs`); a crate under a licence `about.toml` does not
accept fails the bundle.
