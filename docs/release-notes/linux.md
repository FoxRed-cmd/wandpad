## Wandpad for Linux

Wandpad packages now install two binaries: `wandpad`, the headless Host core,
and `wandpad-window`, its window. Install the `.deb`, `.rpm`, an AUR recipe or
the tarball, then run `wandpad setup` once and log out and back in.

- **Native GTK4/libadwaita window.** The Linux Host window is a real GNOME
  application with Status, Pair, Clients and Settings, native light/dark,
  system fonts and icons, a crisp vector QR code, and modal consent for
  Pairing, Takeover, Revoke and About. It builds against the Ubuntu 22.04
  baseline (GTK 4.6, libadwaita 1.1) and uses only Adw 1.1 APIs.
- **A separate process.** Closing the window leaves the core, the tray where the
  desktop has one, and the live phone Session running; the tray's **Open**, a
  second `wandpad` launch and `wandpad pair` bring it back. **Quit** stops the
  Host, **Disconnect** ends only the Session, and the window remembers its size
  between launches.
- **Two binaries, one identity.** Packages install `/usr/bin/wandpad` and
  `/usr/bin/wandpad-window` side by side with the
  `dev.wandpad.Host.desktop` entry and the Wandpad icon. Upgrades replace both
  and uninstall removes both; settings, saved Pairings, the certificate and the
  restore token stay in `$XDG_CONFIG_HOME/wandpad/`.
- **A toolkit dependency.** The window links GTK4 and libadwaita, and the
  packages depend on `libgtk-4-1`/`libadwaita-1-0` (Debian/Ubuntu) or
  `gtk4`/`libadwaita` (Fedora, Arch). The tarball does not pull dependencies:
  install GTK4 4.6+ and libadwaita 1.1+ first. The core still needs no toolkit.
- **No AppImage.** This release has no single-file bundle. The supported
  artifacts are `.deb`, `.rpm`, the AUR recipes and the tarball; the tarball is
  the generic fallback for a desktop without a package. AppImage may return as
  a separate packaging effort.
- **One Linux frontend.** GNOME users get native controls; KDE users get a
  well-behaved GTK application rather than a Breeze one. This is the documented
  trade-off of choosing one Linux toolkit (ADR-0008), not a missing feature.

Install, upgrade, uninstall, autostart, the full-text Grant/Restore flow and
the GTK runtime packages are in [docs/linux.md](../linux.md). The
person-runnable GNOME, KDE and X11 window matrix is in
[docs/manual-linux-window.md](../manual-linux-window.md); the input and text
backends underneath are in [docs/wayland.md](../wayland.md). The packages and
the Xvfb smoke are CI-checked; the native look, HiDPI, compositor focus
behaviour and a real-phone pairing and takeover are still manual.
