+++
title = "Saving and sharing copies"
description = "What each button under Export does, printing, and copying a page or a figure as a picture."
weight = 60
+++

## Export

Click the document's name in the menu bar, and you will find a row called
Export. Every button there writes a new file and leaves your document as it is.

| Button | What you get |
|---|---|
| Text | All the words of the document, as a plain text file |
| Page picture | The page you are on, as a PNG |
| Flattened | A copy in which highlights, signatures and filled-in fields are part of the page, so nobody can move or remove them |
| Clean copy | A copy without highlights, notes and comments |
| Smaller copy | A copy with large pictures scaled down, for email |
| With a password | A copy that only opens with a password you choose |
| Unlocked copy | A copy that opens without the password. You only see this button if the document has one |
| Highlights and notes | A list of everything you marked, with page numbers and comments |

The list of highlights is a Markdown file. If you change the ending of its name
to `.txt` or `.json`, you get plain text or JSON.

A smaller copy is made for reading on a screen. Its pictures are good enough
for that, but keep the original if you might want to print it. If there is
nothing to gain, Moonowl says so and doesn't save a copy.

Choose a password you won't forget. Moonowl doesn't keep it, and there is no
way to get into the copy without it.

If the document is locked with a password, save an unlocked copy first. The
flattened, clean and smaller copies can only be made from that.

A digitally signed document can't be saved as a clean, smaller or unlocked copy,
or as one with a password, because the signature would no longer be valid.

## Copying a page or a figure

Right-click a page to copy it as a picture or save it as one. If you
right-click on a photo or another embedded picture, the menu also has "Copy
this picture" and "Save this picture…".

Charts are often drawn with lines and have no picture inside, so the menu
doesn't offer it. Hold ⌥ (Alt on Windows and Linux), drag a box around the
chart and press Copy.

These pictures always have the document's own colors, whatever theme you are
using.

## Printing

⌘P (Ctrl+P on Windows and Linux) prints the document, also in its own colors.
To put two pages on a sheet or print a booklet, see
[Arranging pages](@/docs/arranging-pages.md#printing-two-pages-on-a-sheet-or-a-booklet).

## Changing the title and author

Some PDFs call themselves "Microsoft Word - final_v3.doc". Choose Information
at the bottom of the same menu to change the title, the author and the
subject. This changes the document itself, and ⌘Z takes it back.
