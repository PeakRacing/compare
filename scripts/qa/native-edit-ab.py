"""Compare two Windows Release GPUI test binaries without opening a window."""

import argparse
import hashlib
import json
import math
import os
import statistics
import subprocess
from pathlib import Path


def sha256(path):
    digest = hashlib.sha256()
    with path.open("rb") as source:
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("before", "after", "fixtures", "output"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    args = parser.parse_args()
    bins = {name: getattr(args, name).resolve(strict=True) for name in ("before", "after")}
    fixtures = args.fixtures.resolve(strict=True)
    paths = [fixtures / f"{side}-100000-32.txt" for side in ("left", "right")]
    hashes = {p.name: sha256(p) for p in paths}
    out = args.output.resolve()
    out.mkdir(parents=True, exist_ok=False)
    samples = {name: {} for name in bins}
    metrics = {
        "backend_ms": ("edit", "diff_service_ms_whole", 20),
        "input_to_test_draw_ms": ("edit", "input_to_draw_excluding_real_debounce_ms", 20),
        "scroll_handler_ms": ("scroll", "sync_handler_ms", 70),
        "scroll_test_draw_ms": ("scroll", "test_draw_ms", 70),
    }
    order = ("before", "after", "after", "before")
    workload = None
    for index, name in enumerate(order, start=1):
        raw = out / f"{index}-{name}.json"
        env = dict(os.environ, CCMP_NATIVE_BENCH_FIXTURES=str(fixtures), CCMP_NATIVE_BENCH_OUTPUT=str(raw))
        with raw.with_suffix(".log").open("wb") as log:
            subprocess.run([str(bins[name]), "--exact", "workspace_tests::perf::native_text_headless_perf",
                            "--ignored", "--nocapture", "--test-threads=1"],
                           env=env, stdout=log, stderr=subprocess.STDOUT, check=True)
        run = json.loads(raw.read_text(encoding="utf-8"))
        if workload is None:
            workload = run["workload"]
        if run["workload"] != workload or len(run["rounds"]) != 2:
            raise ValueError(f"Workload or round count differs in {raw}")
        for rnd in run["rounds"]:
            for mode in ("mapped", "aligned"):
                dest = samples[name].setdefault(mode, {})
                for metric, (part, key, expected) in metrics.items():
                    values = rnd["measurements"][mode][part][key]["samples"]
                    if len(values) != expected or not all(math.isfinite(v) and v >= 0 for v in values):
                        raise ValueError(f"Invalid {mode} {metric} samples in {raw}")
                    dest.setdefault(metric, []).extend(values)
    if hashes != {p.name: sha256(p) for p in paths}:
        raise ValueError("Fixture bytes changed during measurement")

    for modes in samples.values():
        for group in modes.values():
            for metric, values in group.items():
                group[metric] = {
                    "count": len(values),
                    "median": statistics.median(values),
                    "p95": sorted(values)[math.ceil(len(values) * 0.95) - 1],
                }
    report = {"platform": run["platform"], "workload": workload, "run_order": order,
              "fixture_sha256": hashes, "binaries": {k: {"path": str(p), "sha256": sha256(p)} for k, p in bins.items()},
              "timings": samples}
    (out / "summary.json").write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8")
    print(out / "summary.json")


if __name__ == "__main__":
    main()
