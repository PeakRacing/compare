# CodeComparison

A fast, cross-platform visual diff and merge tool. CodeComparison is a
clean-room reimplementation of [Meld](https://meldmerge.org/)'s feature set,
built on a Rust engine with a Tauri 2 + React + CodeMirror 6 frontend.

> Status: **M0 (foundation)**. The diff engine, encoding/EOL layer, headless
> `ccmp diff` CLI and a first two-pane desktop view work. Folder comparison,
> version control, three-way merge and packaging are in progress. See
> [docs/parity.md](docs/parity.md).

## Why

Meld is excellent, but it is a Python/GTK application and becomes slow on large
files and folders. CodeComparison keeps the interaction model people know and
moves the expensive work (diffing, scanning, decoding, VCS) into Rust:

- line diff via `imara-diff`'s histogram algorithm with indentation
  post-processing (`postprocess_lines`),
- text normalised once into a line index; no per-line language-runtime objects,
- viewport-only intra-line highlighting,
- a native shell (WebView2 / WKWebView / WebKitGTK) instead of a Python runtime.

## Requirements

- Rust 1.85+ with a platform linker (MSVC on Windows), Node.js 22+ and npm.
- Linux: `libwebkit2gtk-4.1-dev`, `libgtk-3-dev`, `librsvg2-dev`, `patchelf`.

## Quick start

```powershell
# Rust engine + CLI tests
cargo test

# Headless diff
cargo run -p ccmp-headless -- diff .\before.txt .\after.txt

# Desktop app (dev)
cd apps/desktop
npm install
npm run tauri dev
```

Production build: `cd apps/desktop && npm run tauri build`.

## Layout

```
crates/ccmp-core      diff chunks, three-way combination, inline highlighting
crates/ccmp-io        decoding, BOM/EOL detection, line index, atomic save
crates/ccmp-fs        directory scanning, folder comparison, filters
crates/ccmp-vc        Git / Mercurial / SVN / Bazaar / Darcs / CVS adapters
crates/ccmp-archive   read-only zip/tar virtual filesystem
crates/ccmp-config    settings, recent comparisons, comparison files
crates/ccmp-headless  `ccmp` CLI
apps/desktop          Tauri shell + React/CodeMirror 6 UI
```

## CLI

```
ccmp diff <left> <right> [--algorithm histogram|myers] [--json]
```

The full Meld-compatible option set (`-L`, `-o`, `--auto-merge`,
`--comparison-file`, `--diff`, `@blank`, ...) lands with the CLI milestone.

## License

MIT OR Apache-2.0. Meld is GPL-2.0-or-later and was used only as a behavioural
reference; no Meld source, UI files or test fixtures are copied into this
repository.
