"""Measure one desktop launch per actual Windows kernel boot, without rebooting."""

import argparse
import json
import math
from pathlib import Path
import runpy
import subprocess

from background_desktop import background_process


paired = runpy.run_path(str(Path(__file__).with_name("paired-background.py")))


def boot_record():
    # The System log can rotate away the last kernel start event on a
    # long-running machine. WMI retains the current boot time independently.
    query = (
        "$ErrorActionPreference='Stop'; [Console]::OutputEncoding=[Text.Encoding]::UTF8; "
        "$os=Get-CimInstance Win32_OperatingSystem -OperationTimeoutSec 10; "
        "$utc=$os.LastBootUpTime.ToUniversalTime(); "
        "@{computer=$os.CSName;start=$utc.ToString('o');record=$utc.Ticks} | ConvertTo-Json -Compress"
    )
    return json.loads(subprocess.check_output(
        ["powershell.exe", "-NoProfile", "-NonInteractive", "-Command", query], timeout=20
    ).decode("utf-8-sig"))


def prepare(root, tauri, native):
    binaries = {}
    for arm, path in (("tauri", tauri), ("native", native)):
        path = path.resolve(strict=True)
        binaries[arm] = {"path": str(path), "sha256": paired["digest"](path)}
    manifest = {"boot": boot_record(), "binary": binaries}
    root.mkdir(parents=True, exist_ok=False)
    (root / "plan.json").write_text(json.dumps(manifest, indent=2), encoding="utf-8")


def measure(root, arm):
    plan = json.loads((root / "plan.json").read_text(encoding="utf-8"))
    boot = boot_record()
    if boot["computer"] != plan["boot"]["computer"] or boot["start"] <= plan["boot"]["start"]:
        raise ValueError("A later kernel boot on the preparation machine is required")
    # Both arms share this exclusive claim. Even a failed launch warms the cache.
    trial = root / f"boot-{boot['record']}"
    trial.mkdir()
    (trial / "attempt.json").write_text(json.dumps({"arm": arm, "boot": boot}), encoding="utf-8")
    binary = plan["binary"][arm]
    exe = Path(binary["path"])
    profile = trial / "profile"
    environment = paired["prepare_profile"](arm, profile)
    with background_process([exe], cwd=profile, environment=environment) as process:
        mark, observed = paired["observe"](profile, "home-ready", process)
        paired["frame_data"](arm, process, mark, home=True)
        ms = paired["tick_ms"](process.started_ns, observed)
        paired["close_cleanly"](process)
    # Hash after timing to avoid pre-reading the executable on the measured boot.
    if paired["digest"](exe) != binary["sha256"]:
        raise ValueError("Executable differs from the prepared binary")
    result = dict(arm=arm, boot=boot, binary=binary, ms=ms, home=mark)
    (trial / "result.json").write_text(json.dumps(result, indent=2), encoding="utf-8")
    print(f"{arm}: {ms:.2f} ms")


def summary(root):
    plan = json.loads((root / "plan.json").read_text(encoding="utf-8"))
    samples = {arm: [] for arm in plan["binary"]}
    unfinished = []
    for trial in sorted(root.glob("boot-*")):
        result_path = trial / "result.json"
        if not result_path.exists():
            unfinished.append(trial.name)
            continue
        row = json.loads(result_path.read_text(encoding="utf-8"))
        attempt = json.loads((trial / "attempt.json").read_text(encoding="utf-8"))
        arm, boot = row["arm"], row["boot"]
        if (arm not in samples or attempt != {"arm": arm, "boot": boot}
                or trial.name != f"boot-{boot['record']}"
                or boot["computer"] != plan["boot"]["computer"]
                or boot["record"] <= plan["boot"]["record"]
                or row["binary"] != plan["binary"][arm]
                or not math.isfinite(row["ms"]) or row["ms"] <= 0):
            raise ValueError(f"Invalid cold-start receipt: {result_path}")
        samples[arm].append(row["ms"])
    return {
        "milliseconds": {arm: paired["statistics_for"](times) if times else {"count": 0}
                         for arm, times in samples.items()},
        "attempts_without_result": unfinished,
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    setup = commands.add_parser("prepare")
    setup.add_argument("root", type=Path)
    setup.add_argument("tauri", type=Path)
    setup.add_argument("native", type=Path)
    sample = commands.add_parser("measure")
    sample.add_argument("root", type=Path)
    sample.add_argument("arm", choices=("tauri", "native"))
    commands.add_parser("summary").add_argument("root", type=Path)
    args = parser.parse_args()
    if args.command == "prepare":
        prepare(args.root.resolve(), args.tauri, args.native)
    elif args.command == "measure":
        measure(args.root.resolve(), args.arm)
    else:
        print(json.dumps(summary(args.root.resolve()), indent=2))
