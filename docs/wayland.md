# Wayland input through uinput

On Wayland the Host injects pointer motion, buttons, scroll, keys and media
keys through virtual input devices created with `/dev/uinput`. One code path
is intended to serve GNOME, KDE Plasma and wlroots compositors such as Sway:
the devices should appear to the compositor like any other pointer, keyboard
or consumer-control device. There is no root daemon, no ydotool dependency and
no per-event IPC.

The Host uses uinput only for input. Text is a separate problem: full Unicode
through the RemoteDesktop portal (GNOME/KDE) or the clipboard (wlroots) is
#14/#15. This slice can type with layout keycodes only; see
[Text](#text) below.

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
seven separate prompts. The login name comes from the passwd entry behind the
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
steps are skipped.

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
rule from docs/wayland.md, `sudo groupadd --system uinput`,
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

The `text` Command currently uses US-layout keycodes from the `keyboard`
device. Letters, digits, ASCII punctuation, space, tab and newline work when
the Host layout is `us`. The backend validates the whole string first, so an
unsupported character does not type half of it. Other Host layouts and full
Unicode return a visible error and are #14/#15 work. `hello_ok.text_full`
stays `false`, which is the truthful capability for this slice.

Key Commands carry evdev keycodes, so shortcuts and modifier combinations are
sent as ordinary press/release pairs. Media Commands use the consumer-control
device: play/pause, next, previous, volume up/down and mute.

## Manual checks still needed

The encoding, backend selection, EACCES mapping, setup plan and the real
GNOME 50 device smoke are automated or were run on the development machine.
These still need a human on the named desktop:

- [ ] KDE Plasma 6 Wayland: pointer, all three buttons, vertical and
      horizontal wheel, a key combination, media keys.
- [ ] Sway/wlroots: the same list, plus a compositor restart with the Host
      still running.
- [ ] GNOME 50 lock screen: move, click, type a password and unlock; confirm
      the greeter remains unsupported after logout.
- [ ] X11 regression: `--input auto` still chooses XTest and native X11
      clients move.
- [ ] Media keys in a real player (play/pause, next/previous, volume, mute).
- [ ] Pointer feel: the Client's acceleration plus desktop pointer
      acceleration can compound; record whether the absolute-tablet fallback
      mentioned in the spec is needed.
- [ ] Non-US Host layout: confirm the visible text error and document the
      workaround (switch the Host layout to `us` until #14/#15).

## Uninstall / rollback

```sh
sudo rm /etc/udev/rules.d/60-wandpad-uinput.rules
sudo udevadm control --reload-rules
sudo gpasswd -d "$USER" uinput
sudo groupdel uinput          # only if nothing else uses it
```

Log out and back in after changing membership.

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
