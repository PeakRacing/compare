"""Verify native hex address, difference and page navigation on a non-input Windows desktop."""
import argparse
import json
from pathlib import Path
import runpy
import sys
import traceback

from background_desktop import background_process


def inspect(hwnd, pid, report):
    save = runpy.run_path(str(Path(__file__).with_name("native-save.py")))
    window = save["SaveWindow"](hwnd, pid, report)
    wait = save["wait_for"]
    observations = []

    def field():
        elements = window.elements("Hex offset", window.uia.UIA_EditControlTypeId)
        return elements[0] if elements else None

    def address():
        return field().GetCurrentPropertyValue(window.uia.UIA_ValueValuePropertyId)

    def click_address(button, expected):
        window.click(button)
        wait(button, address, lambda value: value == expected)
        observations.append([button, expected])

    try:
        wait("address input", field)
        stats = window.root.FindFirst(window.uia.TreeScope_Descendants,
            window.automation.CreatePropertyCondition(window.uia.UIA_ControlTypePropertyId,
                                                     window.uia.UIA_StatusBarControlTypeId))
        assert stats and stats.CurrentName.startswith("Different bytes: 2"), stats.CurrentName if stats else None
        listing = window.elements("Hex byte list", window.uia.UIA_ListControlTypeId)[0]
        bounds = listing.CurrentBoundingRectangle
        x, y = (bounds.left + bounds.right) // 2, (bounds.top + bounds.bottom) // 2
        # WM_MOUSEWHEEL uses screen coordinates. Keep the list unselected
        # while moving its top past row one, but stay inside the first page.
        for _ in range(6):
            window.post(hwnd, 0x020A, (0xFF88 << 16), (x & 0xFFFF) | ((y & 0xFFFF) << 16))
        def first_visible_offset():
            condition = window.automation.CreatePropertyCondition(
                window.uia.UIA_ControlTypePropertyId, window.uia.UIA_ListItemControlTypeId)
            current_list = window.elements("Hex byte list", window.uia.UIA_ListControlTypeId)[0]
            items = current_list.FindAll(window.uia.TreeScope_Descendants, condition)
            offsets = [int(item.CurrentName[:8], 16) for i in range(items.Length)
                       if (item := items.GetElement(i)).CurrentBoundingRectangle.bottom > bounds.top
                       and item.CurrentBoundingRectangle.top < bounds.bottom]
            return min(offsets, default=0)
        first_offset = wait("scrolled within first page", first_visible_offset,
                            lambda value: 0x10 < value < 0x800)
        assert address() == "", "scrolling unexpectedly selected a byte"
        click_address("↓ Next", "00000010")
        observations.append({"first_visible_offset": first_offset, "first_difference_offset": 0x10})
        click_address("↓ Next", "00000800")
        click_address("↓ Next", "00000010")
        click_address("↑ Previous", "00000800")
        click_address("Previous page", "00000000")
        click_address("Next page", "00000800")
        assert not window.button("Next page").CurrentIsEnabled
        def enter(text):
            pattern = field().GetCurrentPattern(window.uia.UIA_ValuePatternId)
            pattern.QueryInterface(window.uia.IUIAutomationValuePattern).SetValue(text)
            wait("address entry", address, lambda value: value == text)
            window.click("Go")

        enter("\ufeff0x803\u00a0")
        wait("last byte", address, lambda value: value == "00000803")
        enter("0x804")
        wait("out-of-range diagnostic", lambda: bool(window.root.FindFirst(
            window.uia.TreeScope_Descendants, window.automation.CreatePropertyCondition(
                window.uia.UIA_NamePropertyId, "Enter a hexadecimal offset within the file."))))
        click_address("↑ Previous", "00000010")
        observations.extend(["last byte selected from address with BOM and trailing NBSP", "past EOF rejected"])
        listing = window.elements("Hex byte list", window.uia.UIA_ListControlTypeId)[0]
        listing.SetFocus()
        flags = 1 | (0x4F << 16) | (1 << 24)  # End
        window.post(hwnd, 0x0100, 0x23, flags)
        window.post(hwnd, 0x0101, 0x23, flags | 0xC0000000)
        label = "00000800, Left 00 00 00 00, Right 00 00 00, different bytes: 1"
        def focused_last_row():
            items = window.elements(label, window.uia.UIA_ListItemControlTypeId)
            return len(items) == 1 and items[0].CurrentHasKeyboardFocus
        wait("keyboard focus, raw bytes and short final row", focused_last_row)
        observations.append(label)
        # The existing hex view owns its initial bytes. Switching to text
        # and back must read the shorter on-disk files for the new comparison.
        left, right = report.parent / "left.bin", report.parent / "right.bin"
        assert left.read_bytes() == bytes(0x804)
        initial_right = bytearray(0x803)
        initial_right[0x13] = 255
        assert right.read_bytes() == initial_right
        left.write_bytes(b"A\r\n")
        right.write_bytes(b"B\n")
        window.click("Switch to text")
        wait("fresh left text", window.text, lambda value: value == "A\n")
        window.edit("草稿🧪")
        wait("unsaved text before switching format", window.text, lambda value: value == "草稿🧪A\n")
        window.click("View hex")
        short_row = "00000000, Left 41 0D 0A, Right 42 0A, different bytes: 3"
        wait("fresh short row", lambda: window.elements(short_row, window.uia.UIA_ListItemControlTypeId))
        assert not window.button("Next page").CurrentIsEnabled
        enter("0x2")
        wait("short last byte", address, lambda value: value == "00000002")
        observations.append(short_row)
        window.click("Switch to text")
        wait("returned to the unsaved text", window.text, lambda value: value == "草稿🧪A\n")
        assert left.read_bytes() == b"A\r\n" and right.read_bytes() == b"B\n"
        window.click("Undo")
        wait("undo history survived the format switch", window.text, lambda value: value == "A\n")
        window.click("Redo")
        wait("redo restored the draft", window.text, lambda value: value == "草稿🧪A\n")
        window.click("Save all")
        wait("saving the restored draft preserves CRLF", left.read_bytes,
             lambda value: value == "草稿🧪A\r\n".encode())
        wait("saved revision acknowledged", lambda: window.button("Save all"),
             lambda button: button is not None and not button.CurrentIsEnabled)
        assert right.read_bytes() == b"B\n"
        observations.append("disk bytes shown in hex; Unicode draft, undo, redo and CRLF save verified")
        left.write_bytes(b"")
        right.write_bytes(b"")
        window.click("View hex")
        wait("empty hex comparison", lambda: window.root.FindFirst(
            window.uia.TreeScope_Descendants, window.automation.CreatePropertyCondition(
                window.uia.UIA_NamePropertyId, "Both files are empty.")))
        for name in ("Go", "↑ Previous", "↓ Next", "Previous page", "Next page"):
            assert not window.button(name).CurrentIsEnabled, name
        assert field() is None, "empty comparison exposes an address input"
        observations.append("empty comparison: address, change and page navigation disabled")
    except Exception:
        report.write_text(traceback.format_exc(), encoding="utf-8")
        raise
    report.write_text(json.dumps(observations, ensure_ascii=False, indent=2), encoding="utf-8")


def run(executable, output):
    qa = runpy.run_path(str(Path(__file__).with_name("native-background.py")))
    focus = runpy.run_path(str(Path(__file__).with_name("native-focus.py")))
    output.mkdir(parents=True, exist_ok=False)
    paths = [output / "left.bin", output / "right.bin"]
    original = bytes(0x804)
    altered = bytearray(original[:-1])
    altered[0x13] = 255
    for path, content in zip(paths, (original, altered)):
        path.write_bytes(content)
    profile, env = qa["create_profile"](output, False)
    with background_process([executable], cwd=profile, environment=env) as app:
        qa["read_marker"](profile, "home-ready", app)
        hwnd = focus["main_window"](app)
        with app.launch([executable, *paths], cwd=output, environment=env) as sender:
            assert sender.wait(6000) == 0
        report = output / "hex-navigation.json"
        with app.launch([sys.executable, "-B", __file__, "--inspect", hwnd, app.pid, report],
                        cwd=profile, environment=env) as helper:
            if helper.wait(90000) != 0:
                raise RuntimeError(f"Hex verification failed: {report}")
        app.close_main_window(focus["TITLE"])
        assert app.wait(5000) == 0
    assert all(path.read_bytes() == b"" for path in paths)
    print(report)


if __name__ == "__main__":
    if sys.argv[1:2] == ["--inspect"]:
        inspect(int(sys.argv[2]), int(sys.argv[3]), Path(sys.argv[4]))
    else:
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("executable", type=Path)
        parser.add_argument("output", type=Path)
        args = parser.parse_args()
        run(args.executable.resolve(), args.output.resolve())
