# User interface

CodeComparison uses a compact, editor-style chrome modelled on VS Code,
Beyond Compare and Meld: one primary action per row, icon-first controls, and
secondary commands in menus.

```
┌ AppBar ───────────────────────────────────────────────┐ 44 px
│ brand   Compare ▾   Recent ▾            save ☀ ⚙ ? │
├ TabStrip ─────────────────────────────────────────────┤ 34 px
│ tab  tab  +                                           │
├ SessionBar (file comparisons only) ───────────────────┤ 38 px
│ left chip   ⇄   right chip   双栏/三路   Compare  save │
├ ActionBar ────────────────────────────────────────────┤ 34 px
│ ‹ › 0/6  copy ← →  🗑  ⋯   …   find  view  options  ⋯ │
├ Panes / folder / VC / image content ──────────────────┤
├ StatusBar ────────────────────────────────────────────┤ 24 px
```

## Home composer

The empty pair/triple view is a three-slot composer:

```
┌ 1 Left · required ┐ ┌ 2 Middle · optional ┐ ┌ 3 Right · optional ┐
│ drop a file here  │ │ drop a file here    │ │ drop a file here│
│  File…  Folder…   │ │  File…  Folder…     │ │  File…  Folder… │
└───────────────────┘ └─────────────────────┘ └─────────────────┘
type locked: File — other slots must match
[ Compare ]  select 1 more item                       [ Clear ]
```

- Any slot accepts a click (the whole card) or a drop. Types are detected in
  the backend (`path_kinds`): `file`, `folder`, `image`, `archive`,
  `comparison` (`.meldcmp`) and `missing`.
- The first item locks the family: `file`; `folder`/`archive` (both are tree
  comparisons and can be mixed); `image` (exactly two slots, the third is
  disabled). Selecting a mismatched, duplicate, missing or overflowing path
  keeps the existing slots and shows an inline red message.
- Two filled slots compare as a pair (gaps are allowed, e.g. slots 1 and 3);
  three filled slots open the three-way merge in slot order (local, merged,
  remote). A lone `.meldcmp` loads its saved comparison immediately.
- Dropping on a specific card fills that slot; dropping elsewhere on the home
  view fills the first empty slot. Dragging over the window highlights only
  the card under the pointer.
- `Compare ▾` items pre-open the matching picker (files/folders may select
  several at once) and then keep the user in the composer so the remaining
  slot can be chosen. `New comparison tab` returns to an empty composer.

## Where commands live

- **Compare ▾** – new file/folder/VC/image comparison, new comparison tab.
- **Recent ▾** – reopen a recent comparison or clear the list.
- **Session bar** – side chips replace the old `Open left…` / `Open right…`
  buttons: click a chip to pick a file. The middle swap button exchanges the
  panes; the segmented control switches between two panes and three-way merge;
  the primary button re-runs the comparison.
- **Action bar** – change navigation (`‹`/`›`, `Alt+↑`/`Alt+↓`), chunk actions
  (copy right/left, delete, change menu), the find popover, and three menus:
  - `view` (sliders): word wrap, line numbers, current line, whitespace, font
  - `options` (diff): ignore blank lines, text filters, sync points, patch,
    preferences
  - `⋯` (more): save all, swap, push/pull, open file, copy path, delete file,
    go to line, find in current pane
- **Pane header** – save, save as, revert and lock are icon buttons; the title
  shows the dirty dot and encoding/EOL/line metadata.
- **Folder view** – the mode bar picks folders and opens the options popover
  (case, symlinks, shallow scan, filters, compare three folders). The folder
  action bar has copy directions, delete, compare marked/differing, a `⋯` menu
  (clear marks, flatten) and state filter chips.
- **Version control** – mode bar opens/refreshes the repository; the list
  shows state badges and hover actions; the bottom commit bar keeps the
  message, update/push and commit together.
- **Image view** – fit, 100 %, zoom, sync and pixel-difference controls in a
  single toolbar; the difference view replaces both panes.
- **Preferences / Help** are modals from the AppBar; **New comparison** returns
  to the home composer instead of opening a modal.

## Responsiveness

The shell is designed to stay on one row down to a 960×600 window (944 px
client width); labels are short, secondary controls are icon-only, and longer
content truncates with a tooltip. Layout uses the theme tokens in
`apps/desktop/src/styles.css` so light and dark themes share the same
structure.
