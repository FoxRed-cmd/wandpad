#!/usr/bin/env python3
"""Regenerate wandpad.ico (the installer, shortcut and uninstaller icon).

The checked-in `wandpad.ico` is the output of this script; run it only when
the artwork changes. It needs Pillow (`python3 -m pip install pillow`), which
is a packaging-time convenience, not a build dependency.

The icon is deliberately simple: a rounded indigo tile with a white wand and
a spark. It is drawn once at 1024x1024 and downscaled with LANCZOS so every
size in the .ico is antialiased.
"""

from __future__ import annotations

import struct
from pathlib import Path

from PIL import Image, ImageDraw

SIZE = 1024
SIZES = (16, 24, 32, 48, 64, 128, 256)


def lerp(a: float, b: float, t: float) -> float:
    return a + (b - a) * t


def bmp_entry(image: Image.Image) -> bytes:
    """One uncompressed 32-bit icon image, as NSIS reliably understands.

    Pillow's ICO writer stores every size as PNG. Modern Windows can read
    those, but NSIS's own icon reader is conservative, so this writes the
    classic BITMAPINFOHEADER + BGRA + AND-mask form instead.
    """
    image = image.convert("RGBA")
    width, height = image.size
    pixels = image.load()
    xor = bytearray()
    for y in range(height - 1, -1, -1):
        for x in range(width):
            red, green, blue, alpha = pixels[x, y]
            xor += bytes((blue, green, red, alpha))
    # The legacy AND mask is unused for 32-bit alpha icons, but must be present.
    mask_stride = ((width + 31) // 32) * 4
    and_mask = bytes(mask_stride * height)
    header = struct.pack(
        "<IiiHHIIiiII",
        40,
        width,
        height * 2,
        1,
        32,
        0,
        len(xor) + len(and_mask),
        0,
        0,
        0,
        0,
    )
    return header + bytes(xor) + and_mask


def write_ico(image: Image.Image, path: Path, sizes: tuple[int, ...]) -> None:
    entries = []
    for size in sizes:
        scaled = image.resize((size, size), Image.Resampling.LANCZOS)
        entries.append((size, bmp_entry(scaled)))

    offset = 6 + 16 * len(entries)
    directory = bytearray(struct.pack("<HHH", 0, 1, len(entries)))
    payload = bytearray()
    for size, data in entries:
        directory += struct.pack(
            "<BBBBHHII",
            0 if size == 256 else size,
            0 if size == 256 else size,
            0,
            0,
            1,
            32,
            len(data),
            offset,
        )
        offset += len(data)
        payload += data
    path.write_bytes(directory + payload)


def main() -> None:
    image = Image.new("RGBA", (SIZE, SIZE), (0, 0, 0, 0))

    # Vertical gradient: deep indigo to violet.
    gradient = Image.new("RGBA", (SIZE, SIZE))
    top = (43, 32, 122)
    bottom = (124, 58, 237)
    for y in range(SIZE):
        t = y / (SIZE - 1)
        color = tuple(round(lerp(top[i], bottom[i], t)) for i in range(3)) + (255,)
        ImageDraw.Draw(gradient).line([(0, y), (SIZE, y)], fill=color)

    # Rounded-square mask.
    mask = Image.new("L", (SIZE, SIZE), 0)
    ImageDraw.Draw(mask).rounded_rectangle(
        (48, 48, SIZE - 48, SIZE - 48), radius=220, fill=255
    )
    image.paste(gradient, (0, 0), mask)

    draw = ImageDraw.Draw(image)

    # The wand: a thick rounded stroke running from lower-left to upper-right.
    draw.line(
        (250, 774, 690, 334),
        fill=(255, 255, 255, 255),
        width=92,
        joint="curve",
    )
    for x, y in ((250, 774), (690, 334)):
        radius = 46
        draw.ellipse((x - radius, y - radius, x + radius, y + radius), fill="white")

    # A four-point spark at the tip.
    cx, cy, long, short = 728, 296, 116, 34
    points = [
        (cx, cy - long),
        (cx + short, cy - short),
        (cx + long, cy),
        (cx + short, cy + short),
        (cx, cy + long),
        (cx - short, cy + short),
        (cx - long, cy),
        (cx - short, cy - short),
    ]
    draw.polygon(points, fill=(255, 255, 255, 255))

    # Two small orbital dots: a hint of the wireless link.
    for cx, cy, radius in ((330, 330, 30), (390, 258, 18)):
        draw.ellipse((cx - radius, cy - radius, cx + radius, cy + radius), fill="white")

    # A subtle arc under the spark, like a signal, drawn last so it stays thin.
    bounding = (560, 470, 900, 810)
    draw.arc(bounding, start=200, end=340, fill=(255, 255, 255, 210), width=26)

    out = Path(__file__).with_name("wandpad.ico")
    write_ico(image, out, SIZES)
    print(f"wrote {out}")


if __name__ == "__main__":
    main()
