"""Validate the fixed pair_perf workload and enforce initial comparison budgets."""

import argparse
import json
import math
from pathlib import Path

BUDGETS = {
    "open_10000": ([320000, 320721], 50),
    "open_100000": ([3200000, 3207210], 350),
}


def evaluate(rows):
    checks = {}
    for scenario, (sizes, limit) in BUDGETS.items():
        row, = [item for item in rows if item["scenario"] == scenario]
        if row["operation"] != "decode_and_register" or row["input_bytes"] != sizes:
            raise ValueError(f"Unexpected inputs for {scenario}")
        samples = row["compare"]["samples_ms"]
        if len(samples) != 20 or not all(math.isfinite(v) and v > 0 for v in samples):
            raise ValueError(f"Missing or invalid samples for {scenario}")
        p95 = sorted(samples)[math.ceil(0.95 * len(samples)) - 1]
        if not math.isclose(p95, row["compare"]["p95_ms"]):
            raise ValueError(f"P95 differs from raw samples for {scenario}")
        checks[scenario] = {"p95_ms": p95, "limit_ms": limit, "passed": p95 <= limit}
    return checks


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("report", type=Path)
    checks = evaluate(json.loads(parser.parse_args().report.read_bytes()))
    print(json.dumps(checks, indent=2))
    raise SystemExit(0 if all(check["passed"] for check in checks.values()) else 1)
