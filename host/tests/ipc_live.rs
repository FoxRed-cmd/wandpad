//! Core-side acceptance for the live snapshot and delta channel (#26).
//!
//! The core is assembled in-process from the same pieces `cli::host` uses: a
//! real TLS WebSocket listener with [`FakeBackend`], a real identity and
//! Pairing store in a temporary directory, the core-owned settings handle and
//! the background autostart handle. The IPC channel and every subscriber use
//! the real transport. No egui or WinUI is involved, so this runs on Windows
//! without a UI toolkit.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use common::{
    TempDir, advertisement, authenticate, client_config, connect, generate_identity,
    issue_pairing_named,
};
use wandpad::arbiter::Arbiter;
use wandpad::autostart::{Applier, AutostartHandle, AutostartPhase};
use wandpad::config::Config;
use wandpad::ipc::{self, Client, ClientError};
use wandpad::ipc_protocol::{
    AutostartStateName, ConfigView, ErrorCode, HostSnapshot, ServerMessage, SessionEventKind,
};
use wandpad::live::HostHandles;
use wandpad::net::{DisconnectHandle, Server};
use wandpad::pairing::{
    HostAdvertisement, PairDecision, PairSubmission, PairingManager, PairingOffer,
};
use wandpad::proto::Capability;
use wandpad::session::SessionConfig;
use wandpad::settings::{ConfigField, ConfigHandle};
use wandpad::single_instance::Control;
use wandpad::status::{SessionEvent, StatusHandle};
use wandpad::text::TextState;

static NEXT_CHANNEL: AtomicU64 = AtomicU64::new(0);

fn channel_name() -> String {
    format!(
        "wandpad-ipc-live-{}-{}",
        std::process::id(),
        NEXT_CHANNEL.fetch_add(1, Ordering::Relaxed)
    )
}

struct Core {
    runtime: Option<tokio::runtime::Runtime>,
    dir: TempDir,
    status: StatusHandle,
    pairing: Arc<PairingManager>,
    arbiter: Arc<Arbiter>,
    #[allow(dead_code)]
    disconnects: DisconnectHandle,
    config: ConfigHandle,
    autostart: AutostartHandle,
    address: std::net::SocketAddr,
    certificate: rustls::pki_types::CertificateDer<'static>,
    name: String,
    ipc: Option<ipc::Server>,
    shutdown: Option<tokio::sync::oneshot::Sender<()>>,
}

impl Core {
    fn start(label: &str, autostart: Option<Arc<Applier>>) -> Self {
        Self::start_with(label, autostart, wandpad::input::Capabilities::ALL)
    }

    fn start_with(
        label: &str,
        autostart: Option<Arc<Applier>>,
        capabilities: wandpad::input::Capabilities,
    ) -> Self {
        let dir = TempDir::new(label);
        let identity = generate_identity(dir.path());
        let certificate = identity.certificate().clone();
        let status = StatusHandle::new(0);
        let pairing = Arc::new(
            PairingManager::load(dir.path().join("pairings.toml"), advertisement(0))
                .expect("load the pairing store"),
        );
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("build the test runtime");
        let server = runtime
            .block_on(Server::bind_with_status(
                ("127.0.0.1", 0),
                Arc::new(wandpad::input::FakeBackend::with_capabilities(capabilities)),
                None,
                SessionConfig::default(),
                status.clone(),
                identity,
                Arc::clone(&pairing),
            ))
            .expect("bind the test listener");
        let address = server.local_addr().expect("read the listener address");
        pairing.configure(advertisement(address.port()));
        let arbiter = server.arbiter();
        let disconnects = server.disconnect_handle();
        let (shutdown, stopped) = tokio::sync::oneshot::channel();
        runtime.spawn(async move {
            server
                .serve(async move {
                    let _ = stopped.await;
                })
                .await
                .expect("serve the test listener");
        });

        let config = ConfigHandle::with_settle(
            Config::default(),
            Some(dir.path().join("config.toml")),
            None,
            None,
            Duration::from_millis(20),
        );
        let autostart = AutostartHandle::new(autostart.unwrap_or_else(|| Arc::new(|_| Ok(()))));
        let handles = HostHandles::with_core(
            status.clone(),
            Control::new(),
            disconnects.clone(),
            Arc::clone(&pairing),
            Arc::clone(&arbiter),
            config.clone(),
            autostart.clone(),
            None,
            capabilities,
        );
        let name = channel_name();
        let ipc = ipc::Server::start(&name, handles).expect("start the local channel");
        Self {
            runtime: Some(runtime),
            dir,
            status,
            pairing,
            arbiter,
            disconnects,
            config,
            autostart,
            address,
            certificate,
            name,
            ipc: Some(ipc),
            shutdown: Some(shutdown),
        }
    }

    fn subscribe(&self) -> (Client, HostSnapshot) {
        let mut client = Client::connect_live(&self.name).expect("connect a live subscriber");
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("bound the test reads");
        let snapshot = client.subscribe().expect("receive the snapshot");
        (client, snapshot)
    }

    fn url(&self) -> String {
        format!("wss://{}/", self.address)
    }

    fn runtime(&self) -> &tokio::runtime::Runtime {
        self.runtime.as_ref().expect("the test runtime is alive")
    }

    fn config_path(&self) -> std::path::PathBuf {
        self.dir.path().join("config.toml")
    }

    fn start_offer(&self) -> PairingOffer {
        self.pairing.start_pairing(Instant::now())
    }

    fn submit(&self, offer: &PairingOffer, client_name: &str) -> String {
        match self.pairing.submit_pair(
            &offer.code,
            client_name,
            "127.0.0.1".parse().expect("an IP address"),
            Instant::now(),
        ) {
            PairSubmission::Pending { id, .. } => id,
            other => panic!("the offer should have created a pending request: {other:?}"),
        }
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        self.ipc.take();
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_timeout(Duration::from_secs(1));
        }
        self.config.shutdown();
    }
}

fn wait_for(client: &mut Client, mut matches: impl FnMut(&ServerMessage) -> bool) -> ServerMessage {
    loop {
        let message = client.next_message().expect("read the next Host message");
        if matches(&message) {
            return message;
        }
    }
}

fn wait_until(mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if condition() {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("the condition was not met before the deadline");
}

#[test]
fn a_fresh_subscriber_gets_the_complete_state_in_one_snapshot() {
    let core = Core::start("ipc-snapshot", None);
    let (pairing_id, _secret) = issue_pairing_named(&core.pairing, "Phone A");
    core.arbiter.admit(&pairing_id, "Phone A");
    core.status.session_started_with(SessionEvent::Started {
        client_name: "Phone A".to_owned(),
    });
    let offer = core.start_offer();
    core.submit(&offer, "Phone B");
    core.arbiter.request_takeover(
        "pair-2",
        "Phone B",
        "127.0.0.1".parse().expect("an IP address"),
        Instant::now(),
    );
    core.status.set_text(
        TextState::RestoreFailed,
        Some("the restore token expired".to_owned()),
        false,
    );
    core.config
        .set(ConfigField::Sensitivity(1.5))
        .expect("accept sensitivity");
    core.autostart.apply(true);
    wait_until(|| core.autostart.state().phase == AutostartPhase::Settled);

    let (_client, snapshot) = core.subscribe();

    assert!(snapshot.listener.listening, "the listener is reported");
    assert_eq!(snapshot.listener.port, core.address.port());
    assert!(snapshot.listener.restart_required);
    assert!(snapshot.fingerprint.is_some(), "the identity is reported");
    assert_eq!(snapshot.session.count, 1);
    assert_eq!(snapshot.session.active_client.as_deref(), Some("Phone A"));
    assert_eq!(
        snapshot.session.active_pairing_id.as_deref(),
        Some(pairing_id.as_str())
    );
    assert_eq!(snapshot.text.state, "restore_failed");
    assert_eq!(snapshot.text.label, "restore failed");
    assert!(!snapshot.text.text_full);
    assert_eq!(
        snapshot
            .text
            .notice
            .as_ref()
            .map(|notice| notice.code.as_str()),
        Some("text_restore_failed")
    );
    assert_eq!(snapshot.pairings.len(), 1);
    assert!(snapshot.pairings[0].connected);
    assert_eq!(
        snapshot.pairings[0].name, "Phone A",
        "the saved pairing is listed"
    );
    assert_eq!(
        snapshot
            .pairing_offer
            .as_ref()
            .map(|offer| offer.code.clone()),
        Some(offer.code.clone())
    );
    assert_eq!(
        snapshot
            .pairing_pending
            .as_ref()
            .map(|pending| pending.client_name.as_str()),
        Some("Phone B")
    );
    assert_eq!(
        snapshot
            .takeover_pending
            .as_ref()
            .map(|pending| (pending.requester.as_str(), pending.active_client.as_str())),
        Some(("Phone B", "Phone A"))
    );
    assert!(snapshot.autostart.enabled);
    assert_eq!(snapshot.autostart.state, AutostartStateName::Settled);
    assert_eq!(snapshot.config.sensitivity, 1.5);
    assert!(snapshot.config_warning.is_none());
}

#[test]
fn a_pairing_offer_request_and_approval_produce_deltas() {
    let core = Core::start("ipc-pairing", None);
    let (mut client, snapshot) = core.subscribe();
    assert!(snapshot.pairing_offer.is_none());

    let offer = core.start_offer();
    let message = wait_for(&mut client, |message| {
        matches!(message, ServerMessage::PairingOfferChanged { .. })
    });
    let ServerMessage::PairingOfferChanged {
        offer: Some(view), ..
    } = message
    else {
        panic!("the offer delta must carry a value");
    };
    assert_eq!(view.code, offer.code);

    let id = core.submit(&offer, "Phone B");
    let message = wait_for(&mut client, |message| {
        matches!(
            message,
            ServerMessage::PairingPendingChanged {
                pending: Some(_),
                ..
            }
        )
    });
    let ServerMessage::PairingPendingChanged {
        pending: Some(pending),
        ..
    } = message
    else {
        unreachable!()
    };
    assert_eq!(pending.id, id);
    assert_eq!(pending.client_name, "Phone B");

    core.pairing
        .approve(
            &id,
            vec![Capability::Mouse, Capability::Keyboard],
            Instant::now(),
        )
        .expect("approve the request");
    let message = wait_for(&mut client, |message| {
        matches!(message, ServerMessage::PairingDecided { .. })
    });
    let ServerMessage::PairingDecided {
        approved,
        id: decided,
        ..
    } = message
    else {
        unreachable!()
    };
    assert!(approved);
    assert_eq!(decided, id);

    let message = wait_for(&mut client, |message| {
        matches!(
            message,
            ServerMessage::PairingsChanged { pairings, .. } if pairings.len() == 1
        )
    });
    let ServerMessage::PairingsChanged { pairings, .. } = message else {
        unreachable!()
    };
    assert_eq!(pairings[0].name, "Phone B");
    assert!(!pairings[0].connected);
    wait_for(&mut client, |message| {
        matches!(
            message,
            ServerMessage::PairingPendingChanged { pending: None, .. }
        )
    });
    wait_for(&mut client, |message| {
        matches!(
            message,
            ServerMessage::PairingOfferChanged { offer: None, .. }
        )
    });
}

#[test]
fn a_pairing_denial_and_an_offer_expiry_produce_deltas() {
    let core = Core::start("ipc-pairing-deny", None);
    let (mut client, _) = core.subscribe();

    let offer = core.start_offer();
    wait_for(&mut client, |message| {
        matches!(
            message,
            ServerMessage::PairingOfferChanged { offer: Some(_), .. }
        )
    });
    let id = core.submit(&offer, "Phone C");
    wait_for(&mut client, |message| {
        matches!(
            message,
            ServerMessage::PairingPendingChanged {
                pending: Some(_),
                ..
            }
        )
    });

    assert!(core.pairing.deny(&id, "the Host denied it"));
    let message = wait_for(&mut client, |message| {
        matches!(message, ServerMessage::PairingDecided { .. })
    });
    let ServerMessage::PairingDecided {
        approved, reason, ..
    } = message
    else {
        unreachable!()
    };
    assert!(!approved);
    assert_eq!(reason.as_deref(), Some("the Host denied it"));

    let _offer = core.start_offer();
    wait_for(&mut client, |message| {
        matches!(
            message,
            ServerMessage::PairingOfferChanged { offer: Some(_), .. }
        )
    });
    core.pairing
        .expire_due(Instant::now() + Duration::from_secs(121));
    wait_for(&mut client, |message| {
        matches!(
            message,
            ServerMessage::PairingOfferChanged { offer: None, .. }
        )
    });
}

#[test]
fn takeover_pending_allow_and_deny_produce_deltas() {
    let core = Core::start("ipc-takeover", None);
    let (pairing_id, _secret) = issue_pairing_named(&core.pairing, "Phone A");
    core.arbiter.admit(&pairing_id, "Phone A");
    core.status.session_started_with(SessionEvent::Started {
        client_name: "Phone A".to_owned(),
    });
    let (mut client, _) = core.subscribe();

    core.arbiter.request_takeover(
        "pair-2",
        "Phone B",
        "127.0.0.1".parse().expect("an IP address"),
        Instant::now(),
    );
    let message = wait_for(&mut client, |message| {
        matches!(
            message,
            ServerMessage::TakeoverPendingChanged {
                pending: Some(_),
                ..
            }
        )
    });
    let ServerMessage::TakeoverPendingChanged {
        pending: Some(pending),
        ..
    } = message
    else {
        unreachable!()
    };
    assert_eq!(pending.requester, "Phone B");
    assert_eq!(pending.active_client, "Phone A");

    let pending = core.arbiter.pending().expect("a pending request");
    core.arbiter.deny(&pending.id, "not now");
    let message = wait_for(&mut client, |message| {
        matches!(message, ServerMessage::TakeoverDecided { .. })
    });
    let ServerMessage::TakeoverDecided {
        allowed, reason, ..
    } = message
    else {
        unreachable!()
    };
    assert!(!allowed);
    assert_eq!(reason.as_deref(), Some("not now"));
    wait_for(&mut client, |message| {
        matches!(
            message,
            ServerMessage::TakeoverPendingChanged { pending: None, .. }
        )
    });

    core.arbiter.request_takeover(
        "pair-2",
        "Phone B",
        "127.0.0.1".parse().expect("an IP address"),
        Instant::now(),
    );
    wait_for(&mut client, |message| {
        matches!(
            message,
            ServerMessage::TakeoverPendingChanged {
                pending: Some(_),
                ..
            }
        )
    });
    let pending = core.arbiter.pending().expect("a pending request");
    core.arbiter.allow(&pending.id).expect("allow");
    let message = wait_for(&mut client, |message| {
        matches!(
            message,
            ServerMessage::TakeoverDecided { allowed: true, .. }
        )
    });
    assert!(matches!(message, ServerMessage::TakeoverDecided { .. }));
    wait_for(&mut client, |message| {
        matches!(
            message,
            ServerMessage::SessionChanged { session, .. }
                if session.active_client.as_deref() == Some("Phone B")
        )
    });
}

#[test]
fn a_takeover_request_expires_without_polling() {
    let core = Core::start("ipc-takeover-expiry", None);
    let (pairing_id, _secret) = issue_pairing_named(&core.pairing, "Phone A");
    core.arbiter.admit(&pairing_id, "Phone A");
    core.status.session_started_with(SessionEvent::Started {
        client_name: "Phone A".to_owned(),
    });
    let (mut client, _) = core.subscribe();

    let outcome = core.arbiter.request_takeover(
        "pair-2",
        "Phone B",
        "127.0.0.1".parse().expect("an IP address"),
        Instant::now(),
    );
    let wandpad::arbiter::RequestOutcome::Pending { expires_at, .. } = outcome else {
        panic!("the request should be pending");
    };
    wait_for(&mut client, |message| {
        matches!(
            message,
            ServerMessage::TakeoverPendingChanged {
                pending: Some(_),
                ..
            }
        )
    });

    core.arbiter
        .expire_due(expires_at + Duration::from_millis(1));
    wait_for(&mut client, |message| {
        matches!(
            message,
            ServerMessage::TakeoverDecided { allowed: false, .. }
        )
    });
    wait_for(&mut client, |message| {
        matches!(
            message,
            ServerMessage::TakeoverPendingChanged { pending: None, .. }
        )
    });
}

#[test]
fn a_real_session_start_and_end_are_broadcast() {
    let core = Core::start("ipc-session", None);
    let (pairing_id, secret) = issue_pairing_named(&core.pairing, "Phone A");
    let (mut subscriber, _) = core.subscribe();

    let config = client_config(core.certificate.clone());
    let mut socket = core
        .runtime()
        .block_on(connect(&core.url(), config))
        .expect("connect the real WebSocket client");
    core.runtime()
        .block_on(authenticate(&mut socket, &pairing_id, &secret));

    let message = wait_for(&mut subscriber, |message| {
        matches!(
            message,
            ServerMessage::SessionEvent {
                event: SessionEventKind::Started,
                ..
            }
        )
    });
    let ServerMessage::SessionEvent { session, .. } = message else {
        unreachable!()
    };
    assert_eq!(session.count, 1);
    assert_eq!(session.active_client.as_deref(), Some("Phone A"));

    drop(socket);
    let message = wait_for(&mut subscriber, |message| {
        matches!(
            message,
            ServerMessage::SessionEvent {
                event: SessionEventKind::Ended,
                ..
            }
        )
    });
    let ServerMessage::SessionEvent { session, .. } = message else {
        unreachable!()
    };
    assert_eq!(session.count, 0);
    assert!(session.active_client.is_none());
}

#[test]
fn a_set_is_echoed_persisted_and_marks_the_port_restart_required() {
    let core = Core::start("ipc-set", None);
    let (mut subscriber, snapshot) = core.subscribe();
    assert_eq!(snapshot.config.port, 17321);

    let mut setter = Client::connect(&core.name).expect("connect the setter");
    let response = setter.set(ConfigField::Port(18001)).expect("set the port");
    let ServerMessage::SetAck {
        field,
        value,
        config,
        ..
    } = response
    else {
        panic!("the set must be acknowledged, got {response:?}");
    };
    assert_eq!(field, "port");
    assert_eq!(value, serde_json::json!(18001));
    assert_eq!(config.port, 18001);

    wait_until(|| {
        Config::load_from(&core.config_path())
            .map(|config| config.port == 18001)
            .unwrap_or(false)
    });

    let message = wait_for(&mut subscriber, |message| {
        matches!(
            message,
            ServerMessage::ListenerChanged { listener, .. } if listener.restart_required
        )
    });
    assert!(matches!(message, ServerMessage::ListenerChanged { .. }));
    let message = wait_for(&mut subscriber, |message| {
        matches!(message, ServerMessage::ConfigChanged { .. })
    });
    let ServerMessage::ConfigChanged { config, .. } = message else {
        unreachable!()
    };
    assert_eq!(config.port, 18001);
}

#[test]
fn an_unknown_set_field_is_a_typed_error() {
    let core = Core::start("ipc-set-unknown", None);
    let mut setter = Client::connect(&core.name).expect("connect the setter");
    let response = setter
        .set_raw("bogus", serde_json::json!(1))
        .expect("send the set");
    let ServerMessage::Error { code, message, .. } = response else {
        panic!("an unknown field must be an error, got {response:?}");
    };
    assert_eq!(code, ErrorCode::UnknownField);
    assert!(message.contains("bogus"), "{message}");
}

#[test]
fn a_config_write_failure_is_a_typed_event() {
    let core = Core::start("ipc-set-failure", None);
    // A directory at the file path makes the atomic replace fail on both
    // platforms.
    std::fs::create_dir_all(core.config_path()).expect("create a directory at the config path");
    let (mut subscriber, _) = core.subscribe();
    let mut setter = Client::connect(&core.name).expect("connect the setter");
    let response = setter.set(ConfigField::Port(18002)).expect("set the port");
    assert!(matches!(response, ServerMessage::SetAck { .. }));

    let message = wait_for(&mut subscriber, |message| {
        matches!(message, ServerMessage::ConfigError { .. })
    });
    let ServerMessage::ConfigError {
        code,
        message,
        field,
        ..
    } = message
    else {
        unreachable!()
    };
    assert_eq!(code, ErrorCode::ConfigWriteFailed);
    assert_eq!(field.as_deref(), Some("port"));
    assert!(message.contains("config.toml"), "{message}");
    assert_eq!(
        core.config.config().port,
        18002,
        "the accepted value survives the failed write"
    );
}

#[test]
fn autostart_applies_in_the_background_and_reports_failure() {
    let core = Core::start(
        "ipc-autostart",
        Some(Arc::new(
            |_| Err("the HKCU Run key is read-only".to_owned()),
        )),
    );
    let (mut subscriber, _) = core.subscribe();
    let mut setter = Client::connect(&core.name).expect("connect the setter");
    let response = setter
        .set(ConfigField::Autostart(true))
        .expect("remember autostart");
    assert!(matches!(response, ServerMessage::SetAck { .. }));

    let message = wait_for(&mut subscriber, |message| {
        matches!(
            message,
            ServerMessage::AutostartChanged { autostart, .. }
                if autostart.state == AutostartStateName::Failed
        )
    });
    let ServerMessage::AutostartChanged { autostart, .. } = message else {
        unreachable!()
    };
    assert!(
        !autostart.enabled,
        "the switch reverts to the value the system kept"
    );
    assert_eq!(
        autostart.message.as_deref(),
        Some("the HKCU Run key is read-only")
    );
    assert!(
        !core.config.config().autostart,
        "the remembered value reverts with the switch"
    );
}

#[test]
fn a_config_warning_is_in_the_snapshot_and_arrives_as_a_delta() {
    let core = Core::start("ipc-warning", None);
    let (mut subscriber, snapshot) = core.subscribe();
    assert!(snapshot.config_warning.is_none());

    core.config
        .set_warning(Some("config.toml is not valid Host config".to_owned()));
    let message = wait_for(&mut subscriber, |message| {
        matches!(
            message,
            ServerMessage::ConfigWarningChanged {
                warning: Some(_),
                ..
            }
        )
    });
    let ServerMessage::ConfigWarningChanged {
        warning: Some(warning),
        ..
    } = message
    else {
        unreachable!()
    };
    assert_eq!(warning.code, "config_invalid");
    assert!(warning.message.contains("not valid"), "{}", warning.message);
}

#[test]
fn listener_and_text_changes_are_deltas_not_polls() {
    let core = Core::start("ipc-listener", None);
    let (mut subscriber, _) = core.subscribe();

    core.status.set_stopped();
    let message = wait_for(&mut subscriber, |message| {
        matches!(
            message,
            ServerMessage::ListenerChanged { listener, .. } if !listener.listening
        )
    });
    assert!(matches!(message, ServerMessage::ListenerChanged { .. }));

    core.status.set_listening(core.address.port());
    wait_for(&mut subscriber, |message| {
        matches!(
            message,
            ServerMessage::ListenerChanged { listener, .. } if listener.listening
        )
    });

    core.status.set_text(TextState::Granted, None, true);
    wait_for(&mut subscriber, |message| {
        matches!(
            message,
            ServerMessage::TextChanged { text, .. } if text.text_full
        )
    });
}

#[test]
fn two_subscribers_both_receive_deltas_and_disconnecting_one_changes_nothing() {
    let core = Core::start("ipc-two", None);
    let (pairing_id, _secret) = issue_pairing_named(&core.pairing, "Phone A");
    core.arbiter.admit(&pairing_id, "Phone A");
    core.status.session_started_with(SessionEvent::Started {
        client_name: "Phone A".to_owned(),
    });
    let (mut first, _) = core.subscribe();
    let (mut second, _) = core.subscribe();

    let offer = core.start_offer();
    for client in [&mut first, &mut second] {
        let message = wait_for(client, |message| {
            matches!(
                message,
                ServerMessage::PairingOfferChanged { offer: Some(_), .. }
            )
        });
        let ServerMessage::PairingOfferChanged {
            offer: Some(view), ..
        } = message
        else {
            unreachable!()
        };
        assert_eq!(view.code, offer.code);
    }

    drop(first);
    core.pairing.cancel_pairing();
    wait_for(&mut second, |message| {
        matches!(
            message,
            ServerMessage::PairingOfferChanged { offer: None, .. }
        )
    });

    // The disconnected subscriber did not disturb the Session or other clients.
    assert_eq!(core.status.snapshot().active_sessions, 1);
    let (_third, snapshot) = core.subscribe();
    assert_eq!(snapshot.session.active_client.as_deref(), Some("Phone A"));
    assert!(snapshot.pairing_offer.is_none());
}

#[test]
fn the_documented_config_view_matches_the_typed_core_config() {
    let core = Core::start("ipc-config-view", None);
    let (_client, snapshot) = core.subscribe();
    let expected = ConfigView::from(core.config.config());
    assert_eq!(snapshot.config, expected);
}

#[test]
fn pairing_start_creates_an_offer_and_cancel_ends_it_over_the_channel() {
    let core = Core::start("ipc-pairing-start", None);
    let (mut subscriber, snapshot) = core.subscribe();
    assert!(snapshot.pairing_offer.is_none());
    assert_eq!(
        snapshot.advertisement.port,
        core.address.port(),
        "the manual path advertises the live listener"
    );

    let mut client = Client::connect(&core.name).expect("connect the window");
    assert_eq!(
        client.pairing_start().expect("start a pairing offer"),
        "pairing offer created"
    );

    let message = wait_for(&mut subscriber, |message| {
        matches!(
            message,
            ServerMessage::PairingOfferChanged { offer: Some(_), .. }
        )
    });
    let ServerMessage::PairingOfferChanged {
        offer: Some(offer), ..
    } = message
    else {
        unreachable!()
    };
    assert_eq!(offer.code.len(), 6);
    assert_eq!(offer.code_display.len(), 7);
    assert!(offer.uri.starts_with("wandpad://pair?"));
    assert!(offer.uri.contains("token="));
    assert_eq!(offer.host, core.pairing.advertisement().host);
    assert_eq!(offer.port, core.address.port());
    assert!(offer.expires_in_secs <= 120 && offer.expires_in_secs > 0);

    assert_eq!(
        client.pairing_cancel().expect("cancel the offer"),
        "pairing offer cancelled"
    );
    wait_for(&mut subscriber, |message| {
        matches!(
            message,
            ServerMessage::PairingOfferChanged { offer: None, .. }
        )
    });
    assert!(core.pairing.current_pairing(Instant::now()).is_none());
}

#[test]
fn starting_a_pairing_refreshes_a_stale_discovered_address() {
    let core = Core::start("ipc-pairing-refresh", None);
    let stale = core.pairing.advertisement();
    core.pairing.configure(HostAdvertisement {
        host: "203.0.113.9".to_owned(),
        ..stale
    });

    let mut client = Client::connect(&core.name).expect("connect the window");
    assert_eq!(
        client.pairing_start().expect("start a pairing offer"),
        "pairing offer created"
    );

    let expected = core.pairing.advertisement().host.clone();
    let offer = core
        .pairing
        .current_pairing(Instant::now())
        .expect("the offer is live");
    assert_ne!(
        expected, "203.0.113.9",
        "starting the offer replaces the stale address"
    );
    assert_eq!(offer.host, expected);
}

#[test]
fn an_explicit_advertisement_is_kept_when_an_offer_starts() {
    let core = Core::start("ipc-pairing-pinned", None);
    let pinned = core.pairing.advertisement();
    core.pairing.configure(HostAdvertisement {
        host: "203.0.113.9".to_owned(),
        ..pinned
    });
    core.pairing.pin_advertisement();

    let mut client = Client::connect(&core.name).expect("connect the window");
    assert_eq!(
        client.pairing_start().expect("start a pairing offer"),
        "pairing offer created"
    );

    let offer = core
        .pairing
        .current_pairing(Instant::now())
        .expect("the offer is live");
    assert_eq!(core.pairing.advertisement().host, "203.0.113.9");
    assert_eq!(offer.host, "203.0.113.9");
}

#[test]
fn approving_over_the_channel_grants_only_the_backend_capabilities_and_never_sends_the_secret() {
    let core = Core::start_with(
        "ipc-pairing-approve",
        None,
        wandpad::input::Capabilities::MOUSE_ONLY,
    );
    let (mut subscriber, _) = core.subscribe();

    let offer = core.start_offer();
    wait_for(&mut subscriber, |message| {
        matches!(
            message,
            ServerMessage::PairingOfferChanged { offer: Some(_), .. }
        )
    });
    let id = core.submit(&offer, "Phone C");
    wait_for(&mut subscriber, |message| {
        matches!(
            message,
            ServerMessage::PairingPendingChanged {
                pending: Some(_),
                ..
            }
        )
    });

    let mut client = Client::connect(&core.name).expect("connect the window");
    assert_eq!(
        client.pairing_approve(&id).expect("approve the request"),
        "pairing approved"
    );

    let mut received = Vec::new();
    let message = wait_for(&mut subscriber, |message| {
        matches!(message, ServerMessage::PairingDecided { .. })
    });
    let ServerMessage::PairingDecided {
        approved,
        reason_code,
        reason,
        ..
    } = message.clone()
    else {
        unreachable!()
    };
    assert!(approved);
    assert_eq!(reason_code, "approved");
    assert!(reason.is_none());
    received.push(message);

    let message = wait_for(&mut subscriber, |message| {
        matches!(
            message,
            ServerMessage::PairingsChanged { pairings, .. } if pairings.len() == 1
        )
    });
    let ServerMessage::PairingsChanged { pairings, .. } = &message else {
        unreachable!()
    };
    assert_eq!(pairings[0].name, "Phone C");
    assert_eq!(
        pairings[0].capabilities,
        vec![Capability::Mouse],
        "a mouse-only Host never grants the keyboard"
    );
    received.push(message);

    // The secret is persisted for the phone and appears in no local-channel
    // message: the window only ever needs to know that the pairing exists.
    let stored = std::fs::read_to_string(core.dir.path().join("pairings.toml"))
        .expect("the pairing store is written");
    let secret = stored
        .lines()
        .find_map(|line| line.trim().strip_prefix("secret = \""))
        .and_then(|rest| rest.strip_suffix('"'))
        .expect("the store has a secret");
    assert_eq!(secret.len(), 64);
    for message in &received {
        let text = serde_json::to_string(message).expect("serialise the message");
        assert!(
            !text.contains(secret),
            "the pairing secret must never cross the local channel"
        );
    }
}

#[test]
fn denying_over_the_channel_tells_the_phone_why() {
    let core = Core::start("ipc-pairing-deny-command", None);
    let (mut subscriber, _) = core.subscribe();
    let offer = core.start_offer();
    wait_for(&mut subscriber, |message| {
        matches!(
            message,
            ServerMessage::PairingOfferChanged { offer: Some(_), .. }
        )
    });
    let id = core.submit(&offer, "Phone C");
    wait_for(&mut subscriber, |message| {
        matches!(
            message,
            ServerMessage::PairingPendingChanged {
                pending: Some(_),
                ..
            }
        )
    });

    let mut client = Client::connect(&core.name).expect("connect the window");
    assert_eq!(
        client
            .pairing_deny(&id, Some("denied_by_user"))
            .expect("deny the request"),
        "pairing denied"
    );

    let message = wait_for(&mut subscriber, |message| {
        matches!(message, ServerMessage::PairingDecided { .. })
    });
    let ServerMessage::PairingDecided {
        approved,
        reason_code,
        reason,
        ..
    } = message
    else {
        unreachable!()
    };
    assert!(!approved);
    assert_eq!(reason_code, "denied_by_user");
    assert_eq!(
        reason.as_deref(),
        Some("the Host denied the pairing request")
    );

    // The waiting phone observes the same sentence the window shows.
    let decision = core.runtime().block_on(core.pairing.wait_for_decision(&id));
    assert_eq!(
        decision,
        PairDecision::Denied("the Host denied the pairing request".to_owned())
    );
    assert!(core.pairing.pairings().is_empty());
    assert!(core.pairing.current_pairing(Instant::now()).is_none());

    // A second decision on the same id is a typed refusal, not a lie.
    match client
        .pairing_deny(&id, Some("denied_by_user"))
        .expect_err("the request is gone")
    {
        ClientError::Refused { code, .. } => assert_eq!(code, ErrorCode::PairingNotWaiting),
        other => panic!("expected a typed refusal, got {other:?}"),
    }
}

#[test]
fn a_stale_id_is_refused_for_approve_and_deny() {
    let core = Core::start("ipc-pairing-stale", None);
    let mut client = Client::connect(&core.name).expect("connect the window");

    for error in [
        client.pairing_approve("gone").expect_err("no such request"),
        client
            .pairing_deny("gone", None)
            .expect_err("no such request"),
    ] {
        match error {
            ClientError::Refused { code, message } => {
                assert_eq!(code, ErrorCode::PairingNotWaiting);
                assert!(message.contains("no longer waiting"), "{message}");
            }
            other => panic!("expected a typed refusal, got {other:?}"),
        }
    }
}

#[test]
fn the_core_refuses_an_approval_after_the_offer_expired() {
    let core = Core::start("ipc-pairing-expiry", None);
    let (mut subscriber, _) = core.subscribe();
    let offer = core.start_offer();
    wait_for(&mut subscriber, |message| {
        matches!(
            message,
            ServerMessage::PairingOfferChanged { offer: Some(_), .. }
        )
    });
    let id = core.submit(&offer, "Phone C");
    wait_for(&mut subscriber, |message| {
        matches!(
            message,
            ServerMessage::PairingPendingChanged {
                pending: Some(_),
                ..
            }
        )
    });

    core.pairing
        .expire_due(Instant::now() + Duration::from_secs(121));

    // The window is told why the request ended, not just that it vanished.
    let message = wait_for(&mut subscriber, |message| {
        matches!(message, ServerMessage::PairingDecided { .. })
    });
    let ServerMessage::PairingDecided {
        approved,
        reason_code,
        reason,
        ..
    } = message
    else {
        unreachable!()
    };
    assert!(!approved);
    assert_eq!(reason_code, "expired");
    assert_eq!(reason.as_deref(), Some("the pairing offer expired"));
    wait_for(&mut subscriber, |message| {
        matches!(
            message,
            ServerMessage::PairingOfferChanged { offer: None, .. }
        )
    });

    // An approval cannot resurrect an expired offer, even with the right id.
    let mut client = Client::connect(&core.name).expect("connect the window");
    match client.pairing_approve(&id).expect_err("the offer expired") {
        ClientError::Refused { code, message } => {
            assert_eq!(code, ErrorCode::PairingNotWaiting);
            assert!(message.contains("no longer waiting"), "{message}");
        }
        other => panic!("expected a typed refusal, got {other:?}"),
    }
    assert!(
        core.pairing.pairings().is_empty(),
        "an expired offer stores nothing"
    );
}

#[test]
fn five_wrong_codes_still_expire_the_offer_and_the_channel_shows_it() {
    let core = Core::start("ipc-pairing-attempts", None);
    let (mut subscriber, _) = core.subscribe();
    let offer = core.start_offer();
    wait_for(&mut subscriber, |message| {
        matches!(
            message,
            ServerMessage::PairingOfferChanged { offer: Some(_), .. }
        )
    });
    let wrong = if offer.code == "000000" {
        "111111"
    } else {
        "000000"
    };
    let remote = "127.0.0.1".parse().expect("an IP address");
    let now = Instant::now();
    for _ in 0..4 {
        assert!(matches!(
            core.pairing.submit_pair(wrong, "Phone X", remote, now),
            PairSubmission::Rejected(_)
        ));
        assert!(core.pairing.current_pairing(now).is_some());
    }
    assert!(matches!(
        core.pairing.submit_pair(wrong, "Phone X", remote, now),
        PairSubmission::Rejected(_)
    ));

    wait_for(&mut subscriber, |message| {
        matches!(
            message,
            ServerMessage::PairingOfferChanged { offer: None, .. }
        )
    });
    assert!(core.pairing.current_pairing(now).is_none());
}

#[test]
fn takeover_allow_over_the_channel_evicts_with_a_reason_and_admits_the_requester() {
    let core = Core::start("ipc-takeover-allow-command", None);
    let (pairing_id, _secret) = issue_pairing_named(&core.pairing, "Phone A");
    core.arbiter.admit(&pairing_id, "Phone A");
    core.status.session_started_with(SessionEvent::Started {
        client_name: "Phone A".to_owned(),
    });
    let (mut subscriber, _) = core.subscribe();

    let outcome = core.arbiter.request_takeover(
        "pair-2",
        "Phone B",
        "127.0.0.1".parse().expect("an IP address"),
        Instant::now(),
    );
    let wandpad::arbiter::RequestOutcome::Pending { request_id, .. } = outcome else {
        panic!("the request should be pending");
    };
    wait_for(&mut subscriber, |message| {
        matches!(
            message,
            ServerMessage::TakeoverPendingChanged {
                pending: Some(_),
                ..
            }
        )
    });

    let mut client = Client::connect(&core.name).expect("connect the window");
    assert_eq!(
        client.takeover_allow(&request_id).expect("allow"),
        "takeover allowed"
    );

    let message = wait_for(&mut subscriber, |message| {
        matches!(
            message,
            ServerMessage::TakeoverDecided { allowed: true, .. }
        )
    });
    let ServerMessage::TakeoverDecided { reason, .. } = message else {
        unreachable!()
    };
    assert_eq!(reason.as_deref(), Some("taken over by Phone B"));
    wait_for(&mut subscriber, |message| {
        matches!(
            message,
            ServerMessage::SessionChanged { session, .. }
                if session.active_client.as_deref() == Some("Phone B")
        )
    });
    assert_eq!(
        core.arbiter.active().map(|active| active.client_name),
        Some("Phone B".to_owned())
    );

    // A second decision on the same id is a typed refusal, not a lie.
    match client
        .takeover_allow(&request_id)
        .expect_err("request gone")
    {
        ClientError::Refused { code, .. } => assert_eq!(code, ErrorCode::TakeoverNotWaiting),
        other => panic!("expected a typed refusal, got {other:?}"),
    }
}

#[test]
fn takeover_deny_over_the_channel_leaves_the_session_untouched_and_tells_the_requester() {
    let core = Core::start("ipc-takeover-deny-command", None);
    let (pairing_id, _secret) = issue_pairing_named(&core.pairing, "Phone A");
    let session = core.arbiter.admit(&pairing_id, "Phone A");
    let wandpad::arbiter::Admission::Admitted { session_id, .. } = session else {
        panic!("the first client owns the Host");
    };
    core.status.session_started_with(SessionEvent::Started {
        client_name: "Phone A".to_owned(),
    });
    let (mut subscriber, _) = core.subscribe();

    let outcome = core.arbiter.request_takeover(
        "pair-2",
        "Phone B",
        "127.0.0.1".parse().expect("an IP address"),
        Instant::now(),
    );
    let wandpad::arbiter::RequestOutcome::Pending { request_id, .. } = outcome else {
        panic!("the request should be pending");
    };
    wait_for(&mut subscriber, |message| {
        matches!(
            message,
            ServerMessage::TakeoverPendingChanged {
                pending: Some(_),
                ..
            }
        )
    });

    let mut client = Client::connect(&core.name).expect("connect the window");
    assert_eq!(
        client
            .takeover_deny(&request_id, Some("not now"))
            .expect("deny"),
        "takeover denied"
    );

    let message = wait_for(&mut subscriber, |message| {
        matches!(
            message,
            ServerMessage::TakeoverDecided { allowed: false, .. }
        )
    });
    let ServerMessage::TakeoverDecided { reason, .. } = message else {
        unreachable!()
    };
    assert_eq!(reason.as_deref(), Some("not now"));
    assert!(
        core.arbiter.is_active(session_id),
        "a denial leaves the current Session untouched"
    );
    assert_eq!(
        core.arbiter.active().map(|active| active.client_name),
        Some("Phone A".to_owned())
    );
}

#[test]
fn a_stale_takeover_id_is_a_typed_refusal() {
    let core = Core::start("ipc-takeover-stale", None);
    let mut client = Client::connect(&core.name).expect("connect the window");

    for error in [
        client.takeover_allow("gone").expect_err("no such request"),
        client
            .takeover_deny("gone", None)
            .expect_err("no such request"),
    ] {
        match error {
            ClientError::Refused { code, message } => {
                assert_eq!(code, ErrorCode::TakeoverNotWaiting);
                assert!(message.contains("no longer waiting"), "{message}");
            }
            other => panic!("expected a typed refusal, got {other:?}"),
        }
    }
}

#[test]
fn revoking_over_the_channel_removes_the_pairing_and_ends_its_session() {
    let core = Core::start("ipc-revoke", None);
    let (mut subscriber, snapshot) = core.subscribe();
    assert!(snapshot.pairings.is_empty());
    // The feed subscribes to pairing events inside its own thread. Make it
    // publish once, so the approval below cannot race that subscription.
    core.start_offer();
    wait_for(&mut subscriber, |message| {
        matches!(message, ServerMessage::PairingOfferChanged { .. })
    });
    let (pairing_id, secret) = issue_pairing_named(&core.pairing, "Phone A");
    wait_for(&mut subscriber, |message| {
        matches!(
            message,
            ServerMessage::PairingsChanged { pairings, .. } if pairings.len() == 1
        )
    });

    let config = client_config(core.certificate.clone());
    let mut socket = core
        .runtime()
        .block_on(connect(&core.url(), config))
        .expect("connect the real WebSocket client");
    core.runtime()
        .block_on(authenticate(&mut socket, &pairing_id, &secret));
    wait_for(&mut subscriber, |message| {
        matches!(
            message,
            ServerMessage::SessionEvent {
                event: SessionEventKind::Started,
                ..
            }
        )
    });

    let mut client = Client::connect(&core.name).expect("connect the window");
    assert_eq!(
        client.pairing_revoke(&pairing_id).expect("revoke"),
        "pairing revoked"
    );

    let message = wait_for(&mut subscriber, |message| {
        matches!(
            message,
            ServerMessage::PairingsChanged { pairings, .. } if pairings.is_empty()
        )
    });
    assert!(matches!(message, ServerMessage::PairingsChanged { .. }));
    assert!(core.pairing.pairings().is_empty());
    wait_until(|| core.status.snapshot().active_sessions == 0);

    // Revoking a Pairing that is already gone is a displayable refusal.
    match client
        .pairing_revoke(&pairing_id)
        .expect_err("already gone")
    {
        ClientError::Refused { code, message } => {
            assert_eq!(code, ErrorCode::PairingNotFound);
            assert!(message.contains("no longer saved"), "{message}");
        }
        other => panic!("expected a typed refusal, got {other:?}"),
    }
}
