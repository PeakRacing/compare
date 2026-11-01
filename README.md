# CodeComparison

A fast, cross-platform visual diff and merge tool. CodeComparison is a
clean-room reimplementation of [Meld](https://meldmerge.org/)'s feature set,
built on a Rust engine with a Tauri 2 + React + CodeMirror 6 frontend.

> Status: **v0.1 preview**. Two- and three-pane file comparison, recursive
> folder comparison (with ISO date and permission columns), Git/Mercurial/
> Subversion/Bazaar/Darcs/CVS status and diff, image and archive comparison
> (including 7-Zip helper formats), a three-way merge console, multi-tab
> navigation, preferences, syntax and intra-line highlighting, sync points,
> Meld-style aligned change blocks (gap fillers keep both sides level while
> scrolling), patch export, recent comparisons, all-pane find, per-pane overview maps,
> drag-and-drop opening, a three-slot home composer that detects file, folder,
> image, archive and `.meldcmp` inputs and locks each comparison to one type,
> `.meldcmp` comparison files (load and save),
> single-instance window reuse, system/light/dark themes, help/about and a
> bilingual (English / 简体中文) UI that follows the OS locale are implemented,
> plus a headless CLI. The desktop shell uses a compact, editor-style layout
> (AppBar + tabs + session bar + action bar) described in [docs/ui.md](docs/ui.md).
> Remaining parity gaps (first green run of the
> three-OS bundle workflow) are tracked in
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

Measured on a 100 000-line pair: 301 ms diff, 1.34 s cold launch to rendered
result, 44 MB RSS, 15.3 MB executable. See [docs/perf.md](docs/perf.md).

## Requirements

- Rust 1.85+ with a platform linker (MSVC on Windows), Node.js 22+ and npm.
- Linux: `build-essential`, `libssl-dev`, `libwebkit2gtk-4.1-dev`,
  `libgtk-3-dev`, `librsvg2-dev`, `patchelf`.

## Quick start

```powershell
# Rust engine + CLI tests
cargo test

# Headless diff
cargo run -p ccmp-headless -- diff .\before.txt .\after.txt

# Three-way merge (exit code 1 if conflicts remain)
cargo run -p ccmp-headless -- merge base.txt local.txt remote.txt -o merged.txt

# Desktop app (dev)
cd apps/desktop
npm install
npm run tauri dev
```

Production build: `cd apps/desktop && npm run tauri build`. On Windows this
writes a portable executable to `target/release/codecomparison.exe` and an
NSIS installer to `target/release/bundle/nsis/` (4.22 MiB). On Linux and macOS
the platform config in `apps/desktop/src-tauri/tauri.linux.conf.json` /
`tauri.macos.conf.json` selects AppImage + deb and dmg + app bundles.
`.github/workflows/bundle.yml` builds those bundles on all three operating
systems (run manually or on a `v*` tag) and uploads them as workflow
artifacts.

## Layout

```
crates/ccmp-core      diff chunks, three-way combine/auto-merge, base merge, inline highlighting
crates/ccmp-io        decoding, BOM/EOL detection, line index, atomic save
crates/ccmp-fs        directory scanning, folder comparison, filters, copy/trash
crates/ccmp-vc        Git, Mercurial, Subversion, Bazaar, Darcs and CVS adapters
crates/ccmp-archive   read-only zip/tar(+gz/bz2/xz/zst) extraction
crates/ccmp-config    settings, recent comparisons, comparison files
crates/ccmp-headless  `ccmp` CLI
apps/desktop          Tauri shell + React/CodeMirror 6 UI
```

## CLI

```
ccmp diff <left> <right> [--algorithm histogram|myers] [--json]
ccmp merge <base> <local> <remote> [-o OUTPUT] [--style merge|diff3|zdiff3]
           [--favor local|remote] [--json]
```

The Meld-compatible GUI launch options (`-L`, `-o`, `--auto-merge`,
`--comparison-file`, `--diff`, `@blank`, ...) are partially wired; see
[docs/parity.md](docs/parity.md).

## License

MIT OR Apache-2.0. Meld is GPL-2.0-or-later and was used only as a behavioural
reference; no Meld source, UI files or test fixtures are copied into this
repository.
