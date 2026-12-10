#!/usr/bin/env python3
"""Generate the Wandpad app icons from one vector description.

Outputs:
  packaging/windows/wandpad.ico        Windows executable, shortcuts, tray
  packaging/linux/wandpad.svg          Linux scalable icon
  packaging/linux/wandpad-256.png      Linux 256 px package icon
  client/app/src/main/res/...          Android adaptive icon layers

The mark is a leaned cursor pointer with two sparks: the Pad turns a touch
into a pointer, and "Wandpad" is in the silhouette. One mark serves the Host
and the Client; the two installs read as one product.

The geometry is emitted as SVG and rendered to PNG with a headless
Chrome/Edge/Chromium; Pillow then builds the multi-size .ico. This keeps the
outlines sharp at every size. Run only when the artwork changes; the outputs
are checked in.

    python packaging/icons/make-icons.py
    WANDPAD_CHROME=/path/to/chrome python packaging/icons/make-icons.py
"""

from __future__ import annotations

import math
import os
import shutil
import struct
import subprocess
import tempfile
from pathlib import Path

from PIL import Image

ROOT = Path(__file__).resolve().parents[2]
PACKAGING = ROOT / "packaging"
ANDROID_RES = ROOT / "client" / "app" / "src" / "main" / "res"
WORK = Path(tempfile.mkdtemp(prefix="wandpad-icons-"))

DESIGN = 1024.0
TILE_MARGIN = 40.0
TILE_RADIUS = 232.0

# Warm paper, ink, one coral spark.
TILE_TOP = "#FBF8F1"
TILE_BOTTOM = "#EDE6D8"
INK = "#15171B"
ACCENT = "#FF5C3A"

# The whole mark is drawn in place; TILT leans the pointer for movement.
TILT = -14.0
PIVOT = (512.0, 512.0)

# (color, kind, params). Drawn in this order. The pointer is the classic
# arrow, softened and leaned, so it reads as a wand rather than a Windows
# cursor. The spark is its own small constellation for balance.
MARK_SHAPES = [
    (
        "ink",
        "poly",
        dict(
            points=[
                (321, 228),
                (321, 654),
                (430, 551),
                (500, 685),
                (539, 667),
                (492, 524),
                (627, 515),
            ],
            radius=28,
        ),
    ),
    (
        "accent",
        "star",
        dict(cx=246, cy=126, outer=70, inner=22),
    ),
    (
        "accent",
        "star",
        dict(cx=386, cy=190, outer=20, inner=6),
    ),
]


def number(value: float) -> str:
    text = f"{value:.2f}"
    return text.rstrip("0").rstrip(".") if "." in text else text


class Placement:
    """A uniform scale plus offset applied after each shape's own rotation."""

    def __init__(self, scale: float = 1.0, offset: tuple[float, float] = (0.0, 0.0)):
        self.scale = scale
        self.offset = offset

    def point(self, x: float, y: float, angle: float = 0.0, pivot=(0.0, 0.0)):
        if angle:
            radians = math.radians(angle)
            cos = math.cos(radians)
            sin = math.sin(radians)
            dx = x - pivot[0]
            dy = y - pivot[1]
            x = pivot[0] + dx * cos - dy * sin
            y = pivot[1] + dx * sin + dy * cos
        return (x * self.scale + self.offset[0], y * self.scale + self.offset[1])


def unit(ax: float, ay: float, bx: float, by: float) -> tuple[float, float]:
    dx, dy = bx - ax, by - ay
    length = math.hypot(dx, dy) or 1.0
    return dx / length, dy / length


def polygon(points, place: Placement, angle=0.0, pivot=(0.0, 0.0), radius=0.0):
    """A polygon with optionally softened corners (quadratic fillets)."""
    pts = [place.point(x, y, angle, pivot) for x, y in points]
    if radius <= 0:
        commands = [f"M {number(pts[0][0])} {number(pts[0][1])}"]
        commands += [f"L {number(x)} {number(y)}" for x, y in pts[1:]]
        commands.append("Z")
        return " ".join(commands)

    count = len(pts)
    entries = []
    exits = []
    for index in range(count):
        prev = pts[index - 1]
        cur = pts[index]
        nxt = pts[(index + 1) % count]
        fillet = min(
            radius,
            math.dist(prev, cur) / 2,
            math.dist(cur, nxt) / 2,
        )
        back = unit(cur[0], cur[1], prev[0], prev[1])
        forward = unit(cur[0], cur[1], nxt[0], nxt[1])
        entries.append((cur[0] + back[0] * fillet, cur[1] + back[1] * fillet))
        exits.append((cur[0] + forward[0] * fillet, cur[1] + forward[1] * fillet))

    commands = [f"M {number(exits[0][0])} {number(exits[0][1])}"]
    for step in range(1, count + 1):
        index = step % count
        commands.append(f"L {number(entries[index][0])} {number(entries[index][1])}")
        commands.append(
            f"Q {number(pts[index][0])} {number(pts[index][1])} "
            f"{number(exits[index][0])} {number(exits[index][1])}"
        )
    commands.append("Z")
    return " ".join(commands)


def rounded_rect(x, y, w, h, radius, place: Placement, angle=0.0, pivot=(0.0, 0.0)):
    """A rounded rectangle as an SVG/VectorDrawable path."""
    r = min(radius, w / 2, h / 2)

    def p(px, py):
        return place.point(px, py, angle, pivot)

    points = [
        p(x + r, y),
        p(x + w - r, y),
        p(x + w, y + r),
        p(x + w, y + h - r),
        p(x + w - r, y + h),
        p(x + r, y + h),
        p(x, y + h - r),
        p(x, y + r),
    ]
    arc = f"A {number(r * place.scale)} {number(r * place.scale)} 0 0 1"
    start = points[0]
    commands = [f"M {number(start[0])} {number(start[1])}"]
    commands.append(f"L {number(points[1][0])} {number(points[1][1])}")
    commands.append(f"{arc} {number(points[2][0])} {number(points[2][1])}")
    commands.append(f"L {number(points[3][0])} {number(points[3][1])}")
    commands.append(f"{arc} {number(points[4][0])} {number(points[4][1])}")
    commands.append(f"L {number(points[5][0])} {number(points[5][1])}")
    commands.append(f"{arc} {number(points[6][0])} {number(points[6][1])}")
    commands.append(f"L {number(points[7][0])} {number(points[7][1])}")
    commands.append(f"{arc} {number(start[0])} {number(start[1])}")
    commands.append("Z")
    return " ".join(commands)


def star_points(cx, cy, outer, inner):
    points = []
    for index in range(8):
        angle = math.radians(-90 + index * 45)
        radius = outer if index % 2 == 0 else inner
        points.append((cx + radius * math.cos(angle), cy + radius * math.sin(angle)))
    return points


def shape_bbox(shapes):
    xs = []
    ys = []
    for _color, kind, spec in shapes:
        if kind == "poly":
            points = spec["points"]
        elif kind == "rect":
            x, y, w, h = spec["x"], spec["y"], spec["w"], spec["h"]
            points = [(x, y), (x + w, y), (x + w, y + h), (x, y + h)]
        else:
            points = star_points(spec["cx"], spec["cy"], spec["outer"], spec["outer"])
        for px, py in points:
            radians = math.radians(TILT) if kind != "star" else 0.0
            if radians:
                cos = math.cos(radians)
                sin = math.sin(radians)
                dx = px - PIVOT[0]
                dy = py - PIVOT[1]
                px = PIVOT[0] + dx * cos - dy * sin
                py = PIVOT[1] + dx * sin + dy * cos
            xs.append(px)
            ys.append(py)
    return min(xs), min(ys), max(xs), max(ys)


BBOX = shape_bbox(MARK_SHAPES)
CENTER = (
    (DESIGN / 2) - (BBOX[0] + BBOX[2]) / 2,
    (DESIGN / 2) - (BBOX[1] + BBOX[3]) / 2,
)
MARK_EXTENT = max(BBOX[2] - BBOX[0], BBOX[3] - BBOX[1])


def mark_paths(place: Placement):
    paths = []
    for color, kind, spec in MARK_SHAPES:
        angle = 0.0 if kind == "star" else TILT
        if kind == "poly":
            data = polygon(
                spec["points"],
                place,
                angle,
                PIVOT,
                radius=spec.get("radius", 0.0),
            )
        elif kind == "rect":
            data = rounded_rect(
                spec["x"],
                spec["y"],
                spec["w"],
                spec["h"],
                spec["radius"],
                place,
                angle,
                PIVOT,
            )
        else:
            data = polygon(
                star_points(spec["cx"], spec["cy"], spec["outer"], spec["inner"]),
                place,
                angle,
                PIVOT,
            )
        paths.append((color, data))
    return paths


def glyph_svg(include_tile: bool, display_size: float = DESIGN) -> str:
    place = Placement(1.0, CENTER)
    body = []
    if include_tile:
        body.append(
            f'<rect x="{number(TILE_MARGIN)}" y="{number(TILE_MARGIN)}" '
            f'width="{number(DESIGN - 2 * TILE_MARGIN)}" '
            f'height="{number(DESIGN - 2 * TILE_MARGIN)}" '
            f'rx="{number(TILE_RADIUS)}" fill="url(#tile)"/>'
        )
    for color, data in mark_paths(place):
        paint = INK if color == "ink" else ACCENT
        body.append(f'<path d="{data}" fill="{paint}"/>')
    tile = (
        f'<linearGradient id="tile" gradientUnits="userSpaceOnUse" '
        f'x1="0" y1="0" x2="0" y2="{number(DESIGN)}">'
        f'<stop offset="0" stop-color="{TILE_TOP}"/>'
        f'<stop offset="1" stop-color="{TILE_BOTTOM}"/>'
        "</linearGradient>"
    )
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" '
        f'width="{number(display_size)}" height="{number(display_size)}" '
        f'viewBox="0 0 {number(DESIGN)} {number(DESIGN)}">'
        f"<defs>{tile}</defs>{''.join(body)}</svg>"
    )


def android_vector(name: str, monochrome: bool) -> str:
    # 60dp of artwork inside the 108dp layer, centred: the 66dp safe zone is
    # never clipped by an OEM mask.
    target = 60.0
    scale = target / MARK_EXTENT
    offset = (
        54.0 - (DESIGN / 2) * scale + CENTER[0] * scale,
        54.0 - (DESIGN / 2) * scale + CENTER[1] * scale,
    )
    place = Placement(scale, offset)
    lines = [
        '<?xml version="1.0" encoding="utf-8"?>',
        '<vector xmlns:android="http://schemas.android.com/apk/res/android"',
        f'    android:name="{name}"',
        '    android:width="108dp"',
        '    android:height="108dp"',
        '    android:viewportWidth="108"',
        '    android:viewportHeight="108">',
    ]
    for color, data in mark_paths(place):
        paint = "#FFFFFF" if monochrome else (INK if color == "ink" else ACCENT)
        lines.append(
            f'<path android:pathData="{data}" android:fillColor="{paint}" />'
        )
    lines.append("</vector>")
    return "\n".join(lines) + "\n"


def find_chrome() -> str:
    override = os.environ.get("WANDPAD_CHROME")
    if override:
        return override
    candidates = [
        "chrome",
        "chrome.exe",
        "chromium",
        "chromium-browser",
        "google-chrome",
        "microsoft-edge",
        "msedge",
        "msedge.exe",
    ]
    for candidate in candidates:
        found = shutil.which(candidate)
        if found:
            return found
    if os.name == "nt":
        for base in (
            os.environ.get("PROGRAMFILES", ""),
            os.environ.get("PROGRAMFILES(X86)", ""),
            os.environ.get("LOCALAPPDATA", ""),
        ):
            for relative in (
                r"Google\Chrome\Application\chrome.exe",
                r"Microsoft\Edge\Application\msedge.exe",
            ):
                path = os.path.join(base, relative)
                if path and os.path.exists(path):
                    return path
    raise SystemExit("No Chrome/Edge found; set WANDPAD_CHROME to its executable")


def render(svg: str, size: int, name: str) -> Image.Image:
    svg_path = WORK / f"{name}.svg"
    png_path = WORK / f"{name}-{size}.png"
    svg_path.write_text(svg, encoding="utf-8")
    subprocess.run(
        [
            find_chrome(),
            "--headless",
            "--disable-gpu",
            "--hide-scrollbars",
            "--force-device-scale-factor=1",
            f"--window-size={size},{size}",
            "--default-background-color=00000000",
            f"--screenshot={png_path}",
            svg_path.as_uri(),
        ],
        check=True,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    image = Image.open(png_path).convert("RGBA")
    if image.size != (size, size):
        raise SystemExit(f"Chrome rendered {image.size}, expected {(size, size)}")
    return image


def bmp_entry(image: Image.Image) -> bytes:
    """One uncompressed 32-bit icon image, as NSIS reliably understands."""
    image = image.convert("RGBA")
    width, height = image.size
    pixels = image.load()
    xor = bytearray()
    for y in range(height - 1, -1, -1):
        for x in range(width):
            red, green, blue, alpha = pixels[x, y]
            xor += bytes((blue, green, red, alpha))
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


def write_ico(image: Image.Image, path: Path) -> None:
    sizes = (16, 20, 24, 32, 40, 48, 64, 128, 256)
    entries = [
        (size, bmp_entry(image.resize((size, size), Image.Resampling.LANCZOS)))
        for size in sizes
    ]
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


def write_android() -> None:
    adaptive = (
        '<?xml version="1.0" encoding="utf-8"?>\n'
        '<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android">\n'
        '    <background android:drawable="@drawable/ic_launcher_background" />\n'
        '    <foreground android:drawable="@drawable/ic_launcher_foreground" />\n'
        '    <monochrome android:drawable="@drawable/ic_launcher_monochrome" />\n'
        "</adaptive-icon>\n"
    )
    (ANDROID_RES / "mipmap-anydpi-v26").mkdir(parents=True, exist_ok=True)
    for name in ("ic_launcher", "ic_launcher_round"):
        (ANDROID_RES / "mipmap-anydpi-v26" / f"{name}.xml").write_text(
            adaptive, encoding="utf-8"
        )

    drawable = ANDROID_RES / "drawable"
    drawable.mkdir(parents=True, exist_ok=True)
    (drawable / "ic_launcher_foreground.xml").write_text(
        android_vector("ic_launcher_foreground", False), encoding="utf-8"
    )
    (drawable / "ic_launcher_monochrome.xml").write_text(
        android_vector("ic_launcher_monochrome", True), encoding="utf-8"
    )
    background = (
        '<?xml version="1.0" encoding="utf-8"?>\n'
        '<shape xmlns:android="http://schemas.android.com/apk/res/android" '
        'android:shape="rectangle">\n'
        "    <gradient\n"
        f'        android:startColor="{TILE_TOP}"\n'
        f'        android:endColor="{TILE_BOTTOM}"\n'
        '        android:angle="270" />\n'
        "</shape>\n"
    )
    (drawable / "ic_launcher_background.xml").write_text(background, encoding="utf-8")

    legacy = drawable / "ic_launcher.xml"
    if legacy.exists():
        legacy.unlink()


def main() -> None:
    host = render(glyph_svg(include_tile=True), 1024, "mark")
    write_ico(host, PACKAGING / "windows" / "wandpad.ico")

    linux = glyph_svg(include_tile=True, display_size=256)
    (PACKAGING / "linux" / "wandpad.svg").write_text(linux, encoding="utf-8")
    render(linux, 256, "linux").save(PACKAGING / "linux" / "wandpad-256.png")

    write_android()

    preview = Image.new("RGBA", (1100, 760), (24, 24, 28, 255))
    preview.alpha_composite(host.resize((256, 256), Image.Resampling.LANCZOS), (16, 16))
    glyph_only = render(glyph_svg(include_tile=False), 1024, "glyph")
    preview.alpha_composite(
        glyph_only.resize((256, 256), Image.Resampling.LANCZOS), (288, 16)
    )
    x = 16
    for size in (16, 24, 32, 48, 64, 128):
        enlarged = host.resize((size, size), Image.Resampling.LANCZOS).resize(
            (size * 3, size * 3), Image.Resampling.NEAREST
        )
        preview.alpha_composite(enlarged, (x, 320))
        x += size * 3 + 12
    preview_path = Path(__file__).with_name("preview.png")
    preview.save(preview_path)
    print(f"wrote icons; preview: {preview_path}")


if __name__ == "__main__":
    main()
