//! Full-Unicode text on Wayland.
//!
//! uinput only carries keycodes, so mixed-script strings and emoji are pasted
//! through the system clipboard (`docs/spec.md` §4/§6, ADR-0009). GNOME/KDE use
//! `wl-clipboard`, wlroots uses data-control; both fill the regular clipboard
//! and the primary selection, inject Shift+Insert and restore both previous
//! selections best effort. The RemoteDesktop portal keysym path remains a
//! fallback when `wl-clipboard` is missing, with its restore token.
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
//! working, `text_full` is false, and the window explains why. The clipboard and
//! the portal are used only for text: motion, buttons, keys and media stay on
//! uinput (ADR-0001).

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
#[cfg(target_os = "linux")]
use std::sync::Arc;
#[cfg(target_os = "linux")]
use std::time::Duration;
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
/// Non-Linux builds have no Wayland clipboard, so they keep the portal
/// answer; the route is only consulted for the Wayland uinput backend.
pub fn clipboard_route() -> ClipboardRoute {
    #[cfg(target_os = "linux")]
    {
        let compositor = Compositor::current();
        // Do not touch data-control on GNOME/KDE: they keep the portal, and a
        // failed probe would only add a misleading startup warning.
        let data_control = compositor == Compositor::Wlroots && clipboard::data_control_available();
        // GNOME/KDE prefer the XWayland bridge (no focus-stealing popups) and
        // fall back to `wl-clipboard` when XWayland is not running.
        let regular = compositor == Compositor::Other
            && (clipboard::x11_clipboard_available() || clipboard::regular_clipboard_available());
        route(compositor, data_control, regular)
    }
    #[cfg(not(target_os = "linux"))]
    {
        ClipboardRoute::Portal
    }
}

/// How often a lost clipboard route re-probes data-control.
#[cfg(target_os = "linux")]
pub(crate) const CLIPBOARD_REPROBE_INTERVAL: Duration = Duration::from_secs(5);

/// Start the clipboard text path on a Linux Host.
///
/// Besides the injector, this starts two maintenance tasks:
///
/// - the logind lock watch, because the clipboard route has no portal worker
///   to receive lock events;
/// - a bounded re-probe of the selected clipboard mechanism while the route is
///   lost, so a compositor restart restores full text instead of leaving it
///   false forever.
#[cfg(target_os = "linux")]
pub fn start_clipboard(
    runtime: &tokio::runtime::Handle,
    status: crate::status::StatusHandle,
    backend: Arc<dyn crate::input::InputBackend>,
) -> (TextController, Option<Arc<dyn crate::input::TextInjector>>) {
    start_clipboard_with_lock(runtime, status, backend, Some(Box::new(lock::LogindLock)))
}

#[cfg(target_os = "linux")]
pub(crate) fn start_clipboard_with_lock(
    runtime: &tokio::runtime::Handle,
    status: crate::status::StatusHandle,
    backend: Arc<dyn crate::input::InputBackend>,
    lock: Option<Box<dyn LockProbe>>,
) -> (TextController, Option<Arc<dyn crate::input::TextInjector>>) {
    let controller = TextController::clipboard(status);
    let injector = ClipboardInjector::new(
        controller.clone(),
        clipboard::system_clipboard(),
        backend,
        PASTE_RESTORE_DELAY,
    );
    if let Some(probe) = lock {
        runtime.spawn(controller::poll_lock_apply(probe, controller.clone()));
    }
    if clipboard::x11_clipboard_selected() {
        runtime.spawn(watch_clipboard(
            controller.clone(),
            CLIPBOARD_REPROBE_INTERVAL,
            clipboard::x11_clipboard_available,
        ));
    } else if clipboard::regular_clipboard_selected() {
        runtime.spawn(watch_clipboard(
            controller.clone(),
            CLIPBOARD_REPROBE_INTERVAL,
            clipboard::regular_clipboard_works,
        ));
    } else {
        runtime.spawn(watch_clipboard(
            controller.clone(),
            CLIPBOARD_REPROBE_INTERVAL,
            clipboard::data_control_available,
        ));
    }
    (
        controller,
        Some(Arc::new(injector) as Arc<dyn crate::input::TextInjector>),
    )
}

/// Re-probe data-control on a bounded interval, but only while the clipboard
/// route is actually lost.
///
/// The probe runs on this maintenance task, not on the ordered injection
/// worker, so it never delays a Command. A successful probe transitions the
/// policy back to [`TextState::Clipboard`].
#[cfg(target_os = "linux")]
async fn watch_clipboard<F>(controller: TextController, interval: Duration, probe: F)
where
    F: Fn() -> bool + Send + 'static,
{
    let mut ticker = tokio::time::interval(interval);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    // The first tick is immediate; wait one interval before the first probe.
    ticker.tick().await;
    loop {
        ticker.tick().await;
        if controller.is_clipboard_lost() && probe() {
            eprintln!("wandpad: the clipboard text path is usable again");
            controller.clipboard_ready();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_restore_token_lives_beside_the_config() {
        // The exact directory is platform-specific; the filename is one
        // shared constant so docs and code cannot drift.
        assert_eq!(TOKEN_FILE_NAME, "text-restore-token");
        let expected = crate::config::config_dir()
            .expect("the test environment has a config directory")
            .join(TOKEN_FILE_NAME);
        assert_eq!(
            TokenStore::in_config_dir()
                .expect("the test environment has a config directory")
                .path(),
            expected
        );
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_lost_clipboard_recovers_when_data_control_comes_back() {
        use crate::input::TextInjector;
        use std::sync::atomic::{AtomicBool, Ordering};

        let status = crate::status::StatusHandle::new(17321);
        let controller = TextController::clipboard(status.clone());
        controller.clipboard_lost("the compositor restarted");
        assert!(!controller.is_full_text());
        assert!(controller.is_clipboard_lost());

        let available = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&available);
        let task = tokio::spawn(watch_clipboard(
            controller.clone(),
            Duration::from_millis(2),
            move || flag.load(Ordering::SeqCst),
        ));

        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(
            !controller.is_full_text(),
            "a failed re-probe must leave the fallback in place"
        );

        available.store(true, Ordering::SeqCst);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while !controller.is_full_text() {
            assert!(
                tokio::time::Instant::now() < deadline,
                "the clipboard route did not recover"
            );
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        assert_eq!(status.snapshot().text_state, TextState::Clipboard);
        task.abort();
    }
}
