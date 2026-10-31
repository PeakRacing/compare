# Architecture

> Status: M0. This document describes the target architecture and the pieces
> that already exist. Update it as milestones land.

## Process model

```
┌───────────────────────────── Tauri webview (React 19 + TS) ─────────────────────────────┐
│  tab strip · file/folder/VC views · CodeMirror 6 editors · dialogs · status bar          │
│  Zustand stores · TanStack Virtual for large trees/tables · canvas overview map          │
└──────────────────────────────────────────┬──────────────────────────────────────────────┘
                                           │ Tauri IPC (commands + events)
┌──────────────────────────────────────────┴──────────────────────────────────────────────┐
│ Rust shell: document registry, settings, recent list, window/menu wiring, file dialogs  │
├──────────────────────────────────────────────────────────────────────────────────────────┤
│ ccmp-core   diff chunks · 3-way combination · inline word diff                            │
│ ccmp-io     decoding/EOL/BOM · LineIndex · atomic save                                    │
│ ccmp-fs     scan/compare/filters/copy/trash/watch · archive VFS                          │
│ ccmp-vc     git/hg/svn/bzr/darcs/cvs adapters                                            │
│ ccmp-archive zip/tar (+gz/bz2/xz/zst) read-only, external helpers for 7z/rar/...          │
│ ccmp-config settings JSON · recent JSON · comparison files · Meld INI import              │
└──────────────────────────────────────────────────────────────────────────────────────────┘
```

The core crates have no UI dependency and are usable from the CLI and from a
future C ABI (`ccmp-ffi`). The desktop shell owns document lifetime: code
mirror edits back to Rust as ranged deltas, Rust is authoritative on save.

## Text pipeline

1. `ccmp-io::load_file` reads bytes (128 MiB cap), sniffs a BOM (UTF-32 before
   UTF-16), detects binary data (NUL in the first 8 KiB), decodes UTF-8 fast
   path or `chardetng` guess, and normalises newlines to `\n` while recording
   the dominant EOL and a mixed-EOL flag.
2. `LineIndex` maps line numbers to byte offsets; `DiffSide` additionally keeps
   a 64-bit hash per line so equal runs can be skipped cheaply.
3. `ccmp-core::diff_pair` runs `imara-diff` (histogram) and calls
   `postprocess_lines` so chunks slide to indentation boundaries the way
   git/Meld users expect. Equal gaps are reconstructed into a contiguous chunk
   list.
4. Filters (`ignore blank lines`, text filters) are applied as line predicates;
   `apply_line_filter` collapses chunks whose removed and added lines are all
   filtered.
5. Saving re-encodes with the recorded encoding/BOM/EOL and replaces the file
   atomically (temp file in the same directory, fsync, rename, preserve mode).

## Three-way model

The GUI follows Meld: panes are `LOCAL | MERGED (middle, editable) | REMOTE`.
Two two-way diffs are computed against the middle pane and combined by
`ccmp-core::merge`. Auto-merge uses Meld's heuristic (M2); the headless CLI
uses a true base merge with `merge`/`diff3`/`zdiff3` conflict styles.

## Scroll synchronisation

Port of Meld's algorithm (filediff.py:2471-2554 in the reference tree):

- a sync point fraction (`0..1`) is chosen from the master pane's scroll
  position,
- the master line and intra-line fraction are derived from the centred
  viewport position,
- each other pane maps that line through `pair_changes` into its own space and
  computes a fractional target line,
- the target scroll offset is clamped, with an overscroll margin near EOF.

No spacer lines are inserted; panes stay independently scrollable.

## Performance strategy

- 200 ms debounce on edits, generation counter cancels stale diffs.
- Inline word diff only for chunks intersecting the viewport, with caps
  (20 000 changed lines / 100 000 chars).
- Folder scan uses `ignore`'s parallel walker with gitignore and hidden-file
  filtering disabled; shallow compare (size+mtime) first.
- Large-file mode: above a threshold, syntax highlighting and inline diff are
  disabled and the editor runs read-only.
- No runtime network access.

## Open decisions

- Exact M2 auto-merge conflict pairing; compare with `Merger.merge_3_files`.
- Whether CM6 or Rust owns undo history for edit sessions (currently CM6).
- External archive-helper discovery on Windows (`7z.exe`, `bsdtar.exe`).
