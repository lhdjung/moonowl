+++
title = "Reading comfortably"
description = "Zoom, two pages side by side, hiding the controls, presenting, and having a document read aloud."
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

"Scroll by itself", in the same menu, moves the page slowly without you doing
anything. Press a key, click or scroll to stop it. If it is too fast or too
slow for you, change "Speed of scrolling by itself" in Settings.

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

Two things can go wrong. A scan has no text to read until you
[recognize it](@/docs/scanned-pages.md). And on pages with columns or boxes,
the text is read in the order in which the PDF stores it, which is not always
the order you would read it in.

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
