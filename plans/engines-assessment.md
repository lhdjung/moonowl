# pdfium and lopdf: keep both?

Asked on 7 December 2026: Moonowl uses pdfium and lopdf side by side. Is
that good, or would it be better to switch to lopdf entirely?

**Answer: keep both.** They do different jobs, and neither can do the
other's. lopdf cannot replace pdfium, because lopdf does not draw pages or
say where a character sits on one. pdfium cannot replace lopdf, because it
writes too little of the file. The split between them is already clean,
and the cost of having two is small and paid once.

## What each one does

**pdfium** is the reader. It opens every document and does everything
that happens while reading:

- draws pages, at any size, turned and cropped (`PageSource::render`);
- gives every character on a page with its box, which selection, search,
  highlights, reading aloud, references, comparison and redaction are all
  built on (`text_of`);
- reads links, the outline, page labels, attachments, signatures and
  annotations;
- opens encrypted documents with a password;
- fills in forms through its form-fill environment, and draws the field's
  new appearance;
- writes annotations, imports pages from other files, turns pages and
  makes form XObjects from pages (the organiser's Layout, stamps,
  pictures);
- prints on Windows, and draws the pages that text recognition and
  redaction work from.

The `PageSource` trait in `render.rs` that the app reads documents through
has 43 methods, and pdfium answers all of them.

**lopdf** is a tool for editing the file's objects. It runs only during a
write, after pdfium has saved, and in a process of its own
(`objects::APART`). It does what pdfium has no function for:

- writing the outline and `/PageLabels` after page edits (`outline.rs`,
  `labels.rs`), and pointing copied links at their pages again;
- putting pages in order under the root of the page tree
  (`arrange::put_in_order`);
- appending an incremental update after a signed document's bytes
  (`objects::incremental`);
- cutting each page's resources down to what it uses, dropping
  unreferenced objects and packing the rest into object streams
  (`slim_pages`, `compact`);
- the smaller copy, the copy with a password (AES-256), the clean copy's
  leftovers, and redaction's checks;
- writing the document's details into `/Info`.

## Why lopdf alone would not work

lopdf parses and writes PDF objects. It has no renderer, no font
handling, no colour management and no way to place a glyph on the page.
Its text extraction returns a page's strings without positions, so it
cannot tell selection which word the pointer is on. Switching to lopdf
alone would mean writing, in Rust, everything listed under pdfium above.
That is a PDF engine, which takes years to build to the standard real
files demand.

The real question behind "lopdf alone" is whether Moonowl could be pure
Rust. For that, lopdf would be paired with a pure-Rust renderer. The one
worth watching is hayro (Apache-2.0, used by Typst), already noted in
`plans/dormant/experiments/dioxus-assessment.md`. At the last look it drew
pages well on the CPU, but it had no text extraction with positions, no
annotations, no forms and no encrypted documents, and its author said
speed had not been a focus. Each of those is something the app depends on
today. If hayro gains text with positions and passwords, it becomes
possible to replace the drawing of pages alone: `render.rs` keeps pdfium
behind a trait, so that would be a decision rather than a rewrite. Forms
and annotations would still need pdfium or new code.

mupdf would do the work of both in one library, but it is AGPL, which is
a licensing decision.

## What the hybrid costs

- **Size.** lopdf added 485KB to the release binary. pdfium is a 7.2MB
  shared library either way.
- **Two parsers that can disagree.** lopdf is stricter than pdfium with
  broken files. Every path through lopdf falls back to pdfium's bytes
  (`objects::rework`), and each result is read back and checked before it
  is used. A page edit that moves pages is the one write refused when
  lopdf cannot read the file. That rule is written down and tested.
- **Memory.** lopdf's memory stays with the process that used it, which is
  why it runs in a helper process. That is already built.
- **Some writes save twice.** A page edit, a new file and the copies under
  Export are saved by pdfium and then rewritten by lopdf. A highlight is
  saved by pdfium alone, except in a signed document, where lopdf appends
  it as an incremental update. A highlight held pdfium's lock for 0.63
  seconds on the largest file measured, which `roadmap.md` already judged
  acceptable.

None of these is a reason to change. The two libraries meet at one point:
the bytes pdfium has saved. That keeps the boundary easy to reason about.

## What might move from pdfium to lopdf

One change could be worth making later. A highlight could be written by
lopdf alone, as an incremental update (the new annotation, the page's
`/Annots`, and a new cross-reference section appended to the file),
without pdfium saving the whole document first. The document's bytes
would then stay as they were, with the change added after them, as
Acrobat does. Writes on very large files would be quicker, and a syncing
folder would see a small change rather than a whole new file.

Against that, Moonowl would have to make the highlight's appearance
stream itself, which it partly does already for ink, and the undo copy
and the reload stay as they are. It is worth doing only if a real
document makes highlighting slow, the same condition `roadmap.md` sets
for moving highlights into the helper process.

## Rules to keep it healthy

These are already in AGENTS.md; they are listed here because they are
what makes the hybrid work:

1. pdfium is the only library used to open and draw a document. lopdf
   runs only when something is written or saved out of it.
2. lopdf works on bytes pdfium has saved, and in the helper process.
3. Anything lopdf writes is read back and checked. Where it fails,
   pdfium's bytes are used, except for a page edit that moves pages and
   for a redacted copy, which are refused instead.
4. New lopdf work goes into `objects::Work` as plain data, never into a
   closure, so the helper process can do it.
