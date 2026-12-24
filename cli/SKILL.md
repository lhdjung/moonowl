---
name: moonowl
description: Use when a task involves reading, searching or changing a PDF from the command line - getting its text, finding the page that says something, its details and contents, a page as a picture, its highlights and notes, combining, splitting or comparing PDFs, making a scanned PDF searchable, or finding the LaTeX source line behind a place on a page.
---

# moonowl: PDFs from the command line

`moonowl` is the command-line tool of the Moonowl PDF reader. It runs the
reader's own code, and it never changes or writes over the files it is
given: every result goes into a new file, and an existing file is refused.

Run `moonowl --help` for every command. Add `--json` to any command except
`ocr` to get one JSON object on standard output, also when the command
fails (`{"error": ..., "code": ...}`). `moonowl --help --json` gives the
usage as `{"usage": ...}`.

## Reading a document

Reading the text costs far fewer tokens than reading page images, and the
page numbers that come back are exact.

```sh
moonowl info paper.pdf --json          # pages, details, contents with pages, signatures
moonowl text paper.pdf --json          # the text of every page, by page
moonowl text paper.pdf 5-9             # the text of pages 5 to 9
moonowl text paper.pdf 5 --blocks --json  # its headings, paragraphs and pictures
moonowl search paper.pdf "error rate" --json
moonowl render paper.pdf 7 page7.png   # look at a page: figures, tables, scans
moonowl annotations list paper.pdf --json
```

- Pages are numbered from 1 and written as `3`, `1-4`, `10-` (to the end),
  joined by commas. In JSON, `page` is that number and `label` is the
  number printed on the page, such as `iv`, which is what to cite. A
  heading in `info`'s `outline` that leads to no page has `null` for both.
- `info --json` gives `details` such as `author`, `subject`, `keywords`,
  `creator`, `producer` and `pdf_version`, each where the document has it.
- `text --blocks` puts a page with columns in the order it is read in,
  and leaves out running heads and page numbers. In JSON, each page has its
  `width` and `height` and a list of `blocks`, each with a `kind`
  (`heading`, `text`, `caption`, `note` for a footnote, or `picture`), its
  `text`, and its `area` as left, top, width and height in points. A figure,
  a table, a displayed equation, or anything whose characters the document
  does not name reliably is a `picture` with no text: use `render` to look
  at the page. "\ufffc" in a text stands for a symbol or a fraction in the
  line that is the same case, and `printed` lists where each of them is.
- `search` ignores accents, ligatures and case, as the reader's Find does.
  `--match-case` and `--whole-words` narrow it. Finding nothing is not a
  failure: the count is 0.
- Dates in JSON, such as `created`, `changed` and a signature's `when`,
  are RFC 3339 where the document gave a time and its zone, or `null`
  when the document gives none that can be read. Otherwise they say only
  what the document wrote, in the same form (ISO 8601): a time with no
  offset, such as `2024-01-01T12:00:00`, whose zone is not known, or a
  day alone, such as `2024-01-31`. A strict RFC 3339 parser refuses
  those two, so read them as local times and days.
- `annotations list --json` gives each mark's `kind`: `highlight`,
  `underline`, `strikeout`, `squiggly`, `area` (a box around a figure),
  `drawing` (a drawing's `quote` is `null`), `note` or `text box`.
  `annotations remove --highlights` takes out every kind but `note` and
  `text box`, and any note that replies to a mark it takes out, and
  `--notes` those two. A note or text box has
  `created` and `changed`, and the text output shows when it was last
  changed. A note with no words is listed with an empty `text`.
- A page with no text is usually a scan. `moonowl ocr` makes a searchable
  copy, or `render` shows the page.
- Every word that begins with `-` is read as an option. To search for
  `-5%`, or to name a file that begins with `-`, put `--` before it:
  `moonowl search paper.pdf -- -5%`.
- A title or a note's author that the document does not give is `null`.
- For a locked PDF, put the password in an environment variable and name
  it: `MOONOWL_PW=... moonowl text locked.pdf --password-env MOONOWL_PW`.
  Never put a password on the command line.

## Changing documents

```sh
moonowl pages in.pdf 1-3,7 out.pdf        # some pages as a new file
moonowl combine out.pdf a.pdf b.pdf       # several files as one
moonowl split --chapters book.pdf parts/  # a file for each chapter
moonowl compare old.pdf new.pdf diff.pdf  # differences, word by word, as a report
moonowl ocr scan.pdf                      # scan-searchable.pdf beside it
moonowl annotations remove in.pdf clean.pdf
moonowl annotations add paper.pdf findings.json checked.pdf
```

### Highlighting findings: `annotations add`

`moonowl annotations add IN.pdf FINDINGS.json OUT.pdf` saves a copy of
the document with passages highlighted, for a person to check in any
reader, such as the statistics a checking script flagged. The document
itself is never changed.

`FINDINGS.json` is a JSON list with one object for each passage:

```json
[
  {"quote": "t(498) = 3.70, p = .001", "page": 12,
   "comment": "Recomputed p = .00024.", "color": "#f2b8b0"},
  {"quote": "Bhatia & Davis, 2000"}
]
```

- `quote` (text, needed): the words of the passage. Case, accents,
  ligatures and line breaks do not matter, and any run of spaces counts
  as one, so a quote taken from `moonowl text` or from another tool's
  extracted text is found. Every other character has to be the same: a
  minus sign (−) is not a hyphen (-).
- `page` (a whole number from 1, optional): where to look first. The
  search goes outwards from there, so a wrong page still finds the
  passage. Without it the search starts at page 1.
- `comment` (text, optional): written on the highlight, where every
  reader shows it.
- `color` (optional): `#rrggbb` or `#rgb`. The default is a soft yellow.
- Other fields are ignored, and so is a field that is `null`, so a
  checking tool's whole table can be written out as it is.

Each finding is one highlight, on the occurrence nearest its page: one
that stands as whole words before one inside a longer word, and the first
on its page. A quote that runs over two pages is not found, so split it
into one finding for each page. A finding that is not found is said, and
the others are still highlighted; when none is found, no copy is saved.
A locked document is refused.

With `--json`, the answer is
`{"file", "copy", "highlighted", "findings"}`: `copy` is the copy's name,
or `null` when none was saved, and `findings` has one object for each
finding, in the order of the list, with its `quote` and the `page` and
`label` it was found on, both `null` when it was not found.

A list the tool cannot read is exit code 2 (not a list, a finding with no
quote, a page that is not a whole number, a colour that is not one) or 3
(the file is missing or is not JSON), and a page the document does not
have is 1. Each is said before anything is written.

For checking reported statistics, statcheck (R) finds them and recomputes
their p-values, and its `raw` column is the quote:
`jsonlite::write_json(data.frame(quote = res$raw, comment = ifelse(res$error, "Inconsistent", "Consistent")), "findings.json")`.

## Exit codes

0 done (also a search that finds nothing, and `annotations remove` with
nothing to remove, which saves no copy), 1 failed (also on a page the
document does not have, or when pdfium is missing), 2 not a command in a
form moonowl reads (also a page that is not a number), 3 a document could
not be found or read (also a damaged file, or one that is not a PDF), 4 a
password is needed or wrong, 5 the file to be written exists already. A
broken pipe, as with `| head`, ends the command quietly, with the code it
would have had.

A locked document opens only for `text`, `search`, `info`, `render` and
`annotations list`.
