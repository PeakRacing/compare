# Meld feature parity

Reference: Meld 3.99.0 (`F:\code\gitlab\meld`), GPL-2.0-or-later, read-only
behavioural reference. Status values: `done`, `partial`, `planned`.

| Area | Feature | Status |
| --- | --- | --- |
| File | 2-pane text comparison with live re-diff | done (80 ms debounce, versioned results) |
| File | 3-pane LOCAL / MERGED / REMOTE | done (view, conflict navigation, use local/remote, auto-merge, pull-all, resolve-all, save merged) |
| File | Chunk model insert/delete/replace/conflict | done (2-way and 3-way) |
| File | Intra-line highlighting | partial (word-level marks inside replace chunks in two-pane view; three-pane conflicts and a reusable core API pending) |
| File | Save / save-as / save-all / revert | done |
| File | Encoding + EOL detection and preservation | done (per-pane decoder and line-ending controls; optional strict LF/CRLF/CR comparison) |
| File | Atomic save with permission preservation | done (checks the original file bytes again before replacement and offers save recovery) |
| File | Binary hex comparison | done (read-only, offsets and byte-difference navigation) |
| File | Read-only toggle, overwrite mode | partial (toggle; overwrite pending) |
| File | Undo/redo | done (CM6 history; deltas mirrored to Rust) |
| File | Status bar encoding/EOL/line-col | partial (encoding/EOL/lines/dirty) |
| File | Tabs, dirty markers, drag & drop | done (text, merge, directory, repository, image and hex tabs; editor selection, scroll and history persist across tab changes) |
| File | Swap panes, push/pull changes, delete to trash | done (toolbar + Alt+\ / Alt+Left / Alt+Right / Alt+Delete) |
| File | Open external / reveal folder, copy full path | partial (open file + reveal + copy path; open containing folder pending) |
| File | Copy/delete change above/below | done (Change… menu: copy above/below in both directions, delete above/below) |
| File | Next/prev change, diff, conflict | done (change + conflict navigation; prev/next-diff shortcut pending) |
| File | Merge all left/right/all | done (auto-merge, pull all, resolve all) |
| File | Merge console with copy/clear | done (per-tab merge log of auto-merge/merge-all/save events with error highlighting, copy and clear) |
| File | Sync points | done (add/clear at active line; segment-aligned diff) |
| File | Find/replace with regex/case/wrap, cross-pane | partial (per-pane CM6 panel for replace; all-pane find bar with case/regex, counts and F3 navigation) |
| File | Go to line | done |
| File | Format as patch (any pane pair) | partial (2-pane unified patch, reverse, copy/save; 3-way pair choice pending) |
| File | Text filters, ignore blank lines | done (regex text filters + blank-line ignore) |
| File | Syntax highlighting + color schemes + language override | partial (lazy grammar loading for most languages via language-data; dark and light token palettes; manual color-scheme override pending) |
| File | Line numbers, whitespace, wrap, font, indent, zoom | partial (numbers/whitespace/wrap/current line/font zoom done; indent settings pending) |
| File | Overview map (chunkmap/filemap) | partial (per-pane change bands coloured by kind, click to jump; viewport indicator and drag-scrolling pending) |
| File | Scroll lock + Meld-style vertical sync | done (alignment gap fillers reserve the same space per chunk so identical scroll offsets keep lines level, with colour-tinted filler blocks; chunk-mapped fallback for wrapped/virtualized panes; horizontal mirror) |
| Folder | 2/3 recursive tree comparison | done (per-tab scan versions, paged tree and flat views, open pair/triple on double-click) |
| Folder | Same/Modified/New/Missing/Error + SameFiltered states | partial (all states except SameFiltered; populated by scanner) |
| Folder | Columns: name/size/mtime/ISO/permissions | done (name/size/modified columns with headers, optional ISO date format and a permissions column with `rwx` mode strings, Windows shows `—`) |
| Folder | File and directory exclusions + state filters | done (filename globs, directory names ending in `/`, root-relative globs, state toggles) |
| Folder | Ignore case, normalize encoding, shallow compare | partial (ignore-case/shallow UI done; normalize encoding pending) |
| Folder | Ignore symlinks | done |
| Folder | Copy left/right, delete, mark + compare-marked | done (copy both directions, trash delete with in-app confirmation, per-file marks and Compare marked opens one tab per pair) |
| Folder | Flatten folders, auto-compare, summary bars | partial (tree/flatten toggle, footer summary and Compare differing opens one tab per modified pair, up to 40 at once) |
| Folder | Archives (zip/tar built-in; 7z/rar/... helpers) | done (zip + tar/gz/bz2/xz/zst built-in; 7z/rar/cab/iso/deb/rpm/cpio/lha/xar/ar/z/lzma via a detected 7-Zip helper, read-only) |
| VC | Git/Hg/SVN/Bzr/Darcs/CVS states + filters | done (all six adapters report status with filters; bzr/darcs/cvs parsing is unit-tested, live runs require the tools) |
| VC | Compare, add/unstage/remove/revert/resolve/delete-locally | done (compare/add/remove/discard for all six adapters with capability-gated buttons, git conflict resolve and unstage of staged entries) |
| VC | Commit/update/push dialogs, console output | done (commit panel plus Update/Push with captured console output; Subversion and CVS report that they have no push) |
| VC | Conflict 3-pane merge with merge output | done (ours/merged/theirs, editable merged) |
| VC | Left-is-local and merge-file-order preferences | planned |
| Image | Side-by-side image view, zoom/fit/pan | done |
| Image | Pixel-level difference view | done (difference map with changed-pixel count and ratio; differing dimensions reported) |
| Shell | Start screen, recent, preferences | done (three visible input slots, automatic two- or three-input comparison, mode shortcuts and recent comparisons) |
| Shell | Window state, theme, single instance | done (single instance reuses the running window and opens each launch as a tab; window size/position persist; system/light/dark theme switching with a light editor palette) |
| Shell | Save-confirm, help, about | done (in-app confirmations for window/tab close, revert and delete-to-trash; F1 Help/About dialog with the implemented shortcut table and app version) |
| Shell | i18n en + zh-CN | done (zero-dependency source-string dictionary, OS locale detection with a Preferences → Language override, CJK-friendly layout, and translated CodeMirror search/go-to-line phrases) |
| CLI | Meld-compatible options and `@blank` | partial (`-L`, `-o`, `--auto-merge`, `--diff` groups open as tabs, `@blank` and `.meldcmp` comparison files/`--comparison-file` load File/Folder/Version control/Merge comparisons; the current comparison can be exported with `Save cmp…`) |
| CLI | Headless diff/merge (`ccmp diff`, `ccmp merge --style merge\|diff3\|zdiff3 --favor`) | done |
| Packaging | Windows/macOS/Linux installers + portable | partial (Windows Release builds locally; see [acceptance record](qa-windows.md); macOS/Linux bundle workflow is configured) |

Explicit non-goals for v1: GVFS remote URIs, writing inside archives,
patch application, GNOME pixel-identical layout, signed/notarised builds by
default.







