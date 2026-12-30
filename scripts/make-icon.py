"""Generate the source PNG used by `tauri icon` for the placeholder app icon.

Requires Pillow (bundled with the DeepSeek Harness runtime in this workspace).
Run from the repository root:

    python scripts/make-icon.py
"""

from pathlib import Path

from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "src-tauri" / "icons" / "icon-source.png"


def bezier(p0, p1, p2, p3, steps=40):
    points = []
    for index in range(steps + 1):
        t = index / steps
        mt = 1 - t
        x = mt**3 * p0[0] + 3 * mt**2 * t * p1[0] + 3 * mt * t**2 * p2[0] + t**3 * p3[0]
        y = mt**3 * p0[1] + 3 * mt**2 * t * p1[1] + 3 * mt * t**2 * p2[1] + t**3 * p3[1]
        points.append((x, y))
    return points


def main():
    size = 1024
    image = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    draw = ImageDraw.Draw(image)

    margin = 48
    radius = 216
    draw.rounded_rectangle(
        (margin, margin, size - margin, size - margin),
        radius=radius,
        fill=(7, 23, 19, 255),
        outline=(31, 77, 62, 255),
        width=10,
    )

    accent = (110, 231, 183, 255)
    accent_soft = (69, 201, 160, 255)
    cream = (236, 253, 245, 255)

    top = bezier((250, 390), (470, 240), (770, 330), (770, 540))
    bottom = bezier((774, 630), (520, 800), (250, 700), (250, 490))
    draw.line(top, fill=accent, width=86, joint="curve")
    draw.line(bottom, fill=accent_soft, width=86, joint="curve")
    for center in ((250, 390), (770, 540)):
        draw.ellipse(
            (center[0] - 62, center[1] - 62, center[0] + 62, center[1] + 62),
            fill=accent,
        )
    for center in ((774, 630), (250, 490)):
        draw.ellipse(
            (center[0] - 62, center[1] - 62, center[0] + 62, center[1] + 62),
            fill=accent_soft,
        )
    draw.ellipse((470, 470, 554, 554), fill=cream)

    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    image.save(OUTPUT)
    print(f"wrote {OUTPUT}")


if __name__ == "__main__":
    main()
