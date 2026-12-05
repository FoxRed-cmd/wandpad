# Wandpad

Wandpad turns an Android phone into a wireless **Pad**, keyboard and media remote for a computer on the local network.

## Language

**Host**:
The server process running on a controlled computer.
_Avoid_: Server, device, desktop

**Client**:
The Android app used to control a **Host**.
_Avoid_: Remote, phone, device

**Pairing**:
The persisted trust relationship between one **Client** and one **Host**: the identities both sides remember, the granted **Capabilities**, and a display name. Created once and reused by every **Session**.
_Avoid_: Connection, bond, pairing code

**Session**:
One live control connection inside a **Pairing**.
_Avoid_: Connection (when a live control link is meant)

**Command**:
A single input action sent from a **Client** to a **Host**: pointer motion, button, scroll, key, text or media action.
_Avoid_: Event, message

**Pad**:
The touch surface in the **Client** that turns gestures into **Commands**.
_Avoid_: Touchpad, trackpad

**Capability**:
A category of **Commands** a **Pairing** is allowed to send: mouse, keyboard, media. Clipboard is a separate future **Capability**.
_Avoid_: Permission (reserved for Android OS permissions)

**Host identity** / **Fingerprint**:
The SHA-256 digest of the Host's self-signed certificate's SubjectPublicKeyInfo, shown as colon-separated uppercase hex. The **Client** pins it and refuses any other certificate.
_Avoid_: Thumbprint, key hash, checksum.

**Input backend**:
The **Host** component that realizes **Commands** as operating-system input for one platform.
_Avoid_: Injector, driver, emulator
