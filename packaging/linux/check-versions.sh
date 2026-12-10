#!/bin/sh
# Keep the versions, AUR sources and package identity honest. Run from
# anywhere:
#   packaging/linux/check-versions.sh
#
# Checks:
#   - every PKGBUILD pkgver matches Cargo.toml
#   - a non-VCS AUR source does not use the VCS-only `SKIP` checksum
#   - the two AUR install scripts stay identical
#   - the nested linux/window workspace version matches the root workspace
#   - the nFPM pre-remove hook exists and the package ships both binaries
#   - the one desktop entry launches the core and groups the window
#
# nFPM takes its version from the same release variable that this script
# compares to Cargo.toml (VERSION in release-linux.yml).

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

window_version=$(sed -n 's/^version = "\(.*\)"/\1/p' \
    "$ROOT/linux/window/Cargo.toml" | head -1)
[ "$window_version" = "$version" ] ||
    fail "linux/window/Cargo.toml says $window_version, Cargo.toml says $version"

grep -qx 'version: ${VERSION}' "$ROOT/packaging/linux/nfpm.yaml" ||
    fail "nfpm.yaml must take its version from the same release VERSION variable"
grep -qx '  - src: target/release/wandpad$' "$ROOT/packaging/linux/nfpm.yaml" ||
    fail "nfpm.yaml must install the core binary"
grep -qx '  - src: target/release/wandpad-window$' "$ROOT/packaging/linux/nfpm.yaml" ||
    fail "nfpm.yaml must install the window binary"

desktop=$ROOT/packaging/linux/dev.wandpad.Host.desktop
[ -f "$desktop" ] || fail "packaging/linux/dev.wandpad.Host.desktop is missing"
[ ! -e "$ROOT/packaging/linux/wandpad.desktop" ] ||
    fail "packaging/linux/wandpad.desktop must be gone; one entry remains"
grep -qx 'StartupWMClass=dev.wandpad.Host' "$desktop" ||
    fail "the desktop entry must set StartupWMClass=dev.wandpad.Host"
grep -qx 'Exec=wandpad' "$desktop" ||
    fail "the desktop entry must launch the core with Exec=wandpad"
grep -qx 'Icon=wandpad' "$desktop" ||
    fail "the desktop entry must use Icon=wandpad"

cmp -s "$ROOT/packaging/aur/wandpad/wandpad.install" \
    "$ROOT/packaging/aur/wandpad-git/wandpad.install" ||
    fail "the AUR install scripts differ; keep the shared pre_remove in sync"

[ -x "$ROOT/packaging/linux/preremove.sh" ] ||
    fail "packaging/linux/preremove.sh is missing or not executable"

echo "check-versions: $version is consistent"
