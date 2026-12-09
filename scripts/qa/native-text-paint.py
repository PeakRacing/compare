"""Check row alignment, single glyph painting and inline colors in real Windows frames."""

import argparse
import json
from pathlib import Path
import runpy
import sys

from PIL import Image, ImageChops

from background_desktop import background_process


def capture(qa, executable, root, paths, projected, inline, theme, counts, required_dpi=None):
    overrides = {} if inline is None else {"inline_changes": inline}
    profile, env = qa["create_profile"](root, True, **overrides, theme=theme,
                                        language="zh-CN" if counts == [2, 2] else "en",
                                        syntax_highlight=paths[0].suffix == ".rs")
    if paths[0].suffix == ".rs":
        env["CCMP_QA_REQUIRE_SYNTAX"] = "1"
    with background_process([executable, *paths], cwd=profile, environment=env) as process:
        result = qa["read_marker"](profile, "pair-ready", process)
        assert result["pair"]["projected"] == projected, result
        assert result["pair"]["line_counts"] == counts
        with Image.open(profile / "pair.png") as image:
            frame = result["frame"]
            dpi, percent = process.window_and_monitor_dpi("CodeComparison")
            metrics = dict(window_dpi=dpi, monitor_percent=percent, frame_scale=frame["scale"],
                           viewport=frame["viewport"], pixels=image.size)
            (profile / "physical-dpi.json").write_text(json.dumps(metrics), encoding="utf-8")
            if required_dpi is not None and required_dpi != dpi:
                raise RuntimeError(f"Required {required_dpi} DPI, actual window {dpi} DPI: {metrics}")
            assert dpi == round(96 * frame["scale"]) and percent == round(100 * frame["scale"]), metrics
            assert image.size == tuple(round(length * frame["scale"]) for length in frame["viewport"]), metrics
            return image.convert("RGB"), frame["scale"]


def luminance(pixel):
    channels = [v / 255 for v in pixel]
    linear = [v / 12.92 if v <= .04045 else ((v + .055) / 1.055) ** 2.4 for v in channels]
    return sum(v * weight for v, weight in zip(linear, (.2126, .7152, .0722)))


def check_pixels(original, edited, disabled, scale, chinese_side=0, check_anchor=False,
                 check_common_word=False):
    mid = original.width // 2
    delta = ImageChops.difference(original, edited)
    # Exclude the left caret at column zero, whose blink timing can differ.
    regions = [(int(40 * scale), mid), (mid, original.width)]
    heights = []
    colors = []
    anchor_rows = []
    contrasts = []
    glyph_inks = []
    for side, (start, end) in enumerate(regions):
        box = delta.crop((start, 0, end, delta.height)).getbbox()
        assert box, "Changed letter missing"
        x0, y0, x1, y1 = box
        assert x1 - x0 <= 13 * scale and y1 - y0 <= 20 * scale, ("Duplicated letter", box)
        heights.append((y0, y1))
        # Sample just above the ink, inside the same text row. Only the
        # changed word should gain a tint when word highlighting is enabled.
        y = y0 - 1
        x = start + (x0 + x1) // 2
        on = original.getpixel((x, y))
        off = disabled.getpixel((x, y))
        red_shift = (on[0] - on[1]) - (off[0] - off[1])
        # A barely visible tint also fails. Compare with the identical cell
        # in the disabled frame to exclude the full-line diff background.
        assert (red_shift >= 32 if side == 0 else red_shift <= -32), ("Weak or missing change color", side, on, off, red_shift)
        # A change relative to the disabled frame can still leave both panes
        # grey (e.g. if the underlying row tint cancels the word tint).
        polarity = on[0] - on[1] if side == 0 else on[1] - on[0]
        assert polarity >= 32, ("Changed word has wrong visible color", side, on)
        first = last = x
        while first > start and original.getpixel((first - 1, y)) != disabled.getpixel((first - 1, y)):
            first -= 1
        while last + 1 < end and original.getpixel((last + 1, y)) != disabled.getpixel((last + 1, y)):
            last += 1
        # Both fixtures start with IME-. LEFT and RIGHT are 4 and 5
        # monospace cells respectively; the prefix must retain the row color.
        cells = 4 + side
        assert 6 * cells * scale <= last - first + 1 <= 9 * cells * scale, ("Incorrect highlight span", side, first, last)
        assert abs(last - (start + x1 - 1)) <= 3 * scale, ("Highlight shifted", side, box, last)
        # The letters must also be legible on the final composited word fill.
        # Inspect the changed glyph alone, excluding the gutter and its border.
        paper = luminance(on) + .05
        ink = original.crop((start + x0, y0, start + x1, y1))
        pixels = ink.load()
        values = (luminance(pixels[x, y]) + .05 for y in range(ink.height) for x in range(ink.width))
        contrast = max(max(value / paper, paper / value) for value in values)
        contrasts.append(round(contrast, 2))
        assert contrast >= 3, ("Changed glyph unreadable against its fill", side, on, contrast)
        # Check a stroke inside the letter itself. Neutral body text over the
        # correct red/green background passes both tint and contrast checks.
        dark = luminance(off) < .35
        expected = ((255, 218, 225), (208, 255, 220)) if dark else ((87, 0, 25), (0, 57, 24))
        def color_distance(pixel):
            target = expected[side]
            channel_error = max(abs(a - b) for a, b in zip(pixel, target))
            hue_error = abs((pixel[0] - pixel[1]) - (target[0] - target[1]))
            return max(channel_error, hue_error)

        stroke = min(ink.getdata(), key=color_distance)
        distance = color_distance(stroke)
        glyph_inks.append(stroke)
        assert distance <= 26, ("Incorrect changed glyph foreground", side, expected[side], distance)
        # Row two pairs 你好 with an empty row. Probe inside the Chinese
        # text and beyond it, comparing against the same frame with tints off.
        cell = (last - first + 1) / cells
        # Check every letter in LEFT/RIGHT. A weak residual tint still
        # differs from the disabled frame and can pass the span-width check.
        for index in range(cells):
            column = round(first + (index + .5) * cell)
            marked = original.getpixel((column, y))
            plain = disabled.getpixel((column, y))
            direction = 1 if side == 0 else -1
            tint = direction * ((marked[0] - marked[1]) - (plain[0] - plain[1]))
            assert tint >= 32, ("Letter lost change color", side, index, marked, plain)
            # A renderer can color the changed span's background correctly
            # while dropping the foreground on just one run within the word.
            letter = original.crop((round(first + index * cell), y0,
                                    round(first + (index + 1) * cell), y1))
            distance = min(map(color_distance, letter.getdata()))
            assert distance <= 26, ("Letter lost change foreground", side, index, distance)
        if check_common_word:
            # KEEP sits between two changes. Compare its entire background strip
            # with highlighting disabled, then check the change to its right.
            for column in range(4):
                sample = (round(last + (1.5 + column) * cell), y)
                assert original.getpixel(sample) == disabled.getpixel(sample), ("Unchanged KEEP tinted", side, sample)
            sample = (round(last + 6.5 * cell), y)
            assert original.getpixel(sample) == on, ("Change after KEEP lost tint", side, sample)
        text_start = first - 4 * cell
        beyond_x = round(text_start + 6 * cell)
        sample_rows = range(y1 + round(6 * scale), y1 + round(16 * scale))
        def shift_at(x, row):
            r, g, _ = original.getpixel((x, row))
            r0, g0, _ = disabled.getpixel((x, row))
            return (r - g) - (r0 - g0)
        # Locate the Chinese ink in the unhighlighted frame. A fallback CJK
        # font can have a different advance from the Latin font on row one.
        if side == chinese_side:
            ink_columns = [col for col in range(round(text_start - cell), beyond_x)
                           if any(max(abs(a - b) for a, b in zip(disabled.getpixel((col, row)),
                                  disabled.getpixel((beyond_x, row)))) > 64 for row in sample_rows)]
            assert ink_columns, ("Chinese text missing", side)
            origin = ink_columns[0]
            width = ink_columns[-1] - origin + 1
        else:
            origin, width = text_start, 4 * cell
        for glyph, fraction in (("你", .25), ("好", .75)):
            column = round(origin + fraction * width)
            shifts = [shift_at(column, row) for row in sample_rows]
            if side == chinese_side:
                assert (max(shifts) >= 32 if side == 0 else min(shifts) <= -32), ("Chinese glyph lost tint", side, glyph, shifts)
            else:
                assert max(map(abs, shifts)) < 8, ("Empty row gained word tint", side, glyph, shifts)
        assert all(abs(shift_at(beyond_x, row)) < 8 for row in sample_rows), "Tint exceeds text"
        if check_anchor:
            # Both panes must resume at the same baseline after the spacer.
            # Sample only the shared word, excluding the gutter and caret.
            ink = []
            for row in range(y1 + round(23 * scale), y1 + round(53 * scale)):
                paper = original.getpixel((beyond_x, row))
                if any(max(abs(a - b) for a, b in zip(original.getpixel((col, row)), paper)) > 64
                       for col in range(round(text_start + cell), round(text_start + 5 * cell))):
                    ink.append(row)
            assert ink, "Shared text missing after alignment spacer"
            anchor_rows.append(ink)
        colors.append(on)
    assert heights[0] == heights[1], ("Misaligned first row", heights)
    if check_anchor:
        assert anchor_rows[0] == anchor_rows[1], ("Misaligned shared text after spacer", anchor_rows)
    return colors, heights[0], contrasts, glyph_inks


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("executable", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--reported-case", action="store_true",
                        help="Capture just the two-line Chinese report in both themes")
    parser.add_argument("--require-dpi", type=int, choices=(96, 144),
                        help="Require the specified physical DPI for the reported case")
    args = parser.parse_args()
    if args.require_dpi and not args.reported_case:
        parser.error("--require-dpi requires --reported-case")
    root = args.output.resolve()
    root.mkdir(parents=True, exist_ok=False)
    qa = runpy.run_path(str(Path(__file__).with_name("native-background.py")))
    results = []
    for extension in (("txt",) if args.reported_case else ("txt", "rs")):
        paths = [root / f"A-left.{extension}", root / f"B-right.{extension}"]
        for theme in ("light", "dark"):
            results.extend(check_theme(qa, args.executable.resolve(), root, paths, theme,
                                       reported_case=args.reported_case, required_dpi=args.require_dpi))
    if not args.reported_case:
        for projected in (False, True):
            results.append(check_tall_viewport(qa, args.executable.resolve(), root, projected))
            results.append(check_live_edit(qa, args.executable.resolve(), root, projected))
    (root / "pixel-results.json").write_text(json.dumps(results, indent=2), encoding="utf-8")


def check_live_edit(qa, executable, root, projected):
    # Only the left editor is touched. A new change must also repaint the
    # previously unchanged word on the right, including on aligned rows.
    paths = [root / "edit-left.txt", root / "edit-right.txt"]
    texts = ["RIGHT\nanchor" + ("\nleft only" if projected else "") + "\nend", "RIGHT\nanchor\nend"]
    frames = []
    focus = runpy.run_path(str(Path(__file__).with_name("native-focus.py")))
    for inline in (None, False):
        for path, content in zip(paths, texts):
            path.write_bytes(content.encode())
        profile, env = qa["create_profile"](root, True, inline_changes=inline)
        env["CCMP_QA_EDIT_FRAME"] = "1"
        with background_process([executable, *paths], cwd=profile, environment=env) as app:
            initial = qa["read_marker"](profile, "pair-ready", app)
            with app.launch([sys.executable, "-B", __file__, "--type-x", focus["main_window"](app),
                             app.pid, profile], cwd=profile, environment=env) as helper:
                assert helper.wait(15000) == 0, "Editing the first line failed"
            marker = qa["read_marker"](profile, "edited-ready", app)
            assert initial["pair"]["versions"] == [1, 1]
            assert marker["pair"]["versions"] == [2, 1] and marker["pair"]["projected"] == projected, marker
            assert marker["pair"]["first_lines"] == ["XRIGHT", "RIGHT"]
            scale = marker["frame"]["scale"]
            with Image.open(profile / "edited.png") as frame:
                frames.append(frame.convert("RGB"))
            for path, content in zip(paths, texts):
                assert path.read_bytes() == content.encode(), "Unsaved edit reached disk"
            with app.launch([sys.executable, "-B", __file__, "--save-edit", focus["main_window"](app),
                             app.pid, profile, *paths], cwd=profile, environment=env) as helper:
                assert helper.wait(15000) == 0, "Save all failed after editing"
            assert paths[0].read_bytes() == ("X" + texts[0]).encode()
            assert paths[1].read_bytes() == texts[1].encode()
    on, off = frames
    assert on.size == off.size
    # Measure the first line against a second, identically edited window
    # with word highlights disabled. The same row must contain both words.
    for y in range(round(155 * scale), round(200 * scale)):
        spans = []
        for side, cells in enumerate((6, 5)):
            start = side * (on.width // 2)
            cols = []
            for x in range(start + round(20 * scale), start + round(180 * scale)):
                r, g, _ = on.getpixel((x, y))
                r0, g0, _ = off.getpixel((x, y))
                sign = 1 if side == 0 else -1
                if sign * (r - g) >= 32 and sign * (r - g - r0 + g0) >= 32:
                    cols.append(x)
            if cols and 6 * cells * scale <= cols[-1] - cols[0] + 1 <= 9 * cells * scale:
                if len(cols) >= .9 * (cols[-1] - cols[0] + 1):
                    spans.append([cols[0], cols[-1]])
        if len(spans) == 2:
            break
    else:
        raise AssertionError(("Live edit lost left or right word color", projected))
    layout = "live-edit-projected" if projected else "live-edit"
    on.save(root / f"{layout}.png")
    return dict(layout=layout, versions=[2, 1], sample_y=y, word_spans=spans, scale=scale,
                save_all_verified=True)


def check_tall_viewport(qa, executable, root, projected):
    # Alternating indentation makes each changed word independently countable
    # in a raster, including adjacent lines with identical red/green fills.
    count = 180
    paths = [root / "tall-left.txt", root / "tall-right.txt"]
    for path, word in zip(paths, ("LEFT", "RIGHT")):
        rows = [" " * (30 if row % 2 else 0) + "IME-" + word for row in range(count)]
        rows.append("anchor")
        if projected:
            if path == paths[0]:
                rows.append("left only")
            rows.append("end")
        path.write_bytes("\n".join(rows).encode())
    images = []
    for inline in (None, False):
        profile, env = qa["create_profile"](root, True, inline_changes=inline)
        with background_process([executable], cwd=profile, environment=env) as app:
            home = qa["read_marker"](profile, "home-ready", app)
            scale = home["scale"]
            app.resize_main_window("CodeComparison", round(960 * scale), round(4040 * scale))
            with app.launch([executable, *paths], cwd=profile, environment=env) as sender:
                assert sender.wait(6000) == 0
            marker = qa["read_marker"](profile, "pair-ready", app)
            assert marker["pair"]["projected"] == projected, marker
            assert marker["pair"]["line_counts"] == ([183, 182] if projected else [181, 181]), marker
            with Image.open(profile / "pair.png") as image:
                images.append(image.convert("RGB"))
    on, off = images
    assert on.size == off.size and on.height >= 3800 * scale, on.size
    layout = "tall-projected" if projected else "tall-viewport"
    on.save(root / f"{layout}.png")
    def red_green(image):
        red, green, _ = image.split()
        return ImageChops.subtract(red, green, offset=128)
    shift = ImageChops.subtract(red_green(on), red_green(off), offset=128)
    mid = on.width // 2
    baselines = []
    for side, origin in enumerate((0, mid)):
        mask = shift.point(lambda v: 255 if (v - 128) * (1 if side == 0 else -1) >= 32 else 0)
        bands = []
        for x0, x1 in [(0, round(185 * scale)), (round(185 * scale), mid - round(35 * scale))]:
            strip = mask.crop((origin + x0, 0, origin + x1, on.height))
            rows = []
            for y in range(round(150 * scale), on.height - round(32 * scale)):
                box = strip.crop((0, y, strip.width, y + 1)).getbbox()
                if box and box[2] - box[0] >= 4 * scale:
                    rows.append(y)
            starts = [y for i, y in enumerate(rows) if i == 0 or y - rows[i - 1] > 6 * scale]
            assert len(starts) == count // 2, ("Missing visible word color", side, x0, len(starts))
            bands.append(starts)
        assert all(a < b for a, b in zip(*bands))
        baselines.append(sorted(bands[0] + bands[1]))
    assert baselines[0] == baselines[1], "Changed words are not aligned across panes"
    return dict(theme="light", layout=layout, highlighted_rows=[len(b) for b in baselines],
                scale=scale, frame_size=on.size)


def check_neutral_letter_rejected(frames, scale, colors, rows, inks):
    # Keep the original word fill and final letter intact; remove just the
    # foreground hue of the first letter in one pane at a time.
    original, edited, disabled = frames
    y = rows[0] - 1
    mid = original.width // 2
    for side, (start, end) in enumerate(((round(40 * scale), mid), (mid, original.width))):
        first = next(x for x in range(start, end) if original.getpixel((x, y)) == colors[side]
                     and disabled.getpixel((x, y)) != colors[side])
        faulty = [original.copy(), edited.copy()]
        for frame in faulty:
            for x in range(first, first + round(7 * scale)):
                for row in range(*rows):
                    rgb = frame.getpixel((x, row))
                    if max(abs(a - b) for a, b in zip(rgb, inks[side])) <= 32:
                        gray = round(sum(rgb) / 3)
                        frame.putpixel((x, row), (gray,) * 3)
        try:
            check_pixels(*faulty, disabled, scale)
        except AssertionError as error:
            if error.args[0][:3] != ("Letter lost change foreground", side, 0):
                raise
        else:
            raise AssertionError(f"Pixel check missed neutral first letter on pane {side}")


def check_theme(qa, executable, root, paths, theme, reported_case=False, required_dpi=None):
    results = []
    modes = ("eof-alignment",) if reported_case else ("eof-alignment", "projected", "left-extra", "right-extra")
    for mode in modes:
        projected = mode != "eof-alignment"
        frames = []
        # Omit the setting for the reference frame to exercise production defaults.
        for letter, inline in [("T", None), ("X", True), ("T", False)]:
            # The equal CJK suffix exceeds 4 KiB across the two UTF-8 lines
            # while staying below Tauri's 8,000 UTF-16 unit limit.
            suffix = " " + "甲" * 720 if paths[0].suffix == ".rs" else ""
            left = f"IME-LEF{letter}{suffix}\r\n你好"
            right = f"IME-RIGH{letter}{suffix}\r\n"
            if mode == "left-extra":
                left += "\r\nanchor"
                right += "anchor"
                counts = [3, 2]
            elif mode == "right-extra":
                left = left.removesuffix("你好") + "anchor"
                right += "你好\r\nanchor"
                counts = [2, 3]
            elif projected:
                left += "\r\nanchor\r\nleft only\r\nend"
                right += "\r\nanchor\r\nend"
                counts = [5, 4]
            else:
                counts = [2, 2]
            for path, content in zip(paths, (left, right)):
                path.write_bytes(content.encode())
            image, scale = capture(qa, executable, root, paths, projected, inline, theme,
                                   counts, required_dpi)
            frames.append(image)
        frames[0].save(root / f"{mode}-{theme}-{paths[0].suffix[1:]}.png")
        colors, rows, contrasts, glyph_inks = check_pixels(*frames, scale, chinese_side=int(mode == "right-extra"),
                                    check_anchor=mode in ("left-extra", "right-extra"))
        alignment_control = None
        if paths[0].suffix == ".txt" and mode in ("eof-alignment", "left-extra", "right-extra"):
            # Move the same right-hand pixels in all three captures. This
            # preserves glyph colors and isolates the baseline assertion.
            anchor = mode != "eof-alignment"
            top = rows[1] + round(22 * scale) if anchor else 0
            shifted = []
            for frame in frames:
                image = frame.copy()
                half = frame.width // 2
                image.paste(frame.crop((half, top, frame.width, frame.height - 1)), (half, top + 1))
                shifted.append(image)
            alignment_control = "Misaligned shared text after spacer" if anchor else "Misaligned first row"
            try:
                check_pixels(*shifted, scale, chinese_side=int(mode == "right-extra"), check_anchor=anchor)
            except AssertionError as error:
                if error.args[0][0] != alignment_control:
                    raise
            else:
                raise AssertionError("Pixel check missed a one-pixel right-pane baseline shift")
        rejected_missing_color = []
        if mode == "eof-alignment" and paths[0].suffix == ".txt":
            check_neutral_letter_rejected(frames, scale, colors, rows, glyph_inks)
        if mode in ("left-extra", "eof-alignment"):
            # Negative control using real frames: turn off only word colors
            # while keeping glyphs, full-line fills and spacer alignment.
            for path in paths:
                path.write_bytes(path.read_bytes().replace(b"T", b"X", 1))
            off_edit, _ = capture(qa, executable, root, paths, projected, False, theme, counts, required_dpi)
            for side in (0, 1):
                # Lose the word layer on just one pane, as can happen when
                # one editor or its projection is refreshed independently.
                box = (side * (off_edit.width // 2), 0,
                       off_edit.width // 2 if side == 0 else off_edit.width, off_edit.height)
                faulty = [image.copy() for image in frames[:2]]
                for image, reference in zip(faulty, (frames[2], off_edit)):
                    image.paste(reference.crop(box), box)
                try:
                    check_pixels(*faulty, frames[2], scale, check_anchor=mode == "left-extra")
                except AssertionError as error:
                    detail = error.args[0]
                    if not isinstance(detail, tuple) or detail[:2] != ("Weak or missing change color", side):
                        raise
                    rejected_missing_color.append(("left", "right")[side])
                else:
                    raise AssertionError(f"Pixel check missed absent word color on pane {side}")
            # Remove only the second CJK glyph's tint. The row, first glyph
            # and both changed English words stay intact.
            strip = (round(40 * scale), rows[1] + round(6 * scale),
                     frames[0].width // 3, rows[1] + round(16 * scale))
            mask = ImageChops.difference(frames[0].crop(strip), frames[2].crop(strip)).getbbox()
            assert mask, "Missing Chinese word layer for negative control"
            half = (strip[0] + (mask[0] + mask[2]) // 2, strip[1], strip[0] + mask[2], strip[3])
            faulty = [image.copy() for image in frames[:2]]
            for image, reference in zip(faulty, (frames[2], off_edit)):
                image.paste(reference.crop(half), half)
            try:
                check_pixels(*faulty, frames[2], scale, check_anchor=mode == "left-extra")
            except AssertionError as error:
                if error.args[0][:3] != ("Chinese glyph lost tint", 0, "好"):
                    raise
            else:
                raise AssertionError("Pixel check missed absent color on 好")
        results.append(dict(theme=theme, extension=paths[0].suffix, layout=mode,
                            changed_rgb=colors, glyph_ink_rgb=glyph_inks, glyph_contrast=contrasts, glyph_rows=rows, scale=scale))
        if rejected_missing_color:
            results[-1]["rejected_missing_word_color_on"] = rejected_missing_color
            results[-1]["rejected_missing_glyph_color"] = "好"
        if alignment_control:
            results[-1]["rejected_one_pixel_shift"] = alignment_control
        print(f"{theme} {mode}: changed colors {colors}, glyph rows {rows}")
    if reported_case:
        return results

    if theme == "light" and paths[0].suffix == ".txt":
        frames = []
        for letter, inline in [("T", None), ("X", True), ("T", False)]:
            for path, digit, word, tail in zip(paths, "12", ["LEF", "RIGH"], ["你好", ""]):
                path.write_bytes((digit * 51_000 + "\r\nanchor\r\nIME-" + word + letter
                                  + "\r\n" + tail).encode())
            image, scale = capture(qa, executable, root, paths, False, inline, theme, [4, 4])
            frames.append(image)
        colors, rows, contrasts, glyph_inks = check_pixels(*frames, scale)
        results.append(dict(theme=theme, extension=".txt", layout="after-oversized-row",
                            changed_rgb=colors, glyph_ink_rgb=glyph_inks, glyph_contrast=contrasts, glyph_rows=rows, scale=scale))
        frames[0].save(root / "after-oversized-row.png")
        frames = []
        for letter, inline in [("T", None), ("X", True), ("T", False)]:
            for path, token, word, tail in zip(paths, ["旧", "新"], ["LEF", "RIGH"], ["你好", ""]):
                dense_line = " ".join([token] * 140)
                path.write_bytes(((dense_line + "\r\n") * 5 + "anchor\r\nIME-" + word
                                  + letter + " KEEP " + word + "T" + (" " + word) * 96
                                  + "\r\n" + tail).encode())
            image, scale = capture(qa, executable, root, paths, False, inline, theme, [8, 8])
            frames.append(image)
        colors, rows, contrasts, glyph_inks = check_pixels(*frames, scale, check_common_word=True)
        results.append(dict(theme=theme, extension=".txt", layout="after-dense-words",
                            changed_rgb=colors, glyph_ink_rgb=glyph_inks, glyph_contrast=contrasts, glyph_rows=rows, scale=scale))
        frames[0].save(root / "after-dense-words.png")
        # Greek ypogegrammeni is an alphabetic combining mark but not a
        # letter. The shared KEEP and its mark must retain their row color.
        frames = []
        for letter, inline in [("T", None), ("X", True), ("T", False)]:
            for path, word, tail in zip(paths, ["LEF", "RIGH"], ["你好", ""]):
                path.write_bytes(("KEEP\u0345" + word + letter + "\r\n" + tail).encode())
            image, scale = capture(qa, executable, root, paths, False, inline, theme, [2, 2])
            frames.append(image)
        colors, rows, contrasts, glyph_inks = check_pixels(*frames, scale)
        results.append(dict(theme=theme, extension=".txt", layout="combining-mark-boundary",
                            changed_rgb=colors, glyph_ink_rgb=glyph_inks, glyph_contrast=contrasts, glyph_rows=rows, scale=scale))
        frames[0].save(root / "combining-mark-boundary.png")
    return results


if __name__ == "__main__":
    if sys.argv[1:2] in (["--type-x"], ["--save-edit"]):
        save = runpy.run_path(str(Path(__file__).with_name("native-save.py")))
        view = save["SaveWindow"](int(sys.argv[2]), int(sys.argv[3]), Path(sys.argv[4]) / "edit.json")
        if sys.argv[1] == "--type-x":
            view.edit("X")
            save["wait_for"]("left editor received X", view.text, lambda text: text and text.startswith("XRIGHT"))
        else:
            view.click("Save all")
            save["wait_for"]("saved edited left file", lambda: Path(sys.argv[5]).read_bytes(),
                             lambda content: content.startswith(b"XRIGHT"))
    else:
        main()
