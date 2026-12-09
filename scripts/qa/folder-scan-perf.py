"""Time the Release scan_perf example on the Windows folder comparison fixtures."""

import argparse
from contextlib import nullcontext
import hashlib
import json
import math
from pathlib import Path
import re
import statistics
import subprocess
from tempfile import TemporaryDirectory


def fixture_roots(fixtures, count, flat=False):
    prefix = "flat" if flat else "folder"
    return [fixtures / f"{prefix}-{count}-{side}" for side in ("left", "right")]


def prepare_pair(fixtures, count, *, verify_only=False, flat=False):
    roots = fixture_roots(fixtures, count, flat)
    for side, root in enumerate(roots):
        for start in range(0, count, 200):
            directory = root if flat else root / str(start)
            if not verify_only:
                directory.mkdir(parents=True, exist_ok=True)
            for index in range(200):
                # Same names and bytes as perf-windows.mjs, one change per group.
                if flat:
                    path = directory / f"source-{start + index:05}.txt"
                    data = b"one\n" if side == 1 and index == 0 else b"two\n"
                else:
                    path = directory / f"{index}.txt"
                    data = f"{index + int(side == 1 and index == 0)}\n".encode("ascii")
                if verify_only:
                    if path.read_bytes() != data:
                        raise ValueError(f"Unexpected fixture contents in {path}")
                else:
                    try:
                        with path.open("xb") as sample:
                            sample.write(data)
                    except FileExistsError:
                        if path.read_bytes() != data:
                            raise ValueError(f"Unexpected fixture contents in {path}")
    return roots


def measure_batch(binary, roots, count, stages, preview=False, flat=False):
    expected_rows = 1 + count + (0 if flat else count // 200)
    result = subprocess.run(
        [binary, *(["--stages"] if stages else []), *(["--preview"] if preview else []), *roots],
        check=True, stdout=subprocess.PIPE, text=True,
    )
    rows = re.findall(r"^(\d+) rows, (\d+) ms$", result.stdout, re.MULTILINE)
    if len(rows) != 3 or any(int(size) != expected_rows for size, _ in rows):
        raise ValueError(f"Unexpected scan result for {roots}: {result.stdout}")
    samples = [int(elapsed) for _, elapsed in rows]
    stage_samples = []
    if stages:
        details = re.findall(
            r"^stage_us walk=(\d+) build=(\d+) compare=(\d+) index=(\d+) files=(\d+) modified=(\d+)$",
            result.stdout, re.MULTILINE,
        )
        if len(details) != len(rows):
            raise ValueError(f"Missing scan stages: {result.stdout}")
        for (_, elapsed), detail in zip(rows, details):
            walk, build, compare, index, files, modified = map(int, detail)
            times = dict(walk=walk, build=build, compare=compare, index=index)
            if files != count or modified != count // 200:
                raise ValueError(f"Unexpected file counts in {detail}")
            # Stages truncate independently to microseconds; totals truncate to ms.
            if not -3 <= sum(times.values()) - int(elapsed) * 1000 < 1000:
                raise ValueError(f"Inconsistent stage and total timings: {detail}, {elapsed} ms")
            stage_samples.append(times)
    if preview:
        groups = re.split(r"^\d+ rows, \d+ ms$", result.stdout, flags=re.MULTILINE)[1:]
        for times, group in zip(stage_samples, groups, strict=True):
            updates = [(int(us), int(rows), int(known)) for us, rows, known in re.findall(
                r"^preview_us=(\d+) rows=(\d+) confirmed=(\d+)$", group, re.MULTILINE
            )]
            expected_page = min(256, count if flat else count // 200)
            if (len(updates) < 2 or updates[0][2] != 0
                    or any(rows != expected_page or not 0 <= known <= rows for _, rows, known in updates)
                    or any(now[0] < prev[0] or now[2] <= prev[2] for prev, now in zip(updates, updates[1:]))):
                raise ValueError(f"Invalid root updates: {updates}")
            times["opening_page_us"] = updates[0][0]
            times["first_confirmed_us"] = updates[1][0]
            times["first_confirmed_rows"] = updates[1][2]
            if flat:
                sixteen = next((us for us, _, known in updates if known >= 16), None)
                if sixteen is None:
                    raise ValueError(f"Flat fixture never published 16 confirmed rows: {updates}")
                times["sixteen_confirmed_us"] = sixteen
    return samples, stage_samples


def summarize(samples, stage_samples, count, warmup, flat=False):
    warm = samples[warmup:]
    case = {
        "rows_including_root": 1 + count + (0 if flat else count // 200),
        "first_ms": samples[0],
        "subsequent_ms": warm,
        "median_ms": statistics.median(warm),
        "p95_ms": sorted(warm)[math.ceil(0.95 * len(warm)) - 1],
    }
    if warmup > 1:
        case["warmup_ms"] = samples[:warmup]
    if stage_samples:
        case["stage_samples_us"] = stage_samples
        if "first_confirmed_us" in stage_samples[0]:
            confirmed = sorted(s["first_confirmed_us"] for s in stage_samples[warmup:])
            case["first_confirmed_median_us"] = statistics.median(confirmed)
            case["first_confirmed_p95_us"] = confirmed[math.ceil(0.95 * len(confirmed)) - 1]
            if flat:
                sixteen = sorted(s["sixteen_confirmed_us"] for s in stage_samples[warmup:])
                case["sixteen_confirmed_median_us"] = statistics.median(sixteen)
                case["sixteen_confirmed_p95_us"] = sixteen[math.ceil(0.95 * len(sixteen)) - 1]
    return case


def measure(binaries, roots, count, stages, preview=False, flat=False):
    timings = {label: ([], []) for label in binaries}
    paired = len(binaries) == 2
    for cycle in range(5 if paired else 4):
        order = list(binaries)
        if cycle % 2:
            order.reverse()
        for label in order:
            elapsed, details = measure_batch(binaries[label], roots, count, stages, preview, flat)
            samples, stage_samples = timings[label]
            samples.extend(elapsed)
            stage_samples.extend(details)
    warmup = 3 if paired else 1
    results = {label: summarize(*data, count, warmup, flat) for label, data in timings.items()}
    return results if paired else results["candidate"]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True, help="Built scan_perf executable")
    parser.add_argument("--baseline", type=Path, help="Interleave the candidate with an earlier scan_perf build")
    parser.add_argument("--candidate-first", action="store_true", help="Start the paired run with the candidate")
    parser.add_argument("--fixtures", type=Path, help="Retain samples in this directory; by default use a temporary directory beside the report")
    parser.add_argument("--output", type=Path, required=True, help="JSON measurement report")
    parser.add_argument("--stages", action="store_true", help="Record four scan stages and check change counts")
    parser.add_argument("--preview", action="store_true", help="Time the opening page and confirmed file or directory states")
    parser.add_argument("--flat", action="store_true", help="Place all files directly in each root")
    parser.add_argument("--files", type=int, choices=(10_000, 100_000), help="Run only this many files per side")
    parser.add_argument("--reuse", action="store_true", help="Scan existing samples before verifying their bytes; never write to them")
    args = parser.parse_args()
    if args.reuse and args.fixtures is None:
        parser.error("--reuse requires --fixtures")
    binary = args.binary.resolve(strict=True)
    binaries = {"baseline": args.baseline.resolve(strict=True)} if args.baseline else {}
    binaries["candidate"] = binary
    if args.candidate_first:
        if not args.baseline:
            parser.error("--candidate-first requires --baseline")
        binaries = dict(reversed(list(binaries.items())))
    args.output.parent.mkdir(parents=True, exist_ok=True)
    location = (nullcontext(args.fixtures) if args.fixtures is not None
                else TemporaryDirectory(prefix="folder-scan-", dir=args.output.parent))
    with location as directory:
        fixtures = Path(directory).resolve()
        cases = {}
        for count in ([args.files] if args.files else (10_000, 100_000)):
            roots = (fixture_roots(fixtures, count, args.flat) if args.reuse
                     else prepare_pair(fixtures, count, flat=args.flat))
            cases[count] = measure(binaries, roots, count, stages=args.stages or args.preview or bool(args.baseline),
                                   preview=args.preview, flat=args.flat)
            prepare_pair(fixtures, count, verify_only=True, flat=args.flat)
    report = {
        "binary_sha256": hashlib.sha256(binary.read_bytes()).hexdigest(),
        "fixtures": str(fixtures),
        "temporary_fixtures": args.fixtures is None,
        "layout": "flat" if args.flat else "nested",
        "verified_after_measurement": True,
        "timing": "Rust full content scan only, OS cache not flushed, first scan then eleven repeats",
        "cases": cases,
    }
    if args.baseline:
        report["first_binary"] = next(iter(binaries))
        report["baseline_sha256"] = hashlib.sha256(binaries["baseline"].read_bytes()).hexdigest()
        report["timing"] = "Alternating baseline/candidate order per batch of three full scans; OS cache not flushed. First batch per binary excluded, then twelve samples per binary."
    args.output.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
