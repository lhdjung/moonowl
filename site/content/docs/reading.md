+++
title = "Reading comfortably"
description = "Zoom, reflowing a document in your own font, two pages side by side, hiding the controls, presenting, and having a document read aloud."
weight = 10
+++

## Fitting the page

The zoom in the menu bar is a button. Click it to fit the width or the whole
page, or type a number next to "Zoom to". Moonowl remembers whether you fit the
width or the page, and opens the next document the same way. A number you type
is only for the window you are in. To open every document at the same zoom,
choose "Fixed" next to Zoom in Settings, under Reading.

A document you have read before opens at the place where you stopped.

If a book has wide margins, turn on "Trim the margins" in Settings, under
Reading. Every page is trimmed by the same amount, so the text doesn't jump
around as you scroll. The file isn't changed.

## Reflowing a document

If the type is too small, or the lines are too long, click "Reflow" in the menu
bar or press ⇧⌘R (Ctrl+Shift+R on Windows and Linux). The document becomes a
single column of text in a font and size that you choose, in the colours of
your theme. Each page is still a sheet of its own, only as long as its text
needs. Click "Reflow" again to go back to the pages. You stay at the same
sentence both ways, and Moonowl remembers for each document how you last read
it. The file isn't changed.

The − and + in the menu bar make the sheets larger or smaller, and every line
keeps its words. A sheet that is wider than the window begins at the left edge
of its lines and can be moved sideways, as a page can. This zoom doesn't change the zoom of the pages.

Click the percentage between them to change how the text is set: "Text size",
"Line spacing", "Column width" and the font, which can be any on your
computer. The words then move from line to line to fit. These four are in
Settings too, under Reading.

The lines all end at the same edge, as in most books, except where that would
leave wide gaps between the words. If you prefer the same space between all
words, turn off "Justify text" in the same menu.

The numbers in the margin are those of the printed pages, so you can still
cite a page or go to one. Searching, highlights, comments and links work as
they do on the page. A highlight that you make in the text is written into the
PDF where the words are printed. Selecting takes the words in the order you
see them, without the running heads.

A box that you drew around words on the page is a box around their lines here.
A drawing has a bar beside the lines it is on. Click the bar to change or
remove the drawing.

Figures, tables and displayed equations are pictures of that part of the
page, and so are the filled-in fields of a form, and words, pictures and
signatures that were put on the page. So is a quote or a list in a newspaper
that the columns run around. The parts of a photo that lie behind the text are
left out. Click a picture to see it on the page. Moonowl also shows a picture where it is
not sure of the text, for example where the PDF does not say which letter a
symbol is, and for pages in Arabic, Hebrew and other scripts that are written
from right to left. Words that are struck out are pictures too, with the line
through them. A scan is all pictures until you
[recognize its text](@/docs/scanned-pages.md).

If a table or a scan lies on its side, turn it with ⌘R (Ctrl+R on Windows and
Linux). The pictures turn, and the text stays upright.

Text that the page itself doesn't show, such as white words on white paper, is
left out, and so are the line numbers in the margin of a manuscript.

Drawing, signing, filling in forms and boxing in an area need the page.
Choosing "Draw" or "Sign…" takes you back to it.

## Two pages side by side

Click Settings in the menu bar and choose "Two pages across". For a book with a
cover, take "Two, cover alone". The first page then stands by itself, and left
and right pages pair up as they do in print.

The same menu has "One page at a time", if you would rather turn pages than
scroll.

## Getting the controls out of the way

⇧⌘M (Ctrl+Shift+M on Windows and Linux) hides the menu bar. To get it back,
press the same keys, or move the pointer to the top edge of the window and
click the handle that appears there. ⇧⌘F (Ctrl+Shift+F) switches full screen
on and off.

The pointer can disappear too while you read. Turn on "Hide the pointer while
you read" in Settings.

## Presenting

⇧⌘P (Ctrl+Shift+P) shows the document in full screen with nothing around it.
For slides, first choose "One page at a time" and "Fit page". Then each press
of → shows the next slide. Escape ends the presentation.

## Keeping your place on the page

The reading line is a band under the line you are on. Turn it on in the menu
behind the zoom button, then use ↓ and ↑ to move it line by line. The page
moves along when it needs to.

"Auto-scroll", in the same menu, moves the page slowly without you doing
anything. Press a key, click or scroll to stop it. If it is too fast or too
slow for you, change "Auto-scroll speed" in Settings.

## Having it read aloud

Click the document's name in the menu bar and choose "Read aloud". Moonowl
starts at the top of the page you are on, or at your selection if there is one.
To start somewhere else, right-click a sentence and choose "Read aloud from
here". The sentence being read is marked on the page. Escape stops it.

The voice is the one your system uses. Reading aloud has not been tested on
Windows yet. On Linux, it needs
speech-dispatcher, which you may have to install:

```sh
sudo apt install speech-dispatcher
```

A scan has no text to read until you
[recognize it](@/docs/scanned-pages.md). Columns are read one after the other.
Tables, displayed equations, page numbers and running heads are left out.

## Several documents at once

On a Mac, a PDF you open from Finder becomes a tab in the window you are using.
If you prefer separate windows, turn off "Open documents in tabs" in Settings.
On Windows and Linux, each document has its own window.

You can also drop a PDF onto a Moonowl window. If that window already shows
something, the PDF opens next to it and doesn't replace it.

## Using a screen reader

On macOS and Windows, a screen reader such as VoiceOver can read Moonowl's
buttons, menus and settings, and the text of the document one paragraph at a
time. Each page begins with a heading that gives its number. When you go on
past the end of a page, the next one follows.

A page that is only a picture has no text to read, and Moonowl says so. See
[scanned pages](@/docs/scanned-pages.md) for how to recognize its text.

This has not been tested on Windows yet, and it does not work on Linux. "Read
aloud" does work there.
