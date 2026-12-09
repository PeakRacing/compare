"""Generate the CodeComparison source icon (1024x1024 PNG).

Run with Pillow available:

    python scripts/make_icon.py

The same artwork is exported as a multi-resolution Windows icon.
"""

from __future__ import annotations

from pathlib import Path

from PIL import Image, ImageDraw

SIZE = 1024
BG = "#0b0e14"
PANEL = "#161d27"
EDGE = "#2b3645"
TEXT = "#d8dee9"
ACCENT_TOP = (76, 154, 255)
ACCENT_BOTTOM = (31, 111, 235)


def vertical_gradient(width: int, height: int, top, bottom) -> Image.Image:
    grad = Image.new("RGB", (width, height))
    draw = ImageDraw.Draw(grad)
    for y in range(height):
        t = y / max(1, height - 1)
        color = tuple(round(top[i] + (bottom[i] - top[i]) * t) for i in range(3))
        draw.line([(0, y), (width, y)], fill=color)
    return grad


def main() -> None:
    image = Image.new("RGBA", (SIZE, SIZE), (0, 0, 0, 0))
    draw = ImageDraw.Draw(image)

    # Rounded app tile.
    margin = 64
    radius = 200
    draw.rounded_rectangle(
        [margin, margin, SIZE - margin, SIZE - margin],
        radius=radius,
        fill=BG,
        outline="#1f2630",
        width=6,
    )

    # Two comparison panes.
    top, bottom = 250, 774
    left_x0, left_x1 = 200, 482
    right_x0, right_x1 = 542, 824
    panel_radius = 44

    # Left pane: filled accent gradient.
    grad = vertical_gradient(left_x1 - left_x0, bottom - top, ACCENT_TOP, ACCENT_BOTTOM)
    mask = Image.new("L", (left_x1 - left_x0, bottom - top), 0)
    ImageDraw.Draw(mask).rounded_rectangle(
        [0, 0, left_x1 - left_x0 - 1, bottom - top - 1], radius=panel_radius, fill=255
    )
    image.paste(grad, (left_x0, top), mask)

    # Right pane: outlined, with muted code lines.
    draw.rounded_rectangle(
        [right_x0, top, right_x1, bottom],
        radius=panel_radius,
        fill=PANEL,
        outline=EDGE,
        width=6,
    )

    # Code lines: left side in white, right side muted; the middle lines
    # deliberately differ, echoing a changed hunk.
    def line(x0: int, x1: int, y: int, color: str, width: int = 16) -> None:
        draw.rounded_rectangle([x0, y, x1, y + width], radius=width // 2, fill=color)

    white = "#f0f6ff"
    muted = "#7c8798"
    for i, y in enumerate((340, 424, 508, 592, 676)):
        line(left_x0 + 56, left_x1 - 56 - (i % 2) * 40, y, white if i != 2 else "#cfe3ff")
        line(right_x0 + 56, right_x1 - 56 - (i % 3) * 34, y, muted if i != 2 else "#9fb6d4")

    # Divider spark: a small accent diamond between the panes.
    cx, cy = SIZE // 2, 512
    draw.polygon(
        [(cx, cy - 34), (cx + 26, cy), (cx, cy + 34), (cx - 26, cy)],
        fill="#d29922",
    )

    out = Path(__file__).resolve().parents[1] / "assets" / "icon-source.png"
    out.parent.mkdir(parents=True, exist_ok=True)
    image.save(out, "PNG")
    icon = out.parents[1] / "apps/desktop/packaging/windows/icon.ico"
    image.save(icon, format="ICO", sizes=[(n, n) for n in (16, 24, 32, 48, 64, 128, 256)])
    print(f"wrote {out} and {icon}")


if __name__ == "__main__":
    main()
