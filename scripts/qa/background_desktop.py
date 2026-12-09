"""Run one process tree on a temporary non-input Win32 desktop."""

import ctypes as ct
from ctypes import wintypes as w
from contextlib import contextmanager
from pathlib import Path
import subprocess
import time
from uuid import uuid4


class StartupInfo(ct.Structure):
    _fields_ = [
        ("cb", w.DWORD), ("reserved", w.LPWSTR), ("desktop", w.LPWSTR),
        ("title", w.LPWSTR), ("x", w.DWORD), ("y", w.DWORD),
        ("width", w.DWORD), ("height", w.DWORD), ("columns", w.DWORD),
        ("rows", w.DWORD), ("fill", w.DWORD), ("flags", w.DWORD),
        ("show", w.WORD), ("reserved_bytes", w.WORD),
        ("reserved_data", w.LPVOID), ("stdin", w.HANDLE),
        ("stdout", w.HANDLE), ("stderr", w.HANDLE),
    ]


class ProcessInfo(ct.Structure):
    _fields_ = [
        ("process", w.HANDLE), ("thread", w.HANDLE),
        ("pid", w.DWORD), ("tid", w.DWORD),
    ]


class BasicLimits(ct.Structure):
    _fields_ = [
        ("per_process_time", ct.c_int64), ("per_job_time", ct.c_int64),
        ("flags", w.DWORD), ("min_working_set", ct.c_size_t),
        ("max_working_set", ct.c_size_t), ("active_processes", w.DWORD),
        ("affinity", ct.c_size_t), ("priority", w.DWORD), ("scheduling", w.DWORD),
    ]


class JobLimits(ct.Structure):
    _fields_ = [
        ("basic", BasicLimits), ("io", ct.c_uint64 * 6),
        ("per_process_memory", ct.c_size_t), ("per_job_memory", ct.c_size_t),
        ("peak_process_memory", ct.c_size_t), ("peak_job_memory", ct.c_size_t),
    ]


class MemoryCounters(ct.Structure):
    _fields_ = [
        ("cb", w.DWORD), ("page_faults", w.DWORD),
        ("peak_working_set", ct.c_size_t), ("working_set", ct.c_size_t),
        ("quota", ct.c_size_t * 4), ("pagefile", ct.c_size_t),
        ("peak_pagefile", ct.c_size_t), ("private", ct.c_size_t),
    ]


def bind(dll, name, result, *args):
    function = getattr(dll, name)
    function.restype = result
    function.argtypes = args
    return function


kernel = ct.WinDLL("kernel32", use_last_error=True)
user = ct.WinDLL("user32", use_last_error=True)
create_desktop = bind(user, "CreateDesktopW", w.HANDLE, w.LPCWSTR, w.LPCWSTR,
                      w.LPVOID, w.DWORD, w.DWORD, w.LPVOID)
close_desktop = bind(user, "CloseDesktop", w.BOOL, w.HANDLE)
desktop_info = bind(user, "GetUserObjectInformationW", w.BOOL, w.HANDLE,
                   ct.c_int, w.LPVOID, w.DWORD, w.LPVOID)
close_handle = bind(kernel, "CloseHandle", w.BOOL, w.HANDLE)
create_job = bind(kernel, "CreateJobObjectW", w.HANDLE, w.LPVOID, w.LPCWSTR)
set_job = bind(kernel, "SetInformationJobObject", w.BOOL,
               w.HANDLE, ct.c_int, w.LPVOID, w.DWORD)
query_job = bind(kernel, "QueryInformationJobObject", w.BOOL,
                 w.HANDLE, ct.c_int, w.LPVOID, w.DWORD, w.LPVOID)
assign_job = bind(kernel, "AssignProcessToJobObject", w.BOOL, w.HANDLE, w.HANDLE)
create_process = bind(kernel, "CreateProcessW", w.BOOL, w.LPCWSTR, w.LPWSTR,
                      w.LPVOID, w.LPVOID, w.BOOL, w.DWORD, w.LPVOID,
                      w.LPCWSTR, ct.POINTER(StartupInfo), ct.POINTER(ProcessInfo))
resume_thread = bind(kernel, "ResumeThread", w.DWORD, w.HANDLE)
terminate_process = bind(kernel, "TerminateProcess", w.BOOL, w.HANDLE, w.UINT)
terminate_job = bind(kernel, "TerminateJobObject", w.BOOL, w.HANDLE, w.UINT)
wait_handle = bind(kernel, "WaitForSingleObject", w.DWORD, w.HANDLE, w.DWORD)
exit_code = bind(kernel, "GetExitCodeProcess", w.BOOL, w.HANDLE, ct.POINTER(w.DWORD))
open_process = bind(kernel, "OpenProcess", w.HANDLE, w.DWORD, w.BOOL, w.DWORD)
process_memory = bind(kernel, "K32GetProcessMemoryInfo", w.BOOL,
                      w.HANDLE, ct.POINTER(MemoryCounters), w.DWORD)
process_image = bind(kernel, "QueryFullProcessImageNameW", w.BOOL, w.HANDLE,
                     w.DWORD, w.LPWSTR, ct.POINTER(w.DWORD))
window_callback = ct.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
enum_windows = bind(user, "EnumDesktopWindows", w.BOOL, w.HANDLE, window_callback, w.LPARAM)
window_owner = bind(user, "GetWindowThreadProcessId", w.DWORD, w.HWND, ct.POINTER(w.DWORD))
window_visible = bind(user, "IsWindowVisible", w.BOOL, w.HWND)
window_title = bind(user, "GetWindowTextW", ct.c_int, w.HWND, w.LPWSTR, ct.c_int)
post_message = bind(user, "PostMessageW", w.BOOL, w.HWND, w.UINT, w.WPARAM, w.LPARAM)
set_window_pos = bind(user, "SetWindowPos", w.BOOL, w.HWND, w.HWND,
                      ct.c_int, ct.c_int, ct.c_int, ct.c_int, w.UINT)


def checked(value):
    if not value:
        raise ct.WinError(ct.get_last_error())
    return value


class BackgroundProcess:
    def __init__(self, name, desktop, job, info, started_ns):
        self.desktop = name
        self._desktop = desktop
        self.job = job
        self.handle = info.process
        self.pid = info.pid
        self.started_ns = started_ns

    def launch(self, arguments, *, cwd, environment):
        return _launch(arguments, cwd, environment, self.desktop, self._desktop, self.job)

    def reclaim(self):
        assert_background(self._desktop)
        checked(terminate_job(self.job, 1))

    def _main_window(self, title):
        # GPUI and WebView2 may have visible auxiliary windows. Require the
        # main window's title as well as ownership on the private desktop.
        assert_background(self._desktop)
        owned = []

        def matches(handle):
            pid = w.DWORD()
            if not window_owner(handle, ct.byref(pid)) or pid.value != self.pid or not window_visible(handle):
                return False
            name = ct.create_unicode_buffer(len(title.encode("utf-16-le")) // 2 + 2)
            return bool(window_title(handle, name, len(name))) and name.value == title

        @window_callback
        def visit(handle, _):
            if matches(handle):
                owned.append(handle)
            return True

        checked(enum_windows(self._desktop, visit, 0))
        if len(owned) != 1:
            raise RuntimeError(f"PID {self.pid} has {len(owned)} visible {title!r} windows on the test desktop")
        assert_background(self._desktop)
        if not matches(owned[0]):
            raise RuntimeError("Test window could no longer be identified")
        return owned[0]

    def close_main_window(self, title):
        checked(post_message(self._main_window(title), 0x0010, 0, 0))  # WM_CLOSE

    def window_and_monitor_dpi(self, title):
        hwnd = self._main_window(title)
        dpi = bind(user, "GetDpiForWindow", w.UINT, w.HWND)(hwnd)
        monitor = bind(user, "MonitorFromWindow", w.HANDLE, w.HWND, w.DWORD)(hwnd, 2)
        checked(monitor)
        percent = ct.c_int()
        get_scale = bind(ct.WinDLL("shcore"), "GetScaleFactorForMonitor", w.LONG,
                         w.HANDLE, ct.POINTER(ct.c_int))
        status = get_scale(monitor, ct.byref(percent))
        if status != 0 or not dpi:
            raise RuntimeError(("Reading test window DPI", status, dpi))
        return dpi, percent.value

    def resize_main_window(self, title, width, height):
        # Exercise a tall viewport on the private desktop even on a small monitor.
        # Keep the position, Z order and focus, and bypass track-size clamping.
        checked(set_window_pos(self._main_window(title), None, 0, 0, width, height,
                               0x0002 | 0x0004 | 0x0010 | 0x0400))

    def wait(self, timeout_ms):
        status = wait_handle(self.handle, timeout_ms)
        if status == 258:  # WAIT_TIMEOUT
            raise TimeoutError(f"PID {self.pid} still running")
        if status != 0:  # WAIT_OBJECT_0
            raise ct.WinError(ct.get_last_error())
        result = w.DWORD()
        checked(exit_code(self.handle, ct.byref(result)))
        return result.value

    def process_ids(self):
        # JobObjectBasicProcessIdList starts with two DWORDs then pointer-sized IDs.
        class Pids(ct.Structure):
            _fields_ = [
                ("assigned", w.DWORD), ("returned", w.DWORD),
                ("values", ct.c_size_t * 64),
            ]

        # A child can exit while Win32 builds the list, especially during
        # WebView2 shutdown. Wait for counts from one consistent snapshot.
        for _ in range(4):
            pids = Pids()
            checked(query_job(self.job, 3, ct.byref(pids), ct.sizeof(pids), None))
            if pids.assigned == pids.returned:
                return pids.values[:pids.returned]
            time.sleep(0.005)
        raise RuntimeError("Process list changed during sampling")

    def memory(self):
        processes = []
        for pid in self.process_ids():
            handle = checked(open_process(0x1010, False, pid))
            try:
                metrics = MemoryCounters(cb=ct.sizeof(MemoryCounters))
                checked(process_memory(handle, ct.byref(metrics), metrics.cb))
                image = ct.create_unicode_buffer(32768)
                size = w.DWORD(len(image))
                checked(process_image(handle, 0, image, ct.byref(size)))
                processes.append({"pid": pid, "image": Path(image.value).name,
                                  "rss_bytes": metrics.working_set,
                                  "private_bytes": metrics.private})
            finally:
                close_handle(handle)
        return processes


@contextmanager
def background_process(arguments, *, cwd, environment):
    name = "CCMP-QA-" + uuid4().hex
    desktop = checked(create_desktop(name, None, None, 0, 0x00C3, None))
    job = None
    try:
        assert_background(desktop)
        job = checked(create_job(None, None))
        limits = JobLimits()
        limits.basic.flags = 0x2000  # JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        checked(set_job(job, 9, ct.byref(limits), ct.sizeof(limits)))
        with _launch(arguments, cwd, environment, name, desktop, job) as process:
            yield process
    finally:
        if job:
            close_handle(job)
        checked(close_desktop(desktop))


def assert_background(desktop):
    receives_input = w.BOOL()
    checked(desktop_info(desktop, 6, ct.byref(receives_input), ct.sizeof(receives_input), None))
    if receives_input.value:
        raise RuntimeError("The test desktop is active")


@contextmanager
def _launch(arguments, cwd, environment, name, desktop, job):
    executable = Path(arguments[0]).resolve(strict=True)
    command = ct.create_unicode_buffer(
        subprocess.list2cmdline([str(executable), *map(str, arguments[1:])])
    )
    environment = "\0".join(
        f"{key}={environment[key]}" for key in sorted(environment, key=str.upper)
    ) + "\0\0"
    info = ProcessInfo()
    try:
        assert_background(desktop)
        startup = StartupInfo(cb=ct.sizeof(StartupInfo), desktop=name)
        # Suspend until the job owns the process. Use a Unicode environment
        # block and avoid allocating a console.
        flags = 0x00000004 | 0x00000400 | 0x08000000
        started_ns = time.perf_counter_ns()
        checked(create_process(str(executable), command, None, None, False, flags,
                               ct.create_unicode_buffer(environment), str(cwd),
                               ct.byref(startup), ct.byref(info)))
        checked(assign_job(job, info.process))
        if resume_thread(info.thread) == 0xFFFFFFFF:
            raise ct.WinError(ct.get_last_error())
        yield BackgroundProcess(name, desktop, job, info, started_ns)
    finally:
        if info.process:
            if wait_handle(info.process, 0) == 258:
                terminate_process(info.process, 1)
                wait_handle(info.process, 5000)
            close_handle(info.process)
        if info.thread:
            close_handle(info.thread)
