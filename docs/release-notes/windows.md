## Wandpad for Windows

Download `Wandpad-<version>-setup.exe` and run it. It installs per user under
`%LOCALAPPDATA%\Programs\Wandpad` with no administrator rights, no
prerequisites and no download at install time.

- **New native window.** The Host is now a headless core plus a WinUI 3 window
  with Status, Pair, Clients and Settings, Mica on Windows 11 and a solid
  system-coloured fallback on Windows 10, native light/dark and accent colour,
  a crisp vector QR code, and `ContentDialog` consent for Pairing, Takeover,
  Revoke and About.
- **The window is optional.** Closing it leaves the Host, the tray and the live
  phone Session running; the tray's **Open**, a second launch and
  `wandpad pair` bring it back. **Quit** stops the Host.
- **Same identity through the split.** The Start Menu shortcut and toasts stay
  on `wandpad.exe`; saved Pairings and the certificate survive upgrades and are
  kept on uninstall by default.
- **Size.** The self-contained window payload is 217.0 MB installed and
  compresses into a 54.3 MB installer.
- **Unsigned.** SmartScreen may warn on first run: choose **More info → Run
  anyway**. Accept the standard Windows firewall prompt on first launch.

Install, autostart, uninstall and the full manual checklist are in
[docs/windows.md](../windows.md). The core, window build, publish and installer
are CI-checked; a clean Windows 10/11 VM, an offline/non-administrator install
and a real-phone pairing and takeover are still manual and pending.
