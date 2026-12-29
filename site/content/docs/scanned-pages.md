+++
title = "Scanned pages"
description = "Making a scan searchable, so that you can select and copy its text."
weight = 55
+++

A scan is a photo of a page. You can read it, but the computer sees no words,
so you can't search it, select anything or have it read aloud. Text recognition
(often called OCR) adds the words.

## Making a scan searchable

Click the document's name in the menu bar, choose "Recognise text…" and pick a
name for the copy. You can keep reading in the meantime, and a note in the corner
says which page it has come to. If it takes too long, the same menu has "Stop
recognising text". If you close the file before the copy is saved, Moonowl asks
first.

The copy looks exactly like the original. The words lie invisibly over the
picture, each one where it is printed. Pages that already have text are left
alone, except where they contain a picture with words in it, such as a scanned
table.

Nothing is sent over the internet. The work is done on your computer.

## Linux needs Tesseract

macOS and Windows have their own text recognition, and Moonowl uses it. It has
not been tested on Windows yet. On Linux, install Tesseract first:

```sh
sudo apt install tesseract-ocr     # Debian, Ubuntu
sudo dnf install tesseract         # Fedora
```

Tesseract reads the languages your system is set to, and English. Each language
is a package of its own, so for a German scan, install German as well:

```sh
sudo apt install tesseract-ocr-deu          # Debian, Ubuntu
sudo dnf install tesseract-langpack-deu     # Fedora
```

If a language is missing, the scan is read as English. That works to a degree,
but accented letters often come out wrong. To read a scan in a language that
your system isn't set to, such as French, use the
[command-line tool](@/docs/command-line.md#making-scanned-pages-searchable-moonowl-ocr):
`LANGUAGE=fr moonowl ocr scan.pdf`.

## How good is it?

Clean print usually works well. Handwriting is harder, and so are faint copies
and crooked pages. Look at a few pages before you rely on a search, because a
word that was misread won't be found.

## When it won't work

A document that is encrypted or digitally signed is refused. For an encrypted
one, save an [unlocked copy](@/docs/copies.md) and use that.

If you have a whole folder of scans, the
[command-line tool](@/docs/command-line.md#making-scanned-pages-searchable-moonowl-ocr)
can do them all in one go.
