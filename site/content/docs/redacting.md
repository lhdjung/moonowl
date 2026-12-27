+++
title = "Redacting"
description = "Blacking out parts of a document so that the words are gone, and what to check before you send it."
weight = 62
+++

Drawing a black box over a name does not remove the name. In many programs,
the text is still there under the box, and anyone can select and copy it.
Moonowl's redaction takes the words out of the file.

## Blacking something out

1. Click the document's name in the menu bar and choose "Redact…".
2. Drag over each part you want to remove. Undo takes back the last box.
3. Click "Save redacted copy…" and choose a name.

Your original stays as it was, and the redacted version is a file of its own.
Open that one and look through it before you send it to anyone.

## What to check before you send it

Moonowl removes what is inside your boxes, on the pages where you drew them.
It doesn't know what the words mean, so it won't find the same name somewhere
else. These are the places people forget:

- the same name on another page
- the table of contents, if a heading mentions it
- the title and author under Information in the Document menu
- comments and notes outside the boxes, and the name of whoever wrote them
- the address behind a link, such as an email address
- files attached to the document
- what has been typed into a form

After saving, Moonowl lists which of these the copy still has, apart from the
first, which only you can check. Search the copy for the words you removed.
That finds what is left in the text. A page that is only a picture has nothing
to search, so read those yourself.

## What happens to the page

A redacted page is turned into a picture, with the boxes black and nothing
under them. The text outside the boxes is put back invisibly, so you can still
search it and copy from it. Pages you didn't touch are not turned into
pictures.

Text you could not see in the first place is left out, and that includes the
recognized text of a scan. [Recognise text…](@/docs/scanned-pages.md) can add
it to the copy again.

## When it won't work

Moonowl refuses to redact a document that is encrypted or digitally signed. It
also refuses if a box covers a form field. In that case, make a Flattened copy
first (Document menu, under Export), which turns the fields into ordinary page
content, and redact that.

If Moonowl can't be sure that the words are really gone, it doesn't save the
copy, and says so.
