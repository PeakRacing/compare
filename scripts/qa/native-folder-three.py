"""Exercise three-root copy confirmation against disposable Windows directories."""
import json
import os
from pathlib import Path
import runpy
import sys
import traceback

from background_desktop import background_process

HERE = Path(__file__).resolve().parent
NAME = "配置.txt"
LEFT = b"left\r\n"
RIGHT = b"right\r\n"


def inspect(hwnd, pid, output, language):
    save = runpy.run_path(str(HERE / "native-save.py"))
    window = save["SaveWindow"](hwnd, pid, output / "rows.json")
    wait = save["wait_for"]
    source, target, other = [output / side / NAME for side in ("left", "middle", "right")]

    def find(name):
        return window.root.FindFirst(window.uia.TreeScope_Descendants,
            window.automation.CreatePropertyCondition(window.uia.UIA_NamePropertyId, name))

    def key(vk, sc):
        flags = 1 | (sc << 16) | (1 << 24)
        window.post(hwnd, 0x100, vk, flags)
        window.post(hwnd, 0x101, vk, flags | 0xC0000000)

    if language == "zh-CN":
        grid = wait("目录比较列表", lambda: find("目录比较列表"))
        grid.SetFocus()
        key(0x24, 0x47)
        warnings = []
        for side, confirm, path, warning in (
            ("中", "确认复制", target, "目标位置已有新条目。请重新扫描并核对目标，再决定是否覆盖。"),
            ("右", "覆盖并复制", other, "打开确认框后，文件或目录已发生变化。请重新扫描，核对路径后再次确认。"),
        ):
            window.click(f"复制到{side}侧")
            wait("确认框内的目标路径", lambda: find(f"目标：{path}"))
            path.write_bytes(b"other\r\n")
            window.click(confirm)
            wait("中文冲突提示", lambda: find(warning))
            assert path.read_bytes() == b"other\r\n" and source.read_bytes() == LEFT
            warnings.append(warning)
            window.click("重新扫描")
            wait("重新扫描完成", lambda: window.button("复制到右侧"),
                 lambda button: button is not None and button.CurrentIsEnabled)
        (output / "rows.json").write_text(json.dumps(warnings, ensure_ascii=False, indent=2), encoding="utf-8")
        return

    def preview(side, path, confirm, origin=source):
        window.click("Copy to " + side)
        wait("copy action", lambda: window.button(confirm))
        items = window.root.FindAll(window.uia.TreeScope_Descendants, window.automation.CreateTrueCondition())
        names = [items.GetElement(i).CurrentName for i in range(items.Length)]
        for prefix, expected in (("Source: ", origin), ("Target: ", path)):
            assert any(name and name.startswith(prefix) and Path(name[len(prefix):]) == expected
                       for name in names), (prefix, expected, names)

    missing = f"Middle, {NAME}, Missing here"
    wait("absent middle cell", lambda: find(missing))
    for name in ("! Error  0", "≠ Type conflict  0"):
        assert not find(name), f"Unused diagnostic filter visible: {name}"
    for name in ("= Same  0", "± Different  1", "+ Added  0"):
        button = wait(name, lambda: window.button(name))
        toggle = button.GetCurrentPattern(window.uia.UIA_TogglePatternId).QueryInterface(
            window.uia.IUIAutomationTogglePattern)
        toggle.Toggle()
        wait("filter disabled", lambda: toggle.CurrentToggleState, lambda state: state == 0)
    wait("middle-missing row survives filtering", lambda: find(missing))
    window.click("Show all")
    grid = wait("restored grid", lambda: find("Folder comparison entries"))
    grid.SetFocus()
    key(0x24, 0x47)  # Home selects the first row on the left
    preview("Middle", target, "Confirm copy")
    window.click("Cancel")
    wait("dismissed", lambda: window.button("Confirm copy"), lambda b: b is None)
    assert not target.exists() and other.read_bytes() == RIGHT
    preview("Middle", target, "Confirm copy")
    window.click("Confirm copy")
    wait("middle copy written", lambda: target.exists() and target.read_bytes() == LEFT)
    wait("missing mark removed", lambda: find(missing), lambda node: not node)
    preview("Right", other, "Overwrite and copy")
    assert other.read_bytes() == RIGHT
    # Preserve length and timestamps so a metadata-only check cannot pass.
    stat = other.stat()
    external = b"other\r\n"
    assert len(external) == len(RIGHT)
    other.write_bytes(external)
    os.utime(other, ns=(stat.st_atime_ns, stat.st_mtime_ns))
    assert other.stat().st_mtime_ns == stat.st_mtime_ns
    window.click("Overwrite and copy")
    wait("visible stale confirmation warning", lambda: find(
        "an entry changed after confirmation was requested; refresh and preview again"))
    assert other.read_bytes() == external and source.read_bytes() == target.read_bytes() == LEFT
    window.click("Rescan")
    wait("rescan finished", lambda: window.button("Copy to Right"),
         lambda button: button is not None and button.CurrentIsEnabled)
    preview("Right", other, "Overwrite and copy")
    window.click("Overwrite and copy")
    wait("right copy written", lambda: other.read_bytes() == LEFT)
    for side in ("Left", "Middle", "Right"):
        wait(side + " becomes equal after refresh", lambda: find(f"{side}, {NAME}, File, Same"))
    assert all(path.read_bytes() == LEFT for path in (source, target, other))

    only_left, new_middle, absent_right = [p.with_name("000-仅左侧.bin") for p in (source, target, other)]
    payload = bytes(range(256))
    only_left.write_bytes(payload)
    window.click("Rescan")
    wait("new middle-missing cell", lambda: find(f"Middle, {only_left.name}, Missing here"))
    wait("new right-missing cell", lambda: find(f"Right, {only_left.name}, Missing here"))
    find("Folder comparison entries").SetFocus()
    key(0x24, 0x47)
    window.click("Mark")
    wait("left-only file marked", lambda: window.button("Compare marked (1)"))
    preview("Middle", new_middle, "Confirm copy", only_left)
    window.click("Confirm copy")
    wait("new middle binary", lambda: new_middle.exists() and new_middle.read_bytes() == payload)
    assert only_left.read_bytes() == payload and not absent_right.exists()
    wait("copied middle cell refreshed", lambda: find(f"Middle, {only_left.name}, Missing here"),
         lambda node: not node)
    wait("mark survives confirmed copy", lambda: window.button("Compare marked (1)"))
    new_middle.rename(absent_right)
    window.click("Rescan")
    wait("middle missing after external move", lambda: find(f"Middle, {only_left.name}, Missing here"))
    wait("mark cleared after participants changed", lambda: window.button("Compare marked (0)"))
    assert only_left.read_bytes() == absent_right.read_bytes() == payload and not new_middle.exists()
    grid = find("Folder comparison entries")
    grid.SetFocus()
    key(0x24, 0x47)  # Home selects the first row.
    key(0x27, 0x4D)  # Right selects its missing middle cell.
    wait("missing middle cell selected", lambda: window.button("Mark") and not window.button("Copy to Middle"))
    only_left.unlink()
    only_left.mkdir()
    (only_left / "keep").write_bytes(payload)
    window.click("Rescan")
    wait("source replaced with directory", lambda: find(f"Left, {only_left.name}, Folder, Type conflict"))
    wait("old missing selection cleared", lambda: window.button("Mark"), lambda button: not button)
    assert not new_middle.exists() and absent_right.read_bytes() == (only_left / "keep").read_bytes()
    (output / "rows.json").write_text(json.dumps({
        "source": str(source), "new_target": str(target), "overwrite_target": str(other),
        "cancel_preserved_files": True, "all_three_equal_after_refresh": True,
        "external_same_size_change_preserved": True, "fresh_confirmation_succeeded": True,
        "left_only_binary_copied_to_middle": True, "right_remained_absent": True,
        "mark_retained_after_confirmed_copy": True, "mark_cleared_after_external_move": True,
        "missing_selection_cleared_after_source_type_change": True,
    }, ensure_ascii=False, indent=2), encoding="utf-8")


def run(exe, output, language):
    output.mkdir(parents=True, exist_ok=False)
    roots = [output / side for side in ("left", "middle", "right")]
    for root in roots:
        root.mkdir()
    (roots[0] / NAME).write_bytes(LEFT)
    (roots[2] / NAME).write_bytes(RIGHT)
    qa = runpy.run_path(str(HERE / "native-background.py"))
    focus = runpy.run_path(str(HERE / "native-focus.py"))
    profile, env = qa["create_profile"](output, False, language=language)
    env["CCMP_QA_FOLDER_FRAME"] = "1"
    with background_process([exe, *roots], cwd=profile, environment=env) as app:
        qa["read_marker"](profile, "folder-ready", app)
        (profile / "folder.png").replace(output / "folder.png")
        with app.launch([sys.executable, "-B", __file__, "--inspect", focus["main_window"](app),
                         app.pid, output, language], cwd=profile, environment=env) as helper:
            if helper.wait(60000) != 0:
                raise RuntimeError((output / "rows.json").read_text(encoding="utf-8"))
        app.close_main_window(focus["TITLE"])
        assert app.wait(5000) == 0
    print(output / "rows.json")


if __name__ == "__main__":
    if sys.argv[1] == "--inspect":
        output = Path(sys.argv[4])
        try:
            inspect(int(sys.argv[2]), int(sys.argv[3]), output, sys.argv[5])
        except Exception:
            (output / "rows.json").write_text(traceback.format_exc(), encoding="utf-8")
            raise
    else:
        exe, output = Path(sys.argv[1]).resolve(strict=True), Path(sys.argv[2]).resolve()
        run(exe, output, "en")
        run(exe, output / "zh-CN", "zh-CN")
