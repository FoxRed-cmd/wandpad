# The Host window is a separate process over one user-scoped channel

A native Windows window cannot be written in Rust: WinUI 3 ships only for C#
and C++/WinRT (see ADR-0007). Coupling a non-Rust frontend to the Host in one
process would make a UI crash end the live Session, force the UI toolkit to
initialize at every login, and put a foreign ABI boundary in the middle of the
one part of the program that must not fail — input injection. So the Host is
split: `wandpad.exe` is a headless core that owns the WebSocket listener,
Pairings, Sessions, the Input backend, the full-text grant, config, the tray,
notifications, autostart and the single-instance lock, and the **Host window**
is a separate process that only projects core state and relays consent.
On Linux the same split applies: `wandpad` is the headless core and
`wandpad-window` is the GTK4/libadwaita window, a separate process over the
same user-scoped unix socket, so closing or crashing the window cannot end the
live Session. ADR-0008 records the Linux window, its Adw 1.1 baseline and the
KDE trade-off.

The two talk over one user-scoped channel — a named pipe on Windows, a unix
socket on Linux — carrying JSON lines. The same channel serves the window and
the CLI (`status`, `disconnect`, `pair`, `show`), so there is exactly one
surface that trusts "this is the same OS user". A window that connects receives
a full snapshot and then deltas; `set` commands are field-level, and the core
stays the only writer of config, Pairings and Session state. Closing the window
exits the window process while the core keeps listening and the tray stays;
Quit stops the core; a takeover request raises the window without taking focus.

The core is the entry point and resolves the window as a flat sibling first,
then in the installer's `window\` payload folder; a window that finds no core
starts the sibling `wandpad.exe` with `--minimized --from-window` and says so
if that fails. The core starts a window with `--page status|pair|clients|settings`
and adds `--no-focus` for a takeover raise; a live window reports
`window_visible` so the core's toast decision is truthful. The installed layout
is therefore two executables: `wandpad.exe` at the install root and the
self-contained WinUI publish under `window\`; Linux packages install
`/usr/bin/wandpad` and `/usr/bin/wandpad-window` side by side.

**Considered options**: in-process FFI with the core as a `cdylib` (one binary,
but a Rust panic becomes undefined behaviour across the boundary, a XAML crash
kills the phone's Session, and WinUI starts at every login); keeping egui as
the Windows window (no native controls, no Mica, no IME or UI Automation from
the toolkit); making the window the entry point with MSIX (store-style
registration and signing for an app that ships as a per-user NSIS install).

**Consequences**: window and core ship together, so the channel needs a version
handshake but no backwards compatibility; the channel is a real contract of
roughly 25–35 message types and must be tested like the wire protocol; the
installer carries two processes and a runtime; `cargo run` on Windows starts the
core and tray with no window, and the window needs its own build step.
