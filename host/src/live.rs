//! The core's live state projection for the local channel.
//!
//! [`HostHandles`] bundles the handles a connection may touch. [`LiveFeed`]
//! runs one worker per core (not per client): it subscribes to the core's typed
//! change events, rebuilds a [`HostSnapshot`] when something changed, and
//! broadcasts only the sections that differ. A slow client therefore cannot
//! grow the feed's memory: the broadcast ring is bounded, and a lagged client
//! is sent a fresh snapshot (a resync) instead of a backlog.
//!
//! The feed owns exactly one expiry timer for the pairing offer and the
//! takeover deadline. Everything else is event-driven; no state is polled.

use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use tokio::sync::{broadcast, watch};

use crate::arbiter::{Arbiter, TakeoverEvent};
use crate::autostart::{AutostartEvent, AutostartHandle, AutostartPhase};
use crate::config::Config;
use crate::input::Capabilities;
use crate::ipc_protocol::{
    self, AdvertisementView, AutostartStateName, AutostartView, ConfigView, HostSnapshot,
    ListenerState, Notice, PairingOfferView, PairingView, PendingPairingView, PortSource,
    ServerMessage, SessionEventKind, SessionState, TakeoverPendingView, TextStateView,
};
use crate::net::DisconnectHandle;
use crate::pairing::{PairingEvent, PairingManager, PendingPairing};
use crate::settings::{ConfigField, ConfigHandle, SetError};
use crate::single_instance::Control;
use crate::status::{SessionEvent, StatusHandle};
use crate::text::TextController;
use crate::window::WindowManager;

const FEED_CAPACITY: usize = 256;

/// The core handles a local-channel connection may touch.
///
/// The legacy CLI constructor fills the missing pieces with disposable
/// defaults; the real core uses [`HostHandles::with_core`] so the snapshot and
/// deltas describe the live listener, Pairings and config.
#[derive(Clone)]
pub struct HostHandles {
    pub(crate) status: StatusHandle,
    pub(crate) control: Arc<Control>,
    pub(crate) disconnects: DisconnectHandle,
    pub(crate) pairing: Arc<PairingManager>,
    pub(crate) arbiter: Arc<Arbiter>,
    pub(crate) config: ConfigHandle,
    pub(crate) autostart: AutostartHandle,
    pub(crate) text: Option<TextController>,
    pub(crate) capabilities: Capabilities,
    pub(crate) window: WindowManager,
}

impl HostHandles {
    /// The CLI compatibility bundle: live status/control/disconnect plus empty
    /// Pairing, arbiter and config state.
    pub fn new(status: StatusHandle, control: Arc<Control>, disconnects: DisconnectHandle) -> Self {
        let port = status.snapshot().port;
        let advertisement = crate::pairing::HostAdvertisement {
            host: "127.0.0.1".to_owned(),
            port,
            fingerprint: String::new(),
            name: "wandpad".to_owned(),
        };
        let pairing = PairingManager::in_memory(advertisement);
        // The compatibility bundle is deterministic test state; a refresh
        // must not replace its loopback advertisement with the CI network.
        pairing.pin_advertisement();
        Self::with_core(
            status,
            control,
            disconnects,
            Arc::new(pairing),
            Arc::new(Arbiter::new()),
            ConfigHandle::memory(Config::default()),
            AutostartHandle::noop(),
            None,
            Capabilities::NONE,
        )
    }

    /// The real core bundle used by `cli::host`.
    #[allow(clippy::too_many_arguments)]
    pub fn with_core(
        status: StatusHandle,
        control: Arc<Control>,
        disconnects: DisconnectHandle,
        pairing: Arc<PairingManager>,
        arbiter: Arc<Arbiter>,
        config: ConfigHandle,
        autostart: AutostartHandle,
        text: Option<TextController>,
        capabilities: Capabilities,
    ) -> Self {
        let window = WindowManager::headless(status.clone(), Arc::clone(&control));
        Self {
            status,
            control,
            disconnects,
            pairing,
            arbiter,
            config,
            autostart,
            text,
            capabilities,
            window,
        }
    }

    /// Replace the headless window manager with one that can start a window
    /// process. `cli::host` uses this on Windows.
    pub fn with_window(mut self, window: WindowManager) -> Self {
        self.window = window;
        self
    }

    pub fn status(&self) -> &StatusHandle {
        &self.status
    }

    pub fn window(&self) -> &WindowManager {
        &self.window
    }

    pub fn control(&self) -> &Arc<Control> {
        &self.control
    }

    pub fn disconnects(&self) -> &DisconnectHandle {
        &self.disconnects
    }

    pub fn pairing(&self) -> &Arc<PairingManager> {
        &self.pairing
    }

    pub fn arbiter(&self) -> &Arc<Arbiter> {
        &self.arbiter
    }

    pub fn config(&self) -> &ConfigHandle {
        &self.config
    }

    pub fn autostart(&self) -> &AutostartHandle {
        &self.autostart
    }

    /// What the chosen Input backend can actually inject; approval never
    /// grants more than this.
    pub fn capabilities(&self) -> Capabilities {
        self.capabilities
    }

    /// Ask the full-text controller to restore a stored grant or open a new
    /// one. The core, not the window, owns the portal.
    pub fn request_text_open(&self) {
        if let Some(text) = &self.text {
            text.request_open();
        }
    }

    /// Apply a `set`: config first (the accepted value), then autostart in the
    /// background because it is a real system change.
    pub fn apply_set(&self, field: ConfigField) -> Result<Config, SetError> {
        let autostart = match &field {
            ConfigField::Autostart(enabled) => Some(*enabled),
            _ => None,
        };
        let previous_autostart = autostart.map(|_| self.config.config().autostart);
        let config = self.config.set(field)?;
        if let (Some(enabled), Some(previous)) = (autostart, previous_autostart) {
            if previous == enabled {
                self.autostart.apply(enabled);
            } else {
                // A failed login-entry write must not leave the window showing
                // a value the system refused. The saved value rolls back too,
                // and the failure reason travels in the same snapshot.
                let config_handle = self.config.clone();
                self.autostart.apply_with_rollback(
                    enabled,
                    previous,
                    Arc::new(move |value| {
                        let _ = config_handle.set(ConfigField::Autostart(value));
                    }),
                );
            }
        }
        Ok(config)
    }

    /// Stop background workers owned by these handles.
    pub fn shutdown(&self) {
        self.config.shutdown();
    }
}

/// A snapshot plus the monotonic deadlines the feed must wake on.
pub(crate) struct BuiltSnapshot {
    snapshot: HostSnapshot,
    offer_expires: Option<Instant>,
    takeover_expires: Option<Instant>,
}

fn build(handles: &HostHandles, now: Instant) -> BuiltSnapshot {
    let status = handles.status.snapshot();
    let config = handles.config.config();
    let override_port = handles.config.port_override();
    let active = handles.arbiter.active();

    let pairings = handles
        .pairing
        .pairings()
        .into_iter()
        .map(|pairing| PairingView {
            connected: active
                .as_ref()
                .is_some_and(|session| session.pairing_id == pairing.pairing_id),
            id: pairing.pairing_id,
            name: pairing.client_name,
            capabilities: pairing.capabilities,
        })
        .collect();

    let offer = handles.pairing.current_pairing(now);
    let pending = handles.pairing.pending();
    let advertisement = handles.pairing.advertisement();
    let takeover = handles.arbiter.pending_deadline();
    let autostart = handles.autostart.state();
    let can_restore = handles
        .text
        .as_ref()
        .map(|text| text.snapshot().can_restore)
        .unwrap_or(false);

    let now_unix_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0);

    let offer_view = offer.as_ref().map(|offer| {
        let remaining = offer.expires_at.saturating_duration_since(now);
        PairingOfferView {
            uri: offer.uri.clone(),
            code: offer.code.clone(),
            code_display: offer.code_display(),
            host: offer.host.clone(),
            port: offer.port,
            expires_in_secs: remaining.as_secs(),
            expires_at_unix_ms: now_unix_ms + remaining.as_millis() as u64,
        }
    });

    let takeover_view = takeover.as_ref().map(|(request, deadline)| {
        let remaining = deadline.saturating_duration_since(now);
        TakeoverPendingView {
            id: request.id.clone(),
            requester: request.client_name.clone(),
            active_client: request.active_client.clone(),
            remote: request.remote.to_string(),
            expires_in_secs: remaining.as_secs(),
            expires_at_unix_ms: now_unix_ms + remaining.as_millis() as u64,
        }
    });

    let text = text_view(&status, can_restore);
    let config_view = ConfigView::from(config.clone());
    let snapshot = HostSnapshot {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        listener: ListenerState {
            port: status.port,
            listening: status.listening,
            configured_port: config.port,
            port_source: if override_port.is_some() {
                PortSource::Override
            } else {
                PortSource::Config
            },
            restart_required: status.port != config.port,
            override_port,
        },
        fingerprint: status
            .identity_fingerprint
            .as_ref()
            .map(|fingerprint| fingerprint.to_string()),
        advertisement: AdvertisementView {
            host: advertisement.host,
            port: advertisement.port,
        },
        session: SessionState {
            count: status.active_sessions as u32,
            summary: crate::status::session_summary(status.active_sessions),
            active_client: active.as_ref().map(|session| session.client_name.clone()),
            active_pairing_id: active.as_ref().map(|session| session.pairing_id.clone()),
        },
        text,
        pairings,
        pairing_offer: offer_view,
        pairing_pending: pending.map(pending_view),
        takeover_pending: takeover_view,
        autostart: AutostartView {
            enabled: autostart.enabled,
            state: match autostart.phase {
                AutostartPhase::Idle => AutostartStateName::Idle,
                AutostartPhase::Applying => AutostartStateName::Applying,
                AutostartPhase::Settled => AutostartStateName::Settled,
                AutostartPhase::Failed => AutostartStateName::Failed,
            },
            message: autostart.message,
        },
        config: config_view,
        config_warning: handles
            .config
            .warning()
            .map(|message| Notice::plain("config_invalid", message)),
    };

    BuiltSnapshot {
        snapshot,
        offer_expires: offer.as_ref().map(|offer| offer.expires_at),
        takeover_expires: takeover.as_ref().map(|(_, deadline)| *deadline),
    }
}

fn pending_view(pending: PendingPairing) -> PendingPairingView {
    PendingPairingView {
        id: pending.id,
        client_name: pending.client_name,
        remote: pending.remote.to_string(),
    }
}

fn text_view(status: &crate::status::HostStatus, can_restore: bool) -> TextStateView {
    ipc_protocol::text_view(
        status.text_state,
        status.text_notice.clone(),
        status.text_full,
        can_restore,
    )
}

/// The publisher's view of the latest state and its revision.
struct Latest {
    revision: u64,
    snapshot: HostSnapshot,
    offer_expires: Option<Instant>,
    takeover_expires: Option<Instant>,
}

/// One core-wide snapshot/delta publisher.
pub struct LiveFeed {
    tx: broadcast::Sender<ServerMessage>,
    latest: Arc<Mutex<Latest>>,
    stop: watch::Sender<bool>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl LiveFeed {
    /// Start the publisher for a running core.
    pub fn start(handles: HostHandles) -> Self {
        let first = build(&handles, Instant::now());
        let latest = Arc::new(Mutex::new(Latest {
            revision: 0,
            snapshot: first.snapshot,
            offer_expires: first.offer_expires,
            takeover_expires: first.takeover_expires,
        }));
        let (tx, _) = broadcast::channel(FEED_CAPACITY);
        let (stop, stop_rx) = watch::channel(false);
        let feed_latest = Arc::clone(&latest);
        let feed_tx = tx.clone();
        let thread = thread::Builder::new()
            .name("wandpad-live-feed".to_owned())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .expect("build the live-feed runtime");
                runtime.block_on(run_feed(handles, feed_latest, feed_tx, stop_rx));
            })
            .expect("spawn the live feed");
        Self {
            tx,
            latest,
            stop,
            thread: Mutex::new(Some(thread)),
        }
    }

    /// Subscribe to deltas. Every subscriber sees the same messages.
    pub fn subscribe(&self) -> broadcast::Receiver<ServerMessage> {
        self.tx.subscribe()
    }

    /// The latest complete snapshot and its revision.
    pub fn snapshot(&self) -> (u64, HostSnapshot) {
        let latest = self.latest.lock().expect("live feed lock");
        (latest.revision, latest.snapshot.clone())
    }

    /// Stop and join the publisher. Safe to call more than once.
    pub fn stop(&self) {
        let _ = self.stop.send(true);
        if let Some(thread) = self.thread.lock().expect("live thread lock").take() {
            let _ = thread.join();
        }
    }
}

impl Drop for LiveFeed {
    fn drop(&mut self) {
        self.stop();
    }
}

/// A typed moment sent ahead of the section deltas it implies.
enum Moment {
    None,
    Session(SessionEventKind, String),
    PairingDecided {
        id: String,
        client_name: String,
        approved: bool,
        reason_code: String,
        reason: Option<String>,
    },
    TakeoverDecided {
        id: String,
        client_name: String,
        allowed: bool,
        reason: Option<String>,
    },
}

async fn run_feed(
    handles: HostHandles,
    latest: Arc<Mutex<Latest>>,
    tx: broadcast::Sender<ServerMessage>,
    mut stop: watch::Receiver<bool>,
) {
    let mut status_changes = handles.status.subscribe_changes();
    let mut session_events = handles.status.subscribe_events();
    let mut pairing_events = handles.pairing.subscribe_changes();
    let mut takeover_events = handles.arbiter.subscribe_changes();
    let mut config_events = handles.config.subscribe_changes();
    let mut autostart_events = handles.autostart.subscribe_changes();

    loop {
        let deadline = {
            let latest = latest.lock().expect("live feed lock");
            earliest(latest.offer_expires, latest.takeover_expires)
        };

        tokio::select! {
            _ = stop.changed() => break,
            change = status_changes.recv() => {
                if change.is_err() { break; }
                refresh(&handles, &latest, &tx, Moment::None);
            }
            event = session_events.recv() => {
                match event {
                    Ok(event) => {
                        let moment = match &event {
                            SessionEvent::Started { .. } => {
                                Some(Moment::Session(SessionEventKind::Started, event.client_name().to_owned()))
                            }
                            SessionEvent::Reconnected { .. } => {
                                Some(Moment::Session(SessionEventKind::Reconnected, event.client_name().to_owned()))
                            }
                            SessionEvent::Takeover { .. } => {
                                Some(Moment::Session(SessionEventKind::Takeover, event.client_name().to_owned()))
                            }
                            // The pending section already carries the prompt;
                            // this event exists for the notifier.
                            SessionEvent::TakeoverRequested { .. } => None,
                            SessionEvent::Ended { .. } => {
                                Some(Moment::Session(SessionEventKind::Ended, event.client_name().to_owned()))
                            }
                        };
                        refresh(
                            &handles,
                            &latest,
                            &tx,
                            moment.unwrap_or(Moment::None),
                        );
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        refresh(&handles, &latest, &tx, Moment::None);
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
            event = pairing_events.recv() => {
                let moment = match event {
                    Ok(PairingEvent::PendingDecided {
                        id,
                        client_name,
                        approved,
                        reason_code,
                        reason,
                    }) => Moment::PairingDecided {
                        id,
                        client_name,
                        approved,
                        reason_code,
                        reason,
                    },
                    Ok(_) => Moment::None,
                    Err(broadcast::error::RecvError::Lagged(_)) => Moment::None,
                    Err(broadcast::error::RecvError::Closed) => break,
                };
                refresh(&handles, &latest, &tx, moment);
            }
            event = takeover_events.recv() => {
                let moment = match event {
                    Ok(TakeoverEvent::Decided {
                        id,
                        client_name,
                        allowed,
                        reason,
                    }) => Moment::TakeoverDecided {
                        id,
                        client_name,
                        allowed,
                        reason,
                    },
                    Ok(_) => Moment::None,
                    Err(broadcast::error::RecvError::Lagged(_)) => Moment::None,
                    Err(broadcast::error::RecvError::Closed) => break,
                };
                refresh(&handles, &latest, &tx, moment);
            }
            event = config_events.recv() => {
                match event {
                    Ok(crate::settings::ConfigEvent::SaveFailed { field, message }) => {
                        let _ = tx.send(ServerMessage::ConfigError {
                            proto: ipc_protocol::PROTO_VERSION,
                            field,
                            code: ipc_protocol::ErrorCode::ConfigWriteFailed,
                            message,
                        });
                    }
                    Ok(_) => refresh(&handles, &latest, &tx, Moment::None),
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        refresh(&handles, &latest, &tx, Moment::None);
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
            event = autostart_events.recv() => {
                match event {
                    Ok(AutostartEvent::Failed { .. }) | Ok(_) => {
                        refresh(&handles, &latest, &tx, Moment::None);
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        refresh(&handles, &latest, &tx, Moment::None);
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
            _ = wait_until(deadline) => {
                let now = Instant::now();
                handles.pairing.expire_due(now);
                handles.arbiter.expire_due(now);
                refresh(&handles, &latest, &tx, Moment::None);
            }
        }
    }
    let _ = tx.send(ServerMessage::Error {
        proto: ipc_protocol::PROTO_VERSION,
        code: ipc_protocol::ErrorCode::HostStopping,
        message: "the Host is shutting down".to_owned(),
    });
}

fn earliest(left: Option<Instant>, right: Option<Instant>) -> Option<Instant> {
    match (left, right) {
        (Some(left), Some(right)) => Some(left.min(right)),
        (Some(value), None) | (None, Some(value)) => Some(value),
        (None, None) => None,
    }
}

async fn wait_until(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)).await,
        None => std::future::pending().await,
    }
}

fn refresh(
    handles: &HostHandles,
    latest: &Mutex<Latest>,
    tx: &broadcast::Sender<ServerMessage>,
    moment: Moment,
) {
    let mut latest = latest.lock().expect("live feed lock");
    let built = build(handles, Instant::now());
    let revision = latest.revision.wrapping_add(1);

    match moment {
        Moment::None => {}
        Moment::Session(kind, client_name) => {
            let _ = tx.send(ServerMessage::SessionEvent {
                proto: ipc_protocol::PROTO_VERSION,
                revision,
                event: kind,
                client_name,
                session: built.snapshot.session.clone(),
            });
        }
        Moment::PairingDecided {
            id,
            client_name,
            approved,
            reason_code,
            reason,
        } => {
            let _ = tx.send(ServerMessage::PairingDecided {
                proto: ipc_protocol::PROTO_VERSION,
                revision,
                id,
                client_name,
                approved,
                reason_code,
                reason,
            });
        }
        Moment::TakeoverDecided {
            id,
            client_name,
            allowed,
            reason,
        } => {
            let _ = tx.send(ServerMessage::TakeoverDecided {
                proto: ipc_protocol::PROTO_VERSION,
                revision,
                id,
                client_name,
                allowed,
                reason,
            });
        }
    }

    for message in diff(&latest.snapshot, &built.snapshot, revision) {
        let _ = tx.send(message);
    }

    latest.revision = revision;
    latest.offer_expires = built.offer_expires;
    latest.takeover_expires = built.takeover_expires;
    latest.snapshot = built.snapshot;
}

fn diff(previous: &HostSnapshot, next: &HostSnapshot, revision: u64) -> Vec<ServerMessage> {
    let proto = ipc_protocol::PROTO_VERSION;
    let mut messages = Vec::new();

    if previous.listener != next.listener
        || previous.fingerprint != next.fingerprint
        || previous.advertisement != next.advertisement
    {
        messages.push(ServerMessage::ListenerChanged {
            proto,
            revision,
            listener: next.listener.clone(),
        });
    }
    if previous.session != next.session {
        messages.push(ServerMessage::SessionChanged {
            proto,
            revision,
            session: next.session.clone(),
        });
    }
    if previous.text != next.text {
        messages.push(ServerMessage::TextChanged {
            proto,
            revision,
            text: next.text.clone(),
        });
    }
    if previous.pairings != next.pairings {
        messages.push(ServerMessage::PairingsChanged {
            proto,
            revision,
            pairings: next.pairings.clone(),
        });
    }
    if previous.pairing_pending != next.pairing_pending {
        messages.push(ServerMessage::PairingPendingChanged {
            proto,
            revision,
            pending: next.pairing_pending.clone(),
        });
    }
    if previous.pairing_offer != next.pairing_offer {
        messages.push(ServerMessage::PairingOfferChanged {
            proto,
            revision,
            offer: next.pairing_offer.clone(),
        });
    }
    if previous.takeover_pending != next.takeover_pending {
        messages.push(ServerMessage::TakeoverPendingChanged {
            proto,
            revision,
            pending: next.takeover_pending.clone(),
        });
    }
    if previous.autostart != next.autostart {
        messages.push(ServerMessage::AutostartChanged {
            proto,
            revision,
            autostart: next.autostart.clone(),
        });
    }
    if previous.config != next.config {
        messages.push(ServerMessage::ConfigChanged {
            proto,
            revision,
            config: next.config.clone(),
        });
    }
    if previous.config_warning != next.config_warning {
        messages.push(ServerMessage::ConfigWarningChanged {
            proto,
            revision,
            warning: next.config_warning.clone(),
        });
    }
    messages
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::autostart::AutostartPhase;
    use crate::config::Config;

    fn handles(
        status: StatusHandle,
        config: ConfigHandle,
        autostart: AutostartHandle,
    ) -> HostHandles {
        let advertisement = crate::pairing::HostAdvertisement {
            host: "127.0.0.1".to_owned(),
            port: status.snapshot().port,
            fingerprint: String::new(),
            name: "wandpad".to_owned(),
        };
        HostHandles::with_core(
            status,
            Control::new(),
            crate::net::DisconnectHandle::new().0,
            Arc::new(PairingManager::in_memory(advertisement)),
            Arc::new(Arbiter::new()),
            config,
            autostart,
            None,
            Capabilities::ALL,
        )
    }

    fn wait_for(mut condition: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if condition() {
                return;
            }
            thread::sleep(Duration::from_millis(5));
        }
        panic!("condition was not met before the deadline");
    }

    #[test]
    fn a_failed_autostart_toggle_reverts_the_switch_and_the_saved_value() {
        let status = StatusHandle::new(17321);
        let config = ConfigHandle::memory(Config::default());
        let autostart = AutostartHandle::new(Arc::new(|_| Err("access denied".to_owned())));
        let handles = handles(status, config, autostart);

        let accepted = handles
            .apply_set(ConfigField::Autostart(true))
            .expect("accept the switch");
        assert!(accepted.autostart, "the value applies before the write");

        wait_for(|| handles.autostart().state().phase == AutostartPhase::Failed);

        let state = handles.autostart().state();
        assert!(!state.enabled, "the switch reverts to the previous value");
        assert_eq!(
            state.message.as_deref(),
            Some("access denied"),
            "the reason is visible"
        );
        assert!(
            !handles.config().config().autostart,
            "the saved value reverts with the switch"
        );
    }

    #[test]
    fn a_saved_port_change_requires_a_restart_and_an_override_is_marked() {
        let status = StatusHandle::new(17321);
        status.set_listening(17321);
        let config = ConfigHandle::with_settle(
            Config::default(),
            None,
            None,
            Some(19000),
            Duration::from_millis(5),
        );
        let handles = handles(status, config, AutostartHandle::noop());
        handles
            .config()
            .set(ConfigField::Port(18000))
            .expect("save a new port");

        let built = build(&handles, Instant::now());

        assert_eq!(built.snapshot.listener.port, 17321, "the live port stays");
        assert_eq!(built.snapshot.listener.configured_port, 18000);
        assert!(
            built.snapshot.listener.restart_required,
            "a saved change is labelled restart-required"
        );
        assert_eq!(
            built.snapshot.listener.port_source,
            PortSource::Override,
            "this run used --port"
        );
        assert_eq!(built.snapshot.listener.override_port, Some(19000));
    }
}
