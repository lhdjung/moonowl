+++
title = "Writing in LaTeX"
description = "Reloading after each compile, and jumping between the PDF and your editor with SyncTeX."
weight = 65
+++

## Reloading

Leave the PDF open while you work. Each time LaTeX writes a new one, Moonowl
loads it and keeps your place and zoom. It waits until the file is complete,
so you won't lose the page in the middle of a compile.

Highlights are written into the PDF, so LaTeX overwrites them. Moonowl
remembers them and offers to
[restore them](@/docs/marking-up.md#when-a-latex-document-is-compiled-again)
in the sidebar.

## From the PDF to your editor

Compile with SyncTeX turned on:

```sh
pdflatex -synctex=1 paper.tex
```

Many editors and `latexmk` setups already do this. You can tell by a file
called `paper.synctex.gz` next to the PDF, which has to stay there.

Then open Settings, go to Reading, and pick your editor under "Editor for
LaTeX sources". VS Code, Zed, Sublime Text, TeXstudio and Emacs are listed.

Now hold ⇧⌘ (Ctrl+Shift on Windows and Linux) and click a word in the PDF.
Your editor opens the source at that line.

For any other editor, type its command under "Editor command". Moonowl puts in
the file for `%file` and the line number for `%line`. This is the one for VS
Code:

```
code --goto %file:%line
```

If the path to your editor has spaces in it, put it in double quotes.

## From your editor to the PDF

This direction is set up in the editor. Have it run Moonowl with the line
number, the source file and the PDF. On a Mac, that is:

```sh
/Applications/Moonowl.app/Contents/MacOS/Moonowl --synctex-forward 57:0:paper.tex paper.pdf
```

Here, 57 is the line. The number after it is the column, which Moonowl does
not use, so 0 will do. Moonowl goes to the page and selects the line of text.

The program is in a different place on each system. Settings shows where yours
is, in the note under "Editor command".

| | |
|---|---|
| macOS | `/Applications/Moonowl.app/Contents/MacOS/Moonowl` |
| Linux, from the .deb or .rpm | `/usr/bin/Moonowl` |
| Linux, AppImage | the AppImage file itself |
| Windows | `Moonowl.exe`, in the folder where it was installed |

Write out the whole path. If you only write `Moonowl`, your system may start the
separate
[command-line tool](@/docs/command-line.md#finding-a-latex-source-line-moonowl-synctex)
instead, because macOS and Windows don't tell its name, `moonowl`, apart from
the app's. The tool looks up the same places but does not show them in the app.

On macOS and Linux, the document moves in the window you already have open. On
Windows, each call opens a new window for now.

## Showing your slides

For a talk made with Beamer, see [Presenting](@/docs/reading.md#presenting).
