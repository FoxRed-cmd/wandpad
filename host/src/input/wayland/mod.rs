//! The Wayland **Input backend** through `/dev/uinput`.
//!
//! One code path serves GNOME, KDE and wlroots: the Host creates virtual
//! pointer, keyboard and consumer-control devices, and libinput in the
//! compositor sees them like any other input device. This works at the lock
//! screen while the user session is alive; the login greeter is out of scope.
//!
//! The event encoding in [`encoding`] and the backend logic in [`backend`]
//! are platform-independent and unit-tested everywhere. The real device
//! writer in [`uinput`] is Linux-only.

pub(crate) mod backend;
pub(crate) mod encoding;

#[cfg(target_os = "linux")]
pub(crate) mod uinput;

pub use backend::UinputBackend;

pub use encoding::{Device as EventDevice, EncodedEvent, Layout as TextLayout};

/// Whether `/dev/uinput` can be opened for writing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UinputAccess {
    /// The device exists and this user may open it.
    Usable,
    /// `/dev/uinput` does not exist (module not loaded, or no device node).
    Missing,
    /// The device exists but the user cannot open it.
    PermissionDenied,
    /// Another open failure, with the OS message.
    Unavailable(String),
}

impl UinputAccess {
    /// A short reason suitable for a Host warning.
    pub fn reason(&self) -> &str {
        match self {
            Self::Usable => "usable",
            Self::Missing => "missing /dev/uinput",
            Self::PermissionDenied => "permission denied on /dev/uinput",
            Self::Unavailable(message) => message,
        }
    }
}

/// The exact fix shown when `/dev/uinput` cannot be opened.
pub const REMEDIATION: &str = "Run `wandpad setup` (it creates the `uinput` group, \
    installs the udev rule for /dev/uinput and adds you to the group), then log out \
    and back in so the new group membership applies. Manual fix: \
    `sudo modprobe uinput`, install the rule from docs/wayland.md, \
    `sudo groupadd --system uinput`, `sudo usermod -aG uinput \"$USER\"`, then log out.";

#[cfg(target_os = "linux")]
pub use uinput::{RealUinputBackend, connect as connect_uinput, probe_uinput};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn access_reasons_are_short_and_human_readable() {
        assert_eq!(UinputAccess::Usable.reason(), "usable");
        assert!(UinputAccess::Missing.reason().contains("/dev/uinput"));
        assert!(
            UinputAccess::PermissionDenied
                .reason()
                .contains("permission denied")
        );
    }

    #[test]
    fn remediation_is_actionable() {
        assert!(REMEDIATION.contains("wandpad setup"));
        assert!(REMEDIATION.contains("log out"));
        assert!(REMEDIATION.contains("/dev/uinput"));
    }
}
