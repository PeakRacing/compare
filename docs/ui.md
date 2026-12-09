# Desktop interface

The start screen has one drop area. Drop two items anywhere in it, or use
the **File…** and **Folder…** buttons to choose each side. A drop on an input
card targets that side. **Auto** detects text, images, binaries, directories,
archives and saved `.meldcmp` files. A directory can be compared with an
archive. Unsupported mixes, missing paths and duplicates show an inline
message and leave the current inputs in place.

Choose **Three-way merge** to show Local, Result and Remote, or use **Add
third input** for an optional third text file or folder. **Hex** and **Images**
use two sides. **Version control** opens a local repository. The most recent
comparisons can be opened directly from the start screen. History remembers
an explicitly selected text or hex view and the decoder selected in each text
pane. Automatic decoding runs again against the current file contents.

| Workspace | Main controls |
| --- | --- |
| Text and merge | Save, find in every pane, previous/next change, and **Differences**. The differences list can be collapsed and becomes a drawer in a narrow window. |
| Directory and archive | Folders use gold icons and bold names; file icons identify code, images, archives and links. A missing side keeps the corresponding name visible. Status symbols and filters show differences, while tree indentation leaves size and date columns aligned. Expand folders or switch to the flat list. Review the exact paths before copy or trash. Incomplete scans and extracted archives cannot be written through the directory view. |
| Hex | Jump to a byte offset, move between byte differences, and open the pair as text. The read-only hex view compares by offset and supports up to 128 MiB per side. |
| Image | Fit, actual size, zoom and show differing pixels. |
| Repository | Refresh, open a change and run commands supported by the current VCS adapter. |

Text differences have curved connectors between the panes and unboxed arrows
beside each visible change block. The 24 px hit areas show a soft circular
background on hover and a visible circular outline for keyboard focus;
reduced-motion preferences disable the small hover movement.
Click **→** to copy that block from left to right,
or **←** for right to left; the selected toolbar change does not affect the
arrow's target. In a three-way comparison the arrows point from Local or
Remote into Result. Each copy is undoable. Actions are unavailable while the
comparison is out of date or the destination is read-only.

Directory entries use a distinct foreground, tinted background and side stripe
for each state: **green +** for new, **blue ±** for modified, **orange −** for
missing, **purple ≠** for a file/directory type conflict, and **rose !** for an
error. Unchanged entries use the neutral palette. Filters use the same colours
and count entries with that state on any active side, so a one-sided entry
appears in both New and Missing. Missing names remain visible opposite the
existing file or folder. Colours are adjusted for both themes; symbols and
labels keep the state readable without relying on colour alone.

In tree view, filtering keeps the folders that lead to matching entries,
including when their children have not been expanded. In the flat list, the
filter counts cover the entries available there. A file/folder type conflict
appears once in that list. Clearing every status filter gives an empty list.

In a text pane, use its encoding selector to re-open that side with a
specific decoder, and its LF / CRLF / CR selector to change the line endings
on the next save. **Ignore line ending style** is enabled by default in
comparison options. Turning it off makes LF, CRLF and CR compare differently;
an absent final newline is still significant. **Open as hex** is in the
text workspace menu. Reopening as a different mode or encoding keeps any
unsaved edits in their original tab.

The tab strip preserves editor selection, scroll position and undo history.
Save reports success for the version that reached disk; newer edits still
show the unsaved marker. If disk content changed, choose **Reload**,
**Save as**, or **Cancel**. If the original encoding cannot represent an
edit, choose **Save as UTF-8** or keep the text open.

At 4 MiB or 100,000 lines per pane, the editor suspends syntax and inline
decorations to keep editing and scrolling responsive. Full line differences,
merge actions, search and save remain available. `Ctrl+S` saves,
`Ctrl+Shift+F` searches the panes, `Alt+↑`/`Alt+↓` move between changes,
and `F1` lists shortcuts. Theme and language can be changed from Preferences.
