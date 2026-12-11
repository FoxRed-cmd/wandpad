# Installing Wandpad on Linux

Wandpad is built as a `.deb` for Ubuntu/Debian, an `.rpm` for Fedora, Arch
recipes in `packaging/aur/`, and a `wandpad-$version-linux-x86_64.tar.gz` for
manual installation. Every artifact installs two binaries: `wandpad`, the
headless Host core, and `wandpad-window`, the GTK4/libadwaita window. The
system packages and the tarball also install a systemd **user** unit.

For Arch there are two recipes in `packaging/aur/`: `wandpad-git` is the VCS
package that can be published as-is, and `wandpad` is a release template whose
tarball checksum is filled in after a `v$pkgver` tag exists. Nothing has been
uploaded to the AUR yet; install from the recipe or from a release artifact.

There is **no AppImage** in this release. The supported artifacts are the
packages and the tarball; the tarball is the generic fallback for a desktop
without a package. AppImage may return as a separate packaging effort.

The wayland-specific details — uinput backends, the Wayland clipboard and the
portal fallback — are in [wayland.md](wayland.md). The short version:
after installing, run `wandpad setup` once, log out and back in, then start
Wandpad normally. The person-runnable window checks are in
[manual-linux-window.md](manual-linux-window.md).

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

## Firewall and the advertised address

The Host listens on TCP **17321** by default. A host firewall that is enabled
with a default-deny policy still lets the process listen, but it drops the
Client's first connection, so the phone looks like it never reaches the Host
and the Allow/Deny dialog never appears. Setup prints a reminder when it finds
ufw or firewalld active; allow the port once, using the port from
`config.toml` if it was changed:

```sh
sudo ufw allow 17321/tcp                  # ufw
sudo firewall-cmd --permanent \
  --add-port=17321/tcp                    # firewalld
sudo firewall-cmd --reload
```

The QR and the manual hint advertise the IPv4 address of the default route,
but never loopback, link-local or a virtual interface (VPN, Docker, libvirt,
WireGuard and similar). The address is resolved again when **Create 6-digit
code** starts an offer, so a login autostart that ran before the network came
up does not keep `127.0.0.1`; `wandpad status` also prints the current
`advertising host:port`. Override the choice when the physical LAN is not the
default route:

```sh
wandpad --advertise 192.168.3.33
```

or persist it in `$XDG_CONFIG_HOME/wandpad/config.toml`:

```toml
advertise = "192.168.3.33"
```

An explicit override is kept for every offer. The Pair page shows the address
from the current offer after **Create 6-digit code** resolves it.

## The Host window

Every artifact installs the same two binaries side by side: `wandpad`, the
headless Host core, and `wandpad-window`, the GTK4/libadwaita Host window. The
window is a separate process that projects core state over the user-scoped
unix socket, so closing or crashing it cannot end the live Session. It never
writes `config.toml` and never sees a Pairing secret.

The desktop entry is `dev.wandpad.Host.desktop` with `Exec=wandpad`,
`Icon=wandpad` and `StartupWMClass=dev.wandpad.Host`. On Wayland, GNOME matches
the window's application id (`dev.wandpad.Host`) to the entry; on X11 it
matches the WM class. Both installed icons use the `wandpad` name, so the
window groups under the Wandpad icon and name rather than showing as a second
application called `wandpad-window`.

How the window behaves:

- A normal `wandpad` launch starts the core and opens the window. `--minimized`
  (which the autostart unit passes) starts the core and tray only. Running
  `wandpad-window` directly also starts the core when none is running, with
  `--minimized --from-window`, and reports a failure on the Status page.
- Closing the window exits only the window process. The core keeps listening,
  the tray stays where the desktop has one, and the live Session continues.
  Reopen it with the tray's **Open**, by starting `wandpad` again, or with
  `wandpad pair`, which opens the window on the **Pair** page. Plain GNOME has
  no tray icon, so there the second launch and `wandpad pair` are the way back.
- **Quit** in the window menu sends `quit` and stops the core. **Disconnect**
  ends only the live Session. Closing the window does neither.
- The window remembers its size in
  `$XDG_CONFIG_HOME/wandpad/window.toml` and restores it on the next launch.

### Wayland focus and placement

Wayland does not let a client place itself, so the window never restores its
position — only its size — on Wayland or X11. When the core starts the window
for a takeover request it passes `--no-focus`, and a running window asks for a
raise without activation. This is **best effort**: the window calls
`unminimize()` and `set_visible(true)` without `present()` or grabbing focus,
and the compositor makes the final call. GNOME and KDE may restore and raise
the window without focus, may only mark it urgent, or may leave it where it is
depending on focus-stealing policy. If the window is closed, the takeover
request starts a new one. A window reports `window_visible` only while it is
mapped and not minimized; Wayland may not expose the minimized state, so the
core sends a desktop notification whenever no visible window reported itself,
with that limitation recorded honestly.

### Runtime libraries

The packages pull these automatically. A tarball installation must install
them itself:

| Distribution | GTK4 | libadwaita |
| --- | --- | --- |
| Debian / Ubuntu | `libgtk-4-1` (>= 4.6) | `libadwaita-1-0` (>= 1.1) |
| Fedora | `gtk4` (>= 4.6) | `libadwaita` (>= 1.1) |
| Arch | `gtk4` | `libadwaita` |

The core additionally needs `libxkbcommon`, the Wayland client/EGL libraries
and the X11/XCB/Xcursor/Xi/Xrender libraries it links against; the package
dependencies name them and the tarball needs the same set.

## Ubuntu / Debian

Download the `.deb` for your architecture from the GitHub Release, then:

```sh
sudo apt install ./wandpad_<version>-1_amd64.deb
wandpad setup
# log out and back in
```

The package declares the Wayland/X11/EGL runtime libraries it needs
(`libxkbcommon`, `libwayland-client`, `libX11` and friends), a glibc 2.35
baseline, and GTK4 (`libgtk-4-1 >= 4.6`) with libadwaita (`libadwaita-1-0 >=
1.1`) for the window. It installs `/usr/bin/wandpad` and
`/usr/bin/wandpad-window`; the desktop entry `dev.wandpad.Host.desktop`
launches the core, which opens the window. On distributions with an older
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

The `.rpm` declares the Fedora names of the same libraries, including `gtk4`
and `libadwaita`, and installs both binaries. COPR is not used in v1; install
the release RPM directly. The CI smoke test installs the RPM in a Fedora
container and checks the file layout and both `--version` commands.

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

Both use `cargo build --release --locked` for the core and for the nested
`linux/window` workspace, run a `check()` that asserts both `wandpad
--version` and `wandpad-window --version`, and install the same files as the
other packages. Their `depends` include `gtk4` and `libadwaita`. They do not
ship the udev rule and never run privileged setup automatically; the `.install`
message repeats the `wandpad setup` step, and `pre_remove` runs `wandpad setup
--remove` before the binary disappears. The release recipe's `sha256sums` is a
release-time input: a non-VCS source with `SKIP` is rejected by
`packaging/linux/check-versions.sh`.

## Tarball

The `wandpad-<version>-linux-x86_64.tar.gz` is the generic fallback for a glibc
desktop without a package. It contains both binaries
(`usr/bin/wandpad` and `usr/bin/wandpad-window`), the
`dev.wandpad.Host.desktop` entry, the systemd user unit, both icon sizes and
the documentation. Copy the tree into `/usr` (or unpack it and run the binaries
from the extracted directory):

```sh
tar -xzf wandpad-<version>-linux-x86_64.tar.gz
sudo cp -a wandpad-<version>-linux-x86_64/usr/. /usr/
sudo update-desktop-database
```

The tarball does not pull dependencies. It needs the same runtime libraries as
the packages, including **GTK4 4.6+** and **libadwaita 1.1+** for
`wandpad-window`, plus the Wayland/X11/EGL libraries for the core. Install them
with your distribution's package manager (`libgtk-4-1`/`libadwaita-1-0` on
Debian/Ubuntu, `gtk4`/`libadwaita` on Fedora and Arch). The binary uses the
system toolkit, so the window follows the desktop's light/dark preference.

## Clipboard text on Wayland

The packaged binary is the same Linux build that uses:

- **GNOME and KDE Wayland:** pointer, buttons, scroll, keys and media through
  uinput; arbitrary Unicode text through the X11 (XWayland) clipboard bridge,
  pasted with Shift+Insert; both the previous clipboard and the previous
  primary selection are restored best effort. Both selections are filled
  because terminals paste the primary selection on Shift+Insert and browsers
  paste the regular clipboard. The bridge keeps keyboard focus where it is;
  without XWayland the Host falls back to `wl-copy`/`wl-paste`, which can blink
  the focused window. No portal grant is needed.
  `wandpad status` reports `clipboard` and `text_full: true` while the route is
  usable. This works under a Russian layout because Insert is the same key in
  every XKB layout.
- **Sway, Hyprland and other wlroots compositors:** the same uinput input plus
  clipboard text through `wlr-data-control`/`ext-data-control`, with
  Shift+Insert injected and both previous selections restored best effort.
- **Portal fallback:** if `wl-clipboard` is missing, GNOME/KDE fall back to the
  RemoteDesktop portal. Its keysym lookup only finds characters in the active
  layout, so mixed-script text needs the clipboard package. The Wandpad window
  offers **Grant/Restore full text…** only on this fallback.
- **X11:** XTest and native keysym typing; no clipboard or portal setup.
- **Lock screen:** input may work while the user session is alive; text falls
  back to layout keycodes because the clipboard is suspended. The login greeter
  is not supported.

`wl-clipboard` is a package dependency. The portal backends
(`xdg-desktop-portal-gnome`, `xdg-desktop-portal-kde`) are an optional fallback
for systems without `wl-clipboard`.

## Autostart and the systemd unit

The packages install `/usr/lib/systemd/user/wandpad.service`. It is not enabled
by default. The Settings checkbox installs a per-user copy under
`$XDG_CONFIG_HOME/systemd/user/` and enables it, so Wandpad starts minimized at
the next graphical login:

```sh
systemctl --user status wandpad.service
systemctl --user disable --now wandpad.service   # turn autostart off
```

The packaged unit is byte-identical to the unit the Settings checkbox writes
(`host/src/autostart.rs`) — `After`/`PartOf`/`WantedBy=graphical-session.target`,
`ExecStart=… --minimized`, `Restart=on-failure` — except for the executable:
the system copy runs `/usr/bin/wandpad`, while the per-user copy points at the
executable that installed it. A compositor that never starts
`graphical-session.target` (some bare wlroots sessions) will not autostart;
launch Wandpad manually there.

## Upgrade

Install the newer package over the old one (`apt install ./…`, `dnf upgrade
./…`, `pacman -U …`, or rebuild the AUR recipe). The package replaces both
binaries and the desktop entry, so the window and core stay in step: they are
released together and refuse a mismatched local-channel version at the
handshake. The old `wandpad.desktop` leaves the file list, so package managers
drop it; the new `dev.wandpad.Host.desktop` takes its place and the icon
grouping is unchanged.

Settings, saved Pairings, the certificate and the full-text restore token in
`$XDG_CONFIG_HOME/wandpad/` are user data and are not touched by an upgrade.
The window's `window.toml` in the same directory is also kept. A running core
keeps the old executable until it restarts, so Quit and start Wandpad again
after an upgrade; the window and core should report the same version in
**About**.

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

Then remove the package:

```sh
sudo apt remove wandpad                          # Ubuntu/Debian
sudo dnf remove wandpad                          # Fedora
sudo pacman -Rns wandpad-git                     # Arch
```

That removes both `/usr/bin/wandpad` and `/usr/bin/wandpad-window`, the desktop
entry, the icons and the packaged systemd unit. A window that is still open
afterwards shows **Start Host** once its core is gone; close it, or quit the
Host first.

For packages the hook does the rollback automatically; if it reported a
failure, run `sudo wandpad setup --remove` again while the binary is still
installed. The canonical manual rollback and the legacy-state fallback are
documented once in [wayland.md § Uninstall / rollback](wayland.md#uninstall--rollback).

The Wandpad configuration in `$XDG_CONFIG_HOME/wandpad/` (Pairings,
certificate, restore token) is user data and is not deleted by the package
manager; remove that directory yourself if you want a full reset.

## What is verified where

The release workflow builds the `.deb`, `.rpm` and tarball on `ubuntu-22.04`
with the pinned Rust toolchain and the GTK 4.6/libadwaita 1.1 baseline. It
formats, lints, tests and builds the window, runs its Xvfb smoke test, then
validates the desktop entry and the unit, builds both packages, checks both
binaries and the GTK dependencies, installs the `.deb` on Ubuntu (including
removal), and installs the `.rpm` in a Fedora container. It also runs
`packaging/linux/check-versions.sh`, which keeps `Cargo.toml`, the nested
window workspace, both AUR recipes and the desktop entry identity in agreement.

The AUR recipes are built by their users on Arch, not by this workflow. This
repository's development machine is Fedora with GNOME Wayland. The binary,
unit text, desktop file and icon are checked locally; the native look, wayland
focus behaviour, HiDPI, consent flows and the real clipboard paste still need the
manual matrix in [manual-linux-window.md](manual-linux-window.md), with the
input and text rows in [wayland.md](wayland.md).
