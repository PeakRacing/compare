"""Verify right-first comparison through the native Windows file dialogs."""

import argparse
import ctypes as ct
from ctypes import wintypes as w
import json
import os
from pathlib import Path
import runpy
import sys
import traceback
from types import SimpleNamespace
import zipfile

from background_desktop import background_process, bind, kernel, user


def inspect(hwnd, pid, output, profile, left, right, middle):
    save = runpy.run_path(str(Path(__file__).with_name("native-save.py")))
    window = save["SaveWindow"](hwnd, pid, output)
    wait = save["wait_for"]
    def mode_pattern(name):
        button = wait(name, lambda: window.button(name))
        return button.GetCurrentPattern(window.uia.UIA_TogglePatternId).QueryInterface(
            window.uia.IUIAutomationTogglePattern)

    try:
        for slot in ("Left", "Middle", "Right"):
            for choice in ("File…", "Folder…"):
                wait(f"{slot}: {choice}", lambda: window.button(f"{slot}: {choice}"))
        window.click("Middle: File…")
        window.file_dialog(left.with_name("fixture.zip"))
        wait("middle archive selected", lambda: window.button("Left: Archive…"))
        mode_pattern("Images").Toggle()
        wait("archive and active mode retained after incompatible switch",
             lambda: window.button("Left: Archive…"))
        assert mode_pattern("Auto").CurrentToggleState == 1
        mode_pattern("Text").Toggle()
        wait("raw text mode accepts another regular file", lambda: window.button("Left: File…"))
        assert window.button("Middle: Remove input")
        mode_pattern("Folders & archives").Toggle()
        window.click("Left: Archive…")
        window.file_dialog(None, expected_filter="Archives")
        wait("middle archive retained after cancelling", lambda: window.button("Middle: Remove input"))
        mode_pattern("Auto").Toggle()
        window.click("Middle: Remove input")
        window.click("Right: File…")
        picked = window.file_dialog(right)
        wait("only files remain selectable", lambda: window.button("Left: Folder…"),
             lambda button: button is None)
        window.click("Middle: File…")
        cancelled = window.file_dialog(None)
        wait("right selection retained after cancelling", lambda: window.button("Right: Remove input"))
        assert window.button("Middle: Remove input") is None
        assert window.editor() is None
        window.click("Left: File…")
        window.file_dialog(left)
        wait("comparison editor appears automatically", window.editor)
        wait("pair frame recorded", (profile / "pair-ready.json").exists)
        original_bytes = left.read_bytes()
        original = left.read_text(encoding="utf-8")
        window.edit("X")
        wait("draft entered before mode switch", window.text, lambda value: value == "X" + original)
        for mode in ("Text", "Auto"):
            window.click("Add input")
            mode_pattern(mode).Toggle()
            wait("draft retained in " + mode, window.text, lambda value: value == "X" + original)
        window.click("Undo")
        wait("original undo history", window.text, lambda value: value == original)
        assert left.read_bytes() == original_bytes
        # Undo is a new document revision. Acknowledge that revision before
        # closing the window containing both the pair and the later merge.
        window.click("Save all")
        wait("pair saved after undo", lambda: window.button("Save all"),
             lambda button: button is not None and not button.CurrentIsEnabled)
        assert left.read_bytes() == original_bytes
        window.click("Add input")
        window.click("Middle: File…")
        window.file_dialog(middle)
        values = {}
        for side, path in (("Local", left), ("Result", middle), ("Remote", right)):
            expected = path.read_text(encoding="utf-8")

            def pane_value():
                panes = window.elements(side + " text editor", window.uia.UIA_EditControlTypeId)
                if len(panes) == 1:
                    value = panes[0].GetCurrentPropertyValue(window.uia.UIA_ValueValuePropertyId)
                    return save["editor_newlines"](value) if isinstance(value, str) else None

            values[side] = wait(side + " comparison text", pane_value, lambda value: value == expected)
        output.write_text(json.dumps({"opened_dialog": picked, "cancelled_dialog": cancelled,
                                      "middle_archive_filter": "Archives", "mode_switch_kept_middle": True, "retained_right": True,
                                      "draft_survived_modes": ["Text", "Auto"], "undo_restored_original": True,
                                      "three_panes": values}), encoding="utf-8")
    except Exception:
        output.write_text(traceback.format_exc(), encoding="utf-8")
        raise


def inspect_saved_roots(hwnd, pid, report, middle):
    save = runpy.run_path(str(Path(__file__).with_name("native-save.py")))
    view = save["SaveWindow"](hwnd, pid, report)
    try:
        view.click("Add input")
        for label in ("Middle: Folder…", "Middle: Archive…"):
            save["wait_for"](label, lambda: view.button(label), lambda node: node and node.CurrentIsEnabled)
        directory = middle.is_dir()
        view.click("Middle: Folder…" if directory else "Middle: Archive…")
        title = view.file_dialog(middle, expected_filter=None if directory else "Archives", select_directory=directory)
        expected = {f"{side}, {side.lower()}.txt, File, Added" for side in ("Left", "Middle", "Right")}
        def visible_cells():
            nodes = view.root.FindAll(view.uia.TreeScope_Descendants, view.automation.CreateTrueCondition())
            return {nodes.GetElement(i).CurrentName for i in range(nodes.Length)}
        save["wait_for"]("participants visible on the correct sides", visible_cells, expected.issubset)
        report.write_text(json.dumps(dict(dialog=title, cells=sorted(expected))), encoding="utf-8")
    except Exception:
        report.write_text(traceback.format_exc(), encoding="utf-8")
        raise


def check_saved_roots(executable, output, qa, focus, middle_directory):
    output.mkdir()
    roots = []
    for name in ("left", "middle", "right"):
        if (name == "middle") == middle_directory:
            path = output / name
            path.mkdir()
            (path / (name + ".txt")).write_text(name, encoding="utf-8")
        else:
            path = output / (name + ".zip")
            with zipfile.ZipFile(path, "x") as archive:
                archive.writestr(name + ".txt", name)
        roots.append(path)
    left, middle, right = roots
    saved = output / "pair.meldcmp"
    saved.write_text(f"[Comparison]\ntype = Folder\nuris = {left.as_uri()};{right.as_uri()}\n", encoding="utf-8")
    profile, env = qa["create_profile"](output, True)
    env["CCMP_QA_FOLDER_FRAME"] = "1"
    report = output / "picker.json"
    with background_process([executable, saved], cwd=profile, environment=env) as app:
        qa["read_marker"](profile, "folder-ready", app)
        command = [sys.executable, "-B", __file__, "--inspect-roots", focus["main_window"](app),
                   app.pid, report, middle]
        with app.launch(command, cwd=output, environment=env) as helper:
            if helper.wait(30000) != 0:
                raise RuntimeError(report.read_text(encoding="utf-8"))
        qa["wait_recents"](profile, app, lambda items: any(qa["recent_paths"](item) == roots for item in items))
        app.close_main_window("CodeComparison")
        assert app.wait(5000) == 0
    return dict(roots=list(map(str, roots)), **json.loads(report.read_text(encoding="utf-8")))


def run(executable, output):
    qa = runpy.run_path(str(Path(__file__).with_name("native-background.py")))
    focus = runpy.run_path(str(Path(__file__).with_name("native-focus.py")))
    output.mkdir(parents=True)
    settings = Path(os.environ["APPDATA"]) / "CodeComparison/Native/settings.json"
    before = qa["sha256"](settings)
    profile, env = qa["create_profile"](output, aligned=True)
    env.pop("CCMP_QA_INTERACTIONS", None)
    paths = [output / name for name in ("左 🧪.txt", "右 样本.txt", "中间结果.txt")]
    with zipfile.ZipFile(output / "fixture.zip", "w") as archive:
        archive.writestr("entry.txt", "test")
    first_lines = ["left 左", "right 右", "original 中"]
    for path, line in zip(paths, first_lines):
        path.write_bytes((line + "\r\n").encode("utf-8"))
    inputs = [qa["sha256"](p) for p in paths]
    report = output / "dialog-checks.json"
    with background_process([executable], cwd=output, environment=env) as app:
        assert qa["read_marker"](profile, "home-ready", app)["pid"] == app.pid
        command = [sys.executable, "-B", __file__, "--inspect", focus["main_window"](app),
                   app.pid, report, profile, *paths]
        with app.launch(command, cwd=output, environment=env) as helper:
            if helper.wait(90000) != 0:
                raise RuntimeError(f"Home picker verification failed. See {report}")
        mark = qa["read_marker"](profile, "pair-ready", app)
        assert mark["frame"]["pid"] == app.pid
        assert [Path(p).resolve() for p in mark["pair"]["paths"]] == paths[:2]
        assert mark["pair"]["first_lines"] == first_lines[:2]
        app.close_main_window("CodeComparison")
        assert app.wait(5000) == 0 and not app.process_ids()
    mixed = [check_saved_roots(executable, output / name, qa, focus, directory)
             for name, directory in [("add-directory", True), ("add-archive", False)]]
    assert before == qa["sha256"](settings) and inputs == [qa["sha256"](p) for p in paths]
    result = dict(pair=mark, dialogs=json.loads(report.read_text(encoding="utf-8")),
                  mixed_roots=mixed, settings_preserved=True, inputs_preserved=True, binary_sha256=qa["sha256"](executable))
    (output / "result.json").write_text(json.dumps(result, ensure_ascii=False, indent=2), encoding="utf-8")
    print(output / "result.json")


if __name__ == "__main__":
    if sys.argv[1:2] == ["--check-shell-filter"]:
        pid = int(sys.argv[2])
        thread = bind(kernel, "GetCurrentThreadId", w.DWORD)()
        desktop = bind(user, "GetThreadDesktop", w.HANDLE, w.DWORD)(thread)
        focus = runpy.run_path(str(Path(__file__).with_name("native-focus.py")))
        hwnd = focus["main_window"](SimpleNamespace(pid=pid, _desktop=desktop))
        save = runpy.run_path(str(Path(__file__).with_name("native-save.py")))
        save["SaveWindow"](hwnd, pid, Path(sys.argv[3])).file_dialog(None, expected_filter=sys.argv[4])
    elif sys.argv[1:2] == ["--inspect-roots"]:
        inspect_saved_roots(int(sys.argv[2]), int(sys.argv[3]), Path(sys.argv[4]), Path(sys.argv[5]))
    elif sys.argv[1:2] == ["--inspect"]:
        inspect(int(sys.argv[2]), int(sys.argv[3]), *map(Path, sys.argv[4:]))
    else:
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("--executable", type=Path, required=True)
        parser.add_argument("--output", type=Path, required=True)
        args = parser.parse_args()
        run(args.executable.resolve(strict=True), args.output.resolve())
