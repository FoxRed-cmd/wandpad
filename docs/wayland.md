# Wayland input through uinput

On Wayland the Host injects pointer motion, buttons, scroll, keys and media
keys through virtual input devices created with `/dev/uinput`. One code path
is intended to serve GNOME, KDE Plasma and wlroots compositors such as Sway:
the devices should appear to the compositor like any other pointer, keyboard
or consumer-control device. There is no root daemon, no ydotool dependency and
no per-event IPC.

The Host uses uinput only for input. Text is a separate problem: on GNOME and
KDE Wayland full Unicode goes through the X11 (XWayland) clipboard bridge, with
`wl-copy`/`wl-paste` as the fallback; on wlroots-like compositors (Sway,
Hyprland, …) it goes through data-control. All fill the regular clipboard and the primary selection and
paste with Shift+Insert. The RemoteDesktop portal keysym path remains a
fallback when no clipboard route exists, and layout keycodes keep the Session
usable then.

## Runtime selection

`--input auto` chooses at runtime, never at compile time:

| Session | `/dev/uinput` | Backend |
| --- | --- | --- |
| Windows | — | SendInput |
| Linux X11 | any | XTest |
| Linux Wayland | usable | uinput |
| Linux Wayland | unavailable, `$DISPLAY` set | XTest with a warning (X11/XWayland clients only) |
| Linux Wayland | unavailable, no display | fake with a warning |

If uinput is unavailable under Wayland the warning contains the exact fix,
including `wandpad setup` and the one-time re-login. The probe only checks
that `/dev/uinput` can be opened for writing; it cannot promise that device
creation will succeed (SELinux policy or a runtime limit can still refuse it).
If a usable probe is followed by a creation failure, `auto` follows the same
documented chain: XTest when `$DISPLAY` exists, otherwise fake with a warning.
An explicit override is never silently downgraded:

```sh
wandpad --input uinput    # fail with the EACCES remediation instead of falling back
wandpad --input x11       # XTest, warns on Wayland
wandpad --input fake      # record Commands, inject nothing
```

`wandpad` prints the selected backend at startup. `wandpad status` shows the
running Host's state through the single-instance socket.

## One-command setup

```sh
wandpad setup --dry-run   # print the privileged steps, change nothing
wandpad setup             # apply them through pkexec
```

The command asks the desktop's polkit agent for administrator approval once:
the privileged steps below run as one quoted `pkexec sh -c` script, not as
separate prompts. The login name comes from the passwd entry behind the
current uid (not `$USER`) and is validated before it is placed in the plan.
The idempotent steps are:

1. `modprobe uinput` — load the kernel module.
2. Create the dedicated system group `uinput` if it does not exist.
3. Write `/etc/udev/rules.d/60-wandpad-uinput.rules`:

   ```udev
   # Written by `wandpad setup`; safe to re-run.
   KERNEL=="uinput", SUBSYSTEM=="misc", MODE="0660", GROUP="uinput", OPTIONS+="static_node=uinput"
   ```

4. `udevadm control --reload-rules` and `udevadm trigger --name-match=uinput`.
5. Set the group and mode on the current `/dev/uinput` node immediately.
6. `usermod -aG uinput <login-name>` for the invoking uid.
7. Record the rule path, whether setup created the group, and the users it
   added in `/var/lib/wandpad/setup-state.json`.

The `uinput` group is deliberately not the `input` group: `input` also grants
read access to every physical keyboard. No rule is installed for
`/dev/input/event*`; the Host only writes to `/dev/uinput` and never reads
physical devices.

> **Security note.** Membership in the `uinput` group lets any process create
> virtual input devices that the compositor accepts like real hardware. That
> reaches every session on the machine, including the lock screen, so treat
> `uinput` as an input-injection privilege: add only accounts that may control
> this desktop.

Every step is checked before it runs, so running `wandpad setup` again is
safe. It stops at the first failure and leaves a clear message; completed
steps are skipped. The state file is written last, so a failed `usermod` never
claims a membership that was not added.

`wandpad setup --remove` reverses the record: it deletes the udev rule and
reloads udev, removes only the users setup added from the group, and deletes
the group only when it is empty. A group setup did not create is never
deleted. It is idempotent and runs directly when already root (the package
hooks do), otherwise through the usual `pkexec` path. Without a state file
(from an older setup), the fallback removes the rule only if its bytes are
still setup's, removes only the invoking user, and leaves the group when it
still has any member. The package pre-remove hooks call it before the binary
is deleted; see [Uninstall / rollback](#uninstall--rollback).

### The one-time re-login

Group membership is applied when a session starts. If setup actually added
you to the group, **log out and back in** (or reboot) before starting the
Host; a running session cannot see the new group. The instruction is printed
only when the `usermod` step changed membership, not on an idempotent re-run.
After applying the plan, setup re-probes `/dev/uinput` and reports the result
(writable, missing, or still denied) instead of assuming success.

Verify:

```sh
id -nG | grep -w uinput      # the group is in your current session
ls -l /dev/uinput            # crw-rw---- root uinput
```

Then run `wandpad` normally. On Wayland, `--input auto` selects uinput.

### Permission errors

If `/dev/uinput` cannot be opened, the Host says exactly what to do instead of
crashing or silently pretending input works:

```text
cannot create the Wandpad pointer device (/dev/uinput): permission denied.
Run `wandpad setup` (it creates the `uinput` group, installs the udev rule
for /dev/uinput and adds you to the group), then log out and back in so the
new group membership applies. Manual fix: `sudo modprobe uinput`, install the
rule shown above, `sudo groupadd --system uinput`,
`sudo usermod -aG uinput "$USER"`, then log out.
```

A missing node adds `sudo modprobe uinput` to the message. `/dev/uinput`
absent is usually the module not loaded or the `static_node` rule missing.

## Desktops

The same uinput devices are the intended path on GNOME, KDE Plasma and
wlroots. Only the pieces below were actually run in this project; the rest is
expected by design and still needs the manual checks.

- **GNOME (Wayland).** On Fedora 44 with GNOME Shell 50.6 the ignored smoke
  test created the virtual pointer, keyboard and media devices and two
  relative writes returned success, then removed the devices. That proves the
  kernel/uinput accepted the devices and writes; it does **not** prove that
  libinput or the compositor consumed the events or that a user saw pointer
  motion. No portal grant is needed by design for motion, buttons, scroll,
  keys or media.
- **KDE Plasma (Wayland).** The same uinput devices are the intended path.
  Not yet run by this project on a KDE host; see the manual checklist.
- **wlroots (Sway, etc.).** The same uinput devices are the intended path.
  Not yet run by this project on a wlroots host; see the manual checklist.
- **X11.** Unchanged: `--input auto` keeps XTest and the uinput devices are
  not created.
- **Windows.** Unchanged: SendInput; the Wayland module is not compiled into
  the Windows build.

### Lock screen and greeter

The intended design is that input reaches the **lock screen while the user
session is alive**, because the compositor keeps running libinput for that
session. This has **not been verified** by this project on GNOME, KDE or
Sway; see the manual checklist. The **login greeter** (`gdm`, `sddm`,
`greetd` before login) is a different, unauthenticated session and one of the
explicit non-goals of v1; it is unsupported.

## Text

On Wayland the Host types arbitrary Unicode by pasting through the system
clipboard: it writes the whole `text` Command to **both** the regular clipboard
and the primary selection, presses Shift+Insert through the virtual keyboard,
waits for the focused application to fetch the selection, and restores both
previous selections best effort. Both are needed because terminal emulators
(GNOME Terminal/VTE, GNOME Console, xterm) paste the primary selection on
Shift+Insert, while browsers and most other applications paste the regular
clipboard. GNOME and KDE fill both selections through the X11 (XWayland)
bridge, which needs no keyboard focus; without XWayland they fall back to the
regular `wl-copy`/`wl-paste` tools (`wl_data_device`), and each such call can
briefly blink the focused window because Mutter only lets the focused client
set the selection. Sway, Hyprland and other wlroots-like compositors use
`wlr-data-control`/`ext-data-control` in process (`wl-clipboard-rs`). uinput
still owns pointer motion, buttons, scroll, plain keys and media; the clipboard
is only a text injector (ADR-0001/0002, ADR-0009).

The Insert key is chosen over Ctrl+V because keycode 47 is `м` under a Russian
layout, so Ctrl+V is not the paste shortcut there. The dedicated Insert key is
`Insert` in every XKB layout, so the paste works without detecting or switching
the Host layout. The 150 ms settle window is a trade-off: restoring
immediately can race the application's clipboard request and paste the *old*
selection. A clipboard manager can still win the race and replace the
clipboard after Wandpad; that is documented and accepted (spec §13). Only a
valid UTF-8 selection is restored; invalid bytes are treated as unreadable
instead of being written back as replacement characters. A selection with no
text MIME (an image, a file list) or one that could not be read is left as the
pasted text rather than cleared: the Host never captured it, so it does not
write a guess back. An application that ignores Shift+Insert cannot receive
pasted text. The X11 bridge keeps the focus where it is: Mutter's XWayland
mirror takes and serves both selections inside the compositor, with no popup
and no focus change. The X11 adapter connects per operation and waits 40 ms
after taking a selection, so Mutter has published the new Wayland selection
before the paste keys arrive.

X11 and Windows do not use the clipboard: Windows sends UTF-16 code units
through `KEYEVENTF_UNICODE`, and X11 remaps a spare keycode to the character's
keysym for each press, restoring the original mapping afterwards (#11). Both
report `text_full: true` without a clipboard or portal, but only while the
backend's keyboard capability is usable: an X11 keymap that cannot carry
Wandpad's keys reports `text_full: false` and `unavailable`, because a `text`
Command would be rejected as `capability_denied`.

### Route selection

The route is selected from the desktop environment, not the build:

- **GNOME/KDE Wayland** use the regular clipboard when `wl-copy` and
  `wl-paste` are installed (the packages depend on `wl-clipboard`). No portal
  **Grant** is involved.
- **wlroots with data-control** uses the in-process clipboard. Without
  data-control it stays on layout keycodes with a logged warning and
  `text_full: false`.
- **GNOME/KDE without `wl-clipboard`** keep the RemoteDesktop portal fallback.
  Its `NotifyKeyboardKeysym` only finds keysyms that exist in the active XKB
  layout, so it cannot type mixed-script strings; `text_full` is therefore a
  best-effort claim on that fallback only.

The clipboard route is not a portal **Grant**: `text_full` is true while the
selected mechanism is usable. Logind's `LockedHint` suspends it while the
session is locked (`text_full: false`, layout keycodes) and unlock resumes the
same route without another probe. If the compositor restarts and the route is
lost, a background watcher re-probes it every few seconds and returns to
`clipboard` when it works again, so a Sway reload does not leave full text
false forever. The regular path probes with `wl-paste --list-types`, which does
not read the selection. No clipboard **Capability** is exposed to the Client:
text is still enforced under `keyboard`, and the wire capabilities are
unchanged.

### Grant and restore flow

- **Explicit grant.** The Host window shows the state, a banner on every page
  while full text is limited, and a single action button in the banner and on
  the Settings page: **Restore full text…** when a stored token exists,
  **Grant full text…** otherwise. Nothing opens the system dialog until the
  user clicks it. The explanation says that the grant allows typing
  Russian/English, accents and emoji into the focused application and that it
  is stored for next time.
- **No automatic open.** Startup only probes the portal (a proxy connection;
  it opens no dialog and creates no session). `SelectDevices`/`Start` are
  never called at boot. This is deliberate: no portal version or property
  guarantees a prompt-free `Start`. GNOME < 46 ignores restore tokens and
  asks again, and KDE may have lost the token (KDE bug 480235), so an
  automatic restore can raise a dialog on a desktop where the token no longer
  works. The user's click is the consent; if the token is valid the restore is
  silent, and if it is not, the dialog appears only because the user asked
  for a restore.
- **Silent restore.** After a successful grant the portal token is written to
  `$XDG_CONFIG_HOME/wandpad/text-restore-token` (mode `0600`, atomic
  replace). Clicking **Restore full text…** passes it to the portal without a
  dialog when it is still valid. GNOME 46+ persists it; KDE may lose it across
  reboots (KDE bug 480235) and GNOME < 46 may ask every session.
- **Stale versus transient failure.** A token the desktop rejects (denied or
  cancelled restore, or a session the desktop closes) is deleted, so
  "restore failed" cannot repeat forever with a dead token. A transient
  failure (portal down or the screen locked) keeps the token so the next
  click can still restore it.
- **Failure handling.** No portal, denied/cancelled dialog, a lost or closed
  session and a locked screen all set `text_full: false`, fall back to
  US-layout keycodes and explain the reason in the window and the log. The
  next grant replaces the token. The portal session's `Closed` signal is
  watched while the worker is idle, so a revocation is reported immediately
  instead of waiting for the next `text` Command to fail.

The state shown by the window and `wandpad status` is one of:

| State | Meaning | `text_full` |
| --- | --- | --- |
| `granted` | a working portal keyboard grant is active | `true` |
| `needs grant` | no token yet, or the user denied/cancelled | `false` |
| `restore failed` | a token existed but restore or the live session failed | `false` |
| `unavailable` | probing, no portal, or the screen is locked | `false` |
| `clipboard` | a Wayland clipboard route is usable (no grant) | `true` |

The portal states describe the fallback; `clipboard` is the preferred route on
GNOME, KDE and wlroots. The X11 and Windows backends show `native` and keep
`text_full: true` while their keyboard capability is usable; they never offer a
portal action. An unusable X11 keymap shows `unavailable` with a keyboard-mapping
notice instead. A clipboard Host shows `clipboard` and, if the clipboard
disappears mid-Session, `unavailable` with the clipboard reason; it never offers
a portal grant.

The grant policy is the only place that decides `text_full`; `StatusHandle`
stores the policy's value and the protocol reads that one live value at send
time. `hello_ok.text_full` is therefore live for every new Session, and a
Session that is already open receives `{"t":"text_full","v":bool}` whenever
the value flips (grant made, denied, lost, locked, unlocked). Until the
startup probe finishes, the state is `unavailable` (with a "checking" notice),
not `needs grant`, so the window never offers a Grant that cannot work. The
Client stores the live value; the keyboard's text field warns that only the
Host layout is available while it is false, and clears the warning when a
`text_full: true` update arrives (#11).

### Keysym mapping

The portal fallback sends each character as one keysym, press and release:
printable Latin-1 is the codepoint itself; everything else uses the XKB
keysym for the codepoint (the legacy `Cyrillic_*`/Greek/... keysym where X11
defines one, otherwise `0x0100_0000 | codepoint`); `\n`/`\r` use `XK_Return`,
`\t` uses `XK_Tab`, backspace and escape use their dedicated keysyms. The
legacy keysyms are what an XKB layout actually carries: a Unicode keysym for
`п` would not match `Cyrillic_pe` in a Russian layout and Mutter would drop
it. Mutter still only finds keysyms present in the current layout, which is
why the portal is a fallback rather than the main route. An emoji outside
the BMP is a single scalar and becomes a single keysym (no UTF-16 surrogate
halves). Combining marks are sent as their own keysym; the portal has no
compose engine, so a decomposed sequence arrives as base + mark instead of
being silently dropped. Text is compose-then-send, not live typing.

One `text` Command is capped at 1024 characters (`session::MAX_TEXT_CHARS`,
about two seconds at 2 ms per keysym); a longer frame is rejected with
`text_too_long` instead of stalling the ordered injection path for minutes.
Like `injection_failed`, that is a recoverable error frame: the Session stays
open so the user can shorten the text and send again.
Text and keys/buttons share that one path: a `text` Command is awaited before
anything queued after it is injected, and if the grant disappears while the
text waits, the layout fallback types it rather than dropping it.

On Wayland the fallback remains US-layout keycodes from the keyboard device.
Other Host layouts still return the visible "only the `us` layout" error until
the xkbcommon fallback slice. X11 and Windows do not use this
fallback for `text`: their backends type each character natively.

Key Commands carry evdev keycodes, so shortcuts and modifier combinations are
sent as ordinary press/release pairs. Media Commands use the consumer-control
device: play/pause, next, previous, volume up/down and mute.

### Code and tests

- `host/src/text/keysym.rs` — pure Unicode → keysym mapping.
- `host/src/text/policy.rs` — pure grant/denial/cancel/restore/lock state
  machine; the only place that decides `text_full`.
- `host/src/text/token.rs` — owner-only restore-token persistence.
- `host/src/text/controller.rs` — portal worker behind `PortalTransport`,
  with a fake portal used by the probe, grant → type → revoke and
  idle-closure tests. It publishes the policy's live value to `StatusHandle`.
- `host/src/text/portal.rs` — the `ashpd` adapter (Linux only). It asks for
  the keyboard device only, uses `PersistMode::ExplicitlyRevoked`, passes no
  parent-window identifier (the portal accepts the empty identifier; this is
  deliberate, so no `wayland-client` dependency enters the Host), and watches
  the session's `Closed` signal.
- `host/src/text/lock.rs` — logind `LockedHint` polling for the lock-screen
  fallback.
- `host/src/text/clipboard.rs` — the Wayland clipboard path: a pure
  compositor/route policy, restore decision and Shift+Insert order, a
  `Clipboard` seam with a fake that captures the regular clipboard and the
  primary selection separately, the `ClipboardInjector` over the uinput key
  path, and three adapters: X11/XWayland (no focus change), `wl-copy`/`wl-paste`
  (fallback) and `wl-clipboard-rs` data-control (wlroots). The real compositor
  probes are ignored tests: data-control is expected to fail on GNOME/KDE, the
  X11 one needs XWayland.
- `host/src/input/unicode.rs` — the pure Unicode → event plan shared by
  Windows (UTF-16 units, surrogate pairs) and X11 (keysyms); newlines become
  Return, tabs Tab and CRLF one Return. `windows_batches` puts every 128-record
  boundary between characters, so a surrogate pair is never split.
- `host/src/input/windows.rs` — `KEYEVENTF_UNICODE` typing, one `SendInput`
  call per planned batch.
- `host/src/input/x11.rs` — temporary remap of a fully unmapped keycode,
  press/release, restore even on failure; the XWayland probe is an ignored
  test that also checks the mapping was restored.
- `host/src/net.rs` — the one ordered injection path. It checks the live
  grant once per `text` Command, awaits portal typing before anything that
  follows, and falls back to layout keycodes on failure. It also pushes
  `text_full` updates to attached Sessions.

Layout-keycode routing lives in `host/src/input/wayland/backend.rs`; the
portal or clipboard injector is chosen by the injection worker, so the
Wayland backend's `text` there is always the configured layout (the fallback).
On X11 and Windows there
is no injector: the same worker hands `text` to the backend, which types
Unicode directly (and the fake backend records it). The backend selection and
`--input` behaviour are unchanged.

## Manual checks still needed

The Host window's own rows — native look, light/dark, accent, HiDPI, copy
actions, QR pairing, consent, takeover focus, Revoke, Start Host, close/reopen,
Quit, settings, autostart, full text and icon grouping — are in
[manual-linux-window.md](manual-linux-window.md). This list covers the input
and text backends underneath it.

The encoding, backend selection, EACCES mapping, setup plan, keysym policy,
token permissions and the fake-portal and fake-clipboard flows are automated.
The real portal fallback grant, the real GNOME/KDE clipboard paste and the real
wlroots paste still need a human on the named desktop:

- [ ] KDE Plasma 6 Wayland: pointer, all three buttons, vertical and
      horizontal wheel, a key combination, media keys.
- [ ] Sway/wlroots: the same list, plus a compositor restart with the Host
      still running.
- [ ] Sway/Hyprland clipboard text: type `Привет, hello 🎉` into a real
      application, confirm the mixed scripts and one emoji glyph arrive in
      order with RU and EN layouts active, and that the previous clipboard
      and primary selection text come back afterwards. `wandpad status` should
      say `clipboard` with `text_full: true`.
- [ ] Sway/Hyprland without data-control (for example a build without the
      protocol): confirm the startup warning, `text_full: false` and that
      layout keycodes still type.
- [ ] Sway/Hyprland clipboard race: with a clipboard manager running,
      confirm the documented best-effort restore and whether the manager
      wins; note it instead of treating it as a bug.
- [ ] GNOME 50 lock screen: move, click, type a password and unlock; confirm
      the greeter remains unsupported after logout.
- [ ] X11 regression: `--input auto` still chooses XTest and native X11
      clients move.
- [ ] X11 native text: type `Привет, hello 🎉` into a real X11 text editor,
      confirm the mixed scripts and one emoji glyph arrive in order, and that
      `xmodmap -pke` is unchanged afterwards. `wandpad status` should say
      `native` with `text_full: true`; an X11 keymap that fails the keyboard
      capability must instead say `unavailable` and `text_full: false`.
- [ ] Windows native text: type the same string into a Windows 10/11 text
      editor and confirm one emoji glyph; the Windows adapter has only
      compile-only evidence so far.
- [ ] Media keys in a real player (play/pause, next/previous, volume, mute).
- [ ] Pointer feel: the Client's acceleration plus desktop pointer
      acceleration can compound; record whether the absolute-tablet fallback
      mentioned in the spec is needed.
- [ ] Non-US Host layout: confirm the visible layout-keycode error in the
      fallback and that a portal grant still types the layout's characters.
- [ ] GNOME/KDE clipboard: focus a text editor, send mixed
      `Привет, мир! 🎉` from the Client, and confirm the whole string arrives
      under both EN and RU Host layouts; check both the previous clipboard and
      the previous primary selection are restored and `wandpad status` says
      `clipboard`. The focused field must not blink or lose its focus ring
      (with XWayland the bridge does not touch focus).
- [ ] Terminal paste: focus a terminal (GNOME Terminal/VTE, GNOME Console,
      xterm), send `echo Привет, hello` and confirm the command arrives.
      These paste the primary selection on Shift+Insert, so the Host fills it
      alongside the regular clipboard.
- [ ] Portal fallback: on a scratch system without `wl-clipboard`, click
      **Grant full text…**, approve the dialog, type a same-layout string and
      confirm `wandpad status` says `granted`; mixed scripts are expected to
      be dropped by Mutter's layout-bound keysym lookup.
- [ ] Portal restore (fallback): restart the Host, confirm no dialog appears at
      boot and `wandpad status` says `needs grant` with a **Restore full
      text…** action; click it and confirm it restores silently (`granted`
      without a dialog), then type again. Deny a fresh grant after deleting the
      token
      and confirm the banner + layout fallback. Also click restore with a
      revoked token, confirm the token file is gone and the state is
      `restore failed` rather than repeating the same failure forever.
- [ ] GNOME 50 revocation: after a grant, revoke the session (for example by
      ending it from the desktop or logging out of the portal session) while
      a Client is idle; confirm `text_full` flips without waiting for text.
- [ ] KDE Plasma 6 portal: the same grant/restore/deny checks, plus a reboot
      to observe the documented KDE re-prompt (KDE bug 480235).
- [ ] Lock screen with a grant: lock the session and confirm the window and
      `wandpad status` switch to `unavailable`, typing falls back, and unlock
      restores `granted` without another dialog.

A non-interactive reachability check is available (it does not open a
dialog):

```sh
cargo test -p wandpad --lib text::portal::tests::the_remote_desktop_portal_is_reachable -- --ignored
```

The real clipboard probe is ignored because it needs Sway/Hyprland; on this
GNOME development machine it fails by design (no data-control):

```sh
cargo test -p wandpad --lib text::clipboard::tests::the_real_clipboard_round_trips_text_and_restores_it -- --ignored
```

## Uninstall / rollback

This is the canonical rollback; `docs/linux.md` links here instead of
repeating it. The `.deb`, `.rpm` and Arch pre-remove hooks run the first
command automatically, before the binary is removed.

```sh
wandpad setup --remove     # or: sudo wandpad setup --remove
```

It reads `/var/lib/wandpad/setup-state.json` and reverses exactly what setup
recorded. If that file is missing (setup run by an older build, or removed by
hand), the conservative fallback is:

```sh
sudo rm -f /etc/udev/rules.d/60-wandpad-uinput.rules   # only if it is setup's rule
sudo udevadm control --reload-rules
sudo gpasswd -d "$USER" uinput                         # only the invoking user
sudo groupdel uinput                                   # only if empty
```

It never removes accounts that setup did not add and never deletes a
non-empty group. Log out and back in after changing membership.

## Verified on the development machine

2026-12-06, Fedora 44, GNOME Shell 50.6 on Wayland, `/dev/uinput` writable
through this machine's existing `uaccess` ACL:

- `cargo test -p wandpad --lib input::wayland -- --ignored` created the
  Wandpad pointer, keyboard and media devices, checked their sysfs entries,
  injected a harmless relative move (right then back) that the kernel
  accepted, dropped the backend and confirmed the sysfs entries were gone —
  passed.
- `wandpad setup --dry-run` printed the plan without invoking `pkexec` or
  changing anything.
- `cargo test --workspace` covers encoding (including rejected out-of-range
  key codes), backend/sink failures, fallback selection, EACCES mapping and
  setup-plan tests.
- `cargo test -p wandpad --lib text::portal::tests::the_remote_desktop_portal_is_reachable -- --ignored`
  passed on 2026-12-06: the `org.freedesktop.portal.RemoteDesktop` interface
  is reachable. This check only connects to the proxy; it does **not** open a
  dialog, create a session or grant anything, so the grant, keysym typing and
  restore rows below still need a human click.

Both live paths were exercised on this GNOME session. The X11 (XWayland)
adapter set, read back and restored both selections; the full injector offered
`Привет, hello 🎉` in the regular clipboard and PRIMARY, restored both previous
values, and pressed Shift+Insert, in 325 ms. The regular `wl-copy`/`wl-paste`
fallback was exercised the same way earlier. The fake-clipboard
flow (text → set → Shift+Insert → restore, failure → layout fallback with a
warning and `text_full: false`) is automated. The real paste into an
application, the portal fallback grant and the wlroots data-control route still
need a human; the real `wl-clipboard-rs` probe is the ignored test above and is
expected to fail on GNOME.

This is evidence that uinput accepted the devices and writes on this GNOME
machine. It is not evidence that libinput/the compositor consumed them, and
it says nothing about KDE, Sway or the lock screen. Those checklist rows and
the lock-screen row above are still open.

## Implementation notes

- `host/src/input/wayland/encoding.rs` is pure event encoding, tested on every
  platform.
- `host/src/input/wayland/backend.rs` is the `InputBackend` logic over an
  `EventSink`, tested with a recording/failing sink.
- `host/src/input/wayland/uinput.rs` is the thin real `/dev/uinput` writer
  using the MIT-licensed `evdev` crate. It creates three devices: Wandpad
  pointer, Wandpad keyboard and Wandpad media keys.
- `host/src/setup.rs` is the testable setup plan and the `pkexec` runner.
