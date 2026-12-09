"""Exercise GPUI keyboard focus on a private Windows desktop using UI Automation."""

import argparse
import ctypes as ct
from ctypes import wintypes as w
import json
import os
from pathlib import Path
import runpy
import sys
import time
import traceback

from background_desktop import (
    assert_background, background_process, bind, checked, enum_windows, kernel,
    post_message, user, window_callback, window_owner, window_title, window_visible,
)


TITLE = "CodeComparison"
NAMES = {
    "en": ("Compare", "Help and about", "Preferences", "Close"),
    "zh-CN": ("比较", "帮助与关于", "偏好设置", "关闭"),
}
KEYS = {"tab": (0x09, 0x0F), "f1": (0x70, 0x3B),
        "escape": (0x1B, 0x01), "enter": (0x0D, 0x1C), "f3": (0x72, 0x3D)}
UIA_E_ELEMENTNOTAVAILABLE = 0x80040201


def owner(hwnd):
    pid = w.DWORD()
    checked(window_owner(hwnd, ct.byref(pid)))
    return pid.value


def main_window(app):
    matches = []

    @window_callback
    def visit(hwnd, _):
        pid = w.DWORD()
        if window_owner(hwnd, ct.byref(pid)) and pid.value == app.pid and window_visible(hwnd):
            title = ct.create_unicode_buffer(len(TITLE) + 2)
            window_title(hwnd, title, len(title))
            if title.value == TITLE:
                matches.append(hwnd)
        return True

    assert_background(app._desktop)
    checked(enum_windows(app._desktop, visit, 0))
    if len(matches) != 1:
        raise RuntimeError(f"Expected one visible test window, found {len(matches)}")
    return matches[0]


def inspect(hwnd, pid, output, language, phase):
    from comtypes import COMError, client

    thread = bind(kernel, "GetCurrentThreadId", w.DWORD)()
    desktop = bind(user, "GetThreadDesktop", w.HANDLE, w.DWORD)(thread)

    def send(message, value, detail=0):
        assert_background(desktop)
        if owner(hwnd) != pid:
            raise RuntimeError("The keyboard target left the test process")
        checked(post_message(hwnd, message, value, detail))

    assert_background(desktop)
    if owner(hwnd) != pid:
        raise RuntimeError("The accessibility target is outside the test process")
    client.gen_dir = str(output.parent / "comtypes-gen")
    Path(client.gen_dir).mkdir(exist_ok=True)
    uia = client.GetModule("UIAutomationCore.dll")
    automation = client.CreateObject(uia.CUIAutomation, interface=uia.IUIAutomation)
    root = automation.ElementFromHandle(hwnd)
    assert root.CurrentProcessId == pid
    # The window is on a non-input desktop. Activate its accessibility focus
    # reporting with a message to this HWND, without changing the input desktop.
    send(0x0006, 1)  # WM_ACTIVATE, WA_ACTIVE

    def press(name):
        vkey, scan = KEYS[name]
        detail = 1 | (scan << 16)
        send(0x0100, vkey, detail)  # WM_KEYDOWN
        send(0x0101, vkey, detail | 0xC0000000)  # WM_KEYUP

    def elements(parent):
        nodes = parent.FindAll(uia.TreeScope_Descendants, automation.CreateTrueCondition())
        return (nodes.GetElement(index) for index in range(nodes.Length))

    def snapshot():
        focus = None
        dialog = None
        for node in elements(root):
            role = node.CurrentControlType
            if role == uia.UIA_WindowControlTypeId:
                dialog = node
            if node.CurrentHasKeyboardFocus:
                focus = {"name": node.CurrentName, "role": role,
                         "id": list(node.GetRuntimeId())}
        inside_dialog = bool(focus and dialog and (
            dialog.CurrentHasKeyboardFocus
            or any(node.CurrentHasKeyboardFocus for node in elements(dialog))
        ))
        return {"focus": focus, "dialog": dialog.CurrentName if dialog else None,
                "inside_dialog": inside_dialog}

    steps = []

    def expect(description, accepts):
        deadline = time.monotonic() + 3
        observed = None
        while time.monotonic() < deadline:
            try:
                observed = snapshot()
                if accepts(observed):
                    steps.append({"step": description, **observed})
                    return observed
            except COMError as error:
                if (error.hresult & 0xFFFFFFFF) != UIA_E_ELEMENTNOTAVAILABLE:
                    raise
                observed = "UI Automation element was replaced during a frame"
            time.sleep(0.02)
        raise AssertionError(f"{description}: last state {observed!r}")

    compare, help_title, preferences, close = NAMES[language]

    def focused_name(state):
        return state["focus"]["name"] if state["focus"] else None

    def restored(name, original):
        expect(name, lambda state: state["dialog"] is None and state["focus"] == original)

    try:
        if phase == "home":
            press("tab")
            original = expect("Tab enters Compare", lambda state: focused_name(state) == compare)
        else:
            text_roles = (uia.UIA_EditControlTypeId, uia.UIA_DocumentControlTypeId)
            expect("Help retains focus when a comparison is forwarded",
                   lambda state: state["dialog"] == help_title and state["inside_dialog"])
            press("escape")
            original = expect("Escape moves focus to the new text pane",
                              lambda state: state["dialog"] is None and state["focus"] is not None
                              and state["focus"]["role"] in text_roles)

        press("f1")
        expect("F1 opens help", lambda state: state["dialog"] == help_title and state["inside_dialog"])
        press("tab")
        expect("Tab reaches Close", lambda state: state["inside_dialog"] and focused_name(state) == close)
        press("escape")
        restored("Escape restores the invoking control", original["focus"])

        if phase == "editor":
            save = runpy.run_path(str(Path(__file__).with_name("native-save.py")))
            view = save["SaveWindow"](hwnd, pid, output)
            english = language == "en"
            def search_status(label):
                save["wait_for"](label, lambda: view.elements(label, uia.UIA_StatusBarControlTypeId))
                steps.append({"search_status": label})

            def option(name):
                button = save["wait_for"](name, lambda: view.button(name))
                return button.GetCurrentPattern(uia.UIA_TogglePatternId).QueryInterface(uia.IUIAutomationTogglePattern)

            option("Find in current pane" if english else "在当前栏查找").Toggle()
            local_query = "Search query (Left)" if english else "查找内容（左侧）"
            local_input = save["wait_for"](local_query, lambda: view.elements(local_query, uia.UIA_EditControlTypeId))[0]
            local_input.SetFocus()
            for ch in "a.b":
                send(0x0102, ord(ch), 1)
            search_status("Matches: 3" if english else "3 个匹配")
            for name, count in (
                ("Match case" if english else "区分大小写", 2),
                ("Match whole word" if english else "全词匹配", 1),
                ("Regular expression" if english else "正则表达式", 2),
            ):
                assert option(name).CurrentToggleState == 0, name
                option(name).Toggle()
                save["wait_for"](name, lambda: option(name).CurrentToggleState, lambda value: value == 1)
                search_status(f"Matches: {count}" if english else f"{count} 个匹配")
                steps.append({"enabled_search_option": name})
            view.click("Replace" if english else "替换")
            replace_name = "Replacement text (Left)" if english else "替换文本（左侧）"
            replacement = save["wait_for"](replace_name, lambda: view.elements(replace_name, uia.UIA_EditControlTypeId))[0]
            replacement.SetFocus()
            send(0x0102, ord("Z"), 1)
            view.click("Replace all" if english else "全部替换")
            search_status("No matches" if english else "无匹配")
            def editor_text(side):
                label = (("Left", "Right")[side] + " text editor" if english
                         else ("左侧", "右侧")[side] + "文本编辑器")
                node = view.elements(label, uia.UIA_EditControlTypeId)[0]
                return save["editor_newlines"](node.GetCurrentPropertyValue(uia.UIA_ValueValuePropertyId))
            assert editor_text(0) == "first\nZ A.B a.bx Z\n"
            assert editor_text(1) == "first\na.b\n"
            view.click("Undo" if english else "撤销")
            search_status("Matches: 2" if english else "2 个匹配")
            assert editor_text(0) == "first\na.b A.B a.bx aXb\n"
            view.click("Close find (Esc)" if english else "关闭查找（Esc）")
            find_name = "Find in all panes" if english else "在所有栏查找"
            toggle = save["wait_for"](find_name, lambda: view.button(find_name))
            toggle.GetCurrentPattern(uia.UIA_TogglePatternId).QueryInterface(uia.IUIAutomationTogglePattern).Toggle()
            query_name = "Search query (All panes)" if english else "查找内容（所有栏）"
            query = save["wait_for"](query_name, lambda: view.elements(query_name, uia.UIA_EditControlTypeId))[0]
            query.SetFocus()
            send(0x0102, ord("z"), 1)
            search_status("No matches" if english else "无匹配")
            send(0x0100, 0x08, 0x000E0001)
            send(0x0101, 0x08, 0xC00E0001)
            for ch in "first":
                send(0x0102, ord(ch), 1)
            search_status("Matches: 2" if english else "2 个匹配")
            for label in ("1 / 2", "2 / 2", "1 / 2"):
                press("f3")
                search_status(label)
            press("escape")
            save["wait_for"]("search closed", lambda: not view.elements(query_name, uia.UIA_EditControlTypeId))
            save_name = "Save all" if english else "全部保存"
            button = view.button(save_name)
            if button is not None and button.CurrentIsEnabled:
                view.click(save_name)
                save["wait_for"]("restored file saved", lambda: view.button(save_name),
                                 lambda node: node is not None and not node.CurrentIsEnabled)

        if phase == "home":
            press("f1")
            expect("F1 reopens help", lambda state: state["dialog"] == help_title and state["inside_dialog"])
            press("tab")
            expect("Close can be activated", lambda state: state["inside_dialog"] and focused_name(state) == close)
            press("enter")
            restored("Enter on Close restores Compare", original["focus"])

            # Move through the real toolbar tab order, which can omit disabled
            # controls based on the current profile.
            current = original
            for _ in range(12):
                press("tab")
                target = current["focus"]
                current = expect("Tab advances along the toolbar",
                                 lambda state: state["focus"] is not None and state["focus"] != target)
                if focused_name(current) == preferences:
                    break
            assert focused_name(current) == preferences, current
            press("enter")
            panel = expect("Enter opens Preferences",
                           lambda state: state["dialog"] == preferences and state["inside_dialog"])
            for _ in range(24):
                press("tab")
                target = panel["focus"]
                panel = expect("Tab remains inside Preferences",
                               lambda state: state["inside_dialog"] and state["focus"] != target)
            press("escape")
            restored("Escape restores Preferences", current["focus"])
            press("f1")
            expect("Help is open before forwarding a new comparison",
                   lambda state: state["dialog"] == help_title and state["inside_dialog"])
    except Exception as error:
        output.write_text(json.dumps({"steps": steps, "error": traceback.format_exc()}, indent=2), encoding="utf-8")
        raise
    output.write_text(json.dumps({"steps": steps}, indent=2), encoding="utf-8")


def run(executable, output):
    qa = runpy.run_path(str(Path(__file__).with_name("native-background.py")))
    output.mkdir(parents=True)
    files = [output / name for name in ("左 🧪.txt", "右.txt")]
    for file, content in zip(files, [b"first\r\na.b A.B a.bx aXb\r\n", b"first\na.b\n"], strict=True):
        file.write_bytes(content)
    settings = Path(os.environ["APPDATA"]) / "CodeComparison/Native/settings.json"
    hashes = {path: qa["sha256"](path) for path in [*files, settings]}
    cases = []
    for language, theme in (("en", "light"), ("zh-CN", "dark")):
        case_dir = output / language
        profile, env = qa["create_profile"](case_dir, aligned=False)
        env.pop("CCMP_QA_INTERACTIONS", None)
        config = profile / "settings.json"
        preferences = json.loads(config.read_text(encoding="utf-8"))
        preferences.update(language=language, theme=theme)
        config.write_text(json.dumps(preferences), encoding="utf-8")
        with background_process([executable], cwd=profile, environment=env) as app:
            frame = qa["read_marker"](profile, "home-ready", app)
            assert frame["pid"] == app.pid
            hwnd = main_window(app)
            is_iconic = bind(user, "IsIconic", w.BOOL, w.HWND)
            def wait_minimized(expected):
                deadline = time.monotonic() + 5
                while time.monotonic() < deadline:
                    assert_background(app._desktop)
                    assert owner(hwnd) == app.pid
                    if bool(is_iconic(hwnd)) == expected:
                        return
                    time.sleep(0.02)
                raise AssertionError(f"Expected IsIconic={expected} for the original window")
            reports = []
            for phase in ("home", "editor"):
                if phase == "editor":
                    wait_minimized(False)
                    checked(post_message(hwnd, 0x0112, 0xF020, 0))  # WM_SYSCOMMAND, SC_MINIMIZE
                    wait_minimized(True)
                    with app.launch([executable, *files], cwd=output, environment=env) as sender:
                        assert sender.pid != app.pid and sender.wait(6000) == 0
                    wait_minimized(False)
                    assert main_window(app) == hwnd
                    pair = qa["read_marker"](profile, "pair-ready", app)
                    assert pair["frame"]["pid"] == app.pid
                    assert [Path(path).resolve() for path in pair["pair"]["paths"]] == files
                report = case_dir / f"{phase}.json"
                command = [sys.executable, "-B", __file__, "--inspect",
                           main_window(app), app.pid, report, language, phase]
                with app.launch(command, cwd=profile, environment=env) as helper:
                    if helper.wait(45000) != 0:
                        raise RuntimeError(f"Focus checks failed; see {report}")
                reports.append(str(report))
            app.close_main_window(TITLE)
            assert app.wait(5000) == 0 and not app.process_ids()
        cases.append({"language": language, "theme": theme, "frame": frame, "reports": reports,
                      "restored_original_window": True, "sender_pid": sender.pid})
        print(f"{language} {theme}: home and editor focus passed", flush=True)
    assert all(qa["sha256"](path) == before for path, before in hashes.items())
    receipt = output / "result.json"
    receipt.write_text(json.dumps({"binary_sha256": qa["sha256"](executable), "cases": cases,
                                   "fixtures_verified": True, "settings_preserved": True}, indent=2),
                       encoding="utf-8")
    print(receipt, flush=True)


if __name__ == "__main__":
    if sys.argv[1:2] == ["--inspect"]:
        inspect(int(sys.argv[2]), int(sys.argv[3]), Path(sys.argv[4]), sys.argv[5], sys.argv[6])
    else:
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("--executable", type=Path, required=True)
        parser.add_argument("--output", type=Path, required=True)
        options = parser.parse_args()
        run(options.executable.resolve(strict=True), options.output.resolve())
