"""Verify safe document saves through the GPUI Windows workbench."""

import argparse
import codecs
import ctypes as ct
from ctypes import wintypes as w
import json
import os
from pathlib import Path
import runpy
import struct
import sys
import time

from comtypes import COMError

from background_desktop import (
    assert_background, background_process, bind, checked, enum_windows, kernel,
    post_message, user, window_callback, window_owner, window_title, window_visible,
)


MIXED = "原文 🧪\r\nsecond\nthird\rend"
LEGACY = "中文\r\n末尾\r\n"
SAVE_ALL = "Save all"
RELOAD = "Reload…"
UTF8_COPY = "Save as UTF-8…"
PREFIX = "甲🧪"
SECOND_TAB_PREFIX = "第二个标签 "
UIA_E_ELEMENTNOTAVAILABLE = 0x80040201


def wait_for(description, read, accepts=bool, timeout=15):
    observed = None
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        try:
            observed = read()
            if accepts(observed):
                return observed
        except COMError as error:
            if (error.hresult & 0xFFFFFFFF) != UIA_E_ELEMENTNOTAVAILABLE:
                raise
            observed = "UI Automation element was replaced during a frame"
        time.sleep(0.02)
    raise AssertionError(f"{description}: last result {observed!r}")


def owns(hwnd, pid):
    actual = w.DWORD()
    return window_owner(hwnd, ct.byref(actual)) and actual.value == pid


def file_bytes(path):
    try:
        return path.read_bytes()
    except FileNotFoundError:
        return None


def editor_newlines(text):
    return text.replace("\r\n", "\n").replace("\r", "\n")


class SaveWindow:
    def __init__(self, hwnd, pid, report):
        from comtypes import client

        self.hwnd = hwnd
        self.pid = pid
        thread = bind(kernel, "GetCurrentThreadId", w.DWORD)()
        self.desktop = bind(user, "GetThreadDesktop", w.HANDLE, w.DWORD)(thread)
        self.check_target(hwnd)
        client.gen_dir = str(report.parent / "comtypes-gen")
        Path(client.gen_dir).mkdir(exist_ok=True)
        self.uia = client.GetModule("UIAutomationCore.dll")
        self.automation = client.CreateObject(self.uia.CUIAutomation, interface=self.uia.IUIAutomation)
        self.root = self.automation.ElementFromHandle(hwnd)
        assert self.root.CurrentProcessId == pid
        # Expose the focused test control over UI Automation on this desktop.
        self.post(hwnd, 0x0006, 1)  # WM_ACTIVATE, WA_ACTIVE

    def check_target(self, hwnd):
        assert_background(self.desktop)
        if not owns(hwnd, self.pid):
            raise RuntimeError("The target does not belong to the test process")

    def post(self, hwnd, message, value=0, detail=0):
        self.check_target(hwnd)
        checked(post_message(hwnd, message, value, detail))

    def elements(self, name, role):
        self.check_target(self.hwnd)
        role_condition = self.automation.CreatePropertyCondition(self.uia.UIA_ControlTypePropertyId, role)
        if any(ord(char) > 0xffff for char in name):
            # Compare returned names directly for non-BMP tab titles. The UIA
            # property condition can miss an otherwise visible emoji name.
            nodes = self.root.FindAll(self.uia.TreeScope_Descendants, role_condition)
            matches = (nodes.GetElement(i) for i in range(nodes.Length))
            return [node for node in matches if node.CurrentName == name]
        condition = self.automation.CreateAndCondition(
            self.automation.CreatePropertyCondition(self.uia.UIA_NamePropertyId, name),
            role_condition,
        )
        nodes = self.root.FindAll(self.uia.TreeScope_Descendants, condition)
        return [nodes.GetElement(i) for i in range(nodes.Length)]

    def button(self, name):
        candidates = self.elements(name, self.uia.UIA_ButtonControlTypeId)
        if len(candidates) > 1:
            raise AssertionError(f"Ambiguous button {name!r}")
        return candidates[0] if candidates else None

    def click(self, name):
        def invoke_pattern():
            node = self.button(name)
            if node is None or not node.CurrentIsEnabled:
                return None
            assert node.CurrentProcessId == self.pid
            return node.GetCurrentPattern(self.uia.UIA_InvokePatternId).QueryInterface(
                self.uia.IUIAutomationInvokePattern
            )

        def invoke():
            pattern = wait_for(name + " enabled", invoke_pattern)
            try:
                pattern.Invoke()
            except COMError as error:
                # A re-render can replace the button between lookup and Invoke.
                if (error.hresult & 0xFFFFFFFF) != UIA_E_ELEMENTNOTAVAILABLE:
                    raise
                return False
            return True

        wait_for(name + " clicked", invoke)

    def editor(self, side="Left"):
        candidates = self.elements(side + " text editor", self.uia.UIA_EditControlTypeId)
        assert len(candidates) <= 1, f"Expected one {side} editor, found {len(candidates)}"
        if not candidates:
            return None
        assert candidates[0].CurrentProcessId == self.pid
        return candidates[0]

    def text(self):
        editor = self.editor()
        if editor is None:
            return None
        value = editor.GetCurrentPropertyValue(self.uia.UIA_ValueValuePropertyId)
        return editor_newlines(value) if isinstance(value, str) else None

    def edit(self, inserted, side="Left"):
        def request_editor_focus():
            editor = self.editor(side)
            if editor is None:
                return False
            editor.SetFocus()
            return True

        wait_for(f"request {side} editor focus", request_editor_focus)
        wait_for(f"{side} editor focused", lambda: self.editor(side),
                 lambda editor: editor is not None and editor.CurrentHasKeyboardFocus)
        # Home positions the caret at the start of the first sample line.
        scan = 1 | (0x47 << 16) | (1 << 24)
        self.post(self.hwnd, 0x0100, 0x24, scan)  # WM_KEYDOWN, VK_HOME
        self.post(self.hwnd, 0x0101, 0x24, scan | 0xC0000000)
        encoded = inserted.encode("utf-16-le")
        for (part,) in struct.iter_unpack("<H", encoded):
            self.post(self.hwnd, 0x0102, part, 1)  # WM_CHAR

    def file_dialog(self, target, suggested_name=None, expected_filter=None, select_directory=False):
        get_class = bind(user, "GetClassNameW", ct.c_int, w.HWND, w.LPWSTR, ct.c_int)
        get_item = bind(user, "GetDlgItem", w.HWND, w.HWND, ct.c_int)
        control_id = bind(user, "GetDlgCtrlID", ct.c_int, w.HWND)
        enum_children = bind(user, "EnumChildWindows", w.BOOL, w.HWND, window_callback, w.LPARAM)
        send = bind(user, "SendMessageTimeoutW", w.LPARAM, w.HWND, w.UINT, w.WPARAM,
                    w.LPARAM, w.UINT, w.UINT, ct.POINTER(ct.c_size_t))

        def name(hwnd, getter):
            text = ct.create_unicode_buffer(256)
            getter(hwnd, text, len(text))
            return text.value

        def dialogue():
            matches = []

            @window_callback
            def visit(hwnd, _):
                if owns(hwnd, self.pid) and window_visible(hwnd) and name(hwnd, get_class) == "#32770":
                    if get_item(hwnd, 1):
                        matches.append(hwnd)
                return True

            self.check_target(self.hwnd)
            checked(enum_windows(self.desktop, visit, 0))
            assert len(matches) <= 1, matches
            return matches[0] if matches else None

        hwnd = wait_for("the Windows file dialog", dialogue)
        title = name(hwnd, window_title)
        if expected_filter:
            # The shell exposes the selected file type through a combo box.
            dialog = self.automation.ElementFromHandle(hwnd)
            def filter_names():
                combos = dialog.FindAll(self.uia.TreeScope_Descendants,
                    self.automation.CreatePropertyCondition(self.uia.UIA_ControlTypePropertyId,
                                                           self.uia.UIA_ComboBoxControlTypeId))
                values = []
                for i in range(combos.Length):
                    combo = combos.GetElement(i)
                    value = combo.GetCurrentPropertyValue(self.uia.UIA_ValueValuePropertyId)
                    if isinstance(value, str):
                        values.append(value)
                    children = combo.FindAll(self.uia.TreeScope_Descendants, self.automation.CreateTrueCondition())
                    values.extend(children.GetElement(j).CurrentName or "" for j in range(children.Length))
                return values
            wait_for("selected file type " + expected_filter, filter_names,
                     lambda names: any(value.startswith(expected_filter) for value in names))
        if target is None:
            self.post(hwnd, 0x0010)  # WM_CLOSE
            wait_for("the file dialog closes", dialogue, lambda active: active is None)
            return title
        ok = get_item(hwnd, 1)

        def field_text(control):
            self.check_target(control)
            text = ct.create_unicode_buffer(1024)
            count = ct.c_size_t()
            checked(send(control, 0x000D, len(text), ct.addressof(text), 0x0002, 2000,
                         ct.byref(count)))  # WM_GETTEXT
            return text.value

        def edit_fields():
            fields = []

            @window_callback
            def visit(control, _):
                if window_visible(control) and name(control, get_class) == "Edit":
                    fields.append(control)
                return True

            self.check_target(hwnd)
            enum_children(hwnd, visit, 0)
            return fields

        # Save As can omit the extension in its initial value. Never rely
        # on localized labels, and verify the complete replacement path below.
        def fields():
            return [(control, control_id(control), field_text(control) if suggested_name else None)
                    for control in edit_fields()]

        def matches(items):
            if suggested_name:
                names = {suggested_name, Path(suggested_name).stem}
                return [control for control, _, value in items if value in names]
            return [control for control, item, _ in items if item in (1148, 1152)]

        matching = matches(wait_for("the file name field", fields, matches))
        assert len(matching) == 1, matching
        field = matching[0]
        self.check_target(field)
        text = ct.create_unicode_buffer(str(target))
        written = ct.c_size_t()
        def submit():
            self.check_target(field)
            if suggested_name:
                assert not target.exists()
                # A direct WM_SETTEXT can leave the shell's selected file unchanged.
                # Replace the selection so the edit sends change notifications.
                checked(send(field, 0x00B1, 0, -1, 0x0002, 2000, ct.byref(written)))  # EM_SETSEL
                checked(send(field, 0x00C2, 1, ct.addressof(text), 0x0002, 2000,
                             ct.byref(written)))  # EM_REPLACESEL
                time.sleep(0.35)  # Let the shell process its selection change.
            else:
                checked(send(field, 0x000C, 0, ct.addressof(text), 0x0002, 2000,
                             ct.byref(written)))  # WM_SETTEXT
                assert written.value
            assert field_text(field) == str(target)
            self.check_target(ok)
            self.post(hwnd, 0x0111, 1, ok)  # WM_COMMAND, IDOK

        submit()
        if suggested_name:
            popup = bind(user, "GetLastActivePopup", w.HWND, w.HWND)

            def result():
                if dialogue() is None:
                    return "closed"
                modal = popup(hwnd)
                if modal and modal != hwnd and owns(modal, self.pid) and window_visible(modal):
                    if get_item(modal, 6) and get_item(modal, 7):
                        return modal

            modal = wait_for("Save As result", result)
            if modal != "closed":
                # Never accept an overwrite. The first shell selection may
                # have raced the initial folder load. Reject it before retry.
                self.post(modal, 0x0111, 7, get_item(modal, 7))  # IDNO
                wait_for("prompt dismissed", lambda: not window_visible(modal))
                assert dialogue() == hwnd and not target.exists()
                submit()
        if select_directory:
            # The shell can first navigate into a typed directory. Confirm
            # again only after its address bar shows the exact target.
            def directory_state():
                if dialogue() is None:
                    return "closed"
                dialog = self.automation.ElementFromHandle(hwnd)
                bars = dialog.FindAll(self.uia.TreeScope_Descendants,
                    self.automation.CreatePropertyCondition(self.uia.UIA_ControlTypePropertyId,
                                                           self.uia.UIA_ToolBarControlTypeId))
                addresses = [bars.GetElement(i).CurrentName or "" for i in range(bars.Length)]
                if any(name.endswith(str(target)) for name in addresses):
                    return "entered"
                return addresses
            stage = wait_for("selected shell directory", directory_state, lambda value: isinstance(value, str))
            if stage == "entered":
                self.post(hwnd, 0x0111, 1, ok)
        wait_for("the file dialog closes", dialogue, lambda active: active is None)
        return title


def verify_reload(view, left, expected):
    view.click(RELOAD)
    view.click("Discard and continue")
    expected_text = editor_newlines(expected.decode("utf-8-sig"))
    wait_for("reload installs the external text", view.text, lambda text: text == expected_text)
    assert file_bytes(left) == expected


def inspect(hwnd, pid, report, kind, left, right, copy):
    view = SaveWindow(hwnd, pid, report)
    checks = []
    original = left.read_bytes()
    try:
        source = LEGACY if kind == "encoding" else MIXED
        expected_text = editor_newlines(source)
        wait_for("the opened fixture is displayed", view.text, lambda text: text == expected_text)
        prefix = SECOND_TAB_PREFIX if kind == "tabs" else PREFIX
        view.edit(prefix)
        draft = prefix + expected_text
        wait_for("the editor accepted the UTF-16 keyboard input", view.text, lambda text: text == draft)
        if kind == "tab-draft":
            assert file_bytes(left) == original
            report.write_text(json.dumps({"checks": ["Retained the first tab's unsaved draft"]},
                                         indent=2), encoding="utf-8")
            return
        view.click(SAVE_ALL)
        if kind == "conflict":
            expected = codecs.BOM_UTF8 + (PREFIX + MIXED).encode("utf-8")
            wait_for("normal save preserves original BOM and mixed EOL", lambda: file_bytes(left),
                     lambda data: data == expected)
            # The window chrome and the transient notice can both expose "Close".
            wait_for("the workbench has acknowledged the save", lambda: view.button(SAVE_ALL),
                     lambda node: node is not None and not node.CurrentIsEnabled)
            checks.append("Saved Chinese and emoji with UTF-8 BOM and exact mixed EOL")

            view.edit("本地 ")
            draft = "本地 " + draft
            wait_for("the second draft is displayed", view.text, lambda text: text == draft)
            outside = codecs.BOM_UTF8 + "磁盘编辑\r\nsecond\r\n".encode("utf-8")
            left.write_bytes(outside)
            view.click(SAVE_ALL)
            wait_for("external change offers Reload", lambda: view.button(RELOAD))
            assert file_bytes(left) == outside
            wait_for("the failed save retains the draft", view.text, lambda text: text == draft)
            view.click("Cancel")
            wait_for("Cancel dismisses the save report", lambda: view.button(RELOAD),
                     lambda node: node is None)
            assert file_bytes(left) == outside
            wait_for("Cancel retains the draft", view.text, lambda text: text == draft)
            checks.append("Blocked overwriting external changes and retained the draft after Cancel")

            view.click(SAVE_ALL)
            verify_reload(view, left, outside)
            checks.append("Reloaded external bytes after explicit discard confirmation")
        elif kind == "tabs":
            saved = codecs.BOM_UTF8 + (prefix + MIXED).encode("utf-8")
            wait_for("the second tab saved the shared file", lambda: file_bytes(left),
                     lambda data: data == saved)
            view.click(f"{left.name} ↔ {right.name}, unsaved changes")
            first_draft = PREFIX + expected_text
            wait_for("switching tabs restores the older draft", view.text, lambda text: text == first_draft)
            view.click(SAVE_ALL)
            wait_for("the older tab offers to reload the newer save", lambda: view.button(RELOAD))
            assert file_bytes(left) == saved
            wait_for("the older draft survives the conflict", view.text, lambda text: text == first_draft)
            checks.append("The older tab was blocked from overwriting the second tab's save")
            verify_reload(view, left, saved)
            checks.append("Reloaded the other tab's save and retained its exact bytes")
        else:
            wait_for("encoding loss offers a UTF-8 copy", lambda: view.button(UTF8_COPY))
            assert file_bytes(left) == original and not copy.exists()
            wait_for("encoding loss retains the draft", view.text, lambda text: text == draft)
            checks.append("Blocked saving an emoji to GB2312 and kept the original bytes")
            view.click(UTF8_COPY)
            view.file_dialog(None)
            wait_for("cancelled UTF-8 copy can be retried", lambda: view.button(UTF8_COPY),
                     lambda node: node is not None and node.CurrentIsEnabled)
            assert view.text() == draft and file_bytes(left) == original and not copy.exists()
            checks.append("Cancelled the native Save As dialog and retained the draft for retry")
            view.click(UTF8_COPY)
            title = view.file_dialog(copy, left.name)
            expected = (PREFIX + LEGACY).encode("utf-8")
            wait_for("the UTF-8 copy preserves CRLF", lambda: file_bytes(copy), lambda data: data == expected)
            assert file_bytes(left) == original
            wait_for("the saved UTF-8 copy remains open", view.text, lambda text: text == draft)
            checks.append(f"Saved Chinese and emoji to a new UTF-8 copy through {title!r}")
            wait_for("recovered document is clean before the next edit", lambda: view.button(SAVE_ALL),
                     lambda node: node is not None and not node.CurrentIsEnabled)
            view.edit("续🧫")
            wait_for("edit in the recovered document", view.text, lambda value: value == "续🧫" + draft)
            view.click(SAVE_ALL)
            wait_for("ordinary save updates the UTF-8 copy", lambda: file_bytes(copy),
                     lambda data: data == "续🧫".encode() + expected)
            assert file_bytes(left) == original
            checks.append("A subsequent normal save updated only the UTF-8 copy and preserved CRLF")
        wait_for("the saved or reloaded pane is clean", lambda: view.button(SAVE_ALL),
                 lambda node: node is not None and not node.CurrentIsEnabled)
    except Exception as error:
        condition = view.automation.CreatePropertyCondition(
            view.uia.UIA_ControlTypePropertyId, view.uia.UIA_ButtonControlTypeId)
        nodes = view.root.FindAll(view.uia.TreeScope_Descendants, condition)
        buttons = [nodes.GetElement(i).CurrentName for i in range(nodes.Length)]
        report.write_text(json.dumps({"checks": checks, "error": str(error), "buttons": buttons},
                                     indent=2), encoding="utf-8")
        raise
    report.write_text(json.dumps({"checks": checks}, indent=2), encoding="utf-8")


def run(executable, output):
    helpers = runpy.run_path(str(Path(__file__).with_name("native-background.py")))
    focus = runpy.run_path(str(Path(__file__).with_name("native-focus.py")))
    output.mkdir(parents=True)
    settings = Path(os.environ["APPDATA"]) / "CodeComparison/Native/settings.json"
    settings_hash = helpers["sha256"](settings)
    reports = {}
    for kind in ("conflict", "encoding", "tabs"):
        directory = output / kind
        profile, env = helpers["create_profile"](directory, aligned=kind == "encoding")
        env.pop("CCMP_QA_INTERACTIONS", None)
        left, right, copy = (directory / name for name in ("左 🧪.txt", "right.txt", "UTF-8 副本 🧪.txt"))
        source = LEGACY.encode("gb2312") if kind == "encoding" else codecs.BOM_UTF8 + MIXED.encode("utf-8")
        left.write_bytes(source)
        right_bytes = b"comparison text\n"
        right.write_bytes(right_bytes)
        arguments = [left, right]
        if kind == "encoding":
            saved = directory / "恢复 #1.meldcmp"
            saved.write_text(f"[Comparison]\ntype=File\nuris={left.as_uri()};\n    {right.as_uri()}\n"
                             "# codecomparison-file-view: text\n# codecomparison-decoders: GB2312;auto\n",
                             encoding="utf-8-sig")
            arguments = []
        report = directory / "result.json"
        with background_process([executable, *arguments], cwd=profile, environment=env) as app:
            if kind == "encoding":
                helpers["read_marker"](profile, "home-ready", app)
                with app.launch([executable, "--comparison-file", saved.name],
                                cwd=directory, environment=env) as sender:
                    assert sender.pid != app.pid and sender.wait(6000) == 0
            pair = helpers["read_marker"](profile, "pair-ready", app)
            assert pair["frame"]["pid"] == app.pid
            assert [Path(path).resolve() for path in pair["pair"]["paths"]] == [left, right]

            def check_window(phase, path):
                command = [sys.executable, "-B", __file__, "--inspect", focus["main_window"](app),
                           app.pid, path, phase, left, right, copy]
                with app.launch(command, cwd=directory, environment=env) as helper:
                    if helper.wait(60000) != 0:
                        try:
                            detail = path.read_text(encoding="utf-8")
                        except OSError:
                            detail = "no result report was written"
                        raise RuntimeError(f"{phase} save regression failed; see {path}: {detail}")

            if kind == "tabs":
                check_window("tab-draft", directory / "draft.json")
                other_right = directory / "right-2.txt"
                other_bytes = b"second comparison\n"
                other_right.write_bytes(other_bytes)
                with app.launch([executable, left, other_right], cwd=directory, environment=env) as sender:
                    assert sender.pid != app.pid and sender.wait(6000) == 0
                helpers["wait_recents"](profile, app, lambda items: items and
                                        helpers["recent_paths"](items[0]) == [left, other_right])
            check_window(kind, report)
            if kind == "encoding":
                helpers["wait_recents"](profile, app, lambda items: items and
                                        helpers["recent_paths"](items[0]) == [copy, right])
            if kind == "tabs":
                assert other_right.read_bytes() == other_bytes
            app.close_main_window("Compare")
            assert app.wait(5000) == 0 and not app.process_ids()
        assert right.read_bytes() == right_bytes
        reports[kind] = {"report": str(report), "frame": pair["frame"],
                         "aligned": pair["pair"]["aligned"], "normal_exit": True,
                         "projected": pair["pair"]["projected"],
                         "source_sha256": helpers["sha256"](left), "copy_sha256": helpers["sha256"](copy)}
        print(f"{kind}: save checks passed", flush=True)
    assert helpers["sha256"](settings) == settings_hash
    receipt = output / "result.json"
    receipt.write_text(json.dumps({"cases": reports, "settings_preserved": True,
                                   "binary_sha256": helpers["sha256"](executable)}, indent=2),
                       encoding="utf-8")
    print(receipt, flush=True)


if __name__ == "__main__":
    if sys.argv[1:2] == ["--inspect"]:
        inspect(int(sys.argv[2]), int(sys.argv[3]), Path(sys.argv[4]), sys.argv[5],
                Path(sys.argv[6]), Path(sys.argv[7]), Path(sys.argv[8]))
    else:
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("--executable", type=Path, required=True)
        parser.add_argument("--output", type=Path, required=True)
        options = parser.parse_args()
        run(options.executable.resolve(strict=True), options.output.resolve())
