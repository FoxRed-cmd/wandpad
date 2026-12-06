#!/bin/sh
# Build a Wandpad AppImage from the release binary.
#
# Usage (from anywhere):
#   VERSION=0.1.0 packaging/linux/build-appimage.sh
#
# Environment:
#   VERSION        package version (default: 0.1.0)
#   ARCH           AppImage architecture (default: uname -m -> x86_64/aarch64)
#   BINARY         release binary (default: target/release/wandpad)
#   OUTPUT         output path (default: dist/Wandpad-$VERSION-$ARCH.AppImage)
#   APPIMAGETOOL   appimagetool path (default: appimagetool on PATH)
#   SOURCE_DATE_EPOCH  optional, makes the embedded file mtimes reproducible
#
# The AppDir contains only the binary, AppRun, the desktop entry and the icons.
# The GUI libraries are loaded with dlopen at runtime, so the AppImage uses the
# desktop's normal Wayland/X11/EGL/GL libraries instead of bundling them. That
# keeps it small and avoids shipping a Mesa driver. `wandpad setup` is still
# required for /dev/uinput on Wayland.

set -eu

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)

VERSION=${VERSION:-0.1.0}
ARCH=${ARCH:-$(uname -m)}
BINARY=${BINARY:-$ROOT/target/release/wandpad}
OUTPUT=${OUTPUT:-$ROOT/dist/Wandpad-$VERSION-$ARCH.AppImage}
APPIMAGETOOL=${APPIMAGETOOL:-appimagetool}

case "$ARCH" in
    x86_64 | aarch64) ;;
    amd64) ARCH=x86_64 ;;
    arm64) ARCH=aarch64 ;;
    *)
        echo "unsupported AppImage architecture: $ARCH" >&2
        exit 1
        ;;
esac

for file in "$BINARY" "$ROOT/packaging/linux/wandpad.desktop" \
    "$ROOT/packaging/linux/wandpad-256.png" \
    "$ROOT/packaging/linux/wandpad.svg"; do
    if [ ! -f "$file" ]; then
        echo "missing required file: $file" >&2
        exit 1
    fi
done

if [ ! -x "$APPIMAGETOOL" ] && ! command -v "$APPIMAGETOOL" >/dev/null 2>&1; then
    echo "appimagetool not found; set APPIMAGETOOL to the downloaded tool" >&2
    exit 1
fi

WORK=$(mktemp -d "${TMPDIR:-/tmp}/wandpad-appimage.XXXXXX")
trap 'rm -rf "$WORK"' EXIT INT TERM

# The AppDir name must match the desktop file and the application id.
APPDIR=$WORK/wandpad.AppDir
install -d "$APPDIR/usr/bin" \
    "$APPDIR/usr/share/applications" \
    "$APPDIR/usr/share/icons/hicolor/256x256/apps" \
    "$APPDIR/usr/share/icons/hicolor/scalable/apps"

install -m 0755 "$BINARY" "$APPDIR/usr/bin/wandpad"
install -m 0644 "$ROOT/packaging/linux/wandpad.desktop" \
    "$APPDIR/usr/share/applications/wandpad.desktop"
install -m 0644 "$ROOT/packaging/linux/wandpad.desktop" "$APPDIR/wandpad.desktop"
install -m 0644 "$ROOT/packaging/linux/wandpad-256.png" \
    "$APPDIR/usr/share/icons/hicolor/256x256/apps/wandpad.png"
install -m 0644 "$ROOT/packaging/linux/wandpad-256.png" "$APPDIR/wandpad.png"
install -m 0644 "$ROOT/packaging/linux/wandpad.svg" \
    "$APPDIR/usr/share/icons/hicolor/scalable/apps/wandpad.svg"
install -m 0644 "$ROOT/packaging/linux/wandpad.svg" "$APPDIR/wandpad.svg"
cp "$APPDIR/wandpad.png" "$APPDIR/.DirIcon"

cat >"$APPDIR/AppRun" <<'APPRUN'
#!/bin/sh
HERE=$(dirname "$(readlink -f "$0")")
export APPDIR="$HERE"
exec "$HERE/usr/bin/wandpad" "$@"
APPRUN
chmod 0755 "$APPDIR/AppRun"

if [ -n "${SOURCE_DATE_EPOCH:-}" ]; then
    find "$APPDIR" -exec touch -h -d "@$SOURCE_DATE_EPOCH" {} +
fi

mkdir -p "$(dirname -- "$OUTPUT")"
rm -f "$OUTPUT"

# appimagetool itself is usually distributed as an AppImage. Without FUSE on a
# build runner, extract and run it instead.
if [ "${APPIMAGETOOL##*.}" = "AppImage" ]; then
    export APPIMAGE_EXTRACT_AND_RUN=1
fi
export ARCH
"$APPIMAGETOOL" --no-appstream "$APPDIR" "$OUTPUT"

chmod 0755 "$OUTPUT"
echo "built $OUTPUT"
if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$OUTPUT"
fi
