# Performance budgets

Measured on the development machine (Windows, release build). Numbers are
budgets, not guarantees; CI tracks the engine benchmarks and fails on large
regressions once the harness is wired up.

| Scenario | Budget |
| --- | --- |
| Cold start to usable window | ≤ 3.0 s |
| Warm start | ≤ 1.5 s |
| 10k-line pair diff | ≤ 50 ms |
| 100k-line pair diff | ≤ 350 ms |
| Edit re-diff (typical chunk) | ≤ 30 ms median / ≤ 250 ms p95 |
| Open 10 MiB file | ≤ 400 ms |
| 10k-entry folder comparison (warm) | ≤ 1.5 s |
| 10k-entry folder comparison (cold) | ≤ 4 s |
| 100k-entry folder comparison | ≤ 8 s |
| Scroll with sync (60 fps) | ≤ 4 ms per sync update |
| RSS, 100k-line pair | ≤ 180 MB |
| Installer size | ≤ 20 MB Win / 30 MB mac / 35 MB Linux |
| Runtime network access | zero |

## How to measure

```powershell
cargo bench -p ccmp-core
```

The `pair_1000`, `pair_10000` and `pair_100000` groups cover synthetic files
with a 1% line mutation rate. UI timings are shown in the toolbar (`ms` field)
and are logged to the browser console in dev builds.

## Measured (Windows, release build)

| Scenario | Result | Budget |
| --- | --- | --- |
| Portable executable size | 15.3 MB | ≤ 20 MB |
| Cold launch → 100k-line pair diff rendered | 1.34 s | ≤ 3.0 s |
| 100k-line pair diff (backend, 1% mutations) | 301 ms | ≤ 350 ms |
| RSS after 100k-line pair load | 44 MB | ≤ 180 MB |
| Engine bench, 1k / 10k / 100k lines | 0.10 / 1.5 / 116 ms | 50 / 350 ms (10k/100k) |
| NSIS installer size (Windows x64) | 4.21 MB | ≤ 20 MB |

Measured with `target/release/codecomparison.exe` on 2026-11-01, Windows 11,
100 000-line synthetic files (3.33 MiB each, every 97th line changed). The
launch figure is wall time from `Start-Process` to the diff summary appearing
in the toolbar, including WebView2 startup, file IO, decode, diff and first
render. The NSIS installer is produced by `npm run tauri build`; a silent
install was verified (install → launch → uninstall).
