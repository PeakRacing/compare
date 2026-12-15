# Performance budgets and Windows measurements

## GPUI Kit 1.0.0 on Windows x64, 2026-12-15

The local working tree based on eddaa3a used Rust 1.100.1. The ordinary Release
EXE was 54,824,448 bytes (SHA-256
`0d7607e630d61ae9ac9a2fbc2d99509543e78ea5b30fa9a6229346c37ee51792`).
The NSIS installer was 12,020,405 bytes. Desktop timing used a separate
`windows-qa` Release on a background Win32 desktop at 960×600, 100% scale,
Consolas 13, alignment on, wrapping, syntax and inline highlights off.
Two rounds used fresh and reused profiles with the OS cache retained.
A fresh profile does not measure system cold start.

| Desktop observation | Samples | Median | P95 | Budget |
| --- | ---: | ---: | ---: | ---: |
| Fresh profile to home | 20 | 708.30 ms | 1021.44 ms | — |
| Reused profile to home | 20 | 706.75 ms | 1068.79 ms | 1500 ms |
| Forward 10 MiB file and empty peer to painted comparison | 20 | 161.16 ms | 223.57 ms | 400 ms |
| Forward 100k-line pair to painted comparison | 20 | 143.43 ms | 203.58 ms | — |
| Edit to painted diff including debounce | 40 | 97.47 ms | 104.24 ms | 250 ms |
| Scroll handler | 140 | 0.006 ms | 0.0099 ms | 4 ms |
| Scroll to paint | 140 | 6.79 ms | 9.36 ms | — |
| 100k-line main RSS, 300 ms after paint | 20 | 135.31 MiB | 151.27 MiB | Max observed 151.39 MiB ≤ 180 MiB |
| Process tree private bytes | 20 | 131.24 MiB | 147.04 MiB | — |

The service benchmark alternated the retained local `pair_perf.exe` and
the new Release in ABBA then BAAB order. The older executable has no verified
source commit. These results cannot establish a framework-specific speedup.
Initial comparison P95 was 2.97 ms at 10k lines and 2.03 ms at 100k lines
(80 observations each, excluding decode). For 160 single-sided edits at 100k
lines per executable, comparison median changed from 5.307 to 5.034 ms and
P95 from 6.975 to 7.935 ms (+13.8%). The 20% improvement target was missed.
The full-content folder benchmark used temporary nested fixtures on C: and
verified the files afterwards. Eleven repeat scans had median/P95 415/508 ms
at 10k and 4217/4925 ms at 100k. Cache state was uncontrolled.

The CI workflow checks the backend on Windows pushes and pull requests.
Manual CI runs also measure desktop budgets with the visual QA build.
The native-only check requires two complete rounds. The default paired
validator still requires historical Tauri and native results.

```powershell
$d = ".tmp/perf-" + [guid]::NewGuid().ToString("N")
node scripts/qa/text-fixtures.mjs "$d/fixtures"
cargo run --locked --release -p ccmp-service --example pair_perf -- "$d/fixtures" "$d/backend.json"
python scripts/qa/backend-budget.py "$d/backend.json"
cargo build --locked --release -p ccmp-fs --example scan_perf
python scripts/qa/folder-scan-perf.py --binary target/release/examples/scan_perf.exe --output "$d/folder.json" --stages
cargo build --locked --release --manifest-path apps/desktop/Cargo.toml --features windows-qa --bin Compare
$exe = "apps/desktop/target/release/Compare.exe"
python scripts/qa/paired-background.py --native $exe --fixtures "$d/fixtures" --output "$d/launch"
python scripts/qa/paired-background.py --native $exe --fixtures "$d/fixtures" --output "$d/interactions" --interactions
python scripts/qa/paired-budget.py --native-only $d
cargo build --locked --release --manifest-path apps/desktop/Cargo.toml --bin Compare
```

## Historical paired check

To verify the measured desktop gates from saved Windows samples, run
`python scripts/qa/paired-budget.py .tmp/paired-home-dec8`. The command
recalculates the statistics, checks paired trial order and edit versions, and
returns a failing exit code for incomplete evidence or a missed desktop budget.
On the December 8 samples it passed the four latency limits, the peak RSS limit,
the 5% relative regression limit and the required 20% improvement. The report
identifies the tested binaries. System cold startup, directory scans, backend
timings and functional checks have separate acceptance records.
[Desktop budget result](../.tmp/paired-home-dec8/desktop-budget.json)

## Windows desktop after the home input fix, December 8

Two rounds reversed application order on the same Windows x64 machine at 960×600 and 100% scale. Each QA Release executable supplied 20 observations per startup and open scenario, 40 edits and 140 synchronized scrolls. The OS cache stayed warm. The sample validator checked edit versions, paired trial order, and fixture and user settings integrity. [Launch samples and binary hashes](../.tmp/paired-home-dec8/launch/summary.json) · [Raw launch samples](../.tmp/paired-home-dec8/launch/samples.jsonl) · [Raw interaction samples](../.tmp/paired-home-dec8/interactions/samples.jsonl)

| Metric | Tauri median / P95 | GPUI median / P95 |
|---|---:|---:|
| Fresh profile startup, ms | 905.15 / 976.31 | 485.64 / 503.73 |
| Reused profile startup, ms | 897.06 / 1051.36 | 494.52 / 533.87 |
| Open 10 MiB against an empty file, ms | 579.03 / 618.27 | 186.38 / 206.42 |
| Open 100k-line pair, ms | 637.87 / 700.26 | 237.53 / 268.67 |
| Edit to matching frame, ms | 138.75 / 164.90 | 98.06 / 111.88 |
| Scroll synchronization handler, ms | 0.1000 / 0.2000 | 0.0041 / 0.0084 |
| Scroll to matching frame, ms | 22.75 / 66.00 | 6.85 / 8.84 |
| Main process RSS at 100k lines, MiB | 57.07 / 57.32 | 130.51 / 130.97 |
| Process tree Private Bytes at 100k lines, MiB | 333.57 / 338.61 | 140.13 / 140.95 |

Native main-process RSS peaked at 131.05 MiB. System cold startup still requires a separate run after reboot. [Verified desktop budget](../.tmp/paired-home-dec8/desktop-budget.json)

### Recording a Windows system cold start

Before the first planned reboot, prepare one shared measurement directory using
the two QA Release executables that emit the `home-ready` receipt. From the
repository root on Windows, for example:

```powershell
python scripts/qa/windows-cold-start.py prepare .tmp/os-cold-start target/release/codecomparison.exe .tmp/native-drive-ipc-qa.exe
```

After an authorized reboot, run one arm before opening either desktop app.
Use the same directory for both arms and alternate arms on successive boots:

```powershell
python scripts/qa/windows-cold-start.py measure .tmp/os-cold-start native
```

Use `tauri` for the other arm. The script reads the current boot time from
`Win32_OperatingSystem.LastBootUpTime` and reserves that boot before launching the process. Each
receipt records the boot, binary SHA-256, and process-to-home time for the
960×600 interactive window. A failed launch also consumes the boot. Hashing
the executable on the measured boot takes place after the timing window.
The script does not initiate a reboot. These receipts measure first application
launch after boot; Windows may prefetch data during boot. No system cold-start
sample has been collected for the current comparison. The December 9
[prepared measurement directory](../.tmp/os-cold-start-dec9/plan.json) records
the current machine's boot time and both QA binaries used for the warm A/B run.
Use `.tmp/os-cold-start-dec9` as the measurement root for this run.
Run `python scripts/qa/windows-cold-start.py summary .tmp/os-cold-start-dec9`
to report the count, median and P95 for each executable. Boots claimed without a
completed receipt are listed separately. A build with zero samples has no latency estimate.

## Windows editing and scrolling after the format menu changes, December 8

Both Release QA builds ran on the same background desktop with a 960×600 window at 100% scale. Two rounds reversed application order. Each application completed 40 edits and 140 synchronized scrolls on the 100,000-line pair. The runner checked difference versions and scroll positions, and verified the fixture and settings bytes after the run. [Raw samples](../.tmp/paired-format-dec8/interactions/samples.jsonl) · [Build hashes and timing summary](../.tmp/paired-format-dec8/interactions/summary.json) · [Source hashes](../.tmp/paired-format-dec8/source-hashes.json)

| Metric | Tauri median / P95 | GPUI median / P95 |
|---|---:|---:|
| Fresh profile startup, ms | 932.86 / 1088.25 | 513.41 / 599.79 |
| Reused profile startup, ms | 931.54 / 1107.69 | 517.04 / 554.02 |
| Open 10 MiB against an empty file, ms | 586.94 / 612.04 | 190.04 / 223.49 |
| Open 100k-line pair, ms | 654.74 / 691.80 | 249.95 / 271.05 |
| 100k-line main process RSS, MiB | 57.01 / 57.30 | 130.37 / 130.72 |
| 100k-line process tree Private Bytes, MiB | 333.99 / 338.61 | 139.59 / 141.00 |
| Edit to matching frame, ms | 133.65 / 148.80 | 96.73 / 106.38 |
| Scroll synchronization handler, ms | 0.1000 / 0.2000 | 0.0033 / 0.0082 |
| Scroll to matching frame, ms | 20.80 / 66.20 | 6.92 / 8.93 |

Initial shared-service comparison P95 was 2.97 ms at 10,000 lines and 1.81 ms at 100,000 lines. [Backend samples](../.tmp/paired-format-dec8/backend.json)

Startup, open and memory each have 20 samples per application from the same executables and input hashes as the interaction run. GPUI main-process RSS peaked at 131.05 MiB. The measured desktop budgets passed. Windows retained its OS cache throughout both rounds. System cold startup still requires a reboot. These binaries predate the saved-comparison INI delimiter change. [Raw startup samples](../.tmp/paired-format-dec8/launch/samples.jsonl) · [Startup and memory summary](../.tmp/paired-format-dec8/launch/summary.json) · [Verified budgets](../.tmp/paired-format-dec8/desktop-budget.json)

## Matched startup and interaction runs, December 7

The two Release QA executables were kept at fixed paths for both runs. The startup and interaction reports agree on both executable SHA-256 hashes and all four fixture hashes. The two rounds used opposite application order, with 960×600 windows, 100% scale and the same display settings. Each application supplied 20 samples per opening scenario, 40 single-sided edits and 140 synchronized scrolls. All edits reached the expected document versions. All scroll samples met the row alignment tolerance. The runner verified that the regular settings and source fixtures retained their original bytes. [Startup samples](../.tmp/paired-parity-windows/launch/samples.jsonl) · [Startup and memory summary](../.tmp/paired-parity-windows/launch/summary.json) · [Interaction samples](../.tmp/paired-parity-windows/interactions/samples.jsonl) · [Interaction summary](../.tmp/paired-parity-windows/interactions/summary.json)

| Metric | Tauri median / P95 | GPUI median / P95 |
|---|---:|---:|
| Fresh profile startup, ms | 1008.01 / 1215.56 | 597.72 / 868.55 |
| Reused profile startup, ms | 910.55 / 1275.45 | 600.30 / 902.15 |
| Open 10 MiB against an empty file, ms | 625.90 / 711.53 | 203.74 / 277.94 |
| Open 100k-line pair, ms | 668.39 / 863.41 | 251.57 / 367.71 |
| Edit to matching frame, ms | 143.70 / 166.50 | 103.30 / 112.67 |
| Scroll synchronization handler, ms | 0.1000 / 0.2000 | 0.0057 / 0.0093 |
| Scroll to matching frame, ms | 20.80 / 81.30 | 7.10 / 9.09 |
| 100k-line main process RSS, MiB | 57.05 / 57.35 | 130.80 / 154.13 |
| 100k-line process tree Private Bytes, MiB | 334.24 / 336.25 | 140.69 / 163.87 |

GPUI met the measured absolute budgets. Maximum sampled native main-process RSS was 154.20 MiB. P95 improved by 29.27% for reused-profile startup, 32.33% for edits and 51.26% for process tree Private Bytes. Initial backend comparison P95 was 3.00 ms for 10,000 lines and 1.92 ms for 100,000 lines. The OS file cache stayed enabled. System cold startup remains unverified. [Backend samples](../.tmp/paired-parity-windows/backend.json)

## Windows desktop A/B after the folder selection fix, December 7

Two Windows x64 Release builds ran on the same non-input desktop at 960×600 and 100% scale. Two rounds reversed application order. Each application contributed 20 observations per case. Every session exited normally, and the runner verified fixture contents and regular user settings. [Raw desktop samples](../.tmp/ab-current-directory-fix-launch/samples.jsonl) · [Build hashes and measurement settings](../.tmp/ab-current-directory-fix-launch/summary.json)

| Metric | Tauri median / P95 | GPUI median / P95 |
|---|---:|---:|
| Fresh profile startup, ms | 895.76 / 1091.09 | 535.74 / 601.72 |
| Reused profile startup, ms | 867.07 / 1084.74 | 583.03 / 672.97 |
| Open 10 MiB against an empty file, ms | 575.99 / 617.37 | 189.32 / 219.14 |
| Open 100k-line pair, ms | 642.06 / 695.23 | 234.73 / 253.97 |
| 100k-line main process RSS, MiB | 57.14 / 57.42 | 130.57 / 131.75 |
| 100k-line process tree Private Bytes, MiB | 333.68 / 335.53 | 139.57 / 141.83 |

GPUI met the reused-profile startup and 10 MiB open budgets. Maximum sampled GPUI main-process RSS was 147.15 MiB. The separate shared-service run measured initial comparison P95 at 2.89 ms for 10,000 lines and 1.41 ms for 100,000 lines. The fixed inputs differ in size and content, and both comparisons fit their respective budgets. [Backend samples](../.tmp/ab-current-directory-fix-launch/backend.json)

The operating system retained its file cache. This first run measured startup and opening. The matched run above subsequently measured all desktop scenarios using one fixed pair of executables.

## Full-content directory scans, December 7

Windows x64 Release compared two newly created F: directories, with 200 files per subdirectory and one same-length content change per 200 file pairs. Each size ran 12 times with root previews enabled. The median and nearest-rank P95 use the 11 repeats after the first scan. Windows retained its filesystem cache. Each scan checked the total row count and changed-file count. The runner verified both trees byte for byte after measurement and removed its temporary directory. [Raw samples and binary hash](../.tmp/folder-scan-content-1207/scan.json)

| File pairs | Differences | First scan | Repeat median | Repeat P95 | First confirmed root entry P95 |
|---:|---:|---:|---:|---:|---:|
| 10,000 | 50 | 411 ms | 417 ms | 444 ms | 34.5 ms |
| 100,000 | 500 | 3,423 ms | 3,088 ms | 3,228 ms | 57.3 ms |

The scanner's content-comparison stage accounted for a median 2.83 s in the larger case. Preview timing ends at the Rust callback. Cold-cache scanning and window presentation require separate measurements.

## Windows Release backend and GPUI workspace, December 6

The shared document service ran 20 initial comparisons and 40 alternating single-sided edits per fixture size with the OS file cache retained. Each iteration checked the resulting difference blocks. Times below cover comparison only. The raw report also includes decoding, registration and total backend time. [Backend samples](../.tmp/desktop-parity-1206-backend.json)

| Backend operation | Median (ms) | P95 (ms) | Initial comparison budget (ms) |
| --- | ---: | ---: | ---: |
| Initial comparison, 10,000 lines | 1.82 | 1.99 | 50 |
| Initial comparison, 100,000 lines | 0.66 | 0.99 | 350 |
| Recompute after an edit, 10,000 lines | 1.89 | 2.27 | — |
| Recompute after an edit, 100,000 lines | 3.15 | 3.69 | — |

The GPUI workspace test used a 960×600 viewport with 100,000 lines on the left and 100,096 on the right. Each mode ran 20 edits and 70 scrolls per round. The second round reversed the mode order. The test checked the drawn revision and both files' contents. It advanced the 80 ms debounce on a virtual clock. Physical presentation and wall-clock debounce time require the separate desktop measurement. [Workspace samples](../.tmp/desktop-parity-1206-workspace.json)

| Round and view | Edit to test draw median / P95 (ms) | Scroll handler median / P95 (ms) |
| --- | ---: | ---: |
| 1, mapped | 18.12 / 22.56 | 0.0100 / 0.0203 |
| 1, aligned | 16.58 / 20.40 | 0.0065 / 0.0146 |
| 2, aligned | 16.96 / 19.62 | 0.0061 / 0.0121 |
| 2, mapped | 17.26 / 22.86 | 0.0097 / 0.0177 |

## Matched Windows desktop A/B, December 5

Tauri and GPUI QA Release executables were rebuilt from the history-recovery working tree. The runner used a non-input Windows desktop, 960×600 viewport, 100% scale and Consolas 13. The application order reversed between rounds. Each app contributed 20 samples per launch/open case, 40 edits and 140 scrolls. Input transactions used the real 80 ms debounce and ended at the frame matching the expected document versions. Both runs verified fixture and regular profile hashes. The executable hashes matched across runs. [Launch and memory samples](../.tmp/desktop-ab-dec5-launch/samples.jsonl) · [Interaction samples](../.tmp/desktop-ab-dec5-interactions/samples.jsonl)

| Metric | Tauri median / P95 | GPUI median / P95 |
| --- | ---: | ---: |
| Fresh profile startup, ms | 870.43 / 1135.03 | 473.22 / 701.35 |
| Reused profile startup, ms | 847.49 / 1018.45 | 489.65 / 551.58 |
| Open 10 MiB against empty, ms | 575.49 / 612.73 | 174.51 / 207.34 |
| Open 100k-line pair, ms | 634.06 / 700.41 | 235.76 / 271.05 |
| Edit to matching frame, ms | 142.40 / 151.90 | 97.13 / 104.42 |
| Scroll synchronization handler, ms | 0.1000 / 0.2000 | 0.0032 / 0.0081 |
| Scroll to matching frame, ms | 22.85 / 60.80 | 6.81 / 8.84 |
| 100k-line main process RSS, MiB | 56.97 / 57.13 | 130.30 / 130.57 |
| 100k-line process tree Private Bytes, MiB | 332.59 / 335.00 | 139.74 / 140.94 |

The P95 reductions for reused-profile startup, edit and tree Private Bytes were 45.84%, 31.26% and 57.93%. Maximum observed native main process RSS was 146.93 MiB. The OS retained its file cache, so cold OS startup remains unverified. [Launch summary and binaries' hashes](../.tmp/desktop-ab-dec5-launch/summary.json) · [Interaction summary](../.tmp/desktop-ab-dec5-interactions/summary.json)

## Windows native text comparison, December 5

The parser-budget candidate used the existing 100,000-line fixture in a 960×600 GPUI test window. The right input included a 96-line insertion. Each mode ran twice in reverse order across rounds, with 20 single-sided edits and 70 scroll events per round. The test checked that the rendered comparison matched the edited document version and that the source files retained their original bytes. The 80 ms debounce used the test executor's virtual clock. These samples cover input dispatch through test drawing and exclude physical keyboard, real timer delay and presentation. [Raw workspace samples](../.tmp/parser-budget-workspace-perf.json)

| Mode and round | Input to test draw median / P95 (ms) | Scroll handler P95 (ms) |
| --- | ---: | ---: |
| Mapped, first | 12.670 / 13.867 | 0.003 |
| Aligned, first | 13.128 / 13.915 | 0.003 |
| Aligned, second | 13.182 / 14.579 | 0.003 |
| Mapped, second | 12.103 / 12.597 | 0.002 |

The shared service also ran 20 opens per scenario and 40 edits per document size. Registering and comparing the 10,000-line and 100,000-line pairs took 4.451 and 16.795 ms P95 respectively. Applying a single-sided edit and recalculating took 2.255 and 3.510 ms P95. Registering and comparing one 10 MiB file against empty took 33.830 ms P95. These service timings cover file I/O for opens and omit UI, IPC and debounce. [Raw backend samples](../.tmp/parser-budget-backend-perf.json)

## Windows desktop A/B, filtered-index candidate

QA Release builds from the same working tree ran in alternating order on a non-input Win32 desktop. Each app contributed 20 samples per launch/open case, 40 edits and 140 scrolls at 960×600, 100% scale. The runner verified the sample bytes and regular settings after both rounds. Windows retained its file cache.

The launch and interaction reports record matching executable hashes for each arm. The timed Tauri QA executable was 17,635,328 bytes and the timed GPUI QA executable was 49,459,200 bytes. The separately packaged [GPUI portable executable](../.tmp/qa-native-parity/f-filtered-index/windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe) was 49,330,688 bytes (SHA-256 `e5d8cb53fe0e28bb20e52a2e547533d306848d5656ef290071052e364209c57a`). These are standalone file lengths. [Launch samples](../.tmp/qa-native-parity/f-filtered-index/desktop-ab/embedded-launch/samples.jsonl) · [Interaction samples](../.tmp/qa-native-parity/f-filtered-index/desktop-ab/embedded-interactions/samples.jsonl)

| Measurement | Tauri median / P95 | GPUI median / P95 |
| --- | ---: | ---: |
| Fresh profile, ms | 840.68 / 945.59 | 412.01 / 504.41 |
| Reused profile, ms | 821.60 / 938.13 | 409.01 / 517.30 |
| Open 10 MiB against empty, ms | 549.92 / 594.94 | 160.39 / 175.83 |
| Open 100k-line pair, ms | 594.04 / 624.08 | 220.46 / 238.40 |
| Edit to matching frame, ms | 128.25 / 138.60 | 97.35 / 109.15 |
| Scroll handler, ms | 0.100 / 0.200 | 0.0047 / 0.0095 |
| Scroll to matching frame, ms | 20.80 / 50.70 | 6.94 / 9.66 |
| Main process RSS, MiB | 57.02 / 57.16 | 130.24 / 155.41 |
| Process tree Private Bytes, MiB | 338.42 / 343.21 | 139.56 / 164.96 |

The native build met the warm-start, open, edit, scroll-handler and RSS budgets. Cold OS startup and cold-volume scans need separate measurements. An initial Tauri build lacked the embedded-frontend feature and timed out before readiness. All reported samples use the corrected build. [Launch and memory report](../.tmp/qa-native-parity/f-filtered-index/desktop-ab/embedded-launch/summary.json) · [Interaction report](../.tmp/qa-native-parity/f-filtered-index/desktop-ab/embedded-interactions/summary.json)

## Windows filtered flat directory pages, December 2

With 100,000 files on the left and an empty right directory, a Release benchmark requested 40 pages per implementation from one completed scan using the Added filter. Each request checked the total, page length and first filename. The order of the two implementations alternated. Times cover construction of the 256-row service response.

| Method | Median (ms) | P95 (ms) | First request (ms) |
| --- | ---: | ---: | ---: |
| Traverse all rows for every request | 0.165 | 0.176 | 0.171 |
| Reuse matching row IDs for the current filter | 0.033 | 0.040 | 0.383 |

The first indexed request includes building the index. Reproduce with `cargo test --release --locked -p ccmp-service --features folders --lib benchmark_filtered_service_pages_100k -- --ignored --nocapture`. [Raw samples](../.tmp/qa-native-parity/f-folder-concurrent/paging.log)

## Windows shared text service, December 2

Two Windows x64 Release runs used the same fixed fixtures and ordinary filesystem caching. Figures are milliseconds, reported as median / nearest-rank P95 across the pooled raw observations. Backend total includes file preparation or the single-sided edit and the comparison. Desktop debounce, IPC, layout and paint have separate timing boundaries.

| Operation | Samples | Comparison only | Backend total |
| --- | ---: | ---: | ---: |
| Open 10,000-line pair | 40 | 1.70 / 2.05 | 3.53 / 4.55 |
| Open 100,000-line pair | 40 | 0.60 / 1.06 | 15.09 / 17.13 |
| Open 10 MiB against empty | 40 | 2.81 / 4.76 | 33.06 / 38.58 |
| Open two differing 10 MiB files | 40 | 1.57 / 2.02 | 53.22 / 57.47 |
| Edit 10,000-line pair | 80 | 1.97 / 2.34 | 1.97 / 2.38 |
| Edit 100,000-line pair | 80 | 2.73 / 3.78 | 2.74 / 3.79 |

Both initial comparison P95 budgets passed (50 ms and 350 ms). The desktop edit-to-visible threshold still requires a measurement through a matching frame. [Raw samples, round 1](../.tmp/qa-native-parity/f-path-decoding/pair-round-1.json) · [Raw samples, round 2](../.tmp/qa-native-parity/f-path-decoding/pair-round-2.json)

## Windows binary comparison with unequal lengths, 2026-12-02

The shared service indexed a 1,025-byte file against a 64 MiB + 1 byte file with an identical prefix. Each Windows x64 Release build ran 20 iterations. Timing starts after allocating both input buffers and ends when the row index, navigation index and differing-byte count are ready. The input files are already in memory.

| Index construction | Median (ms) | Nearest-rank P95 (ms) |
| --- | ---: | ---: |
| Compare rows through the longer file | 104.499 | 110.388 |
| Mark the one-sided suffix directly | 0.070 | 0.177 |

Reproduce with `cargo test --locked --release -p ccmp-service --lib benchmark_binary_tail_index -- --ignored --nocapture`. Each sample checks the differing-byte count. Separate regression cases reverse the longer side and exercise empty inputs, partial rows and navigation across index boundaries. [Baseline samples](../.tmp/qa-native-parity/f-hex-tail/before.log) · [Updated samples](../.tmp/qa-native-parity/f-hex-tail/after.log)

## Windows native directory comparison, 2026-12-01

The current GPUI test executable opened real nested folders on F: using the production directory loader on a worker thread. Each side contained 200 files per subdirectory, with one changed file per subdirectory. The harness measured from load dispatch through each offscreen workbench frame, checked the counts and completed row states, and repeated each size six times. Values are median / nearest-rank P95 in milliseconds. With six observations the reported P95 is the largest sample.

| Files per side | First root listing drawn | First confirmed difference drawn | Complete scan returned | Complete listing drawn |
| ---: | ---: | ---: | ---: | ---: |
| 10,000 | 7.30 / 12.07 | 40.07 / 46.70 | 458.19 / 538.67 | 472.36 / 556.52 |
| 100,000 | 10.58 / 13.03 | 40.02 / 44.18 | 3641.70 / 3946.37 | 3657.44 / 3962.61 |

The 10,000-file warm scan and 100,000-file scan met their respective 1.5 s and 8 s budgets under normal Windows caching. The initial listing contained 50 or 256 root directory rows, respectively. At that point comparison was still running. The runner verified the contents of all 220,000 temporary files after measurement and removed the generated fixtures. Physical display latency and controlled cold-volume scans remain unmeasured by this run. [Raw stage timings](../.tmp/qa-native-parity/f-current-folder-timing/native-folder.log) · [Sample summary and fixture verification](../.tmp/qa-native-parity/f-current-folder-timing/summary.json) · [Separate in-memory flat pagination benchmark](../.tmp/qa-native-parity/f-current-folder-timing/flat-paging.log)

## Windows desktop comparison, 2026-12-01

The December 2 export-limit candidate was checked against the 618 paths in this run's build manifest. 574 matched byte for byte, 19 had different SHA-256 digests, and 25 generated frontend assets were absent under their old names. Changes include the native startup and instance code, Tauri startup, and shared file I/O. The figures below describe the December 1 builds. The December 2 shared-service measurements above have their own timing boundaries. [Manifest comparison](../.tmp/qa-native-parity/f-export-limit/desktop-ab-input-audit.json)

Both x64 QA Release executables were rebuilt from the current workspace. Two rounds reversed application order on a non-input Win32 desktop at 960×600, 100% scale, with Consolas 13 and aligned panes. Each application contributed 20 observations per launch/open case, 40 edits and 140 synchronized scrolls. The runner checked document identity, difference counts, edit versions, scroll positions, fixture bytes and regular user settings. Figures are median / nearest-rank P95. [Build input hashes](../.tmp/qa-native-parity/f-current-desktop-ab/source-files.json) · [Runner](../scripts/qa/paired-background.py)

| Measurement | Tauri | GPUI |
| --- | ---: | ---: |
| Fresh-profile startup, ms | 839.14 / 1098.27 | 500.00 / 644.04 |
| Reused-profile startup, ms | 811.65 / 1046.81 | 504.02 / 640.02 |
| Open 10 MiB against an empty file, ms | 564.72 / 619.56 | 175.03 / 220.66 |
| Open 100,000-line pair, ms | 607.88 / 675.13 | 222.33 / 267.11 |
| Edit to matching comparison frame, ms | 143.20 / 173.70 | 99.39 / 107.90 |
| Scroll synchronization handler, ms | 0.1000 / 0.1000 | 0.0055 / 0.0092 |
| Scroll to matching viewports, ms | 20.80 / 69.00 | 7.16 / 10.97 |
| Main process RSS, MiB | 56.85 / 57.09 | 130.34 / 130.98 |
| Process tree Private Bytes, MiB | 335.00 / 344.45 | 139.61 / 140.63 |

GPUI met the measured opening, warm startup, edit, scrolling and memory budgets. P95 improved by 38.9% for warm startup, 37.9% for editing and 59.2% for process tree Private Bytes. Windows retained its filesystem cache across trials. Controlled OS-cold startup awaits a reboot window. A separate [foreground acceptance run](native-parity.md#2026-12-05-前台实机验收) verified physical 150% scaling, Explorer drag-and-drop and system Pinyin input. [Launch samples](../.tmp/qa-native-parity/f-current-desktop-ab/launch/samples.jsonl) · [Launch summary and binary hashes](../.tmp/qa-native-parity/f-current-desktop-ab/launch/summary.json) · [Interaction samples](../.tmp/qa-native-parity/f-current-desktop-ab/interactions/samples.jsonl) · [Interaction summary](../.tmp/qa-native-parity/f-current-desktop-ab/interactions/summary.json)

## Current Windows shared comparison service

The Windows x64 Release of `pair_perf` ran twice on the deterministic text fixtures. Each opening creates a fresh document registry. Editing alternates inserting and removing a single byte in the left document. The driver verifies the position and kind of every expected replacement after stopping the clock. For the 100,000-line fixture this checks 1,030 replacements plus one when the edit is present. Both desktop applications use this service. These measurements cover the backend only, with ordinary filesystem caching. [Benchmark](../crates/ccmp-service/examples/pair_perf.rs) · [Fixture generator](../scripts/qa/text-fixtures.mjs)

| Operation | Samples | Comparison only, median / P95 (ms) | Including file preparation or edit, median / P95 (ms) |
| --- | ---: | ---: | ---: |
| Open 10,000-line pair | 40 | 2.26 / 2.71 | 4.83 / 5.92 |
| Open 100,000-line pair | 40 | 1.01 / 1.21 | 19.61 / 22.56 |
| Open 10 MiB against an empty file | 40 | 3.56 / 4.14 | 38.07 / 42.29 |
| Open two differing 10 MiB files | 40 | 1.64 / 2.16 | 58.28 / 61.14 |
| Edit 10,000-line pair | 80 | 2.48 / 2.94 | 2.48 / 2.95 |
| Edit 100,000-line pair | 80 | 2.86 / 3.80 | 2.86 / 3.80 |

Both initial-comparison P95 budgets (50 and 350 ms) passed. The clock excludes desktop IPC, the 80 ms debounce, layout and paint. Current desktop end-to-end and A/B gates remain unmeasured by this run. [Pooled statistics and hashes](../.tmp/qa-native-parity/f-current-backend/summary.json) · [Round one](../.tmp/qa-native-parity/f-current-backend/pair-round-1.json) · [Round two](../.tmp/qa-native-parity/f-current-backend/pair-round-2.json)

```powershell
node scripts/qa/text-fixtures.mjs .tmp/perf-current
cargo run --release --locked --offline --target x86_64-pc-windows-msvc -p ccmp-service --example pair_perf -- .tmp/perf-current .tmp/perf-current/round-1.json
cargo run --release --locked --offline --target x86_64-pc-windows-msvc -p ccmp-service --example pair_perf -- .tmp/perf-current .tmp/perf-current/round-2.json
```

## Matched Windows Release, December 1

Both QA executables came from the same source state. The receipt records 527 source and build asset hashes. The runner used a separate non-input Win32 desktop, a 960×600 viewport at scale 1 and Consolas 13 px with wrapping off. Two rounds used opposite application order and retained 20 launch and open samples per app, 40 edits and 140 scrolls. All 80 startup sessions exited normally. All four interaction jobs were reclaimed. The runner verified input and regular settings digests, and the audit recomputed the quantiles and rechecked the fixture and executable hashes. [Build inputs](../.tmp/qa-native-parity/f-merge-file-vc-parity/build-inputs.json) · [Audit](../.tmp/qa-native-parity/f-merge-file-vc-parity/performance-audit.json) · [Launch samples](../.tmp/qa-native-parity/f-merge-file-vc-parity/paired-launch/samples.jsonl) · [Interaction samples](../.tmp/qa-native-parity/f-merge-file-vc-parity/paired-interaction/samples.jsonl)

| Metric | Tauri median / P95 | GPUI median / P95 |
| --- | ---: | ---: |
| Startup with fresh profile, ms | 881.33 / 1,001.75 | 636.01 / 713.55 |
| Startup with reused profile, ms | 996.62 / 1,090.23 | 687.62 / 773.05 |
| Open 10 MiB in the running app, ms | 587.22 / 608.39 | 190.32 / 216.05 |
| Open 100,000 lines in the running app, ms | 686.26 / 717.30 | 284.54 / 298.24 |
| Edit to matching comparison frame, ms | 148.95 / 168.00 | 96.92 / 104.67 |
| Background comparison after editing, ms | 4 / 5 | 2 / 4 |
| Scroll synchronization handler, ms | 0.1000 / 0.2000 | 0.00475 / 0.00940 |
| Scroll to matching viewports, ms | 23.00 / 49.90 | 6.80 / 9.77 |
| 100,000-line main process RSS, MiB | 56.89 / 57.03 | 146.33 / 146.59 |
| 100,000-line process tree Private Bytes, MiB | 333.84 / 335.92 | 156.94 / 157.71 |

GPUI P95 was 29.09% lower for reused-profile startup, 64.49% lower for opening 10 MiB, 37.69% lower for edit to frame, and 53.05% lower for process tree Private Bytes. The highest observed GPUI main process RSS was 149.70 MiB. These warm-session results and the synchronization handler satisfy the corresponding prototype budgets. Windows retained its operating system cache. Controlled OS-cold startup and cold-volume scans remain pending. [Launch summary](../.tmp/qa-native-parity/f-merge-file-vc-parity/paired-launch/summary.json) · [Interaction summary](../.tmp/qa-native-parity/f-merge-file-vc-parity/paired-interaction/summary.json)

## Shared text backend recheck

The Windows x64 Release build used the existing fixed text fixtures and the normal Windows cache. Every fixture's SHA-256 matched before and after the run. The open workload measures decoding, document registration and the initial comparison. The edit workload starts at a prepared document version and measures one UTF-8 delta followed by comparison. Each open case retained 20 samples, and each edit case retained 40. Times are median / nearest-rank P95 in ms. [Raw samples](../.tmp/qa-native-parity/f-comparison-state-parity/pair-perf.json) · [Executable digest](../.tmp/qa-native-parity/f-comparison-state-parity/pair-perf-binary.json) · [Benchmark source](../crates/ccmp-service/examples/pair_perf.rs)

| Workload | Shared comparison | Total backend |
| --- | ---: | ---: |
| Open 10,000 lines | 1.67 / 1.93 | 3.84 / 4.47 |
| Open 100,000 lines | 0.65 / 0.87 | 15.94 / 16.78 |
| Open 10 MiB | 2.67 / 3.20 | 32.90 / 34.69 |
| Edit 10,000 lines | 1.87 / 2.75 | 1.87 / 2.75 |
| Edit 100,000 lines | 2.88 / 3.50 | 2.89 / 3.51 |

The initial comparisons are within the 50 ms and 350 ms backend budgets. The desktop launch, debounce, rendering and end-to-end edit timings have their own acceptance runs.

## Matched Windows Release after drop and preferences changes, November 30

The GPUI QA and portable executables were built from the same source inventory. The Tauri reference was reused after checking the executable digest and 87 Tauri and shared inputs. Both applications used the same files and 960×600 viewport at 100% scale with Consolas 13 px and wrapping off. Two rounds in opposite order included 20 trials per app for launch and open, 40 edits and 140 scrolls. All 80 launch sessions exited normally. The four interaction sessions were reclaimed, and the file and regular settings digests matched. Windows filesystem caching was retained. [Build inputs](../.tmp/qa-native-parity/f-drop-and-preferences/build-inputs.json) · [Launch samples](../.tmp/qa-native-parity/f-drop-and-preferences/paired-launch/samples.jsonl) · [Interaction samples](../.tmp/qa-native-parity/f-drop-and-preferences/paired-interaction/samples.jsonl)

| Metric | Tauri median / P95 | GPUI median / P95 |
| --- | ---: | ---: |
| Startup with fresh profile, ms | 818.89 / 985.13 | 518.29 / 580.40 |
| Startup with reused profile, ms | 835.78 / 979.92 | 526.47 / 566.40 |
| Open 10 MiB in the running app, ms | 579.80 / 623.99 | 181.10 / 205.74 |
| Open 100,000 lines in the running app, ms | 623.12 / 657.83 | 236.63 / 254.99 |
| Edit to matching comparison frame, ms | 133.35 / 151.90 | 97.56 / 104.68 |
| Background comparison after editing, ms | 4 / 6 | 3 / 3 |
| Scroll synchronization handler, ms | 0.1000 / 0.2000 | 0.0051 / 0.0098 |
| Scroll to matching viewports, ms | 20.80 / 58.80 | 6.82 / 9.53 |
| 100,000-line main process RSS, MiB | 57.04 / 57.24 | 130.12 / 130.55 |
| 100,000-line process tree Private Bytes, MiB | 336.08 / 342.26 | 139.91 / 140.65 |

GPUI P95 was 42.20% lower for reused-profile startup, 67.03% lower for opening 10 MiB, 31.09% lower for editing, and 58.90% lower for process tree Private Bytes. The maximum measured native main process RSS was 130.63 MiB. The previous GPUI run recorded 512.32 ms for reused-profile startup and 174.92 ms for opening 10 MiB. The runs took place at different times. Controlled comparison of those two GPUI snapshots, OS-cold startup and cold directory scanning remain pending. [Launch summary](../.tmp/qa-native-parity/f-drop-and-preferences/paired-launch/summary.json) · [Interaction summary](../.tmp/qa-native-parity/f-drop-and-preferences/paired-interaction/summary.json)

## Matched Windows Release retry after the IME fix, November 29

The November 29 GPUI QA build used the same worktree and optimization settings as the packaged IME fix. LLD runs ThinLTO in a separate process. The recorded Tauri QA executable was reused after checking its Tauri and shared source fingerprints against the worktree. Both applications used the same fixed files, 960×600 viewport, scale 1, and Consolas 13 px without wrapping. Each launch and open metric has 20 samples per application. Each application contributed 40 edits and 140 scrolls. All 80 launch sessions exited normally, all four interaction sessions were reclaimed, and the runner verified fixture and regular settings hashes. [GPUI QA build](../.tmp/qa-native-parity/f-ime-release-split/qa-build.log) · [Tauri source receipt](../.tmp/qa-native-parity/f-paired-interactions/source-inputs.json)

| Metric, median / nearest-rank P95 | Tauri | GPUI |
| --- | ---: | ---: |
| Startup with fresh profile, ms | 839.57 / 945.08 | 471.43 / 494.52 |
| Startup with reused profile, ms | 831.70 / 892.87 | 472.63 / 512.32 |
| Open 10 MiB in the running app, ms | 546.51 / 586.20 | 159.30 / 174.92 |
| Open 100,000 lines in the running app, ms | 582.24 / 619.15 | 219.91 / 238.37 |
| Edit to matching comparison frame, ms | 132.60 / 143.20 | 101.21 / 110.68 |
| Background comparison after the edit, ms | 4 / 5 | 3 / 4 |
| Scroll synchronization handler, ms | 0.10 / 0.20 | 0.0034 / 0.0063 |
| Scroll to matching viewports, ms | 20.80 / 52.90 | 6.97 / 8.98 |
| 100,000-line main process RSS, MiB | 57.03 / 57.30 | 129.91 / 130.18 |
| 100,000-line process tree Private Bytes, MiB | 339.91 / 342.96 | 139.62 / 140.30 |

GPUI P95 was 42.62% lower for reused-profile startup, 70.16% lower for opening 10 MiB, 22.71% lower for editing, and 59.09% lower for process tree Private Bytes. The maximum measured native main process RSS was 130.24 MiB. The files remained in the Windows filesystem cache. OS-cold startup and cold directory scans remain pending. [Launch summary](../.tmp/qa-native-parity/f-ime-release-split/paired-launch-retry/summary.json) · [Launch samples](../.tmp/qa-native-parity/f-ime-release-split/paired-launch-retry/samples.jsonl) · [Interaction summary](../.tmp/qa-native-parity/f-ime-release-split/paired-interaction-retry/summary.json) · [Interaction samples](../.tmp/qa-native-parity/f-ime-release-split/paired-interaction-retry/samples.jsonl)

The initial attempt ended early on the Tauri side. A launch timed out waiting for the home frame, and the first interaction trial exited with `0xe0000008`, Chromium's out-of-memory exception code. All statistics above use the completed retry. [Initial launch samples](../.tmp/qa-native-parity/f-ime-release-split/paired-launch/samples.jsonl) · [Initial interaction sample](../.tmp/qa-native-parity/f-ime-release-split/paired-interaction/samples.jsonl) · [Chromium exception code](https://chromium.googlesource.com/chromium/src/base/%2B/7e087cc63f97e7d3b8561d7f71cf9e6cef722584%5E%21/)

## Matched Windows Release edit and scroll timing, November 29

Both QA builds used the same working tree, fixed 100,000-line pair, 960×600 viewport, scale 1 and Consolas 13 px without wrapping. On the non-input Win32 desktop, each app inserted and removed one ASCII byte on the second left-hand line for 20 timed operations, then scrolled four rows at a time for 70 operations. The two rounds used opposite application order. Each app contributed 40 edit samples and 140 scroll samples. [Source hashes](../.tmp/qa-native-parity/f-paired-interactions/source-inputs.json) · [Tauri build](../.tmp/qa-native-parity/f-paired-interactions/tauri-build.log) · [GPUI build](../.tmp/qa-native-parity/f-paired-interactions/native-build.log)

The edit clock starts at the editor transaction, includes the real 80 ms diff debounce, and ends at the matching comparison frame. The test checks the two document versions, difference counts and the target row on each edit. The left version advances from 1 to 21 while the right stays at 1. Both editors return to their original text. The scroll handler time covers synchronization processing. The separate frame time ends after both panes advance four rows within 0.15 row of the target position. The launcher reclaims the disposable job and verifies the fixture and regular settings hashes. [Raw samples](../.tmp/qa-native-parity/f-paired-interactions/paired-20261129/samples.jsonl) · [Summary and executable hashes](../.tmp/qa-native-parity/f-paired-interactions/paired-20261129/summary.json)

| Metric, median / nearest-rank P95 (ms) | Tauri | GPUI |
| --- | ---: | ---: |
| Edit to matching comparison frame | 138.90 / 160.90 | 101.38 / 109.41 |
| Background comparison after the edit | 5 / 6 | 3 / 4 |
| Scroll synchronization handler | 0.10 / 0.20 | 0.00475 / 0.00990 |
| Scroll to matching viewports | 20.80 / 66.20 | 6.76 / 9.76 |

GPUI edit latency P95 was 32.00% lower and under 250 ms. Its synchronization handler P95 was under 4 ms. The scroll workload covers the fixed pair of equal-height replacements. The render checks use application frame callbacks and editor state on the Windows background desktop.

```powershell
$qa = '.tmp/qa-native-parity/f-paired-interactions'
python scripts/qa/paired-background.py `
  --tauri "$qa/CodeComparison-Tauri-0.1.0-x64-qa.exe" `
  --native "$qa/CodeComparison-Native-0.1.0-x64-qa.exe" `
  --fixtures '.tmp/qa-native-parity/native-cpu-perf-fixtures' `
  --output '.tmp/paired-interactions-rerun' --interactions
```

## Matched Windows Release startup, open, and memory, November 29

Tauri and GPUI were built from the same working tree on Windows 11 x64 build 26300 with Rust 1.99.1 MSVC. Each used its opt-in QA entry on a non-input desktop, with a 960×600 viewport, scale 1, Consolas 13 px, and no wrapping. Each trial launched the app to its home view with a fresh disposable profile and forwarded a 10 MiB file paired with an empty file. A second launch reused the profile and opened the fixed 100,000-line pair with 1,030 changed lines on each side. The runner alternated Tauri → GPUI in the first round and GPUI → Tauri in the second, with 10 trials per app per round. All 80 sessions confirmed normal exit. Fixture hashes and both regular settings files were verified after the run. [Source hashes](../.tmp/qa-native-parity/f-paired-window-run/source-inputs.json) · [Tauri build](../.tmp/qa-native-parity/f-paired-window-run/tauri-qa-cargo.log) · [GPUI build](../.tmp/qa-native-parity/f-paired-window-run/native-qa-cargo-final.log)

The startup boundary runs from launching the process to observing the ready home frame. The open boundary runs from launching the forwarding process to observing the matching comparison frame. Memory is sampled after the forwarding process exits and 300 ms of settling. Each table entry is median / nearest-rank P95 over 20 samples. [Raw samples](../.tmp/qa-native-parity/f-paired-window-run/paired-x64-20261129/samples.jsonl) · [Summary and executable hashes](../.tmp/qa-native-parity/f-paired-window-run/paired-x64-20261129/summary.json)

| Metric | Tauri | GPUI |
| --- | ---: | ---: |
| Startup with fresh profile, ms | 1,002.10 / 1,123.05 | 542.66 / 642.72 |
| Startup with reused profile, ms | 1,105.81 / 1,358.34 | 634.40 / 721.34 |
| Open 10 MiB in the running app, ms | 601.88 / 626.33 | 203.75 / 236.56 |
| Open 100,000 lines in the running app, ms | 683.27 / 730.27 | 278.68 / 329.65 |
| 100,000-line main process RSS, MiB | 56.98 / 57.20 | 131.49 / 147.23 |
| 100,000-line process tree Private Bytes, MiB | 333.16 / 335.21 | 141.04 / 157.26 |

GPUI reused-profile startup P95 was 46.90% lower, 10 MiB open P95 was 62.23% lower, and process tree Private Bytes P95 was 53.09% lower. The maximum GPUI main process RSS was 147.64 MiB. The reused-profile startup, 10 MiB open, and RSS observations meet their respective 1.5 s, 400 ms, and 180 MiB limits. The OS file cache remained warm throughout. OS-cold startup remains pending. [Paired edit and scroll](#matched-windows-release-edit-and-scroll-timing-november-29)

The raw data also records each app's displayed elapsed time. For an initial open, Tauri's timer includes file registration and comparison. GPUI's timer starts at comparison after registration. The two reported timers cover different operations.

Run the same workload with the recorded QA builds from a Windows terminal that can create a temporary desktop. The output directory must be new.

```powershell
$qa = '.tmp/qa-native-parity/f-paired-window-run'
python scripts/qa/paired-background.py `
  --tauri "$qa/CodeComparison-Tauri-0.1.0-x64-qa.exe" `
  --native "$qa/windows-x64/CodeComparison-Native-0.1.0-x64-qa.exe" `
  --fixtures '.tmp/qa-native-parity/native-cpu-perf-fixtures' `
  --output '.tmp/paired-windows-rerun' --trials 10
```

## Full GPUI workbench on the background desktop

The `windows-qa` build uses a disposable profile and a separate single-instance namespace. The runner waits for a frame with the current pair revision and laid-out editor panes. Equal-height replacements use the native presentation when the alignment plan needs no padding. The 10 MiB comparison has an empty right file and exercises projected display rows. The first run exposed an overly strict readiness condition for changes outside the viewport. The corrected runner passed all three cases with the original fixtures. [First run](../.tmp/qa-native-parity/f-native-background/run-first/native-background.json) · [Release QA receipt](../.tmp/qa-native-parity/f-native-background/qa-build.json) · [Raw results](../.tmp/qa-native-parity/f-native-background/run-verified/native-background.json)

The 100,000-line input hashes match the Tauri background run. All three native cases used a 960×600 viewport at scale 1, a 13 px font and no wrapping. The two 100,000-line cases each reported 1,030 replacements. The 10 MiB case reported 65,536 removed lines. Both handoff cases published results from the original window process and saved the comparison in the disposable recent list. Input and normal profile checksums matched before and after the run.

| Native case | Launcher to observed pair, ms | Main RSS, MiB | Tree Private Bytes, MiB |
| --- | ---: | ---: | ---: |
| 100,000 lines opened with process arguments, alignment enabled | 763.44 | 155.55 | 164.65 |
| 100,000 lines forwarded after home layout, alignment disabled | 245.73 | 155.07 | 164.82 |
| 10 MiB forwarded after home layout, projected rows | 185.44 | 153.20 | 163.74 |

Each row is one background observation. The launcher measurements include process creation and receipt polling. The Tauri sample has its own window geometry and measurement path. The paired latency and memory acceptance uses repeated runs at controlled dimensions with equivalent display options. [Native rerun commands](../apps/native-prototype/README.md#windows-后台工作区回归) · [Tauri pilot](#background-win32-desktop-pilot-november-28)

## Background Win32 desktop pilot, November 28

The launcher places the process in a Windows Job Object before it starts and assigns it to a temporary non-input Win32 desktop. A test window and its child process confirmed the desktop assignment. The launcher sampled the job members with `K32GetProcessMemoryInfo` and verified their exit after closing the job. Separate GPUI 0.3.12 and Wry 0.57.1 probes returned their frame markers in this environment. [Desktop and cleanup checks](../.tmp/qa-native-parity/f-current-paired-release/win32-desktop-probe.json) · [Frame probe results](../.tmp/qa-native-parity/f-current-paired-release/graphics-probes-result.json) · [Launcher source](../.tmp/qa-native-parity/f-current-paired-release/background_desktop.py)

The current Tauri Release opened the fixed 100,000-line pair in a fresh WebView2 profile. The page reported 1,030 changed lines per side and 20 ms in its comparison status. The sample was taken after both panes had layout and two animation frame callbacks completed. The main process working set was 56.60 MiB and the app's seven processes had 409.27 MiB of total Private Bytes. The controller ran outside the measured job. The report records the fixture and executable hashes and the checks on file bytes and process cleanup. [Application smoke sample](../.tmp/qa-native-parity/f-current-paired-release/tauri-background-smoke.json) · [Release builds](../.tmp/qa-native-parity/f-current-paired-release/release-inputs.json)

This pilot has one final resource sample from Tauri. The GPUI frame probe used a minimal window. A matched resource and latency comparison requires the full GPUI workbench, isolated settings and launch forwarding, and the prescribed repeated workload.

Rerun the probes from a Windows terminal with access to create a desktop. The Tauri smoke uses an available CodeComparison instance identity, the fixed fixtures in `.tmp/qa-native-parity/native-cpu-perf-fixtures`, Node and Python with psutil.

```powershell
$qa = '.tmp/qa-native-parity/f-current-paired-release'
python "$qa/probe_background.py"
python "$qa/run_graphics_probes.py"
python "$qa/run_tauri_smoke.py" (Get-Command node.exe).Source
```

## Comparing chunked editor snapshots, November 28

The native editor compares borrowed Rope chunks to recover the changed range after a whole-buffer input method event or a reload. It skips byte-equal slices even when the two snapshots have different chunk boundaries. When bytes match only part of a UTF-8 scalar, it moves the comparison boundary to complete characters. [Implementation and Unicode regression](../apps/native-prototype/src/delta.rs)

A Windows x64 Release probe compiled both versions of the adapter with the editor's pinned Rope version. It ran ABBA and BAAB phases with 80 measured samples per version and case. The large input is a 10 MiB LF-normalized buffer with ASCII, Chinese and emoji. Each timed call began with prepared snapshots or reloaded text and ended with the changed span or the edit containing that span. The runner checked every result. Values are median / nearest-rank P95 in milliseconds. [Raw samples](../.tmp/qa-native-parity/f-rope-edit-span/edge-ab.csv) · [Summary and source hashes](../.tmp/qa-native-parity/f-rope-edit-span/edge-ab-summary.json) · [Runner](../.tmp/qa-native-parity/f-rope-edit-span/bench/src/main.rs)

| Operation | Before | After |
| --- | ---: | ---: |
| Extract a middle edit from two snapshots | 82.54 / 93.08 | 0.41 / 0.79 |
| Extract an edit at the end | 92.66 / 104.35 | 0.37 / 0.50 |
| Confirm text equality after cancellation | 94.15 / 105.18 | 0.36 / 0.55 |
| Find a middle edit in reloaded text | 53.21 / 61.60 | 2.12 / 3.06 |
| Confirm unchanged reloaded text | 61.42 / 72.82 | 1.50 / 2.28 |

The 24-byte control had P95 of 1.4 µs before and 1.0 µs after. The probe measures this part of the editor adapter. The desktop input, reload and compare timings are separate acceptance checks.

Run the probe and the native adapter regression from an x64 Visual Studio Developer PowerShell in the repository root.

```powershell
cargo run --locked --offline --release --target x86_64-pc-windows-msvc --manifest-path .tmp/qa-native-parity/f-rope-edit-span/bench/Cargo.toml
cargo test --locked --offline --release --target x86_64-pc-windows-msvc --manifest-path apps/native-prototype/Cargo.toml --bin ccmp-native-preview delta::tests::
```

## Sparse replacements in the existing line index, November 27

Histogram comparisons can use the existing indexes for equal-length inputs with few replacements. The engine checks the bytes and ending tags of matching rows and verifies that changed rows have no match on the other side. Dense edits, possible matches at different positions and inconclusive hashes use the existing token-based comparison. The new path also applies inside filtered spans and sync points. [Implementation and coordinate tests](../crates/ccmp-core/src/lib.rs)

Two locked Windows x64 Release executables from immediately before and after the change ran on the same fixed files in ABBA and BAAB order. Each edit row has 160 samples per build. Each open row has 80. The edit timer covers one UTF-8 edit through the shared service's updated diff. Open timings include reading, decoding and registering the files. Values are median / nearest-rank P95 in milliseconds. [Input and executable hashes, totals and raw samples](../.tmp/qa-native-parity/f-sparse-replacement-diff-r2/ab-summary.json) · [Runner](../.tmp/qa-native-parity/f-sparse-replacement-diff-r2/run-ab.py)

| Operation | Before | After | P95 change |
| --- | ---: | ---: | ---: |
| Edit 10,000 lines | 1.99 / 2.80 | 1.94 / 2.78 | −0.9% |
| Edit 100,000 lines | 10.19 / 13.24 | 2.93 / 4.02 | −69.6% |
| Edit 100,000 lines with regex filters | 25.99 / 35.62 | 19.64 / 26.51 | −25.6% |
| Edit 100,000 lines with filters, a sync point and strict endings | 29.14 / 35.52 | 19.84 / 25.77 | −27.5% |
| Open 10,000 lines and compute initial diff | 4.15 / 5.47 | 4.37 / 5.31 | −3.0% |
| Open 100,000 lines and compute initial diff | 21.38 / 30.85 | 16.80 / 18.67 | −39.5% |
| Open 10 MiB against an empty file and compute initial diff | 31.74 / 35.51 | 33.98 / 39.29 | +10.6% |

In the separate-process stress runs, the 100,000-line edit P95 went from 151.33 to 179.74 ms with two moved rows, from 190.66 to 208.22 ms with a repeated line near the end, and from 19.97 to 15.96 ms with dense replacements. All three inputs use the token-based comparison path. [Stress samples and fixture hashes](../.tmp/qa-native-parity/f-sparse-replacement-diff-r2/fallback/summary.json) · [Stress fixture generator and runner](../.tmp/qa-native-parity/f-sparse-replacement-diff-r2/run-fallback.py)

A single-process Release probe alternated both engines on matching, already indexed documents. It compared every returned chunk type and range. All 192 measured pairs agreed across ordinary edits and the three stress cases. In that probe, the extra check before fallback cost 0.62 ms P95 on moved lines, 2.01 ms on the late repeat and 0.22 ms on dense replacements. The complete core comparison P95 changed from 172.72 to 167.05 ms, 171.34 to 163.04 ms and 17.20 to 16.10 ms respectively. [Paired core timings and exact chunk counts](../.tmp/qa-native-parity/f-sparse-replacement-diff-r2/core-probe.csv) · [Probe source](../.tmp/qa-native-parity/f-sparse-replacement-diff-r2/probe/src/main.rs)

The GPUI test platform used a 960×600 workspace and two files with 100,000 and 100,096 lines. This unequal-length control uses the general comparison path. Two cross-over runs retained 160 edits and 560 scrolls per version and display mode. The test clock advanced the 80 ms debounce. P95 from edit to test drawing was 25.80 → 25.94 ms for mapped scrolling and 26.01 → 29.77 ms for exact alignment. The latter remains an open measurement for desktop acceptance. [Pooled GPUI control](../.tmp/qa-native-parity/f-sparse-replacement-diff-r2/native-headless-combined.json) · [GPUI test runner](../scripts/qa/native-edit-ab.py)

Run the coordinate tests and reproduce the shared-service comparison from the repository root. The second command generates the deterministic inputs and the third uses the two saved Release benchmark executables.

```powershell
cargo test --locked --offline --release -p ccmp-core sparse_replacements
node scripts/qa/text-fixtures.mjs .tmp/sparse-diff-fixtures
python .tmp/qa-native-parity/f-sparse-replacement-diff-r2/run-ab.py .tmp/sparse-diff-fixtures .tmp/sparse-diff-repeat
```

## Incremental line indexes after edits, November 26

The shared document service keeps one previous text index. It verifies the matching bytes at the start and end of the updated text, reuses complete lines in those regions and hashes the intervening lines. Strict line-ending comparison attaches per-line tags to the same normalized text and line index. A metadata-only change invalidates the tags and retains the current text index. [Index implementation](../crates/ccmp-core/src/lib.rs) · [Document cache](../crates/ccmp-service/src/document.rs)

Windows x64 Release builds from immediately before and after the change ran the same fixture files on this host. The runner executes ABBA and BAAB orders and repeats both after warm-up. The ordinary 100,000-line edit row pools the same default options across the open/edit and filter-control runs, with 640 samples per build. Filtered edit rows use 320 samples and open rows use 160. Every edit checks the resulting change count. Values are median / nearest-rank P95 milliseconds. [First run and binary hashes](../.tmp/qa-native-parity/f-incremental-line-index/ab-summary.json) · [Repeat](../.tmp/qa-native-parity/f-incremental-line-index/repeat/ab-summary.json) · [Pooled phases](../.tmp/qa-native-parity/f-incremental-line-index/pooled.json) · [Runner](../.tmp/qa-native-parity/f-incremental-line-index/run-ab.py)

| Operation | Before | After | P95 change |
| --- | ---: | ---: | ---: |
| Edit 100,000 lines, default options | 11.43 / 16.40 | 10.09 / 14.20 | −13.4% |
| Edit 100,000 lines with text filters | 27.79 / 36.04 | 25.49 / 33.72 | −6.4% |
| Edit 100,000 lines with filters, a sync point and strict endings | 26.56 / 32.54 | 25.16 / 31.61 | −2.9% |
| Open 10,000 lines and compute initial diff | 4.17 / 4.94 | 4.18 / 5.28 | +6.7% |
| Open 100,000 lines and compute initial diff | 24.53 / 29.95 | 24.54 / 28.52 | −4.8% |
| Open 10 MiB and compute initial diff | 39.17 / 46.94 | 37.76 / 42.96 | −8.5% |

The first 100,000-line default edit run measured a 26.2% P95 reduction and its repeat measured a 2.5% increase. The pooled improvement leaves a repeatable 20% reduction unproven. Edit timing covers application of the UTF-8 delta through the new background diff. The open timings include file reading, decoding and registration. Desktop presentation and debounce have separate budgets.

## Copying a strict line-ending block, November 26

The Windows x64 probe linked the Release shared document service and used two 100,000-line documents with different text and separators. Each range retained 100 copy/undo samples after five warm-ups. Preparation builds a versioned edit and its separator receipt. Apply and undo cover the service's native UTF-8 edit path. JSON timing covers serialization of the receipt alone. The probe checked format and restored file bytes. [Probe](../.tmp/qa-native-parity/f-strict-block-copy/strict-block-perf.rs) · [Raw samples](../.tmp/qa-native-parity/f-strict-block-copy/strict-block-perf.csv) · [Summary](../.tmp/qa-native-parity/f-strict-block-copy/strict-block-perf.json)

| Copied rows | Prepare median / P95 (ms) | Apply median / P95 (ms) | Undo median / P95 (ms) |
| --- | ---: | ---: | ---: |
| 1 | 0.003 / 0.004 | 0.006 / 0.010 | 0.093 / 0.110 |
| 100,000 | 9.08 / 11.81 | 8.09 / 11.30 | 12.57 / 16.44 |

The 100,000-row receipt encoded to about 1.20 MB of JSON, with serialization at 7.13 ms median and 8.76 ms P95. Editor dispatch, IPC, rendering and the next diff have separate timing boundaries.

## Batched Windows directory enumeration, November 26

Windows enumeration now reads metadata in batches through an open directory handle. Each walk reuses a 64 KiB buffer. For a discovered child directory, the open leaves a final reparse point unresolved and the scanner checks that the handle identifies a regular directory. File content comparison keeps its original byte reads. File providers that reject the batch query use the standard enumeration path. [Scanner implementation](../crates/ccmp-fs/src/directory.rs) · [Windows query API](https://learn.microsoft.com/en-us/windows/desktop/api/winbase/nf-winbase-getfileinformationbyhandleex)

The listing-only Windows x64 probe tested `std::fs::read_dir`, `FindFirstFileExW` with a larger fetch, and a 64 KiB directory handle query. Names, attributes, sizes and modification timestamps gave matching digests in every run. A one-sided walk of the nested 100,000-file fixture took 106.42 / 138.32 ms, 95.57 / 107.15 ms and 81.42 / 102.26 ms, respectively, across eight samples per method. The F: counters recorded zero disk reads in these listing runs. [Listing driver and samples](../.tmp/qa-native-parity/f-folder-win32-enumeration/) · [Volume counters](../.tmp/qa-native-parity/f-folder-win32-enumeration/volume.jsonl)

The two Windows x64 Release scanners then ran full-content comparisons on the same F: fixtures using the canonical Windows path form. Windows identified the current fixture volume as NTFS on a ZHITAI PC005 NVMe SSD. The two rounds reversed the starting build and alternated three-scan batches. Each cell uses 24 retained samples per build after warm-up. Each scan checked its row and difference counts. The runner verified fixture bytes after each round. Timings are median / nearest-rank P95 in ms. [Current F: device](../.tmp/qa-native-parity/f-folder-win32-enumeration/storage-summary.json) · [Fixture volume](../.tmp/qa-native-parity/f-folder-win32-enumeration/fixture-volume.json) · [Raw samples and executable hashes](../.tmp/qa-native-parity/f-folder-win32-enumeration/ab-summary.json) · [Full-scan runner](../scripts/qa/folder-scan-perf.py)

| Files per side | Enumeration and opening previews, before → after | Full scan, before → after |
| --- | ---: | ---: |
| Nested, 10,000 | 34.32 / 37.76 → 31.82 / 36.34 | 376.5 / 419 → 370 / 461 |
| Nested, 100,000 | 320.35 / 395.08 → 299.25 / 322.81 | 2,925 / 4,007 → 2,842.5 / 3,775 |
| Flat, 10,000 | 28.67 / 34.48 → 27.13 / 29.90 | 1,311.5 / 1,467 → 1,265 / 1,385 |

The 100,000-file enumeration P95 fell 18.3%, with the first confirmed directory at 36.44 ms P95. The nested 10,000-file full-scan P95 increased by 42 ms during content I/O. Before the change, a separate first scan on the current F: volume took 5.579 s with Windows' existing cache state, including 5.339 s of comparison. The volume counted 52,103 reads across that run and its two repeats. The historical 306.187 s first scan used a USB device mapped to F: at the time. A controlled cold-disk comparison remains open. [First scan and repeats](../.tmp/qa-native-parity/f-folder-win32-enumeration/full-f.log) · [Volume and binary digest](../.tmp/qa-native-parity/f-folder-win32-enumeration/full-volume.json) · [A/B volume counters](../.tmp/qa-native-parity/f-folder-win32-enumeration/ab-volume.jsonl)

The candidate also ran on two newly created temporary folder pairs on the current F: NVMe volume. The 10,000-file pair took 389 ms on its first scan, followed by 352 and 343 ms. The 100,000-file pair took 2.919 s, followed by 4.569 and 3.925 s. Counts are per side. The first scan began after sample creation with normal Windows caching. The runner verified every file and removed its temporary fixtures. [Fresh fixture samples](../.tmp/qa-native-parity/f-folder-win32-enumeration/fresh-scan.json) · [Runner](../.tmp/qa-native-parity/f-folder-win32-enumeration/fresh_scan.py)

## Recording line endings for undo, November 26

The Windows x64 Release probe used a 100,000-record text fixture with alternating LF and CRLF separators. Each sample inserted or removed one separator near the middle. In the same build, recording the affected separators took a median of 2.1 µs and P95 of 2.7 µs. The direct edit path took 2.0 µs and 2.6 µs. Both paths retained 4,096 samples in interleaved order. The stopwatch covered applying the UTF-16 delta in the shared document service. JSON transfer, history replay, diff recomputation and the desktop window have separate timing boundaries. [Probe](../.tmp/qa-native-parity/f-web-mixed-ending-undo/ending-edit-perf.rs) · [Raw samples](../.tmp/qa-native-parity/f-web-mixed-ending-undo/ending-edit-perf.csv) · [Summary](../.tmp/qa-native-parity/f-web-mixed-ending-undo/ending-edit-perf.json)

## Reusing line indexes between sync points, November 26

Both builds compared the same 100,000-line input on Windows x64. The paired probe retained 120 comparisons per build and case. It alternated execution order within one process, reused the right-side index, and checked the type and ranges of every resulting block. It times the comparison after the left-side index is built. With filters, one sync point, and strict line endings, median / P95 were 31.02 / 43.21 ms before and 27.68 / 36.50 ms after. The unfiltered control was 9.02 / 12.31 ms before and 8.99 / 11.88 ms after. [Paired probe](../.tmp/qa-native-parity/f-borrowed-sync-segments/paired-diff.rs) · [Samples](../.tmp/qa-native-parity/f-borrowed-sync-segments/paired-diff.csv) · [Statistics](../.tmp/qa-native-parity/f-borrowed-sync-segments/paired-diff-summary.json)

The independent-process `pair_perf` runs retain 320 edits per build and case. They time the UTF-8 edit and the following comparison. The anchored P95 moved from 35.58 ms to 34.74 ms across both rounds. The unfiltered control moved from 13.45 ms to 17.63 ms, with nearly identical medians of 10.69 ms and 10.70 ms. The first and reverse rounds had different tail latencies. Window presentation and the debounce remain separate measurements. [Samples and per-round statistics](../.tmp/qa-native-parity/f-borrowed-sync-segments/) · [Combined statistics](../.tmp/qa-native-parity/f-borrowed-sync-segments/perf-combined.json)

## Strict line endings between sync points, November 26

The Windows x64 Release recheck used the same 100,000-line files and `pair_perf --text-filters` benchmark as the preceding filter-cache measurement. Each build ran eight times across two rounds with opposite starting orders, for 320 measured edits per case. The timings cover a single UTF-8 edit and the following shared comparison. The driver checked the change count after each edit. [Runner](../.tmp/qa-native-parity/f-sync-blank-eol/run-perf.py) · [Reverse order](../.tmp/qa-native-parity/f-sync-blank-eol/run-perf-reverse.py) · [Samples](../.tmp/qa-native-parity/f-sync-blank-eol/) · [Statistics and hashes](../.tmp/qa-native-parity/f-sync-blank-eol/perf-combined.json)

| Options | Before median / P95, ms | After median / P95, ms | P95 change |
| --- | ---: | ---: | ---: |
| Unfiltered | 17.13 / 22.33 | 17.15 / 23.29 | +4.29% |
| Two regex filters | 37.88 / 46.93 | 41.02 / 49.12 | +4.66% |
| Filters, a sync point, and strict line endings | 41.42 / 49.28 | 45.34 / 51.86 | +5.22% |

Window presentation and the debounce remain separate measurements.

## Recomputing a filtered 100,000-line comparison, November 26

Tauri and GPUI use the same Rust comparison service. A document's immutable line index now retains the last filter list, its compiled expressions, and the filtered index if any text changed. Editing one pane reuses the other pane's filtered index and compiled expressions. Sync-point ranges reuse the filtered text and follow the original line counts and ending tags.

The Windows x64 Release benchmark alternates inserting and removing one UTF-8 byte from the left pane. Both files have 100,000 lines. Four rounds run the builds in ABBA, BAAB, BAAB and ABBA order. Each build supplies 320 retained samples per case, and each sample checks the expected difference count. Timing covers the change to the document and the shared service comparison. Window rendering and the 80 ms debounce are outside this measurement. [Individual samples](../.tmp/qa-native-parity/f-filtered-diff-cache/) · [Totals and SHA-256](../.tmp/qa-native-parity/f-filtered-diff-cache/ab-summary-four-rounds.json)

| Options | Before median / P95, ms | After median / P95, ms | P95 change |
| --- | ---: | ---: | ---: |
| Unfiltered | 12.64 / 20.69 | 12.30 / 21.27 | +2.78% |
| Two regex filters | 51.37 / 68.90 | 31.97 / 40.81 | −40.77% |
| Filters, a sync point, and strict line endings | 58.48 / 75.22 | 33.26 / 45.34 | −39.72% |

To reproduce the sample set on the current build, generate the fixed files and run the benchmark from the repository root.

```powershell
node scripts/qa/text-fixtures.mjs .tmp/filter-fixtures
cargo run --locked --offline --release --target x86_64-pc-windows-msvc -p ccmp-service --example pair_perf -- --text-filters .tmp/filter-fixtures .tmp/filter-fixtures/report.json
```

## Opening text with CRLF and mixed line endings, November 26

The Windows x64 Release benchmark uses a fixed 65,536-line UTF-8 file and compares it against an empty file. Each input is decoded and encoded back to the original bytes. The builds use the same lockfile. Runs follow ABBA and BAAB order, keeping 80 samples per build and case. Decode measures a buffer already in memory. Open measures file reading, decoding, digest and document preparation through the first Rust diff. Desktop presentation is a separate measurement. [Combined results and SHA-256](../.tmp/qa-native-parity/f-newline-open/comparison.json) · [Samples and A/B runner](../.tmp/qa-native-parity/f-newline-open/)

All times are in milliseconds, shown as median / P95.

| Line endings | Decode before | Decode after | Open through first diff before | Open through first diff after |
| --- | ---: | ---: | ---: | ---: |
| LF | 2.72 / 5.26 | 2.94 / 3.95 | 32.04 / 44.04 | 32.07 / 40.51 |
| CRLF | 27.51 / 41.19 | 5.94 / 8.48 | 58.36 / 72.32 | 33.79 / 43.14 |
| Mixed LF, CRLF and CR | 27.09 / 30.88 | 5.49 / 11.11 | 55.38 / 68.96 | 37.01 / 47.82 |
| CR | 26.82 / 30.41 | 5.68 / 9.30 | 58.96 / 70.42 | 33.60 / 45.89 |
| Dense CRLF | 17.64 / 22.78 | 17.04 / 19.86 | — | — |
| Dense mixed with Chinese and emoji | 30.10 / 37.48 | 28.24 / 34.18 | — | — |

Open P95 fell 40.3% for CRLF, 30.6% for mixed line endings and 34.8% for CR. The shared decoder copies blocks between separators on ordinary text and keeps scalar processing for separator-heavy inputs. Dense cases measure decode only. Reproduce the input and collect a sample set from the repository root.

```powershell
node scripts/qa/text-fixtures.mjs .tmp/newline-fixtures
cargo run --locked --offline --release --target x86_64-pc-windows-msvc -p ccmp-service --example pair_perf -- --line-endings .tmp/newline-fixtures .tmp/newline-fixtures/report.json
```

## Size optimization of the native application crate, November 26

The baseline Windows x64 Release EXE and the size experiment use the same source, dependencies, ThinLTO settings, and feature set. The experiment applies `-C opt-level=s` to the final application crate. The bare EXE went from 50,355,200 bytes to 47,347,200 bytes, a reduction of 5.97%. The machine-code section accounts for 2,708,992 bytes of the reduction. Both executables return identical version and syntax-license output. [PE sections, checksums and command output verification](../.tmp/qa-native-parity/f-native-app-opt-s/exe-comparison.json)

The Windows headless test binaries used the same 16 code-generation units and disabled ThinLTO imports for the application crate in both arms. The comparison uses the fixed 100,000 and 100,096 line workload at 960 × 600. Two rounds use opposite starting binaries. Each result combines 160 edits or 560 scroll operations per build and display mode. The unit is milliseconds, shown as median / P95. The test clock advances the 80 ms debounce and the timing excludes real window presentation. [Merged samples and fixture hashes](../.tmp/qa-native-parity/f-native-app-opt-s/ab-combined.json) · [First round](../.tmp/qa-native-parity/f-native-app-opt-s/ab-round-1/summary.json) · [Reversed round](../.tmp/qa-native-parity/f-native-app-opt-s/ab-round-2/summary.json)

| Operation | `opt-level=3` | `opt-level=s` |
| --- | ---: | ---: |
| Mapped scrolling, edit to test drawing | 17.23 / 25.12 | 17.49 / 25.54 |
| Exact alignment, edit to test drawing | 18.27 / 26.46 | 20.05 / 27.89 |
| Mapped scrolling, drawing after scroll | 2.12 / 3.41 | 2.17 / 3.72 |
| Exact alignment, drawing after scroll | 2.64 / 4.04 | 2.81 / 4.33 |

The `s` experiment increased the P95 drawing time after scrolling by 9.1% in mapped mode and 7.1% with exact alignment. Scroll synchronization processing remained below 0.006 ms P95 in both modes. The drawing measurements cover a different boundary from the 4 ms scroll synchronization budget.

A separate test period compared `opt-level=2` with the same `opt-level=3` test executable. The bare Release EXE was 49,952,256 bytes, a reduction of 402,944 bytes or 0.80%. The P95 mapped drawing time increased in both run orders. [PE and command checks](../.tmp/qa-native-parity/f-native-app-opt-2/exe-comparison.json) · [Merged samples](../.tmp/qa-native-parity/f-native-app-opt-2/ab-combined.json) · [First round](../.tmp/qa-native-parity/f-native-app-opt-2/ab-round-1/summary.json) · [Reversed round](../.tmp/qa-native-parity/f-native-app-opt-2/ab-round-2/summary.json)

| Operation | `opt-level=3` | `opt-level=2` |
| --- | ---: | ---: |
| Mapped scrolling, edit to test drawing | 13.96 / 21.42 | 13.52 / 16.98 |
| Exact alignment, edit to test drawing | 14.35 / 18.78 | 14.19 / 18.99 |
| Mapped scrolling, drawing after scroll | 1.78 / 2.47 | 1.88 / 3.12 |
| Exact alignment, drawing after scroll | 2.02 / 3.15 | 2.11 / 3.24 |

The default build uses `opt-level=3`. The `2` experiment increased the P95 mapped drawing time after scrolling by 26.7%. Both experiments measured GPUI builds in the Windows headless platform. The live GPUI and Tauri comparison remains unmeasured.

To reproduce from the repository root, build and copy each bare EXE before building the next one. Substitute `3`, `2` or `s` in the commands. In the test builds, save the test executable reported by Cargo before repeating the command with the next level. Run the same fixture in both directions with [the headless A/B runner](../scripts/qa/native-edit-ab.py).

```powershell
cargo rustc --locked --offline --release --target x86_64-pc-windows-msvc --manifest-path apps/native-prototype/Cargo.toml --bin ccmp-native-preview -- -C opt-level=2
cargo rustc --locked --offline --release --target x86_64-pc-windows-msvc --manifest-path apps/native-prototype/Cargo.toml --tests --message-format=json-render-diagnostics -- -C opt-level=2 -C codegen-units=16 -C llvm-args=-import-instr-limit=0
```

## Initial preview decoding for long animations, November 25

The Windows x64 Release probe generated a 100-frame, 1280×720 GIF with alternating solid red and blue frames and 20 ms delays. The encoded file is 165,220 bytes. Both arms use the same shared decoder compiled with ThinLTO and `image` 0.25.10. The baseline uses the previous 80 million pixel budget. The candidate uses the new 8 Mi-pixel budget, then plays subsequent frames on demand. The timer begins after reading the GIF and its metadata and ends when the initial frame is available. The probe checks that both paths identify the preview as exceeding the eager cache budget and return the expected first frame. The first four runs are discarded and 20 samples per arm are kept in baseline, candidate, candidate, baseline order. [Probe and pinned dependencies](../.tmp/qa-native-parity/f-stream-animation-probe/) · [Raw timings](../.tmp/qa-native-parity/f-stream-animation-probe/samples.csv)

| Initial preview | Median | P95 |
| --- | ---: | ---: |
| Previous cache budget | 441.27 ms | 448.24 ms |
| On-demand playback | 49.16 ms | 54.56 ms |

The timings cover CPU decode and allocation during preview preparation. Actual window presentation, playback cadence and process memory are separate measurements.

## Status-filtered paging after a 100,000-file scan, November 25

The Windows x64 Release probe opened the existing F: nested fixture read-only. The comparison contains 100,000 files per side and 500 modified files. The baseline walks unfiltered pages and applies the status filter to the returned rows. The candidate queries filtered pages directly. Both paths return the first 256 matches or all matches if fewer than 256 exist. Every retained sample checks ordered row IDs. Twenty samples per implementation alternate in pairs after two warmups. The timer covers shared service calls and selection of the matching rows, excluding disk scan, Tauri transport and drawing. [Probe and build configuration](../.tmp/qa-native-parity/f-folder-state-page-probe/) · [Raw measurements](../.tmp/qa-native-parity/f-folder-state-page-probe/results-100000.json)

| Status | Calls before / after | Before median / P95 | After median / P95 |
| --- | ---: | ---: | ---: |
| Same | 2 / 1 | 0.09 / 0.11 ms | 0.20 / 0.22 ms |
| Modified | 200 / 1 | 10.56 / 12.81 ms | 0.18 / 0.24 ms |
| Type conflict (no matches) | 391 / 1 | 23.50 / 26.02 ms | 0.08 / 0.09 ms |

The candidate scans compact in-memory state flags to count matches across the snapshot. The scan preceding these samples took 566.78 s with ordinary system cache behavior and concurrent build work. This is an observed open from the paging probe. It is outside the quoted paging measurements. [Probe scan output](../.tmp/qa-native-parity/f-folder-state-page-probe/scan-100000.log)

## JPEG display orientation, November 25

The Windows x64 Release probe used two JPEG files with the same 4000×3000 encoded pixels. One adds an EXIF tag for a 90° clockwise display rotation. The probe uses `image` 0.25.10 and ThinLTO for both implementations. Runs alternate in baseline, candidate, candidate, baseline order. Each case retains 20 samples per implementation after discarding the first two operations per process. The open timer includes file reading and metadata. The second timer includes decoding and the candidate's display transform. Every sample checks the resulting dimensions. [Probe and lockfile](../.tmp/qa-native-parity/f-image-orientation-probe/) · [Raw samples](../.tmp/qa-native-parity/f-image-orientation-probe/ab.json)

| JPEG case | Baseline open median / P95 | Candidate open median / P95 | Baseline decode median / P95 | Candidate decode median / P95 |
| --- | ---: | ---: | ---: | ---: |
| No orientation tag | 0.70 / 1.10 ms | 0.77 / 1.23 ms | 42.52 / 47.74 ms | 41.91 / 46.83 ms |
| 90° rotation | 1.01 / 1.36 ms | 0.86 / 1.26 ms | 45.49 / 59.30 ms | 88.89 / 94.80 ms |

The rotated output is 3000×4000. The baseline's decode time for that file covers the unrotated 4000×3000 buffer. Pixel comparison and window presentation are outside both timers.

An additional experiment fused RGB-to-RGBA conversion with tiled rotation. With the same fixtures and alternating order, its rotated decode median / P95 were 85.47 / 88.19 ms versus 88.14 / 95.09 ms for the image decoder's display transform. The production build uses the image library's transform. [Experiment source](../.tmp/qa-native-parity/f-image-orientation-probe/tiled.rs) · [Raw timings](../.tmp/qa-native-parity/f-image-orientation-probe/tiled-ab.json)

## Text filters with 100,000 lines per side, November 25

The Release probe compares two pre-indexed in-memory documents using three regex filters and Histogram diff. Every run checks that the comparison reports exactly 100 changed records. The sparse case varies a timestamp on 1,000 records per side, and the dense case varies it on all 100,000. The timestamp is ignored by the filters. The no-match case contains no matching text. Both executables use the same locked regex version and ThinLTO profile. The run order is baseline, candidate, candidate, baseline, with ten measured operations after two warmups per case and process. [Probe and build configuration](../.tmp/qa-native-parity/f-text-filter-probe/) · [Runner](../.tmp/qa-native-parity/f-text-filter-probe/ab.py) · [Statistics and EXE hashes](../.tmp/qa-native-parity/f-text-filter-probe/ab.json)

| Filter matches | Baseline median / P95 | Updated median / P95 | P95 reduction |
| --- | ---: | ---: | ---: |
| None | 63.82 / 68.27 ms | 24.12 / 24.83 ms | 63.6% |
| Sparse | 64.76 / 70.58 ms | 36.75 / 39.27 ms | 44.4% |
| Dense | 82.46 / 90.02 ms | 61.66 / 65.23 ms | 27.5% |

The timer covers regex preparation, filtering and diff computation. Document loading, initial indexing, edit debounce and window drawing are outside the measurement. The updated path compiles rules once per comparison, borrows unchanged text, and preserves the original line coordinates even when filtering empties the last unterminated line. [Comparison implementation](../crates/ccmp-core/src/lib.rs)

## Independent alternatives in directory paths, November 25

The shared scanner prepares alternatives separately when brace groups stay within individual path components. A rule with 16 independent binary choices uses one relative matcher with component choices. The previous implementation generated 65,536 full paths. An exact `**` choice still consumes zero or more path components. Patterns whose alternatives can change the separators or turn a trailing component into a directory basename use the existing compiler. [Matcher](../crates/ccmp-fs/src/patterns.rs)

In 12,005,760 cases, the old and new implementations returned the same basename and relative-path decisions. The cases exercise nested choices, empty alternatives, escaped punctuation, character classes, `*`, `**`, trailing slash rules and case-insensitive Unicode names. Windows x64 probes compiled both sources with the same Rust toolchain and `-C opt-level=3`. Two runs reversed their order. Each timing measures preparation of one rule or matching its fixed set of paths in memory. Each set contains equal numbers of matching and non-matching paths. [Equivalence log](../.tmp/qa-native-parity/f-brace-path-equivalence.log) · [Driver](../.tmp/qa-native-parity/f-brace-path-probe.rs) · [Statistics](../.tmp/qa-native-parity/f-brace-path-perf.json)

| Binary choices | Samples per build | Paths per sample | Preparation P95 before / after | Matching P95 before / after |
| ---: | ---: | ---: | ---: | ---: |
| 8 | 40 | 500 | 0.5041 / 0.0088 ms | 1.9452 / 0.0790 ms |
| 13 | 24 | 240 | 15.9756 / 0.0071 ms | 30.2831 / 0.0559 ms |
| 16 | 12 | 20 | 143.5204 / 0.0080 ms | 85.9741 / 0.0057 ms |

The measurements cover rule processing. The first-use disk scan budget remains open. [Baseline rounds](../.tmp/qa-native-parity/f-brace-path-before-round-0.csv) · [Reverse baseline order](../.tmp/qa-native-parity/f-brace-path-before-round-1.csv) · [Candidate rounds](../.tmp/qa-native-parity/f-brace-path-candidate-round-0.csv) · [Reverse candidate order](../.tmp/qa-native-parity/f-brace-path-candidate-round-1.csv)

## Reusing directory exclusion patterns, November 25

The scanner prepares filename exclusions once at the start of a scan. Each root and the opening-page walk share the prepared patterns. The Windows x64 comparison used matching Cargo profiles and dependency fingerprints, with ThinLTO for both drivers. The drivers alternated order on the same F: fixture of 100,000 files per side. Each case retains 12 scans per build after discarding the first three. Windows retained its usual file cache. Both full-content cases found all 500 changes, and the harness checked the fixture bytes after the measurements. [Build configuration](../.tmp/qa-native-parity/f-folder-glob-matched-build.json) · [Raw results and EXE hashes](../.tmp/qa-native-parity/f-folder-glob-matched-ab.json)

| Scan mode | Baseline enumeration median / P95 | Candidate enumeration median / P95 | Baseline total median / P95 | Candidate total median / P95 |
| --- | ---: | ---: | ---: | ---: |
| Size and mtime, exclusions enabled | 640 / 657 ms | 156 / 169 ms | 690 / 709 ms | 206 / 224 ms |
| Full content, exclusions enabled | 556 / 710 ms | 171 / 188 ms | 2,680 / 2,934 ms | 2,353 / 2,420 ms |
| Full content, default case and exclusions | 158 / 185 ms | 159 / 176 ms | 2,380 / 2,583 ms | 2,312 / 2,402 ms |

The filtered cases use eight patterns and case-insensitive names. Every pattern is evaluated on the fixture without excluding any of its 100,000 files per side. The full-content filtered scan's P95 decreased 17.5%, and its enumeration P95 decreased 73.5%. The size-and-mtime case uses a wide time tolerance to keep the metadata decisions fixed. These are repeated backend scans. The first-use observations below still exceed the budget. [Benchmark driver](../.tmp/qa-native-parity/f-folder-glob-probe-matched.rs) · [Run script](../.tmp/qa-native-parity/f-folder-glob-ab.py)

## First-use directory scans on the F: USB volume, November 25

Windows Storage identifies the NTFS F: volume as a USB disk. The Release scanner ran the usual root-preview path on the existing nested fixture. Counts are per side. Each scan verified the expected row and changed-file counts. The first pass used the Windows cache state present on the host, followed immediately by two repeats. [Windows file caching](https://learn.microsoft.com/en-us/windows/win32/fileio/file-caching) · [10,000-file samples](../.tmp/qa-native-parity/f-usb-scan-baseline-10000.log) · [100,000-file samples](../.tmp/qa-native-parity/f-usb-scan-baseline-100000.log) · [Scanner SHA-256](../.tmp/qa-native-parity/f-usb-scan-baseline-sha.txt)

| Files per side | First full scan | Enumeration | Content comparison | Repeat full scans |
| ---: | ---: | ---: | ---: | ---: |
| 10,000 | 42.372 s | 9.420 s | 32.947 s | 306 / 321 ms |
| 100,000 | 306.187 s | 44.513 s | 261.629 s | 2,784 / 2,407 ms |

The first 100,000-file run published the root names at 1.95 ms and the first confirmed folder at 182.20 ms. The volume counted 60,369 reads across that run and its two repeats, including activity from other processes. The first full scans exceed the 4 s and 8 s budgets. [F: disk counters](../.tmp/qa-native-parity/f-usb-scan-baseline-counters.jsonl)

## Folder entry lookup and ordering, November 26

The shared scanner now inserts each directory entry through one ordered-map lookup. It reuses lowercase names and leaves sibling lists in place when the merged path order already matches display order. Mixed-case and Unicode names retain folder-first, case-folded order with row ID as the tie-breaker. File content comparisons use the same reads and options.

Windows x64 Release builds used the same F: fixtures and normal Windows file cache. Two rounds used opposite starting builds and alternated batches of three scans. The first batch per build per round warmed the workload, leaving 24 retained scans per build and fixture. Every scan checked row and change counts. The runner verified sample bytes after each round. Values are median / nearest-rank P95 in milliseconds. [Nested baseline-first](../.tmp/qa-native-parity/f-folder-child-order/nested-round-1.json) · [Nested candidate-first](../.tmp/qa-native-parity/f-folder-child-order/nested-round-2.json) · [Flat baseline-first](../.tmp/qa-native-parity/f-folder-child-order/flat-round-1.json) · [Flat candidate-first](../.tmp/qa-native-parity/f-folder-child-order/flat-round-2.json) · [Stage summaries](../.tmp/qa-native-parity/f-folder-child-order/summary.json)

| Files per side | Enumeration and opening previews | Final indexing | Full scan |
| --- | ---: | ---: | ---: |
| Nested, 10,000 | 21.14 / 25.51 → 19.93 / 22.80 | 0.99 / 1.39 → 0.61 / 0.85 | 338 / 359 → 331 / 364 |
| Nested, 100,000 | 216.68 / 261.78 → 201.82 / 232.31 | 14.33 / 20.01 → 8.35 / 12.60 | 2,526 / 3,397 → 2,533 / 3,060 |
| Flat, 10,000 | 20.64 / 24.61 → 17.57 / 22.90 | 1.36 / 2.22 → 0.70 / 1.90 | 1,211 / 1,461 → 1,202 / 1,360 |

On the 100,000-file fixture, the first confirmed folder moved from 30.85 / 38.62 ms to 29.53 / 50.63 ms. On the flat 10,000-file fixture, the first confirmed files moved from 24.04 / 28.91 ms to 21.08 / 26.76 ms. These are backend timings with cache reuse. The prior first-use USB budget failure remains open.

## Larger blocks for folder content comparison, November 26

The experiment started with the existing 64 KiB prefix read and used 256 KiB blocks for the remaining data in large files. Both Windows x64 Release scanners ran the ordinary preview and full-content path on fixed temporary files on C:. Two rounds started with opposite binaries and alternated the order across batches. Each row contains 24 retained samples per build after warming both binaries in each round. Each scan checked row and difference counts. The runner also checked fixture SHA-256 hashes. Windows kept its normal cache. [Raw samples](../.tmp/qa-native-parity/f-folder-block-c-ab.json) · [Reproduction script](../.tmp/qa-native-parity/f-folder-block-ab.py)

| Folder contents | Comparison stage median / P95, 64 KiB | Comparison stage median / P95, adaptive 256 KiB |
| --- | ---: | ---: |
| Two sides, 32 identical 16 MiB files | 68.45 / 73.93 ms | 75.09 / 80.67 ms |
| Two sides, 32 8 MiB files with changes at the end | 36.41 / 45.08 ms | 41.77 / 45.10 ms |
| Two sides, 56 2 MiB files differing at the start | 16.14 / 18.24 ms | 18.17 / 20.00 ms |
| Three sides, 24 8 MiB files with changes at the end | 45.85 / 49.37 ms | 48.44 / 54.90 ms |
| Two sides, 160 identical 128 KiB files | 37.47 / 42.29 ms | 39.75 / 42.78 ms |

The scanner continues to use 64 KiB blocks. The rebuilt executable's code section matches the baseline byte for byte. The table covers the comparison stage on the NVMe volume. The first-use USB scan budget remains open. [Restored scanner verification](../.tmp/qa-native-parity/f-folder-block-rollback-verification.json)

## Default full-content directory scans on the C: NVMe volume, November 25

The current Windows x64 Release scanner compared freshly created temporary fixtures on C:. The generator used the same paths and contents as the nested F: workload. Each size ran the first scan and 11 subsequent scans with root previews enabled. All scans found 50 or 500 equal-size modifications, respectively. The harness checked the files' bytes after the scans and removed its fixtures. [Disk mapping](../.tmp/qa-native-parity/f-brace-path-volumes.json) · [Raw samples and scanner SHA-256](../.tmp/qa-native-parity/f-brace-path-system-volume.json) · [Runner](../.tmp/qa-native-parity/f-brace-path-system-volume.py)

| Files per side | First full scan | First confirmed folder | Repeats median / P95 |
| ---: | ---: | ---: | ---: |
| 10,000 | 530 ms | 33.17 ms | 543 / 621 ms |
| 100,000 | 4,214 ms | 39.43 ms | 3,988 / 4,361 ms |

The first 100,000-file scan spent 214 ms enumerating and 3,948 ms reading and comparing file contents. Fixture creation left Windows' normal file cache in place. These are first and repeated backend scans of newly written samples. A controlled cold run on either volume and the desktop comparison remain open.

## Cancelling an active directory scan on F:, November 25

The Windows x64 probe linked the same Release `ccmp-fs` library used by the native tests. It started eight scans of the existing nested fixture with 100,000 files per side. After 250 ms, it confirmed that each worker was still running and measured from setting the cancellation flag until the worker returned `Cancelled`. Median was 29.51 ms and nearest-rank P95 was 57.56 ms. The timer covers the scanner and departure from in-flight file operations. It excludes window rendering and the replacement scan. [Probe source](../.tmp/qa-native-parity/f-cancel-rescan-probe.rs) · [Raw samples](../.tmp/qa-native-parity/f-cancel-rescan-probe.log)

## Small-file handle order on F:, November 24

The experiment opened, read and closed each file smaller than 64 KiB before opening the matching file on the next side. The baseline opened the pair of handles first. Both Windows x64 Release builds used the same metadata rules, byte comparisons and size checks. Two rounds reversed the build order. Each row shows median and nearest-rank P95 in milliseconds across 24 retained scans per build. Each round excludes the first three scans per build. Every scan returned the expected 50 or 500 equal-length modifications, and the benchmark verified the fixture bytes after each round. [Nested baseline-first](../.tmp/qa-native-parity/f-small-read-order-nested-round-1.json) · [Nested candidate-first](../.tmp/qa-native-parity/f-small-read-order-nested-round-2.json) · [Flat baseline-first](../.tmp/qa-native-parity/f-small-read-order-flat-round-1.json) · [Flat candidate-first](../.tmp/qa-native-parity/f-small-read-order-flat-round-2.json)

| Fixture, files per side | Baseline median / P95 | Small files read in side order median / P95 |
| --- | ---: | ---: |
| Nested, 10,000 | 327.5 / 353 | 357.5 / 383 |
| Flat, 10,000 | 871 / 935 | 995 / 1,206 |
| Nested, 100,000 | 2,542.5 / 2,809 | 2,872 / 3,223 |

The baseline reader stays in use. In the first round, its initial nested scans took 31.109 s and 365.411 s, and the initial flat scan took 45.814 s. The 100,000-file scan spent 63.608 s on enumeration and 301.748 s on content reads and comparison. Across the first nested round, the F: counters increased by 65,120 reads and 326.44 MiB read. The counter interval includes both builds, fixture verification and any other activity on F:. Windows managed its file cache. Both rounds establish repeated-scan timings, and a controlled cold comparison remains outstanding. [Volume counters](../.tmp/qa-native-parity/f-small-read-order-f-counters.jsonl)

After removing the experimental change, the 25 scanner regressions passed. These cover size changes during a content read, three-way comparisons, cancellation, entry limits and provisional pages. The rebuilt example's executable code section matched the measured baseline. [Scanner regression](../.tmp/qa-native-parity/f-small-read-order-restored-tests.log)

## Folder scan worker counts on F:, November 24

The Windows x64 Release scanner repeated full-content scans of the same two fixtures. Each worker count ran three scans in each of two rounds in opposite order. Every scan found the expected number of same-length changes, 50 for 10,000 files per side and 500 for 100,000. Times are in seconds, using six samples per cell and nearest-rank P95. Windows managed its usual file cache. [Raw timings and scanner SHA-256](../.tmp/qa-native-parity/f-folder-workers-probe.log)

| Workers | 10,000 files median / P95 | 100,000 files median / P95 |
| ---: | ---: | ---: |
| 24 | 0.330 / 0.574 | 2.444 / 2.539 |
| 48 | 0.316 / 0.335 | 2.465 / 2.555 |
| 72 | 0.329 / 0.364 | 2.603 / 2.705 |

The scanner keeps the existing worker policy. The 100,000-file fixture had its best median and P95 at 24 workers. The first-scan budgets remain open.

## Small-file read order on F:, November 24

An isolated Windows x64 Release probe read and compared both files in each of 100,000 pairs from the existing nested fixture. Files were two to four bytes. All 27 runs found the expected 500 differences. The timer starts after path enumeration and covers file opens and reads plus byte comparison. The first round warms the existing fixture. The next two rounds run the same modes in opposite order with Windows managing its file cache. [Probe source](../.tmp/qa-native-parity/f-folder-io-probe.rs) · [Raw samples](../.tmp/qa-native-parity/f-folder-io-probe.log)

| Workers | Read order | Round 2 (s) | Round 3 (s) |
| ---: | --- | ---: | ---: |
| 24 | Alternate sides for each pair | 3.09 | 2.78 |
| 24 | Read 128 files per side per batch | 3.28 | 3.26 |
| 16 | Alternate sides for each pair | 3.19 | 2.80 |
| 16 | Read 512 files per side per batch | 3.33 | 3.53 |
| 16 | Read one entire side, then the other | 3.03 | 3.49 |
| 8 | Alternate sides for each pair | 5.04 | 4.09 |
| 8 | Read 128 files per side per batch | 4.74 | 4.82 |
| 4 | Alternate sides for each pair | 7.64 | 8.01 |
| 4 | Read 256 files per side per batch | 7.18 | 6.97 |

Alternating sides for each pair with 24 workers gave the lowest median of the last two rounds. The first GPUI scan of this fixture in the previous run took 21.64 s, of which 21.26 s was content comparison. The read-order probe measures already enumerated paths and cache reuse. The 8 s first-scan budget is still open. [First scan stage timings](../.tmp/qa-native-parity/f-search-parity-diagnostics.log)

## Flat directory opening on Windows x64, November 23

Two Release scanners compared 10,000 root-level files per side on F:. Every file was four bytes. Fifty pairs differed despite having equal sizes. Each binary ran 24 scans across two rounds in opposite order. The table uses the 18 samples per binary left after discarding the first three scans per binary per round. Each cell gives median / nearest-rank P95. Timers end at a scanner callback or the completed comparison. All 48 scans found all 50 modifications. [Samples and binary hashes](../.tmp/qa-native-parity/f-wide-roots-ab-final.json)

| Milestone | Previous | Current |
| --- | ---: | ---: |
| Root names available | 29.33 / 55.78 ms | 24.95 / 70.08 ms |
| At least one row confirmed | 36.71 / 65.67 ms | 27.46 / 90.58 ms |
| At least sixteen rows confirmed | 93.72 / 147.69 ms | 27.46 / 90.58 ms |
| Entire directory compared | 981.5 / 1,179 ms | 920.5 / 1,140 ms |

The scanner merges the sorted root listings and compares a bounded batch of visible files before building the full tree. The sixteen-row P95 fell 38.7%, while the first-row P95 increased by 24.90 ms. A separate run on the existing nested 100,000-file pair took 3.50, 3.34 and 3.34 seconds with the candidate, followed by 2.75, 2.81 and 2.79 seconds with the previous scanner. All six scans found 500 modifications. This sequential check reused the OS cache. The prior first-use failure on F: remains open. [Nested candidate samples](../.tmp/qa-native-parity/f-wide-roots-nested-100k-after.log) · [Nested baseline samples](../.tmp/qa-native-parity/f-wide-roots-nested-100k-before.log)

To repeat the flat workload, build the Release scanner and run the following from the repository root. Supply an earlier scanner with `--baseline` for a paired run. Use `--reuse --candidate-first` with a second output file for the reverse round.

```powershell
cargo build --locked --release --target x86_64-pc-windows-msvc -p ccmp-fs --example scan_perf
python scripts/qa/folder-scan-perf.py --flat --files 10000 --preview --binary target/x86_64-pc-windows-msvc/release/examples/scan_perf.exe --fixtures .tmp/qa-native-parity/f-wide-root-repro-fixtures --output .tmp/qa-native-parity/flat-run.json
```

## Time to the first confirmed folder differences

### Windows x64 backend comparison, November 22

The old and new Release binaries scanned the same F-drive fixtures in two rounds. Each round alternated batches of three scans and excluded one warm-up batch per binary. The second round reversed which binary ran first. Each table entry is the median / nearest-rank P95 across 24 retained scans per binary and size. The first-result timer ends when the backend publishes a confirmed root directory. On these fixtures the first baseline update contained two confirmed directories and the candidate update contained one. Both scanners checked the contents of the entire tree and found one changed file per 200.

| Files per side | First confirmed directory, baseline | First confirmed directory, candidate | Complete scan, baseline | Complete scan, candidate |
| ---: | ---: | ---: | ---: | ---: |
| 10,000 | 22.25 / 44.25 ms | 3.15 / 4.15 ms | 106.5 / 307 ms | 105 / 116 ms |
| 100,000 | 219.31 / 291.10 ms | 21.94 / 35.78 ms | 2,491.5 / 2,808 ms | 2,560.5 / 3,348 ms |

The 100,000-file first result improved in both rounds. Its full-scan P95 increased by 540 ms (19.2%). On the first baseline scan in round one, the 20.199 s total included 20.016 s in content comparison, 0.137 s in traversal including metadata, 0.037 s in tree construction and 0.011 s in final indexing. The OS cache was left intact, so the following candidate run inherited cached data. These first runs do not establish a cold-start A/B result. Windows reported F: as a Lenovo USB Hard Drive with unspecified media type. [Baseline-first samples](../.tmp/qa-native-parity/f-root-first-final-ab1.json) · [Candidate-first samples](../.tmp/qa-native-parity/f-root-first-final-ab2.json)

Add `--reuse --preview --baseline <earlier-scan_perf.exe>` to the folder-scan-perf.py command below to reproduce a paired run on existing verified fixtures. Add `--candidate-first` and use a second output path for the reverse round.

### Opening-page behavior and workbench measurements

The native opening page uses the configured comparison rules. It can show one-sided entries and type or size differences from the root enumeration. In full-content mode, equal-size nonempty files stay pending until their bytes have been compared. A shared directory stays pending until all its descendants have results. Provisional pages have no row IDs for copy or delete.

The scanner can compare the first pending visible directory before descending into the rest of the tree. This path accepts a leaf directory with up to 256 distinct children and up to 8 MiB of listed child sizes across all roots. Its enumeration is applied at the usual point in the walk so partial scans retain the same entry limit and ordering. Completed child comparisons feed the final tree. For larger or nested directories, the scanner publishes a visible result once all of its rows have been compared, then batches subsequent updates. The scanner probe reports when each update becomes available. The native GPUI probe records when the workbench draws it. Run the following from the repository root with the two fixture pairs described below.

```powershell
cargo build --locked --release --target x86_64-pc-windows-msvc -p ccmp-fs --example scan_perf
$fixtures = (Resolve-Path '.tmp/qa-native-parity/f-tree-filters-fixtures').Path
& './target/x86_64-pc-windows-msvc/release/examples/scan_perf.exe' --stages --preview "$fixtures/folder-10000-left" "$fixtures/folder-10000-right"
$env:CCMP_FOLDER_BENCH_FIXTURES = $fixtures
cargo test --manifest-path apps/native-prototype/Cargo.toml --release --locked --target x86_64-pc-windows-msvc benchmark_folder_first_page -- --ignored --nocapture --test-threads=1
```

Two Windows x64 GPUI test executables opened the same F-drive pairs in A/B/B/A and B/A/A/B order. Each process opened each size six times. The table gives the median and nearest-rank P95 in milliseconds across the last five opens in each process (20 samples per build and size). Both binaries count all files and changes. The baseline first showed directory differences with the completed tree. The candidate first showed two confirmed modified directories out of 50 or 256 visible rows. Later batches filled in additional states. These measurements include test-window drawing. Windows desktop presentation was outside the timer. [A/B/B/A samples and hashes](../.tmp/qa-native-parity/f-folder-progress-ab.json) · [B/A/A/B samples and hashes](../.tmp/qa-native-parity/f-folder-progress-counter.json)

| Files per side | Build | Root names drawn | First confirmed differences drawn | Complete result drawn |
| ---: | --- | ---: | ---: | ---: |
| 10,000 | Baseline | 2.86 / 4.56 | 140.25 / 307.34 | 140.25 / 307.34 |
| 10,000 | Candidate | 3.66 / 5.44 | 51.77 / 63.66 | 310.84 / 355.41 |
| 100,000 | Baseline | 6.18 / 7.93 | 2,398.98 / 2,745.24 | 2,398.98 / 2,745.24 |
| 100,000 | Candidate | 6.80 / 8.90 | 291.85 / 330.63 | 2,537.41 / 2,644.59 |

A separate scanner-only check ran twelve full scans per executable or mode and size, alternating order in batches of three. The table gives the median and P95 in milliseconds. The final two columns use the same candidate executable with progress disabled or enabled. All runs checked the expected file and modification counts. Full-scan times varied between batches. [Raw scanner samples](../.tmp/qa-native-parity/f-folder-progress-scan-ab.json)

| Files per side | Previous scanner | Current, progress off | Current, progress on |
| ---: | ---: | ---: | ---: |
| 10,000 | 107.00 / 256.00 | 114.00 / 240.00 | 110.00 / 117.00 |
| 100,000 | 2,441.50 / 2,744.00 | 2,324.00 / 2,602.00 | 1,297.00 / 2,743.00 |

On a separate newly created pair of 10,000 files per side, the first scan published two confirmed directory differences at 25.99 ms and completed in 149 ms, with 50 modified files. The two subsequent scans took 101 and 98 ms. Every fixture file was checked against its expected bytes afterwards. F: is a USB-connected NTFS volume. The OS cache was retained, so this first-use result cannot establish a cold P95 or supersede the earlier first-scan failures. [First-use samples and stage timings](../.tmp/qa-native-parity/f-folder-progress-fresh-scan.log)

## Showing folder names before content comparison, 2026-11-22

The native Windows x64 Release test opened each existing F-drive directory pair six times. Timing began after the 960×600 home view had rendered. An OS worker enumerated the root page, then continued into subdirectories and compared file contents. The GPUI windowless test asserted that the root list had been drawn before the worker finished in every run. It also checked file and change counts in the completed session. Each cell below gives the first sample followed by the median and nearest-rank P95 of the remaining five samples, in milliseconds. [Raw samples](../.tmp/qa-native-parity/f-first-page-final-ccmp_native_preview-special.log)

| Files per side | Root entries listed | Root names received | Root list drawn | Full service result ready | Final view drawn |
| --- | ---: | ---: | ---: | ---: | ---: |
| 10,000 | 50 | 1.40 / 1.24 / 1.30 | 4.02 / 2.91 / 3.21 | 268.23 / 228.26 / 250.38 | 277.39 / 235.51 / 257.67 |
| 100,000 | 256 | 2.23 / 3.65 / 5.20 | 3.82 / 7.12 / 8.05 | 2,752.61 / 2,476.40 / 2,632.52 | 2,761.12 / 2,484.64 / 2,643.45 |

The root page exposes names and types. Diff states and mutations become available once the full result is ready. Fixtures had already been scanned and the OS cache was retained. The earlier first-scan budget failures remain open. Real-window presentation and a controlled cold run require separate measurements.

## Merging sorted folder entries, 2026-11-22

Two Windows x64 Release builds used the same compiler, dependencies, content comparison and index construction. The baseline inserted each sorted walk into another ordered map. The candidate merges the walks directly and records parent IDs only for directories. Each pair of directories contained 200 files per subdirectory and one changed file per subdirectory. Both builds scanned the same paths, alternated execution order and verified row and change counts. A batch comprised three full scans. The first batch for each build warmed the cache, leaving twelve samples per build. All sample bytes were checked after measurement. [Raw timings and executable hashes](../.tmp/qa-native-parity/f-folder-merge-ab.json)

| Files per side | Build folder tree, median / P95, ms (baseline → candidate) | Full scan, median / P95, ms (baseline → candidate) |
| --- | --- | --- |
| 10,000 | 23.7 / 25.8 → 9.1 / 11.0 | 276 / 311 → 271.5 / 327 |
| 100,000 | 323.1 / 514.2 → 115.5 / 299.6 | 3,007 / 5,107 → 2,577 / 3,198 |

Building the tree took less time at both sizes. Total scan P95 increased by 16 ms for 10,000 files and decreased by 1,909 ms for 100,000. The unchanged file-content comparison accounted for most of the variation in overall P95. These are repeated scans with warm caches.

The GPUI first-page test separately timed the shared service and the initial 960×600 view using the existing fixtures. First opens took 10.46 s and 436.94 s respectively, exceeding the 4 s and 8 s budgets. The OS cache was not flushed. The five subsequent opens had total P95 of 267 ms and 7.02 s. The test used GPUI's windowless renderer; desktop presentation remains unmeasured. [First-page samples](../.tmp/qa-native-parity/f-folder-merge-final-ccmp_native_preview-special.log)

```powershell
python scripts/qa/folder-scan-perf.py --reuse --fixtures .tmp/qa-native-parity/f-tree-filters-fixtures --baseline .tmp/qa-native-parity/f-folder-merge-baseline.exe --binary .tmp/qa-native-parity/f-folder-merge-candidate.exe --output .tmp/qa-native-parity/f-folder-merge-ab.json
```

## Shared scanner with two or three roots, 2026-11-21

The final Windows x64 Release comparison used the same F-drive fixtures in both binaries. Each case warmed both binaries, then alternated their order over four batches of three full scans each. Each run checked the file, changed-file and row counts. Timings cover the shared Rust backend. The desktop was idle of project builds during sampling. The operating system file cache was warm.

| Comparison | Previous median / P95 | Candidate median / P95 |
| --- | ---: | ---: |
| Two directories, 10,000 files per side | 233 / 300 ms | 124 / 285 ms |
| Two directories, 100,000 files per side | 2,651.5 / 3,248 ms | 2,651.5 / 2,909 ms |
| Three directories, 200 files per side | 6 / 9 ms | 3 / 5 ms |

Two-file comparisons stop at the first different block. Three-file comparisons read the reference block once and compare it with each remaining peer. A read error in the last peer is still reported after another peer differs. The first-scan failures recorded below remain open. [Raw samples and executable hashes](../.tmp/qa-native-parity/f-direct-scan-ab.json) · [Comparison runner](../.tmp/qa-native-parity/f-stream-scan-ab.py)

## Directory state filters and full-content scanning, 2026-11-21

The shared Rust scanner records the statuses reachable below each directory.
Both desktop UIs use this information when filtering paged trees. To measure
scanning independently of rendering, run these commands from the repository
root on Windows.

```powershell
cargo build --locked --release --target x86_64-pc-windows-msvc -p ccmp-fs --example scan_perf
python scripts/qa/folder-scan-perf.py --binary target/x86_64-pc-windows-msvc/release/examples/scan_perf.exe --fixtures .tmp/qa-native-parity/f-tree-filters-fixtures --output .tmp/qa-native-parity/f-tree-filters-scan-perf.json
```

The runner uses the same layout and bytes as the desktop benchmark. Each
directory contains 200 files with one changed file per group. Sample preparation
is outside the timer. Each size has one first scan and eleven subsequent scans,
without flushing the OS file cache. The reported times cover directory traversal,
full-content comparison, row construction and subtree state indexing. Desktop
summary construction, IPC, rendering and presentation are measured separately
by the desktop benchmark.

| Files per side | First scan | Subsequent median / P95 | Budget assessment |
| --- | ---: | ---: | --- |
| 10,000 | 34,541 ms | 271 / 299 ms | First scan exceeded 4,000 ms. Warm P95 met 1,500 ms. |
| 100,000 | 350,561 ms | 2,682 / 2,850 ms | First scan exceeded 8,000 ms. Warm P95 met 8,000 ms. |

The previous temporary fixture retained its 50 directories but had lost their
files. Its 51-row scan was excluded. The measurements above used freshly
generated fixtures on F: and checked for 10,051 and 100,501 rows respectively,
including directories and the root. The first-scan and repeat timings differ
substantially. The run did not isolate storage latency or individual scan
stages, and no same-disk before/after comparison was made.
[Raw timings and executable hash](../.tmp/qa-native-parity/f-tree-filters-scan-perf.json)

## GPUI edit latency with an inserted block, 2026-11-21

The Windows x64 Release GPUI test workspace compared 100,000 left lines with
100,096 right lines at 960×600. The right input contains scattered replacements
and an insertion at row 40,000. The test edits the left pane and waits until the
new version's diff is drawn. The GPUI test clock advances the 80 ms debounce
virtually. The measurement excludes that wall-clock wait and Windows presentation.

| Operation | Before, median / P95 (ms) | After, median / P95 (ms) |
| --- | ---: | ---: |
| Mapped scrolling, edit to test draw | 117.94 / 126.46 | 13.86 / 25.01 |
| Exact alignment, edit to test draw | 117.92 / 126.70 | 13.92 / 22.39 |
| Exact alignment, background comparison | 110.00 / 118.00 | 7.00 / 11.00 |
| Mapped scrolling, test draw on scroll | 1.70 / 2.55 | 1.70 / 3.02 |
| Exact alignment, test draw on scroll | 1.98 / 2.95 | 1.90 / 2.22 |

The runs used the previous and current GPUI test binaries in before/after/after/before
order. Each result pools 80 edits or 280 scroll events per binary per display mode.
The comparison optimization applies to large unequal-length inputs when every shared
line is unique on both sides and in the same order. Repeated or reordered shared
lines use the existing Histogram implementation. Live desktop GPUI versus Tauri
latency and process-tree memory remain unmeasured for this build.
[Summary and binary/fixture hashes](../.tmp/qa-native-parity/ordered-lines-ab/summary.json)

Two CLI checks included process startup, file reading and JSON output to the
null device. Over 40 interleaved runs per executable, a 20,000-line repeated
source sample took 17.19 / 19.26 ms before and 15.26 / 16.99 ms after. Appending
one line to 100,000 unique lines took 23.50 / 26.36 ms before and 20.49 / 23.80 ms
after. The checks also compared the complete JSON before timing.
[CLI timing samples](../.tmp/qa-native-parity/f-ordered-lines-cli-timings.json)

From the repository root, use a fresh output directory for each run.

```powershell
$qa = Join-Path $PWD '.tmp/qa-native-parity'
python scripts/qa/native-edit-ab.py --before "$qa/unique-lines-before-tests.exe" --after "$qa/unique-lines-after-tests.exe" --fixtures "$qa/native-cpu-perf-fixtures" --output "$qa/ordered-lines-repeat"
```

## Historical Tauri measurements

Measured on 2026-11-07, Windows 11 26H2 (26300.9818), Ryzen 9 5900X,
32 GiB RAM, WebView2 156.0.4314.58, Rust 1.95 Release / MSVC. Baseline:
`master@cd3d538`; candidate: the working tree described in
[Windows acceptance](qa-windows.md). The earlier 2026-11-01 figures have
been superseded by this same-machine comparison.

## Budgets and results

Times are milliseconds unless shown otherwise. Each pair is **median / P95**.
Warm-start P95 did not meet the budget in this run; this is not a fully
accepted release.

| Scenario | Baseline | Candidate | Budget |
| --- | --- | --- | --- |
| Start screen, new WebView profile | 1123 / 1288 | 1468 / 1576 | ≤ 3000 |
| Start screen, reused profile | 1099 / 1328 | 1432 / **1586** | ≤ 1500; not met |
| Start and render a 100k-line pair, new profile | 2103 / 2617 | 2317 / 2538 | ≤ 3000 |
| Open a 10 MiB text in a running UI | 415 / 597 | 196 / 219 | ≤ 400 |
| 10k-line initial backend comparison | 2 / 3 | 4 / 6 | ≤ 50 |
| 100k-line initial backend comparison | 137 / 160 | 20 / 21 | ≤ 350 |
| 10k-line single-side edit → updated UI | 217 / 227 | 139 / 147 | P95 ≤ 250 |
| 100k-line single-side edit → updated UI | 394 / 425 | 169 / 191 | P95 at least 20% better |
| 100k-line edit, backend | 137 / 159 | 10 / 11 | tracked separately |
| 100k-line edit, debounce + IPC + UI residual | 252 / 267 | 159 / 176 | tracked separately |
| 10k entries, first scan / subsequent scan P95 | 2816 / 1888 | 708 / 512 | ≤ 4000 / 1500 |
| 100k entries, first scan / subsequent scan P95 | 30201 / 25345 | 7705 / 5034 | ≤ 8000 |
| Synchronized scroll handler | not instrumented | 0.1 / 0.2 | P95 ≤ 4 |
| Scroll drift after 60 updates | 0 px | 0 px | 0 px |
| Main-process RSS, 100k-line pair | 33.3 MiB | 97.2 MiB | ≤ 180 MiB |
| NSIS package | — | 4.31 MiB | ≤ 20 MiB |

The 100k-line edit P95 improved **55.0% end to end** and **93.1% in the
backend**. The new same-offset fast path accepts an alignment only after
checking that every differing line is absent from the opposite input.
It uses collision-checked interned tokens; moved or repeated lines that
could align elsewhere fall back to the general diff algorithm.

The initial backend timer in the candidate includes reading, decoding and
indexing. The baseline timer starts after reading and decoding. Both
include the comparison; use the edit figures for the direct hot-path
comparison. Opening two differing 10 MiB files through backend IPC was
also measured: candidate median 271 ms / P95 354 ms.

## Reproduce

Build both revisions in Release with the same toolchain, preserve the
baseline executable, then run:

```powershell
node scripts/qa/perf-windows.mjs .tmp/qa-baseline/codecomparison.exe .tmp/qa-baseline/perf.json --folders
node scripts/qa/perf-windows.mjs target/release/codecomparison.exe .tmp/qa-candidate/perf.json --reuse .tmp/qa-baseline/perf.json --folders
```

The first command creates deterministic input files; `--reuse` keeps the
exact same input bytes and directory trees for the candidate. Text samples
have 10k / 100k lines and one replacement every 97 lines; the 10 MiB sample
has 65,536 lines of 160 bytes. Directory samples have 10k / 100k files per
side, split into 200-file subdirectories. Comparisons read actual content.

Startup and file-open measurements use five samples; edits use 20 samples
(alternating insertion and deletion at the start of one side); directory
scans use three samples and report the first separately from the next two.
P95 is the nearest rank; the median averages the two middle values for an
even sample count. Small sample counts make the P95 estimates conservative
and variable. New-profile startup and first scan are **application-cold**;
the OS file cache was not flushed and the machine was not rebooted.

The harness drives the real Windows WebView2 through loopback CDP and closes
each process before the next launch. End-to-end latency includes input,
80 ms debounce, IPC, backend computation and DOM update. The residual is
end-to-end minus the backend timer; it is not a pure paint measurement.
Scroll timing measures the application's RAF synchronization handler.
RSS covers the native main process, not all WebView2 child processes.

Raw local samples and logs for the run above are in
`.tmp/qa-final/perf-baseline.json` and `.tmp/qa-final/perf-release.json`.
`cargo bench -p ccmp-core` runs the independent engine microbenchmarks.

The remaining budgets are ≤ 30 ms median for a normal backend re-diff,
≤ 30 MiB macOS / 35 MiB Linux packages, and no network needed for local
comparisons. Non-Windows package sizes and native performance have not been
validated on this machine.

The directory-list appearance follow-up uses the same Rust engine. Its UI
build is recorded separately in `qa-windows.md`; it was not re-measured in
the table above. The measured executable and installer are preserved locally
as `.tmp/qa-final/performance-build.exe` and
`.tmp/qa-final/performance-build-setup.exe`.

## 2026-11-08: inline actions and directory state colours

Measured the new Release executable on the same Windows machine with the
same fixture bytes (`--reuse .tmp/qa-final/perf-baseline.json`). WebView2 has
updated to **157.0.4341.42** since the controlled comparison above. Treat
these as current measurements; differences from that table cannot be
attributed to the code alone. The executable hashes are recorded in
[Windows acceptance](qa-windows.md).

Times below are milliseconds, **median / P95**, except single first scans.

| Scenario | Current candidate | Budget |
| --- | --- | --- |
| Start screen, new WebView profile | 1255 / 1450 | ≤ 3000 |
| Start screen, reused profile | 1205 / 1439 | ≤ 1500; met in this run |
| Start and render a 100k-line pair, new profile | 2216 / 2383 | ≤ 3000 |
| Open a 10 MiB text in a running UI | 221 / 228 | ≤ 400 |
| Open and compare two differing 10 MiB files, backend IPC | 341 / 377 | tracked separately |
| 10k-line initial backend comparison | 4 / 7 | ≤ 50 |
| 100k-line initial backend comparison | 23 / 26 | ≤ 350 |
| 10k-line single-side edit → updated UI | 124 / 138 | P95 ≤ 250 |
| 100k-line single-side edit → updated UI | 158 / 186 | tracked separately |
| 100k-line edit, backend | 12 / 19 | tracked separately |
| 100k-line edit, debounce + IPC + UI residual | 147 / 171 | tracked separately |
| 10k entries, first scan | 702 | ≤ 4000 |
| 10k entries, subsequent scans | 536 / 556 | ≤ 1500 |
| 100k entries, first scan | **11578** | ≤ 8000; **not met** |
| 100k entries, subsequent scans | 5502 / 5588 | ≤ 8000 |
| Synchronized scroll handler | 0.1 / 0.1 | P95 ≤ 4 |
| Visible change-gutter geometry read | 0 / 0.1 | tracked separately |
| Main-process RSS, 100k-line pair | 43.3 MiB | ≤ 180 MiB |
| NSIS package | 4.32 MiB | ≤ 20 MiB |

New-profile startup has five samples, edits have twenty, and directory
scans have one first scan followed by two subsequent scans. As before,
the OS cache was not flushed; a first scan is application-cold, not a
controlled cold-disk benchmark. Keep the 11.578 s sample as a failed
budget check rather than replacing it with a later warmed sample.

An additional warmed diagnostic of 100k entries measured 5545 ms scanning
plus 16 ms after scanning in the new candidate. The previous directory-UI
candidate measured 5423 ms plus 14 ms. These single samples separate the
summary stage from scanning; they do not establish cold-scan stability.

The gutter uses a binary search over ordered line ranges and creates
controls only for visible changes. During 60 scrolling updates over a
100k-line pair with a replacement every 97 lines, at most two arrow buttons
and one connector were mounted; scroll drift was 0 px. A separate WebDriver
run verified arrow geometry, automatic wrapping and a real 960×600 window;
its 70-update, 100k-line scrolling check used 1440×900 with wrapping off.
Gutter timing measures the CodeMirror geometry **read phase**,
excluding React rendering and painting; it is not an end-to-end frame time.
RSS still covers the native main process, not WebView2 children.

Raw text/resource samples: `.tmp/qa-change-release-perf.json`; directory
samples: `.tmp/qa-change-folder-perf/folders.json`; stage diagnostics:
`.tmp/qa-change-folder-summary-check/folders.json` and
`.tmp/qa-folder-previous-summary-check/folders.json`; additional geometry
and scroll samples: `.tmp/qa-change-geometry-release/timings.json`.

The latest warm-start sample meets its budget, but the first 100k-entry
directory scan does not. Together with the incomplete installer and native
DPI acceptance, this remains a candidate build.

The subsequent unboxed-arrow visual refinement is recorded separately in
`qa-windows.md`. It passed the 70-update scroll/geometry check (geometry
read P95 0.1 ms, synchronization P95 0.2 ms, drift 0 px) and the real
desktop regressions. The full table above was not re-measured for that
cosmetic build. Its measured predecessor is preserved as
`.tmp/qa-change-release/measured-build.exe` and
`.tmp/qa-change-release/measured-build-setup.exe`.

## Strict line-ending copy on Windows, December 7

The shared document service prepared a single-line replacement at row 420 in a 100,000-line file. Both inputs used CRLF throughout except for an LF immediately before the last line. Each preparation verified that the text edit contained the replacement and required no separator change. Two rounds reversed the order of the Release executables, with 200 samples per version.

| Preparation time | Previous | Updated |
|---|---:|---:|
| Median | 219.2 µs | 1.2 µs |
| P95 | 256.2 µs | 1.5 µs |

The measurement starts with both files registered and ends before applying the edit. It covers this distribution of line endings only. The implementation can still scan the full separator map to prove that a mixed document has become uniform. [Raw samples in nanoseconds](../.tmp/strict-segment-perf/comparison-ns.json) · [Benchmark source](../.tmp/strict-segment-perf/bench.rs)

The separate 100,000-line GPUI workspace regression exercised 80 edits and 280 scroll events across two rounds, reversing mapped and aligned view order. Input to test draw P95 ranged from 15.55 to 17.95 ms. The test clock advanced the 80 ms debounce. These results cover the workspace test renderer. [Raw workspace samples](../.tmp/strict-segment-perf/workspace.json)
