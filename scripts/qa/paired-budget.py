"""Verify measured Windows desktop budgets from paired-background.py receipts."""

import argparse
import json
import math
from pathlib import Path
import runpy

paired = runpy.run_path(str(Path(__file__).with_name("paired-background.py")))
ORDERS = [["tauri", "native"], ["native", "tauri"]]


def read_run(root, interactions, orders):
    name = "interactions" if interactions else "launch"
    directory = root / name
    summary = json.loads((directory / "summary.json").read_text(encoding="utf-8"))
    rows = [json.loads(line) for line in (directory / "samples.jsonl").read_text(encoding="utf-8").splitlines()]
    trials = 1 if interactions else 10
    sequence = [(arm, number, trial) for number, order in enumerate(orders, 1)
                for trial in range(1, trials + 1) for arm in order]
    if (summary["round_order"] != orders or summary["trials_per_arm_per_round"] != trials
            or [(r["arm"], r["round"], r["trial"]) for r in rows] != sequence
            or not summary["fixtures_verified"] or not summary["regular_settings_verified"]):
        raise ValueError(f"Incomplete or unmatched {name} trials")
    for row in rows:
        if interactions:
            session = row["interaction_session"]
            if not session["test_processes_reclaimed"]:
                raise ValueError("Incomplete interaction session")
            paired["check_interactions_data"](session["interactions"])
        elif not all(row[profile]["normal_shutdown"] for profile in ("fresh_profile", "reused_profile")):
            raise ValueError("Incomplete launch session")
    recomputed = paired["summarize_interactions" if interactions else "summarize"](rows)
    if recomputed != summary["results"]:
        raise ValueError(f"{name} summary differs from raw samples")
    return summary, rows


def evaluate(root, *, native_only=False):
    orders = [["native"], ["native"]] if native_only else ORDERS
    launch, rows = read_run(root, False, orders)
    interactions, _ = read_run(root, True, orders)
    for key in ("platform", "processor", "viewport", "scale", "font", "binary", "fixtures"):
        if launch[key] != interactions[key]:
            raise ValueError(f"Launch and interaction runs disagree on {key}")
    if (launch["viewport"], launch["scale"], launch["font"]) != ([960, 600], 1, ["Consolas", 13]):
        raise ValueError("Unexpected reference window or font")
    metrics = {arm: launch["results"][arm] | interactions["results"][arm] for arm in orders[0]}
    limits = {"reused_profile_ms": 1500, "open_10mib_ms": 400, "edit_to_paint_ms": 250,
              "scroll_handler_ms": 4}
    checks = {}
    for key, limit in limits.items():
        value = metrics["native"][key]["p95"]
        checks[key] = dict(p95=value, limit=limit, passed=0 <= value <= limit)
    rss = max(row["reused_profile"]["main_rss_bytes"] for row in rows if row["arm"] == "native") / 2**20
    checks["100k_main_rss_mib"] = dict(maximum=rss, limit=180, passed=0 < rss <= 180)
    if native_only:
        return dict(measured_desktop_passed=all(c["passed"] for c in checks.values()),
                    absolute=checks, binary=launch["binary"],
                    outside_scope=["Tauri A/B", "OS cold start", "backend comparison",
                                   "directory scans", "functional acceptance"])
    improvements = {}
    for key in ("fresh_profile_ms", "reused_profile_ms", "open_10mib_ms", "open_100k_ms",
                "edit_to_paint_ms", "100k_tree_private_mib"):
        old, new = (metrics[arm][key]["p95"] for arm in ORDERS[0])
        if not all(math.isfinite(x) and x > 0 for x in (old, new)):
            raise ValueError(f"Invalid P95 for {key}")
        improvements[key] = 100 * (1 - new / old)
    acceptable = all(value >= -5 for value in improvements.values())
    gain = max(improvements[key] for key in ("reused_profile_ms", "edit_to_paint_ms", "100k_tree_private_mib"))
    return dict(measured_desktop_passed=acceptable and gain >= 20 and all(c["passed"] for c in checks.values()),
                absolute=checks, p95_improvement_percent=improvements, binary=launch["binary"],
                outside_scope=["OS cold start", "backend comparison", "directory scans", "functional acceptance"])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path, help="Parent containing launch/ and interactions/")
    parser.add_argument("--native-only", action="store_true",
                        help="Check absolute budgets for two native-only rounds without claiming an A/B result")
    args = parser.parse_args()
    report = evaluate(args.root, native_only=args.native_only)
    print(json.dumps(report, indent=2))
    raise SystemExit(0 if report["measured_desktop_passed"] else 1)
