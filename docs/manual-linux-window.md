# Manual matrix: the Linux Host window

The GTK4/libadwaita Host window is checked by a person on real desktops. The
automated suite covers the GTK-free bridge, state, dialog lane and view models,
and an Xvfb `--self-test` proves the binary links and presents a window, but it
cannot see the desktop's theme, scaling, compositor focus policy or a real
phone. This file is that checklist for **Ubuntu GNOME Wayland**, **Fedora GNOME
Wayland**, **KDE Plasma Wayland** and **X11**.

Run it against a release build (or the tagged package) and record what you
observed, not just "pass". Install and package details are in
[linux.md](linux.md); the input and text backends underneath are in
[wayland.md](wayland.md).

## Prerequisites

- A desktop in one of the four target environments. Record the distribution,
  version, desktop version and session type (`echo "$XDG_SESSION_TYPE"
  "$XDG_CURRENT_DESKTOP"`).
- The pinned Rust toolchain (`rustup show`), `pkg-config` and the GTK 4.6 /
  libadwaita 1.1 development packages to build from source: on Ubuntu 22.04,
  `sudo apt install build-essential pkg-config libgtk-4-dev libadwaita-1-dev`.
- `wandpad setup` completed once and a fresh login, so `/dev/uinput` is
  writable: `id -nG | grep -w uinput` and `ls -l /dev/uinput`.
- At least one Android phone with the Client and the same LAN as the Host, and
  a **second** paired phone for the takeover rows. Manual pairing needs the
  address and six-digit code, so no camera is strictly required; the QR rows
  need one.
- A way to run commands beside the window: a terminal for `wandpad status`,
  `wandpad pair`, `systemctl --user` and `pgrep`.
- Network access from the phone to the Host port (default 17321). A firewall
  must allow it.
- If the machine has real Pairings, back up `~/.config/wandpad/` before the
  run. Revoke test Pairings afterwards.

The rows change configuration, the login entry and Pairings. Use a spare
desktop or VM where possible; do not treat a failed row on a machine with
non-default GTK settings as a product failure without repeating it on a clean
profile.

## Build and run

### Release build

From the repository root:

```sh
cargo build --release --locked
(cd linux/window && cargo build --release --locked)
./target/release/wandpad          # starts the core and opens the window
```

Both binaries land side by side: `target/release/wandpad` and
`target/release/wandpad-window`. The core resolves the sibling window, so no
environment variable is needed. To open the window without a core (it will
offer **Start Host**), run `./target/release/wandpad-window`.

A packaged install is equivalent: `/usr/bin/wandpad` and
`/usr/bin/wandpad-window`, started from the desktop entry or a terminal.

### Debug build

```sh
cargo build
(cd linux/window && cargo build)
./target/debug/wandpad
```

The debug binaries are `target/debug/wandpad` and
`target/debug/wandpad-window`.

`WANDPAD_INSTANCE_NAME` selects a separate local-channel socket; set the same
value for the core, the window and every CLI call when you want a second
isolated instance. `WANDPAD_CORE_EXE` and `WANDPAD_WINDOW_EXE` point the halves
at each other during development. Neither is needed for the normal layout.

## Recording results

Give every row one verdict:

| Verdict | Meaning |
| --- | --- |
| **PASS** | Observed exactly as described. |
| **FAIL** | Observed differently; paste the error, screenshot or `xprop` output in Notes. |
| **BLOCKED** | Could not run the row (no second phone, no tray host); say what was missing. |
| **N/A** | The row cannot apply here (for example a GNOME session without a tray icon). |

At the top of the results table, record the environment once:

```text
Distro / version:
Desktop / version:
Session type (Wayland/X11):
GTK / libadwaita (pkg-config --modversion gtk4 libadwaita-1):
Scaling used:
Core / window version (About):
Tester / date:
```

Fill one results table per environment. A row is evidence only after it has
been run on that environment.

## Checks

### A. Appearance

| ID | Check | How to observe |
| --- | --- | --- |
| A1 | Light/dark follows the desktop live | Open all four pages. Switch the desktop to dark and back to light while the window stays open. Expected: header bar, page background, text, banners, rows and dialogs follow without a restart; no page keeps the old palette. Switch while a consent dialog is open too. |
| A2 | Accent behaviour is honest | Change the desktop accent colour (GNOME 47+ Appearance, KDE System Settings → Colours). Expected: selection, focus rings and `.suggested-action` buttons keep Adwaita's accent. Adw 1.1 has **no system accent API**, so a custom GNOME or KDE accent is not expected to reach the window. Record what changed; this is a known limitation, not a failure. Never expect a hardcoded blue to override the theme. |
| A3 | 125% scaling | Enable 125% (GNOME fractional scaling or KDE display scale). Open every page and the About dialog. Expected: text, rows, the six-digit code, the manual address and the buttons fit; nothing is clipped; the QR is still square and scannable. |
| A4 | 150% and 200% scaling | Repeat at 150% and 200%. Expected: the same, with no overlapping or cut-off controls. Check the window at its minimum size too (drag it as small as it goes). |
| A5 | Two monitors with different scaling | Drag the open window between a 100% and a 150%/200% monitor. Expected: content reflows once, text and QR stay sharp, dialogs remain usable. |
| A6 | QR contrast on a dark desktop | With dark mode on, observe the QR. Expected: black modules on a white card with a quiet zone, not an inverted or translucent code. Scan it. |

### B. Status, fingerprint and copy

| ID | Check | How to observe |
| --- | --- | --- |
| B1 | Status is live | Open **Status**. Observe the listener row, Host fingerprint, Session and full-text state. Pair and connect a phone: the Session row updates without pressing anything. Disconnect: it returns to idle. |
| B2 | Fingerprint matches the CLI | Click **Copy** beside the fingerprint, paste into a terminal, and compare with `wandpad status` and with the phone's pinned fingerprint. Expected: identical, colon-separated uppercase hex. |
| B3 | Manual address is copyable | On **Pair**, create a code and click **Copy address**. Paste it. Expected: `host:port` with the same port the listener shows, and the six-digit code stays visible beside it. |
| B4 | Config warning and `--port` override are visible | Start the core as `./target/release/wandpad --port 17399`. Expected: the window shows a **Port override** row saying this run uses `--port` and the change is not written to config. Quit, corrupt `config.toml` (keep a copy) and start again: a configuration warning banner is visible and the Host still starts with defaults. Restore the file afterwards. |

### C. Pairing

| ID | Check | How to observe |
| --- | --- | --- |
| C1 | QR is readable from the camera | **Pair** → **Create 6-digit code**. Point the phone camera at the code and open the Client's QR path. Expected: the payload opens the Client, the host/port/fingerprint are accepted, and the six-digit code on the phone matches the Host. |
| C2 | Manual pairing works without a camera | Deny camera permission or choose manual entry. Enter the copied address and the six-digit code. Expected: the Host shows the consent dialog and, after Allow, the phone is paired and connected. |
| C3 | Pairing consent appears from every page | With a live offer, start a pairing request from the phone while the window shows **Status**, then repeat from **Pair**, **Clients** and **Settings**. Expected: the modal consent dialog appears above whichever page is open, names the phone and its remote address, and the page is not changed. |
| C4 | Allow and Deny with a reason | Allow one request: the Client is stored and the Session starts. Request again; change the reason entry to a sentence (for example `the Host is at lunch`) and press **Deny**. Expected: the phone shows that sentence, nothing is stored, and a fresh offer still works. Clear the entry and Deny again: the phone receives the default refusal. |
| C5 | Offer lifecycle | Observe **Expires in N s** counting down from 120. Press **New code**: the old code stops working and a new code and countdown appear. Press **Cancel**: the offer disappears and the phone can no longer pair with it. Let an offer expire: the page returns to the empty state and the phone is told the offer expired. |
| C6 | Pairing part way through a dialog | While a Revoke confirmation or About is open, request a Pairing from the phone. Expected: the new request waits and appears (once) after the open dialog closes; it does not stack a second modal. |

### D. Takeover

Requires two paired phones.

| ID | Check | How to observe |
| --- | --- | --- |
| D1 | Takeover consent names both phones | Connect phone A. From phone B request a takeover. Expected: a modal names B as the requester, A as the current Client, the remote address and the 30-second decision window. |
| D2 | Deny leaves the Session untouched | Press **Deny**. Expected: phone A keeps controlling the computer, phone B is told it was denied, and no Session changes. |
| D3 | Allow evicts with a reason | Request again and press **Allow**. Expected: phone A's Session ends with a visible reason, phone B becomes the active Session, and the Clients/Status rows update. |
| D4 | No-focus raise is best effort | Close the window (or minimize it), focus a text editor and type, then request a takeover from phone B. Expected: the core starts a window with `--no-focus`, or the running window calls `unminimize()` and `set_visible(true)` without `present()`; the consent dialog appears **without taking keyboard focus from the editor where the compositor allows it**. Record exactly what GNOME/KDE did: restored and raised without focus, appeared behind, only urgent, or not raised. A compositor that refuses is a documented limitation, not a failure. |
| D5 | Notification when no window is visible | With the window closed or minimized, request a takeover. Expected: a desktop notification announces the request when no visible window reported `window_visible`; if the window is open, mapped and not minimized, there is no extra notification. Visibility means mapped **and** not minimized; on Wayland the compositor may not expose the minimized state, so record what the session reported. |

### E. Clients and Revoke

| ID | Check | How to observe |
| --- | --- | --- |
| E1 | Clients list is truthful | Open **Clients**. Expected: every Pairing has a name, capabilities (mouse/keyboard/media) and a live connected/paired state. The empty state says no Clients are paired and explains they appear after pairing. No secret is shown anywhere; only the Pairing id. |
| E2 | Revoke asks first and Cancel changes nothing | Press **Revoke** on a connected Pairing. Expected: a warning names the phone, explains that it must pair again and that future Sessions are cut off, and offers **Cancel** and **Remove**. Press Cancel: nothing changes and the Session keeps working. |
| E3 | Revoke removes the Pairing | Press Revoke → **Remove**. Expected: the Pairing leaves the list, its live Session ends, the phone's next connect is refused, and the Clients page shows the empty state or the remaining Pairings. |
| E4 | Revoke confirmation shares the dialog lane | Open Revoke, then request a Pairing or takeover from a phone. Expected: the consent waits behind the confirmation; only one modal is visible at a time. |

### F. Window lifetime and reopening

| ID | Check | How to observe |
| --- | --- | --- |
| F1 | Start Host after the core stops | Start the core in a terminal, open the window, create a pairing offer and connect a phone, then stop the core from that terminal (Ctrl+C, or `kill` it). Expected: the window stays open, shows the connection bar (**Host has stopped**) and a **Start Host** button. Status details are hidden, and Pair, Clients and Settings return to their empty/default values: no countdown, Pairing request, takeover, saved Client or accepted setting from the dead core remains. Any open consent dialog closes without a decision. Click **Start Host**: the core starts, the window reconnects and the values are live again. |
| F2 | Closing the window leaves the Host alive | With a phone Session live, close the window. Expected: the window process exits; the phone keeps controlling the computer; `wandpad status` still reports a running Host; the tray icon stays where a tray exists. |
| F3 | Tray Open reopens the window | With the window closed, use the tray's **Open** (KDE, XFCE, Ubuntu GNOME with AppIndicator). Expected: one window opens with live state and asks for focus, which the compositor may grant or refuse on Wayland. On plain GNOME record **N/A** (no tray) and use F4/F5. |
| F4 | Second launch reopens the window | Run `./target/release/wandpad` again. Expected: no second core starts, the window opens or is focused, and live state returns. |
| F5 | `wandpad pair` opens the Pair page | With the window closed, run `./target/release/wandpad pair`. Expected: the window opens on **Pair** and a code can be created immediately. |
| F6 | Disconnect versus Quit | With a Session live, press the header **Disconnect**. Expected: only the Session ends and the Host keeps listening. Reconnect works. Resize the window, then choose **Quit** from the menu. Expected: the resized width and height are written to `window.toml`, the core stops, the window closes, the tray disappears and `wandpad status` prints `not running`. Reopen the window and check it returns at the resized size. |
| F7 | A pending Pairing survives reopening | Close the window, then request a Pairing from a phone. Expected: no window starts by itself for a Pairing (only a takeover raises one); the request waits while its offer is valid. Reopen within 120 s with `wandpad pair` or a second launch: the consent dialog appears from the snapshot, naming the phone. If the offer expires first, the phone is refused and nothing is stored. |

### G. Settings

| ID | Check | How to observe |
| --- | --- | --- |
| G1 | Port change is restart-required | On **Settings**, change **Listener port** to another free port (for example 17322). Expected: the value is echoed by the core, the port detail says the change takes effect after restarting the Host (the **Status** page also shows a **Restart required** row), and **Live listener** still shows the old bound port. Quit, start Wandpad again: the listener is on the new port, the restart note is gone, and the phone can connect after updating the address. |
| G2 | Live port and saved port are distinguishable | With a phone connected, change the port again without restarting. Expected: the live port stays visible while the saved port is marked restart-required; the Session is not dropped just by saving the value. |
| G3 | Pointer sensitivity persists | Drag **Pointer sensitivity** between 0.1 and 3.0. Expected: the value is sent after a short pause and echoed; restart and it is still there. Judge the feel on the phone and record it, not just the number. |
| G4 | Layout choice persists | Choose a different **Host layout** (us, uk, de, fr, es, ru, se), restart, and confirm the same value. Expected: the choice survives and is shown, not reset to us. |
| G5 | An unknown layout is shown, not blanked | Quit the Host. Edit `~/.config/wandpad/config.toml` and set `host_layout = "zz"` (a valid short lower-case name this build does not know). Start Wandpad and open Settings. Expected: **Host layout** shows `zz` as the selected value and keeps it selectable; the row is never blank and does not silently fall back to us. Restore the previous value afterwards. |
| G6 | Autostart applies and settles | Toggle **Start with the login session** on. Expected: **Autostart** shows **Applying the login entry…** with a spinner, then **Autostart is on and takes effect at the next login.** `systemctl --user is-enabled wandpad.service` says `enabled`. Toggle off: it settles to off and the unit is disabled. The checkbox is not left half-applied. |
| G7 | Autostart failure is visible and reverts | Quit the Host. Put a fake `systemctl` first on `PATH` that exits non-zero for every call, start Wandpad from that shell, and toggle autostart on. Expected: **Autostart was not changed** shows the error, the switch reverts, and the app does not claim success. Remove the fake `systemctl` afterwards. |
| G8 | Start-minimized at login | Toggle **Window at login** on, Quit, then start `./target/release/wandpad` normally. Expected: this launch starts the core and tray without a window; `wandpad status` reports running; `wandpad pair` or a second launch opens the window. Turn it off again and confirm a normal launch shows the window. |
| G9 | Settings failures are visible | Make `~/.config/wandpad` read-only (or fill the disk in a scratch VM), change a setting, and observe. Expected: a **Setting not saved** row with the error appears; the window does not silently show a value the core did not keep. Restore permissions. |

### H. Full text

| ID | Check | How to observe |
| --- | --- | --- |
| H1 | Clipboard route is the default | On GNOME/KDE start the Host and run `wandpad status`. Expected: it ends with `full text clipboard`, and there is no Grant/Restore banner. Settings shows the clipboard state. With XWayland the log says `full text through the XWayland clipboard`. |
| H2 | Mixed Russian, English and emoji | Focus a text editor and send `Привет, hello 🎉` from the Client's **Text** field. Expected: the whole string appears in order; no layout switch, no portal dialog and no blink of the focused field. |
| H3 | Paste works under a Russian layout | Switch the Host to the Russian layout (for example Super+Space), focus a text field, and send `Привет, hello`. Expected: both scripts arrive, because Shift+Insert is layout-independent. |
| H4 | Terminals paste the text | Focus a terminal that pastes the primary selection on Shift+Insert (GNOME Terminal/VTE, GNOME Console, xterm), send `echo Привет, hello 🎉`, and press Enter. Expected: the command arrives in full; the Host fills the primary selection as well as the clipboard for this reason. |
| H5 | The previous selections are restored | Copy or select a known text in another application, send a Wandpad text Command, then paste manually. Expected: the previous clipboard and primary selection are back (best effort); an image or other non-text selection is left as the Wandpad text rather than cleared. |
| H6 | Lock screen suspends text | Lock the session and send text from the Client. Expected: the Host falls back to layout keycodes and `wandpad status` reports `full text unavailable` while locked; unlock returns to `clipboard`. |
| H7 | Portal fallback is truthful | On a scratch GNOME/KDE system without `wl-clipboard`, start the Host. Expected: the Grant/Restore banner appears, the portal keysym path is used, and mixed-script text is limited to characters in the current layout. Reinstall `wl-clipboard` to return to the clipboard route. |
| H8 | X11 has no clipboard action | Repeat H1 on X11. Expected: the state is `native` with `wandpad status` ending in `full text native` and no Grant/Restore action; typing Unicode works through the native keysym path. Record a keymap that cannot carry the keys as `unavailable` with `full text unavailable`, if you can construct one. |

### I. Desktop integration

| ID | Check | How to observe |
| --- | --- | --- |
| I1 | One icon and one name | Open the window. Look at the dock/taskbar, Alt+Tab and the window title. Expected: one **Wandpad** entry with the Wandpad icon, not a second generic entry named `wandpad-window`. |
| I2 | Desktop entry identity | Run `grep -E '^(Exec|Icon|StartupWMClass)=' /usr/share/applications/dev.wandpad.Host.desktop`. Expected: `Exec=wandpad`, `Icon=wandpad`, `StartupWMClass=dev.wandpad.Host`. On Wayland the application id is `dev.wandpad.Host`; on X11 run `xprop WM_CLASS`, click the window, and record the exact pair. If the dock shows a duplicate entry, record the `xprop` output as a failure. |
| I3 | Icons group under Wandpad | Confirm `/usr/share/icons/hicolor/{scalable,256x256}/apps/` has `wandpad.svg`/`wandpad.png` and the entry uses `Icon=wandpad`. Expected: no separate `dev.wandpad.Host` icon is required and both the launcher and the window use the Wandpad identity. |

### J. Dialog lane

| ID | Check | How to observe |
| --- | --- | --- |
| J1 | One modal at a time | Open About, then request a Pairing: the consent waits. Open Revoke, then request a takeover: the takeover waits. Expected: exactly one modal is visible; nothing stacks or is dismissed by the new request. |
| J2 | Closing a modal is the safe answer | Press Escape or the dialog close button on a pairing consent, a takeover consent and a Revoke confirmation. Expected: pairing and takeover count as **Deny** (with the entered or default reason), Revoke counts as **Cancel**, and nothing is accidentally approved. |
| J3 | A vanished request closes without a decision | Let an offer expire while its consent dialog is open, or let a pending takeover time out. Expected: the dialog closes without sending a stale Allow/Deny, and the page reflects the core's state. |

### K. Keyboard and screen reader (recommended)

The automated suite cannot check this; run it at least on GNOME and KDE.

| ID | Check | How to observe |
| --- | --- | --- |
| K1 | Keyboard-only pass | With the mouse untouched, use Tab/Shift+Tab, arrows, Space and Enter on every page, the header buttons and each dialog. Expected: focus is always visible, every action is reachable, dialogs trap focus and return it, and no action needs a pointer. |
| K2 | Screen reader on Status and consent | Turn on Orca. Expected: it announces the page name, listener port and state, fingerprint, Session and full-text state; **Copy** has a name; the consent dialog announces the requester, the current Session and both buttons. |
| K3 | QR has a text alternative | With a screen reader, open **Pair**. Expected: the QR is announced as a QR code and the manual address and six-digit code are readable as text, so pairing is possible without sight. |

## Results

Copy this table for each environment and fill every row. `P` = PASS,
`F` = FAIL, `B` = BLOCKED, `N/A` = not applicable.

| ID | Verdict | Notes (what you observed, screenshot/log path) |
| --- | --- | --- |
| A1 | | |
| A2 | | |
| A3 | | |
| A4 | | |
| A5 | | |
| A6 | | |
| B1 | | |
| B2 | | |
| B3 | | |
| B4 | | |
| C1 | | |
| C2 | | |
| C3 | | |
| C4 | | |
| C5 | | |
| C6 | | |
| D1 | | |
| D2 | | |
| D3 | | |
| D4 | | |
| D5 | | |
| E1 | | |
| E2 | | |
| E3 | | |
| E4 | | |
| F1 | | |
| F2 | | |
| F3 | | |
| F4 | | |
| F5 | | |
| F6 | | |
| F7 | | |
| G1 | | |
| G2 | | |
| G3 | | |
| G4 | | |
| G5 | | |
| G6 | | |
| G7 | | |
| G8 | | |
| G9 | | |
| H1 | | |
| H2 | | |
| H3 | | |
| H4 | | |
| H5 | | |
| H6 | | |
| H7 | | |
| H8 | | |
| I1 | | |
| I2 | | |
| I3 | | |
| J1 | | |
| J2 | | |
| J3 | | |
| K1 | | |
| K2 | | |
| K3 | | |

## Known limitations: record, do not fail

- **No system accent colour.** Adw 1.1 has no accent API. The window uses
  Adwaita's accent for selection, focus and suggested actions; GNOME 47+ and
  KDE accent choices do not reach it. Record the observation under A2.
- **No window placement.** Wayland forbids client-side placement, so the
  window restores size only, never position, on Wayland or X11.
- **Focus raising is compositor policy.** The no-focus path asks GTK to
  `unminimize()` a minimized window and `set_visible(true)` a hidden one, and
  never calls `present()`. Whether the compositor restores, raises, marks
  urgent or leaves it behind is up to GNOME or KDE. The notification is the
  backstop. Record what happened under D4.
- **Minimized visibility is best effort.** `window_visible` is true only while
  the window is mapped and not minimized. GTK reads `ToplevelState::MINIMIZED`
  from the surface; Wayland may not expose that state, in which case a
  minimized-but-mapped window can still report visible. Record the session
  behaviour under D5 rather than promising a notification.
- **No tray on plain GNOME.** GNOME without AppIndicator has no tray icon;
  F3 is N/A there and reopening is by second launch or `wandpad pair`.
- **Adw 1.1 widget set.** `AdwBanner`, `AdwToolbarView` and
  `AdwMessageDialog` do not exist at the baseline; the full-text banner and
  the dialogs are composed from stable widgets. Judge behaviour, not the
  availability of a newer Adw widget.
- **A KDE user sees a GTK application.** Breeze-GTK does not re-theme
  libadwaita. This is the accepted cost of one Linux frontend (ADR-0008), so
  do not fail A1/A2 merely because the controls are Adwaita-shaped.
