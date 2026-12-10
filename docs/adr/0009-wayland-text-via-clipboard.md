# Wayland full text: paste through the clipboard

The RemoteDesktop portal's `NotifyKeyboardKeysym` is layout-bound in Mutter:
it searches the current XKB layout for the keysym and drops it with "No keycode
found for keyval" when the character is not in that layout. A Russian layout
carries the legacy `Cyrillic_*` keysyms, not the Unicode keysyms the portal path
was sending, and even with the right keysyms a Russian layout contains no Latin
letters. Mixed RU/EN/emoji text therefore cannot work through that path.

## Decision

On Wayland the Host pastes the whole `text` Command through the system
clipboard and presses **Shift+Insert** through the existing uinput keyboard:

- GNOME and KDE fill both selections through the X11 (XWayland) bridge, which
  needs no keyboard focus. Mutter's XWayland bridge mirrors X11
  `CLIPBOARD`/`PRIMARY` to and from Wayland.
- When XWayland is not running, GNOME and KDE fall back to the regular
  `wl-copy`/`wl-paste` tools (`wl_data_device`). On Mutter each such call briefly
  maps a 1×1 popup that steals focus (the core protocol only lets the focused
  client set the selection), so the focused window blinks; the X11 bridge is
  preferred wherever it is available.
- wlroots compositors keep the in-process data-control path
  (`wl-clipboard-rs`).
- Both the regular clipboard **and** the primary selection are set, and both
  previous values are read before the set and restored best effort after a
  150 ms settle window. Terminal emulators (GNOME Terminal/VTE, xterm) paste
  PRIMARY on Shift+Insert, while browsers paste the regular clipboard, so one
  keystroke needs both.
- Non-text and unreadable selections are left as the pasted text rather than
  replaced with a guess.
- Shift+Insert is used instead of Ctrl+V because keycode 47 is `м` under a
  Russian layout. The dedicated Insert key is `Insert` in every XKB layout.
- X11 and Windows are unchanged: temporary keysym remap and `SendInput`
  `KEYEVENTF_UNICODE`.

The RemoteDesktop portal keysym path remains only as a fallback when
`wl-clipboard` is not installed. Its `text_full` claim is best effort there;
the package depends on `wl-clipboard`, so normal installs use the clipboard.

## Consequences

- Mixed-script text and emoji work without detecting or switching the Host
  layout, and without a portal grant.
- Both selections are replaced while the paste runs; a clipboard manager can
  race the restore, and an application that ignores Shift+Insert cannot receive
  pasted text.
- The X11 bridge is a Wayland-desktop detail, not an X11 session: on X11 the
  Host still types natively with keysyms. Without XWayland the fallback keeps
  working but each `wl-copy`/`wl-paste` call can blink the focused window. A compositor without primary-selection support (older wlroots
  data-control) still gets the regular clipboard, and its terminal then keeps
  the old primary.
- `wl-clipboard` becomes a runtime dependency on Linux.
- The existing logind lock watch suspends the clipboard route at the lock
  screen; the bounded re-probe recovers it after a compositor restart.
