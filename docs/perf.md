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
