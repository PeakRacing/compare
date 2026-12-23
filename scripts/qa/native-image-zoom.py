"""Exercise image zoom and synchronization across the native pixel difference view."""
import argparse
import json
from pathlib import Path
import runpy
import sys
import traceback

from PIL import Image
from comtypes import COMError
from background_desktop import background_process


def check_pan(window, wait_for, profile, report):
    def capture(label):
        (profile / "request-image-frame").touch()
        window.post(window.hwnd, 0x000F)  # WM_PAINT
        frame = profile / "image-frame.png"
        wait_for(label, frame.is_file)
        path = report.parent / (label + ".png")
        frame.replace(path)
        with Image.open(path) as image:
            return image.convert("RGB")

    window.click("100%")
    def native_scale(image):
        x, y = image.width // 4, image.height // 2
        r, g, _ = image.getpixel((x, y))
        return (image.getpixel((x + 8, y))[0] == (r + 8) % 256
                and image.getpixel((x, y + 8))[1] == (g + 8) % 256)
    before = wait_for("100% raster at native scale", lambda: capture("pan-origin"), native_scale)
    w, h = before.size
    samples = []
    for x, dx, dy in [(w // 4, 63, 41), (3 * w // 4, 39, 57)]:
        y = h // 2
        start = x | (y << 16)
        end = (x - dx) | ((y - dy) << 16)
        window.post(window.hwnd, 0x0200, 0, start)
        window.post(window.hwnd, 0x0201, 1, start)
        window.post(window.hwnd, 0x0200, 1, end)
        window.post(window.hwnd, 0x0202, 0, end)
        samples.append(((x, y, x + 32, y + 32), (x + dx, y + dy, x + dx + 32, y + dy + 32)))
    def matches(frame, reference, pairs):
        return all(frame.crop(box).tobytes() == reference.crop(source).tobytes()
                   for box, source in pairs)
    moved = wait_for("both pan distances", lambda: capture("pan-moved"),
                     lambda frame: matches(frame, before, samples))
    for box, _ in samples:
        assert moved.crop(box).tobytes() != before.crop(box).tobytes(), "Pane did not pan"
    window.click("left.png ↔ right.png")
    wait_for("small image tab showing its difference view", lambda: window.button("Back to side by side"))
    window.click("other-left.png ↔ other-right.png")
    same = [(box, box) for box, _ in samples]
    wait_for("restored pan", lambda: capture("pan-restored"), lambda frame: matches(frame, moved, same))
    # Change a channel on disk so a stale frame cannot satisfy the reload check.
    path = report.parent / "other-right.png"
    with Image.open(path) as image:
        r, g, b = image.convert("RGB").split()
    Image.merge("RGB", (r, g, b.point(lambda value: 255 - value))).save(path)
    def after_reload(reference):
        expected = reference.copy()
        area = (w // 2, 0, w, h)
        r, g, b = reference.crop(area).split()
        expected.paste(Image.merge("RGB", (r, g, b.point(lambda value: 255 - value))), area)
        return expected
    reloaded = after_reload(moved)
    window.click("Reload images")
    wait_for("new disk pixels at both saved pan offsets", lambda: capture("pan-reloaded"),
             lambda frame: matches(frame, reloaded, same))
    window.click("Fit")
    window.click("100%")
    origin = after_reload(before)
    wait_for("both panes reset", lambda: capture("pan-reset"), lambda frame: matches(frame, origin, same))


def inspect(hwnd, pid, report, profile):
    save = runpy.run_path(str(Path(__file__).with_name("native-save.py")))
    window = save["SaveWindow"](hwnd, pid, report)
    states = []

    def expect(label):
        def present():
            condition = window.automation.CreatePropertyCondition(window.uia.UIA_NamePropertyId, label)
            return bool(window.root.FindFirst(window.uia.TreeScope_Descendants, condition))
        save["wait_for"](label, present)
        states.append(label)

    def check_mask(revision, expected):
        path = profile / f"mask-{revision}.png"
        save["wait_for"](path.name, path.is_file)
        with Image.open(path) as frame:
            pixels = frame.convert("RGB")
            grey = (63, 63, 63)
            red = (239, 68, 68)
            # The raster is centered at native size. Locate it by matching
            # the entire 40 x 20 pattern, including the changed pixel at 2,3.
            target = Image.new("RGB", (40, 20), red if expected == 800 else grey)
            if expected == 1:
                target.putpixel((2, 3), red)
            raw = target.tobytes()
            x = (pixels.width - 40) // 2
            assert any(pixels.crop((x, y, x + 40, y + 20)).tobytes() == raw
                       for y in range(80, pixels.height - 19)), (path, expected)
        states.append(f"rendered mask: {expected} changed pixels")

    def toggle(name, enabled):
        def apply():
            control = window.button(name)
            if control is None:
                return False
            try:
                pattern = control.GetCurrentPattern(window.uia.UIA_TogglePatternId).QueryInterface(
                    window.uia.IUIAutomationTogglePattern)
                assert pattern.CurrentToggleState == int(enabled), name
                pattern.Toggle()
            except COMError as error:
                if (error.hresult & 0xFFFFFFFF) != save["UIA_E_ELEMENTNOTAVAILABLE"]:
                    raise
                return False
            return True
        save["wait_for"](name + " toggled", apply)

    try:
        expect("1 / 800 different pixels (0.13%)")
        toggle("Pixel differences", False)
        expect("Pixel difference")
        check_mask(0, 1)
        window.click("100%")
        window.click("Zoom in")
        expect("Image zoom: 125%")
        toggle("Sync zoom ✓", True)
        window.click("Zoom in")
        expect("Image zoom: Left 156% / Right 125%")
        window.click("other-left.png ↔ other-right.png")
        expect("Image zoom: Fit")
        expect("Sync zoom ✓")
        expect("other-left.png")
        window.click("left.png ↔ right.png")
        expect("Pixel difference")
        expect("Image zoom: Left 156% / Right 125%")
        toggle("Back to side by side", True)
        expect("left.png")
        expect("right.png")
        expect("Image zoom: Left 156% / Right 125%")
        toggle("Pixel differences", False)
        window.click("Zoom out")
        expect("Image zoom: Left 125% / Right 125%")
        window.click("Fit")
        toggle("Sync zoom", False)
        toggle("Back to side by side", True)
        expect("Sync zoom ✓")
        expect("Image zoom: Fit")
        # Refresh the active difference view against actual on-disk changes.
        right = report.parent / "right.png"
        toggle("Pixel differences", False)
        Image.new("RGB", (40, 20), "black").save(right)
        window.click("Reload images")
        expect("800 / 800 different pixels (100.00%)")
        expect("Pixel difference")
        check_mask(1, 800)
        Image.new("RGB", (41, 20), "white").save(right)
        window.click("Reload images")
        expect("Image sizes differ: left 40 × 20, right 41 × 20. Side-by-side viewing is available.")
        expect("left.png")
        expect("right.png")
        save["wait_for"]("pixel differences disabled for unequal dimensions",
                         lambda: window.button("Pixel differences"),
                         lambda button: button is not None and not button.CurrentIsEnabled)
        Image.new("RGB", (40, 20), "white").save(right)
        window.click("Reload images")
        expect("0 / 800 different pixels (0.00%)")
        toggle("Pixel differences", False)
        expect("Pixel difference")
        check_mask(3, 0)
        expect("Image zoom: Fit")
        window.click("other-left.png ↔ other-right.png")
        check_pan(window, save["wait_for"], profile, report)
        states.append("Both pan offsets survived tab changes and disk reload; Fit reset both after verifying new pixels")
    except Exception:
        report.write_text(traceback.format_exc(), encoding="utf-8")
        raise
    report.write_text(json.dumps(states, ensure_ascii=False, indent=2), encoding="utf-8")


def run(executable, output):
    qa = runpy.run_path(str(Path(__file__).with_name("native-background.py")))
    focus = runpy.run_path(str(Path(__file__).with_name("native-focus.py")))
    output.mkdir(parents=True, exist_ok=False)
    paths = [output / "left.png", output / "right.png"]
    picture = Image.new("RGB", (40, 20), "white")
    picture.save(paths[0])
    picture.putpixel((2, 3), (0, 0, 0))
    picture.save(paths[1])
    other = [output / "other-left.png", output / "other-right.png"]
    ramp = bytes(range(256)) * 4
    horizontal = Image.frombytes("L", (1024, 768), ramp * 768)
    vertical = Image.frombytes("L", (768, 1024), (ramp[:768]) * 1024).transpose(Image.Transpose.TRANSPOSE)
    pattern = Image.merge("RGB", (horizontal, vertical, horizontal))
    for path in other:
        pattern.save(path)
    profile, env = qa["create_profile"](output, False)
    env["CCMP_QA_IMAGE_FRAMES"] = "1"
    with background_process([executable], cwd=profile, environment=env) as app:
        qa["read_marker"](profile, "home-ready", app)
        hwnd = focus["main_window"](app)
        with app.launch([executable, *other, "--diff", *paths], cwd=output, environment=env) as sender:
            assert sender.wait(6000) == 0
        report = output / "image-zoom.json"
        command = [sys.executable, "-B", __file__, "--inspect", hwnd, app.pid, report, profile]
        with app.launch(command, cwd=profile, environment=env) as helper:
            if helper.wait(90000) != 0:
                raise RuntimeError(f"Image zoom verification failed: {report}")
        app.close_main_window(focus["TITLE"])
        assert app.wait(5000) == 0
    print(report)


if __name__ == "__main__":
    if sys.argv[1:2] == ["--inspect"]:
        inspect(int(sys.argv[2]), int(sys.argv[3]), Path(sys.argv[4]), Path(sys.argv[5]))
    else:
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("executable", type=Path)
        parser.add_argument("output", type=Path)
        args = parser.parse_args()
        run(args.executable.resolve(), args.output.resolve())
