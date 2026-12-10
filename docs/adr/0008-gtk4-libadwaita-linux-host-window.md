# GTK4/libadwaita for the Linux Host window

Linux has no single native toolkit: GNOME applications use GTK4/libadwaita and
KDE applications use Qt6/Kirigami, and no frontend renders both toolkits'
native controls. The project chooses one Linux frontend rather than two
maintained ones: the **Host window** is a Rust GTK4/libadwaita process built
with gtk4-rs and libadwaita-rs. KDE users therefore get a GTK application —
Breeze-GTK re-themes GTK applications, not libadwaita ones — which follows
dark/light and the system portal where the toolkit supports it but keeps
Adwaita widgets. Accepting a foreign-looking window on one desktop is cheaper
than a second UI with its own consent lane, accessibility tree and release
matrix.

The window is a separate process, like the WinUI window on Windows (ADR-0006):
`wandpad-window` connects to the headless **Host core** over the same
user-scoped local channel (a unix socket on Linux), performs the
`hello`/`hello_ok` handshake, subscribes to one **Snapshot** and then revisioned
**Deltas**, and sends the same window commands the WinUI window sends. The
protocol stays at version 1: there are no new message kinds, no new
Capabilities and no new trust surface. The core remains the only writer of
config, Pairings and Session state, and the window never sees a pairing secret.
Closing the window exits only the window process; Quit stops the core, and
Disconnect ends only the live Session.

The build baseline is the Ubuntu 22.04 release image: GTK 4.6 and libadwaita
1.1. The Rust bindings are pinned to `gtk4 0.10.3` with only the `v4_6`
feature and `libadwaita 0.8.1` with only `v1_1`; a newer feature would demand a
toolkit newer than the baseline. Only Adw 1.1 APIs are used: there is no
`AdwBanner`, `AdwToolbarView`, `AdwAlertDialog`, `AdwMessageDialog`,
`AdwAboutWindow` or `AdwNavigationSplitView`, and banners and dialogs are
composed from stable GTK/Adw widgets. The window follows the system light/dark
preference, font and icons automatically; Adw 1.1 has no accent-colour API, so
the Adwaita default accent is used and KDE's accent does not reach the window.
Wayland forbids client-side window placement, so the window persists its size
only.

The window project is a nested Cargo workspace in `linux/window`, excluded from
the core workspace, with a GTK-free `wandpad-window-core` library and a
`wandpad-window` binary that is the only crate importing GTK or libadwaita.
Windows CI therefore never needs GTK headers. The window-side wire types are
duplicated in the window library, as the C# window already does, and are
checked against the shared local-channel fixtures, so the window cannot drift
from the core or from the Windows window. gettext lives in the binary; the
library stays locale-independent.

**Considered options**: Qt6/Kirigami (the genuinely native KDE choice, but a
second toolkit, language binding and release matrix, and it looks foreign on
GNOME); two frontends selected per desktop (two of everything and a
combinatorial test matrix); egui or another cross-platform toolkit with an
Adwaita theme (one binary, but imitation controls, no native IME or
accessibility tree, and no system theme); an in-process GTK library inside the
core (a window crash or toolkit failure would threaten the live Session).

**Consequences**: Linux ships two binaries, `wandpad` and `wandpad-window`, and
packages depend on GTK4 and libadwaita; the window is the only Rust UI and the
only GTK consumer. KDE is supported as a GTK guest rather than as a
Breeze-native application. The Adw 1.1 ceiling means newer libadwaita widgets
are unavailable until the packaged baseline moves, and the accent-colour story
is the Adwaita default. CI gains a `linux-window` job that builds and
smoke-runs the window under Xvfb, because a `--version` check alone never
exercises the toolkit. A single-file bundle is not part of this decision:
packages and the tarball carry the window, and a bundled format can return
separately.
