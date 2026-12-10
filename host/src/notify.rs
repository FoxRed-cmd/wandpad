//! Desktop notifications for Session start, takeover and takeover requests.
//!
//! The window is often hidden — that is the point of the tray and the
//! single-instance socket — so the network layer cannot ask the window process
//! whether a notification is welcome. Instead it publishes a [`SessionEvent`]
//! on the shared status, and this worker reads the same atomic visibility flag
//! the window writes. A visible window is its own notification; nothing is
//! shown then, so an open window never gets a duplicate popup.
//!
//! [`SessionEvent::TakeoverRequested`] is published only when the window was
//! hidden or minimized. Visibility is re-checked here at send time, because a
//! window can become visible between that publish and the blocking toast call;
//! then the raised window already carries the Allow/Deny dialog and a second
//! popup would be noise.
//!
//! The platform call is blocking (D-Bus on Linux, WinRT toast on Windows), so
//! it runs on `spawn_blocking`, never on the listener's task.

use tokio::sync::broadcast::error::RecvError;

use crate::status::{SessionEvent, StatusHandle};

/// The AppUserModelID a Windows toast is shown as.
///
/// It must never be PowerShell's identity: the toast would say "Windows
/// PowerShell". An unpackaged desktop app also needs a Start Menu shortcut
/// carrying this exact AUMID before Windows will show its toasts; the #18
/// installer owns creating that shortcut.
#[cfg(windows)]
pub const WINDOWS_APP_ID: &str = "dev.wandpad.Host";

/// The text one platform notification carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    /// The notification title.
    pub title: &'static str,
    /// The one-line explanation.
    pub body: String,
}

/// What to notify for an event, or `None` while the window is visible.
///
/// The caller passes the visibility it read immediately before sending, so a
/// takeover request whose window was raised in the meantime is suppressed.
pub fn notice_for(event: &SessionEvent, window_visible: bool) -> Option<Notice> {
    if window_visible {
        return None;
    }
    match event {
        SessionEvent::Started { client_name } => Some(Notice {
            title: "Wandpad Session started",
            body: format!("{client_name} is connected to this Host"),
        }),
        SessionEvent::Reconnected { client_name } => Some(Notice {
            title: "Wandpad Session reconnected",
            body: format!("{client_name} reconnected to this Host"),
        }),
        SessionEvent::Takeover { client_name } => Some(Notice {
            title: "Wandpad Session taken over",
            body: format!("{client_name} replaced the previous Session"),
        }),
        SessionEvent::TakeoverRequested { client_name } => Some(Notice {
            title: "Wandpad takeover requested",
            body: format!("{client_name} wants to take over; open Wandpad to allow or deny"),
        }),
        // Endings are state the window shows, not a notification.
        SessionEvent::Ended { .. } => None,
    }
}

/// Start the notifier worker on the Host's async runtime.
///
/// It stops when the status is dropped (the process is leaving) or when the
/// runtime shuts down. The returned join handle is deliberately ignored by the
/// caller; the worker owns no process lifetime.
pub fn spawn(runtime: &tokio::runtime::Handle, status: &StatusHandle) {
    let mut events = status.subscribe_events();
    let status = status.clone();
    runtime.spawn(async move {
        loop {
            match events.recv().await {
                Ok(event) => {
                    let visible = status.window_visible();
                    let Some(notice) = notice_for(&event, visible) else {
                        continue;
                    };
                    // The desktop call is blocking; keep it off the listener.
                    let _ = tokio::task::spawn_blocking(move || show(&notice)).await;
                }
                // A slow subscriber missed old events; new ones still matter.
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => break,
            }
        }
    });
}

/// Escape the small markup subset freedesktop notification bodies may parse.
///
/// The Client chooses its own name, so it is untrusted text. Escaping it keeps
/// a name like `<b>phone</b>` visible as characters instead of markup.
#[cfg(target_os = "linux")]
fn escape_markup(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(target_os = "linux")]
fn show(notice: &Notice) {
    // Any failure (no notification daemon, sandbox, D-Bus gone) is silence by
    // design: notifications are an extra, never a Host requirement.
    let _ = notify_rust::Notification::new()
        .appname("Wandpad")
        .summary(notice.title)
        .body(&escape_markup(&notice.body))
        .timeout(notify_rust::Timeout::Milliseconds(5000))
        .show();
}

#[cfg(windows)]
fn show(notice: &Notice) {
    // `text1` is escaped by the WinRT XML builder, so the Client name cannot
    // become markup there. The AppUserModelID is Wandpad's, not PowerShell's.
    let _ = tauri_winrt_notification::Toast::new(WINDOWS_APP_ID)
        .title(notice.title)
        .text1(&notice.body)
        .show();
}

#[cfg(not(any(target_os = "linux", windows)))]
fn show(_notice: &Notice) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_visible_window_suppresses_session_events() {
        for event in [
            SessionEvent::Started {
                client_name: "Phone A".to_owned(),
            },
            SessionEvent::Reconnected {
                client_name: "Phone A".to_owned(),
            },
            SessionEvent::Takeover {
                client_name: "Phone B".to_owned(),
            },
        ] {
            assert!(notice_for(&event, true).is_none());
        }
    }

    #[test]
    fn a_hidden_window_announces_a_new_session() {
        let notice = notice_for(
            &SessionEvent::Started {
                client_name: "Phone A".to_owned(),
            },
            false,
        )
        .expect("a hidden window gets a notification");

        assert!(notice.title.contains("started"), "{}", notice.title);
        assert!(notice.body.contains("Phone A"), "{}", notice.body);
    }

    #[test]
    fn a_same_pairing_reconnect_does_not_claim_a_takeover() {
        let notice = notice_for(
            &SessionEvent::Reconnected {
                client_name: "Phone A".to_owned(),
            },
            false,
        )
        .expect("a hidden window gets a notification");

        assert!(!notice.title.contains("taken over"), "{}", notice.title);
        assert!(notice.body.contains("reconnected"), "{}", notice.body);
        assert!(!notice.body.contains("replaced"), "{}", notice.body);
    }

    #[test]
    fn a_hidden_window_announces_a_takeover() {
        let notice = notice_for(
            &SessionEvent::Takeover {
                client_name: "Phone B".to_owned(),
            },
            false,
        )
        .expect("a hidden window gets a notification");

        assert!(notice.title.contains("taken over"), "{}", notice.title);
        assert!(notice.body.contains("Phone B"), "{}", notice.body);
        assert!(notice.body.contains("replaced"), "{}", notice.body);
    }

    #[test]
    fn a_hidden_window_announces_a_takeover_request() {
        let notice = notice_for(
            &SessionEvent::TakeoverRequested {
                client_name: "Phone B".to_owned(),
            },
            false,
        )
        .expect("the prompt must reach a hidden window");

        assert!(
            notice.title.contains("takeover requested"),
            "{}",
            notice.title
        );
        assert!(notice.body.contains("Phone B"), "{}", notice.body);
    }

    #[test]
    fn a_takeover_request_is_not_toasted_once_the_window_is_visible() {
        // The core publishes the request only while hidden and then raises the
        // window. A window that reported visible before the toast is sent is
        // already showing the Allow/Deny dialog; the send-time re-check must
        // suppress the duplicate popup.
        assert!(
            notice_for(
                &SessionEvent::TakeoverRequested {
                    client_name: "Phone B".to_owned(),
                },
                true,
            )
            .is_none(),
            "a visible window is its own notification"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_linux_body_escapes_a_client_chosen_name() {
        assert_eq!(
            escape_markup("<b>Phone & Co</b>"),
            "&lt;b&gt;Phone &amp; Co&lt;/b&gt;"
        );
        assert_eq!(escape_markup("Phone A"), "Phone A");
    }
}
