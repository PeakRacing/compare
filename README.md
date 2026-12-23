# Compare

[简体中文](README_zh.md) | **English**

[Website](https://peakracing.github.io/compare/) · [Downloads](https://peakracing.github.io/compare/#downloads) · [Release notes](https://github.com/PeakRacing/compare/releases)

[![CI](https://github.com/PeakRacing/compare/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/PeakRacing/compare/actions/workflows/ci.yml)
[![Bundle native desktop](https://github.com/PeakRacing/compare/actions/workflows/bundle.yml/badge.svg?branch=main)](https://github.com/PeakRacing/compare/actions/workflows/bundle.yml)
[![License](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-1.100.1-orange.svg?logo=rust&logoColor=white)](rust-toolchain.toml)
[![Status](https://img.shields.io/badge/status-active-brightgreen.svg)](#project-status)
[![Platforms](https://img.shields.io/badge/platforms-Windows%20%7C%20macOS%20%7C%20Linux-lightgrey.svg)](#download)

Compare is a native desktop diff and merge tool built with Rust and GPUI. The desktop workbench and command-line tool share the same comparison, encoding, directory, archive and file services.

## Features

- **Text comparison and three-way merge**: Edit two text panes side by side, or resolve changes with **Local / Result / Remote** panes. Each pane can detect its encoding automatically or use UTF-8, UTF-16, UTF-32, GB2312, EUC-CN, GBK, GB18030, Big5, Shift JIS, Windows-1252 and other encodings. Line-ending style differences are ignored by default, with an option for strict comparison.
- **Safe saving and change actions**: Saves preserve the original encoding, BOM and line endings. Before writing, Compare checks the original bytes and target file. If the file changed on disk or another tab saved it, your draft is kept with recovery choices. Arrows beside change blocks copy changes between panes and support undo.
- **Binary, folders and archives**: Compare binaries in hex and ASCII views with byte-offset navigation. Folder comparison distinguishes new, modified, missing, conflicting and unreadable entries in paged tree and flat views. Built-in ZIP/TAR extraction has entry and size limits. External 7-Zip archives are checked before extraction.
- **Images and repositories**: Preview images side by side, zoom and inspect pixel differences. Inspect working copies through a local Git, Mercurial, Subversion, Bazaar, Darcs or CVS executable.
- **Native desktop experience**: Start with drag and drop, file pickers or recent comparisons. The home screen accepts up to three inputs and detects their comparison mode. Tabs keep drafts, scroll positions and undo history. Includes English and Simplified Chinese interfaces, system / light / dark themes, search and replace, and change navigation.

## Project status

Compare is under active development. Windows x64 has completed Release builds, automated desktop acceptance and performance measurements. GitHub Actions covers Rust tests and packaging for all three platforms. Check current [Actions](https://github.com/PeakRacing/compare/actions) results for platform status.

- See [performance budgets and measurements](docs/perf.md).
- See the [acceptance record](docs/native-parity.md) for desktop coverage.

## Download

Choose an installer or portable build on the [download page](https://peakracing.github.io/compare/#downloads). Verified files and SHA-256 checksums are available on [GitHub Releases](https://github.com/PeakRacing/compare/releases) without signing in. Windows x64 ships first. Other platforms appear as they pass verification.

| Platform | Portable | Installer |
| --- | --- | --- |
| Windows x64 | `Compare.exe` | NSIS installer (`.exe`) |
| Ubuntu 24.04 x64 | `.tar.gz` containing the executable, requiring compatible system libraries | Debian package (`.deb`) |
| macOS ARM64 | `.zip` containing `Compare.app` | Installer package (`.pkg`) |

The macOS app uses an ad-hoc signature, and packages are not notarized. See [desktop instructions](apps/desktop/README.md) for build and system requirements.

## Build and run

The repository pins Rust 1.100.1 in `rust-toolchain.toml`. Windows requires MSVC C++ Build Tools and a Windows SDK with `fxc.exe` and `rc.exe`. From the repository root:

```powershell
$env:RUST_MIN_STACK = '33554432'
cargo build --locked --release --manifest-path apps/desktop/Cargo.toml
.\apps\desktop\target\release\Compare.exe
```

Run core and desktop tests:

```powershell
cargo test --locked --workspace
cargo test --locked --release --manifest-path apps/desktop/Cargo.toml
```

Build only the command-line tool:

```powershell
cargo build --locked --release -p ccmp-headless
```

## Command line

```text
ccmp diff <left> <right> [--algorithm histogram|myers] [--json]
          [--left-encoding LABEL] [--right-encoding LABEL] [--compare-eol] [--binary]
ccmp merge <base> <local> <remote> [-o OUTPUT] [--style merge|diff3|zdiff3]
           [--base-encoding LABEL] [--local-encoding LABEL] [--remote-encoding LABEL]
           [--favor local|remote] [--json]
```

`ccmp diff` exits with status 0 on success, including when differences are found. `ccmp merge` exits with status 1 while unresolved conflicts remain. Runtime errors are written to standard error with exit status 1. Use `--binary` to compare raw bytes.

The desktop executable also accepts relative paths, comparison groups, pane labels and automatic merge options. Run `Compare.exe --help` for launch options or `Compare.exe --version` for the version. Both exit before opening a window. In Windows PowerShell, use `.\Compare.exe --help | Out-Host` to display its output.

For example:

```powershell
.\Compare.exe left.txt right.txt
.\Compare.exe --auto-merge --output=merged.txt -- local.txt base.txt remote.txt
```

## Documentation

- [Desktop build, shortcuts and workspace guide](apps/desktop/README.md)
- [Feature coverage](docs/parity.md)
- [Architecture](docs/architecture.md)
- [Acceptance record](docs/native-parity.md)
- [Performance budgets and measurements](docs/perf.md)

## License

Compare is licensed under the [Apache License 2.0](LICENSE).

[简体中文](README_zh.md) | **English**
