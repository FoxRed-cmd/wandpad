# Windows install and support notes

Wandpad ships on Windows 10 and 11 as a per-user NSIS installer. It does not
need administrator rights, a development toolchain, or a system-wide service:
the Host runs in the user's session and listens on the LAN.

## Install

1. Download `Wandpad-<version>-setup.exe` from the GitHub Release.
2. Run it. The build is unsigned, so SmartScreen may show **Windows protected
   your PC**. Choose **More info → Run anyway** (see
   [SmartScreen](#smartscreen) below).
3. Choose the optional desktop shortcut and finish. **Start Wandpad now** is
   selected by default.

The installer is per-user:

| Item | Location |
| --- | --- |
| Program | `%LOCALAPPDATA%\Programs\Wandpad\wandpad.exe` |
| Uninstaller | `%LOCALAPPDATA%\Programs\Wandpad\uninstall.exe` |
| Start Menu shortcut | `%APPDATA%\Microsoft\Windows\Start Menu\Programs\Wandpad\Wandpad.lnk` |
| Settings, Pairings, certificate | `%APPDATA%\Wandpad\` |

`%LOCALAPPDATA%\Programs` is the conventional per-user program directory: it
keeps executables under the user profile, separate from the configuration in
`%APPDATA%\Wandpad`, and needs no elevation.

The installer writes the HKCU value
`Software\Microsoft\Windows\CurrentVersion\Run\Wandpad` with exactly
`"<install dir>\wandpad.exe" --minimized`, the same format
`host/src/autostart.rs` writes. On a first install it also creates
`%APPDATA%\Wandpad\config.toml` with `autostart = true` and
`start_minimized = true`, so the Host's startup reconciliation keeps that Run
value instead of removing it. The Host removes the Run value whenever the saved
config says `autostart = false`; the Settings checkbox applies the change
immediately.

**Upgrades never overwrite an existing `config.toml`.** If the file is present,
the installer leaves the user's autostart, start-minimized, port and layout
choices alone, and the Host reconciles the Run value from the config at the
next start. A fresh install (no config file) gets the defaults above.

## First run, Pairing and the firewall

A fresh install saves `start_minimized = true`, so the first launch (including
**Start Wandpad now** on the finish page) opens in the notification area, not
as a window. Click the Wandpad tray icon to open it. Starting Wandpad again
from the Start Menu also asks the running Host to show its window.

In the Host window use **Pair** to show the QR and six-digit code. Scan it with the Client, confirm the code on the Host and
allow the Pairing. After that, move, click, scroll, type, media keys and the
Pad work from the phone.

The first time the Host binds its TCP listener (default port 17321), Windows
Defender Firewall shows its standard **Windows Security Alert** for
`wandpad.exe`. Tick **Private networks** and choose **Allow access**. The
Client then connects over the LAN.

There is deliberately no firewall rule in the installer: a per-user install
runs without elevation, and adding an inbound rule requires administrator
rights. The standard prompt is the supported path. If the prompt was dismissed
or denied, Windows may not ask again; open **Windows Security → Firewall &
network protection → Allow an app through firewall → Change settings**, find
Wandpad and allow it on the Private profile. The Host only needs the one TCP
port shown in its window.

## SmartScreen

Release builds are not code signed. Windows SmartScreen may warn that the
publisher is unknown, and Microsoft Defender may scan the fresh executable on
first launch. **More info → Run anyway** is the documented bypass. Code
signing is intentionally out of scope for v1; the warning does not mean the
download is corrupt. Verify the file came from the project's GitHub Release.

## Elevated windows (UIPI)

Windows blocks input from a normal-integrity process to a higher-integrity
one. If a target window belongs to an application started **as
administrator** (or to an elevated console), the Pad moves the pointer but
clicks and keys do not reach that window. This is User Interface Privilege
Isolation, not a Wandpad bug.

To control elevated windows, quit Wandpad and start it with **Run as
administrator** (right-click `wandpad.exe` → **Run as administrator**). An
elevated Host can inject into both elevated and normal windows. The HKCU
autostart entry is *not* elevated: Windows does not start login programs with
administrator rights without a UAC prompt, so after a reboot you must start
the elevated Host manually when you need it. There is no supported
"always elevated autostart" without a scheduled task and its own UAC consent.

## Toast notifications and the AppUserModelID

While its window is hidden, the Host announces Session start, reconnect,
takeover and takeover requests with Windows toast notifications.
`host/src/notify.rs` shows them as the AppUserModelID **`dev.wandpad.Host`**.

An unpackaged desktop app only gets toasts when a Start Menu shortcut carries
that exact `System.AppUserModel.ID`. NSIS cannot write the property itself, so
the installer creates the shortcut and then calls
`packaging/windows/set-aumid.ps1` (Windows PowerShell, no extra download) to
stamp it. Keep the Start Menu shortcut at its installed path: if it is deleted
or moved, toasts stop even though the Host still works. Running the installer
again repairs the shortcut and the property.

## Autostart

- The installer seeds `autostart = true` / `start_minimized = true` on a
  fresh install and writes the HKCU Run value. The Host then starts hidden
  after login, with the tray icon as its surface.
- Turn autostart off in **Settings** to remove the Run value; turn it on to
  recreate it. The config remembers the choice.
- Deleting the Start Menu shortcut does not disable autostart; the Run value
  points straight at `wandpad.exe`.
- If you move the installed directory by hand, the shortcut and Run value
  break. Reinstall instead.

## Uninstall

Use **Settings → Apps → Installed apps → Wandpad → Uninstall**, or run
`%LOCALAPPDATA%\Programs\Wandpad\uninstall.exe`. Quit Wandpad first if the
uninstaller asks; Windows cannot delete a running executable.

The uninstaller removes:

- the HKCU Run value and both per-user registry keys,
- the Start Menu folder and the desktop shortcut,
- `%LOCALAPPDATA%\Programs\Wandpad` and the uninstaller.

It asks whether to delete `%APPDATA%\Wandpad` as well. The default is **No**:
settings, saved Pairings and the Host certificate stay for a future reinstall.
A silent uninstall (`uninstall.exe /S`) also keeps them. Choose **Yes** for a
complete wipe; the Host then generates a new identity and the phone must pair
again.

## Known Windows limitations

- No code signing: SmartScreen warns on first run.
- No installer firewall rule: the standard Windows prompt must be accepted
  once (per-user installs cannot add an inbound rule without admin).
- Elevated windows need the Host started as administrator (UIPI); autostart
  is never elevated.
- No auto-update; download a newer installer and run it over the old version.
- The executable itself has no embedded icon; shortcuts use
  `packaging/windows/wandpad.ico`. This is cosmetic.
