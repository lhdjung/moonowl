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

This file lists what is not built, and the bugs that are known and not yet
fixed, which come first. What has been built is described in AGENTS.md and the
code. The plan as it stood before it was split, with the
reasoning behind each built feature, is `plans/page-edits.md` at commit
`f30fdef` (`git show f30fdef:plans/page-edits.md`).

## Known bugs, not yet fixed

From a review of the whole project at commit `284e7ce9`, on 26 December 2026.
What could lose work or write a wrong file was fixed right after it, in the
commits up to `aa11e1c4`. The rest is here, for whoever goes on. Take an entry
out when it is fixed, in a commit of its own with its test.

Line numbers are those of `284e7ce9`: `git show 284e7ce9:src/app.rs`. The
names of the functions are the safer guide.

- **Seen** means that a test or a run of the program showed the bug.
- **Read** means that it was only found in the code. Write a failing test for
  it before anything else.

### Reflow shows words that are wrong

All seen, on small PDFs made for it. AGENTS.md says that wrong text is never
shown as if it were right, so these come first. They also reach reading aloud,
the words given to a screen reader, what Reflow copies, and `--blocks` in the
CLI, since all of them read `core/src/blocks.rs`.

1. **Words that are struck out look like any others.** `odd`, at the loop over
   `rules` (`blocks.rs:732`). "The tenant shall ~~not~~ pay", with a line drawn
   through "not", reads "shall not pay". Fix: a letter with a rule across its
   middle, about 0.12 to 0.45 of its size above the line it stands on, is one
   of the odd ones and is shown as printed, unless the rule belongs to a root
   or a fraction. Test: the word struck out has a `PRINTED` letter, and an
   underlined one has none.
2. **The numbers of numbered lines are set into the sentences**, as journals
   print them beside a manuscript: "a size of 2 type". `lines_of`
   (`blocks.rs:1672`) and `furniture` (`:440`). Fix: leave out pieces that are
   only digits, stand at one shared edge left or right of the text, are at
   least five on the page, and count up by the same step. Test: two pages of
   20 numbered lines, whose text has none of the numbers.
3. **"COVID-19" at the end of a line becomes "COVID19"**, and so do "IL-6" and
   "GPT-4". pdfium gives such a hyphen as U+0002. Find is wrong on ordinary
   pages too: "COVID-19" is not found there, and "COVID19" is. `Words::join`
   (`blocks.rs:2465`), `ignored` (`core/src/search.rs:706`) and
   `quote_on_one_line` (`core/src/select.rs:510`). Fix: before a digit, the
   hyphen is the word's own, so `join` keeps it, and in the fold and in the
   quote U+0002 and U+FFFE are "-" there. Test: Reflow, Find and Copy, each on
   a line that ends in "COVID-" with "19" on the next.
4. **A page of contents becomes one paragraph**, and so does a list in two
   columns with no lines around it. `paragraphs` (`blocks.rs:1846`), at `full`
   (`:1878`). Fix: do not join two lines that both end in a number set apart
   by a wide gap, more than about 1.5 times the letter's size, or by a row of
   dots. Test: five entries with page numbers are five paragraphs.
5. **Text that the page does not show appears**: text drawn in render mode 3,
   and white text on white. `read_set` in `core/src/pdfium.rs` and
   `blocks.rs:1959`. Fix: leave out what puts no ink on the drawn page.
   `redact::seen` answers that question already. A scan with recognised text
   is the exception, since its words are never drawn and must still be read
   aloud. Test: a page with one ordinary line and one in mode 3 gives the
   ordinary line alone.

### What does the wrong thing

6. **"The text is the same" is said of two scans with no text** (seen).
   `src/app/compare.rs:303` and `core/src/report.rs:489`. Fix: say "Neither
   file has text to compare. Recognise their text first.", and where only some
   pages have none, say how many. Test: compare two copies of
   `fixture::wordless_pdf()`.
7. **A file's name typed in the organiser is lost unless Enter is pressed**
   (seen). `close_popup` (`src/app/organise.rs:271`) drops it when the reader
   presses "Save as…" or anywhere else. Fix: call `name_section` first if the
   popup is `Popup::Name`. Escape still drops the name. Test: split every 3
   pages, type a name for the second file, press "Save as…", and read
   `.organiser-head-name`.
8. **Chapters split and joined again have a page twice** (seen: 6 pages become
   7). A page that two chapters share is in the draft twice, and `join`
   (`src/organiser.rs:1067`) leaves both. "Save" is then not offered, and
   nothing says why. Fix: take out the page before the join if it is `shared`
   and is the same page of the same file as the one after it. Test:
   `fixture::midpage_chapters_pdf()`, "split-chapters", then "join" until
   there is one file.
9. **Placing a line or a signature on a form field also opens the field**
   (seen). `src/app.rs:10849`: the press places it, and the click that follows
   goes to the field. Read only: over a check box the box is ticked, a ⇧⌘-click
   for the LaTeX source (`:10876`) on a link follows the link too, and the
   clicks on `.note-spot` and `.note-line` do not ask `pressed_to_dismiss`
   either. Fix: remember that the press was used, where the root's
   `onmousedown` sets `pressed_to_dismiss`, which overwrites it on every press.
   Test: press Today in the Sign window, place it on the first field of
   `fixture::form_pdf()`, and expect one signature and no `.form-field`.
10. **Words that can never be written keep their field open** (seen).
    `save_field` (`src/app/forms.rs:243`). An emoji typed after "Add text
    here…" is refused because no font has it, and Escape and a press elsewhere
    only have it refused again. Fix: if `refused` is the same as the draft,
    close the field, as `keeps_words_written` does for the window. Test: type
    "Done 😀", press Enter, and then Escape closes `.form-field`.
11. **The first Enter after Find is opened again skips a match** (seen).
    `open_find` and `find_again` (`src/app/search.rs:14`), `step_match`
    (`:231`), `publish` and `step` (`core/src/search.rs:388`, `:424`). Search,
    press Escape, go to the next page and press ⌘F: "2 of 3" is chosen but not
    shown, and Enter goes to "3 of 3". Fix: until the chosen match has been
    shown, a step forward shows it. Test: those keys on `fixture::prose_pdf()`
    with "needle".
12. **The same Find misses a match on the right-hand page of a spread**
    (read). The filter in `open_find` compares with the page `page_at`
    (`core/src/layout.rs:833`) gives, which is the left one. Fix: compare rows.
13. **"Two pages across" chosen in Reflow leaves both pages cut off** (seen, at
    a fixed 150% in a window 1100 wide: the pages are 1224 wide and begin at
    -682 and 558). `set_spread` (`src/app.rs:7534`) and `fit_the_pair`
    (`:7584`). The keys refuse this in Reflow (`src/app/actions.rs:56`), and
    the rows of the View menu and of Settings for the spread, the way pages
    turn and the margins do not. Fix: ask `only_on_pages` in the rows too, or
    call `fit_the_pair` when Reflow is left. Test: 150%, Reflow, the row in the
    menu, the pages again, and the first page begins at 0 or later.
14. **A document can open in Reflow for ever** (seen). `remember`
    (`core/src/store.rs:1293`) writes nothing while "Come back to where I
    stopped" is off, so a document last left in Reflow before that opens in it
    every time, and Reflow chosen since is not remembered. Fix: with the
    setting off, still write whether it is read as text, and leave the page and
    the offset alone. Test: extend
    `text_opens_at_its_start_if_the_place_is_not_to_be_kept`.
15. **A click that only closes a menu can leave Reflow** (seen).
    `show_picture` (`src/app/text.rs:198`) goes to the page when a figure is
    clicked, also if the click was meant to put a menu away or to stop the
    scrolling. Fix: return if `pressed_to_dismiss`. Test:
    `fixture::scanned_pdf()` in Reflow, open the View menu, click `.cut`.
16. **A mark on a figure cannot be opened in Reflow** (read), since the same
    click goes to the page. Fix: `show_picture` returns if `mark_open` is set.
17. **After a recompile in Reflow, Find, the contents and links can land where
    the last draft had its lines** (read). `leaves_changed`
    (`src/app/text.rs:258`) keeps pages that are not mounted. Fix: drop those.
18. **Find in Reflow goes to matches in running heads, which it does not
    show** (read). `place_match` in `src/app/search.rs`. Fix: say that the
    match is only on the page, or leave it out of the count.

### What is hard to use

19. **The right-click menu runs past the bottom of the window** (seen, by 24px
    in a window 800 high and by 137px in one of 500), and does not scroll.
    `src/app/menus.rs:1062` counts fewer rows and rules than the menu has: a
    page has 15 and 4, a link 17 and 5. Fix: count them from the rows, and give
    the menu a greatest height and a scroll, as the Reflow menu got in
    `3a095fb9`. `CopyMenu` (`:505`) is placed in the same way. Read only: near
    the right edge, letting go of a ⌃-click on macOS can press the row that has
    come up under the pointer.
20. **Four fields look empty and say nothing**, since Blitz draws no
    `placeholder` (seen for Settings): the search in Settings
    (`src/prefs.rs:252`), the two fields for a password
    (`src/app/dialogs.rs:805`), and Pages in the organiser's Select menu
    (`src/organiser.rs:1499`). Fix: a label beside each, or draw the
    placeholder in the Blitz fork. The search for fonts has a symbol, which
    this one could have too.
21. **A highlight chosen in the sidebar can be off the screen** (seen).
    `src/sidebar.rs:878` goes to the top of its page. Fix: for a mark in the
    file, `show_on` (`src/app/search.rs:703`) with its lines from `mark_seen`
    (`src/app/markup.rs:1067`).
22. **Results says "No matches." before anything is searched** (seen,
    `src/sidebar.rs:758`), and for a scan too, where the find bar says "No text
    to search" (`find_count`, `src/app/search.rs:474`). Fix: say nothing before
    a search, and use the bar's words for a scan.
23. **"Go to page" does nothing while presenting, and does not say so** (seen).
    `open_page_field` (`src/app.rs:7035`). Fix: add `Action::GoToPage` to the
    arm for the sidebar and the toolbar in `src/app/actions.rs:88`.
24. **The organiser with no pages offers "Save as 0 files…"** (seen,
    `src/organiser.rs:1334`). "New file here" and "Split" (`:1402`, `:1413`)
    share a symbol, so they look the same once their labels are folded away.
25. **Nothing says that a copy is being made** (read). "Save as…", the
    redacted copy and the copies under Export (`src/app/pages.rs:340`, `:435`,
    `:487`, `:517`) can take several seconds. Fix: "Saving …" as a notice when
    the thread begins.
26. **A redacted copy cannot replace a file**, although the system's dialog
    has asked and been told "Replace" (read). `core/src/redact.rs:175` uses
    `atomic_write_new`. The clean copy had the same bug until `0162da1d`. Find
    out first whether this one was meant.
27. **The pen has only the six pale highlight colours** (seen,
    `src/app/ink.rs:566`), and no dark ink to write with. Which colours to add
    is for Lukas to decide.

### Smaller ones

All read only, except where it says otherwise.

28. Words typed into a form before its highlights have been read are dropped
    if the document then turns out not to take them (`src/app/forms.rs:526`).
29. A sticky note whose rectangle has no size cannot be edited or removed:
    `core/src/markup.rs:562` and `core/src/pdfium.rs:886` work out its place in
    two ways. One function for both.
30. Today in the Sign window is the date in UTC (`core/src/sign.rs:503`), so it
    is wrong for some hours of every day. Use the local date.
31. `details_refused` (`src/app.rs:6052`) can say that the details of a
    document cannot change while its highlights are still being read.
32. Another document keeps the last one's place from side to side, the page
    number being typed and the menu that is open. `take_up`
    (`src/app/disk.rs:1252`) should reset `across` and call `cancel_page` and
    `close_menu`.
33. In a spread shown a page at a time, going to the right-hand page that is on
    the screen already adds a step to Back (`note_jump`, `src/app.rs:4723`).
    Compare rows.
34. After one of two compared files has changed, the reader is told to press
    "Compare again", and the button is not there: `report_files_shown`
    (`src/app/compare.rs:542`) compares only the paths. Compare the stamps too.
35. "Add files…" and "Combine or split files…" ask for files, and only then
    refuse them because something else is being done
    (`src/app/organise.rs:117`). Ask `refuses_job` first.
36. Files dropped on the window while "Remove 12 pages?" is up are lost
    (`src/app/listen.rs:222`). Refuse them with a notice.
37. A new file made from a document has none of its page labels.
38. The tabs of a narrow sidebar have no name for a screen reader once their
    labels are gone (`src/sidebar.rs:639`). Give them an `aria-label`.
39. "Number pages from here…" cannot be reached with the keyboard
    (`src/sidebar.rs:1163`).
40. "Trim the margins" switched on with no document open reports on one
    (`set_trim`, `src/app.rs:7304`).
41. The notice about a theme's colour that cannot be read has jargon in it and
    no full stop (`core/src/store.rs:1001`). The button that removes a bookmark
    names the page by its position and not by its label
    (`src/sidebar.rs:823`).
42. Seen in screenshots: the bottom left corner of the Settings window is
    square, and in a window 640 high the Document menu is cut off exactly at a
    rule, so nothing shows that there are more rows below.
43. A press on one button that is let go of on another presses the second one.
    Blitz sends a click to whatever is under the release and never compares it
    with the press (`handle_pointerup`, `blitz-dom/src/events/pointer.rs`). The
    drags of Moonowl's own are covered (`Viewer::let_go`), and a drag out of the
    colour picker (`src/prefs.rs:2228`) is not. The place to fix it is our fork
    of Blitz: send the click to the nearest element that holds both.
44. The popup of a copied comment names something else as its comment (seen).
    pdfium leaves its `/Parent` as the number it had in the file it came from,
    as it did for form fields. With `fixture::notes_pdf()` put after another
    file, the number was a font in a new file, and a page in a document that
    was edited. When that page is removed later, `forget_replies`
    (`core/src/outline.rs`) takes the popup out with it. Fix, through
    `objects::Work`: give every popup on a copied page the annotation whose
    `/Popup` names it. Test: that annotation is a `/Highlight` in both.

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

## The text view: what is left

The document as text (`src/app/text.rs`) was built on 24 December 2026. Left
for later, each worth doing only if somebody misses it:

- **A paragraph that runs over a page is in two parts**, one on each
  sheet, with the first page's notes between them. In 11 of 15 papers that
  is so at a third of the page breaks or more. Joining them means setting a
  page with the end of the one before it, so that a page could no longer be
  set alone. A sheet would then hold words of the next page, and every place
  that asks for a page's highlights, links, matches or selection would have
  to ask for those too.
- **Tagged documents** name their paragraphs and headings in the structure
  tree, which `blocks.rs` does not read. Of 14 papers looked at in December
  2026, 3 were tagged.
- **Letters kept on the graphics card.** Every letter in the window is drawn
  afresh in each frame, which takes 6 milliseconds at the size of a 14-inch
  MacBook's window, against 1.5 for pages. Measured on a book of 1,312 pages,
  both kept to the screen's 60 frames a second. If a larger or faster screen
  does not, `anyrender_vello_hybrid` can turn on vello's cache of letters
  (`atlas_cache`), which it leaves off.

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
  The text view has the same difficulty, and falls back on the page.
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

