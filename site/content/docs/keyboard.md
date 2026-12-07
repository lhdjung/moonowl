+++
title = "Keyboard"
description = "Every shortcut, and how to change them."
weight = 90
+++

Everything Moonowl does from the keyboard is an action with a name. The
tables below list every action with the keys it has when you install
Moonowl. Settings has the same list on its Keyboard page.

## Changing a key

Shortcuts are kept in a file called `keys.toml`, in Moonowl's settings
folder. To open it, press Open keys file on the Keyboard page in Settings.
It lists every action on a line that is commented out. Remove the `#` from a
line and put the keys you want in it:

```toml
find = ["mod+f", "/"]
spread = ["s"]
dark = []
```

`mod` is ⌘ on a Mac and Ctrl on Windows and Linux. The other modifiers are
`ctrl`, `alt` and `shift`. Two keys separated by a space are pressed one
after the other, as in `"g g"`. An empty list takes the keys away from an
action, and an action you do not name keeps its usual keys.

After saving the file, press Reload on the Keyboard page. If a line cannot be
read, or two actions ask for the same key, the page says so, and the rest of
the file still applies.

{{ <keys /> }}
