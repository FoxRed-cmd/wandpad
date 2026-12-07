# Windows install and support notes

Wandpad ships on Windows 10 and 11 as a per-user NSIS installer. It does not
need administrator rights, a development toolchain, or a system-wide service:
the Host runs in the user's session and listens on the LAN.

## Verification status

The installer script, the Host build and the artifact upload are checked by CI.
The manual acceptance criteria are still **pending**: no clean Windows 10/11 VM
has yet run the installer, accepted the firewall prompt, paired a phone and
controlled the PC. Treat the install, firewall and first-run steps below as the
expected behaviour to verify, not as test results. A local `makensis` build on
Linux is a packaging/toolchain smoke test only; it is not Windows evidence.

## Release builds

`.github/workflows/release-windows.yml` builds on `v*` tags but does not create
a GitHub Release; that belongs to the unified release workflow. A tag must be
`vMAJOR.MINOR.PATCH` with an optional prerelease suffix (`v1.0.0-rc1` is fine),
and its version must equal the `wandpad` workspace version in `Cargo.toml`,
otherwise CI fails before building. `VIProductVersion` and `VIFileVersion` use
the numeric `MAJOR.MINOR.PATCH.0`, so prerelease tags still produce a valid
installer.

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
`%APPDATA%\Wandpad\config.toml` with `autostart = true` only; every other field
keeps the Host's default (in particular `start_minimized = false`). The Run
value itself passes `--minimized`, so login autostart is still hidden. The Host
removes the Run value whenever the saved config says `autostart = false`; the
Settings checkbox applies the change immediately.

**Upgrades never overwrite an existing `config.toml`.** If the file is present,
the installer leaves the user's autostart, start-minimized, port and layout
choices alone. If that config still has a Run value, the installer rewrites it
to the new install directory; if autostart is off, the value stays absent. The
Host reconciles the Run value from the config at the next start.

A silent install or upgrade (`setup.exe /S`) has no one to answer the
running-Host prompt, so it stops `wandpad.exe` with `taskkill` before replacing
it and exits non-zero if the binary is still locked.

## First run, Pairing and the firewall

A fresh install does not turn on "start minimized", so the first launch
(including **Start Wandpad now** on the finish page) shows the Host window.
Click the Wandpad tray icon to hide or show it. A login launch uses
`--minimized` and therefore starts in the notification area. Starting Wandpad
again from the Start Menu also asks the running Host to show its window.

Pairing and control on a clean VM are **manual checks, still pending**. The
expected flow: in the Host window use **Pair** to show the QR and six-digit
code. Scan it with the Client, confirm the code on the Host and allow the
Pairing. After that, move, click, scroll, type, media keys and the Pad should
work from the phone.

The firewall check is also pending: the first time the Host binds its TCP
listener (default port 17321), Windows Defender Firewall is expected to show
its standard **Windows Security Alert** for `wandpad.exe`. Tick **Private
networks** and choose **Allow access**. The Client then connects over the LAN.

There is deliberately no firewall rule in the installer: a per-user install
runs without elevation, and adding an inbound rule requires administrator
rights. The standard prompt is the supported path. If the prompt was dismissed
or denied, Windows may not ask again; open **Windows Security → Firewall &
network protection → Allow an app through firewall → Change settings**, find
Wandpad and allow it on the Private profile. The Host only needs the one TCP
port shown in its window.

## Host window (WinUI 3) checks

The native Host window lives in `windows/ui/` and is built separately from the
Rust core. It is unpackaged and self-contained, so it needs no installer and no
prerequisites to try:

```powershell
dotnet build windows/ui/Wandpad.HostWindow/Wandpad.HostWindow.csproj -warnaserror
dotnet test windows/ui/Wandpad.HostWindow.Core.Tests/Wandpad.HostWindow.Core.Tests.csproj -warnaserror
pwsh -File windows/ui/scripts/publish.ps1
pwsh -File windows/ui/scripts/run-published.ps1
```

The window connects to the running Host core over the per-user local channel.
Start `wandpad.exe` first; if it is not running, the window says **Host not
running** and offers to close. The packaging tickets still have to carry and
launch the window from the installer, so a release install does not start it
yet.

Status page checks on a real desktop (ticket #27):

- The listener row shows the port the Host is actually bound to, and says
  **Listening** only while it is.
- The Host fingerprint matches `wandpad status`; it can be selected and
  **Copy fingerprint** puts it on the clipboard.
- The current Session row follows the live Session: starting, reconnecting,
  taking over and ending update without any click.
- Full text shows its state; when the core offers a stored restore, the
  information bar carries one **Restore full text** action, which asks the core
  to reopen the portal grant. Without `canRestore` there is no button.
- Settings edits port, pointer sensitivity, Host layout, autostart and
  start-minimized. Each edit is a field-level set and the value shown is the
  core's echo. A saved port change is labelled restart-required while the live
  port stays visible, a `--port` run is marked as not written to config, and a
  failed autostart change or config write is shown in an information bar.
- **Disconnect** in the footer ends the active Session immediately, with no
  confirmation. **About** opens a dialog. **Quit** stops the Host and closes
  the window.
- Closing the window (or killing its process) leaves `wandpad.exe`, the tray
  and the phone Session alive. Reopening reconnects.

Still pending a clean VM: the same checks on Windows 10 22H2, at 150% and 200%
scaling, on two monitors with different scaling, with Narrator, and with a real
phone Session. `windows/ui/README.md` lists the probe variables and the
automated artifact checks.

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
the installer calls `packaging/windows/set-aumid.ps1` (Windows PowerShell, no
extra download) to create the shortcut and stamp it in one step. The installer
also registers `HKCU\Software\Classes\AppUserModelId\dev.wandpad.Host` with
`DisplayName=Wandpad` and an `IconUri` pointing at `wandpad.exe`, so toasts
show a Wandpad identity. Keep the Start Menu shortcut at its installed path:
if it is deleted or moved, toasts stop even though the Host still works.
Running the installer again repairs the shortcut, the property and the
registration.

## Autostart

- The installer seeds `autostart = true` on a fresh install and writes the
  HKCU Run value with `--minimized`. The Host then starts hidden after login,
  with the tray icon as its surface.
- Turn autostart off in **Settings** to remove the Run value; turn it on to
  recreate it. The config remembers the choice.
- Deleting the Start Menu shortcut does not disable autostart; the Run value
  points straight at `wandpad.exe`.
- If you move the installed directory by hand, the Start Menu shortcut keeps
  pointing at the old path until you reinstall. The Run value is rewritten
  from the running executable at the next Host start while autostart is
  enabled, so autostart itself recovers.

## Uninstall

Use **Settings → Apps → Installed apps → Wandpad → Uninstall**, or run
`%LOCALAPPDATA%\Programs\Wandpad\uninstall.exe`. Quit Wandpad first if the
uninstaller asks; Windows cannot delete a running executable. A silent
uninstall (`uninstall.exe /S`) stops the running Host itself and aborts with a
non-zero exit code if it still cannot replace the files.

The uninstaller removes:

- the HKCU Run value, the two per-user keys and the AppUserModelID registration,
- the Start Menu folder and, only when this installer created it, the desktop
  shortcut,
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
