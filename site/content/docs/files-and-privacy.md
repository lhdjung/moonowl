+++
title = "Your files and privacy"
description = "What Moonowl keeps on your computer, where it keeps it, and what it never sends."
weight = 75
+++

Moonowl has no account and sends nothing anywhere. If you click a web link or
"Search the web", your browser opens the page, and that is all the app has to
do with the internet.

## What it remembers

Moonowl keeps your settings, the files you have read, the page you stopped at,
your bookmarks, your themes and the signatures you drew. It also keeps the
passages you highlighted, in case a file loses them. All of it is in one
folder:

| | |
|---|---|
| macOS | `~/Library/Application Support/app.moonowl` |
| Windows | `%APPDATA%\app.moonowl` |
| Linux | `~/.config/app.moonowl` |

You can open these files in any text editor. `settings.toml` has the settings,
and `library.toml` has what you read and where you stopped.

Anyone who uses your computer account can see what you have read. "Clear list" on
the start screen takes the files off the list there, but `library.toml` still has
their names, the page you stopped at, your bookmarks and your highlights. To
remove all of that, quit Moonowl and delete `library.toml`. Highlights that are
written in your PDFs stay in them, but those labeled "Only in Moonowl" are lost.

If you don't want Moonowl to remember your place in a
document, turn off "Come back to where I stopped" in Settings, under Reading.

## Your name in highlights

Highlights and comments are written into the PDF together with the name of the
person who made them. At first, this is the name of your computer account. To
use another name or none, change "Your name" in Settings, under Reading. Marks
you already made keep the old one.

Think of this when you send a file to someone who shouldn't know who commented
on it, such as in an anonymous review.

## Undo

Before each change to a document, Moonowl sets a copy aside, so that ⌘Z
(Ctrl+Z on Windows and Linux) can bring the old version back. The copies are
deleted when you close the window. After that, or if another program changes the
file in the meantime, you can't undo any more.
