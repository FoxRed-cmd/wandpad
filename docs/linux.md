# Installing Wandpad on Linux

Wandpad ships as a `.deb` for Ubuntu/Debian, an `.rpm` for Fedora, an AUR
package for Arch and an AppImage for any glibc desktop. Every artifact installs
the same Host binary, desktop entry, icons and systemd **user** unit.

The wayland-specific details — uinput backends, the RemoteDesktop portal and
the wlroots clipboard — are in [wayland.md](wayland.md). The short version:
after installing, run `wandpad setup` once, log out and back in, then start
Wandpad normally.

## Quick start (all distributions)

```sh
wandpad setup            # one pkexec prompt: uinput module, group, udev rule
# log out and back in so the new uinput group membership applies
id -nG | grep -w uinput  # verify after the re-login
wandpad status           # shows the running Host state
```

`wandpad setup --dry-run` prints the privileged plan and changes nothing. The
setup command is idempotent: completed steps are skipped. The package itself
never touches `/dev/uinput`, udev or group membership, so removing it cannot
leave a stale udev rule behind. The rule, the `uinput` group and the membership
belong to `wandpad setup`; remove them explicitly when you want a full rollback
(see [Uninstall](#uninstall-and-rollback)).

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
glibc, build from source against that system's toolchain.

## Fedora

```sh
sudo dnf install ./wandpad-<version>-1.x86_64.rpm
wandpad setup
# log out and back in
```

The `.rpm` declares the Fedora names of the same libraries. COPR is not used in
v1; install the release RPM directly.

## Arch Linux (AUR)

Once the AUR package is published:

```sh
yay -S wandpad        # or: paru -S wandpad
wandpad setup
# log out and back in
```

To build the checked-in recipe yourself:

```sh
cd packaging/aur
makepkg -si
```

The `PKGBUILD` builds from the `v$pkgver` source tarball with
`cargo build --release --locked` and installs the same files as the other
packages. It does not ship the udev rule and never runs privileged setup
automatically; the `.install` message repeats the `wandpad setup` step. The
`sha256sums` placeholder is replaced with the release tarball checksum when the
tag is published.

## AppImage

The AppImage needs a desktop with the normal Wayland/X11 and EGL/GL libraries;
it deliberately does not bundle Mesa or a graphics driver. It also needs
`wandpad setup`, because `/dev/uinput` access is not something an AppImage can
grant itself.

```sh
chmod +x Wandpad-<version>-x86_64.AppImage
./Wandpad-<version>-x86_64.AppImage
./Wandpad-<version>-x86_64.AppImage setup
# log out and back in
```

Use the AppImage path for setup because there is no `wandpad` command on
`PATH` when the Host is not installed system-wide.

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

Portal backends usually come with the desktop (`xdg-desktop-portal-gnome`,
`xdg-desktop-portal-kde`). They are optional dependencies of the Arch package
and are already present on a normal GNOME/KDE installation.

## Autostart and the systemd unit

The packages install `/usr/lib/systemd/user/wandpad.service` (the AppImage does
not). It is not enabled by default. The Settings checkbox installs a per-user
copy under `$XDG_CONFIG_HOME/systemd/user/` and enables it, so Wandpad starts
minimized at the next graphical login:

```sh
systemctl --user status wandpad.service
systemctl --user disable --now wandpad.service   # turn autostart off
```

The packaged unit is the same unit the Settings checkbox writes
(`host/src/autostart.rs`) — `After`/`PartOf`/`WantedBy=graphical-session.target`,
`ExecStart=… --minimized`, `Restart=on-failure` — with one path difference: the
system copy runs `/usr/bin/wandpad`, while the per-user copy points at the
executable that installed it (and at `$APPIMAGE` for an AppImage). A compositor
that never starts `graphical-session.target` (some bare wlroots sessions) will
not autostart; launch Wandpad manually there.

## Uninstall and rollback

If autostart was enabled, turn it off before removing the binary:

```sh
systemctl --user disable --now wandpad.service
rm -f "${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/wandpad.service"
rm -f "${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/graphical-session.target.wants/wandpad.service"
systemctl --user daemon-reload
```

Then remove the package or AppImage:

```sh
sudo apt remove wandpad                # Ubuntu/Debian
sudo dnf remove wandpad                # Fedora
sudo pacman -Rns wandpad               # Arch
rm Wandpad-<version>-x86_64.AppImage   # AppImage
```

The package did **not** install a udev rule and does not own the `uinput`
group. Undo the `wandpad setup` changes explicitly, as described in
[wayland.md § Uninstall / rollback](wayland.md#uninstall--rollback):

```sh
sudo rm -f /etc/udev/rules.d/60-wandpad-uinput.rules
sudo udevadm control --reload-rules
sudo gpasswd -d "$USER" uinput
sudo groupdel uinput          # only if nothing else uses it
```

Then log out and back in. Removing a package therefore never leaves a dangling
udev rule; the group membership is visible and removable with the commands
above. The Wandpad configuration in `$XDG_CONFIG_HOME/wandpad/` (Pairings,
certificate, restore token) is user data and is not deleted by the package
manager; remove that directory yourself if you want a full reset.

## What is verified where

The release workflow builds these artifacts on `ubuntu-22.04` with the pinned
Rust toolchain, validates the desktop entry and the unit, and attaches the
`.deb`, `.rpm` and AppImage to the `v*` GitHub Release. The AUR recipe is built
on Arch by its users.

This repository's development machine is Fedora with GNOME Wayland. The binary,
unit text, desktop file and icon are checked locally; clean installs on Ubuntu,
Fedora and Arch, the real portal grant and the real wlroots clipboard still
need the manual matrix in [wayland.md](wayland.md).
