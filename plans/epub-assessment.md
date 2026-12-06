# EPUB: can and should Moonowl read it?

Asked on 7 December 2026: can Moonowl support EPUB, and should it?

**Answer: it can, more easily than most PDF readers could, but it should
not, at least not now.** Moonowl already contains an HTML and CSS engine,
so laying out an EPUB's text is within reach. But almost everything else
in the app is built on fixed pages drawn by pdfium, and very little of it
would carry over. EPUB support would be a second reader inside the first,
for books that other free programs already read well.

## What an EPUB is

An EPUB is a zip file of XHTML chapters, CSS, fonts and pictures. A
manifest (the OPF file) lists the chapters in reading order, and a
navigation document gives the table of contents. Most books are
reflowable: the text has no pages and is laid out to fit the window. A
few, such as picture books and comics, have a fixed layout, one XHTML or
SVG page per spread.

## Can it?

Yes. The parts are mostly in the build already:

- **Layout.** Blitz is an HTML and CSS engine. The interface is drawn by
  it, and `blitz-html` already parses HTML and XHTML (with html5ever and
  xml5ever). A chapter could be laid out as a document of its own, in the
  theme's colours and font size, by the same code that draws the toolbar.
  A PDF-only reader would need a whole web engine for this; Moonowl has
  one.
- **Scrolling.** A reflowable book scrolls continuously, which is the
  brief's strong default. Blitz has no CSS fragmentation or columns, so
  pages that turn would have to be cut by Moonowl itself. Since the brief
  prefers scrolling, that can wait.
- **The rest of the file.** quick-xml and roxmltree for the manifest, and
  flate2 for the zip's compression, are in the tree. Reading a zip needs
  either the `zip` crate or about a hundred lines.
- **Themes.** A theme's ink, paper and accent would be CSS, which is
  simpler than recolouring pixels.

What would be hard:

- **Book CSS.** Publishers' stylesheets use floats, drop caps, `@font-face`
  with embedded and sometimes obfuscated fonts, vertical text, ruby and
  MathML. Blitz handles some of these and not others, and every gap shows
  as a wrong-looking book. Where Blitz falls short, the fix goes into the
  fork, as it does for the interface.
- **Size and speed.** A long chapter is tens of thousands of words in one
  DOM. Blitz lays out the interface, not books, so it has not been
  measured at that size. Chapters would have to be laid out one or two at
  a time, with the scroll position kept across them.
- **Positions.** A place in a reflowable book is not a page and an offset.
  It is a chapter and a point in its text (the EPUB standard's CFI), and
  it has to survive a change of font size or window width.

Building a reader that opens a DRM-free EPUB, scrolls through it in the
reader's theme, shows the contents, finds words and remembers the place
would be a large piece of work: months, mostly in layout and in Blitz.

## Should it?

No. These are the reasons, in order of weight.

**Most of Moonowl would not apply.** What makes Moonowl more than a page
viewer is built on pdfium's pages and their characters:

| Built for PDF | In an EPUB |
|---|---|
| Highlights, notes, drawings and signatures written into the file | No standard place in the file. They would live only in the library, which AGENTS.md says is never the authority. |
| Selection, search, references and reading aloud from character boxes | Rebuilt on Blitz's own text. |
| The page organiser, combining and splitting files | No pages to arrange. |
| Forms, signing, redaction, text recognition | Do not apply. |
| Comparing two versions, the comparison report | Would need a second path. |
| SyncTeX, print, export, the CLI | Do not apply, or need a second path. |
| Trimmed margins, spreads, zoom, the thumbnail column | Do not apply. |
| The recolouring shader, the page widget, `layout.rs` | Replaced by a chapter laid out by Blitz. |

Two readers would share one window: every new feature would face the
question of whether it works in both, and most would work in one.

**Moonowl's readers are reading PDFs.** The roadmap's next steps
(a presenter view, forms, Tesseract's languages, a trimmed copy) come from
papers, talks and forms. Books bought as EPUB are mostly protected by
DRM, which Moonowl could not open in any case. DRM-free books come from
Project Gutenberg, Standard Ebooks and some publishers.

**EPUB is well served.** Readest, Foliate, Thorium, Calibre's viewer and
Apple Books are free and built for it, with paging, syncing and
dictionaries. A first EPUB mode in Moonowl would be well behind all of
them, and catching up is the work of a separate program.

**The binary and the brief.** EPUB support would add little to the
binary, since most of the parts are there. The cost is in attention: the
brief is a calm PDF reader with no clutter, and a second format adds
settings, menus and exceptions throughout.

## What would change this

- If Lukas comes to want EPUBs in Moonowl often enough to miss them,
  the scrolling reader described above is the place to start: open,
  scroll, theme, contents, find, and the place remembered.
  Marks would come later, kept in the library with CFI positions.
- If Blitz becomes good at long documents and book CSS for other reasons,
  the cost falls a great deal.

Until then, `roadmap.md` keeps EPUB under "Not planned".

## A cheaper path that was rejected

An EPUB could be turned into a PDF when it is opened, with Calibre's
`ebook-convert` or with pandoc and LaTeX where installed, and then read
with every feature Moonowl has. But the text would no longer reflow,
which is the reason to have an EPUB, and highlights would be written into
the converted copy rather than the book. It is the same answer
`roadmap.md` gives for Word files and LibreOffice: at most a hand-off to
another program, not a feature.
