> **Superseded for GNOME/KDE by [ADR-0009](0009-wayland-text-via-clipboard.md).**
> Mutter's `NotifyKeyboardKeysym` only finds keysyms present in the current XKB
> layout, so the portal cannot type mixed-script text. The Host now pastes
> through the regular clipboard; the portal remains only a fallback when
> `wl-clipboard` is missing.

# Wayland text: portal keysyms, wlroots clipboard, keycodes as fallback

Typing mixed-script strings is a v1 requirement on GNOME and KDE. uinput only delivers keycodes, and GNOME implements neither `wlr-data-control` nor `ext-data-control`, so a background Host cannot use the clipboard there. For GNOME and KDE the Host opens a RemoteDesktop portal session with keyboard access (`ashpd`) and sends each character as a keysym: the codepoint itself for Latin-1, `0x01000000 | codepoint` otherwise, press then release. On wlroots it sets the clipboard through data-control and sends Ctrl+V, restoring the previous clipboard best effort; that clipboard route is a separate usable mechanism, not a portal **Grant**, and `text_full` is true while it is usable. uinput stays in charge of pointer motion, buttons, media and plain keycodes; the portal is only a text injector. If the portal is denied, unavailable, or blocked at the lock screen, the Host falls back to xkbcommon keycode + Shift mapping for the configured Host layout and shows a warning that mixed-script text is unavailable.

Consent is requested explicitly from the Host window, never as a surprise dialog; the restore token is stored and restored silently at startup, and a banner offers to re-grant when that fails. Windows and X11 are unchanged: SendInput `KEYEVENTF_UNICODE` and temporary keysym remapping give arbitrary Unicode without the portal.

**Considered Options**: layout-mapped keycodes only (no mixed strings); clipboard on GNOME (impossible without a portal); the RemoteDesktop Clipboard portal instead of keysyms (newer, less predictable, clobbers the clipboard); using the portal for all input (D-Bus pointer motion, no lock screen; rejected); `zwp_virtual_keyboard` with a custom keymap on wlroots (full Unicode without the clipboard, but another Wayland backend; deferred).

**Consequences**: two new dependencies (`ashpd`, `wl-clipboard-rs`); on GNOME 46+ consent persists, while KDE can lose the restore token across reboots (KDE bug 480235) and GNOME < 46 asks every session; the portal is likely unavailable at the lock screen; per-character D-Bus calls suit compose-then-send, not live typing; the wlroots clipboard is restored best effort, is suspended at the lock screen, and needs a bounded data-control re-probe to recover after a compositor restart; the Client must surface whether the Host has full text or fallback.
