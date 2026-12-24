# moonowl

What the Moonowl reader does with documents, from the command line:
reading a document's text, searching it, describing it and saving a page as
a picture; combining files, saving some pages as a new file, splitting a
book at its chapters, comparing two versions with a PDF report, recognising
text on scanned pages, listing annotations, saving a copy without them or
with a list of passages highlighted,
and SyncTeX lookups. Every command is a thin layer over `moonowl-core`
(`../core`), the same code the reader runs.

```sh
moonowl text paper.pdf 5-9                  # the text of pages 5 to 9
moonowl text --blocks paper.pdf 5           # as headings, paragraphs and pictures
moonowl search paper.pdf "error rate"       # every place, with its sentence
moonowl info paper.pdf                      # pages, details, contents, signatures
moonowl render paper.pdf 7 page7.png        # a page as a picture
moonowl combine all.pdf one.pdf two.pdf
moonowl pages book.pdf 1-3,7,10- excerpt.pdf
moonowl split --chapters book.pdf chapters/
moonowl compare draft-1.pdf draft-2.pdf changes.pdf
moonowl ocr scans/                          # every PDF in it, each as NAME-searchable.pdf
moonowl ocr scans/ --skip-existing          # only the files without a copy yet
moonowl ocr a.pdf b.pdf --into searchable/  # the copies in another folder
moonowl ocr scan.pdf --to scan-text.pdf     # one copy, named
moonowl annotations list paper.pdf          # every highlight and note
moonowl annotations remove paper.pdf clean.pdf  # a copy without them
moonowl annotations add paper.pdf findings.json checked.pdf  # passages highlighted
moonowl synctex paper.pdf 3 120 400         # the source line of a place
moonowl synctex paper.pdf paper.tex 57      # the place of a source line
moonowl skill                               # instructions for AI agents
```

No command writes over an existing file. Every command but `ocr` takes
`--json` and then prints one JSON object, also when it fails. A locked
document opens for the commands that read, with `--password-env NAME`
naming an environment variable that holds the password. `moonowl --help`
lists every command, its options and the exit codes, and `SKILL.md` says
the same for agents. `SKILL.md` (also printed by `moonowl skill`) is
where the findings file that `annotations add` reads is described in
full.

## Installing

Every release carries the tool as an archive for each platform, with
pdfium beside it, so it needs no Rust; the website's command-line page
says how to put it on your PATH. To build it from source instead:

`scripts/install-cli.sh` builds it and installs it as `~/.local/bin/moonowl`,
with pdfium beside it in `~/.local/lib/Moonowl`, on macOS and Linux.
On Windows, `scripts/install-cli.ps1` installs it as `moonowl.exe` in
`%LOCALAPPDATA%\Programs\moonowl-cli`, with `pdfium.dll` beside it, and
puts that folder on your PATH. It has a folder of its own because Windows
does not tell `moonowl.exe` and the app's `Moonowl.exe` apart.

In the workspace it is built as `moonowl-cli` (`cargo build -p moonowl-cli`),
since it shares the target folder with the app's `Moonowl`, and macOS does
not tell `moonowl` and `Moonowl` apart. A debug build finds the pdfium that
`scripts/pdfium.sh` downloaded by itself.
