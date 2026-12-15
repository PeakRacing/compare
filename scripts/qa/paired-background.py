"""Repeat matched startup, open, memory, edit and scroll cases on Windows."""

import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import shutil
import statistics
import time
from uuid import uuid4

from background_desktop import background_process

WIDTH, HEIGHT = 960, 600
MARKERS = ("home-ready.json", "pair-ready.json", "error.json")


def digest(path):
    try:
        with path.open("rb") as stream:
            return hashlib.file_digest(stream, "sha256").hexdigest()
    except FileNotFoundError:
        return None


def observe(profile, name, process, timeout=12):
    marker = profile / (name + ".json")
    error = profile / "error.json"
    deadline = time.perf_counter() + timeout
    observed_ns = None
    while time.perf_counter() < deadline:
        if error.exists():
            try:
                details = error.read_text(encoding="utf-8")
            except (FileNotFoundError, PermissionError):
                pass
            else:
                raise RuntimeError(details)
        elif marker.exists():
            if observed_ns is None:
                observed_ns = time.perf_counter_ns()
            # A Windows rename can make the entry visible before the file
            # is available to open. Keep the first observation timestamp.
            try:
                contents = marker.read_text(encoding="utf-8")
            except (FileNotFoundError, PermissionError):
                pass
            else:
                return json.loads(contents), observed_ns
        try:
            status = process.wait(5)
        except TimeoutError:
            continue
        raise RuntimeError(f"PID {process.pid} exited {status:#x} before {name}")
    raise TimeoutError(f"PID {process.pid} timed out before {name}")


def dimensions(frame):
    if frame["viewport"] != [WIDTH, HEIGHT] or frame["scale"] != 1:
        raise RuntimeError(f"Unmatched test viewport: {frame}")


def frame_data(arm, process, mark, *, home):
    if arm == "tauri":
        frame, pair = {"pid": mark["pid"], **mark["data"]}, mark["data"]
    elif home:
        frame, pair = mark, None
    else:
        frame, pair = mark["frame"], mark["pair"]
    if frame["pid"] != process.pid:
        raise RuntimeError("Receipt came from a different process")
    dimensions(frame)
    return pair


def check_pair(arm, pair, workload):
    paths, prefixes, sizes, expected = workload
    if (pair["added"], pair["removed"]) != expected or pair["first_lines"] != prefixes:
        raise RuntimeError(f"Unexpected displayed comparison: {pair}")
    if arm == "native":
        if ([Path(name).resolve() for name in pair["paths"]] != paths or pair["bytes"] != sizes
                or not pair["aligned"] or pair["wrap"] or pair["font_size"] != 13):
            raise RuntimeError(f"Unexpected native display options: {pair}")
        if pair["projected"] != (expected[0] == 0):
            raise RuntimeError(f"Unexpected native projection: {pair}")
    else:
        if not all(any(path.name in title for title in pair["titles"]) for path in paths):
            raise RuntimeError(f"Unexpected Tauri documents: {pair}")
        if pair["fonts"] != [["Consolas", "13px"]] * 2:
            raise RuntimeError(f"Unexpected Tauri editor font: {pair['fonts']}")


def check_interactions(mark, process):
    if mark["pid"] != process.pid:
        raise RuntimeError("Interaction receipt came from a different process")
    return check_interactions_data(mark["data"])


def check_interactions_data(result):
    edits, scrolls = result["edits"], result["scrolls"]
    if not result["text_restored"] or len(edits) != 20 or len(scrolls) != 70:
        raise RuntimeError("Expected 20 edits, 70 scrolls and restored source text")
    left, right = result["initial_versions"]
    for index, edit in enumerate(edits, 1):
        if edit["versions"] != [left + index, right] or edit["changed_lines"] != 1030 + index % 2:
            raise RuntimeError(f"Unexpected edit version or difference at step {index}: {edit}")
        if not math.isfinite(edit["to_paint_ms"]) or edit["to_paint_ms"] <= 0:
            raise RuntimeError(f"Invalid edit time at step {index}: {edit}")
    for index, scroll in enumerate(scrolls):
        source, target = scroll["rows"]
        elapsed, handler = scroll["to_paint_ms"], scroll["handler_ms"]
        if (not all(math.isfinite(value) for value in (source, target, elapsed, handler))
                or abs(source - target) > 0.15 or handler < 0 or elapsed <= 0):
            raise RuntimeError(f"Invalid synchronized scroll at step {index + 1}: {scroll}")
        if index and any(abs(after - before - 4) > 0.15
                         for after, before in zip(scroll["rows"], scrolls[index - 1]["rows"])):
            raise RuntimeError(f"Scroll {index + 1} did not advance four rows")
    return result


def tick_ms(start, end):
    return (end - start) / 1_000_000


def close_cleanly(process, title):
    process.close_main_window(title)
    if process.wait(8000) != 0:
        raise RuntimeError(f"PID {process.pid} failed normal shutdown")
    await_reclaimed(process)


def await_reclaimed(process):
    deadline = time.perf_counter() + 6
    while time.perf_counter() < deadline:
        if not process.process_ids():
            return
        time.sleep(0.02)
    raise RuntimeError("Processes remained in the test job")


def run_session(arm, exe, profile, environment, workload, *, memory, interactions=False):
    paths = workload[0]
    with background_process([exe], cwd=profile, environment=environment) as process:
        mark, home_ns = observe(profile, "home-ready", process)
        frame_data(arm, process, mark, home=True)
        home = {
            "start_ns": process.started_ns, "observed_ns": home_ns,
            "ms": tick_ms(process.started_ns, home_ns), "receipt": mark,
        }
        # Use the same idle interval before either app's normal CLI handoff.
        time.sleep(0.12)
        with process.launch([exe, *paths], cwd=profile, environment=environment) as child:
            mark, pair_ns = observe(profile, "pair-ready", process)
            if child.wait(6000) != 0:
                raise RuntimeError("Secondary process failed")
            pair_data = frame_data(arm, process, mark, home=False)
            check_pair(arm, pair_data, workload)
            opened = {
                "start_ns": child.started_ns, "observed_ns": pair_ns,
                "app_reported_ms": pair_data["compare_ms"],
                "ms": tick_ms(child.started_ns, pair_ns), "receipt": mark,
            }
        result = {"home": home, "open": opened}
        if memory:
            time.sleep(0.30)
            members = process.memory()
            main = next(row for row in members if row["pid"] == process.pid)
            result.update({
                "processes": members, "main_rss_bytes": main["rss_bytes"],
                "tree_private_bytes": sum(row["private_bytes"] for row in members),
            })
        if interactions:
            mark, _ = observe(profile, "interactions-ready", process, timeout=45)
            result["interactions"] = check_interactions(mark, process)
            # The service tracks written versions, so restored text can
            # still trigger a save prompt. Reap only this disposable job.
            process.reclaim()
            if process.wait(8000) != 1:
                raise RuntimeError(f"PID {process.pid} did not exit via the test job")
            await_reclaimed(process)
            result["test_processes_reclaimed"] = True
        else:
            close_cleanly(process, "Compare" if arm == "native" else "CodeComparison")
            result["normal_shutdown"] = True
        return result


def prepare_profile(arm, profile):
    profile.mkdir()
    env = dict(os.environ, TEMP=str(profile), TMP=str(profile))
    env.pop("WEBVIEW2_USER_DATA_FOLDER", None)
    env.pop("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS", None)
    env.pop("CCMP_QA_INTERACTIONS", None)
    if arm == "tauri":
        env["CCMP_TAURI_QA_DIR"] = str(profile)
    else:
        env["CCMP_NATIVE_QA_DIR"] = str(profile)
        settings = {
            "language": "en", "theme": "light",
            "window": {"x": 0, "y": 0, "width": WIDTH, "height": HEIGHT, "maximized": False},
            "text": {"alignChanges": True, "wrap": False, "fontSize": 13,
                     "syntaxHighlight": False, "inlineChanges": False},
        }
        (profile / "settings.json").write_text(json.dumps(settings), encoding="utf-8")
    return env


def iteration(arm, exe, profile, large, hundred, *, interactions=False):
    env = prepare_profile(arm, profile)
    if interactions:
        env["CCMP_QA_INTERACTIONS"] = "1"
        return {"interaction_session": run_session(
            arm, exe, profile, env, hundred, memory=False, interactions=True,
        )}
    cold = run_session(arm, exe, profile, env, large, memory=False)
    if arm == "tauri" and not (profile / "profile" / ".window-state.json").is_file():
        raise RuntimeError("Tauri did not save the isolated window state")
    for name in MARKERS:
        (profile / name).unlink(missing_ok=True)
    warm = run_session(arm, exe, profile, env, hundred, memory=True)
    return {"fresh_profile": cold, "reused_profile": warm}


def statistics_for(values):
    return {
        "count": len(values), "median": statistics.median(values),
        "p95": sorted(values)[math.ceil(len(values) * .95) - 1],
    }


def summarize(raw):
    fields = {
        "fresh_profile_ms": lambda row: row["fresh_profile"]["home"]["ms"],
        "reused_profile_ms": lambda row: row["reused_profile"]["home"]["ms"],
        "open_10mib_ms": lambda row: row["fresh_profile"]["open"]["ms"],
        "open_100k_ms": lambda row: row["reused_profile"]["open"]["ms"],
        "100k_app_reported_ms": lambda row: row["reused_profile"]["open"]["app_reported_ms"],
        "100k_main_rss_mib": lambda row: row["reused_profile"]["main_rss_bytes"] / 2**20,
        "100k_tree_private_mib": lambda row: row["reused_profile"]["tree_private_bytes"] / 2**20,
    }
    return {
        arm: {key: statistics_for([get(row) for row in raw if row["arm"] == arm])
              for key, get in fields.items()}
        for arm in dict.fromkeys(row["arm"] for row in raw)
    }


def summarize_interactions(raw):
    results = {}
    for arm in dict.fromkeys(row["arm"] for row in raw):
        runs = [row["interaction_session"]["interactions"] for row in raw if row["arm"] == arm]
        edits = [sample for run in runs for sample in run["edits"]]
        scrolls = [sample for run in runs for sample in run["scrolls"]]
        results[arm] = {
            "edit_to_paint_ms": statistics_for([sample["to_paint_ms"] for sample in edits]),
            "edit_compare_ms": statistics_for([sample["compare_ms"] for sample in edits]),
            "scroll_handler_ms": statistics_for([sample["handler_ms"] for sample in scrolls]),
            "scroll_to_paint_ms": statistics_for([sample["to_paint_ms"] for sample in scrolls]),
        }
    return results


def fixture(root, names, counts):
    paths = [(root / name).resolve(strict=True) for name in names]
    texts = [path.read_text(encoding="utf-8") for path in paths]
    return paths, [text.split("\n", 1)[0][:128] for text in texts], \
        [len(text.encode("utf-8")) for text in texts], counts


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tauri", type=Path, help="Optional historical Tauri QA executable for A/B runs")
    for name in ("native", "fixtures", "output"):
        parser.add_argument("--" + name, type=Path, required=True)
    parser.add_argument("--trials", type=int, help="Per application per round (10 startup or 1 interaction by default)")
    parser.add_argument("--interactions", action="store_true", help="Measure 20 edits and 70 scrolls per trial")
    parser.add_argument("--retain-webview-cache", action="store_true",
                        help="Leave trial caches in the output directory for separate cleanup")
    args = parser.parse_args()
    trials = args.trials if args.trials is not None else (1 if args.interactions else 10)
    if trials <= 0:
        parser.error("--trials must be positive")
    arms = ("tauri", "native") if args.tauri else ("native",)
    apps = {arm: getattr(args, arm).resolve(strict=True) for arm in arms}
    binaries = {arm: {"path": str(exe), "sha256": digest(exe),
                      "qa_binary_bytes": exe.stat().st_size} for arm, exe in apps.items()}
    fixtures = args.fixtures.resolve(strict=True)
    large = fixture(fixtures, ("left-65536-160.txt", "empty.txt"), (0, 65536))
    hundred = fixture(fixtures, ("left-100000-32.txt", "right-100000-32.txt"), (1030, 1030))
    if large[2] != [10 * 2**20, 0] or hundred[2] != [3200000, 3207210]:
        raise ValueError("Input sizes differ from the fixed samples")
    hashes = {str(path): digest(path) for path in large[0] + hundred[0]}
    appdata = Path(os.environ["APPDATA"])
    user_profiles = [appdata / "dev.codecomparison.app/.window-state.json",
                     appdata / "CodeComparison/Native/settings.json"]
    user_hashes = [digest(path) for path in user_profiles]
    output = args.output.resolve()
    output.mkdir(parents=True)
    receipts = output / "samples.jsonl"
    raw = []
    orders = (arms, arms[::-1])
    with receipts.open("w", encoding="utf-8") as stream:
        for round_id, order in enumerate(orders, 1):
            for index in range(1, trials + 1):
                for arm in order:
                    profile = output / ("ccmp-qa-" + uuid4().hex)
                    result = {"arm": arm, "round": round_id, "trial": index, "profile": profile.name}
                    try:
                        result.update(iteration(arm, apps[arm], profile, large, hundred, interactions=args.interactions))
                    except Exception as error:
                        result["error"] = f"{type(error).__name__}: {error}"
                        stream.write(json.dumps(result) + "\n")
                        raise
                    raw.append(result)
                    stream.write(json.dumps(result) + "\n")
                    stream.flush()
                    # Both sessions have closed and their process trees were
                    # reclaimed. Keep the receipts, discard this trial's
                    # private WebView cache before creating the next one.
                    cache = profile / "profile" / "EBWebView"
                    if not args.retain_webview_cache and arm == "tauri" and cache.is_dir():
                        if cache.resolve() != output / profile.name / "profile" / "EBWebView":
                            raise RuntimeError(f"Unexpected WebView cache location: {cache}")
                        shutil.rmtree(cache)
                    print(f"Round {round_id} trial {index} {arm} passed", flush=True)
    if hashes != {name: digest(Path(name)) for name in hashes}:
        raise RuntimeError("Fixture bytes changed")
    if any(digest(exe) != binaries[arm]["sha256"] for arm, exe in apps.items()):
        raise RuntimeError("Benchmark executable changed during the run")
    if user_hashes != [digest(path) for path in user_profiles]:
        raise RuntimeError("Regular settings changed during the run")
    summary = {
        "platform": platform.platform(), "processor": os.environ.get("PROCESSOR_IDENTIFIER"),
        "viewport": [WIDTH, HEIGHT], "scale": 1, "font": ["Consolas", 13],
        "binary": binaries,
        "fixtures": hashes, "round_order": orders, "trials_per_arm_per_round": trials,
        "fixtures_verified": True, "regular_settings_verified": True,
    }
    if args.interactions:
        summary.update({
            "scope": "Background Win32 desktop; input transaction through a painted comparison frame",
            "edit_per_trial": 20, "scroll_per_trial": 70,
            "results": summarize_interactions(raw),
        })
    else:
        summary.update({
            "memory_settle_ms": 300,
            "scope": "Background Win32 desktop; fresh and reused application profiles; OS cache retained",
            "app_reported_time_scope": {
                "tauri": "File registration and comparison in open_pair",
                "native": "Comparison after file registration in compare_pair",
            },
            "results": summarize(raw),
        })
    (output / "summary.json").write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(summary["results"]))


if __name__ == "__main__":
    main()
