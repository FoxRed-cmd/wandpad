//! Desktop notifications for Session start and takeover.
//!
//! The window is often hidden — that is the point of the tray and the
//! single-instance socket — so the network layer cannot ask egui whether a
//! notification is welcome. Instead it publishes a [`SessionEvent`] on the
//! shared status, and this worker reads the same atomic visibility flag the
//! window writes. A visible window is its own notification; nothing is shown
//! then, so an open window never gets a duplicate popup.
//!
//! The platform call is blocking (D-Bus on Linux, WinRT toast on Windows), so
//! it runs on `spawn_blocking`, never on the listener's task.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tokio::sync::broadcast::error::RecvError;

use crate::status::{SessionEvent, StatusHandle};

/// The text one platform notification carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    /// The notification title.
    pub title: &'static str,
    /// The one-line explanation.
    pub body: String,
}

/// What to notify for an event, or `None` while the window is visible.
pub fn notice_for(event: &SessionEvent, window_visible: bool) -> Option<Notice> {
    if window_visible {
        return None;
    }
    match event {
        SessionEvent::Started { client_name } => Some(Notice {
            title: "Wandpad Session started",
            body: format!("{client_name} is connected to this Host"),
        }),
        SessionEvent::Takeover { client_name } => Some(Notice {
            title: "Wandpad Session taken over",
            body: format!("{client_name} replaced the previous Session"),
        }),
    }
}

/// Start the notifier worker on the Host's async runtime.
///
/// It stops when the status is dropped (the process is leaving) or when the
/// runtime shuts down. The returned join handle is deliberately ignored by the
/// caller; the worker owns no process lifetime.
pub fn spawn(
    runtime: &tokio::runtime::Handle,
    status: &StatusHandle,
    window_visible: Arc<AtomicBool>,
) {
    let mut events = status.subscribe_events();
    runtime.spawn(async move {
        loop {
            match events.recv().await {
                Ok(event) => {
                    let visible = window_visible.load(Ordering::SeqCst);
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

#[cfg(target_os = "linux")]
fn show(notice: &Notice) {
    // Any failure (no notification daemon, sandbox, D-Bus gone) is silence by
    // design: notifications are an extra, never a Host requirement.
    let _ = notify_rust::Notification::new()
        .appname("Wandpad")
        .summary(notice.title)
        .body(&notice.body)
        .timeout(notify_rust::Timeout::Milliseconds(5000))
        .show();
}

#[cfg(windows)]
fn show(notice: &Notice) {
    let _ =
        tauri_winrt_notification::Toast::new(tauri_winrt_notification::Toast::POWERSHELL_APP_ID)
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
    fn a_visible_window_suppresses_both_events() {
        for event in [
            SessionEvent::Started {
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
    }
}
