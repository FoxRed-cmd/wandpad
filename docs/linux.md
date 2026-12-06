# Installing Wandpad on Linux

Wandpad is built as a `.deb` for Ubuntu/Debian, an `.rpm` for Fedora, an
AppImage for any glibc desktop, and a `wandpad-$version-linux-x86_64.tar.gz`
with the same files for manual installation. The system packages (`.deb`,
`.rpm`, Arch package and tarball) also install a systemd **user** unit; the
AppImage does not.

For Arch there are two recipes in `packaging/aur/`: `wandpad-git` is the VCS
package that can be published as-is, and `wandpad` is a release template whose
tarball checksum is filled in after a `v$pkgver` tag exists. Nothing has been
uploaded to the AUR yet; install from the recipe or from a release artifact.

The wayland-specific details — uinput backends, the RemoteDesktop portal and
the wlroots clipboard — are in [wayland.md](wayland.md). The short version:
after installing, run `wandpad setup` once, log out and back in, then start
Wandpad normally.

## Quick start (packages and tarball)

```sh
wandpad setup            # one pkexec prompt: uinput module, group, udev rule
# log out and back in so the new uinput group membership applies
id -nG | grep -w uinput  # verify after the re-login
wandpad status           # shows the running Host state
```

`wandpad setup --dry-run` prints the privileged plan and changes nothing. The
setup command is idempotent: completed steps are skipped. It records what it
created in `/var/lib/wandpad/setup-state.json`; `wandpad setup --remove`
reverses exactly that record. The package pre-remove hooks run the same command
before the binary is deleted, so removing a package does not leave the rule or
the memberships behind.

## Ubuntu / Debian

Download the `.deb` for your architecture from the GitHub Release, then:

```sh
sudo apt install ./wandpad_<version>-1_amd64.deb
wandpad setup
# log out and back in
```

The package declares the Wayland/X11/EGL runtime libraries it needs
(`libxkbcommon`, `libwayland-client`, `libX11` and friends) and a glibc 2.35
baseline, matching the Ubuntu 22.04 CI build. On distributions with an older
glibc, build from source against that system's toolchain. `xdg-desktop-portal`
is a **Recommends** so full Unicode text on GNOME/KDE is discoverable; install
the backend for your desktop (`xdg-desktop-portal-gnome` or
`xdg-desktop-portal-kde`) if it is not already present.

## Fedora

```sh
sudo dnf install ./wandpad-<version>-1.x86_64.rpm
wandpad setup
# log out and back in
```

The `.rpm` declares the Fedora names of the same libraries. COPR is not used in
v1; install the release RPM directly. The CI smoke test installs the RPM in a
Fedora container and checks the file layout and `wandpad --version`.

## Arch Linux (AUR)

The publishable recipe is `wandpad-git`; the `wandpad` release recipe is a
template that needs the release tarball checksum. Once published, the VCS
package installs with:

```sh
yay -S wandpad-git        # or: paru -S wandpad-git
wandpad setup
# log out and back in
```

To build either checked-in recipe yourself:

```sh
cd packaging/aur/wandpad-git   # or packaging/aur/wandpad
makepkg -si
```

Both use `cargo build --release --locked`, run a `check()` that asserts
`wandpad --version`, and install the same files as the other packages. They do
not ship the udev rule and never run privileged setup automatically; the
`.install` message repeats the `wandpad setup` step, and `pre_remove` runs
`wandpad setup --remove` before the binary disappears. The release recipe's
`sha256sums` is a release-time input: a non-VCS source with `SKIP` is rejected
by `packaging/linux/check-versions.sh`.

## AppImage

The AppImage needs a desktop with the normal Wayland/X11 and EGL/GL libraries;
it deliberately does not bundle Mesa or a graphics driver. It also needs
`wandpad setup`, because `/dev/uinput` access is not something an AppImage can
grant itself.

```sh
chmod +x Wandpad-<version>-x86_64.AppImage
./Wandpad-<version>-x86_64.AppImage setup   # setup first; it returns when done
# log out and back in
./Wandpad-<version>-x86_64.AppImage         # now start the GUI
```

The binary lives inside the AppImage, so use the AppImage path for setup; there
is no `wandpad` command on `PATH` when the Host is not installed system-wide.
`./Wandpad-<version>-x86_64.AppImage setup --remove` reverses it later.

Use the Settings checkbox to enable autostart. When Wandpad runs from an
AppImage, the autostart entry points at the stable `$APPIMAGE` path, not the
temporary `/tmp/.mount_*` directory. If FUSE is unavailable (some minimal or
container systems), run the AppImage with `APPIMAGE_EXTRACT_AND_RUN=1`.

## Portal text on GNOME/KDE and clipboard text on wlroots

The packaged binary is the same Linux build that uses:

- **GNOME and KDE Wayland:** pointer, buttons, scroll, keys and media through
  uinput; arbitrary Unicode text through the RemoteDesktop portal. Open the
  Wandpad window and click **Grant full text…** (or **Restore full text…**
  when a token is stored) once. The Host never opens the dialog on its own.
  `wandpad status` reports `granted`, `needs grant`, `restore failed` or
  `unavailable`. GNOME 46+ persists the grant; KDE may re-prompt after a reboot
  and GNOME < 46 asks each session.
- **Sway, Hyprland and other wlroots compositors:** the same uinput input plus
  clipboard text through `wlr-data-control`/`ext-data-control`, with Ctrl+V
  injected and the previous clipboard restored best effort. No portal grant is
  needed; `wandpad status` reports `clipboard` and `text_full: true` while the
  route is usable.
- **X11:** XTest and native keysym typing; no portal and no clipboard setup.
- **Lock screen:** input may work while the user session is alive; text falls
  back to layout keycodes. The login greeter is not supported.

The backend comes with a normal desktop (`xdg-desktop-portal-gnome`,
`xdg-desktop-portal-kde`). These are optional dependencies of the Arch package
and a Recommends of the Debian package; install the one matching your desktop.

## Autostart and the systemd unit

The packages install `/usr/lib/systemd/user/wandpad.service`; the AppImage does
not. It is not enabled by default. The Settings checkbox installs a per-user
copy under `$XDG_CONFIG_HOME/systemd/user/` and enables it, so Wandpad starts
minimized at the next graphical login:

```sh
systemctl --user status wandpad.service
systemctl --user disable --now wandpad.service   # turn autostart off
```

The packaged unit is byte-identical to the unit the Settings checkbox writes
(`host/src/autostart.rs`) — `After`/`PartOf`/`WantedBy=graphical-session.target`,
`ExecStart=… --minimized`, `Restart=on-failure` — except for the executable:
the system copy runs `/usr/bin/wandpad`, while the per-user copy points at the
executable that installed it (and at `$APPIMAGE` for an AppImage). A compositor
that never starts `graphical-session.target` (some bare wlroots sessions) will
not autostart; launch Wandpad manually there.

## Uninstall and rollback

The `.deb`, `.rpm` and Arch `pre_remove` hooks run `wandpad setup --remove`
before the binary is deleted. It removes the udev rule setup installed, removes
only the users setup added from the `uinput` group, and deletes the group only
when it is empty. A group that already existed (a shared `uinput` group) is
never deleted. All of that is idempotent.

If autostart was enabled, turn it off before removing the binary:

```sh
systemctl --user disable --now wandpad.service
rm -f "${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/wandpad.service"
rm -f "${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/graphical-session.target.wants/wandpad.service"
systemctl --user daemon-reload
```

Then remove the package or AppImage:

```sh
sudo apt remove wandpad                          # Ubuntu/Debian
sudo dnf remove wandpad                          # Fedora
sudo pacman -Rns wandpad-git                     # Arch
./Wandpad-<version>-x86_64.AppImage setup --remove   # AppImage, before deleting it
rm Wandpad-<version>-x86_64.AppImage
```

For the AppImage, run the `setup --remove` line first. For packages the hook
does it automatically; if it reported a failure, run `sudo wandpad setup
--remove` again while the binary is still installed. The canonical manual
rollback and the legacy-state fallback are documented once in
[wayland.md § Uninstall / rollback](wayland.md#uninstall--rollback).

The Wandpad configuration in `$XDG_CONFIG_HOME/wandpad/` (Pairings,
certificate, restore token) is user data and is not deleted by the package
manager; remove that directory yourself if you want a full reset.

## What is verified where

The release workflow builds the `.deb`, `.rpm`, AppImage and tarball on
`ubuntu-22.04` with the pinned Rust toolchain, validates the desktop entry and
the unit, installs the `.deb` on Ubuntu, and installs the `.rpm` in a Fedora
container. It also runs `packaging/linux/check-versions.sh`, which keeps
`Cargo.toml`, both AUR recipes and the AppImage default in agreement.

The AUR recipes are built by their users on Arch, not by this workflow. This
repository's development machine is Fedora with GNOME Wayland. The binary,
unit text, desktop file and icon are checked locally; the real portal grant and
the real wlroots clipboard still need the manual matrix in
[wayland.md](wayland.md).
