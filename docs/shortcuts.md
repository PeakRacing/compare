# Keyboard shortcuts

Implemented bindings in the desktop app. `Primary` is Ctrl on Windows/Linux
and Cmd on macOS; in the app's Help dialog (F1) the same list is shown with the
platform's key names.

## Global

| Action | Shortcut |
| --- | --- |
| Help / about | F1 |
| Save every modified pane | Primary+S |
| Find and replace in the active pane | Primary+F |
| Find in every pane | Primary+Shift+F |
| Next / previous match | F3 / Shift+F3 |
| Go to line in the active pane | Primary+I |
| Close the find bar or dialog | Esc |

## Comparison

| Action | Shortcut |
| --- | --- |
| Previous change | Alt+Up / Primary+E |
| Next change | Alt+Down / Primary+D |
| Auto-merge (three-way) | Primary+Shift+M |
| Swap the two file panes | Alt+\\ |
| Copy the right file over the left one | Alt+Left |
| Copy the left file over the right one | Alt+Right |
| Move the active file to the trash | Alt+Delete |

In a focused text editor, Alt+Up and Alt+Down first try to move the current
line or selected lines. At the top or bottom boundary, when the lines cannot
move in that direction, the shortcut navigates to the previous or next change.
Use the toolbar arrows to jump between changes while keeping your text intact.

The shortcut table is mirrored in `apps/desktop/src/shortcuts.ts`, which is the
source of truth used by the in-app Help dialog.
