# What Moonowl might do next

Asked in October 2026: *what do other PDF programs have that Moonowl should
have too?* The first look was at Readest, an ebook reader, and JOPDF, a free
editor for Windows. A second look, at the end of October, was at readers
built for papers and books: Skim, Sioyek, Zotero, Okular, Preview, Acrobat,
Stirling-PDF and KOReader.
A third look, in November 2026, was at Firefox's built-in viewer, which had
become an editor during the year. A fourth, in December 2026, was at Kitab
(`kitab-assessment.md`).

Only their lists of features were used, never their code. Readest is AGPL;
Okular, Sioyek, Xournal++ and PDF Arranger are GPL; JOPDF and the commercial
programs are closed. Names that are trademarks, such as Acrobat's "Liquid
Mode", are not used either.

Two questions about Moonowl itself were assessed in December 2026:
whether to keep pdfium beside lopdf (`engines-assessment.md`), and
whether to read EPUB (`epub-assessment.md`).

The test for each feature is whether it is the reader's own work, whether
the stack can do it well, and what it costs the binary.

This file lists only what is not built. What has been built is described in
AGENTS.md and the code. The plan as it stood before it was split, with the
reasoning behind each built feature, is `plans/page-edits.md` at commit
`f30fdef` (`git show f30fdef:plans/page-edits.md`).

## Next

Assessed on 4 December 2026 on what each would give a reader, whether or
not anyone has asked for it. In the order they are worth doing.

1. **A presenter view**: the current slide on the projector, and on the
   laptop the next slide, a clock and the time since the talk began
   (Skim, pdfpc). Moonowl's readers write LaTeX, it already follows
   SyncTeX, and Beamer talks are PDFs, so this is the largest gain left.
   Presenting is already a mode of the window; the second window on the
   second display is the work, and the shell already makes windows.
   Medium.
2. **A trimmed copy**, under Export: the margins `crop.rs` already
   measures, written into a new file as each page's `/CropBox`, so a
   paper reads on an e-reader or a phone. A copy rather than a change to
   the document, since every other program would show the document
   trimmed. Small.
3. **Lines and arrows**, for pointing at a figure or a row (Preview,
   Okular). The pen and the area box are built, so this is a third tool
   in the same bar, written as `/Line` with arrow ends, which every
   reader shows. Medium, for the handles to move the ends afterwards.
4. **`moonowl split --ranges`**, with a page in several parts (a cover in
   every part), from `pdfmt-assessment.md`. Small. The rest of that
   assessment's list, an `<area> <action>` grammar for every command and
   shell completions, is not worth its cost: the commands are few, the
   readers who script them are mostly agents, which read `SKILL.md`, and
   a renamed command breaks the scripts already written.
5. **Opening a list of findings in the reader.** `moonowl annotations add`
   writes them into a copy as highlights. The reader could also take the
   JSON file itself and list the findings in the sidebar, each marked as
   checked or not, without a copy. Worth it only if checking from a copy
   proves clumsy. Medium.

## Vision: a text view

Asked on 24 December 2026: should Moonowl have something like Firefox's
reading view, with the document's text in the reader's own font and size and
in the theme's colours? Yes, after 0.1.0 is released, and only if the first
stage below works on real papers. It would not hold up the release: it is
large, and nothing in 0.1.0 depends on it.

### Why

Moonowl is for long reading, and it already lets the reader choose the
colours of the page. The type is what they cannot choose. A paper in two
columns of nine-point type has to be zoomed and moved about in a narrow
window or beside an editor, and zooming is a poor answer for somebody who
needs large letters. Themes and a text view belong together: both let the
reader decide how the same document looks.

### What it is like

- One switch turns the document into a single column of text and back, and
  the reader stays at the same sentence both ways. Each document remembers
  which of the two it was in. The page as printed stays the default.
- It scrolls continuously, as the pages do. The printed page numbers stand
  in the margin, so that a page can still be cited and "go to page" works.
- The reader chooses the font from those installed, its size, the space
  between lines and the width of the column. These are settings of their
  own. None of them changes the zoom, and the zoom changes none of them.
- The theme's text, background, accent, link and selection colours are used
  as they are, so every theme works, also the reader's own. Themes get no
  new keys: a font is a matter of eyesight, not of colour. A theme that
  leaves the page as printed (Moonowl Light, Professional) gives its text
  and background colours here.
- Figures, tables and displayed equations are pictures cut from the page,
  recoloured as the page is, and as wide as the column allows. A click on
  one goes to it on the page.
- Find, highlights, comments, links, the contents and reading aloud work
  as on the page. A highlight made here is written into the PDF at the
  place where the words are printed.

### The rule that decides everything

**The text view never shows wrong text as if it were right.** A PDF does
not say what a paragraph is or in what order to read, so Moonowl has to
work it out, and will sometimes fail. Whatever it is not sure of, it shows
as a picture of that part of the page, and where a whole page is unclear, it
shows the page. A missed paragraph then costs the reader their font, and
not a sentence of the paper.

This is also why it differs from turning a PDF into Word or EPUB, which
stays under "Not planned". A converted file stands alone, with its
mistakes in it. The text view is another way to look at a document that is
still there, one key away.

### What is there already

`select::paragraphs` was tried on the first four pages of two papers from
arXiv, one in two columns (1512.03385) and one in a single column
(1706.03762):

- *Body text comes out well.* The paragraphs are whole and in the right
  order in both, across the two columns as well, and headings and captions
  are mostly blocks of their own.
- *Drawn figures fall apart* into dozens of blocks, one for each label, and
  a vertical axis title into one for each letter. They have to be found and
  shown as pictures.
- *Equations are the hard part.* A displayed equation is joined to the
  paragraph after it, and a fraction inside a line breaks the paragraph and
  leaves half of the fraction behind.
- *Page furniture is in the text*: page numbers, footnotes, and the stamp
  arXiv prints up the margin.
- Paragraphs that run over a column, a page or a figure are in two parts.

`markup::columns` finds the columns, and splitting at chapters
(`arrange.rs`) already recognises running heads and page numbers. Blitz lays
out the text, and `recolor.rs` colours the pictures. pdfium gives each
character's size and weight, for telling headings, and the structure tree
of a tagged document, which names its paragraphs and headings outright.

### Stages

1. **Blocks, with nothing new on screen.** A module in the core turns a
   page into headings, paragraphs, notes and pictures in reading order,
   each character keeping its place on the page. It is measured on about
   thirty real documents (papers in one and two columns, a book, a report,
   a tagged file, a thesis), by reading the result against the page. This
   stage is worth having alone: reading aloud and screen readers now follow
   the order the file was written in, and read out page numbers and axis
   labels. The CLI could give the blocks too.
   *Stop here if body text is often wrong or mostly shown as pictures.*
2. **A view to read in.** The switch, the four settings, the pictures and
   the shared place in the document. Before the rest is built, the layout
   is measured on a book: Blitz has never been tried on a long text, so
   only the part around the window is laid out, as only the pages near it
   are mounted now.
   *Stop here if scrolling is not as smooth as it is on pages.*
3. **The rest of the reader.** Selecting, highlights, find, links and
   reading aloud, each through the characters' places on the page, so that
   there is one way to write a mark and not two.

Large: stage 1 is medium, and stages 2 and 3 are most of the work.

### Left out

Scans, until their text has been recognised. Forms, drawing, signing,
redaction and arranging pages, which are about the page and go back to it.
Editing the text. Fonts shipped with the app, since each adds to the
binary and every system has good ones. Turning equations into text.

## Assessed: extracting statistics for meta-science

Asked in December 2026 whether the CLI could help extract summary
statistics from papers. Extraction is not where Moonowl has an advantage:
PyMuPDF, pypdfium2 and poppler already give each word with its place and
font, as fast, and GROBID rebuilds tables. What goes wrong (symbols a font
maps to the wrong character, maths with no text at all, reading order,
tables) goes wrong in every one of them, and JATS XML avoids it where a
publisher has it. What a checking script lacks is the step after: a person
going through every flag in the paper itself. RegCheck highlights its own
evidence in its web viewer, after sending the paper to hosted services;
statcheck and GRIM scripts give a table with no place in the PDF. So the
CLI's `annotations add` highlights any tool's findings in a copy that every
reader opens, on the reader's own machine.

## Not planned

- **Saving page edits and removals as a copy by default.** The default is
  already a copy where one is wanted: in the page organiser, "Save as…" is
  the main button and what Enter presses, and "Save" into the document is
  the second one, offered only when the draft can be written there. "Clean
  copy" is always a new file. What writes into the document is what
  Preview and Acrobat write into it too: highlights, notes, form fields,
  signatures, page numbers and the document's details. A copy for each of
  those would leave a file behind for every highlight. Every such write has
  undo, and removing all highlights or many pages asks first. The undo copy
  goes when the window closes, so after that an edit cannot be taken back.
- **Writing a highlight in the helper process**, so that pdfium's lock is
  not held while the document is saved. Measured on 27 November 2026, a
  highlight held the lock for 0.04 to 0.21 seconds on scans and books of
  34 to 65MB, and for 0.63 seconds on a 1,668-page encyclopedia of 30MB:
  the number of pages counts more than the size. Only a page that comes
  into view during that moment waits, and the helper would add the time it
  takes to start and to send the file both ways. Worth doing only if a
  real document holds the lock for well over a second.
- **Rewriting the page's own text.** A PDF usually carries only the
  letters its text uses, so a new letter often has no shape to draw it
  with, and lines never reflow. It works in a demonstration and fails on
  real files. Adding text ("Add text here…") gives most of what people want
  from it.
- **Word, PowerPoint or OpenDocument into PDF.** That needs an office
  suite's layout engine. At most, Moonowl could hand the file to
  LibreOffice when it is installed.
- **PDF into Word or EPUB.** The results are poor in every program,
  because a PDF does not record its paragraphs or its reading order.
  The text view above has the same difficulty, and falls back on the page.
- **Reading EPUB.** Blitz could lay out its chapters, but nearly every
  feature is built on pdfium's fixed pages and would not carry over, and
  free programs already read EPUB well. See `epub-assessment.md`.
- **Syncing, translation and reading statistics**, which are Readest's
  own ground. They would make Moonowl a different program.
- **Replacing pdfium with lopdf.** lopdf cannot draw a page or place a
  character, and pdfium cannot write the outline, page labels or an
  incremental update. Each does what the other cannot. See
  `engines-assessment.md`.
- **Choosing what a clean copy leaves out.** `markup::Leaving` can take
  out highlights or notes alone, but a sharer wants neither left in, and
  a choice in the menu would be clutter for a case nobody has.
- **The page organiser in a window of its own.** It is a view over the
  whole window, which a reader leaves with Escape; a second window would
  double the state to keep in step for little. See "Decided" in
  `page-edits.md`.
- **Stamps with words**, such as "Approved" or "Draft", which are office
  work too. "Add text here…" and a picture placed as a stamp cover them.
- **Watermarks, Bates numbers, headers and page numbers stamped on
  pages**, which are office work (see also `kitab-assessment.md`).
- **XFA forms**, a format Adobe has abandoned, which would need a much
  larger build of pdfium.
- **Scrolling sideways, or pages wrapped into a grid**, as Firefox offers.
  Both work against continuous scrolling, and the organiser already shows
  pages in a grid.
- **Showing and hiding a document's layers** (optional content). Few
  documents have them, and pdfium-render does not offer a way to switch
  them.
- **Printing several pages to a sheet**, because the print dialog does it.
  The organiser's Layout writes two pages to a sheet, or a booklet, into a
  new file.

