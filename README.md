<p align="center"><img src="icons/256x256.png" alt="" width="128"></p>

# Moonowl: a calm PDF reader for people who read a lot

Made for papers, books and reports. The page takes the colors of your theme,
and the figures keep theirs. Almost any document can become one column in your
own font. And when a journal sends you the proofs of your paper, Moonowl shows
you which words are different.

![A paper in the default light theme](./site/static/images/themes/moonowl-light.webp)
![The same page in the default dark theme, with its chart in its own colors](./site/static/images/themes/moonowl-dark.webp)

Moonowl is free and open-source forever, so it won't let you down
for basic features until you upgrade to some paid version. It was
designed by a user, for users – not by a company.

For reading:

- Choose between 21 color themes, or create your own. They color the page
  itself, and pictures and charts keep their colors
- Pick up where you left off, in every document
- Search the whole document, and preview where a link leads
- Hide the menu bar for undistracted reading
- Reflow a document into one column, in your own font and size
- Use the keyboard for everything (optional), and change any shortcut
- Have a document read aloud
- See a LaTeX document reload as you compile it, with SyncTeX both ways

For working with a document:

- Highlight, comment, and draw. Your marks go into the PDF itself, so other
  readers show them too
- Fill in forms and sign
- Remove, rotate, and reorder pages, and combine or split files
- Compare two versions word by word, such as your manuscript and the
  journal's proofs, and save the result as a report
- Make scanned pages searchable
- Black out parts of a copy, so that the words are gone and not just covered

All of this happens on your computer. The app never connects to the internet
on its own. There is also a
[command-line tool](site/content/docs/command-line.md)
for scripts and AI agents.

The [documentation](site/content/docs) explains each
feature, and [this overview](plans/ABOUT.md) says what Moonowl does not do.

Moonowl is fast and lean: Rust throughout, with pdfium rendering the pages. The app is just ~27 MB, PDF engine included.
Respect for computer resources as well as for user experience.

## Installation

Download and run:

| | |
|---|---|
| **macOS** | [Apple silicon](../../releases/latest/download/Moonowl-macos-arm64.dmg) / [Intel](../../releases/latest/download/Moonowl-macos-x64.dmg) |
| **Linux** | [AppImage](../../releases/latest/download/Moonowl-linux-x86_64.AppImage) / [.deb](../../releases/latest/download/Moonowl-linux-amd64.deb) / [.rpm](../../releases/latest/download/Moonowl-linux-x86_64.rpm) |
| **Windows** | [Installer](../../releases/latest/download/Moonowl-windows-setup.exe) / [.msi](../../releases/latest/download/Moonowl-windows.msi) |
| **Command line** | [macOS, Apple silicon](../../releases/latest/download/moonowl-cli-macos-arm64.tar.gz) / [macOS, Intel](../../releases/latest/download/moonowl-cli-macos-x64.tar.gz) / [Linux](../../releases/latest/download/moonowl-cli-linux-x86_64.tar.gz) / [Windows](../../releases/latest/download/moonowl-cli-windows-x64.zip) |

Those links always point at the newest build; [every release](../../releases)
is listed if you want a particular one.

> **macOS first launch:** macOS blocks the app because it is not signed. After
> the warning, open *System Settings → Privacy & Security*, scroll to the
> *Security* section, click *Open Anyway*, and confirm. Do the same again when
> opening a PDF with Moonowl for the first time.

> **Windows first launch:** SmartScreen blocks it. Click *More info* on the
> warning, then *Run anyway*. The installer needs no administrator rights: it
> installs for the current user alone. The `.msi` installs for every user of
> the machine and does need them.

> **Not yet tried on a real Windows computer:** printing, text recognition,
> and reading aloud. If you use one of them there, please
> [say how it went](../../issues).

## Developer build

With a local copy of the repo, a single command packages and installs the app:

```sh
# macOS and Linux
./scripts/install.sh
```
```powershell
# Windows
.\scripts\install.ps1
```

It fetches pdfium, builds the release, packages it and installs
it — on macOS into `/Applications`, on Linux through `apt`, `dnf` or an
AppImage in `~/.local/bin`, on Windows through the installer.

You need the Rust toolchain, plus the Xcode command line tools on macOS or
`libfontconfig1-dev` on Linux. Nothing else because pdfium comes from
[pdfium-binaries] and everything else is a crate. As you build the app
rather than download it, neither Gatekeeper nor SmartScreen is triggered,
so there is no *Open Anyway* step.

The app is one Rust binary, with pdfium as its one shared library: [Dioxus] Native with [Blitz] laying out real HTML
and CSS instead of a webview. To work on it, run `./scripts/pdfium.sh` once and
then the usual `cargo run`, `cargo run -- FILE` and `cargo test`.

[Dioxus]: https://dioxuslabs.com
[Blitz]: https://github.com/DioxusLabs/blitz
[pdfium-binaries]: https://github.com/bblanchon/pdfium-binaries

## AI usage
The code was written by Claude (mostly Opus 5.5, with other Opus, Fable, and Sonnet models), but I had a strong vision
for the UI and kept complaining to Claude until I liked the result.

## Naming

I named the app after the [rusty-barred owl](https://en.wikipedia.org/wiki/Rusty-barred_owl).
Night owls might appreciate dark themes. Also, Rust.
