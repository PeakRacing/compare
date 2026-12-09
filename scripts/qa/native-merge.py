"""Verify three-pane gutter bounds and actions using Windows UI Automation."""

import argparse
import ctypes as ct
from ctypes import wintypes as w
import json
import os
from pathlib import Path
import runpy
import sys

from background_desktop import background_process, bind, checked, user


QA = Path(__file__).resolve().parent
SIDES = ("Local", "Result", "Remote")
ARROWS = {side: f"Copy change 1 from {side} to Result" for side in ("Local", "Remote")}
LOCAL = "first\n本地甲 🧪\nadded locally\nanchor\nlast"
BASE = "first\nbase\nanchor\nlast"
REMOTE = "first\n远端乙 🧫\nanchor\nlast"
CONTEXT = "".join(f"\n共同上下文 {i}" for i in range(80))


def document(head, last):
    return head + CONTEXT + "\n" + last


INPUTS = (document(LOCAL, "本地末段"), document(BASE, "基础末段"), document(REMOTE, "远端末段"))


def file_encoding(text):
    return b"\xef\xbb\xbf" + text.replace("\n", "\r\n").encode("utf-8")


def inspect(hwnd, pid, report, paths):
    save = runpy.run_path(str(QA / "native-save.py"))
    dpi = runpy.run_path(str(QA / "native-dpi.py"))
    dpi["aware_thread"]()
    window = save["SaveWindow"](hwnd, pid, report)
    wait_for = save["wait_for"]
    to_client = bind(user, "ScreenToClient", w.BOOL, w.HWND, ct.POINTER(w.POINT))
    checks = {"arrows": [], "transactions": []}

    def pane(side):
        matches = window.elements(side + " text editor", window.uia.UIA_EditControlTypeId)
        assert len(matches) <= 1, side
        return matches[0] if matches else None

    def rect(node):
        assert node.CurrentProcessId == pid
        bounds = node.CurrentBoundingRectangle
        points = (w.POINT(bounds.left, bounds.top), w.POINT(bounds.right, bounds.bottom))
        window.check_target(hwnd)
        for point in points:
            checked(to_client(hwnd, ct.byref(point)))
        return [points[0].x, points[0].y, points[1].x, points[1].y]

    def editor_values():
        edits = [pane(side) for side in SIDES]
        if any(node is None for node in edits):
            return None
        values = [node.GetCurrentPropertyValue(window.uia.UIA_ValueValuePropertyId) for node in edits]
        if all(isinstance(value, str) for value in values):
            return tuple(save["editor_newlines"](value) for value in values)

    def expect_result(description, text, last="基础末段"):
        expected = (INPUTS[0], document(text, last), INPUTS[2])
        wait_for(description, editor_values, lambda values: values == expected)
        checks["transactions"].append(description)
        report.write_text(json.dumps(checks, indent=2) + "\n", encoding="utf-8")

    def invoke_arrow(source, index=1):
        label = f"Copy change {index} from {source} to Result"

        def layout():
            arrow = window.button(label)
            editors = [pane(side) for side in SIDES]
            if arrow is not None and arrow.CurrentIsEnabled and all(editors):
                return rect(arrow), [rect(editor) for editor in editors]

        arrow, panes = wait_for(f"{label} appears between three visible editors", layout)
        client_width, client_height = dpi["size"](dpi["raw_client_rect"](hwnd))
        for left, top, right, bottom in [arrow, *panes]:
            assert 0 <= left < right <= client_width and 0 <= top < bottom <= client_height
        first = 0 if source == "Local" else 1
        assert panes[first][2] <= arrow[0] < arrow[2] <= panes[first + 1][0], (panes, arrow)
        window.click(label)
        checks["arrows"].append({
            "action": label, "bounds": arrow, "panes": panes, "activation": "UI Automation Invoke",
        })

    def expect_arrows(*sources):
        def visible_sources():
            return tuple(side for side, label in ARROWS.items() if window.button(label) is not None)

        wait_for("the new comparison's available arrows", visible_sources, lambda visible: visible == sources)

    def disk_bytes():
        return tuple(save["file_bytes"](path) for path in paths)

    original = tuple(map(file_encoding, INPUTS))
    try:
        expect_result("open the three input files", BASE)
        next_conflict = "↓ Next conflict"
        for index in (1, 2, 1):
            window.click(next_conflict)
            def visible_conflict():
                active = window.button(f"Copy change {index} from Local to Result")
                other = window.button(f"Copy change {3 - index} from Local to Result")
                return active is not None and active.CurrentIsEnabled and other is None
            wait_for(f"conflict {index} scrolls into view", visible_conflict)
        checks["conflict_navigation"] = [1, 2, 1]
        expect_result("navigating through both conflicts keeps all panes unchanged", BASE)
        invoke_arrow("Local")
        expect_result("adopt the local block including its inserted line", LOCAL)
        expect_arrows("Remote")
        assert disk_bytes() == original
        window.click("Undo")
        expect_result("undo the entire local adoption once", BASE)
        expect_arrows("Local", "Remote")
        invoke_arrow("Remote")
        expect_result("adopt the remote block", REMOTE)
        expect_arrows("Local")
        assert disk_bytes() == original
        window.click("Undo")
        expect_result("undo the entire remote adoption once", BASE)
        window.click("Redo")
        expect_result("redo remote adoption once", REMOTE)
        window.click(save["SAVE_ALL"])
        expected = (original[0], file_encoding(document(REMOTE, "基础末段")), original[2])
        wait_for("only the result is saved with its BOM, CRLF and no final newline", disk_bytes,
                 lambda value: value == expected)
        wait_for("all panes clean after saving", lambda: window.button(save["SAVE_ALL"]),
                 lambda item: item is not None and not item.CurrentIsEnabled)
        window.click(next_conflict)
        invoke_arrow("Local", 2)
        expect_result("adopt only the distant local conflict", REMOTE, "本地末段")
        assert disk_bytes() == expected
        wait_for("no remaining conflict to navigate", lambda: window.button(next_conflict),
                 lambda item: item is not None and not item.CurrentIsEnabled)
        window.click("Undo")
        expect_result("undo the distant conflict without undoing the saved first change", REMOTE)
        window.click("Redo")
        expect_result("redo the distant local conflict", REMOTE, "本地末段")
        window.click(save["SAVE_ALL"])
        final = (original[0], file_encoding(document(REMOTE, "本地末段")), original[2])
        wait_for("save the remote first change and local last change together", disk_bytes,
                 lambda value: value == final)
        wait_for("all panes clean after the final save", lambda: window.button(save["SAVE_ALL"]),
                 lambda item: item is not None and not item.CurrentIsEnabled)
        checks["exact_saved_bytes"] = True
        window.click("Undo")
        expect_result("undo the last adoption after saving", REMOTE)
        external = "外部结果 🧩\n保留磁盘修改"
        paths[1].write_bytes(file_encoding(external))
        preserved = (original[0], file_encoding(external), original[2])
        window.click(save["SAVE_ALL"])
        wait_for("result save offers conflict recovery", lambda: window.button(save["RELOAD"]))
        assert disk_bytes() == preserved
        window.click("Cancel")
        expect_result("cancel keeps the merge draft and both source panes", REMOTE)
        assert disk_bytes() == preserved
        window.click(save["SAVE_ALL"])
        window.click(save["RELOAD"])
        window.click("Discard and continue")
        wait_for("only the result pane reloads the external text", editor_values,
                 lambda values: values == (INPUTS[0], external, INPUTS[2]))
        wait_for("reloaded result is clean", lambda: window.button(save["SAVE_ALL"]),
                 lambda item: item is not None and not item.CurrentIsEnabled)
        assert disk_bytes() == preserved
        checks["external_result_reloaded_without_changing_sources"] = True
    except Exception as error:
        checks["error"] = f"{type(error).__name__}: {error}"
        raise
    finally:
        report.write_text(json.dumps(checks, indent=2) + "\n", encoding="utf-8")


def run(executable, output):
    qa = runpy.run_path(str(QA / "native-background.py"))
    focus = runpy.run_path(str(QA / "native-focus.py"))
    profile, environment = qa["create_profile"](output, aligned=True)
    environment.pop("CCMP_QA_INTERACTIONS", None)
    settings = Path(os.environ["APPDATA"]) / "CodeComparison/Native/settings.json"
    settings_digest = qa["sha256"](settings)
    paths = [profile / name for name in ("本地 🧪.txt", "结果.txt", "远端 🧫.txt")]
    for path, text in zip(paths, INPUTS, strict=True):
        path.write_bytes(file_encoding(text))
    checks = output / "checks.json"

    with background_process([executable], cwd=profile, environment=environment) as app:
        home = qa["read_marker"](profile, "home-ready", app)
        assert home["pid"] == app.pid and home["viewport"] == [960, 600] and home["scale"] == 1
        hwnd = focus["main_window"](app)
        with app.launch([executable, *paths], cwd=profile, environment=environment) as sender:
            assert sender.pid != app.pid and sender.wait(6000) == 0
        command = [sys.executable, "-B", __file__, "--inspect", hwnd, app.pid, checks, *paths]
        with app.launch(command, cwd=profile, environment=environment) as inspector:
            if inspector.wait(90000) != 0:
                raise RuntimeError(f"Three-pane merge verification failed. See {checks}")
        app.close_main_window("CodeComparison")
        assert app.wait(5000) == 0 and not app.process_ids()

    assert qa["sha256"](settings) == settings_digest
    receipt = output / "result.json"
    result = {
        "binary_sha256": qa["sha256"](executable), "home": home, "aligned_profile": True,
        "checks": json.loads(checks.read_text(encoding="utf-8")),
        "file_sha256": [qa["sha256"](path) for path in paths],
        "settings_preserved": True, "normal_exit": True, "job_reclaimed": True,
    }
    receipt.write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
    print(receipt, flush=True)


if __name__ == "__main__":
    if sys.argv[1:2] == ["--inspect"]:
        inspect(int(sys.argv[2]), int(sys.argv[3]), Path(sys.argv[4]), list(map(Path, sys.argv[5:])))
    else:
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("--executable", required=True, type=Path)
        parser.add_argument("--output", required=True, type=Path)
        args = parser.parse_args()
        run(args.executable.resolve(strict=True), args.output.resolve())
