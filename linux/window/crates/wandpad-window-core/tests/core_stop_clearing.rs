//! A stopped core must not leave its last snapshot looking live on any page.

use std::path::PathBuf;

use wandpad_window_core::dialog::DialogCoordinator;
use wandpad_window_core::protocol::ServerMessage;
use wandpad_window_core::state::{HostConnectionStatus, HostState};
use wandpad_window_core::viewmodels::clients::ClientsViewModel;
use wandpad_window_core::viewmodels::pairing::PairingViewModel;
use wandpad_window_core::viewmodels::settings::SettingsViewModel;
use wandpad_window_core::viewmodels::status::StatusViewModel;
use wandpad_window_core::viewmodels::takeover::TakeoverViewModel;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../protocol/ipc/fixtures")
        .join(name)
}

fn snapshot_state() -> HostState {
    let text = std::fs::read_to_string(fixture("snapshot.json")).expect("read the snapshot");
    let message: ServerMessage = serde_json::from_str(&text).expect("parse the snapshot");
    let mut state = HostState::new();
    assert!(state.apply(&message));
    state
}

#[test]
fn a_terminal_connection_clears_every_pages_projection() {
    let state = snapshot_state();

    let mut status = StatusViewModel::new();
    status.apply_state(state.clone());
    status.apply_connection(HostConnectionStatus::connected());
    assert!(status.has_snapshot());
    assert_eq!(status.port(), 17321);

    let mut pairing = PairingViewModel::new();
    pairing.apply_state(&state);
    assert!(pairing.has_offer());
    assert!(pairing.has_pending());

    let mut takeover = TakeoverViewModel::new();
    takeover.apply_state(&state);
    assert!(takeover.has_pending());

    let mut clients = ClientsViewModel::new();
    clients.apply_state(&state);
    assert!(clients.has_pairings());

    let mut settings = SettingsViewModel::new();
    settings.apply_state(state.clone());
    assert_eq!(settings.port(), 17321);
    assert!(settings.autostart_enabled());

    let mut coordinator = DialogCoordinator::new();
    coordinator.apply_state(&state);
    coordinator.queue_mut().dequeue();
    assert!(coordinator.queue().current().is_some());

    status.reset();
    pairing.reset();
    takeover.reset();
    clients.reset();
    settings.reset();
    coordinator.reset();

    // The connection card is all that remains; no stale Host values do.
    status.apply_connection(HostConnectionStatus::stopped());
    assert!(!status.has_snapshot());
    assert_eq!(status.port(), 0);
    assert_eq!(status.fingerprint(), None);
    assert!(status.is_host_unavailable());
    assert!(!status.is_connected());

    assert!(!pairing.has_offer());
    assert!(!pairing.has_live_offer());
    assert!(!pairing.has_pending());
    assert!(!pairing.has_decision());
    assert!(!pairing.has_failure());

    assert!(!takeover.has_pending());
    assert!(!takeover.has_decision());
    assert!(!takeover.has_failure());

    assert!(clients.is_empty());
    assert!(!clients.has_pairings());
    assert!(!clients.has_pending_revoke());
    assert!(!clients.has_failure());

    assert_eq!(settings.port(), 0);
    assert_eq!(settings.host_layout(), "");
    assert!(!settings.autostart_enabled());
    assert!(!settings.start_minimized());
    assert!(!settings.has_snapshot());

    assert!(coordinator.queue().current().is_none());
    assert!(coordinator.queue().pending().is_empty());
}
