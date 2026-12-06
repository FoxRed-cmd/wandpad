//! Full-Unicode text on GNOME and KDE Wayland through the RemoteDesktop
//! portal.
//!
//! uinput only carries keycodes, so mixed-script strings and emoji need a
//! different mechanism (`docs/spec.md` §4/§6, ADR-0002). The Host asks the
//! desktop portal for keyboard access from its own window, injects each
//! character as an X11 keysym through `NotifyKeyboardKeysym`, and stores the
//! restore token so later starts can restore silently.
//!
//! The module is split so the decisions are testable without a desktop:
//!
//! - [`keysym`] maps Unicode to keysyms;
//! - [`policy`] is the pure grant/fallback/lock state machine;
//! - [`token`] persists the restore token owner-only;
//! - [`controller`] owns the portal worker behind [`PortalTransport`], with a
//!   fake transport in tests;
//! - `portal` (Linux only) is the `ashpd` adapter.
//!
//! When anything fails the layout-keycode path in the uinput backend keeps
//! working, `text_full` is false, and the window explains why. The portal is
//! used only for text: motion, buttons, keys and media stay on uinput
//! (ADR-0001).

pub mod clipboard;
pub mod controller;
pub mod keysym;
pub mod policy;
pub mod token;

#[cfg(target_os = "linux")]
mod lock;
#[cfg(target_os = "linux")]
mod portal;

#[cfg(test)]
pub(crate) mod test_support;

pub use clipboard::{
    ClipboardError, ClipboardInjector, ClipboardRoute, Compositor, PASTE_RESTORE_DELAY,
    restore_action, route,
};
pub use controller::{
    LockProbe, PortalError, PortalErrorKind, PortalEvent, PortalFactory, PortalGrant,
    PortalTransport, TextController,
};
pub use keysym::keysym;
pub use policy::{Event, GrantPolicy, Snapshot, TextState};
pub use token::{TOKEN_FILE_NAME, TokenError, TokenStore};

/// Start the portal worker on a GNOME/KDE Wayland Host.
///
/// The worker probes the portal and offers a stored restore or a fresh grant;
/// it never opens the portal until the user clicks. On non-Linux targets this
/// is a documented fallback with no portal.
#[cfg(target_os = "linux")]
pub fn start_wayland(
    runtime: &tokio::runtime::Handle,
    status: crate::status::StatusHandle,
    store: TokenStore,
) -> TextController {
    TextController::start(
        runtime,
        status,
        store,
        Box::new(portal::AshpdFactory),
        Some(Box::new(lock::LogindLock)),
    )
}

/// Non-Linux builds never use the portal; Windows keeps `SendInput` text.
#[cfg(not(target_os = "linux"))]
pub fn start_wayland(
    _runtime: &tokio::runtime::Handle,
    status: crate::status::StatusHandle,
    _store: TokenStore,
) -> TextController {
    TextController::without_portal(
        status,
        "the RemoteDesktop portal is only used by the Linux Wayland Host",
    )
}

/// The pure route decision for this machine's desktop.
///
/// Non-Linux builds have no wlroots clipboard, so they keep the portal
/// answer; the route is only consulted for the Wayland uinput backend.
pub fn clipboard_route() -> ClipboardRoute {
    #[cfg(target_os = "linux")]
    {
        let compositor = Compositor::current();
        // Do not touch data-control on GNOME/KDE: they keep the portal, and a
        // failed probe would only add a misleading startup warning.
        let data_control = compositor == Compositor::Wlroots && clipboard::data_control_available();
        route(compositor, data_control)
    }
    #[cfg(not(target_os = "linux"))]
    {
        ClipboardRoute::Portal
    }
}

/// Start the wlroots clipboard text path on a Linux Host.
///
/// Returns no injector on non-Linux targets, so the caller publishes the
/// layout-only state instead of claiming full text.
#[cfg(target_os = "linux")]
pub fn start_clipboard(
    status: crate::status::StatusHandle,
    backend: std::sync::Arc<dyn crate::input::InputBackend>,
) -> (
    TextController,
    Option<std::sync::Arc<dyn crate::input::TextInjector>>,
) {
    let controller = TextController::clipboard(status);
    let injector = ClipboardInjector::new(
        controller.clone(),
        clipboard::system_clipboard(),
        backend,
        PASTE_RESTORE_DELAY,
    );
    (
        controller,
        Some(std::sync::Arc::new(injector) as std::sync::Arc<dyn crate::input::TextInjector>),
    )
}

#[cfg(not(target_os = "linux"))]
pub fn start_clipboard(
    status: crate::status::StatusHandle,
    _backend: std::sync::Arc<dyn crate::input::InputBackend>,
) -> (
    TextController,
    Option<std::sync::Arc<dyn crate::input::TextInjector>>,
) {
    (
        TextController::without_portal(
            status,
            "the wlroots clipboard text path is only available on Linux",
        ),
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_restore_token_lives_beside_the_config() {
        // The exact directory is platform-specific; the filename is one
        // shared constant so docs and code cannot drift.
        assert_eq!(TOKEN_FILE_NAME, "text-restore-token");
        let expected = crate::config::config_dir().join(TOKEN_FILE_NAME);
        assert_eq!(TokenStore::in_config_dir().path(), expected);
    }
}
