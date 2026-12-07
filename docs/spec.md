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
| Host core | Rust, tokio, axum WebSocket, rustls, rcgen, ashpd (RemoteDesktop portal), wl-clipboard-rs, tray where available |
| Host window | Windows: C#/.NET + WinUI 3 (Windows App SDK), published self-contained; Linux: interim egui/eframe 0.38, GTK4/libadwaita planned (ADR-0007) |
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
│ Hosts         │              │ session / takeover       │ JSON    │ egui, Linux    │
│ Foreground svc│              │ input backend            │ lines   │ (interim)      │
└───────────────┘              │ config │ tray │ toasts  │         └────────────────┘
                               └──────────────────────────┘
```

The channel is one per user: a named pipe on Windows, a unix socket on Linux. It carries the window and the CLI alike, so one ACL covers everything that may read state or ask for consent. On connect the window gets a full snapshot and then deltas; settings are field-level `set` commands; the core is the only writer. If the window finds no core it starts `wandpad.exe` and explains itself when that fails.

Host modules: `net`, `pairing`, `proto`, `input` (trait + `windows`, `x11`, `uinput`, `fake`), `text` (portal keysyms, wlroots clipboard, xkb fallback), `ipc` (the local channel and its dispatch), `config`, `cli`, and `ui` (the interim egui frontend, compiled on Linux only); `windows/ui` is the C# WinUI frontend. The `fake` backend is for tests and for running the Host without injection.

## 4. Identity, pairing, security

- The Host generates a self-signed ECDSA P-256 certificate on first run; the SHA-256 fingerprint is its identity.
- The Client pins the fingerprint from the QR at pairing time and refuses a different certificate later ("host identity changed").
- Pairing flow: Host window → **Pair** → QR (`wandpad://pair?...` with IP, port, fingerprint, one-time token, name) + 6-digit code, valid 120 s. Client scans, connects over TLS, verifies the fingerprint, sends `pair{token,name}`. Host window shows the client name and asks Allow/Deny. On Allow the Host issues a random 32-byte pairing secret; both sides store it (Host `pairings.toml` 0600, Client Android Keystore-wrapped).
- Reconnect: Host sends a nonce, Client answers `HMAC-SHA256(secret, nonce)`; TLS already authenticates the Host. Failed auth is rate-limited. A 6-digit code/token accepts at most five wrong attempts per offer; the fifth expires the offer, and a new offer resets the budget, so the 20-bit code is not brute-forceable and there is no permanent lockout.
- Manual pairing (no camera): same flow with IP + 6-digit code, but the Client cannot verify the fingerprint before first connect — TOFU: it shows the captured fingerprint for the user to compare with the Host window, then Host-side approval, and the pin is saved only after `pair_result{ok}`. Documented as lower assurance.
- Capabilities per Pairing: mouse, keyboard, media. The Host enforces them and closes the Session on violation. Clipboard is a future Capability.
- One Session per Host. A second paired Client gets `busy`; takeover requires confirmation in the Host window; the evicted Client is told why.
- Kill switch: window button, tray item, `wandpad disconnect`. No global hotkey on Wayland; Windows/X11 only.
- Full text on GNOME/KDE Wayland needs a RemoteDesktop portal **Grant**. The Host asks for it explicitly from its window and stores the **Restore token**. It also probes the portal at startup and shows the truthful state (`Unavailable` without a portal, not `NeedsGrant`), but it never opens the portal automatically: no portal version guarantees a prompt-free start (GNOME < 46 ignores tokens, KDE may have lost them), so booting the Host can never show a dialog. The banner offers one click — **Restore full text…** when a token exists, **Grant full text…** otherwise — and only that click may open the portal. A valid token then restores silently. An invalid token is deleted so it is not replayed forever; a transient failure (portal down or locked) keeps it for next time. On KDE persistence may be lost across reboots (KDE bug 480235); GNOME < 46 asks every session. A wlroots compositor (Sway, Hyprland, …) uses the data-control clipboard instead: that route needs no portal **Grant**, and `text_full` is true while it is usable (outside the lock screen and until the route is lost).
- Input works at the lock screen while the user session is alive, not at the greeter. The text portal is likely unavailable there, so lock-screen text falls back to layout keycodes.
- No local web UI and no HTTP settings server. Host config is TOML in `$XDG_CONFIG_HOME/wandpad/` or `%APPDATA%\Wandpad\`; certificate and key live beside it with 0600 permissions.
- No telemetry.

Threat model: attacker on the LAN, malicious app or stolen phone. Not: physical access to the Host, compromised Host.

## 5. Protocol

TLS 1.3 WebSocket, one connection, JSON text frames. Envelope: `{"t":"<type>", ...}`. `hello` carries `proto: 1`; a major mismatch closes with a human-readable "update Wandpad". The Host answers `hello` with an informational `hello_ok` (host name, version, `text_full`, backend capabilities) and then a fresh `challenge{nonce}`; neither is authentication, and only `auth_ok` starts a Session. The `auth_ok`/`pair_result` capabilities are intersected with what the chosen backend can inject. Motion may be coalesced per frame; buttons, keys and text are never dropped; if the send queue grows, drop the oldest motion first. One `text` Command is at most 1024 characters (about two seconds of portal typing); a longer one is rejected with `text_too_long`, never silently truncated. `text_too_long` is a recoverable per-Command error, like `injection_failed`: the Session stays open.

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

`text_full` tells the Client whether the Host can type arbitrary Unicode (portal on GNOME/KDE, clipboard on wlroots, native keysym remap on X11, `KEYEVENTF_UNICODE` on Windows) or only layout-mapped keycodes; the Client warns in the text field in the latter case. `hello_ok` reads the value at send time, and while a Session is attached the Host sends `{"t":"text_full","v":bool}` whenever the live value flips (grant made, denied, lost, native keyboard lost, wlroots clipboard lost or recovered, or suspended by the lock screen). The Client stores it and updates its state. The in-app keyboard's text field (#11) is that consumer: `text_full: false` shows a warning that only the Host layout is available, and its **Send** emits one `text` Command per click. The message is a protocol 1 addition shipped on both sides in the same release, like every other fixture backing `protocol/messages.json`; unknown types remain a protocol error rather than being silently ignored.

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
| GNOME/KDE Wayland | RemoteDesktop portal (`ashpd`) + `NotifyKeyboardKeysym`: Latin-1 codepoint as-is, otherwise `0x01000000 + codepoint`, press + release per character; uinput stays in charge of motion, buttons, media and keycodes |
| wlroots Wayland | clipboard via data-control (`wl-clipboard-rs`) + Ctrl+V; the previous clipboard is restored best effort |
| Fallback | xkbcommon keycode + Shift level for the configured Host layout; mixed-script strings are not possible |

Portal text is sent as a whole string (compose, then send), 1–5 ms between characters; live per-keystroke text through the portal is not a v1 goal. The portal session is created only when the user clicks Restore/Grant and kept while it lives; the Host watches the portal session's `Closed` signal, so a revocation flips `text_full` immediately, not only when the next text happens to fail. Text and keys/buttons share one ordered injection path, so text followed by Enter cannot overtake; if the grant disappears before the text is typed, the layout-keycode fallback types it instead of dropping it.

The wlroots clipboard route is not a portal **Grant**: `text_full` is true while data-control is usable, false while the lock screen suspends it or after the route is lost. The Host re-probes data-control on a bounded interval while lost, so a compositor restart returns to full text without restarting the Host. Ctrl+V is sent as the evdev positions of Ctrl and the QWERTY V key: RU/EN and other positional layouts work, while a remapped layout such as Dvorak can press the wrong letter (layout detection is not implemented).

Pointer feel: the Client owns the acceleration curve and sends relative deltas. Desktop pointer acceleration compounds with it; the PoC measures this. If it feels wrong, the Host can switch to absolute output through a virtual tablet without changing the protocol (the Client still sends deltas).

libei/EIS is not a v1 backend (ADR-0001); the portal is used only for keysym text, not for pointer motion. A full portal backend (no udev, EIS or Notify) remains a v1.1 option.

## 7. Client UX

Screens: **Hosts** (saved list, connect, add via QR or manual) and the control surface with a navigation for **Pad** and **Keyboard** (the Keyboard item appears when the Host grants the keyboard Capability). The app opens on Hosts while the last Host connects in the background; a successful connection is shown in the list and **Open controls** enters the Session. The connection status line itself opens Hosts, so there is no separate Hosts button in the top panel. Media has no screen of its own: its six Material icon keys sit in one compact row in portrait (a 3×2 grid in the landscape left column), and the four arrow keys sit in one compact row at the bottom. A single settings line carries the sensitivity slider and lit haptics/inertia/scroll-inversion toggles so the Pad gets the rest of the height. A theme button beside the status cycles between warm cream-and-clay light and roasted-brown dark palettes; the explicit choice is persisted, and the first launch follows the system. On wide landscape (at least 600 dp) the connection status and the Pad controls move into a left column, the tab switcher stays in a compact bottom bar, and the Pad fills the right side.

Pad: a custom `View` inside `AndroidView`, not Compose `pointerInput`, to keep `getHistoricalX/Y` and precise multi-touch. One finger moves; tap = left click; two-finger tap = right; three-finger tap = middle; two-finger drag = scroll with inertia (both axes are invertible from the settings line); double-tap = double click, while a second tap that moves first drags (the pointer leaves the Host's double-click rectangle before the press, so a window is moved rather than maximised); pinch = Ctrl+wheel; touches with a large `touchMajor` are palm-rejected. Edge dead zones plus `setSystemGestureExclusionRects` for Android's back gestures. Light haptic on clicks. The compact arrow row (only with the keyboard Capability) sends the same evdev arrow codes as the Keyboard and repeats while held.

Keyboard: an in-app Compose keyboard with RU/EN layouts, Ctrl/Alt/Shift/Win, arrows and F-keys, plus a text field with **Send** that emits one `text` Command. When the Host reports `text_full: false`, the field warns that only the Host layout is available. No `InputMethodService` in v1.

Media: play/pause, next/prev, volume ±, mute as icon-only round keys. Media keys only; no OS volume APIs in v1.

Session lifecycle: foreground service with `foregroundServiceType="connectedDevice"`, notification with Disconnect, `WifiLock(WIFI_MODE_FULL_HIGH_PERF)`. The app opens on Hosts and auto-connects the last Host in the background for at most three attempts (0.5 s and 1 s apart); after the third failure it stops and waits for the user, and a Cancel action ends an attempt in progress and keeps the Session stopped until the user asks again. Reconnect or selecting a Host starts a fresh budget, and pressing Disconnect keeps the Session stopped until the user asks again. A mid-session reconnect keeps the control surface and shows progress instead of returning to Hosts. Saved Pairings in DataStore, secrets encrypted with Keystore. Localization RU/EN.

`targetSdk 36` deliberately; when bumping to 37, add the `ACCESS_LOCAL_NETWORK` runtime request (noted, not implemented in v1).

## 8. Host UX

Host window (WinUI 3 on Windows; egui on Linux until the GTK4 frontend lands): a `NavigationView` with **Status** (port, listener, Host identity fingerprint, Session, full-text state), **Pair** (QR, six-digit code, countdown, Allow/Deny), **Clients** (name, capabilities, Revoke) and **Settings** (port, sensitivity, Host layout, full-text state with the one Restore/Grant action, autostart, start minimized), plus Disconnect in the footer and About in a `ContentDialog`. The fingerprint is selectable and copyable. The window is a projection of core state over the local channel, so it shows what the core accepted rather than what it hoped: a settings edit is a `set` command and the displayed value comes back from the core.

Consent is modal because it is a security decision: an incoming Pairing and a takeover request use a `ContentDialog` with Allow/Deny, above every page. A takeover request raises the window without taking focus and is announced by a toast. Full-text limitations are an `InfoBar` on every page whose only action is the Restore/Grant button. Only Revoke asks for confirmation; Disconnect, Quit and closing the window do not — they are the kill switch and the way out.

Tray (Windows, KDE, XFCE, Ubuntu GNOME with AppIndicator, wlroots bars): Open, Disconnect, Quit; the icon reflects an active Session; Open starts the window process when it is not running. The tray and the toasts live in the core, so they survive a closed or crashed window. On GNOME without a tray, the window is the only surface; closing it keeps the Host running and `wandpad` reopens it through the local channel.

Notifications: Session started / reconnected / taken over while no window is visible, and a takeover request. CLI: `wandpad`, `wandpad status`, `wandpad disconnect`, `wandpad pair`, `wandpad setup`, `wandpad --version`. `status` prints `not running` and exits zero; `disconnect`/`pair` print the Host's own reply and exit zero, or print `not running` and exit non-zero when no Host is running (start Wandpad first). An idle `disconnect` prints `no active Session`, never a false success.

## 9. Packaging and support matrix

| Platform | Artifact |
| --- | --- |
| Windows 10/11 | NSIS per-user installer in `%LOCALAPPDATA%` holding the core plus the self-contained WinUI 3 window (~100–150 MB, no prerequisites, no administrator rights), HKCU autostart, no code signing (SmartScreen warning), firewall via the standard Windows prompt |
| Ubuntu/Debian | `.deb`; `wandpad setup` for group/udev; systemd `--user` unit |
| Fedora | `.rpm`; same setup; COPR later if wanted |
| Arch | AUR `wandpad-git` (VCS, publishable now) and a release `wandpad` template whose checksum is filled in after the tag |
| Any Linux | `wandpad-$version-linux-x86_64.tar.gz` (binary, unit, desktop, icons, docs) and AppImage with `wandpad setup` for permissions; neither installs the unit automatically |
| Android | Signed APK on GitHub Releases; F-Droid later; no Play Store, no Play Services |

No auto-update: a version check and a link. No Flatpak/Snap (uinput). Support: Windows 10/11; Linux Wayland on GNOME, KDE and wlroots; X11; Ubuntu LTS, Fedora and Arch. Everything else best effort.

## 10. Repo, CI, release

```
host/        Rust crate: src/{net,pairing,proto,input,text,ipc,ui,config,cli}
windows/ui/  C# WinUI 3 Host window (self-contained publish)
client/      Android Gradle project
protocol/    fixtures (JSON) used by both sides' tests
packaging/   NSIS installer; nfpm.yaml, AUR recipes, AppImage builder and removal hooks
docs/        spec.md, adr/, protocol notes as they grow
GLOSSARY.md  LICENSE-MIT  README.md
```

CI: `cargo fmt --check`, clippy `-D warnings`, tests on Linux and Windows with no UI toolkit; `dotnet build -warnaserror` plus ViewModel tests for `windows/ui` on every PR, with the real window, DPI and dialogs checked by hand; `./gradlew assembleDebug test lint` with JDK 21; protocol fixtures validated on both sides. Release workflow builds Linux (glibc baseline) and Windows binaries, `dotnet publish` into the NSIS payload, `.deb`, `.rpm`, the Linux tarball, AppImage, NSIS and the APK; AUR recipes are built by users. Host and Client share one `vX.Y.Z` tag; wire protocol stays `proto: 1`.

## 11. Milestones

- **M0 — PoC.** Host CLI, no TLS/GUI: Windows SendInput + X11 XTest, WS JSON. Client with a hardcoded IP: Pad move/click/scroll. Measure latency and pointer feel.
- **M1 — Product skeleton.** Protocol, TLS, QR pairing, Host egui window (status/pair/clients/settings), saved Hosts, auto-reconnect, keyboard keys + text (Windows/X11), media keys, foreground service, signed APK. Spike: RemoteDesktop consent and keysym typing on live GNOME and KDE, including restore-token behaviour.
- **M2 — Linux Wayland.** uinput backends, `wandpad setup`, lock-screen test, portal keysym text on GNOME/KDE, wlroots clipboard text, xkbcommon fallback, tray, autostart, packaging (.deb/.rpm/AUR/AppImage/NSIS).
- **M3 — Polish.** Full gesture set, inertia, palm rejection, sensitivity calibration, takeover, kill switch, notifications, RU/EN, error states, full test matrix.
- **M4 — Optional.** libei/EIS backend (no udev), mDNS, UDP, clipboard Capability, precise volume.
- **Host window.** WinUI 3 on C# over the IPC core (ADR-0006, ADR-0007): NavigationView/ContentDialog/InfoBar redesign, self-contained packaging, Windows 10 solid background and Windows 11 Mica, `.resw` strings; Linux keeps egui until the GTK4/libadwaita frontend.

## 12. Test plan

- Rust unit tests: protocol fixtures, HMAC auth, config, backpressure, xkbcommon fallback mapping, keysym conversion.
- Kotlin unit tests: gesture math, serialization against the same fixtures, pairing store.
- Integration: Host with the `fake` backend plus a Rust WS client harness; scripted sessions (move, click, drag, text, disconnect mid-hold) assert released keys/buttons.
- Manual matrix: Windows 10/11 (UIPI, firewall, autostart), Ubuntu GNOME Wayland, Fedora GNOME Wayland, KDE Plasma Wayland, Sway, X11; portal grant, deny and restore-after-reboot; lock screen; Wi-Fi power save; reconnect; two-Client takeover; mixed RU/EN/emoji text via portal, clipboard and the native X11/Windows paths.
- Latency: pointer-to-photon is out of reach; measure command-to-inject p50/p95 and end-to-end touch-to-visible-move by feel plus logs. Target p95 < 30 ms on Wi-Fi.
- Security: wrong fingerprint, expired token, replayed auth, capability violation, kill switch.

## 13. Known limitations (v1)

- Wayland text: full Unicode on GNOME/KDE via the portal and on wlroots via the clipboard; fallback to the configured layout when the portal is denied or unavailable, and at the lock screen. KDE may re-prompt after a reboot; GNOME < 46 prompts every session. The wlroots clipboard is restored best effort and can race with a clipboard manager.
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
- egui font coverage for Cyrillic; bundle a font if the default lacks it.
- Portal consent: KDE losing restore tokens across reboots (bug 480235), GNOME < 46 asking every session, dialog cancellation and re-grant flow.
- Portal availability at the lock screen; D-Bus keysym rate for long strings.
- wl-clipboard-rs behaviour across wlroots compositors and clipboard managers.
