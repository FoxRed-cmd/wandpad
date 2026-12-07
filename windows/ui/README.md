# Windows Host window

The native Windows frontend for the Wandpad Host: a WinUI 3 (Windows App SDK)
desktop app published **unpackaged** and **self-contained**, so it needs neither
the .NET runtime nor the Windows App SDK installed and asks for no administrator
rights (ADR-0007).

Ticket #27 made this a real window: it opens on a live Status page fed by the
Host core over the local channel, and the footer carries Disconnect, About and
Quit. The window is a projection: it keeps no authoritative state and writes no
config. Ticket #29 adds the Pair page and the modal Pairing consent dialog.

## Layout

| Path | What it is |
| --- | --- |
| `Wandpad.HostWindow/` | The WinUI 3 app: shell, pages, dialogs and the `.resw` string table. |
| `Wandpad.HostWindow.Core/` | UI-free class library: IPC models and parsers, named-pipe transport, bridge, state projection, view models and code-to-resource mapping. |
| `Wandpad.HostWindow.Core.Tests/` | xUnit tests for the core. They replay the shared fixtures in `protocol/ipc/fixtures/`, instantiate no XAML and need no WinUI runtime. |

The app references the core library; the core library references neither WinUI
nor the Windows App SDK. This is what lets CI run the view-model tests on a
Windows runner while the Rust jobs stay free of any UI toolkit.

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

## Test

```powershell
dotnet test windows/ui/Wandpad.HostWindow.Core.Tests/Wandpad.HostWindow.Core.Tests.csproj -warnaserror
```

The tests cover the bridge and view models, not rendering:

- every shared `protocol/ipc` fixture parses in its declared direction;
- a snapshot populates the Status projection (port, listener, fingerprint,
  Session, full-text state);
- a delta sequence - pending pairing, Session started, grant lost, autostart
  failure, Session ended - moves the view models;
- a stale delta is dropped after a snapshot, and a delta before the snapshot is
  ignored (a `config_error` can legally arrive there);
- an accepted `set_ack` replaces an optimistic settings edit;
- a closed pipe produces the "Host has stopped" state, and a missing pipe the
  "Host not running" state;
- `disconnect` and `quit` are written as protocol lines; Quit waits for the
  Host's reply and gives up cleanly when there is none;
- the Pair projection shows the offer's code, URI and manual address, counts
  down and stops at zero, and clears when the offer disappears;
- `pairing_start`, `pairing_cancel`, `pairing_approve` (with its id) and
  `pairing_deny` (with its reason) are written as protocol lines; a typed
  refusal is a result and does not end the connection;
- a denial keeps its stable reason code plus the sentence the phone received,
  and an unknown code falls back to the core's text;
- the QR geometry has a four-module quiet zone and stays inside its bounds;
- the dialog lane deduplicates, serialises About and Pairing consent, removes a
  request that disappeared, and already carries a Takeover request (#30).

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
The window connects to the running Host core; start `wandpad.exe` first (or let
a later ticket start it on demand).

## The local channel

The bridge mirrors the Rust core's rules exactly:

- Pipe name `wandpad-host-v1-<user>`, where `<user>` is `USERNAME` with ASCII
  letters and digits lowercased and everything else replaced by `_` (an empty
  name becomes `unknown`), or `WANDPAD_INSTANCE_NAME` when set for tests.
- UTF-8 JSON lines, `camelCase` fields, snake-case `kind` and enum names,
  `proto: 1`.
- Flow: `hello` -> `hello_ok` -> `subscribe` -> one `snapshot` -> deltas.
- Every `snapshot` replaces the whole projection. A delta whose `revision` is
  not newer than the applied snapshot is dropped; a replaced snapshot is a
  resync. A delta that arrives before the first snapshot is ignored, because
  the snapshot is the truth the window starts from.
- `disconnect` is sent immediately and has no confirmation. `quit` is sent,
  waited on for up to two seconds, then the window closes whether or not the
  reply arrived.
- `pairing_start`, `pairing_cancel`, `pairing_approve` and `pairing_deny` are
  commands; their reply is plain text and a refusal is a typed `error` with a
  stable code. An `error` that answers an outstanding command keeps the
  connection open; an unexpected one still ends it.
- A missing pipe is the "Host not running" state; a pipe that closes while the
  window is open is "Host has stopped"; either offers Close and leaves the
  window process running. Reconnecting and relaunching the core are #28.

## The QR code

The Pair page draws the `wandpad://pair?...` URI as one WinUI `Path` of closed
polygon outlines, inside a `Viewbox`. That is vector geometry at every scale:
there is no bitmap, no image file and no web view, so the code stays crisp when
the window is resized or the monitor scaling changes. The path comes from
`Net.Codecrete.QrCodeGenerator` (MIT, zero dependency, .NET Standard 2.0): the
core library exposes `QrCodeDrawing.Build`, which returns polygons in module
units with the standard four-module quiet zone, and only the view turns that
into a `PathGeometry`.

## Strings

Every user-visible string is in `Strings/en-US/Resources.resw` and is applied
with `x:Uid` in XAML or `ResourceText` in code; neither view code nor the core
library carries a visible sentence. The core exposes stable codes
(`text_restore_failed`, `pairing_not_waiting`, `pairing_offer_expired`,
`host_stopped`, ...); the view layer maps a code to a resource key
(`ResourceKeys` in the core library) and falls back to the core's English
`message` for an unknown code. A `Notice` may carry parameters; the view
formats the resource with them in order. Only English ships in this cycle
(ADR-0007), but the plumbing is data, not code.

## Publish settings that mattered

| Setting | Value | Why |
| --- | --- | --- |
| `WindowsPackageType` | `None` | Unpackaged app: no MSIX identity, no install step, no elevation. |
| `WindowsAppSDKSelfContained` | `true` | Copies the Windows App SDK runtime next to the exe. |
| `SelfContained` | `true` | Copies the .NET runtime next to the exe. |
| `RuntimeIdentifier` | `win-x64` | Windows x64 only, matching the Host build. |
| `EnableMsixTooling` | `true` | **Required for publish**, even though the app stays unpackaged: it generates and copies the app PRI and XBF files. Without it `dotnet publish` silently omits them and the published exe crashes at startup (`0xC000027B`). It does not add package identity or an `AppxManifest.xml`. Do not replace it with an explicit `PRIResource` item: the SDK already includes `Strings\**\*.resw` by default and a duplicate fails the build. |
| `PublishTrimmed` | `false` | WinUI/XAML is unsafe to trim (ADR-0007). |
| `PublishSingleFile` | `false` | The installer carries a folder; single-file extraction adds first-run cost. |
| `PublishReadyToRun` | `true` | Faster startup; costs about 2 MB. |
| `SatelliteResourceLanguages` | `en` | Only English ships (ADR-0007). Windows App SDK still copies its own locale folders; see the size note. |

The app manifest is `app.manifest`: `PerMonitorV2` DPI awareness (needed for
mixed-scaling monitors), Windows 10 compatibility ID, and
`requestedExecutionLevel=asInvoker` (no UAC prompt).

## Measured payload

- Windows 11 Enterprise LTSC 24H2, build 26100, x64.
- Release publish with the settings above, after #27.
- **454 files, 216.4 MB** (the core DLL and the app PRI add about 2.5 MB of
  resources; the size moves slightly with the Windows App SDK payload).
- The NSIS installer compresses this payload; measure the compressed installer
  when packaging lands.

The original #24 measurement was 452 files and 216 MiB; the difference is the
core assembly and the compiled string table, not a new runtime.

## Automated checks on this machine

```powershell
pwsh -File windows/ui/tests/Test-PublishedApp.ps1   # artifact/metadata
pwsh -File windows/ui/tests/Test-WindowLaunch.ps1    # launches the published exe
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

Both probe variables are inert unless set. `WANDPAD_HOSTWINDOW_CRASHLOG` is the
same kind of aid: it names a file that receives the exception text of an
unhandled XAML error, which would otherwise only be a silent `0xC000027B` exit.

## End-to-end smoke verified for #27

On Windows 11 26100 with an isolated real core (`--input fake --port 0`, a
temporary `APPDATA` and `WANDPAD_INSTANCE_NAME`, so no real Host was touched):

- The published window opened on Status and showed the live ephemeral port and
  the Host fingerprint; the fingerprint matched `wandpad status` exactly.
- The fingerprint was selectable and the Copy button put exactly that value on
  the clipboard.
- About opened a `ContentDialog` with the window version, the Host version and
  Close; every page switched through the `NavigationView`.
- A scripted pipe Host proved live deltas with no user action (a Session ended
  and full text was lost while the window stayed open), that Disconnect wrote
  `{"proto":1,"kind":"disconnect"}` immediately, and that Quit wrote
  `{"proto":1,"kind":"quit"}` and closed the window after the reply.
- Closing the window left the core process and its pipe alive; killing the
  window process externally did too; reopening reconnected and showed current
  state.
- Quit on a real core stopped the core and closed the window (`wandpad status`
  then reported `not running`).
- Stopping the core under an open window produced "Host has stopped" with a
  Close window action; a window started with no core produced "Host not
  running".

Not verified here: a clean Windows 10 VM, offline/non-administrator install,
150%/200% scaling, two monitors, Narrator, and a phone Session driven from a
real Client. See the pending list below.

## End-to-end smoke verified for #29

On the same Windows 11 26100 machine, with the published window against an
isolated real core (`--input fake --port 0`, a temporary `APPDATA` and
`WANDPAD_INSTANCE_NAME`):

- The Pair page opened from `NavigationView` and showed Create 6-digit code.
- Create 6-digit code made the core emit an offer; the page showed the 300 px
  vector QR, the six-digit code and the live countdown, and the manual address
  matched the core's snapshot.
- New code replaced the offer (a different code in a fresh snapshot).
- Cancel ended the offer in the core; the page returned to the empty state.
- The QR is drawn from the URI the core sends; no image file is written.

Not verified: scanning the QR with a real phone, the consent dialog end to end
with a real phone request, and Allow/Deny against a real phone. Those need a
phone and are on the pending list.

## Still pending a clean-VM / manual check

No Windows 10 or clean Windows 11 VM is available in this environment. These
acceptance criteria are **not** verified and must be recorded on the relevant
ticket when someone runs them:

- Running the published folder on a clean Windows 10 22H2 VM and a clean
  Windows 11 VM with neither .NET nor the Windows App SDK installed.
- Running with the network disabled and from a non-administrator account.
- Real Windows 10 22H2 Mica fallback (the code path is forced-tested above, but
  not on Windows 10 itself).
- 150% and 200% display scaling, and dragging between two monitors with
  different scaling. Only 100% on one monitor was observable here.
- Installer integration (per-user NSIS payload, first-run antivirus scan).
- Narrator reading the Status page, and a keyboard-only pass with Tab/Enter.
- A phone Session ending and a Takeover request arriving while the window is
  closed (needs the consent tickets).

Use the probe on the VM to report the actual values:

```powershell
$env:WANDPAD_HOSTWINDOW_PROBE = "$env:TEMP\wandpad-probe.json"
.\Wandpad.HostWindow.exe
Get-Content "$env:TEMP\wandpad-probe.json"
```

## What later tickets inherit

- **#28** owns starting the core when the window finds none, relaunching it
  after it stops, and the reconnect/backoff loop. The bridge already reports
  `host_not_running`, `host_stopped` and a refused handshake as displayable
  states, and `Quit` already waits briefly for the reply.
- **#29** added the Pair page and Pairing consent. `PairingViewModel` exposes
  the offer, code, countdown and decision notices; `DialogCoordinator` maps a
  `pairingPending` state to one dialog in the shell's queue.
- **#30** adds Takeover to the same lane. `DialogKind.TakeoverConsent`, the
  `DialogRequest.Takeover` payload and the queue already exist; add the mapping
  beside `DialogCoordinator.SyncPairing` and a dialog branch in `MainWindow`.
  The takeover deadline and consent semantics stay entirely in the core.
- **#31** adds the Restore/Grant action to the full-text `InfoBar`. The
  snapshot has `canRestore`, but the contract still has no command, so #27
  deliberately renders the explanation with no button instead of a dead one.
- **#31 / #32** add the Settings and Clients pages. `SettingsViewModel` already
  demonstrates the optimistic edit replaced by the core's `set_ack` echo; the
  snapshot already carries Pairings and config.
