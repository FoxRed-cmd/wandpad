# Wandpad — v1 design

Status: shared understanding reached in the grilling session; awaiting confirmation.
Vocabulary: `GLOSSARY.md`. Decisions: `docs/adr/`.

## 1. Product and scope

Wandpad turns an Android phone into a wireless **Pad**, keyboard and media remote for a computer on the local network. One **Client** connects to one **Host** at a time; many **Pairings** can be saved on both sides.

Audience: open-source project for enthusiasts, published on GitHub. No stores in v1.

Primary scenario: the couch. Media control, cursor, scroll, typing a title into a search box, a few desktop shortcuts. Explicit non-goals for v1: gaming latency, drawing tablets, multi-monitor absolute positioning, screen sharing, file transfer, clipboard sync, iOS/web client, input at the login greeter, a Host on a machine with no desktop session at all.

## 2. Stack

| Layer | Choice |
| --- | --- |
| Host core | Rust, tokio, axum WebSocket, rustls, rcgen, wl-clipboard-rs / wl-clipboard, ashpd (portal fallback), tray where available |
| Host window | Windows: C#/.NET + WinUI 3 (Windows App SDK), published self-contained; Linux: Rust + GTK4/libadwaita (gtk4-rs, libadwaita-rs) against the GTK 4.6 / libadwaita 1.1 baseline, as a separate `wandpad-window` process (ADR-0006, ADR-0008) |
| Client | Kotlin 2.x, Jetpack Compose + Material 3, minSdk 26, targetSdk 36 |
| Transport | TLS 1.3 WebSocket, JSON text frames; UDP deferred. Host core ↔ Host window and CLI: one user-scoped local channel, JSON lines (ADR-0006) |
| Discovery | QR from the Host window, manual IP, saved Hosts; mDNS deferred |
| Client deps | OkHttp, kotlinx.serialization, DataStore, Android Keystore, CameraX + ZXing (no Play Services) |
| License | MIT; no GPL/AGPL code, ideas only |

## 3. Architecture

Host is two things. The **Host core** is a headless user-session process: the WebSocket listener, Pairings, Sessions, the Input backend, the full-text grant, config, the tray, notifications, autostart and the single-instance lock. The **Host window** is an optional process that projects core state and relays consent; it never owns state. Both run as the same OS user, and the core runs with no window at all (ADR-0006). Closing the window exits the window process, not the Host; quitting stops the core.

```
Android Client                  Host core (Rust, no UI)             Host window
┌───────────────┐ TLS 1.3 + WS ┌──────────────────────────┐ local   ┌────────────────┐
│ Compose UI    │◄────────────►│ net (axum/rustls)        │ channel │ WinUI 3 (C#),  │
│ Pad │ Keyboard│ JSON Commands│ pairing + capabilities   │◄───────►│ Windows        │
│ Hosts         │              │ session / takeover       │ JSON    │ GTK4 (Rust),   │
│ Bound Session │              │ input backend            │ lines   │ Linux          │
└───────────────┘              │ config │ tray │ toasts  │         └────────────────┘
                               └──────────────────────────┘
```

The channel is one per user: a named pipe on Windows, a unix socket on Linux. It carries the window and the CLI alike, so one ACL covers everything that may read state or ask for consent. On connect the window gets a full snapshot and then deltas; settings are field-level `set` commands; the core is the only writer. If the window finds no core it starts `wandpad` (`wandpad.exe` on Windows) with `--minimized --from-window` (so a racing second core does not ask for another window) and explains itself when that fails.

The Windows installer keeps the core at the install root and the self-contained window publish in `window\`. Resolution works both ways without configuration: the core looks for a flat `Wandpad.HostWindow.exe` beside itself first (a development publish) and then for `window\Wandpad.HostWindow.exe` (the installed layout); the window looks for `wandpad.exe` beside itself and then one directory up. Linux packages and the tarball install both binaries side by side as `/usr/bin/wandpad` and `/usr/bin/wandpad-window`, so the core finds the sibling window and a window started on its own finds the sibling core. A live window reports `window_visible`, and the core starts a window that is not running with `--page status|pair|clients|settings` and, for a takeover raise, `--no-focus`. Closing the window exits only that process; the tray's Open, a second launch and `wandpad pair` reuse a connected window or start one.

Host modules: `net`, `pairing`, `proto`, `input` (trait + `windows`, `x11`, `uinput`, `fake`), `text` (Wayland clipboard, xkb fallback, portal fallback), `ipc` (the local channel and its dispatch), `config`, `cli`, and `window` (the launcher that starts or wakes the Host window); `windows/ui` is the C# WinUI frontend, and `linux/window` is the GTK4/libadwaita frontend (a GTK-free `wandpad-window-core` library plus the GTK `wandpad-window` binary). The `fake` backend is for tests and for running the Host without injection.

## 4. Identity, pairing, security

- The Host generates a self-signed ECDSA P-256 certificate on first run; the SHA-256 fingerprint is its identity.
- The Client pins the fingerprint from the QR at pairing time and refuses a different certificate later ("host identity changed").
- Pairing flow: Host window → **Pair** → QR (`wandpad://pair?...` with IP, port, fingerprint, one-time token, name) + 6-digit code, valid 120 s. Client scans, connects over TLS, verifies the fingerprint, sends `pair{token,name}`. Host window shows the client name and asks Allow/Deny. On Allow the Host issues a random 32-byte pairing secret; both sides store it (Host `pairings.toml` 0600, Client Android Keystore-wrapped). The advertised IP is the IPv4 source of the default route. On Linux it is checked against the interface table, so loopback, link-local and virtual interfaces (VPN, Docker, libvirt, WireGuard, …) are skipped; Windows uses the default-route source. It is resolved again when an offer starts and by `wandpad status`, so a login autostart that beats the network does not keep `127.0.0.1`. `--advertise <address>` or `advertise = "…"` in `config.toml` pins an explicit address.
- Reconnect: Host sends a nonce, Client answers `HMAC-SHA256(secret, nonce)`; TLS already authenticates the Host. Failed auth is rate-limited. A 6-digit code/token accepts at most five wrong attempts per offer; the fifth expires the offer, and a new offer resets the budget, so the 20-bit code is not brute-forceable and there is no permanent lockout.
- Manual pairing (no camera): same flow with IP + 6-digit code, but the Client cannot verify the fingerprint before first connect — TOFU: it shows the captured fingerprint for the user to compare with the Host window, then Host-side approval, and the pin is saved only after `pair_result{ok}`. Documented as lower assurance.
- Capabilities per Pairing: mouse, keyboard, media. The Host enforces them and closes the Session on violation. Clipboard is a future Capability.
- One Session per Host. A second paired Client gets `busy`; takeover requires confirmation in the Host window; the evicted Client is told why.
- Kill switch: window button, tray item, `wandpad disconnect`. No global hotkey on Wayland; Windows/X11 only.
- Full text on Wayland is pasted through the system clipboard: the Host writes the whole string to both the regular clipboard and the primary selection, presses Shift+Insert through the virtual keyboard, and restores both previous selections best effort. Terminals paste the primary selection on Shift+Insert and browsers the regular clipboard, so both are filled. GNOME and KDE fill both through the X11 (XWayland) bridge, which needs no keyboard focus, and fall back to the regular `wl-copy`/`wl-paste` tools when XWayland is not running (no portal **Grant**); wlroots uses data-control. The dedicated Insert key is the same in every XKB layout, so this works under a Russian layout as well. `text_full` is true while the selected clipboard route is usable (outside the lock screen and until the route is lost). The RemoteDesktop portal keysym path remains a fallback only when `wl-clipboard` is absent; it can only type keysyms that exist in the current layout.
- Input works at the lock screen while the user session is alive, not at the greeter. The clipboard is suspended there, so lock-screen text falls back to layout keycodes.
- No local web UI and no HTTP settings server. Host config is TOML in `$XDG_CONFIG_HOME/wandpad/` or `%APPDATA%\Wandpad\`; certificate and key live beside it with 0600 permissions.
- No telemetry.

Threat model: attacker on the LAN, malicious app or stolen phone. Not: physical access to the Host, compromised Host.

## 5. Protocol

TLS 1.3 WebSocket, one connection, JSON text frames. Envelope: `{"t":"<type>", ...}`. `hello` carries `proto: 1`; a major mismatch closes with a human-readable "update Wandpad". The Host answers `hello` with an informational `hello_ok` (host name, version, `text_full`, backend capabilities) and then a fresh `challenge{nonce}`; neither is authentication, and only `auth_ok` starts a Session. The `auth_ok`/`pair_result` capabilities are intersected with what the chosen backend can inject. Motion may be coalesced per frame; buttons, keys and text are never dropped; if the send queue grows, drop the oldest motion first. One `text` Command is at most 1024 characters (about two seconds of paste preparation); a longer one is rejected with `text_too_long`, never silently truncated. `text_too_long` is a recoverable per-Command error, like `injection_failed`: the Session stays open.

| Direction | Type | Payload |
| --- | --- | --- |
| C→H | `hello` | `proto`, client name, version, platform |
| H→C | `hello_ok` | host name, version, `text_full`, backend capabilities (informational) |
| H→C | `challenge` | host name, version, `nonce`, `text_full` |
| H→C | `text_full` | `v`: the live full-text capability changed mid-Session |
| C→H | `pair` | `token`, client name |
| H→C | `pair_result` | `ok`, `pairing_id`, `secret`, capabilities, or `reason` |
| C→H | `auth` | `pairing_id`, `mac` |
| H→C | `auth_ok` / `auth_fail` | capabilities, host name, `text_full` / `reason` |
| C→H | `move` | `dx`, `dy` (floats) |
| C→H | `button` | `b` (left/right/middle), `down` |
| C→H | `scroll` | `dx`, `dy`, `finish` |
| C→H | `key` | evdev-style `code`, `down` (modifiers are ordinary key events) |
| C→H | `text` | UTF-8 string |
| C→H | `media` | `play_pause`, `next`, `prev`, `volume_up`, `volume_down`, `mute` |
| C→H | `ping` | `id`, `ts` |
| H→C | `pong` | `id`, `ts` |
| C→H | `takeover` | `request` |
| H→C | `evicted` / `busy` | `reason`, typed `reason_code` (`takeover`/`reconnected`, `in_use`/`waiting`/`denied`) |
| Both | `error`, `bye` | `code`, `message` |

`text_full` tells the Client whether the Host can type arbitrary Unicode (clipboard on Wayland, native keysym remap on X11, `KEYEVENTF_UNICODE` on Windows) or only layout-mapped keycodes; the Client warns in the text field in the latter case. `hello_ok` reads the value at send time, and while a Session is attached the Host sends `{"t":"text_full","v":bool}` whenever the live value flips (clipboard lost or recovered, portal fallback grant made or denied, native keyboard lost, or suspended by the lock screen). The Client stores it and updates its state. The in-app keyboard's text field (#11) is that consumer: `text_full: false` shows a warning that only the Host layout is available, and its **Send** emits one `text` Command per click. The message is a protocol 1 addition shipped on both sides in the same release, like every other fixture backing `protocol/messages.json`; unknown types remain a protocol error rather than being silently ignored.

Heartbeat every 1 s; 4 s without a pong means the Session is dead. On any Session end the Host releases every pressed key and button. Reconnect to the last Host with a bounded three-attempt budget (0.5 s and 1 s apart), then stop and wait for the user; an explicit Reconnect starts a fresh budget. Client shows RTT from `ping`/`pong`.

Port: default TCP 17321, configurable; the QR carries the real port.

## 6. Input backends

`InputBackend` realizes **Commands**: relative pointer motion, buttons, scroll, key down/up, text, media actions. It also exposes which capabilities it can provide.

| Platform | Backend | Notes |
| --- | --- | --- |
| Windows | `SendInput` | relative motion; `KEYEVENTF_UNICODE` for text; media keys; UIPI blocks elevated windows unless run as admin |
| X11 | XTest (`x11rb`) | relative motion; text via temporary keysym remap on a spare keycode; media keys via XF86 keysyms |
| Wayland | `/dev/uinput` (`evdev`) | separate virtual keyboard, relative pointer and consumer-control devices; one code path for GNOME, KDE and wlroots |
| Tests | `fake` | records Commands |

Wayland permissions: installer/`wandpad setup` creates a dedicated `uinput` group, installs `KERNEL=="uinput", MODE="0660", GROUP="uinput", OPTIONS+="static_node=uinput"`, loads the module and adds the user, all through pkexec. Not the `input` group, which would also grant read access to every keyboard. The Host detects EACCES and shows the exact fix; a re-login is required once. Setup, verification and the manual desktop matrix are in [`docs/wayland.md`](wayland.md).

Text is the only place where Wayland needs more than uinput (ADR-0002):

| Platform | Text mechanism |
| --- | --- |
| Windows | `KEYEVENTF_UNICODE`, no layout involved |
| X11 | temporary keysym remap on a spare keycode |
| GNOME/KDE Wayland | clipboard and primary selection via the X11 (XWayland) bridge, or `wl-copy`/`wl-paste` as a fallback, + Shift+Insert; both previous selections are restored best effort; uinput stays in charge of motion, buttons, media and keycodes |
| wlroots Wayland | clipboard and primary selection via data-control (`wl-clipboard-rs`) + Shift+Insert; both previous selections are restored best effort |
| Portal fallback | RemoteDesktop `NotifyKeyboardKeysym` when `wl-clipboard` is absent; only keysyms present in the current layout |
| Fallback | xkbcommon keycode + Shift level for the configured Host layout; mixed-script strings are not possible |

Clipboard text is set as a whole string (compose, then paste) in the regular clipboard and the primary selection; the Host waits 150 ms for the focused application to fetch the selection before restoring both previous selections. Text and keys/buttons share one ordered injection path, so text followed by Enter cannot overtake. If the clipboard route disappears before the text is set, the layout-keycode fallback types it instead of dropping it. The Host re-probes the selected clipboard mechanism on a bounded interval while lost, so a compositor restart returns to full text without restarting the Host.

Shift+Insert is sent as the evdev positions of Shift and the dedicated Insert key. Unlike Ctrl+V (keycode 47 is `м` under a Russian layout), Insert is the same key in every XKB layout, so pasting does not depend on the Host layout. A rare application that ignores Shift+Insert cannot receive pasted text.

Pointer feel: the Client owns the acceleration curve and sends relative deltas. Desktop pointer acceleration compounds with it; the PoC measures this. If it feels wrong, the Host can switch to absolute output through a virtual tablet without changing the protocol (the Client still sends deltas).

libei/EIS is not a v1 backend (ADR-0001); the portal is used only for keysym text, not for pointer motion. A full portal backend (no udev, EIS or Notify) remains a v1.1 option.

## 7. Client UX

Screens: **Hosts** (saved list, connect, add via QR or manual) and the control surface with a navigation for **Pad** and **Keyboard** (the Keyboard item appears when the Host grants the keyboard Capability). The app opens on Hosts while the last Host reconnects as soon as the app is visible; a successful connection is shown in the list and **Open controls** enters the Session. Each saved Host is labelled `wandpad <last IP octet>` until renamed, and a rename or an address edit keeps the same Pairing, pinned fingerprint and Keystore secret. The connection status line itself opens Hosts, so there is no separate Hosts button in the top panel. Media has no screen of its own: its six Material icon keys sit in one compact row in portrait (a 3×2 grid in the landscape left column), and the four arrow keys sit in one compact row at the bottom. A single settings line carries the sensitivity slider and lit haptics/inertia/scroll-inversion toggles so the Pad gets the rest of the height. A theme button beside the status cycles between warm cream-and-clay light and roasted-brown dark palettes; the explicit choice is persisted, and the first launch follows the system. In landscape the connection status and the tab switcher use their compact forms; on wide landscape (at least 600 dp) the Pad controls also move into a left column and the Pad fills the right side.

Pad: a custom `View` inside `AndroidView`, not Compose `pointerInput`, to keep `getHistoricalX/Y` and precise multi-touch. One finger moves; tap = left click; two-finger tap = right; three-finger tap = middle; two-finger drag = scroll with inertia (both axes are invertible from the settings line); double-tap = double click, while a second tap that moves first drags (the pointer leaves the Host's double-click rectangle before the press, so a window is moved rather than maximised); pinch = Ctrl+wheel; touches with a large `touchMajor` are palm-rejected. Edge dead zones plus `setSystemGestureExclusionRects` for Android's back gestures. Light haptic on clicks. The compact arrow row (only with the keyboard Capability) sends the same evdev arrow codes as the Keyboard and repeats while held.

Keyboard: an in-app Compose keyboard with RU/EN layouts, Ctrl/Alt/Shift/Win, arrows and F-keys, plus a text field with **Send** that emits one `text` Command. When the Host reports `text_full: false`, the field warns that only the Host layout is available. Portrait puts Space into the editing row and shares the remaining height between all key rows; landscape splits into two columns, with the text field, locale, modifiers and function keys on the left and the letter block with Space on the right. Neither layout scrolls. No `InputMethodService` in v1.

Media: play/pause, next/prev, volume ±, mute as icon-only round keys. Media keys only; no OS volume APIs in v1.

Session lifecycle: bound to the visible app (ADR-0010). There is no foreground service and no notification: the Activity binds the Session service in `onStart` and calls pause in `onStop`, which releases held keys, cancels pairing and retries, closes the socket and releases the `WifiLock(WIFI_MODE_FULL_HIGH_PERF)`; the service is destroyed with the last binding. Reopening the app reconnects the stored Host, while the app staying open auto-connects it for at most three transient attempts (0.5 s and 1 s apart). After the third failure it stops and waits for the user, and a Cancel action ends an attempt in progress and keeps the Session stopped until the user asks again. A deliberate Host Disconnect (a normal or going-away close), a protocol/server close, a rejected Pairing, a busy Host or an eviction never retries automatically; only abnormal socket losses (1006/1015) and a missed heartbeat are transient. Reconnect or selecting a Host starts a fresh budget; backgrounding does not. Pressing Disconnect keeps the Session stopped until the user asks again. A mid-session reconnect keeps the control surface and shows progress instead of returning to Hosts. Saved Pairings in DataStore, secrets encrypted with Keystore. Localization RU/EN.

`targetSdk 36` deliberately; when bumping to 37, add the `ACCESS_LOCAL_NETWORK` runtime request (noted, not implemented in v1).

## 8. Host UX

Host window (WinUI 3 on Windows, GTK4/libadwaita on Linux; both a projection of core state over the local channel): **Status** (port, listener, Host identity fingerprint, Session, full-text state), **Pair** (QR, six-digit code, countdown, Allow/Deny), **Clients** (name, capabilities, Revoke) and **Settings** (port, sensitivity, Host layout, full-text state with the one Restore/Grant action, autostart, start minimized), plus Disconnect and About. Windows uses a `NavigationView` and a `ContentDialog` for About; Linux uses an Adwaita header bar with a view switcher, a header-bar menu and a `GtkAboutDialog`. The fingerprint and manual address are selectable and copyable. The window is a projection of core state over the local channel, so it shows what the core accepted rather than what it hoped: a settings edit is a `set` command and the displayed value comes back from the core. On Windows 11 22H2+ the window uses Mica; Windows 10 and Windows 11 builds without Mica get a solid `ApplicationPageBackgroundThemeBrush` background instead. On Linux the window follows the desktop's light/dark preference, font and icons; Adw 1.1 has no system accent-colour API, so selection, focus and suggested-action styling use Adwaita's own accent and KDE's accent colour does not reach it. The QR is vector geometry drawn from the core's pairing URI, so it stays crisp when the window is resized, the monitor scaling changes or the code is drawn for a dark desktop.

Consent is modal because it is a security decision: an incoming Pairing and a takeover request open above every page — a `ContentDialog` on Windows, a `GtkMessageDialog` on Linux — and a second request waits instead of stacking. One dialog lane serves pairing consent, takeover consent, the Clients Revoke confirmation and About. The pairing dialog names the phone and carries an editable deny reason, so Deny tells the phone why; Escape and the window close button count as the safe answer (Deny, or Cancel for a revoke). A takeover request raises the window without taking focus (`window_show` with `focus: false` for a connected window, `--no-focus` when the core starts one) and is announced by a toast only when no visible window reported `window_visible`. On Wayland the raise is best effort: the window shows itself without activation and the compositor decides whether it is raised. Full-text limitations are a banner on every page whose only action is the Restore/Grant button. Only Revoke asks for confirmation; Disconnect, Quit and closing the window do not — they are the kill switch and the way out.

Tray (Windows, KDE, XFCE, Ubuntu GNOME with AppIndicator, wlroots bars): Open, Disconnect, Quit; the icon reflects an active Session; Open shows and focuses a connected window and starts the window process when it is not running. The tray and the toasts live in the core, so they survive a closed or crashed window. On GNOME without a tray, the window is the only surface; closing it keeps the Host running and a second `wandpad` or `wandpad pair` brings it back, while a takeover request starts one. A second launch of `wandpad` asks the running core to show the window; a login launch (`--minimized`) starts the core and tray only, with no window process.

Notifications: Session started / reconnected / taken over while no window is visible, and a takeover request. CLI: `wandpad`, `wandpad status`, `wandpad disconnect`, `wandpad pair`, `wandpad setup`, `wandpad --version`. `status` prints `not running` and exits zero; `disconnect`/`pair` print the Host's own reply and exit zero, or print `not running` and exit non-zero when no Host is running (start Wandpad first). An idle `disconnect` prints `no active Session`, never a false success.

## 9. Packaging and support matrix

| Platform | Artifact |
| --- | --- |
| Windows 10/11 | NSIS per-user installer in `%LOCALAPPDATA%\Programs\Wandpad` holding the core at the install root plus the self-contained WinUI 3 window in `window\` (**217.0 MB** installed payload, **54.3 MB** installer measured after #32; no prerequisites, no administrator rights, no network at install time), HKCU autostart, no code signing (SmartScreen warning), firewall via the standard Windows prompt |
| Ubuntu/Debian | `.deb` with `wandpad` + `wandpad-window`, GTK4 4.6+/libadwaita 1.1+ dependencies; `wandpad setup` for group/udev; systemd `--user` unit |
| Fedora | `.rpm` with both binaries and the `gtk4`/`libadwaita` dependencies; same setup; COPR later if wanted |
| Arch | AUR `wandpad-git` (VCS, publishable now) and a release `wandpad` template whose checksum is filled in after the tag; both depend on `gtk4` and `libadwaita` |
| Any Linux | `wandpad-$version-linux-x86_64.tar.gz` (both binaries, unit, desktop, icons, docs, GTK4/libadwaita runtime requirement) with `wandpad setup` for permissions; the tarball does not install the unit automatically |
| Android | Signed APK on GitHub Releases; F-Droid later; no Play Store, no Play Services |

No auto-update: a version check and a link. No AppImage, Flatpak or Snap (uinput); the tarball is the generic fallback and a bundled format can return separately. Support: Windows 10/11; Linux Wayland on GNOME, KDE and wlroots; X11; Ubuntu LTS, Fedora and Arch. Everything else best effort.

## 10. Repo, CI, release

```
host/         Rust core: listener, Pairings, Sessions, input, text, local channel,
              tray, CLI, and the launcher that starts the Host window
linux/window/ GTK4/libadwaita Host window: a nested Cargo workspace with the
              GTK-free wandpad-window-core library and the wandpad-window binary
windows/ui/   C# WinUI 3 Host window, UI-free library and xUnit view-model tests
client/       Android Gradle project
protocol/     fixtures (JSON): fixtures/ for the wire, ipc/ for the local channel
packaging/    per-user NSIS installer (core + window payload); nfpm, AUR, packaging scripts
docs/         spec, ADR, Windows/Linux notes, release notes
GLOSSARY.md   LICENSE-MIT  README.md
```

`cargo build --release -p wandpad` builds a working core without the .NET SDK or GTK. The Linux window is built separately in `linux/window` (`cargo build --release --locked`) and lands beside the core in `target/release/wandpad-window`; the root workspace excludes `linux/window`, so the core build never needs GTK. The Windows window is built and tested separately (`dotnet build`/`dotnet test` under `windows/ui/`) and published self-contained with `windows/ui/scripts/publish.ps1`. The Windows installer puts the core at the install root and the publish in `window\`; Linux packages and the tarball install both binaries in `/usr/bin`. The core resolves the Windows payload by the flat-then-`window\` rule and the Linux sibling `wandpad-window`; a window resolves the core beside itself and then one directory up. Both fall back to a named expected path so a failure is actionable.

CI: `cargo fmt --check`, clippy `-D warnings`, tests on Linux and Windows with no UI toolkit; a `linux-window` job on Ubuntu 22.04 that builds, lints and tests `linux/window` against GTK 4.6/libadwaita 1.1 and runs a `--version` check plus an Xvfb `--self-test` that presents the real window; the existing Windows window and installer jobs are unchanged; `dotnet build -warnaserror` plus ViewModel tests for `windows/ui` on every PR, with the real window, DPI and dialogs checked by hand; a Windows installer job builds the publish and gates the NSIS artifact; `./gradlew assembleDebug test lint` with JDK 21; protocol and local-channel fixtures validated on both sides. Release workflow builds Linux (glibc baseline, both binaries, `.deb`, `.rpm`, tarball) and Windows binaries, `dotnet publish` into the `window\` payload, NSIS and the APK; AUR recipes are built by users. Host and Client share one `vX.Y.Z` tag; wire protocol stays `proto: 1`.

## 11. Milestones

- **M0 — PoC.** Host CLI, no TLS/GUI: Windows SendInput + X11 XTest, WS JSON. Client with a hardcoded IP: Pad move/click/scroll. Measure latency and pointer feel.
- **M1 — Product skeleton.** Protocol, TLS, QR pairing, Host window (status/pair/clients/settings), saved Hosts, auto-reconnect, keyboard keys + text (Windows/X11), media keys, visible-only bound Session, signed APK. Spike: RemoteDesktop consent and keysym typing on live GNOME and KDE, including restore-token behaviour.
- **M2 — Linux Wayland.** uinput backends, `wandpad setup`, lock-screen test, clipboard text on GNOME/KDE and wlroots, xkbcommon fallback, tray, autostart, packaging (.deb/.rpm/AUR/NSIS).
- **M3 — Polish.** Full gesture set, inertia, palm rejection, sensitivity calibration, takeover, kill switch, notifications, RU/EN, error states, full test matrix.
- **M4 — Optional.** libei/EIS backend (no udev), mDNS, UDP, clipboard Capability, precise volume.
- **Host window.** WinUI 3 on C# for Windows (ADR-0006, ADR-0007) and GTK4/libadwaita in Rust for Linux (ADR-0008), both over the IPC core: native page and dialog controls per toolkit, self-contained Windows packaging, Windows 10 solid background and Windows 11 Mica, `.resw` strings, and a two-binary Linux package with the Adw 1.1 baseline and a deferred accent-colour story.

## 12. Test plan

Automated, run on every pull request:

- Rust unit tests: protocol fixtures, HMAC auth, config, backpressure, xkbcommon fallback mapping, keysym conversion.
- Rust integration: Host with the `fake` backend plus a Rust WS client harness; scripted sessions (move, click, drag, text, disconnect mid-hold) assert released keys/buttons; the local channel is driven from a window's side against a real core.
- IPC contract: every `protocol/ipc` fixture is parsed from both sides and the index covers every message kind.
- Kotlin unit tests: gesture math, serialization against the same fixtures, pairing store.
- Windows Host window: UI-free ViewModel and bridge tests over the same IPC fixtures, plus `dotnet build -warnaserror`; no XAML is instantiated.
- Linux Host window: GTK-free bridge, state, dialog-queue, placement and view-model tests over the same IPC fixtures, a real unix-socket transport test, and an Xvfb `--self-test` that presents the real window; widget look, HiDPI and compositor behaviour stay manual.
- Packaging: `packaging/windows/Test-Packaging.ps1` checks the NSIS rules and the self-contained publish, and 7-Zips the built installer to prove both executables and the .NET runtime are inside; the Linux workflow checks both binaries, the GTK/libadwaita dependencies, the desktop entry and the four artifacts.
- Security: wrong fingerprint, expired token, replayed auth, capability violation, kill switch.

Manual, **pending** until someone records the observed result: the Windows checklist below, the Linux Host window matrix in [manual-linux-window.md](manual-linux-window.md), and the desktop matrix that follows. No row here is covered by the automated suite, and no row is evidence until it has been run.

### Manual checklist: Windows Host window and installer

Use clean Windows 10 22H2 and Windows 11 VMs (or a clean local Windows 11
machine where noted). Run the installer as a standard user, not an
administrator. For each row, write down what you observed, not just "pass".

**Install, first run and firewall**

- [ ] **Clean install without elevation, offline.** On a clean VM with the network disabled, run `Wandpad-<version>-setup.exe` as a standard user. Observe: no UAC prompt, no prerequisite or runtime download, install completes, and **Start Wandpad now** opens the window.
- [ ] **Windows 10 22H2 fallback.** On clean Windows 10, open the window. Observe: it opens, has no Mica, uses a solid system-coloured background, and every page is legible in light and dark.
- [ ] **Windows 11 Mica.** On Windows 11 22H2+ with Mica-capable hardware, open the window. Observe: the Mica backdrop is visible behind the content; with `WANDPAD_HOSTWINDOW_PROBE` set, `systemBackdrop` names `MicaBackdrop`.
- [ ] **First-run firewall.** With the firewall at its default, start the Host and open the Client once. Observe: Windows Security Alert names `wandpad.exe`, allowing **Private networks** lets the Client connect, and denying leaves the Host listening but unreachable.
- [ ] **First-run antivirus scan.** Immediately after install, observe Defender's scan of the new executables: it finishes without a detection or a quarantine, and the window still starts afterwards.

**Window behaviour**

- [ ] **Dark/light switch while open.** With the window open on each page, change Windows **Personalisation → Colours → Choose your mode**. Observe: title bar, page background, text and controls switch live without a restart; no page keeps the old palette.
- [ ] **Accent change while open.** Change the Windows accent colour while the window is open. Observe: selection, focus rectangles and the `NavigationView` indicator use the new accent without a restart.
- [ ] **150% scaling.** Set the display to 150%, restart the window. Observe: text is not clipped, labels and buttons fit their pages, the QR is sharp and still scannable, and the window opens at its intended logical size.
- [ ] **200% scaling.** Repeat at 200%. Observe: the same, with no overlapping or cut-off controls and a scannable QR.
- [ ] **Two monitors with different scaling.** Drag the open window from a 100% monitor to a 150% (or 200%) monitor. Observe: the window reflows once, text and QR stay sharp, content is not clipped, and focus/dialogs stay usable without restarting.
- [ ] **Size and position across launches.** Move and resize the window, maximize it, then close and reopen it. Observe: it returns to the same physical bounds and maximized state, and `%LOCALAPPDATA%\Wandpad\window-placement.json` holds those values. Disconnect the saved monitor or corrupt the file: the next launch opens on a remaining display instead of off-screen, and a corrupt file falls back to the centred default.
- [ ] **Keyboard-only navigation.** With the mouse untouched, use Tab/Shift+Tab, arrow keys, Space and Enter. Observe: every page and footer action is reachable, the focus indicator is always visible, dialogs trap focus and return it, and no action needs a pointer.
- [ ] **Narrator on Status.** Turn on Narrator and open **Status**. Observe: it announces the page name, listener port and state, fingerprint, current Session and full-text state; **Copy fingerprint** has a name; tabbing reads each value in a useful order.

**Pairing, Session and takeover (real phone)**

- [ ] **Scan the QR.** On the phone, pair by scanning the code shown on **Pair**. Observe: the six-digit code on the phone matches the Host, the phone name appears in the Host's Allow/Deny dialog, and Allow starts a Session.
- [ ] **Deny a Pairing.** Request a Pairing again and press **Deny**. Observe: the phone shows the refusal reason, nothing is stored, and a fresh offer works.
- [ ] **Control from the phone.** In that Session, observe pointer, click, scroll, typing, media keys and Pad gestures on the real desktop.
- [ ] **Elevated target (UIPI).** Open Notepad **as administrator** and control it from a normal-integrity Host. Observe: the pointer moves over it but clicks and keys do not reach it; restart the Host as administrator and observe both work. This is the documented UIPI limitation, not a regression.
- [ ] **Takeover with the window closed.** Close the window, keep a Session live, then request a takeover from a second paired phone. Observe: a window process starts (or the connected window is raised) **without taking focus** from the foreground app, a takeover toast appears, and the dialog names the requester and the current client; Deny leaves the old Session working, Allow replaces it with the documented reason.
- [ ] **Takeover with the window visible.** Repeat with the window open and visible. Observe: the dialog appears without an extra toast, and the current page is not lost.
- [ ] **Close the window during a Session.** Close the window, then use the phone. Observe: the phone Session keeps working, `wandpad.exe` and the tray remain, and **Open** brings the window back with live state.
- [ ] **Disconnect.** Press **Disconnect** in the footer while a phone is active. Observe: it acts immediately with no confirmation, the phone is told the Session ended, and Reconnect works afterwards.
- [ ] **Quit.** Choose **Quit**. Observe: the window closes, the tray icon disappears, `wandpad status` prints `not running`, and the phone cannot reconnect until the Host starts again.
- [ ] **Tray Open, second launch and `wandpad pair`.** With the window closed, try each. Observe: **Open** shows and focuses one window; a second `wandpad.exe` launches no second core and shows the existing window; `wandpad pair` opens the window on the **Pair** page.

**Autostart, uninstall and upgrade**

- [ ] **Login autostart starts hidden.** Sign out and back in (or run the exact HKCU Run value). Observe: the tray appears and the listener is up (`wandpad status` says running), but Task Manager shows no `Wandpad.HostWindow.exe` until a window is asked for.
- [ ] **Uninstall keeps Pairings (default).** Uninstall and leave `%APPDATA%\Wandpad` when asked. Observe: `wandpad.exe`, `window\`, the shortcuts and the Run value are gone; `%APPDATA%\Wandpad` still holds `config.toml`, `pairings.toml` and the certificate. Reinstall and observe the phone reconnects without pairing again.
- [ ] **Uninstall wipes when asked.** Repeat and answer **Yes**. Observe: `%APPDATA%\Wandpad` is removed, the next install generates a new identity, and the old phone must pair again.
- [ ] **Silent upgrade over an older version.** Install an older release, pair a phone and change a setting; run the newer `setup.exe /S`. Observe: exit code 0, the Run value and shortcuts point at the same directory, `config.toml`/`pairings.toml`/certificate are unchanged, `window\` contains only the new publish, and the phone reconnects without pairing.

**Existing desktop matrix (unchanged, still manual where stated)**

- The Host window's own rows — native look, light/dark, accent, HiDPI, copy actions, QR pairing, consent, takeover focus, Revoke, Start Host, close/reopen, Quit, settings, autostart, full text and icon grouping — are in [manual-linux-window.md](manual-linux-window.md).
- Input and text matrix: Ubuntu GNOME Wayland, Fedora GNOME Wayland, KDE Plasma Wayland, Sway, X11; clipboard paste and restore; lock screen; Wi-Fi power save; reconnect; two-Client takeover; mixed RU/EN/emoji text via the Wayland clipboard and the native X11/Windows paths.
- Latency: pointer-to-photon is out of reach; measure command-to-inject p50/p95 and end-to-end touch-to-visible-move by feel plus logs. Target p95 < 30 ms on Wi-Fi.

## 13. Known limitations (v1)

- Wayland text: full Unicode via the clipboard on GNOME/KDE (`wl-clipboard`) and wlroots (data-control); fallback to the configured layout when the clipboard is unavailable or at the lock screen. The clipboard is restored best effort and can race with a clipboard manager; an application that ignores Shift+Insert cannot receive pasted text.
- No input at the login greeter; lock screen yes.
- Windows elevated windows require starting the Host as administrator.
- No Flatpak/Snap; no mDNS; no UDP; no clipboard Capability; no multi-monitor absolute positioning; no gaming.
- GNOME without AppIndicator has no tray; window and CLI only.
- Linux Wayland needs one re-login after the group change.
- No auto-update.

## 14. Open risks

- Double pointer acceleration on Wayland; measured in M0, absolute-tablet fallback if needed.
- uinput behavior at the lock screen on current GNOME and KDE; verified in M2.
- Windows firewall prompt UX on first listen.
- xkbcommon mapping of AltGr levels and dead keys.
- GTK font and icon fallback: the window uses the desktop's theme, so Cyrillic client names, notices and About text must render on a minimal font set, and Adw 1.1 has no system accent colour.
- Wayland focus: a takeover prompt shows the window without activation, but the compositor may not raise it; the notification is the backstop.
- Portal consent: KDE losing restore tokens across reboots (bug 480235), GNOME < 46 asking every session, dialog cancellation and re-grant flow.
- Portal availability at the lock screen; D-Bus keysym rate for long strings.
- wl-clipboard-rs behaviour across wlroots compositors and clipboard managers.
