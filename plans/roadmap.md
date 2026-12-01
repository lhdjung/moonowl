# What Moonowl might do next

Asked in October 2026: *what do other PDF programs have that Moonowl should
have too?* The first look was at Readest, an ebook reader, and JOPDF, a free
editor for Windows. A second look, at the end of October, was at readers
built for papers and books: Skim, Sioyek, Zotero, Okular, Preview, Acrobat,
Stirling-PDF and KOReader.
A third look, in November 2026, was at Firefox's built-in viewer, which had
become an editor during the year.

Only their lists of features were used, never their code. Readest is AGPL;
Okular, Sioyek, Xournal++ and PDF Arranger are GPL; JOPDF and the commercial
programs are closed. Names that are trademarks, such as Acrobat's "Liquid
Mode", are not used either.

The test for each feature is whether it is the reader's own work, whether
the stack can do it well, and what it costs the binary.

This file lists only what is not built. What has been built is described in
AGENTS.md and the code. The plan as it stood before it was split, with the
reasoning behind each built feature, is `plans/page-edits.md` at commit
`f30fdef` (`git show f30fdef:plans/page-edits.md`).

## Next

- **Drawing.** Freehand drawing (`/Ink`) is the
  signature canvas in `sign.rs`, used more widely. A highlighter pen
  belongs with it: the same `/Ink` stroke, wide and translucent, for
  marking scans and figures by hand rather than with a box. Firefox offers
  it as a tool of its own.
- **A picture on the page, and a signature from a picture.** Placing a
  picture uses the code that places a signature in `sign.rs`, and the
  organiser already turns a PNG or JPEG into a page. A scanned signature
  is then one more choice in the Sign window. Placing a picture asks for a
  short description for screen readers, typed by the reader. Firefox
  writes that description with a language model, which would cost far
  more than the rest of the binary.
- **Read aloud**, with the system's own voices (AVSpeechSynthesizer on
  macOS, WinRT on Windows, speech-dispatcher on Linux), and the sentence
  being read painted by the selection shader. It helps with accessibility
  and with proofreading. Reading order in a paper with two columns is the
  hard part.
- **Redaction, done the safe way.** The common approach, a black box drawn
  over the text, leaves the text in the file, which is how most redactions
  fail. The safe way turns the affected page into a picture with the area
  blacked out, and then recognising the text gives it back its other words.

## Additions to what is built

- **Choosing what a clean copy leaves out.** `markup::Leaving` can take
  out highlights or notes alone; the menu takes out both.
- **More in `moonowl-cli`**, from `pdfmt-assessment.md`:
  `split --ranges` with a page in several files (a cover in every part),
  an `<area> <action>` grammar with help for each area, and shell
  completions.
- **Following a reference that has no link, through the link preview.**
  ⌘-click follows "[12]" or "Figure 3" (`Viewer::follow_reference`);
  resting on such a phrase could show where it leads in the same card a
  link shows.
- **"Copy page as image", and copying a figure.** Both need the clipboard
  to take pictures, which the `Clip` door does not yet do.
- **Forms: lists, combo boxes and a form's own scripts**, later, if at all.
  Text fields, check boxes and radio buttons are filled in now.
- **Recognising text on Windows with `Windows.Media.Ocr`**, the engine the
  system already has, rather than Tesseract, which most Windows machines do
  not have. Tesseract is also asked for English only.
- **Keep the trimmed margins in the file.** `crop.rs` already measures them.
  Writing them as `/CropBox` makes a paper readable on an e-reader. It
  changes what every other program shows, so it waits for a request.
- **The page organiser in a window of its own**, beside the reader, if
  readers want it. See "Decided" in `page-edits.md`.

## Further down

- A presenter view with the next page and a timer (Skim, pdfpc).
- Shapes and arrows (Preview, Okular).
- Stamps.
- Page numbers stamped on pages. They could be drawn with pdfium's text
  objects, but nobody has asked for them.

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
- **Reading EPUB, syncing, translation and reading statistics**, which are
  Readest's own ground. They would make Moonowl a different program, and
  everything in it is built on fixed pages.
- **Watermarks, Bates numbers and headers**, which are office work.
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
