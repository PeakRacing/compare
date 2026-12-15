# Compare

Compare is a native Rust desktop diff and merge tool built with GPUI.
The desktop app and CLI use shared Rust comparison and file services.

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
  Text and merge sessions saved by Compare remember each pane's chosen
  decoder. Panes set to automatic detect the encoding again when reopened.

## Build and run

On Windows x64, install Rust 1.100 or newer with MSVC, Visual Studio C++ Build Tools,
and a Windows SDK with `fxc.exe` and `rc.exe`. The repository pins
Rust 1.100.1 via rust-toolchain.toml. From the repository root:

```powershell
$env:RUST_MIN_STACK = '33554432'
cargo build --locked --release --manifest-path apps/desktop/Cargo.toml
& .\apps\desktop\target\release\Compare.exe
cargo test --locked --workspace
cargo test --locked --release --manifest-path apps/desktop/Cargo.toml
```

The **Bundle native desktop** workflow builds both formats on pushes to main or
master, version tags and manual runs. Download the artifact for your platform
from the workflow run.

| Platform | Portable | Installer |
| --- | --- | --- |
| Windows x64 | `Compare.exe` | NSIS setup EXE |
| Ubuntu 24.04 x64 | `.tar.gz` with the executable (requires compatible system libraries) | Debian package (`.deb`) |
| macOS ARM64 | ZIP containing `Compare.app` | Installer package (`.pkg`) |

The macOS app uses an ad-hoc signature. The packages are not notarized.
See the [desktop build instructions](apps/desktop/README.md),
[acceptance results](docs/native-parity.md) and [benchmarks](docs/perf.md).
The retired Tauri implementation is preserved in commit `6d8b977`.

Build the CLI with `cargo build --locked --release -p ccmp-headless`.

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

The desktop executable accepts grouped comparisons and relative file paths.
Run the executable with `--help` (or `-h`) to print its launch options, or
with `--version` to print its version. These standalone commands exit immediately.
In Windows PowerShell, use `.\Compare.exe --help | Out-Host` to display
the GUI executable's standard output in the terminal.
For example, `Compare --auto-merge --output=result.txt -- local.txt base.txt remote.txt`
writes the three-way merge to `result.txt`. Short options can carry their value
in the same argument, as in `-LBase` and `-oresult.txt`. Place `--` before filenames such
as `--diff` or `@blank` to open them literally. [Desktop CLI coverage](docs/parity.md)

In the desktop app, `-a` (or `--auto-compare`) on a folder group also
opens the differing regular files that have counterparts. For example,
`Compare -a left-dir right-dir --diff before.txt after.txt`
opens the folder comparison, its file tabs, then the final text comparison.

## License

MIT OR Apache-2.0. Meld is GPL-2.0-or-later and was used only as a behavioural
reference; no Meld source, UI files or test fixtures are copied into this
repository.
