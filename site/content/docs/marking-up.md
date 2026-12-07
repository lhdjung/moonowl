+++
title = "Marking up"
description = "Highlights, underlines, comments, notes, boxes around figures, and drawing with a pen."
weight = 20
+++

Everything you mark is written into the PDF itself, in the form the PDF
standard describes. Preview, Acrobat, Zotero and other readers show your
marks too, and they stay with the file when you move it or send it to
someone.

## Highlighting a passage

Select some text, and the highlight colours appear right under the
selection. Click a colour to highlight the passage in it. The same row
offers Underline and Strike out: choose one first, and the colours then
underline or strike out instead.

If you would rather not see the colours every time you select, click Turn
off at the end of the row. You can turn them back on in Settings, under
"Offer highlight colours on selecting". Without them, ⌘⇧H (Ctrl+Shift+H on
Windows and Linux) highlights the selection.

## Changing or removing a mark

Click a highlight to open its menu. From there you can add a comment, change
its colour, copy its words, or remove it. A comment is stored in the
highlight itself, where Preview and Acrobat also keep it.

Every highlight in the document is listed in the sidebar, under Contents.
Click one to go to it.

## Boxing in a figure

Some things cannot be selected as text, such as a chart, a formula drawn as
a picture or a scanned page. Hold ⌥ (Alt on Windows and Linux) and drag over
the area. The colours appear, and you can mark the area with a box or copy
it to the clipboard as a picture.

## Pinning a note to a page

Right-click anywhere on a page and choose "Add a note here…". The note is a
sticky note, as other readers make them, and you can open it later to edit
or remove it.

## Drawing on a page

Choose Draw in the Document menu, or right-click a page and choose Draw. A
bar along the bottom of the window offers a pen and a highlighter, the
colours, and Undo. Drag on a page to draw. Nothing is written into the file
until you click Done or press Escape.

## Undoing

⌘Z (Ctrl+Z on Windows and Linux) undoes the last change to the document,
whether you highlighted, commented, drew or removed something. Moonowl keeps
a copy of the file from before each change, so undoing puts the whole file
back as it was.

## Choosing your colours

The six colours come from a highlight palette. Settings has a Highlight
colours section, where you can choose another palette or change the colours
of your own. A new colour only applies to new marks: a mark already in a
document keeps the colour it was made in.

## When Moonowl cannot write into the file

Some files cannot be changed: a file that is locked with a password, one that
is read-only on your disk, or one over 100 MB. Moonowl then keeps your
highlights itself, tells you so once, and shows them in the sidebar as not
in the document.

A digitally signed document keeps its signature valid: your marks are added
after the signed part of the file, rather than written into it.

If you write in LaTeX and the PDF is compiled again, the new file has none of
your marks. The sidebar then offers to restore them. Moonowl looks for each
marked passage in the new file and highlights it again, and tells you about
any it could not find.

## Sharing a copy without your marks

In the Document menu, Export has a Clean copy button. It saves a copy
without your highlights, notes and comments. Links, form fields and
signatures stay.
