# Wandpad

Wandpad turns an Android phone into a wireless **Pad**, keyboard and media remote for a computer on the local network.

## Language

**Host**:
The server side running on a controlled computer: the headless **Host core** plus the optional **Host window** — WinUI 3 on Windows, GTK4/libadwaita (`wandpad-window`) on Linux. Both run as the same OS user and are one product; the window is not the Host.
_Avoid_: Server, device, desktop, daemon

**Client**:
The Android app used to control a **Host**.
_Avoid_: Remote, phone, device

**Host core**:
The headless **Host** process. It owns the listener, the single-instance lock, the tray, notifications and the lifetime of the **Host window**: it starts the window when one is asked for and focuses an existing one.
_Avoid_: Server, daemon, backend

**Host window**:
The optional window where the person at the **Host** sees its state and answers the two consent questions: allowing a **Pairing** and allowing a **Takeover**. On Windows it is a self-contained WinUI 3 process (`window\Wandpad.HostWindow.exe`); on Linux it is a separate GTK4/libadwaita process (`wandpad-window`) over the same local channel. It is not the **Host**: closing it never stops the Host, which keeps listening and keeps the live **Session**, and a crashed window costs no control.
_Avoid_: Host, GUI, control panel, tray, frontend

**Bridge**:
The **Host window**'s one connection to the **Host** core's local channel. It performs the version handshake, subscribes to the **Snapshot** and **Deltas**, and sends the window's Disconnect and Quit commands. It is not a proxy for the phone protocol.
_Avoid_: Client (reserved for the Android app), API, socket

**Snapshot** / **Delta**:
A complete projection of **Host** state sent when a window subscribes or resyncs, and a revisioned replacement of one section sent afterwards. The window replaces its whole state on a **Snapshot**. One refresh stamps all of its **Deltas** with the same revision, so the window applies the whole batch and drops only a **Delta** strictly older than the last applied one.
_Avoid_: State dump, event, update

**Pairing**:
The persisted trust relationship between one **Client** and one **Host**: the identities both sides remember, the granted **Capabilities**, and a display name. Created once and reused by every **Session**.
_Avoid_: Connection, bond, pairing code

**Session**:
One live control connection inside a **Pairing**.
_Avoid_: Connection (when a live control link is meant)

**Takeover**:
The confirmed replacement of a live **Session** by another **Client** of the same **Host**. It never bypasses the **Pairing** HMAC proof and never happens without the person at the Host window choosing Allow; a reconnect from the same **Pairing** supersedes its own stale **Session** instead.
_Avoid_: Steal, switch, kick

**Command**:
A single input action sent from a **Client** to a **Host**: pointer motion, button, scroll, key, text or media action.
_Avoid_: Event, message

**Pad**:
The touch surface in the **Client** that turns gestures into **Commands**.
_Avoid_: Touchpad, trackpad

**Capability**:
A category of **Commands** a **Pairing** is allowed to send: mouse, keyboard, media. Clipboard is a separate future **Capability**.
_Avoid_: Permission (reserved for Android OS permissions)

**Grant**:
The desktop portal's consent that lets the **Host** type arbitrary Unicode text on GNOME/KDE Wayland. It belongs to the desktop, can be denied, revoked or suspended by the lock screen at any time, and is represented on the wire by `text_full`. A wlroots compositor (Sway, Hyprland, …) needs no **Grant**: its data-control clipboard is a usable text route, not a portal consent, and `text_full` is true while that route is usable. X11 and Windows need no **Grant** either: their **Input backend** types Unicode natively. A Grant is not a **Capability**.
_Avoid_: Permission, access right, authorization

**Restore token**:
An opaque string the portal issues with a **Grant** so a later start can restore it. The **Host** stores it owner-only beside its config and only uses it after the user asks to restore.
_Avoid_: Cookie, secret, key

**text_full**:
The live protocol value saying whether the **Host** can type arbitrary Unicode right now. It is true while a **Grant** is active on GNOME/KDE Wayland or the wlroots clipboard is usable, and on X11/Windows when the **Input backend** can type natively (keysym remap or `KEYEVENTF_UNICODE`). False means only layout-mapped keycodes are available and the Session keeps working.
_Avoid_: Unicode mode, full keyboard, text permission

**Host identity** / **Fingerprint**:
The SHA-256 digest of the Host's self-signed certificate's SubjectPublicKeyInfo, shown as colon-separated uppercase hex. The **Client** pins it and refuses any other certificate.
_Avoid_: Thumbprint, key hash, checksum.

**Input backend**:
The **Host** component that realizes **Commands** as operating-system input for one platform.
_Avoid_: Injector, driver, emulator
