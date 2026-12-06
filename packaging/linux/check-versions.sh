#!/bin/sh
# Keep the versions and AUR sources honest. Run from anywhere:
#   packaging/linux/check-versions.sh
#
# Checks:
#   - every PKGBUILD pkgver matches Cargo.toml
#   - the AppImage builder default matches Cargo.toml
#   - a non-VCS AUR source does not use the VCS-only `SKIP` checksum
#   - the two AUR install scripts stay identical
#   - the nFPM pre-remove hook exists
#
# nFPM and the AppImage take their version from the same release variable that
# this script compares to Cargo.toml (VERSION in release-linux.yml).

set -eu

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)

fail() {
    echo "check-versions: $*" >&2
    exit 1
}

[ -n "$version" ] || fail "could not read the workspace version from Cargo.toml"

for pkgbuild in "$ROOT"/packaging/aur/*/PKGBUILD; do
    [ -f "$pkgbuild" ] || fail "no PKGBUILD found under packaging/aur"
    pkgver=$(sed -n 's/^pkgver=//p' "$pkgbuild" | head -1)
    [ "$pkgver" = "$version" ] || fail "$pkgbuild says pkgver=$pkgver, Cargo.toml says $version"

    if ! grep -Eq '^source=\(.*git\+' "$pkgbuild"; then
        if grep -Eq "^sha256sums=\(['\"]SKIP['\"]\)" "$pkgbuild"; then
            fail "$pkgbuild is not a VCS source but uses sha256sums=('SKIP')"
        fi
        grep -q "tags/v\$pkgver.tar.gz" "$pkgbuild" ||
            fail "$pkgbuild does not point at the v\$pkgver release tarball"
    fi
done

grep -qx 'version: ${VERSION}' "$ROOT/packaging/linux/nfpm.yaml" ||
    fail "nfpm.yaml must take its version from the same release VERSION variable"

appimage_version=$(sed -n 's/^VERSION=${VERSION:-\(.*\)}$/\1/p' \
    "$ROOT/packaging/linux/build-appimage.sh" | head -1)
[ "$appimage_version" = "$version" ] ||
    fail "build-appimage.sh defaults to $appimage_version, Cargo.toml says $version"

cmp -s "$ROOT/packaging/aur/wandpad/wandpad.install" \
    "$ROOT/packaging/aur/wandpad-git/wandpad.install" ||
    fail "the AUR install scripts differ; keep the shared pre_remove in sync"

[ -x "$ROOT/packaging/linux/preremove.sh" ] ||
    fail "packaging/linux/preremove.sh is missing or not executable"

echo "check-versions: $version is consistent"
