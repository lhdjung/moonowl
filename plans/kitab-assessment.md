# Kitab: what Moonowl might take from it

**Status, 29 November 2026.** Items 1 to 3 below are built: the reading
commands in `moonowl-cli` with `--json`, exit codes and `cli/SKILL.md`;
`scripts/time-to-page.sh`; and `Viewer::hide`. The command palette is
not, for the reasons under "Not worth taking".

Asked on 29 November 2026: Kitab is a new reader. What does it do well, and
what could Moonowl usefully take from it?

[Kitab](https://github.com/t21dev/kitab) is a desktop reader written in
Rust, released as 1.0.0 on 18 November 2026. GPUI, the interface framework
of the Zed editor, draws the window, and MuPDF draws the pages. It opens
PDF, EPUB, MOBI, FB2, comics, DjVu, XPS and Markdown, and it is built
Windows first: it is in the Microsoft Store, and its benchmarks are against
SumatraPDF. It is about 180,000 lines in sixteen crates.

Kitab is AGPL-3.0, because MuPDF is. This assessment takes ideas from its
documentation (README, DESIGN.md, docs/PLAN.md, the agent skill) and the
shape of its code, and none of the code itself.

## What Moonowl does already

Most of what Kitab's README lists under "Why it is fast" is in Moonowl too,
often by the same reasoning:

- The window appears with the first page already in it. Moonowl opens the
  launch document on the main thread before anything is drawn, and makes,
  places and draws a window in one turn of the shell.
- Opening, drawing, searching and saving happen off the thread that draws
  the window.
- Only pages near the view are drawn, and a page past `MAX_PIXELS` is a
  stretched whole page with only the visible part drawn sharp. Kitab does
  the same with tiles.
- Every place that holds pages has a cap. Kitab caps its page cache in
  megabytes; Moonowl caps the mounted pages, the thumbnail band, the search
  index and the annotation queue.
- An idle window draws nothing. `tests/settle.rs` checks this; Kitab
  measures it from outside.
- Find starts at the page being read and goes outwards.

Feature by feature, Moonowl also has: highlights as standard annotations,
forms with undo, reloading a PDF that changes on disk, page labels
everywhere, back and forward, presentation mode, a keymap file, themes as
files, and a command-line tool over the same core as the app.

## Where Moonowl differs on purpose

These are differences of aim, not gaps, and `roadmap.md` already decides
most of them:

- **Formats.** Kitab's reach comes from MuPDF, which lays out EPUB and
  reads DjVu. pdfium does neither, and the roadmap rules out EPUB.
- **A library.** Kitab opens on a Home screen of covers, shelves,
  collections, watched folders and reading statistics. The roadmap rules
  out reading statistics as Readest's ground, and the shelves belong with
  them.
- **Tabs restored.** Kitab reopens every tab after a restart. Moonowl
  reopens the one document read last.
- **Page colour.** Kitab offers three page colours: the document's own,
  dark pages, or the theme's paper and ink. Moonowl's recolouring keeps
  hue and colour in pictures, which is more than Kitab does.
- **The toolbar.** Kitab's controls are icons in a floating dock that can
  fade while reading. The brief asks for a symbol and a label on each
  control.
- **Translations.** Kitab ships twelve languages as JSON files. Moonowl is
  in English only, and nothing in the brief asks for more.
- **Rendering on several threads.** Kitab runs a pool of MuPDF workers on
  one document. pdfium allows one thread at a time, so Moonowl cannot.

## What is worth adopting

### 1. Reading commands in `moonowl-cli`, built for scripts and agents

This is the clearest gain. Kitab's command-line tool is designed to be used
by AI agents such as Claude Code, and its reasoning holds for Moonowl: a
model reading the text of a paper uses far fewer tokens than one reading
its page images, and a page number that comes back exact can be cited.

`moonowl` today combines, splits, compares, recognises text and lists
annotations. It cannot read a document. Kitab's reading commands map onto
code Moonowl's core already has:

| Kitab | What it does | Moonowl's core |
|---|---|---|
| `text FILE --pages R` | the text in reading order, with optional page markers | `export.rs` already writes the document's text |
| `search FILE QUERY` | every match with its page and line | `search.rs`, with the fold, whole words and match case |
| `info FILE` | pages, page size, outline, encryption, signatures | `layout.rs` measures pages, `outline.rs`, `sign.rs` reads signatures |
| `render FILE --page N -o OUT.png` | a page as a picture | `export.rs` already saves a page as a PNG |

Three conventions go with them, and all three are cheap:

- `--json` on every command prints one JSON object, so an agent does not
  parse prose.
- The exit codes are stable and written in the help: 0 for success, 1 for
  a failed operation, 2 for a usage error, 3 for an input that cannot be
  read, 4 for a password needed or wrong, 5 for an output that exists.
  Moonowl already exits with 2 on a usage error.
- A password is read from an environment variable named by
  `--password-env`, never from the command line, where other users can see
  it in the process list.

Kitab also ships a skill file for agents (`kitab agent-skill --install
claude` copies it into place) and an `llms.txt`. A `SKILL.md` in the
repository, which the installer could copy, is enough for Moonowl.

Kitab's `markdown` command, with headings and lists, is not worth copying.
MuPDF knows a page's blocks and font sizes and pdfium tells far less, and
`roadmap.md` already explains why converting a PDF into another format
gives poor results. Text with page markers gives an agent most of the
value.

### 2. A measured time to the first page

Kitab measures how long it takes from starting the process to a sharp
first page, from outside the app, fifteen times after two warm-up runs,
and compares the result with SumatraPDF on the same machine. It publishes
the numbers in its README, including the ones where SumatraPDF wins, and
it fails CI on a regression of more than 10%.

Moonowl measures memory and renders (`stats.rs`, `tests/cost.rs`) but not
how long a launch takes. The cheapest useful version is a trace in the app
itself: with an environment variable set, the release build prints the
time from process start to the first page drawn, and then quits. A script
runs it a dozen times on a fixture and prints the median. That is enough
to notice a slower launch. Comparing against Preview or Skim from outside
needs screen capture, and can wait until someone asks how Moonowl compares.

*Measured* on 29 November 2026, on an Apple silicon Mac with a 17-page
paper: 640ms from the start of `main` to the first page on screen, and
652ms from starting the process. Kitab reports 253ms on Windows against
SumatraPDF's 401ms. The two machines differ, so the numbers say only that
Moonowl's launch is worth looking into.

*Looked into* the same day. About 300ms of a launch was macOS's animation
of the window being maximized: the renderer was ready, but the message
saying so went through the event loop's proxy, which macOS does not serve
during the animation, so nothing was drawn until it ended. The shell now
makes the renderer ready as soon as it is resumed (`Shell::finish_resume`).
Timed alternately while another program loaded the machine, the old build
took a median of 930ms and the new one 470ms; on a quiet machine a launch
is now about 310ms. What remains is mostly AppKit and Blitz: about 40ms to
open the document, 40ms for the event loop, 60ms to make the window, 35ms
for Blitz's document, 15ms for the first build of the interface, 20ms for
the first layout, 17ms for the graphics device and 25ms to draw the page.

### 3. A hidden window gives its pages back

Kitab lets a tab in the background drop its pages after 60 seconds, and
drops its MuPDF document too. In Moonowl, a window that sits in a tab
behind another, or is minimised, keeps its mounted pages and their
textures for as long as it lives.

*Measured* on 29 November 2026: one window with a paper open costs 257MB,
and five cost 785MB, so each window beyond the first costs about 130MB.
Most of that is graphics memory. The page textures alone were about 60MB
per window, with one page mounted: a page at a maximised window's size on
a Retina screen, kept as the page and its recoloured copy. The rest is the
window's own graphics device and surfaces, which a hidden window still
needs.

So a window that cannot be seen for a minute now mounts no pages, and
mounts them again when it is shown (`Viewer::hide`, `emit::HIDDEN_FOR`).
Hiding the app took a window from 280MB to 206MB.

## Worth knowing for later

- **Signing with a certificate may be smaller than
  `signing-assessment.md` expects.** Kitab signs with a `.pfx` or `.p12`
  file and checks the signatures in a document when it opens, in about
  1,400 lines of Rust. Its code is AGPL and cannot come into Moonowl. The
  crates it is built on can: the RustCrypto crates `cms`, `x509-cert`,
  `rsa`, `p256`, `p384` and `p12-keystore` are MIT or Apache-2.0. If
  certificate signing is ever taken up, Moonowl would write its own code
  on those crates, and Kitab's size is a rough guide to the work. Their
  cost to the binary would need measuring.
- **Read aloud.** Kitab reads with the system's voices, marks the word
  being read and scrolls with it. Moonowl now reads aloud too, with the
  system's voice, and marks the sentence being read rather than the word.
- **Drawing and shapes.** Kitab has pen, highlighter, lines, arrows,
  rectangles and ellipses. Moonowl now draws with a pen and a
  highlighter. Shapes are under "Further down" in `roadmap.md`.
- **Distribution.** Kitab is in the Microsoft Store, a Homebrew tap, a
  Scoop bucket and Flatpak, and every release lists each file's SHA-256
  sum. A Homebrew cask in a tap of Moonowl's own would be cheap, since the
  DMG names never change. Checksums in the release notes would cost one
  step in `release.yml`.

## Not worth taking

- **A command palette.** Kitab's ⌘K palette finds commands, open tabs,
  recent files and headings by typing a few letters. Moonowl's keymap
  already lists every action, so it would be cheap. But Moonowl's toolbar
  and menus already show every action with a label, and a palette would be
  a second way to do the same thing. It is worth building only if the menus
  become hard to search.
- **A quick blurred render before the sharp one.** Kitab draws a page at
  low resolution first, so something appears sooner. With pdfium's single
  lock, the blurred pass would delay the sharp render of the next page by
  the same time. It is worth reconsidering only if fast scrolling shows
  blank pages.
- **An "Ultra" performance mode and layout presets.** Each turns other
  settings on and off, which the brief forbids. Ultra mode mainly turns
  off shadows and animations, which Moonowl does not have.
- **Watermarks, page numbers stamped on pages and compression presets.**
  `roadmap.md` already rules out watermarks and leaves stamped numbers for
  later. "Smaller copy" already compresses.
- **Crash recovery for form fields and Markdown edits.** Moonowl writes
  each change to a form field at once, and it does not edit Markdown.
