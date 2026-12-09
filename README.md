# CodeComparison

A fast, cross-platform visual diff and merge tool. CodeComparison is a
clean-room reimplementation of [Meld](https://meldmerge.org/)'s feature set.
The Tauri 2 desktop app uses React and CodeMirror 6. An independently built
GPUI native candidate for Windows x64 shares the Rust comparison and file services.

> Status: **v0.1 preview**. See [Windows acceptance](docs/qa-windows.md),
> [performance measurements](docs/perf.md), [Tauri feature coverage](docs/parity.md)
> and [GPUI candidate acceptance](docs/native-parity.md).

- Compare and edit text side by side, or resolve a three-way merge. Each pane
  can detect encoding or reopen with UTF-8, UTF-16/32, GB2312, GBK, GB18030,
  Big5, Shift JIS, or Windows-1252. Compare LF/CRLF/CR styles when needed;
  the default ignores the style. Saves preserve encoding, BOM, and line
  endings and stop if the file changed on disk. Arrows beside each change
  block copy it directly between panes and support undo.
- Compare binaries in a read-only hex and ASCII view. Changes are reported
  at byte offsets. Open the same pair as text or hex in a separate tab.
- Compare directories, ZIP/TAR and other archives, and images. Review the
  full destination before overwriting or sending a file to the recycle bin.
  Directory states have distinct colours, symbols and filters for new,
  modified, missing, conflicting and unreadable entries.
  Use a local Git, Mercurial, Subversion, Bazaar, Darcs, or CVS executable to
  see repository changes.
- Drop files on the start screen or reopen a recent comparison. Keep
  multiple workspaces open, save or load Meld `.meldcmp` files, and use the
  English or 简体中文 interface in system, light or dark mode.
  Text and merge sessions saved by CodeComparison remember each pane's chosen
  decoder. Panes set to automatic detect the encoding again when reopened.

## Why

Meld is excellent, but it is a Python/GTK application and becomes slow on large
files and folders. CodeComparison keeps the interaction model people know and
moves the expensive work (diffing, scanning, decoding, VCS) into Rust:

- line diff via `imara-diff`'s histogram algorithm with indentation
  post-processing (`postprocess_lines`),
- cached text snapshots and line indexes, reused until a document changes,
- viewport-only intra-line highlighting,
- a native shell (WebView2 / WKWebView / WebKitGTK) instead of a Python runtime.

At 4 MiB or 100,000 lines, syntax and inline highlighting switch off
automatically. Editing, searching, line differences and saving remain
available. On December 2, the Windows x64 shared engine recalculated a
100,000-line pair after a one-sided edit in 2.74 ms median and 3.79 ms P95
across 80 samples. Timing ends when the service returns the diff. Desktop
debounce, layout and paint are measured separately. A December 7 Windows x64
Release full-content scan of 100,000 nested file pairs found 500 changes in
3.09 s median and 3.23 s P95 over 11 repeats with the OS cache retained. See the [Windows
benchmarks](docs/perf.md) for raw samples, desktop build dates and budgets.

## Requirements

- The root Cargo workspace declares Rust 1.90 as its minimum. CI builds with
  stable Rust. The Tauri frontend build uses Node.js 24 and npm.
- Windows: Visual Studio C++ Build Tools (MSVC and Windows SDK), and the
  Microsoft Edge WebView2 Runtime for running the Tauri app. The installer can
  download the runtime if it is missing.
- The independent GPUI Windows build was verified with Rust 1.99.1 MSVC and
  the Windows SDK tools `fxc.exe` and `rc.exe`. Its executable runs directly
  on Windows. See the [native build instructions](apps/native-prototype/README.md).
- macOS: Xcode Command Line Tools.
- Linux: `build-essential`, `libssl-dev`, `libwebkit2gtk-4.1-dev`,
  `libgtk-3-dev`, `librsvg2-dev`, `libayatana-appindicator3-dev`, `patchelf`.
- 7-Zip is optional for archive formats handled by the external helper.

## Quick start

### Windows x64 native candidate

From the repository root on a Windows x64 MSVC host, build and start the
standalone GPUI executable:

```powershell
cargo build --locked --release --manifest-path apps/native-prototype/Cargo.toml
& .\apps\native-prototype\target\release\ccmp-native-preview.exe
```

Drop two files or two folders into any two home slots to compare them.
To open a three-file merge directly, supply the local, base and remote
paths together. You can also reopen a saved comparison:

```powershell
& .\apps\native-prototype\target\release\ccmp-native-preview.exe .\local.txt .\base.txt .\remote.txt
& .\apps\native-prototype\target\release\ccmp-native-preview.exe --comparison-file .\review.meldcmp
```

### Shared CLI and Tauri desktop app

```powershell
# Rust engine + CLI tests (no webview needed)
cargo test --locked

# Headless diff
cargo run -p ccmp-headless -- diff .\before.txt .\after.txt
cargo run -p ccmp-headless -- diff .\before.txt .\after.txt --left-encoding gb2312 --right-encoding utf-8 --compare-eol
cargo run -p ccmp-headless -- diff .\before.bin .\after.bin --binary --json

# Three-way merge (exit code 1 if conflicts remain)
cargo run -p ccmp-headless -- merge base.txt local.txt remote.txt -o merged.txt

# Desktop app (dev)
cd apps/desktop
npm ci
npm test
npm run tauri dev
```

Run `npm run tauri build` in `apps/desktop` to build Release. On Windows this
writes a portable executable to `target/release/codecomparison.exe` and an
NSIS installer to `target/release/bundle/nsis/`. On Linux and macOS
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
crates/ccmp-service   shared versioned text documents, pair diff and checked saves
apps/desktop          Tauri shell + React/CodeMirror 6 UI
apps/native-prototype independent GPUI desktop workbench (experimental)
```

In the December 8 Windows x64 QA Release comparison, startup with a reused
profile took 533.87 ms P95 with GPUI and 1051.36 ms with Tauri. Opening a
10 MiB file against an empty file took 206.42 ms and 618.27 ms respectively.
A one-sided edit in a 100,000-line pair reached the matching frame in
111.88 ms and 164.90 ms (40 edits per application, including the 80 ms
debounce). These measurements used a warm OS cache. See the
[matched measurements](docs/perf.md#windows-desktop-after-the-home-input-fix-december-8),
[native build instructions](apps/native-prototype/README.md) and
[feature acceptance report](docs/native-parity.md).

## CLI

```
ccmp diff <left> <right> [--algorithm histogram|myers] [--json]
          [--left-encoding LABEL] [--right-encoding LABEL] [--compare-eol] [--binary]
ccmp merge <base> <local> <remote> [-o OUTPUT] [--style merge|diff3|zdiff3]
           [--base-encoding LABEL] [--local-encoding LABEL] [--remote-encoding LABEL]
           [--favor local|remote] [--json]
```

Every successful `ccmp diff` returns 0, including comparisons with changes.
`ccmp merge` returns 1 when conflicts remain. Both commands report runtime
errors on stderr and return 1. Use `--binary` to compare raw bytes.

Merge detects each input encoding independently. For mixed sources, for example,
use `ccmp merge base.txt local.txt remote.txt --base-encoding GB2312 --local-encoding UTF-16LE --remote-encoding UTF-8 -o merged.txt`.
The merged file uses UTF-8 and LF. A decoding error leaves an existing output file intact.

Both desktop executables accept grouped comparisons and relative file paths.
Run either executable with `--help` (or `-h`) to print its launch options, or
with `--version` to print its version. These standalone commands exit immediately.
In Windows PowerShell, use `.\codecomparison.exe --help | Out-Host` to display
the GUI executable's standard output in the terminal.
For example, `codecomparison --auto-merge --output=result.txt -- local.txt base.txt remote.txt`
writes the three-way merge to `result.txt`. Short options can carry their value
in the same argument, as in `-LBase` and `-oresult.txt`. Place `--` before filenames such
as `--diff` or `@blank` to open them literally. [Desktop CLI coverage](docs/parity.md)

In both desktop apps, `-a` (or `--auto-compare`) on a folder group also
opens the differing regular files that have counterparts. For example,
`ccmp-native-preview -a left-dir right-dir --diff before.txt after.txt`
opens the folder comparison, its file tabs, then the final text comparison.

## License

MIT OR Apache-2.0. Meld is GPL-2.0-or-later and was used only as a behavioural
reference; no Meld source, UI files or test fixtures are copied into this
repository.
