"""Check Win32 RECT marshalling on a private desktop before sending a DPI event."""

import ctypes as ct
from ctypes import wintypes as w
import json
import os
from pathlib import Path
import runpy
import sys
import time
import background_desktop as desktop


WM_DPICHANGED = 0x02E0
TEST_DPI = 144
REPLY = 0xC3144
EXPECTED = (37, 43, 981, 639)
procedure = ct.WINFUNCTYPE(w.LPARAM, w.HWND, w.UINT, w.WPARAM, w.LPARAM)


class WindowClass(ct.Structure):
    _fields_ = [("style", w.UINT), ("handler", procedure), ("class_extra", ct.c_int),
                ("window_extra", ct.c_int), ("instance", w.HINSTANCE), ("icon", w.HICON),
                ("cursor", w.HANDLE), ("background", w.HBRUSH), ("menu", w.LPCWSTR),
                ("class_name", w.LPCWSTR)]


def receive(output):
    user, kernel, bind = desktop.user, desktop.kernel, desktop.bind
    get_thread = bind(kernel, "GetCurrentThreadId", w.DWORD)
    test_desktop = bind(user, "GetThreadDesktop", w.HANDLE, w.DWORD)(get_thread())
    desktop.assert_background(test_desktop)
    get_current_process = bind(kernel, "GetCurrentProcess", w.HANDLE)
    read_own_memory = bind(kernel, "ReadProcessMemory", w.BOOL, w.HANDLE, w.LPCVOID,
                           w.LPVOID, ct.c_size_t, ct.POINTER(ct.c_size_t))
    get_instance = bind(kernel, "GetModuleHandleW", w.HMODULE, w.LPCWSTR)
    default = bind(user, "DefWindowProcW", w.LPARAM, w.HWND, w.UINT, w.WPARAM, w.LPARAM)
    register = bind(user, "RegisterClassW", w.ATOM, ct.POINTER(WindowClass))
    create = bind(user, "CreateWindowExW", w.HWND, w.DWORD, w.LPCWSTR, w.LPCWSTR,
                  w.DWORD, ct.c_int, ct.c_int, ct.c_int, ct.c_int, w.HWND,
                  w.HMENU, w.HINSTANCE, w.LPVOID)
    quit_message = bind(user, "PostQuitMessage", None, ct.c_int)
    get_message = bind(user, "GetMessageW", w.BOOL, ct.POINTER(w.MSG), w.HWND, w.UINT, w.UINT)
    dispatch_message = bind(user, "DispatchMessageW", w.LPARAM, ct.POINTER(w.MSG))

    @procedure
    def handler(hwnd, message, value, data):
        if message == WM_DPICHANGED:
            rect = w.RECT()
            count = ct.c_size_t()
            readable = read_own_memory(get_current_process(), data, ct.byref(rect),
                                       ct.sizeof(rect), ct.byref(count))
            payload = [rect.left, rect.top, rect.right, rect.bottom] if readable else None
            (output / "observed.json").write_text(json.dumps({
                "pid": os.getpid(), "packed_dpi": value, "rect": payload,
                "rect_bytes": count.value,
            }), encoding="utf-8")
            return REPLY if readable and tuple(payload) == EXPECTED else 0
        if message == 0x0002:  # WM_DESTROY
            quit_message(0)
            return 0
        return default(hwnd, message, value, data)

    instance = desktop.checked(get_instance(None))
    info = WindowClass(handler=handler, instance=instance, class_name="CodeComparisonDpiProbe")
    desktop.checked(register(ct.byref(info)))
    hwnd = desktop.checked(create(0, info.class_name, "CodeComparison DPI probe", 0,
                                  0, 0, 32, 32, None, None, instance, None))
    (output / "ready.json").write_text(json.dumps({"pid": os.getpid(), "hwnd": hwnd}),
                                      encoding="utf-8")
    message = w.MSG()
    while (result := get_message(ct.byref(message), None, 0, 0)) != 0:
        if result == -1:
            raise ct.WinError(ct.get_last_error())
        dispatch_message(ct.byref(message))


def deliver(hwnd, pid, output):
    get_thread = desktop.bind(desktop.kernel, "GetCurrentThreadId", w.DWORD)
    thread_desktop = desktop.bind(desktop.user, "GetThreadDesktop", w.HANDLE, w.DWORD)
    surface = thread_desktop(get_thread())

    def check_target():
        desktop.assert_background(surface)
        owner = w.DWORD()
        if not desktop.window_owner(hwnd, ct.byref(owner)) or owner.value != pid:
            raise RuntimeError("The DPI target is outside the probe process")

    try:
        check_target()
        send = desktop.bind(desktop.user, "SendMessageTimeoutW", w.LPARAM, w.HWND,
                            w.UINT, w.WPARAM, w.LPARAM, w.UINT, w.UINT, ct.POINTER(ct.c_size_t))
        rect = w.RECT(*EXPECTED)
        packed_dpi = (TEST_DPI << 16) | TEST_DPI
        reply = ct.c_size_t()
        desktop.checked(send(hwnd, WM_DPICHANGED, packed_dpi, ct.addressof(rect),
                             0x0022, 2000, ct.byref(reply)))
        observed = json.loads((output / "observed.json").read_text(encoding="utf-8"))
        if (reply.value != REPLY or observed["rect"] != list(EXPECTED)
                or observed["pid"] != pid or observed["packed_dpi"] != packed_dpi
                or observed["rect_bytes"] != ct.sizeof(w.RECT)):
            raise RuntimeError("Windows did not marshal the DPI rectangle to the probe")
        check_target()
        desktop.checked(desktop.post_message(hwnd, 0x0010, 0, 0))  # WM_CLOSE
    except Exception as error:
        (output / "sender-error.json").write_text(json.dumps({"error": repr(error)}),
                                                   encoding="utf-8")
        raise


def verify_marshalling(output):
    qa = runpy.run_path(str(Path(__file__).with_name("native-background.py")))
    output.mkdir()
    env = os.environ.copy()
    with desktop.background_process([sys.executable, "-B", __file__, "--receive", output],
                                    cwd=output, environment=env) as app:
        ready = qa["read_marker"](output, "ready", app)
        if ready["pid"] != app.pid:
            raise RuntimeError("The probe startup record belongs to another process")
        command = [sys.executable, "-B", __file__, "--send", ready["hwnd"], app.pid, output]
        with app.launch(command, cwd=output, environment=env) as sender:
            if sender.wait(5000) != 0:
                raise RuntimeError(f"DPI marshalling test failed. See {output}")
        exit_code = app.wait(5000)
        assert exit_code == 0, f"Probe receiver exited {exit_code:#x}"
        deadline = time.monotonic() + 2
        while app.process_ids() and time.monotonic() < deadline:
            time.sleep(0.02)
        assert not app.process_ids()
    return output / "observed.json"


if __name__ == "__main__":
    if sys.argv[1:2] == ["--receive"]:
        receive(Path(sys.argv[2]))
    elif sys.argv[1:2] == ["--send"]:
        deliver(int(sys.argv[2]), int(sys.argv[3]), Path(sys.argv[4]))
