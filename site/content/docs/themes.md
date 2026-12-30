+++
title = "Themes"
description = "Dark mode, making a theme of your own, and the theme file format."
weight = 70
+++

## Choosing a theme

Click Theme in the menu bar. The window behind the menu changes as you click,
so you can try a few.

Moonowl remembers one light and one dark theme. ⌘D (Ctrl+D on Windows and
Linux) switches between them. With "Follow the system" turned on, as it is at
first, Moonowl switches when your computer does.

Most themes recolor the page itself. Moonowl Light and Professional don't: they
show the document as it was printed.

## Photos and charts

On a recolored page, pictures keep their colors, only lighter or darker to fit
the theme. If you want everything in the theme's two colors, turn off "Keep
colours in pictures" in Settings, under Appearance.

## Making your own

Choose "New theme…" at the bottom of the Theme menu. To start from a theme you
like, switch to it and choose "Copy this theme…". The page behind the window
shows every change.

You only need a text color and a background. Moonowl works out the rest, and
you can change any of it.

## Sharing a theme

In Settings, under Appearance, "Export theme…" saves the theme you are using as
a small file. "Import theme…" adds one that somebody sent you.

## Writing a theme file

A theme is a text file that ends in `.toml`. This is a complete one:

```toml
name = "Plum"
text = "#e8dff0"
background = "#241b2f"
```

And these are all the lines a theme can have:

| Line | What it colors | If you leave it out |
|---|---|---|
| `name` | The name in the menu | Required |
| `text` | Text on the page | Required |
| `background` | The page | Required |
| `accent` | Buttons, switches and the selected tab | A mix of the text and background colors |
| `link` | Links on the page | The accent |
| `selection_area` | Behind selected text | A light wash of the accent |
| `selection_text` | Selected text | Whichever of text and background is easier to read |
| `surround` | The space around the page | The background, a little darker |
| `bars` | The menu bar and the sidebar | The background |
| `recolor` | `false` leaves the page as printed | `true` |

Colors are written like `#e8dff0` or `#edf`. Names such as `steelblue` don't
work.

Press "Open themes folder" in Settings and put the file there. It appears in
the menu right away, and if you edit it, the page changes as soon as you save.
Don't edit the themes that came with Moonowl. They are written again every time
it starts, and your changes would be gone. Copy one under a new name.

To have an AI assistant write a theme, give it the table above and say what you
have in mind.
