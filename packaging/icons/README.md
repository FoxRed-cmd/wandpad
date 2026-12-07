# App icons

`make-icons.py` is the single source of the Wandpad app icons. It emits:

| Output | Surface |
| --- | --- |
| `packaging/windows/wandpad.ico` | Windows executable, Start Menu shortcut, tray, installer |
| `packaging/linux/wandpad.svg`, `wandpad-256.png` | Linux desktop entry, AppImage and AUR packages |
| `client/app/src/main/res/drawable/ic_launcher_*.xml` | Android adaptive icon layers |
| `client/app/src/main/res/mipmap-anydpi-v26/*.xml` | Android adaptive icon declaration |

The mark is a leaned cursor pointer with two sparks on a warm paper tile: the
**Pad** turns a touch into a pointer, and the "wand" is in the silhouette. One
mark serves the Host and the Client, so the two installs read as one product.

`preview.png` beside this file is a contact sheet of the mark and the Windows
size ladder; the script rewrites it on every run.

Regenerate only when the artwork changes; the outputs are checked in. The
script needs Python 3.11+, Pillow, and a Chrome, Edge or Chromium executable
(it renders the SVG at 1024 px so the edges stay clean at every `.ico` size).
Set `WANDPAD_CHROME` when the browser is not on `PATH`:

```powershell
python packaging/icons/make-icons.py
```

The geometry lives in `MARK_SHAPES` in the script: one polygon for the
pointer and one entry per spark, plus the palette constants above it. The
`.ico` sizes, the Linux export and the Android layers are derived from them.
