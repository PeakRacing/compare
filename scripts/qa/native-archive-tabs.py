"""Verify real 7-Zip comparisons and extraction ownership across native Windows tabs."""

import argparse
import json
from pathlib import Path
import runpy
import shutil
import subprocess
import sys
import traceback

from background_desktop import background_process


FILES = ("第一份.txt", "第二份.txt")
ARCHIVES = ("左侧.7z", "右侧.7z")


def content(side, name):
    return f"{side} {name}\n"


def inspect(hwnd, pid, report, profile, disk=None):
    save = runpy.run_path(str(Path(__file__).with_name("native-save.py")))
    window = save["SaveWindow"](hwnd, pid, report)
    wait = save["wait_for"]
    archive_tab = " ↔ ".join((ARCHIVES[0], disk.name) if disk else ARCHIVES)
    members = [f"{name} ↔ {name}" for name in FILES]

    def roots():
        return sorted(profile.glob("ccmp-archive-*"))

    def check_panes(name):
        for label in ("Left", "Right"):
            def value():
                edits = window.elements(label + " text editor", window.uia.UIA_EditControlTypeId)
                if len(edits) == 1:
                    return save["editor_newlines"](edits[0].GetCurrentPropertyValue(window.uia.UIA_ValueValuePropertyId))
                return None
            wait(label + " archive member", value, lambda text: text == content(label, name))

    try:
        window.click("Compare differing (2)")
        for tab in members:
            wait(tab, lambda: window.button(tab))
        dirs = roots()
        assert len(dirs) == (1 if disk else 2), dirs
        def check_extracted_files():
            expected = sorted(tuple(content(side, name).encode() for name in FILES)
                              for side in (("Left",) if disk else ("Left", "Right")))
            actual = sorted(tuple((d / name).read_bytes() for name in FILES) for d in dirs)
            assert actual == expected, actual

        check_extracted_files()
        window.click("Close tab: " + archive_tab)
        wait("folder tab closed", lambda: window.button(archive_tab) is None)
        for index, tab in enumerate(members):
            window.click(tab)
            check_panes(FILES[index])
            assert roots() == dirs
            if index == 0:
                # Folder-derived children inherit the archive session's read-only
                # policy, including a real directory on the other side.
                for side in ("Left", "Right"):
                    window.edit("X", side)
                    window.click(members[1])
                    check_panes(FILES[1])
                    window.click(tab)
                    check_panes(FILES[0])
                    check_extracted_files()
                if disk:
                    assert (disk / FILES[0]).read_bytes() == content("Right", FILES[0]).encode()
            window.click("Close tab: " + tab)
            wait("member tab closed", lambda: window.button(tab) is None)
        wait("last member releases both extraction directories", lambda: not roots())
        report.write_text(json.dumps({"inputs": [ARCHIVES[0], disk.name if disk else ARCHIVES[1]],
                                      "members": FILES,
                                      "extractions_while_open": len(dirs),
                                      "read_only_member_rejected_edit": True,
                                      "read_only_panes_verified": ["Left", "Right"],
                                      "extractions_after_last_close": len(roots())},
                                     ensure_ascii=False, indent=2), encoding="utf-8")
    except Exception:
        report.write_text(traceback.format_exc(), encoding="utf-8")
        raise


def run(executable, output):
    qa = runpy.run_path(str(Path(__file__).with_name("native-background.py")))
    focus = runpy.run_path(str(Path(__file__).with_name("native-focus.py")))
    output.mkdir(parents=True, exist_ok=False)
    seven = shutil.which("7z") or r"C:\Program Files\7-Zip\7z.exe"
    paths = [output / name for name in ARCHIVES]
    for side, archive in zip(("Left", "Right"), paths):
        source = output / side
        source.mkdir()
        for name in FILES:
            (source / name).write_bytes(content(side, name).encode())
        subprocess.run([seven, "a", "-t7z", str(archive), "--", *FILES],
                       cwd=source, check=True, capture_output=True, timeout=15)
    originals = [p.read_bytes() for p in paths]
    profile, env = qa["create_profile"](output, False)
    env["CCMP_7ZIP"] = seven
    report = output / "archive-tabs.json"
    with background_process([executable], cwd=profile, environment=env) as app:
        qa["read_marker"](profile, "home-ready", app)
        with app.launch([executable, *paths], cwd=output, environment=env) as sender:
            assert sender.wait(6000) == 0
        with app.launch([sys.executable, "-B", __file__, "--inspect", focus["main_window"](app),
                         app.pid, report, profile], cwd=profile, environment=env) as helper:
            if helper.wait(45000) != 0:
                raise RuntimeError(f"Archive verification failed: {report}")
        app.close_main_window(focus["TITLE"])
        assert app.wait(5000) == 0
    assert [p.read_bytes() for p in paths] == originals
    recent = json.loads((profile / "settings.json").read_bytes())["recent"]
    assert [qa["recent_paths"](item) for item in recent] == [paths], recent
    evidence = json.loads(report.read_bytes())
    evidence["original_archives_unchanged"] = True
    evidence["recent_paths"] = recent[0]["paths"]
    # A failure on the second input must also release the first extraction.
    encrypted = output / "加密.7z"
    subprocess.run([seven, "a", "-t7z", "-pfixture", str(encrypted), "--", *FILES],
                   cwd=output / "Right", check=True, capture_output=True, timeout=15)
    profile, env = qa["create_profile"](output, False)
    env["CCMP_7ZIP"] = seven
    with background_process([executable, paths[0], encrypted], cwd=profile, environment=env) as app:
        try:
            qa["read_marker"](profile, "pair-ready", app)
        except RuntimeError:
            error = json.loads((profile / "error.json").read_bytes())["message"]
            assert error.count(encrypted.name) == 1 and "member is encrypted" in error, error
            assert any(name in error for name in FILES), error
        else:
            raise AssertionError("Encrypted archive unexpectedly opened")
        assert not list(profile.glob("ccmp-archive-*"))
        assert not list(profile.glob("ccmp-helper-*"))
        app.close_main_window(focus["TITLE"])
        assert app.wait(5000) == 0
    assert not json.loads((profile / "settings.json").read_bytes()).get("recent")
    evidence["second_archive_error"] = error
    evidence["partial_extractions_released"] = True
    profile, env = qa["create_profile"](output, False)
    env["CCMP_7ZIP"] = seven
    disk = output / "Right"
    mixed_report = output / "archive-disk.json"
    with background_process([executable], cwd=profile, environment=env) as app:
        qa["read_marker"](profile, "home-ready", app)
        with app.launch([executable, paths[0], disk], cwd=output, environment=env) as sender:
            assert sender.wait(6000) == 0
        with app.launch([sys.executable, "-B", __file__, "--inspect", focus["main_window"](app),
                         app.pid, mixed_report, profile, disk], cwd=profile, environment=env) as helper:
            if helper.wait(45000) != 0:
                raise RuntimeError(f"Mixed archive and directory verification failed: {mixed_report}")
        app.close_main_window(focus["TITLE"])
        assert app.wait(5000) == 0
    assert (disk / FILES[1]).read_bytes() == content("Right", FILES[1]).encode()
    assert paths[0].read_bytes() == originals[0]
    evidence["mixed_archive_and_directory"] = json.loads(mixed_report.read_bytes())
    report.write_text(json.dumps(evidence, ensure_ascii=False, indent=2), encoding="utf-8")
    print(report)


if __name__ == "__main__":
    if sys.argv[1:2] == ["--inspect"]:
        inspect(int(sys.argv[2]), int(sys.argv[3]), Path(sys.argv[4]), Path(sys.argv[5]),
                Path(sys.argv[6]) if len(sys.argv) > 6 else None)
    else:
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("executable", type=Path)
        parser.add_argument("output", type=Path)
        args = parser.parse_args()
        run(args.executable.resolve(), args.output.resolve())
