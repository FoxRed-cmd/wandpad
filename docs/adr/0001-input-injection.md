# Input injection: user-session process with native backends, no root daemon

The Host injects input from a user-session process through a per-platform **Input backend**: SendInput on Windows, XTest on X11, and `/dev/uinput` on Wayland. It does not ship a root/system daemon and does not depend on ydotool. Wayland access is granted once by the installer through a dedicated `uinput` group and a udev rule, not through the `input` group (which would also grant read access to every keyboard). libei through the RemoteDesktop portal is a future optional backend, not the v1 path.

**Considered Options**: ydotool (`ydotoold` is itself a uinput daemon that "usually requires root", adds an AGPL dependency and per-event IPC); a root service (works at the greeter but turns the Host into a privileged input-injection daemon); libei-only (no udev step, but GNOME 45+/KDE 6.1+ only and tied to portal sessions).

**Consequences**: input works at the lock screen while the user session is alive, not at the login greeter; Windows cannot reach elevated windows unless the Host is started as administrator; on Wayland the first install needs a re-login after the group change.
