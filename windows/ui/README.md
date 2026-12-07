# Windows Host window

The native Windows frontend for the Wandpad Host: a WinUI 3 (Windows App SDK)
desktop app that is published **unpackaged** and **self-contained**, so it needs
neither the .NET runtime nor the Windows App SDK installed and asks for no
administrator rights (ADR-0007).

This is the deliverable of ticket #24 and the skeleton ticket #27 builds the real
pages on. It currently shows a static, Status-shaped page and does not talk to
the Host core yet: no IPC, no product pages, no Rust dependency.

## Requirements

- .NET SDK 10.0.100 or later on Windows x64.
- NuGet access for `restore`/`publish` (the payload itself needs no network).
- No Visual Studio C++ workload, MSVC step, Windows SDK installer or MSIX
  project. The Windows SDK build tools arrive as NuGet packages.

Verified with:

| Component | Version |
| --- | --- |
| .NET SDK | 10.0.100 |
| Target framework | `net10.0-windows10.0.26100.0` |
| Minimum OS | Windows 10 1809 (`10.0.17763.0`) |
| Windows App SDK (WinUI) | 2.7.0 (`Microsoft.WindowsAppSDK.WinUI`) |
| Windows App SDK (runtime payload) | 2.7.0 (`Microsoft.WindowsAppSDK.Runtime`) |
| Windows SDK build tools | 10.0.26100.9457 |

The modular `Microsoft.WindowsAppSDK.WinUI` + `.Runtime` packages are used
instead of the `Microsoft.WindowsAppSDK` metapackage. The metapackage also pulls
the AI/ML/Search/Widgets components, which a Host window does not use; dropping
them keeps the payload smaller. **Keep the two package versions equal.**

## Build

```powershell
dotnet build windows/ui/Wandpad.HostWindow/Wandpad.HostWindow.csproj -warnaserror
```

## Publish

```powershell
pwsh -File windows/ui/scripts/publish.ps1
```

The script publishes to `windows/ui/artifacts/publish/win-x64` and then runs the
artifact test. To publish without the test:

```powershell
pwsh -File windows/ui/scripts/publish.ps1 -SkipVerify
```

Equivalent explicit command:

```powershell
dotnet publish windows/ui/Wandpad.HostWindow/Wandpad.HostWindow.csproj `
  -c Release -r win-x64 --self-contained true `
  -p:WindowsPackageType=None `
  -p:WindowsAppSDKSelfContained=true `
  -p:EnableMsixTooling=true `
  -p:PublishTrimmed=false `
  -p:PublishSingleFile=false `
  -p:PublishReadyToRun=true `
  -o windows/ui/artifacts/publish/win-x64
```

## Run

```powershell
pwsh -File windows/ui/scripts/run-published.ps1
```

Or start `windows/ui/artifacts/publish/win-x64/Wandpad.HostWindow.exe` directly.

## Publish settings that mattered

| Setting | Value | Why |
| --- | --- | --- |
| `WindowsPackageType` | `None` | Unpackaged app: no MSIX identity, no install step, no elevation. |
| `WindowsAppSDKSelfContained` | `true` | Copies the Windows App SDK runtime next to the exe. |
| `SelfContained` | `true` | Copies the .NET runtime next to the exe. |
| `RuntimeIdentifier` | `win-x64` | Windows x64 only, matching the Host build. |
| `EnableMsixTooling` | `true` | **Required for publish**, even though the app stays unpackaged: it generates and copies the app PRI and XBF files. Without it `dotnet publish` silently omits them and the published exe crashes at startup (`0xC000027B`). It does not add package identity or an `AppxManifest.xml`. |
| `PublishTrimmed` | `false` | WinUI/XAML is unsafe to trim (ADR-0007). |
| `PublishSingleFile` | `false` | The installer carries a folder; single-file extraction adds first-run cost. |
| `PublishReadyToRun` | `true` | Faster startup; costs about 2 MB. |
| `SatelliteResourceLanguages` | `en` | Only English ships (ADR-0007). Windows App SDK still copies its own locale folders; see the size note. |

The app manifest is `app.manifest`: `PerMonitorV2` DPI awareness (needed for
mixed-scaling monitors), Windows 10 compatibility ID, and
`requestedExecutionLevel=asInvoker` (no UAC prompt).

## Measured payload

- Windows 11 Enterprise LTSC 24H2, build 26100, x64.
- Release publish, settings above.
- **452 files, 226,504,801 bytes (216 MiB / 226.5 MB)**.

This is larger than the 100–150 MB estimate in ADR-0007 because the current
Windows App SDK carries its full runtime and Windows SDK projections
(`Microsoft.Windows.SDK.NET.dll` alone is about 56 MB). The Windows App SDK's
localised resource folders account for only a few MB. The NSIS installer
compresses this payload; measure the compressed installer when packaging lands.

## Tests

Automated (this machine, no VM):

```powershell
pwsh -File windows/ui/tests/Test-PublishedApp.ps1   # artifact/metadata
pwsh -File windows/ui/tests/Test-WindowLaunch.ps1    # launches published exe
```

`Test-PublishedApp.ps1` checks the source settings and the published folder:
self-contained .NET and Windows App SDK payload, app PRI present, runtimeconfig
using `includedFrameworks` (not a shared framework), no `AppxManifest.xml`,
`asInvoker`, `PerMonitorV2`.

`Test-WindowLaunch.ps1` launches the **published** exe and checks that the
process survives, the window titled `Wandpad` is visible, the window is
PerMonitorV2 DPI aware and not elevated. It sets `WANDPAD_HOSTWINDOW_PROBE` to a
temporary JSON file; the app writes its OS build, Mica support, chosen
`SystemBackdrop`, actual theme, accent colour, DPI and initial window size. That
probe is how the test proves it follows the system light/dark setting and uses
`MicaBackdrop` on Windows 11 without guessing from a screenshot.

The same test sets `WANDPAD_HOSTWINDOW_FORCE_NO_MICA=1` for a second launch to
exercise the Windows 10 fallback path on this Windows 11 machine: no system
backdrop, solid `ApplicationPageBackgroundThemeBrush` root.

Both probe variables are inert unless set and are a manual/CI verification aid;
ticket #27 can keep or remove them.

## What has been verified on this machine

- Clean build with `-warnaserror`: 0 warnings, 0 errors, no Visual Studio
  workload step.
- `dotnet publish -c Release` produces a runnable folder.
- Published exe opens a window with title `Wandpad`, no elevation prompt, and
  closes cleanly.
- Windows 11 26100: `MicaController.IsSupported() = true` and the window uses
  `Microsoft.UI.Xaml.Media.MicaBackdrop`.
- System dark theme followed at startup; changing Windows to light while the
  window was open switched the UI live. Accent colour observed as `#0078D4`
  (the system accent) on the accent bar, the accent button and the copied
  confirmation.
- Window is PerMonitorV2 DPI aware at runtime; initial size is DPI-scaled
  (980×720 DIPs) and rendered at 96 DPI / 100% on this monitor.
- Windows 10 fallback branch forced: no backdrop, solid system page colour.

## Still pending a clean-VM / manual check

No Windows 10 or clean Windows 11 VM is available in this environment. These
acceptance criteria are **not** verified and must be recorded on ticket #24 when
someone runs them:

- Running the published folder on a clean Windows 10 22H2 VM and a clean
  Windows 11 VM with neither .NET nor the Windows App SDK installed.
- Running with the network disabled and from a non-administrator account.
- Real Windows 10 22H2 Mica fallback (the code path is forced-tested above, but
  not on Windows 10 itself).
- 150% and 200% display scaling, and dragging between two monitors with
  different scaling. Only 100% on one monitor was observable here.
- Installer integration (per-user NSIS payload, first-run antivirus scan).

Use the probe on the VM to report the actual values:

```powershell
$env:WANDPAD_HOSTWINDOW_PROBE = "$env:TEMP\wandpad-probe.json"
.\Wandpad.HostWindow.exe
Get-Content "$env:TEMP\wandpad-probe.json"
```

## Notes for ticket #27

- Add the bridge, view models and pages next to `Views/`; bound pages should
  receive state from the core, not own it (ADR-0006).
- `MainWindow` is the shell: `TitleBar` + root `Frame`. A `NavigationView` with
  Status / Pair / Clients / Settings replaces the single-frame navigation.
- Keep `Background` unset on the page root, `Frame` and `NavigationView` so Mica
  shows through on Windows 11; use the layered card brushes for content.
- Keep `EnableMsixTooling=true` even though the app is unpackaged, or publish
  will omit XBF/PRI again.
- Keep `PublishTrimmed=false`; do not add Native AOT.
- The UI tests in #27 should not instantiate XAML; test the bridge and view
  models. The two scripts here cover the artifact and the real window.
