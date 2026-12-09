"""Test DPI handling in the actual Windows native workbench on a private desktop."""

import argparse
import ctypes as ct
from ctypes import wintypes as w
import json
import os
from pathlib import Path
import runpy
import sys


from background_desktop import (
    assert_background, background_process, bind, checked, kernel, user, window_owner,
)
from dpi_message_probe import verify_marshalling


QA = Path(__file__).resolve().parent
LEFT = "same\n左侧 🧪\nanchor a\nanchor b\nextra left\nlast\n"
RIGHT = "same\n右侧 🔎\nanchor a\nanchor b\nlast\n"
LEFT_EDITED = LEFT.replace("左侧 🧪", "右侧 🔎")
RIGHT_EDITED = RIGHT.replace("右侧 🔎", "左侧 🧪")
CASES = ("96-dpi", "144-dpi-before-open", "144-dpi-with-draft")


def raw_client_rect(hwnd):
    get = bind(user, "GetClientRect", w.BOOL, w.HWND, ct.POINTER(w.RECT))
    result = w.RECT()
    checked(get(hwnd, ct.byref(result)))
    return result


def size(rect):
    return [rect.right - rect.left, rect.bottom - rect.top]


def own_on_background(hwnd, pid):
    get_thread = bind(kernel, "GetCurrentThreadId", w.DWORD)
    thread_desktop = bind(user, "GetThreadDesktop", w.HANDLE, w.DWORD)
    assert_background(thread_desktop(get_thread()))
    owner = w.DWORD()
    if not window_owner(hwnd, ct.byref(owner)) or owner.value != pid:
        raise RuntimeError("The DPI target is outside the test workspace process")


def aware_thread():
    set_context = bind(user, "SetThreadDpiAwarenessContext", w.HANDLE, w.HANDLE)
    checked(set_context(ct.c_void_p(-4)))  # DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2


def apply_dpi(hwnd, pid):
    own_on_background(hwnd, pid)
    aware_thread()
    rect = w.RECT()
    get_rect = bind(user, "GetWindowRect", w.BOOL, w.HWND, ct.POINTER(w.RECT))
    get_dpi = bind(user, "GetDpiForWindow", w.UINT, w.HWND)
    send = bind(user, "SendMessageTimeoutW", w.LPARAM, w.HWND, w.UINT, w.WPARAM,
                w.LPARAM, w.UINT, w.UINT, ct.POINTER(ct.c_size_t))
    checked(get_rect(hwnd, ct.byref(rect)))
    before = size(raw_client_rect(hwnd))
    os_dpi = get_dpi(hwnd)
    assert os_dpi == 96 and before == [960, 600], (os_dpi, before)
    # The host still uses its 96-DPI frame. Keep its current nonclient width
    # and height while making the client area 1440x900 physical pixels.
    rect.right += 480
    rect.bottom += 300
    response = ct.c_size_t()
    checked(send(hwnd, 0x02E0, (144 << 16) | 144, ct.addressof(rect),
                 0x0022, 3000, ct.byref(response)))  # WM_DPICHANGED
    after = size(raw_client_rect(hwnd))
    assert response.value == 0 and after == [1440, 900], (response.value, after)
    return {"os_dpi_before": os_dpi, "os_dpi_after": get_dpi(hwnd), "client_before": before,
            "client_after": after, "message_dpi": 144}


def inspect(hwnd, pid, case, dpi, report, left_path, right_path):
    own_on_background(hwnd, pid)
    aware_thread()
    save = runpy.run_path(str(QA / "native-save.py"))
    window = save["SaveWindow"](hwnd, pid, report)
    wait_for = save["wait_for"]
    checks = {}
    screen_client = bind(user, "ScreenToClient", w.BOOL, w.HWND, ct.POINTER(w.POINT))

    def client_point(x, y):
        point = w.POINT(x, y)
        window.check_target(hwnd)
        checked(screen_client(hwnd, ct.byref(point)))
        return [point.x, point.y]

    def bounds(element):
        rect = element.CurrentBoundingRectangle
        return client_point(rect.left, rect.top) + client_point(rect.right, rect.bottom)

    def node(name, role):
        def find():
            items = window.elements(name, role)
            assert len(items) <= 1, name
            return items[0] if items else None

        return wait_for(name, find)

    def pane(side):
        return node(side + " text editor", window.uia.UIA_EditControlTypeId)

    def editor_value(side):
        return pane(side).GetCurrentPropertyValue(window.uia.UIA_ValueValuePropertyId)

    def width(box):
        return box[2] - box[0]

    def click_center(box):
        x = (box[0] + box[2]) // 2
        y = (box[1] + box[3]) // 2
        client_width, client_height = size(raw_client_rect(hwnd))
        assert 0 < x < client_width and 0 < y < client_height, (x, y)
        click = x | (y << 16)
        window.post(hwnd, 0x0200, 0, click)  # WM_MOUSEMOVE
        window.post(hwnd, 0x0201, 1, click)  # WM_LBUTTONDOWN
        window.post(hwnd, 0x0202, 0, click)  # WM_LBUTTONUP
        return [x, y]

    def check_drawer(dpi):
        # A drawer must not resize the side-by-side editing area.
        def frame_layout():
            return [bounds(pane(side)) for side in ("Left", "Right")]

        panes = wait_for("the current two-pane layout", frame_layout,
                         lambda items: all(width(box) >= 300 * dpi / 96 for box in items))
        client_width, client_height = size(raw_client_rect(hwnd))
        assert panes[0][2] <= panes[1][0]
        for box in panes:
            assert 0 <= box[0] < box[2] <= client_width and 0 <= box[1] < box[3] <= client_height, box
        click_center(bounds(node("Differences", window.uia.UIA_ButtonControlTypeId)))
        wait_for("the differences drawer", lambda: window.button("Close differences"))
        assert list(map(width, frame_layout())) == list(map(width, panes))
        click_center(bounds(node("Close differences", window.uia.UIA_ButtonControlTypeId)))
        wait_for("the differences drawer closed", lambda: window.button("Close differences"),
                 lambda candidate: candidate is None)
        checks.setdefault("panes", {})[str(dpi)] = panes
        return panes

    def click_arrow(source, target, dpi, panes):
        label = f"Copy change 1 from {source} to {target}"

        def arrow_bounds():
            arrow = window.button(label)
            if arrow is not None and arrow.CurrentIsEnabled:
                return bounds(arrow)

        arrow_rect = wait_for("the enabled arrow in the current DPI frame", arrow_bounds,
                              lambda box: box is not None and
                              abs(width(box) - round(24 * dpi / 96)) <= 1)
        assert panes[0][2] <= arrow_rect[0] < arrow_rect[2] <= panes[1][0], (arrow_rect, panes)
        checks.setdefault("arrows", []).append({"dpi": dpi, "action": label, "rect": arrow_rect,
                                                "physical_click": click_center(arrow_rect)})

    try:
        window_dpi = bind(user, "GetDpiForWindow", w.UINT, w.HWND)(hwnd)
        monitor = bind(user, "MonitorFromWindow", w.HANDLE, w.HWND, w.DWORD)(hwnd, 2)
        checked(monitor)
        scale = ct.c_int()
        get_scale = bind(ct.WinDLL("shcore"), "GetScaleFactorForMonitor", w.LONG,
                         w.HANDLE, ct.POINTER(ct.c_int))
        assert get_scale(monitor, ct.byref(scale)) == 0
        client = size(raw_client_rect(hwnd))
        checks.update(os_window_dpi=window_dpi, os_monitor_percent=scale.value,
                      client_pixels=client)
        if case.startswith("system-"):
            assert window_dpi == dpi and scale.value == round(100 * dpi / 96), checks
            assert client == [round(960 * dpi / 96), round(600 * dpi / 96)], checks
        panes = check_drawer(dpi)
        if dpi == 96:
            click_arrow("Left", "Right", dpi, panes)
            expected = (LEFT, RIGHT_EDITED)
        else:
            click_arrow("Right", "Left", dpi, panes)
            expected = (LEFT_EDITED, RIGHT)

        if case == "144-dpi-with-draft":
            wait_for("the first copied chunk becomes an unsaved draft", lambda: editor_value("Right"),
                     lambda value: value == RIGHT_EDITED)
            assert (left_path.read_bytes(), right_path.read_bytes()) == (
                LEFT.encode("utf-8"), RIGHT.encode("utf-8")
            )
            checks["dpi_event"] = apply_dpi(hwnd, pid)
            panes = check_drawer(144)
            wait_for("the same unsaved draft survives the DPI event", lambda: editor_value("Right"),
                     lambda value: value == RIGHT_EDITED)
            click_arrow("Left", "Right", 144, panes)
            expected = (LEFT, LEFT)
            checks["draft_preserved_across_dpi_change"] = True

        window.click(save["SAVE_ALL"])
        expected_bytes = tuple(text.encode("utf-8") for text in expected)
        wait_for("only the expected chunks were written",
                 lambda: (left_path.read_bytes(), right_path.read_bytes()),
                 lambda value: value == expected_bytes)
        wait_for("the saved comparison is clean", lambda: window.button(save["SAVE_ALL"]),
                 lambda item: item is not None and not item.CurrentIsEnabled)
        checks["copied_only_the_visible_chunks"] = True
    except Exception as error:
        report.write_text(json.dumps({"checks": checks, "error": str(error)}, indent=2),
                          encoding="utf-8")
        raise
    report.write_text(json.dumps(checks, indent=2), encoding="utf-8")


def run(executable, output, system_dpi=None):
    qa = runpy.run_path(str(QA / "native-background.py"))
    focus = runpy.run_path(str(QA / "native-focus.py"))
    output.mkdir(parents=True)
    probe = verify_marshalling(output / "dpi-marshalling") if system_dpi is None else None
    regular = Path(os.environ["APPDATA"]) / "CodeComparison/Native/settings.json"
    regular_hash = qa["sha256"](regular)
    cases = []
    scenarios = CASES if system_dpi is None else [f"system-{system_dpi}-dpi"]
    for case in scenarios:
        dpi = system_dpi or (144 if case == "144-dpi-before-open" else 96)
        directory = output / case
        profile, env = qa["create_profile"](directory, aligned=True)
        env.pop("CCMP_QA_INTERACTIONS", None)
        left, right = (directory / name for name in ("左 🧪.txt", "right.txt"))
        left.write_bytes(LEFT.encode("utf-8"))
        right.write_bytes(RIGHT.encode("utf-8"))
        with background_process([executable], cwd=directory, environment=env) as app:
            home = qa["read_marker"](profile, "home-ready", app)
            assert home["pid"] == app.pid
            required = system_dpi or 96
            if home["scale"] != required / 96:
                raise RuntimeError(
                    f"The test window opened at {home['scale'] * 96:g} DPI. "
                    f"This case requires {required} DPI."
                )
            assert home["viewport"] == [960, 600]
            hwnd = focus["main_window"](app)
            if case == "144-dpi-before-open":
                event = directory / "dpi-event.json"
                command = [sys.executable, "-B", __file__, "--apply", hwnd, app.pid, event]
                with app.launch(command, cwd=directory, environment=env) as handler:
                    assert handler.wait(8000) == 0
            with app.launch([executable, left, right], cwd=directory, environment=env) as sender:
                assert sender.pid != app.pid and sender.wait(6000) == 0
            pair = qa["read_marker"](profile, "pair-ready", app)
            assert pair["frame"]["pid"] == app.pid
            assert pair["frame"]["scale"] == dpi / 96 and pair["frame"]["viewport"] == [960, 600], pair
            assert pair["pair"]["projected"] and pair["pair"]["chunks"] == 2, pair
            assert [Path(path).resolve() for path in pair["pair"]["paths"]] == [left, right]
            report = directory / "checks.json"
            command = [sys.executable, "-B", __file__, "--inspect", hwnd, app.pid, case, dpi, report, left, right]
            with app.launch(command, cwd=directory, environment=env) as inspector:
                if inspector.wait(26000) != 0:
                    raise RuntimeError(f"{case} workbench verification failed. See {report}")
            app.close_main_window("CodeComparison")
            assert app.wait(5000) == 0 and not app.process_ids()
        cases.append({"case": case, "opening_frame": pair["frame"], "projected": True,
                      "checks": json.loads(report.read_text(encoding="utf-8")), "normal_exit": True})
        print(f"{case} passed", flush=True)
    assert qa["sha256"](regular) == regular_hash
    result = output / "result.json"
    result.write_text(json.dumps({"cases": cases, "settings_preserved": True, "probe": str(probe) if probe else None,
                                  "binary_sha256": qa["sha256"](executable)}, indent=2), encoding="utf-8")
    print(result, flush=True)


if __name__ == "__main__":
    if sys.argv[1:2] == ["--apply"]:
        event = apply_dpi(int(sys.argv[2]), int(sys.argv[3]))
        Path(sys.argv[4]).write_text(json.dumps(event, indent=2), encoding="utf-8")
    elif sys.argv[1:2] == ["--inspect"]:
        inspect(int(sys.argv[2]), int(sys.argv[3]), sys.argv[4], int(sys.argv[5]),
                Path(sys.argv[6]), Path(sys.argv[7]), Path(sys.argv[8]))
    else:
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("--executable", required=True, type=Path)
        parser.add_argument("--output", required=True, type=Path)
        parser.add_argument("--system-dpi", type=int, choices=(96, 144),
                            help="Require this actual monitor and window DPI and skip synthetic DPI messages")
        arguments = parser.parse_args()
        run(arguments.executable.resolve(strict=True), arguments.output.resolve(), arguments.system_dpi)
