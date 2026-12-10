# Windows install and support notes

Wandpad ships on Windows 10 and 11 as a per-user NSIS installer. It does not
need administrator rights, a development toolchain, or a system-wide service:
the Host runs in the user's session and listens on the LAN. On Windows the Host
is one or two processes: the headless **Host core** (`wandpad.exe`) owns the
listener, the tray, the Pairings and the live Session, and the optional
**Host window** (`window\Wandpad.HostWindow.exe`, WinUI 3) projects core state
and asks the two consent questions. Both run as the same user. Closing the
window leaves the core, the tray and the Session running; Quit stops the core
(ADR-0006, ADR-0007).

## Verification status

Automated evidence covers the Rust core (`cargo fmt`, clippy and tests on Linux
and Windows), the WinUI window (`dotnet build -warnaserror` and the UI-free
view-model tests), the self-contained publish and the NSIS installer, including
a 7-Zip listing of the packaged artifact. Rust CI still needs no UI toolkit,
and the window tests instantiate no XAML.

Locally (Windows 11 26100, .NET SDK 10.0.100, NSIS 3.11), the #32 checks that
did run are: `makensis` builds the installer with both components, the archive
contains `wandpad.exe` and `window\Wandpad.HostWindow.exe`, and a silent
install / upgrade / uninstall into a temporary `/D` directory kept
`config.toml`, `pairings.toml` and the certificate unchanged, replaced the
window payload, removed a file from an older release, and failed with exit code
2 when a binary was locked. The window's own publish and launch probe checks
(backdrop, theme, accent, DPI, window title and invoker level) are recorded in
`windows/ui/README.md`; they ran on this Windows 11 machine, not on a clean VM.

These manual checks are **still pending** and are not evidence: a clean Windows
10 22H2 VM and a clean Windows 11 VM, a network-disabled first launch, a
non-administrator account, a real phone pairing and takeover over TLS, the real
Windows 10 Mica fallback, 150% and 200% scaling, two monitors with different
scaling, Narrator, and the first-run antivirus scan. Treat the install,
firewall and first-run steps below as expected behaviour to verify, not as test
results. A local `makensis` build on Linux is a packaging/toolchain smoke test
only; it is not Windows evidence. The checklist in
[the test plan](spec.md#manual-checklist-windows-host-window-and-installer)
names what to observe on each pending row.

## Release builds

`.github/workflows/release-windows.yml` builds on `v*` tags but does not create
a GitHub Release; that belongs to the unified release workflow. A tag must be
`vMAJOR.MINOR.PATCH` with an optional prerelease suffix (`v1.0.0-rc1` is fine),
and its version must equal the `wandpad` workspace version in `Cargo.toml`,
otherwise CI fails before building. `VIProductVersion` and `VIFileVersion` use
the numeric `MAJOR.MINOR.PATCH.0`, so prerelease tags still produce a valid
installer.

A tag build has no manual steps: it builds the Rust core (`cargo build
--release -p wandpad`), publishes the WinUI window self-contained
(`windows/ui/scripts/publish.ps1`), installs NSIS, runs `makensis` with
`/DSRCDIR` and `/DWINDOWDIR`, verifies the artifact
(`packaging/windows/Test-Packaging.ps1`) and uploads
`Wandpad-<version>-setup.exe` as a workflow artifact. Until the unified release
workflow attaches it to a GitHub Release, that workflow run's
`wandpad-windows-installer` artifact is where the installer is published. CI
runs the same jobs on every pull request.

## Build from source

The core is an ordinary Cargo workspace member and needs no .NET SDK, Windows
App SDK or Visual Studio. On a Windows machine with only
[rustup](https://rustup.rs) installed:

```powershell
cargo build --release -p wandpad
cargo test --workspace
cargo run -p wandpad -- --version
```

That produces `target\release\wandpad.exe` (or the debug build under
`target\debug\`) with the tray, the listener and the CLI. On Windows the core
opens no window of its own, so a source build is fully usable for CLI, tray and
protocol work; the Linux core is likewise headless and leaves the window to the
separate `wandpad-window` process.
`cargo test --workspace` must pass without the .NET SDK — the Rust jobs in CI
run that way.

The Host window is a separate .NET project outside the Cargo workspace. It
needs the .NET SDK 10 (and NuGet access for the first restore); versions and
package notes are in `windows/ui/README.md`. Build and test it with:

```powershell
dotnet build windows/ui/Wandpad.HostWindow/Wandpad.HostWindow.csproj -warnaserror
dotnet test windows/ui/Wandpad.HostWindow.Core.Tests/Wandpad.HostWindow.Core.Tests.csproj -warnaserror
```

To use that window with a source core, publish it and run the published
folder. `publish.ps1` checks the artifact; `run-published.ps1` starts the
window, which starts the sibling core itself when none is running:

```powershell
pwsh -File windows/ui/scripts/publish.ps1
pwsh -File windows/ui/scripts/run-published.ps1
```

The publish lands in `windows/ui/artifacts/publish/win-x64`. Copy it beside a
release `wandpad.exe` as a flat folder (a development layout) or leave it in
the installer's `window\` subfolder; both are resolved (see [Install](#install)
and [Host window checks](#host-window-winui-3-checks)). Building the installer
itself is the `makensis` sequence in
[Installer size and packaging checks](#installer-size-and-packaging-checks).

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
| Core (`wandpad.exe`) | `%LOCALAPPDATA%\Programs\Wandpad\wandpad.exe` |
| Window payload | `%LOCALAPPDATA%\Programs\Wandpad\window\` |
| Uninstaller | `%LOCALAPPDATA%\Programs\Wandpad\uninstall.exe` |
| Start Menu shortcut | `%APPDATA%\Microsoft\Windows\Start Menu\Programs\Wandpad\Wandpad.lnk` |
| Settings, Pairings, certificate | `%APPDATA%\Wandpad\` |
| Window size, position and maximized state | `%LOCALAPPDATA%\Wandpad\window-placement.json` |

The window is a self-contained WinUI 3 publish: its own `Wandpad.HostWindow.exe`,
the .NET runtime and the Windows App SDK all live in `window\`, so there is no
prerequisite and no download at install time. The NSIS script requests
`asInvoker` (`RequestExecutionLevel user`), so the install asks for no
elevation and adds no system-wide service.
`wandpad.exe` finds the window there (and still prefers a flat
`Wandpad.HostWindow.exe` beside the core, which is what a development publish
uses); a window started on its own walks up one directory to find the core. The
two executables are never mixed into the install root, so uninstall can remove
exactly the payload folder. These are construction facts checked by
`Test-Packaging.ps1`; the clean-VM, non-administrator and network-disabled runs
are still [manual checks](spec.md#manual-checklist-windows-host-window-and-installer).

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
Host reconciles the Run value from the config at the next start. An upgrade
replaces the whole `window\` payload, so no file from the previous release
survives; the config, saved Pairings and certificate are untouched.

A silent install or upgrade (`setup.exe /S`) has no one to answer the
running-Host prompt, so it stops `wandpad.exe` and `Wandpad.HostWindow.exe` with
`taskkill` before replacing them and exits with code 2 if either binary is still
locked. A silent uninstall (`uninstall.exe /S`) does the same for the two
processes and aborts with exit code 2 if a binary is locked. The quiet
uninstaller runs from a copy in `%TEMP%` by default, so the launch returns
before that work finishes; run `uninstall.exe /S _?=<install dir>` to observe
the uninstaller's own exit code (for example in a script).

## First run, Pairing and the firewall

A fresh install does not turn on "start minimized", so the first launch
(including **Start Wandpad now** on the finish page) shows the Host window. The
core starts the window from the installed `window\` payload; no extra step is
needed. Closing the window hides only the window: the core keeps listening and
the tray stays. Use the tray's **Open** item to show and focus it again (a tray
click opens the menu; it is not a hide/show toggle). A login launch uses
`--minimized` and therefore starts in the notification area with no window
process. Starting Wandpad again from the Start Menu also asks the running Host
to show its window.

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
Rust core. The installer carries the published folder; for development it can
also be run without installing anything:

```powershell
dotnet build windows/ui/Wandpad.HostWindow/Wandpad.HostWindow.csproj -warnaserror
dotnet test windows/ui/Wandpad.HostWindow.Core.Tests/Wandpad.HostWindow.Core.Tests.csproj -warnaserror
pwsh -File windows/ui/scripts/publish.ps1
pwsh -File windows/ui/scripts/run-published.ps1
```

The window connects to the running Host core over the per-user local channel.
When no core is running, the window starts the sibling `wandpad.exe` (or the
core one directory up in the installed layout) with `--minimized --from-window`
and retries the channel with bounded backoff; if that fails it names the
expected executable path and offers **Start Host** and **Close**. A release
install starts the window from the installed payload; `WANDPAD_CORE_EXE` and
`WANDPAD_WINDOW_EXE` are test-only overrides for pointing the halves at each
other during development.

Host window checks on a real desktop (tickets #27, #28, #29, #30, #31 and the
installer ticket #32):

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
- **Revoke** on the Clients page queues its confirmation in the same dialog
  lane as pairing and takeover consent. A consent arriving while it is open
  waits behind it instead of stacking a second modal in the same XamlRoot.
- Closing the window (or killing its process) leaves `wandpad.exe`, the tray
  and the phone Session alive. Reopening reconnects.
- The window reopens with the size, position and maximized state it had when
  it closed. It writes only `%LOCALAPPDATA%\Wandpad\window-placement.json`
  (physical pixels plus the DPI it was saved at); `config.toml` stays core-owned
  and is never written by the window. A placement from a monitor that is no
  longer connected, or a corrupt file, falls back to a window centred on the
  primary display instead of opening off-screen. On Windows 11 26100 this was
  verified with the published build and a temporary Host instance: a window
  moved and resized to 120,140 / 1111×777 reopened at exactly those bounds, a
  placement saved at 50000,50000 was clamped into a work area, and a corrupt
  file opened the centred default. Mixed-DPI two-monitor restore is still
  pending.

The list above is local evidence from this Windows 11 machine, not a clean-VM
result. Still pending: the same checks on Windows 10 22H2 (including the solid
Mica fallback), at 150% and 200% scaling, on two monitors with different
scaling, with Narrator and a keyboard-only pass, and with a real phone Session
in both consent flows. The full checklist, with what to observe on each row, is
[in the test plan](spec.md#manual-checklist-windows-host-window-and-installer).
`windows/ui/README.md` lists the probe variables and the automated artifact
checks.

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
- `window\` (the whole self-contained window payload), `wandpad.exe`,
  `wandpad.ico`, `set-aumid.ps1` and the uninstaller.

It asks whether to delete `%APPDATA%\Wandpad` as well. The default is **No**:
settings, saved Pairings and the Host certificate stay for a future reinstall.
The window's own `%LOCALAPPDATA%\Wandpad\window-placement.json` is a tiny
preference with no identity or secret and is left in place; delete that folder
by hand to remove it.
A silent uninstall (`uninstall.exe /S`) also keeps them. Choose **Yes** for a
complete wipe; the Host then generates a new identity and the phone must pair
again.

If the Host or its window is running, the uninstaller asks you to quit it;
silent mode stops both with `taskkill` and aborts with exit code 2 if a binary
is still locked. The quiet uninstaller copies itself to `%TEMP%` by default, so
a script that needs the result should call
`uninstall.exe /S _?=<install dir>` (see above).

## Installer size and packaging checks

Measured on Windows 11 26100, NSIS 3.11, Release publish after #32:

| Component | Size |
| --- | --- |
| Window publish (`window\`) | 455 files, **217.0 MB** uncompressed |
| Installer | **54.3 MB** compressed with solid LZMA |

The installer grows with the Windows App SDK and .NET payload; that is the
self-contained, unpackaged cost from ADR-0007, not a regression. CI prints the
payload and installer sizes on every run.

`packaging/windows/Test-Packaging.ps1` is the packaging gate. It checks the NSIS
script and `set-aumid.ps1` (per-user install, both executables and the window
payload, the core as shortcut target and AUMID owner, the exact Run value, both
processes stopped on install and uninstall, the locked-binary abort, uninstall
coverage and the Pairings question), checks that the publish folder is
self-contained, and, given `-InstallerPath`, lists the built installer with
7-Zip to prove both executables and `coreclr.dll` are inside:

```powershell
cargo build --release -p wandpad
pwsh -File windows/ui/scripts/publish.ps1
cd packaging/windows
makensis /DVERSION=0.1.0 /DVI_VERSION=0.1.0.0 wandpad.nsi
pwsh -File Test-Packaging.ps1 -InstallerPath .\Wandpad-0.1.0-setup.exe
```

CI (`ci.yml`, job `Windows installer`) and the tag workflow
(`release-windows.yml`) run the same sequence, so a packaging break fails a pull
request instead of a release.

## Known Windows limitations

- No code signing: SmartScreen warns on first run.
- No installer firewall rule: the standard Windows prompt must be accepted
  once (per-user installs cannot add an inbound rule without admin).
- Elevated windows need the Host started as administrator (UIPI); autostart
  is never elevated.
- No auto-update; download a newer installer and run it over the old version.
- The executable itself has no embedded icon; shortcuts use
  `packaging/windows/wandpad.ico`. This is cosmetic.
