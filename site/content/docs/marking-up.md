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

Select some text, and the highlight colors appear right under the
selection. Click a color to highlight the passage in it. To write a
comment at the same time, click Comment instead.

The word Highlight after the colors is a button too. Click it to switch to
Underline or Strike out, and the colors then do that until you switch back.

If you would rather not see the colors every time you select, click Turn
off at the end of the row. You can turn them back on in Settings, under
"Offer highlight colours on selecting". Without them, ⌘⇧H (Ctrl+Shift+H on
Windows and Linux) highlights the selection.

## Changing or removing a mark

Click a highlight to open its menu. From there you can add a comment, change
its color, turn it into an underline or a strike-out, copy its words, or remove
it. A comment is stored in the highlight itself, where Preview and Acrobat also
keep it.

Every highlight in the document is listed in the sidebar, under Contents.
Click one to go to it. To get rid of all of them at once, choose "Remove all
highlights…" in the Document menu.

Your name is saved with every mark. [Your files and
privacy](@/docs/files-and-privacy.md#your-name-in-highlights) explains how to
change it or leave it out.

## Boxing in a figure

Some things cannot be selected as text, such as a chart, a formula drawn as
a picture or a scanned page. Hold ⌥ (Alt on Windows and Linux) and drag over
the area. The colors appear, and you can mark the area with a box or copy
it to the clipboard as a picture.

## Pinning a note to a page

Right-click anywhere on a page and choose "Add a note here…". The note is a
sticky note, as other readers make them, and you can open it later to edit
or remove it.

## Drawing on a page

Choose Draw in the Document menu, or right-click a page and choose Draw. A
bar along the bottom of the window offers a pen and a highlighter, the
colors, and Undo. The pen has three dark inks (blue, black and red) as well
as the highlight colors. Drag on a page to draw. Nothing is written into the
file until you click Done or press Escape.

## Undoing

⌘Z (Ctrl+Z on Windows and Linux) undoes the last change to the document,
whether you highlighted, commented, drew or removed something. Moonowl keeps
a copy of the file from before each change, so undoing puts the whole file
back as it was. ⇧⌘Z (Ctrl+Shift+Z) brings the change back again. Both work until
you close the window.

## Choosing your colors

The six colors come from a highlight palette. Settings has a Highlight
colours section, where you can choose another palette or change the colors
of your own. A new color only applies to new marks: a mark already in a
document keeps the color it was made in.

## When Moonowl cannot write into the file

Some files cannot be changed: a file that is locked with a password, one that
is read-only on your disk, one over 100 MB, or one whose author certified it
against changes. Moonowl then keeps your highlights itself and tells you so
once. In the sidebar, they are labeled "Only in Moonowl".

A digitally signed document keeps its signature valid: your marks are added
after the signed part of the file, rather than written into it.

## When a LaTeX document is compiled again

The new file has none of your marks, because LaTeX knows nothing about them.
The sidebar then offers to restore your highlights. Moonowl looks for each
marked passage in the new file and highlights it again, and tells you about
any it could not find.

## Sharing a copy without your marks

In the Document menu, Export has a Clean copy button. It saves a copy
without your highlights, notes and comments. Links, form fields and
signatures stay.

Export also has a "Highlights and notes" button, which saves a list of
everything you marked. [Saving and sharing copies](@/docs/copies.md) describes
the other buttons.
