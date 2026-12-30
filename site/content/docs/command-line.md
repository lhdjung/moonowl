+++
title = "Command line"
description = "The moonowl command: reading, searching, combining, splitting and comparing PDFs from a terminal or a script."
weight = 80
+++

Moonowl comes with a command-line tool that does much of what the reader
does to documents: it reads a document's text, searches it,
describes it, saves a page as a picture, combines and splits files,
compares two versions, makes scanned pages searchable, lists and adds
highlights, and finds the LaTeX source line behind a place on a page. It
runs the same code as the reader, so it finds the same words and writes
the same files.

The tool never changes the files you give it. Every result goes into a new
file, and if a file already has the name you give, the command stops
without writing anything.

## Installing it

The tool is a separate download from the app. Each download is a folder,
`moonowl-cli`, that holds the tool, the PDF engine it needs, and the
license texts:

- macOS: [Apple silicon](https://github.com/lhdjung/moonowl/releases/latest/download/moonowl-cli-macos-arm64.tar.gz) or
  [Intel](https://github.com/lhdjung/moonowl/releases/latest/download/moonowl-cli-macos-x64.tar.gz)
- [Linux](https://github.com/lhdjung/moonowl/releases/latest/download/moonowl-cli-linux-x86_64.tar.gz), for x86-64
- [Windows](https://github.com/lhdjung/moonowl/releases/latest/download/moonowl-cli-windows-x64.zip)

On macOS and Linux, unpack it, move the folder somewhere permanent, and
link the tool into a folder on your `PATH`. For example, for a Mac with
Apple silicon:

```sh
tar xzf moonowl-cli-macos-arm64.tar.gz
mkdir -p ~/.local/lib ~/.local/bin
mv moonowl-cli ~/.local/lib/
ln -s ~/.local/lib/moonowl-cli/moonowl ~/.local/bin/moonowl
```

On a Mac, a file downloaded in a browser is quarantined, and macOS refuses
to run the tool because it is not signed by a registered developer. Run
this once, before you try the tool:

```sh
xattr -dr com.apple.quarantine ~/.local/lib/moonowl-cli
```

If your shell does not find `moonowl` afterwards, add `~/.local/bin` to
your `PATH`.

On Windows, unpack the folder into your programs folder and add it to your
`PATH`, in PowerShell:

```powershell
Expand-Archive moonowl-cli-windows-x64.zip "$env:LOCALAPPDATA\Programs" -Force
$path = [Environment]::GetEnvironmentVariable("Path", "User")
[Environment]::SetEnvironmentVariable("Path", "$path;$env:LOCALAPPDATA\Programs\moonowl-cli", "User")
```

Open a new terminal afterwards so that it sees the change. To update the
tool later, run only the first line again.

### Building it from source

With [Rust](https://rustup.rs) and a copy of Moonowl's source code, run
`sh scripts/install-cli.sh` in the source folder on macOS and Linux. It
installs the tool as `~/.local/bin/moonowl`, with the PDF engine in
`~/.local/lib/Moonowl`. On Windows, run `scripts\install-cli.ps1` in
PowerShell. It installs the tool as `moonowl.exe` in
`%LOCALAPPDATA%\Programs\moonowl-cli` and adds that folder to your `PATH`.

## Naming pages

Pages are numbered from 1, whatever the document prints on them. You can
name one page (`3`), a range (`1-4`), a range to the end (`10-`), or
several of these joined by commas, with no spaces: `1-3,7,10-`. A page the
document does not have stops the command.

Where a command prints a page, it uses the number printed on the page
itself, such as "iv" or "A-1", if the document has such labels.

## Reading the text: `moonowl text`

```sh
moonowl text paper.pdf          # every page
moonowl text paper.pdf 5-9      # pages 5 to 9
```

This prints the text of the document, or of the pages you name, in
reading order. Pages are separated by a blank line. A page with no text,
such as a scan, prints nothing; `moonowl ocr` can make a copy whose
scanned pages have text.

With `--json`, the answer is `{"file", "pages"}`, and each page named is
listed as `{"page", "label", "text"}`, with an empty text if the page has
none.

### Headings, paragraphs and pictures: `--blocks`

```sh
moonowl text --blocks paper.pdf 5
```

This takes each page apart into headings, paragraphs, captions, footnotes
and pictures, in the order they are read in. Columns are read one after the
other, words broken at the end of a line are put together again, and running
heads and page numbers are left out.

A PDF does not say what a table or an equation is, and some do not say
which characters they show. Figures, tables, displayed equations and
anything else that could come out wrong are therefore given as pictures,
with their place on the page in points:
`[Picture on page 5, 387.3 by 227.1 points at 76.5, 70]`. `moonowl render`
shows the page itself. For a symbol or a fraction inside a line that could
come out wrong, the text has the character U+FFFC.

With `--json`, each page has its `width`, its `height` and its `blocks`.
Each block is `{"kind", "area", "text", "printed"}`. The kind is `heading`,
`text`, `caption`, `note` or `picture`. The area is the left edge, the top
edge, the width and the height, in points from the top left corner of the
page. `printed` lists the areas of the symbols left out of the text, in
order.

## Searching: `moonowl search`

```sh
moonowl search paper.pdf "error rate"
moonowl search paper.pdf "Table 2" --match-case --whole-words
```

This prints every place where the words occur, one line each, with the
page and the line of text around them. The words found are in square
brackets:

```
p. 12: The [error rate] fell to 3%.
```

The search works like Find in the reader: it ignores capitals, accents and
ligatures, and finds words that are split across two lines. Put the words
in quotes if there are several.

- `--match-case` tells capitals from small letters.
- `--whole-words` finds only whole words, so "cat" does not find
  "category".

Finding nothing is not an error. The command says so and ends normally.
With `--json`, the answer is `{"file", "words", "count", "matches"}`, and
each match is `{"page", "label", "before", "match", "after"}`.

## Describing a document: `moonowl info`

```sh
moonowl info paper.pdf
```

This prints the document's title and details (author, subject, keywords,
the program that made it and its PDF version), whether it is encrypted,
its signatures, the files attached to it, and its table of contents with
the page each heading leads to.

With `--json`, the answer also gives the number of pages, the size of the
first page in points, and the dates the document was created and last
changed. The details are under `author`, `subject`, `keywords`, `creator`,
`producer` and `pdf_version`, each where the document has it. A heading
that leads to no page has `null` for its page and label.

## Saving a page as a picture: `moonowl render`

```sh
moonowl render paper.pdf 7 page7.png
```

This saves one page as a PNG at 150 dpi, in the document's own colors
rather than a theme's. It is useful to look at a figure, a table or a scan.

## Combining files: `moonowl combine`

```sh
moonowl combine all.pdf one.pdf two.pdf three.pdf
```

This puts every page of each file, in the order given, into a new file.
Note that the new file's name comes first. Headings, links between the pages
and form fields are kept.

## Saving some pages as a new file: `moonowl pages`

```sh
moonowl pages book.pdf 1-3,7,10- excerpt.pdf
```

This saves the pages you name, in the order you name them, as a new file.
A page named twice is in the new file twice. If a link led to a page that
was left out, it leads nowhere in the new file, and the command says so.

## Splitting a book at its chapters: `moonowl split`

```sh
moonowl split --chapters book.pdf chapters/
```

This saves each chapter as a file of its own in the folder, which is made
if it does not exist. It splits the way "Split at each chapter" does in
the reader's page organizer. The chapters are the headings at the top
level of the table of contents, or the headings under the title where the
title is the only heading at the top. The pages before the first chapter
are saved as "Front matter". If a chapter begins partway down a page and
the previous chapter's text is above it, that page goes into both files.

The files are numbered and named after their chapters, as in
`1-Introduction.pdf`, or `01-Introduction.pdf` when there are ten or more. If any of them exists already, nothing is written.
A document whose contents have fewer than two chapters cannot be split.
`--chapters` is required, since it is so far the only way to split.

## Comparing two versions: `moonowl compare`

```sh
moonowl compare draft-1.pdf draft-2.pdf changes.pdf
```

This compares the two files word by word, as "Compare with…" does in the
reader, and saves the comparison as a PDF report: the pages of both files
side by side with the differences marked, followed by every difference in
words. Give the older version first. The command prints how many
differences it found.

## Making scanned pages searchable: `moonowl ocr`

```sh
moonowl ocr scan.pdf                        # scan-searchable.pdf, beside it
moonowl ocr scan.pdf --to scan-text.pdf     # one copy, with a name you choose
moonowl ocr scans/                          # every PDF in the folder
moonowl ocr a.pdf b.pdf --into searchable/  # the copies in another folder
moonowl ocr scans/ --skip-existing          # only files that have no copy yet
```

This saves a copy of each document with the words on its scanned pages
written into it as text that is not drawn, so that the copy can be
searched and its text selected and copied. The document itself is not
changed. The words are recognized by macOS's own text recognition on a
Mac, by Windows' own on Windows, and by
[Tesseract](https://github.com/tesseract-ocr/tesseract) on Linux, which
has to be installed.

A copy is saved beside its document as `NAME-searchable.pdf`. A folder
means every PDF directly in it, but not in the folders inside it. Several
files are recognized at once, up to four at a time.

- `--to OUT.pdf` names the copy, when there is one document.
- `--into FOLDER` puts the copies in another folder, which is made if it
  does not exist.
- `--skip-existing` passes over documents that have a copy already, so
  you can run the same command again after adding new scans to a folder.

A copy made by an earlier run is not recognized again when you name the
folder it is in. A document with no scanned pages, or none with words on
them, gets no copy, and neither does one where a page could not be read,
so that running the command again tries that page again. An encrypted or
digitally signed document is refused. `ocr` does not take `--json`.

## Listing highlights and notes: `moonowl annotations list`

```sh
moonowl annotations list paper.pdf
```

This lists, by page, every highlight, underline, strike-out, squiggly
underline, box around an area and drawing in the document, with the words
under it, its color, its date and its comment. Then it lists every sticky
note and text box, with who left it and when.

With `--json`, the answer is `{"file", "annotations"}`. Each annotation
has a `kind`: `highlight`, `underline`, `strikeout`, `squiggly`, `area`,
`drawing`, `note` or `text box`. A mark has `page`, `label`, `color`,
`created`, `quote` (the words under it, or `null` for a drawing) and
`comment`. A note or text box has `page`, `label`, `author`, `created`,
`changed` and `text`.

## Saving a copy without them: `moonowl annotations remove`

```sh
moonowl annotations remove paper.pdf clean.pdf
moonowl annotations remove paper.pdf --highlights clean.pdf
```

This saves a copy without highlights, notes and comments, as "Clean copy"
does in the reader. Links, form fields and signatures stay.

- `--highlights` takes out only the marks: highlights, underlines,
  strike-outs, boxed areas and drawings, and any note that replies to
  one of them.
- `--notes` takes out only the notes: sticky notes, text boxes, and
  comments other programs left on shapes.

If the document has nothing to remove, no copy is saved, and the command
still ends normally.

## Highlighting a list of passages: `moonowl annotations add`

```sh
moonowl annotations add paper.pdf findings.json checked.pdf
```

This saves a copy with each passage in a list highlighted, with a comment
on it, so that a person can check them in any PDF reader. It is meant for
the output of a script, such as the statistics a checking tool flagged.

The list is a JSON file with one object for each passage:

```json
[
  {"quote": "t(498) = 3.70, p = .001", "page": 12,
   "comment": "Recomputed p = .00024.", "color": "#f2b8b0"},
  {"quote": "Bhatia & Davis, 2000"}
]
```

- `quote` is the only field you need: the words of the passage. Capitals,
  accents, ligatures and line breaks do not matter, and any run of spaces
  counts as one. Every other character has to match: a minus sign (−) is
  not a hyphen (-).
- `page` is where to look first, counted from 1. The search goes outwards
  from that page, so a wrong page still finds the passage. Without it, the
  search starts at page 1.
- `comment` is written on the highlight, where every reader shows it.
- `color` is `#rrggbb` or `#rgb`. The default is a soft yellow.

Any other field is ignored, and so is a field that is `null`, so a
checking tool's whole table can be written out as it is. A passage that
runs over two pages is not found; split it into one passage for each page.
The command says which passages it did not find and highlights the rest.
If it finds none, no copy is saved. A locked document is refused.

With `--json`, the answer is `{"file", "copy", "highlighted", "findings"}`.
`copy` is the copy's name, or `null` if none was saved, and each finding
is `{"quote", "page", "label"}`, in the order of the list, with `null`
for a passage that was not found.

## Finding a LaTeX source line: `moonowl synctex`

```sh
moonowl synctex paper.pdf 3 120 400     # the source line behind a place
moonowl synctex paper.pdf paper.tex 57  # the place a source line made
```

This reads the SyncTeX file that LaTeX writes beside the PDF when it is
run with `-synctex=1`.

Given a page and a place on it, it prints the source file and line that
made the place, as `paper.tex:57`. The place is in points (1/72 inch),
measured from the top left of the page.

Given a source file and a line, it prints the page and the place on it
that the line made, as `page 3 at 72.0 400.5`, in points from the top
left.

## Instructions for AI agents: `moonowl skill`

```sh
moonowl skill > SKILL.md
```

This prints instructions that tell an AI agent, such as Claude Code, how
to use the tool, as a `SKILL.md` file. It describes every command, the
JSON answers and the list of passages that `annotations add` reads.

## Getting help: `moonowl help`

`moonowl help`, `moonowl --help` and `moonowl -h` print every command,
its options and the exit codes. The full text is at the end of this page.

## Options for every command

- `--json` prints one JSON object instead of text, also when the command
  fails. A failure is then `{"error", "code"}`, and a command that only
  says it is done answers `{"said"}`. With `--help`, the usage is
  `{"usage"}`. Every command but `ocr` takes it.
- `--password-env NAME` opens a document locked with a password. Put the
  password in an environment variable and give its name:

  ```sh
  MOONOWL_PW='secret' moonowl text locked.pdf --password-env MOONOWL_PW
  ```

  The tool asks for the variable's name rather than the password, because
  other users of the computer can see a command line. Only `text`,
  `search`, `info`, `render` and `annotations list` can open a locked
  document.
- `--` ends the options: every word after it is a name, even one that
  begins with a dash. Without it, such a word is taken as an option. To
  search for "-5%", type `moonowl search paper.pdf -- -5%`.

The options can go anywhere after the command.

## Exit codes

Each command ends with a code that says how it went, for scripts to check.

| Code | Meaning |
|------|---------|
| 0 | The command did what it was asked. A search that finds nothing ends with 0, and so does `annotations remove` on a document with nothing to remove. |
| 1 | The command failed, for example on a page the document does not have. |
| 2 | The command was not written in a form the tool reads, such as a page that is not a number. |
| 3 | A document could not be found or read, for example because it is damaged or is not a PDF. |
| 4 | A document needs a password, or the password is wrong. |
| 5 | The file to be written exists already. |

When `ocr` recognizes several files and they fail in different ways, the
code is 1.

## Everything `moonowl --help` prints

{{ <cli_usage /> }}
