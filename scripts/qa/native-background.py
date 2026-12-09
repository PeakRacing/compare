"""Exercise the full Windows GPUI workbench without using the input desktop."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import time
from uuid import uuid4
from zipfile import ZipFile

from background_desktop import background_process, checked, close_handle, open_process, wait_handle


def sha256(path):
    try:
        with path.open("rb") as source:
            return hashlib.file_digest(source, "sha256").hexdigest()
    except FileNotFoundError:
        return None


def read_marker(profile, name, process, timeout=12):
    deadline = time.perf_counter() + timeout
    marker = profile / (name + ".json")
    error = profile / "error.json"
    while time.perf_counter() < deadline:
        try:
            if error.exists():
                raise RuntimeError(error.read_text(encoding="utf-8"))
            if marker.exists():
                return json.loads(marker.read_text(encoding="utf-8"))
        except PermissionError:
            # Windows may expose the renamed marker before the handle closes.
            pass
        try:
            status = process.wait(16)
        except TimeoutError:
            continue
        raise RuntimeError(f"GPUI exited with {status:#x} while waiting for {name}")
    raise TimeoutError(f"GPUI did not publish {name} within {timeout} seconds")


def wait_recents(profile, process, matches):
    deadline = time.perf_counter() + 3
    recents = []
    while time.perf_counter() < deadline:
        settings = json.loads((profile / "settings.json").read_text(encoding="utf-8"))
        recents = settings.get("recent", [])
        if matches(recents):
            return recents
        try:
            status = process.wait(25)
        except TimeoutError:
            continue
        raise RuntimeError(f"GPUI exited with {status:#x} while saving the disposable profile")
    raise TimeoutError(f"Unexpected recent comparisons: {recents}")


def recent_paths(recent):
    return [Path(path).resolve() for path in recent["paths"]]


def create_profile(root, aligned, *, inline_changes=None, theme="light", syntax_highlight=False, language="en"):
    profile = root / ("ccmp-qa-" + uuid4().hex)
    profile.mkdir(parents=True)
    settings = {
        "language": language,
        "theme": theme,
        "window": {"x": 0, "y": 0, "width": 960, "height": 600, "maximized": False},
        "text": {"alignChanges": aligned, "wrap": False, "fontSize": 13,
                 "syntaxHighlight": syntax_highlight},
    }
    if inline_changes is not None:
        settings["text"]["inlineChanges"] = inline_changes
    (profile / "settings.json").write_text(json.dumps(settings), encoding="utf-8")
    environment = dict(os.environ, CCMP_NATIVE_QA_DIR=str(profile), TEMP=str(profile), TMP=str(profile))
    return profile, environment


def run_case(executable, root, paths, *, aligned, projected, forwarded, changes):
    profile, environment = create_profile(root, aligned)
    texts = [path.read_text(encoding="utf-8") for path in paths]
    handles = []
    result = {"display_alignment": aligned, "launch": "forwarded" if forwarded else "process arguments"}
    try:
        start = time.perf_counter()
        command = [executable] if forwarded else [executable, *paths]
        with background_process(command, cwd=profile, environment=environment) as process:
            if forwarded:
                result["home"] = read_marker(profile, "home-ready", process)
                assert result["home"]["pid"] == process.pid
                result["process_to_home_observed_ms"] = (time.perf_counter() - start) * 1000
                start = time.perf_counter()
                with background_process([executable, *paths], cwd=profile, environment=environment) as sender:
                    assert sender.pid != process.pid
                    assert sender.wait(6000) == 0, "secondary process failed to forward the comparison"
                    result["secondary_pid"] = sender.pid
            marker = read_marker(profile, "pair-ready", process)
            result["launch_to_pair_observed_ms"] = (time.perf_counter() - start) * 1000
            result.update(marker)
            frame, pair = marker["frame"], marker["pair"]
            assert frame["pid"] == process.pid and min(frame["viewport"]) > 0
            assert pair["aligned"] == aligned and not pair["wrap"] and pair["font_size"] == 13
            assert pair["projected"] == projected
            assert [Path(path).resolve() for path in pair["paths"]] == paths
            assert pair["bytes"] == [len(text.encode("utf-8")) for text in texts]
            assert pair["line_counts"] == [text.count("\n") + 1 for text in texts]
            assert pair["first_lines"] == [text.split("\n", 1)[0][:128] for text in texts]
            assert (pair["added"], pair["removed"]) == changes, pair
            processes = process.memory()
            assert any(entry["pid"] == process.pid for entry in processes)
            result["processes"] = processes
            result["tree_private_bytes"] = sum(entry["private_bytes"] for entry in processes)
            for entry in processes:
                handles.append(checked(open_process(0x100000, False, entry["pid"])))
            wait_recents(profile, process, lambda items: any(recent_paths(item) == paths for item in items))
            result["isolated_recent_saved"] = True
        assert all(wait_handle(handle, 5000) == 0 for handle in handles), "test job retained a process"
        result["sampled_processes_reclaimed"] = True
        return result
    finally:
        for handle in handles:
            close_handle(handle)


def run_workflow(executable, root):
    profile, environment = create_profile(root, True)
    environment["CCMP_QA_GROUPED_TABS"] = "1"
    # Git runs only in the disposable repository, with the same isolated
    # Git environment as the application reading its working tree.
    environment = {key: value for key, value in environment.items() if not key.upper().startswith("GIT_")}
    environment.update(GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull, GIT_TERMINAL_PROMPT="0")
    inputs = root / "临时输入 🧪"
    inputs.mkdir()
    text = [inputs / name for name in ("左侧.txt", "右侧.txt")]
    binary = [inputs / name for name in ("左侧.bin", "右侧.bin")]
    merge = [inputs / name for name in ("本地.txt", "基线.txt", "远端.txt")]
    for path, data in zip(text + binary, [b"same\nleft\n", b"same\nright\n", b"\0\x01\xff", b"\0\x02\xff"], strict=True):
        path.write_bytes(data)
    bom = b"\xef\xbb\xbf"
    for path, line in zip(merge, ("甲🧪", "baseline", "乙🧫"), strict=True):
        path.write_bytes(bom + f"first\r\n{line}\r\nlast".encode("utf-8"))

    directories = [inputs / f"目录 {index}" for index in range(1, 4)]
    for index, directory in enumerate(directories, 1):
        directory.mkdir()
        (directory / "差异.txt").write_bytes(str(index).encode("ascii"))
    session = inputs / "三侧目录.meldcmp"
    uris = ";".join(directory.as_uri() for directory in directories)
    session.write_text(f"[Comparison]\ntype = Folder\nuris = {uris}\n", encoding="utf-8")

    archives = [inputs / name for name in ("左包.zip", "右包.zip")]
    for index, archive in enumerate(archives):
        with ZipFile(archive, "x") as package:
            package.writestr("样本.txt", str(index))
    fixtures = Path(__file__).resolve().parents[2] / "tests/fixtures"
    images = [inputs / ".PNG", inputs / "apng-default-image.png"]
    for path, name in zip(images, ("animation-finite.png", "apng-default-image.png")):
        shutil.copyfile(fixtures / name, path)
    image_session = inputs / ".MELDCMP"
    image_session.write_text("[Comparison]\ntype = File\nuris = " +
                             ";".join(path.as_uri() for path in reversed(images)) + "\n",
                             encoding="utf-8")

    repository = inputs / "版本库.meldcmp"
    repository.mkdir()
    tracked = repository / "修改.txt"
    tracked.write_bytes(b"committed\n")
    for args in (
        ("init", "--quiet", "--template="),
        ("add", "--", tracked.name),
        ("-c", "user.name=CodeComparison QA", "-c", "user.email=qa@example.invalid",
         "commit", "--quiet", "-m", "Fixture"),
    ):
        subprocess.run(["git", *args], cwd=repository, env=environment, check=True,
                       capture_output=True, creationflags=subprocess.CREATE_NO_WINDOW, timeout=10)
    tracked.write_bytes(b"edited\n")

    input_files = [*text, *binary, *merge, *archives, *images, session, image_session, tracked]
    input_files.extend(directory / "差异.txt" for directory in directories)
    digests = {path: sha256(path) for path in input_files}
    output = inputs / "合并输出.txt"
    expected_bytes = bom + "first\r\n<<<<<<< LOCAL\r\n甲🧪\r\n=======\r\n乙🧫\r\n>>>>>>> REMOTE\r\nlast".encode("utf-8")
    labels = ["左边 🧪", "右边 🧫"]
    # The existing window and sender have different working directories.
    # Mix ordinary relative paths with Windows current-drive-relative ones.
    drive = inputs.drive.lower() if len(inputs.drive) == 2 else ""
    arguments = [
        "--comparison-file", drive + session.name,
        "--diff", *(path.name for path in binary),
        "--diff", *(path.name for path in archives),
        "--diff", *(path.name for path in images),
        "--diff", image_session.name,
        "--diff", repository.name,
        "--diff", "--auto-merge", f"--output={drive}{output.name}", *(path.name for path in merge),
        "--diff", "-L", labels[0], "-L", labels[1], drive + text[0].name, text[1].name,
    ]
    expected_recent = [
        ("text", text), ("merge", [merge[0], output, merge[2]]), ("merge", merge),
        ("repository", [repository]), ("image", images[::-1]), ("image", images),
        ("folder", archives), ("hex", binary), ("folder", directories),
    ]

    with background_process([executable], cwd=profile, environment=environment) as process:
        home = read_marker(profile, "home-ready", process)
        assert home["pid"] == process.pid
        with process.launch([executable, *arguments], cwd=inputs, environment=environment) as sender:
            assert sender.pid != process.pid and sender.wait(6000) == 0
            secondary_pid = sender.pid
        marker = read_marker(profile, "pair-ready", process)
        assert marker["frame"]["pid"] == process.pid
        pair = marker["pair"]
        assert [Path(path).resolve() for path in pair["paths"]] == text
        tabs = marker["tabs"]
        assert [tab["kind"] for tab in tabs] == [
            "folder", "hex", "folder", "image", "image", "repository", "merge", "text"
        ], tabs
        assert [index for index, tab in enumerate(tabs) if tab["active"]] == [7], tabs
        assert (pair["chunks"], pair["added"], pair["removed"]) == (1, 1, 1)
        recents = wait_recents(profile, process, lambda items: len(items) >= len(expected_recent))
        assert [(item["kind"], recent_paths(item)) for item in recents] == expected_recent, recents
        assert recents[0]["labels"] == labels
        assert all("output" not in item and "autoMerge" not in item for item in recents)
        process.close_main_window("CodeComparison")
        assert process.wait(5000) == 0
    assert output.read_bytes() == expected_bytes
    assert all(sha256(path) == digest for path, digest in digests.items())

    return {
        "instance_pid": home["pid"], "forwarded_from_pid": secondary_pid, "recent": recents,
        "tabs": tabs, "final_pair": pair, "output": str(output), "output_sha256": sha256(output),
        "source_bytes_verified": len(digests), "normal_exit": True,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for option in ("executable", "fixtures", "output"):
        parser.add_argument("--" + option, type=Path, required=True)
    args = parser.parse_args()
    exe, fixtures = (p.resolve(strict=True) for p in (args.executable, args.fixtures))
    output = args.output.resolve()
    output.mkdir(parents=True)
    pair = [(fixtures / f"{side}-100000-32.txt").resolve(strict=True) for side in ("left", "right")]
    large = [(fixtures / name).resolve(strict=True) for name in ("left-65536-160.txt", "empty.txt")]
    assert large[0].stat().st_size == 10 * 1024 * 1024 and large[1].stat().st_size == 0
    file_digests = {path: sha256(path) for path in pair + large}
    user_profile = Path(os.environ["APPDATA"]) / "CodeComparison/Native/settings.json"
    user_digest = sha256(user_profile)
    report = {
        "binary": str(exe),
        "binary_sha256": sha256(exe),
        "fixtures": {str(path): digest for path, digest in file_digests.items()},
        "cases": {},
    }
    for name, paths, aligned, projected, forwarded, changes in (
        ("aligned_100k", pair, True, False, False, (1030, 1030)),
        ("mapped_100k", pair, False, False, True, (1030, 1030)),
        ("aligned_10mib", large, True, True, True, (0, 65536)),
    ):
        try:
            report["cases"][name] = run_case(
                exe, output / name, paths, aligned=aligned, projected=projected,
                forwarded=forwarded, changes=changes,
            )
        except Exception as error:
            report["cases"][name] = {"error": f"{type(error).__name__}: {error}"}
    try:
        report["cases"]["grouped_workflow"] = run_workflow(exe, output / "grouped_workflow")
    except Exception as error:
        report["cases"]["grouped_workflow"] = {"error": f"{type(error).__name__}: {error}"}
    report["fixture_bytes_match"] = all(sha256(path) == digest for path, digest in file_digests.items())
    report["user_settings_bytes_match"] = sha256(user_profile) == user_digest
    receipt = output / "native-background.json"
    receipt.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({
        "report": str(receipt),
        "cases": {name: result.get("error", "passed") for name, result in report["cases"].items()},
        "fixture_bytes_match": report["fixture_bytes_match"],
        "user_settings_bytes_match": report["user_settings_bytes_match"],
    }))
    assert report["fixture_bytes_match"] and report["user_settings_bytes_match"]
    return any("error" in result for result in report["cases"].values())


if __name__ == "__main__":
    raise SystemExit(main())
