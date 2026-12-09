"""Check the native folder comparison through Windows UI Automation on a non-input desktop."""

import argparse
import ctypes as ct
from ctypes import wintypes as w
from collections import Counter
import json
from itertools import combinations
from pathlib import Path
import runpy
import sys
import traceback
from zipfile import ZipFile

from PIL import Image, ImageChops
from background_desktop import background_process, bind, checked, user


def inspect(hwnd, pid, report, screenshot, language):
    save = runpy.run_path(str(Path(__file__).with_name("native-save.py")))
    window = save["SaveWindow"](hwnd, pid, report)
    def local(en, zh):
        return zh if language == "zh-CN" else en

    left, right = local("Left", "左"), local("Right", "右")
    file, folder = local("File", "文件"), local("Folder", "目录")
    same, different, added = local("Same", "相同"), local("Different", "差异"), local("Added", "新增")
    conflict, absent = local("Type conflict", "类型冲突"), local("Missing here", "此侧缺失")
    grid_name = local("Folder comparison entries", "目录比较列表")
    rescan = local("Rescan", "重新扫描")
    original_rows = {f"same.txt, {same}", f"edit.txt, {different}", f"extra.txt, {added}",
                     f"other.txt, {added}", f"mixed, {conflict}"}
    cells = [f"{left}, same.txt, {file}, {same}", f"{left}, edit.txt, {file}, {different}",
             f"{left}, extra.txt, {file}, {added}", f"{right}, extra.txt, {absent}",
             f"{left}, mixed, {folder}, {conflict}", f"{right}, mixed, {file}, {conflict}",
             f"{left}, other.txt, {absent}", f"{right}, other.txt, {file}, {added}"]
    expected = original_rows.union(cells)

    def names():
        window.check_target(hwnd)
        items = window.root.FindAll(window.uia.TreeScope_Descendants, window.automation.CreateTrueCondition())
        return {items.GetElement(i).CurrentName or "" for i in range(items.Length)}

    try:
        save["wait_for"]("folder row names, side types and statuses", names, expected.issubset)
        totals = local("Files 6 · Folders 1 · Different 1 · Added 2 · Missing 2 · Conflicts 1",
                       "6 文件 · 1 目录 · 1 差异 · 2 新增 · 2 缺失 · 1 冲突")
        save["wait_for"]("footer includes both sides of a one-sided file", names,
                         lambda labels: any(label.startswith(totals) for label in labels))
        by_name = lambda name: window.root.FindFirst(
            window.uia.TreeScope_Descendants,
            window.automation.CreatePropertyCondition(window.uia.UIA_NamePropertyId, name),
        )
        origin = w.POINT(0, 0)
        checked(bind(user, "ClientToScreen", w.BOOL, w.HWND, ct.POINTER(w.POINT))(hwnd, ct.byref(origin)))
        colors = {}
        icon_pixels = {}
        with Image.open(screenshot) as frame:
            for label in cells:
                bounds = by_name(label).CurrentBoundingRectangle
                box = (bounds.left - origin.x, bounds.top - origin.y,
                       bounds.right - origin.x, bounds.bottom - origin.y)
                assert 0 <= box[0] < box[2] <= frame.width and 0 <= box[1] < box[3] <= frame.height, box
                pixels = frame.crop(box).convert("RGB")
                color, count = Counter(pixels.getdata()).most_common(1)[0]
                assert count > pixels.width * pixels.height / 2, (label, color, count)
                colors[label] = color
            for filename, light, dark in [
                (".PNG", (134, 87, 160), (203, 164, 219)),
                ("bundle.TGZ", (149, 98, 55), (213, 171, 122)),
            ]:
                tint = light if sum(colors[cells[0]]) > 384 else dark
                for side in (left, right):
                    label = f"{side}, {filename}, {file}, {same}"
                    bounds = by_name(label).CurrentBoundingRectangle
                    box = (bounds.left - origin.x, bounds.top - origin.y,
                           bounds.right - origin.x, bounds.bottom - origin.y)
                    histogram = Counter(frame.crop(box).convert("RGB").getdata())
                    count = sum(n for rgb, n in histogram.items()
                                if max(abs(a - b) for a, b in zip(rgb, tint)) <= 12)
                    assert count >= 4, ("missing file type icon", label, tint, count)
                    icon_pixels[label] = count
        paper, changed, green, missing, purple, conflict_right, missing_left, added_right = colors.values()
        assert (purple, missing, green) == (conflict_right, missing_left, added_right), colors
        # Different RGB triples alone allow nearly identical status fills.
        fills = (paper, changed, green, missing, purple)
        separation = min(max(abs(x - y) for x, y in zip(a, b)) for a, b in combinations(fills, 2))
        assert separation >= 12, ("folder status fills too similar", separation, colors)
        # Compare hue against the unchanged paper for the current theme.
        def tint(rgb):
            return [a - b for a, b in zip(rgb, paper)]
        r, g, b = tint(changed)
        assert b > r and b > g, colors
        r, g, b = tint(green)
        assert g > r and g > b, colors
        r, g, b = tint(missing)
        assert r > g > b, colors
        r, g, b = tint(purple)
        assert b > g and r > g, colors
        grid = by_name(grid_name)
        grid.SetFocus()
        keys = [(0x23, 0x4F, left), (0x27, 0x4D, right)]  # End, Right
        for vk, scan, side in keys:
            flags = 1 | (scan << 16) | (1 << 24)
            window.post(hwnd, 0x0100, vk, flags)
            window.post(hwnd, 0x0101, vk, flags | 0xC0000000)
            label = f"{side}, same.txt, {file}, {same}"
            save["wait_for"](label + " keyboard focus", lambda: by_name(label).CurrentHasKeyboardFocus)
            expected.add(label + " (keyboard focus)")
        # Both one-sided rows match their absent cell despite the overall Added label.
        for button in (f"= {same}  3", f"± {different}  1", f"+ {added}  2",
                       "! " + local("Error", "错误") + "  0", f"≠ {conflict}  1"):
            element = save["wait_for"](button, lambda: window.button(button))
            toggle = element.GetCurrentPattern(window.uia.UIA_TogglePatternId).QueryInterface(
                window.uia.IUIAutomationTogglePattern)
            assert toggle.CurrentToggleState == 1, button
            toggle.Toggle()
        save["wait_for"]("missing filter includes both orientations", names,
                         lambda labels: labels & original_rows == {f"extra.txt, {added}", f"other.txt, {added}"}
                         and {cells[3], cells[6]}.issubset(labels))
        delete = local("Delete selected side…", "删除所选侧…")
        assert not window.button(delete).CurrentIsEnabled, "hidden selection permits deletion"
        window.click(local("Show all", "显示全部"))
        save["wait_for"]("all folder rows restored", names, original_rows.issubset)
        # Select the regular file on the right of a file/folder conflict.
        grid = by_name(grid_name)
        grid.SetFocus()
        restored = f"{right}, same.txt, {file}, {same}"
        save["wait_for"]("restored selection on its original side",
                         lambda: by_name(restored).CurrentHasKeyboardFocus)
        for vk, scan in ((0x24, 0x47), (0x27, 0x4D)):  # Home, Right
            flags = 1 | (scan << 16) | (1 << 24)
            window.post(hwnd, 0x0100, vk, flags)
            window.post(hwnd, 0x0101, vk, flags | 0xC0000000)
        label = cells[5]
        save["wait_for"]("selected file in type conflict", lambda: by_name(label).CurrentHasKeyboardFocus)
        assert window.button(delete).CurrentIsEnabled
        target = report.parent / "right" / "mixed"
        assert target.read_bytes() == b"file"
        target.unlink()
        target.mkdir()
        (target / "keep.txt").write_bytes(b"keep directory contents")
        window.click(rescan)
        save["wait_for"]("rescanned directory", names, lambda labels: any(
            name.startswith(f"{right}, mixed, {folder},") for name in labels))
        save["wait_for"]("rescan completed", lambda: window.button(rescan).CurrentIsEnabled)
        assert not window.button(delete).CurrentIsEnabled, "replacement directory inherited the old file selection"
        assert (target / "keep.txt").read_bytes() == b"keep directory contents"
    except Exception:
        report.write_text(traceback.format_exc(), encoding="utf-8")
        raise
    report.write_text(json.dumps({"labels": sorted(expected), "backgrounds": colors, "icon_pixels": icon_pixels, "totals": totals,
                                 "minimum_rgb_separation": separation,
                                 "replacement_directory_selected": False}, indent=2), encoding="utf-8")


def run(executable, output, theme, language):
    qa = runpy.run_path(str(Path(__file__).with_name("native-background.py")))
    focus = runpy.run_path(str(Path(__file__).with_name("native-focus.py")))
    output.mkdir(parents=True, exist_ok=False)
    left, right = output / "left", output / "right"
    for side in (left, right):
        side.mkdir()
        (side / "same.txt").write_bytes(b"common")
        for name in (".PNG", "bundle.TGZ"):
            (side / name).write_bytes(b"common")
        (side / "edit.txt").write_text(side.name, encoding="utf-8")
    (left / "mixed").mkdir()
    (right / "mixed").write_bytes(b"file")
    (left / "extra.txt").write_bytes(b"left only")
    (right / "other.txt").write_bytes(b"right only")
    profile, env = qa["create_profile"](output, False, theme=theme, language=language)
    env["CCMP_QA_FOLDER_FRAME"] = "1"
    with background_process([executable], cwd=profile, environment=env) as app:
        qa["read_marker"](profile, "home-ready", app)
        hwnd = focus["main_window"](app)
        with app.launch([executable, left, right], cwd=output, environment=env) as sender:
            assert sender.wait(6000) == 0
        report = output / "rows.json"
        qa["read_marker"](profile, "folder-ready", app)
        screenshot = output / "folder.png"
        (profile / "folder.png").replace(screenshot)
        command = [sys.executable, "-B", __file__, "--inspect", hwnd, app.pid, report, screenshot, language]
        with app.launch(command, cwd=profile, environment=env) as helper:
            if helper.wait(35000) != 0:
                raise RuntimeError(f"Folder accessibility verification failed: {report}")
        app.close_main_window(focus["TITLE"])
        assert app.wait(5000) == 0
    check_archive_header(qa, executable, output, screenshot, right, theme, language)
    print(report)


def check_archive_header(qa, executable, output, control, right, theme, language):
    # Compare the same icon position across windows. Both new roots end in
    # .zip, but only the regular file should change the rendered icon.
    archive, directory = output / "archive.zip", output / "directory.zip"
    directory.mkdir()
    with ZipFile(archive, "w") as bundle:
        bundle.writestr("entry.txt", "sample")
    for left in (directory, archive):
        saved = output / "mixed.meldcmp"
        saved.write_text(f"[Comparison]\ntype = Folder\nuris = {left.as_uri()};{right.as_uri()}\n", encoding="utf-8")
        profile, env = qa["create_profile"](output, False, theme=theme, language=language)
        env["CCMP_QA_FOLDER_FRAME"] = "1"
        with background_process([executable, saved], cwd=profile, environment=env) as app:
            scale = qa["read_marker"](profile, "folder-ready", app)["scale"]
            frame = output / f"{left.stem}-header.png"
            (profile / "folder.png").replace(frame)
            with Image.open(control) as before, Image.open(frame) as after:
                # The archive read-only banner moves the header down. Locate
                # the 32px icon tile first, so the banner cannot pass this check.
                x = round(16 * scale)
                tile = before.getpixel((x, round(172 * scale)))
                def icon(image):
                    rows = [y for y in range(round(146 * scale), round(240 * scale))
                            if image.getpixel((x, y)) == tile]
                    assert rows and 24 * scale <= rows[-1] - rows[0] + 1 <= 32 * scale, rows
                    middle = (rows[0] + rows[-1] + 1) // 2
                    radius = round(10 * scale)
                    return image.crop((round(28 * scale) - radius, middle - radius,
                                       round(28 * scale) + radius, middle + radius)).convert("RGB")
                diff = ImageChops.difference(icon(before), icon(after))
                pixels = sum(n for n, color in diff.getcolors(diff.width * diff.height) if max(color) >= 32)
                assert (pixels >= 16 * scale**2 if left == archive else pixels == 0), (left.name, pixels, scale)


if __name__ == "__main__":
    if sys.argv[1:2] == ["--inspect"]:
        inspect(int(sys.argv[2]), int(sys.argv[3]), Path(sys.argv[4]), Path(sys.argv[5]), sys.argv[6])
    else:
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("executable", type=Path)
        parser.add_argument("output", type=Path)
        args = parser.parse_args()
        for theme in ("light", "dark"):
            for language in ("en", "zh-CN"):
                run(args.executable.resolve(), args.output.resolve() / language / theme, theme, language)
