# Windows Host window

The native Windows frontend for the Wandpad Host: a WinUI 3 (Windows App SDK)
desktop app published **unpackaged** and **self-contained**, so it needs neither
the .NET runtime nor the Windows App SDK installed and asks for no administrator
rights (ADR-0007).

Ticket #27 made this a real window: it opens on a live Status page fed by the
Host core over the local channel, and the footer carries Disconnect, About and
Quit. The window is a projection: it keeps no authoritative state and writes no
config. Ticket #28 made the core the owner of the window's lifetime: the tray,
a second launch and `wandpad pair` start or focus the window, and a window
opened on its own starts the core. Ticket #29 adds the Pair page and the modal
Pairing consent dialog. Ticket #30 adds takeover consent - raised without
stealing focus when the window is closed - and the Clients page with confirmed
revoke. Ticket #32 makes the per-user NSIS installer carry this publish and
makes the release workflow produce it from a tag.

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
- every delta of one refresh batch (they share one revision) is applied, not
  just the first, through both the state and the bridge;
- a stale delta is dropped after a snapshot, and a delta before the snapshot is
  ignored (a `config_error` can legally arrive there);
- an accepted `set_ack` replaces an optimistic settings edit; `config_error`
  and `invalid_value` show their reason and a rejected value reverts;
- autostart applying then failed reverts the switch and keeps the reason;
- a changed port is restart-required while the live port stays visible, and a
  `--port` run is marked as not written to config;
- a slider drag sends one set when it settles, never one per frame;
- the full-text action exists only when the snapshot says `canRestore`;
- a closed pipe produces the "Host has stopped" state; a missing pipe makes
  the startup machine launch the sibling core and retry with bounded backoff;
- a core that cannot start produces a failure naming the expected executable
  path, a core that exits during startup produces the same, and cancelling the
  retry loop leaves the last truthful state;
- `CoreExecutable.Resolve` finds `wandpad.exe` beside the window or one
  directory up in the installed `window\` layout, prefers a flat sibling, and
  honours `WANDPAD_CORE_EXE`; `--page` defaults to status and understands
  `pair`, `clients` and `settings`;
- `window_show` and `window_navigate` reach the window command sink without
  being mistaken for state, and `window_visible` is written as a protocol line;
- `disconnect`, `set`, `text_open` and `quit` are written as protocol lines;
  Quit waits for the Host's reply and gives up cleanly when there is none;
- the Pair projection shows the offer's code, URI and manual address, counts
  down and stops at zero, and clears when the offer disappears;
- `pairing_start`, `pairing_cancel`, `pairing_approve` (with its id) and
  `pairing_deny` (with its reason) are written as protocol lines; a typed
  refusal is a result and does not end the connection;
- a denial keeps its stable reason code plus the sentence the phone received,
  and an unknown code falls back to the core's text;
- the QR geometry has a four-module quiet zone and stays inside its bounds;
- the dialog lane deduplicates, serialises About, Pairing consent, Takeover
  consent and the Clients Revoke confirmation, removes a request that
  disappeared, and never stacks a takeover behind another dialog;
- a revoke confirmation already queued keeps a pairing consent that arrives
  behind it waiting in the same lane, neither lost nor stacked, and a revoke
  for a Pairing that vanished from core state is dropped;
- a pending takeover is queued from core state regardless of the page, and its
  Allow/Deny commands carry the request id;
- the Clients projection follows `pairings` from the snapshot and
  `pairings_changed`, with capabilities and live connected state, and lists
  every saved Pairing;
- Revoke sends nothing until the confirmation is accepted, then writes
  `pairing_revoke` with the id; a typed `pairing_not_found` is shown and the
  Pairing stays listed;
- a `window_show` with `focus: false` reaches the window unfocused, and a
  no-focus launch carries `--no-focus`; the core starts a closed window with
  that flag.

The startup tests use a scripted transport, a fake core launcher and a fake
clock, so they never wait on a real pipe or a real process.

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
It connects to the running Host core; when none is running it starts the
sibling `wandpad.exe` (with `--minimized --from-window`, so the core does not
also open a window) and retries the channel for up to ten seconds. On failure
the Status page names the executable path it expected and offers Start Host and
Close.
Set `WANDPAD_CORE_EXE` to point a development window at a core elsewhere.

## Installer and release (#32)

The per-user NSIS installer carries both halves. It installs:

```
%LOCALAPPDATA%\Programs\Wandpad\
  wandpad.exe
  wandpad.ico
  set-aumid.ps1
  uninstall.exe
  window\                     <- this publish folder, self-contained
    Wandpad.HostWindow.exe
    ...
```

The window lives in `window\` so the installer owns exactly one folder it can
replace on upgrade and remove on uninstall. `host/src/window.rs` prefers a flat
`Wandpad.HostWindow.exe` beside the core (a development publish) and otherwise
uses `window\Wandpad.HostWindow.exe`; `CoreExecutable.Resolve` in this library
checks its own directory and then the parent install directory for
`wandpad.exe`. Both layouts work; only the installed one uses the subfolder.

Everything that gives Wandpad its identity stays on the core:

- the Start Menu shortcut points at `wandpad.exe` and carries
  `System.AppUserModel.ID = dev.wandpad.Host`;
- `HKCU\...\Run\Wandpad` is exactly `"<install dir>\wandpad.exe" --minimized`,
  so login starts the core and tray with no window process;
- toasts and the tray keep working while the window is closed or crashed.

An upgrade removes the old `window\` folder before copying the new publish, so
no stale DLL survives; `config.toml`, `pairings.toml` and the certificate are
never touched. Silent install and upgrade stop both processes with `taskkill`
and exit 2 if a binary stays locked.

Build the installer locally (NSIS 3.11; the publish above must exist):

```powershell
cargo build --release -p wandpad
pwsh -File windows/ui/scripts/publish.ps1
cd packaging/windows
makensis /DVERSION=0.1.0 /DVI_VERSION=0.1.0.0 wandpad.nsi
pwsh -File Test-Packaging.ps1 -InstallerPath .\Wandpad-0.1.0-setup.exe
```

`Test-Packaging.ps1` checks the script, the payload and the built archive
(both executables, `coreclr.dll`, the AUMID helper, the window subfolder) and
prints both sizes. CI runs it in a dedicated `Windows installer` job; the tag
workflow publishes the window, builds the installer, verifies it and uploads
`Wandpad-<version>-setup.exe` with no manual step. Rust CI still has no UI
toolkit.

Verified locally on Windows 11 26100: makensis builds the installer (54.3 MB
from a 217.0 MB payload), the archive contains both executables and the .NET
runtime, and an isolated silent install / upgrade / uninstall kept config,
Pairings and certificate, replaced the payload, removed an older file and
failed with exit 2 on a locked binary. Still pending a clean-VM / offline check:
Windows 10 22H2, a non-administrator account, network disabled for the first
launch, and the first-run antivirus scan. Uninstalling a locked binary: the
quiet `uninstall.exe /S` launcher returns before the copied uninstaller runs,
so use `uninstall.exe /S _?=<install dir>` to observe its exit code.

## The local channel

The bridge mirrors the Rust core's rules exactly:

- Pipe name `wandpad-host-v1-<user>`, where `<user>` is `USERNAME` with ASCII
  letters and digits lowercased and everything else replaced by `_` (an empty
  name becomes `unknown`), or `WANDPAD_INSTANCE_NAME` when set for tests.
- UTF-8 JSON lines, `camelCase` fields, snake-case `kind` and enum names,
  `proto: 1`.
- Flow: `hello` -> `hello_ok` -> `subscribe` -> one `snapshot` -> deltas.
- Every `snapshot` replaces the whole projection; a replaced snapshot is a
  resync. One core refresh stamps every delta it sends - the decision, the
  changed Pairings, the Session, the cleared offer - with the same `revision`,
  so the window applies the whole batch: only a delta strictly older than the
  applied revision is dropped (the core itself already floors deltas at the
  snapshot's revision). A delta that arrives before the first snapshot is
  ignored, because the snapshot is the truth the window starts from.
- `disconnect` is sent immediately and has no confirmation. `quit` is sent,
  waited on for up to two seconds, then the window closes whether or not the
  reply arrived.
- `pairing_start`, `pairing_cancel`, `pairing_approve` and `pairing_deny` are
  commands; their reply is plain text and a refusal is a typed `error` with a
  stable code. An `error` that answers an outstanding command keeps the
  connection open; an unexpected connection-level one still ends it.
- A missing pipe is not shown as a dead end: the window starts the core and
  retries. A pipe that closes while the window is open is "Host has stopped";
  it offers Start Host and Close and hides every stale value. A core that
  cannot be started shows "Could not start the Host" with the expected path.
- Window commands are `window_show` (`focus`) and `window_navigate` (`page`);
  the window reports `window_visible` so the core's notification and takeover
  decisions are truthful. `window_show` with `focus: false` is the #30 seam for
  raising the window without stealing focus.
- The window saves its physical bounds, the DPI it was saved at and its
  maximized state to `%LOCALAPPDATA%\Wandpad\window-placement.json` after a
  move/resize settles and on close, then restores them on the next launch. The
  UI-free `WindowPlacementPolicy` picks a display that still exists, scales the
  size when the target DPI differs, and clamps the window fully into the work
  area; a corrupt file or impossible geometry falls back to a centred default.
  This is a window preference only: the window never writes the core's
  `config.toml`.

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
- Release publish with the settings above, after #32.
- **455 files, 217.0 MB** (the core DLL and the app PRI add about 2.5 MB of
  resources; the size moves slightly with the Windows App SDK payload).
- The per-user NSIS installer compresses this payload to **54.3 MB**
  (`Wandpad-0.1.0-setup.exe`, NSIS 3.11, `SetCompressor /SOLID lzma`).
- Diagnostic `.pdb` files are part of the publish and therefore of the
  installer; they cost a few MB compressed and make a crash report usable.

The original #24 measurement was 452 files and 216 MiB; the difference is the
core assembly and the compiled string table, not a new runtime. The installer
size is recorded per release by `Test-Packaging.ps1` in CI.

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
`SystemBackdrop`, actual theme, accent colour, DPI, initial window position and
size. That probe is how the test proves it follows the system light/dark setting
and uses `MicaBackdrop` on Windows 11 without guessing from a screenshot, and it
makes a two-launch placement check observable.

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
- Create 6-digit code made the core emit an offer; the page showed the six-digit
  code and live countdown (read through UI Automation) and built the vector QR
  from the core's URI; the manual address and port matched the snapshot,
  including the real port behind `--port 0`.
- New code replaced the offer (a different code in a fresh snapshot).
- Cancel ended the offer in the core; the page returned to the empty state.
- No image file is written; the QR is a vector `Path` from the core's URI.
- With a scripted pipe Host, a `pairing_pending_changed` delta raised one modal
  `ContentDialog` while the Settings page was open. It named "Phone B" and its
  address; Allow wrote `{"kind":"pairing_approve","id":"request-1"}`. A second
  pending request (Phone C) raised a second dialog only after the first closed;
  Deny wrote `{"kind":"pairing_deny","id":"request-2","reason":"denied_by_user"}`.

Not verified: scanning the QR with a real phone, and Allow/Deny against a real
phone request over TLS. Those need a phone and are on the pending list.

## Takeover consent and the Clients page (#30)

The takeover route is split the same way as pairing: the core raises the
window and owns every deadline, the window only shows the dialog and sends
the typed command.

- A pending takeover in core state becomes one queued `ContentDialog` above
  whichever page is open. It names the requester and the client whose Session
  would be replaced. Allow writes `takeover_allow` with its id; Deny writes
  `takeover_deny`. A refusal is shown in the shell's `InfoBar`, not as a
  dropped connection.
- A request arriving behind another dialog waits in the same lane; it is
  neither stacked over it nor lost. A request that clears while its dialog is
  open (expired, answered elsewhere) closes the dialog and sends no Deny.
- The core raises the window with `window_show{focus:false}` when a window is
  connected, and starts a new window with `--no-focus` when none is. A window
  that reported `window_visible` shows the dialog without a toast; a closed,
  hidden or minimized one also gets the existing takeover toast.
- The Clients page lists every saved Pairing with its capabilities and live
  connected state from the snapshot and `pairings_changed`. Revoke opens a
  confirmation that says the phone must pair again; only then does it send
  `pairing_revoke`, and the core removes the Pairing and closes its live
  Session. Disconnect in the footer remains immediate and unconfirmed.

Verified on this machine with the debug window against a scripted pipe Host
(no real core and no real phone):

- With a snapshot carrying a takeover request, the modal dialog opened above
  the Status page and named Phone B and Phone A. Invoking **Allow takeover**
  wrote exactly `{"proto":1,"kind":"takeover_allow","id":"takeover-1"}`.
- With both a pairing request and a takeover request in the snapshot, the
  Pairing dialog opened first and the takeover stayed queued behind it as one
  request, never stacked.
- On the Clients page, **Revoke** asked for confirmation and sent nothing; the
  confirmation dialog then wrote exactly
  `{"proto":1,"kind":"pairing_revoke","id":"pair-1"}`.
- A window launched with `--page status --no-focus` appeared while the
  previously foreground application kept focus (the new window was not the
  foreground window).

Not verified: a real second phone performing a takeover over TLS, and the
core-launched no-focus path against a real core (it is covered by the Rust
fake-launcher tests and by the `--no-focus` window check above). A real phone
is needed for the wire half and is on the pending list.

## Settings, autostart and the full-text action (#31)

The Settings page is a projection of the core's config, not a local copy:

- Port, pointer sensitivity, Host layout, autostart and start-minimized are
  editable. Each edit is one `set` line; the value on screen is the core's
  `set_ack`/`config_changed` echo. The page writes no file.
- The port number is committed on focus loss or Enter. The sensitivity slider
  is drafted on every drag frame and sends exactly one `set` when the pointer,
  key or focus settles; the core's own 250 ms debounce still owns the file.
- The live listener port is shown next to the editable saved port. A saved
  change is labelled as requiring a restart, and a `--port` run is marked as
  applying to this run only and not written to config.
- Autostart is disabled while `applying`, shows a progress ring, and is applied
  by the core in the background. On failure the core reverts the saved value
  and the switch, and the window shows the core's reason in an `InfoBar`.
- `config_error`, `invalid_value` and `unknown_field` are surfaced; a config
  write failure keeps the new value visible because it still applies this run.
- The Status page's full-text `InfoBar` carries one Restore action. It appears
  only when the snapshot says `canRestore`; clicking it sends `text_open`, and
  the core opens the portal dialog. A limitation notice renders its resource
  by code, substitutes parameters, and falls back to the core's English text.

Verified on this machine against a scripted pipe Host (no real core, so the
real login entry was never touched): the page showed the saved port 18000,
live port 17321, restart-required text and the `--port 19000` marker; the
sensitivity slider showed the core's 1.5, not the XAML minimum; toggling
autostart showed applying and then reverted with "Could not change autostart:
access denied"; Status showed the Restore action only with `canRestore` true.
A unit test pins the slider's one-set-on-settle behaviour and every state
above; the live window is only the smoke check.

## Lifecycle end-to-end smoke verified for #28

On Windows 11 26100 with the debug core and window, a temporary `APPDATA` and a
unique `WANDPAD_INSTANCE_NAME`, so no real Host was touched:

- `wandpad --minimized --input fake --port 0` started the core and no window
  process existed.
- `wandpad pair` against that core answered `opening the Pair page` and started
  one window whose command line was exactly
  `Wandpad.HostWindow.exe --page pair`.
- A normal second launch of the core started one window and printed
  `already running; showing the window`; a third launch reused that window
  instead of starting another.
- Starting the window alone with `WANDPAD_CORE_EXE` pointing at the sibling
  core started the core; `wandpad status` then reported it running. The core
  and window were killed after each check.

The C# startup failure and bounded-retry paths are covered by the automated
tests rather than a manual screenshot; the window's own visible state continues
to be checked by `Test-WindowLaunch.ps1`.

## Still pending a clean-VM / manual check

No Windows 10 or clean Windows 11 VM is available in this environment. These
acceptance criteria are **not** verified and must be recorded on the relevant
ticket when someone runs them. The maintained checklist, including install,
lifecycle, scaling and consent rows and what to observe on each, is
[docs/spec.md §12](../../docs/spec.md#manual-checklist-windows-host-window-and-installer).

- Running the published folder on a clean Windows 10 22H2 VM and a clean
  Windows 11 VM with neither .NET nor the Windows App SDK installed.
- Running with the network disabled and from a non-administrator account.
- Real Windows 10 22H2 Mica fallback (the code path is forced-tested above, but
  not on Windows 10 itself).
- 150% and 200% display scaling, and dragging between two monitors with
  different scaling. Only 100% on one monitor was observable here.
- Installer integration on a clean VM (per-user NSIS payload, silent upgrade,
  first-run antivirus scan). The layout, silent paths and artifact are checked
  locally and in CI; the clean-OS run is pending.
- Narrator reading the Status page, and a keyboard-only pass with Tab/Enter.
- A real second phone performing a takeover over TLS; the scripted-pipe and
  no-focus UI paths are covered above.

Use the probe on the VM to report the actual values:

```powershell
$env:WANDPAD_HOSTWINDOW_PROBE = "$env:TEMP\wandpad-probe.json"
.\Wandpad.HostWindow.exe
Get-Content "$env:TEMP\wandpad-probe.json"
```

## What later tickets inherit

- **#30** is done: takeover uses `window_show` with `focus: false` (and
  `--no-focus` for a started window); the shell's dialog lane carries
  `DialogKind.TakeoverConsent`; the Clients page lists Pairings and revokes
  through a confirmation. The core keeps the 30-second deadline, the
  one-request rule and the rate limit.
- **#32** is done: the per-user NSIS installer carries the self-contained
  window in `window\`, the release workflow publishes it from a tag, CI
  verifies the packaged artifact, and Revoke shares the dialog lane. Later
  packaging work inherits `packaging/windows/Test-Packaging.ps1` as the gate.
- **#33** is done: `docs/windows.md` describes the two-process Host, the
  installed layout and the measured size; `docs/spec.md` §9–§12 and
  ADR-0006/ADR-0007 carry the same facts; the manual checklist lives in the
  test plan (`docs/spec.md` §12) and `docs/release-notes/windows.md` is the
  Windows release note.
