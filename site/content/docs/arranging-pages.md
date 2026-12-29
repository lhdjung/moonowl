+++
title = "Arranging pages"
description = "Moving, turning and removing pages, combining files, splitting a book, and making a booklet."
weight = 40
+++

Moonowl has one place for all of this, the page organizer. To open it, click
the document's name in the menu bar and choose "Arrange pages…". You see every
page in a grid, and you can try things out: nothing is written to a file until
you save, and ⌘Z (Ctrl+Z on Windows and Linux) takes back one step at a time.

If you only want to combine some files, you don't need to open any of them
first. Use "Combine or split…" on the start screen.

## Selecting pages

Click a page to select it. Hold ⌘ (Ctrl) to add more pages, or Shift to select
everything between two clicks. For a long document, the Select menu is
quicker. Type something like `3, 5-8, 10-` and press Select. The last part,
`10-`, means page 10 and everything after it. The same menu has odd pages and
even pages.

Type the numbers you see under the pages. They are the page numbers of your
document until you move pages or add another file. From then on the pages are
counted from 1, with the old number beside the new one.

## Moving, turning and removing

Drag the selected pages to where you want them. If that is hundreds of pages
away, right-click instead and type a number next to "Move to page".

Left and Right turn the pages, and Remove takes them out. The right-click menu
has the rest: Duplicate, "Add a blank page after", and reversing the order.

Turning pages here changes the file. The Left and Right buttons in the menu
bar, outside the organizer, only turn your view of it.

## Keeping just a few pages

Open the Select menu, type the pages you want and press "Keep only". Then save
them as a new file.

## Combining files

Press "Add files…" and choose PDFs, or PNG and JPEG pictures, which become
pages of their own. You can also drag files onto the window. The new pages go
in after the last page you have selected, or at the end if none is selected. When
you open the organizer, the page you were reading is already selected, so press
Escape first if you want the new pages at the end. Headings, links and form
fields come along with their pages. If two forms have a field of the same name,
the second one gets a number.

A PDF that is locked with a password can't be added. If you know the password,
open the file and save an [unlocked copy](@/docs/copies.md) first.

## Splitting a file

Select the page where the second file should start and press "New file here".
The grid then shows two files, each with a name you can click and change. Do
this as often as you like. "Join with the file above" takes a split out again.

The Split menu can do it for you, either every so many pages or, if the
document has a table of contents, at each chapter. Chapters often begin
halfway down a page. When the previous chapter ends on that same page, the
page goes into both files, so neither one is missing anything. You see where
the cuts are before you save, and can move them.

When you save, Moonowl asks for a folder and puts all the files in it. If one
of the names is already taken there, it stops and writes nothing.

## Putting a two-sided scan in order

Some scanners give you one file with all the fronts and another with all the
backs. Open the fronts in the organizer and add the backs. While the backs are
still selected, right-click one of them and choose "Interleave with the other
pages".

If you flipped the whole stack over to scan the backs, they are in the wrong
order. Choose "Reverse these pages" before you interleave them.

## Printing two pages on a sheet, or a booklet

The Layout menu puts two pages on each sheet, or orders them as a booklet that
you print on both sides and fold in the middle. Links and headings are lost,
because each sheet is a new page with two old ones drawn on it. So are form
fields, but what you filled in is still there to read.

## Saving

"Save as…" writes a new file and leaves your document alone. "Save" changes
the document itself. A new file made from a document with a password has no
password, and Moonowl asks before it saves one. You only see Save when that is possible, so not while the
pages are split into several files, laid out on sheets, or in there twice.

A new file keeps the title and the author of the document it was made from,
unless it was made from more than one. Files attached to the document are left
out.

After Save, ⌘Z puts the old version back, until you close the window. The
table of contents, the bookmarks and your highlights move with their pages.

Save does not work on a document that is locked with a password, over 100 MB,
or certified by its author. If the document is digitally signed, Moonowl asks
first, because most programs will then say that its pages were changed after it
was signed.

## Correcting the page numbers

The number a PDF gives a page is often not the one printed on it. To fix that,
open the Pages tab in the sidebar, right-click the page where the numbering
should start and choose "Number pages from here…". Type what that page is
called, such as `1`, `iv` or `A-1`, and press Enter. The pages after it count
on from there.

If you save some of these pages as a new file, they keep their numbers in it.
