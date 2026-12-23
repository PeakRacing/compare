# Architecture

Compare is a native Rust desktop application built with GPUI Kit. The desktop binary in `apps/desktop` shares comparison, file, encoding, directory, archive, image and version-control services with the headless `ccmp` CLI.

## Process model

`text
apps/desktop   GPUI workbench: home, tabs, editors, aligned views, dialogs, themes, search
ccmp-service   document registry, versions, comparison jobs, safe save and folder sessions
ccmp-core      line and large-file diff, filters, word diff, three-way merge
ccmp-io        decoder, BOM and EOL handling, line indices, binary detection, staged writes
ccmp-fs        directory scans, filters, copy and trash, archive virtual filesystem
ccmp-archive   ZIP/TAR readers, path validation, extraction limits and external 7-Zip checks
ccmp-vc        Git, Mercurial, Subversion, Bazaar, Darcs and CVS adapters
ccmp-config    preferences, recent files and saved comparison sessions
ccmp-headless  `ccmp diff` and `ccmp merge` command-line interface
`

The core crates are independent of the UI. The desktop workbench owns window and tab state, while `ccmp-service` owns document versions, comparison caches and save coordination.

## Text pipeline

1. `ccmp-io` reads the input within the configured size limit, detects BOM, encoding and binary content, and records line endings.
2. A `DiffSide` keeps a line index and per-line hashes for the current document version.
3. `ccmp-core::diff_pair` runs `imara-diff` with histogram or Myers, then post-processes chunks and applies line filters.
4. The editor submits UTF-8 byte deltas with document versions. The service reuses snapshots and line indexes for unchanged documents. An 80 ms debounce allows one comparison in flight and one latest pending request. Results that do not match the active session and versions are discarded.
5. Saving re-encodes with the original encoding, BOM and line endings. Before replacement it verifies the original bytes and target identity, stages a temporary file beside the destination, and only confirms the snapshot that was written. Edits made while saving remain dirty.

## Three-way model

The GUI displays `LOCAL | MERGED | REMOTE`, with the middle pane editable. Two diffs against the middle pane combine into conflict-aware chunks in `ccmp-core::merge`. Auto-merge resolves unambiguous changes and preserves conflict markers. Pull-all, resolve-all and the CLI base merge with `merge`, `diff3` or `zdiff3` styles use the same core types.

## Alignment and scrolling

Comparison rows map changed ranges between panes. Synchronized scrolling maps viewport positions through diff chunks and coalesces work per frame. Panes remain independently scrollable. Alignment and gutter arrows use painted coordinates, leaving the source buffers unchanged. Segment copy operations use editor undo transactions and reject read-only targets, stale versions or mismatched documents.

## Performance strategy

- Versioned snapshots, cached line indexes, an 80 ms edit debounce and one in-flight plus one pending comparison per session.
- Visible-range inline decoration, per-frame scroll synchronization and cancellable background search.
- Files of at least 4 MiB or 100,000 lines use a fast display mode by default. Syntax colouring and inline decorations are disabled while editing, merge, find and save remain available.
- Paged directory trees and flat lists reuse read buffers. Switching back to a tab reuses its scan result, and write operations refresh once.
- Archive extraction uses shared path validation. Built-in extraction allows at most 200,000 entries and 4 GiB of extracted data. External 7-Zip archives are checked before extraction and rejected when safety cannot be confirmed.
- Temporary extraction directories are owned by a session and released after the last referencing tab closes.
- No runtime network access.
