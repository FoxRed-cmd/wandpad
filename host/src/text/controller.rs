//! The grant worker: a background task that owns the portal session.
//!
//! The window and the input worker never call D-Bus. They share an
//! [`Arc`]-based [`TextController`]: the UI asks for a restore or a grant, the
//! injection worker submits text in wire order, and the worker serializes both
//! behind one portal session. A fake [`PortalFactory`] drives the same worker
//! in tests, so the grant → type → revoke flow is exercised without a desktop.
//!
//! Nothing is opened automatically. The worker probes the portal (a proxy
//! connection, no dialog) and then either offers a stored restore or a fresh
//! grant; the user's click is the only thing that calls `Start`.
//!
//! Failures never panic and never block input: the worker updates the pure
//! [`GrantPolicy`], publishes the live `text_full` value and the injection
//! worker falls back to layout keycodes. Keysyms and typed text are never
//! logged.

#[cfg(test)]
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::runtime::Handle;
use tokio::sync::{mpsc, oneshot};
use tokio::time::MissedTickBehavior;

use crate::input::{BoxFuture, InputError, InputResult, TextInjector};
use crate::status::StatusHandle;

use super::policy::{Event, GrantPolicy, Snapshot};
use super::token::TokenStore;

/// How a portal interaction failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortalErrorKind {
    /// The user dismissed the dialog.
    Cancelled,
    /// The portal or desktop refused the request.
    Denied,
    /// The portal service is missing or unreachable.
    Unavailable,
}

/// A portal interaction failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortalError {
    kind: PortalErrorKind,
    message: String,
}

impl PortalError {
    pub fn new(kind: PortalErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }

    pub fn cancelled() -> Self {
        Self::new(PortalErrorKind::Cancelled, "the grant dialog was cancelled")
    }

    pub fn denied(message: impl Into<String>) -> Self {
        Self::new(PortalErrorKind::Denied, message)
    }

    pub fn unavailable(message: impl Into<String>) -> Self {
        Self::new(PortalErrorKind::Unavailable, message)
    }

    pub fn kind(&self) -> PortalErrorKind {
        self.kind
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl std::fmt::Display for PortalError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for PortalError {}

/// What a successful portal grant provides.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortalGrant {
    /// The token the portal issued for a restore next time, if any.
    pub restore_token: Option<String>,
}

/// An out-of-band event from the live portal session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortalEvent {
    /// The desktop closed the session (revoked, ended, or the screen was
    /// locked by the compositor). Full text stops being available now, not
    /// when the next `type_text` happens to fail.
    SessionClosed,
}

/// One live RemoteDesktop session with keyboard access.
///
/// The implementation is the `ashpd` adapter in [`super::portal`]; tests use
/// an in-memory fake. Methods take `&mut self` because the worker owns the
/// session and serializes every call.
pub trait PortalTransport: Send {
    /// Create a session and request keyboard access. A restore token is
    /// passed when the user asked to restore a stored grant.
    fn open(
        &mut self,
        restore_token: Option<String>,
    ) -> BoxFuture<'_, Result<PortalGrant, PortalError>>;

    /// Type one whole string through the portal, key by key.
    fn type_text(&mut self, text: &str) -> BoxFuture<'_, Result<(), PortalError>>;

    /// The receiver for events that arrive while no call is in flight, if
    /// this transport can report them.
    fn events(&mut self) -> Option<mpsc::UnboundedReceiver<PortalEvent>>;

    /// Best-effort close of the portal session.
    fn close(&mut self) -> BoxFuture<'_, ()>;
}

/// Creates the platform portal transport; fails when there is no portal.
pub trait PortalFactory: Send {
    fn create(&mut self) -> BoxFuture<'_, Result<Box<dyn PortalTransport>, PortalError>>;
}

/// Polls whether the desktop is locked.
///
/// The default Linux probe reads logind's `LockedHint`; tests drive the
/// policy directly. A failed probe returns `None` and never blocks text.
pub trait LockProbe: Send + Sync {
    fn locked(&self) -> BoxFuture<'_, Option<bool>>;
}

const LOCK_POLL_INTERVAL: Duration = Duration::from_secs(2);

enum Request {
    /// Restore a stored token when one exists, otherwise ask for a grant.
    Open,
    Type {
        text: String,
        reply: oneshot::Sender<InputResult>,
    },
    Locked(bool),
}

/// What the worker does next: a request from the UI/injector, or a portal
/// event that arrived while the worker was idle.
enum Next {
    Request(Option<Request>),
    Event(Option<PortalEvent>),
}

struct Shared {
    policy: Mutex<GrantPolicy>,
    status: StatusHandle,
}

impl Shared {
    fn apply(&self, event: Event) {
        // Publish while the policy lock is held so a reader never sees the
        // policy and the status disagree about `text_full`.
        let mut policy = self.policy.lock().expect("text policy lock");
        policy.apply(event);
        let snapshot = policy.snapshot();
        if let Some(notice) = &snapshot.notice {
            // The reason is logged once per transition; keysyms and typed
            // text are never logged here.
            eprintln!("wandpad: full text: {notice}");
        }
        self.status
            .set_text(snapshot.state, snapshot.notice, snapshot.text_full);
    }

    fn snapshot(&self) -> Snapshot {
        self.policy.lock().expect("text policy lock").snapshot()
    }

    fn text_full(&self) -> bool {
        self.snapshot().text_full
    }

    fn has_grant(&self) -> bool {
        self.policy.lock().expect("text policy lock").has_grant()
    }

    #[cfg(target_os = "linux")]
    fn is_clipboard_lost(&self) -> bool {
        self.policy
            .lock()
            .expect("text policy lock")
            .is_clipboard_lost()
    }
}

/// The Host's handle to the full-text worker.
///
/// Cloning is cheap and shares the same worker and state.
#[derive(Clone)]
pub struct TextController {
    shared: Arc<Shared>,
    requests: mpsc::UnboundedSender<Request>,
    /// Counts window-initiated open requests so the IPC layer's wiring can be
    /// tested without a desktop portal.
    #[cfg(test)]
    opened: Arc<AtomicUsize>,
}

impl TextController {
    /// A controller with no worker: one initial event sets the state, and the
    /// request channel has no receiver, so a grant request is a no-op.
    fn closed(status: StatusHandle, event: Event) -> Self {
        let shared = Arc::new(Shared {
            policy: Mutex::new(GrantPolicy::new()),
            status,
        });
        shared.apply(event);
        let (requests, _receiver) = mpsc::unbounded_channel();
        Self {
            shared,
            requests,
            #[cfg(test)]
            opened: Arc::new(AtomicUsize::new(0)),
        }
    }

    /// A controller for a backend that has no portal (X11, Windows, fake).
    ///
    /// It publishes `unavailable` so `text_full` is truthful, and keeps the
    /// worker channel closed: a grant request is a no-op.
    pub fn without_portal(status: StatusHandle, reason: impl Into<String>) -> Self {
        Self::closed(status, Event::NoPortal(reason.into()))
    }

    /// A controller for a backend that types arbitrary Unicode itself.
    ///
    /// Windows `SendInput` and X11's keysym remap need no desktop portal, so
    /// `text_full` is true for as long as the backend is alive. The worker
    /// channel stays closed because there is nothing to grant; Commands reach
    /// the backend directly instead of a [`TextInjector`].
    pub fn native(status: StatusHandle) -> Self {
        Self::closed(status, Event::Native)
    }

    /// A controller for the wlroots data-control clipboard path.
    ///
    /// The clipboard needs no grant, so `text_full` is true while it is
    /// usable; [`TextController::clipboard_lost`] flips it to false and keeps
    /// the Session on layout keycodes. The worker channel stays closed.
    pub fn clipboard(status: StatusHandle) -> Self {
        Self::closed(status, Event::ClipboardReady)
    }

    /// Report that the clipboard stopped working and degrade the live value.
    pub fn clipboard_lost(&self, reason: impl Into<String>) {
        self.shared.apply(Event::ClipboardLost(reason.into()));
    }

    /// Report that the clipboard is usable again after a compositor restart.
    #[cfg(target_os = "linux")]
    pub(crate) fn clipboard_ready(&self) {
        self.shared.apply(Event::ClipboardReady);
    }

    /// Whether the route is currently in the lost-clipboard fallback (as
    /// opposed to merely locked or never available).
    #[cfg(target_os = "linux")]
    pub(crate) fn is_clipboard_lost(&self) -> bool {
        self.shared.is_clipboard_lost()
    }

    /// Apply a lock-state change without the worker channel.
    ///
    /// The portal worker receives the same event through [`Request::Locked`];
    /// the clipboard route has no worker, so its logind watcher calls this.
    #[cfg(target_os = "linux")]
    pub(crate) fn apply_lock(&self, locked: bool) {
        self.shared.apply(if locked {
            Event::Locked
        } else {
            Event::Unlocked
        });
    }

    /// Start the worker on `runtime`.
    ///
    /// The worker probes the portal first and publishes a truthful state. A
    /// stored token is offered as a restore action; it is never opened before
    /// the user clicks, because a stale token can still make the portal show
    /// a dialog.
    pub fn start(
        runtime: &Handle,
        status: StatusHandle,
        store: TokenStore,
        factory: Box<dyn PortalFactory>,
        lock: Option<Box<dyn LockProbe>>,
    ) -> Self {
        let shared = Arc::new(Shared {
            policy: Mutex::new(GrantPolicy::new()),
            status,
        });
        let (requests, receiver) = mpsc::unbounded_channel();
        let controller = Self {
            shared: Arc::clone(&shared),
            requests: requests.clone(),
            #[cfg(test)]
            opened: Arc::new(AtomicUsize::new(0)),
        };
        let actor = Actor {
            shared,
            store,
            factory,
            transport: None,
            events: None,
        };
        runtime.spawn(actor.run(receiver));
        if let Some(probe) = lock {
            runtime.spawn(poll_lock(probe, requests));
        }
        controller
    }

    /// Ask to restore the stored grant, or to grant one when none is stored.
    /// This is called only by the Host window.
    pub fn request_open(&self) {
        #[cfg(test)]
        self.opened.fetch_add(1, Ordering::SeqCst);
        let _ = self.requests.send(Request::Open);
    }

    /// How many times the window asked to restore or grant full text.
    #[cfg(test)]
    pub(crate) fn open_count(&self) -> usize {
        self.opened.load(Ordering::SeqCst)
    }

    /// The current state, for the window.
    pub fn snapshot(&self) -> Snapshot {
        self.shared.snapshot()
    }

    /// Enable or disable the lock-screen fallback (used by the probe and by
    /// tests of the full flow).
    #[cfg(test)]
    fn set_locked(&self, locked: bool) {
        let _ = self.requests.send(Request::Locked(locked));
    }
}

impl TextInjector for TextController {
    fn is_full_text(&self) -> bool {
        self.shared.text_full()
    }

    fn type_text<'a>(&'a self, text: &'a str) -> BoxFuture<'a, InputResult> {
        let text = text.to_owned();
        Box::pin(async move {
            let (reply, answered) = oneshot::channel();
            self.requests
                .send(Request::Type { text, reply })
                .map_err(|_| InputError::new("the full text worker is not running"))?;
            match answered.await {
                Ok(result) => result,
                Err(_) => Err(InputError::new("the full text worker stopped")),
            }
        })
    }
}

struct Actor {
    shared: Arc<Shared>,
    store: TokenStore,
    factory: Box<dyn PortalFactory>,
    transport: Option<Box<dyn PortalTransport>>,
    events: Option<mpsc::UnboundedReceiver<PortalEvent>>,
}

impl Actor {
    async fn run(mut self, mut requests: mpsc::UnboundedReceiver<Request>) {
        self.probe().await;

        loop {
            let next = {
                match self.events.as_mut() {
                    Some(events) => tokio::select! {
                        request = requests.recv() => Next::Request(request),
                        event = events.recv() => Next::Event(event),
                    },
                    None => Next::Request(requests.recv().await),
                }
            };

            match next {
                Next::Request(Some(Request::Open)) => self.open_requested().await,
                Next::Request(Some(Request::Type { text, reply })) => {
                    let result = self.type_text(&text).await;
                    let _ = reply.send(result);
                }
                Next::Request(Some(Request::Locked(locked))) => {
                    self.shared.apply(if locked {
                        Event::Locked
                    } else {
                        Event::Unlocked
                    });
                }
                Next::Request(None) => break,
                Next::Event(Some(PortalEvent::SessionClosed)) => self.session_closed().await,
                // The transport went away; nothing more to watch.
                Next::Event(None) => self.events = None,
            }
        }

        if let Some(mut transport) = self.transport.take() {
            transport.close().await;
        }
    }

    /// Check that a portal exists without opening anything, then offer the
    /// action that is actually possible: restore or grant.
    async fn probe(&mut self) {
        if !self.ensure_transport().await {
            return;
        }
        match self.store.load() {
            Ok(Some(_token)) => self.shared.apply(Event::RestoreAvailable),
            Ok(None) => self.shared.apply(Event::NeedsGrant),
            Err(error) => {
                eprintln!("wandpad: {error}; full text needs a new grant");
                self.shared.apply(Event::NeedsGrant);
            }
        }
    }

    async fn ensure_transport(&mut self) -> bool {
        if self.transport.is_some() {
            return true;
        }
        match self.factory.create().await {
            Ok(transport) => {
                self.transport = Some(transport);
                true
            }
            Err(error) => {
                self.shared.apply(Event::NoPortal(error.message));
                false
            }
        }
    }

    /// The user's single action: restore a stored grant when one exists,
    /// otherwise let the portal ask for a new grant.
    async fn open_requested(&mut self) {
        if self.shared.has_grant() {
            return;
        }
        let token = match self.store.load() {
            Ok(token) => token,
            Err(error) => {
                eprintln!("wandpad: {error}; full text needs a new grant");
                None
            }
        };
        self.open(token).await;
    }

    /// Open one portal session. The only difference between a restore and a
    /// fresh grant is the token that is passed.
    async fn open(&mut self, restore_token: Option<String>) {
        let restoring = restore_token.is_some();
        if restoring {
            self.shared.apply(Event::RestoreStarted);
        }
        if !self.ensure_transport().await {
            return;
        }
        let result = match self.transport.as_mut() {
            Some(transport) => transport.open(restore_token).await,
            None => return,
        };
        if let Some(transport) = self.transport.as_mut() {
            self.events = transport.events();
        }
        self.finish_open(result, restoring).await;
    }

    async fn finish_open(&mut self, result: Result<PortalGrant, PortalError>, restoring: bool) {
        match result {
            Ok(grant) => {
                match grant.restore_token {
                    Some(token) => {
                        if let Err(error) = self.store.save(&token) {
                            eprintln!("wandpad: could not persist the full text token: {error}");
                        }
                    }
                    None => {
                        // No token means the next start cannot restore; do
                        // not keep a stale one that would only fail.
                        let _ = self.store.clear();
                    }
                }
                self.shared.apply(Event::Granted);
                eprintln!("wandpad: full text grant active");
            }
            Err(error) => {
                let kind = error.kind();
                let message = error.message().to_owned();
                if kind == PortalErrorKind::Unavailable
                    && let Some(mut transport) = self.transport.take()
                {
                    self.events = None;
                    transport.close().await;
                }
                match (restoring, kind) {
                    // The desktop rejected or ignored the stored token: it
                    // would fail forever, so stop replaying it.
                    (true, PortalErrorKind::Denied | PortalErrorKind::Cancelled) => {
                        self.forget_token();
                        self.shared.apply(Event::RestoreFailed(message));
                    }
                    // A transient failure (portal down, screen locked) keeps
                    // the token so a later click can still restore it.
                    (true, PortalErrorKind::Unavailable) => {
                        self.shared.apply(Event::RestoreFailed(message));
                    }
                    (false, PortalErrorKind::Unavailable) => {
                        self.shared.apply(Event::GrantFailed(message));
                    }
                    (false, PortalErrorKind::Cancelled) => self.shared.apply(Event::Cancelled),
                    (false, PortalErrorKind::Denied) => {
                        self.shared.apply(Event::GrantFailed(message));
                    }
                }
            }
        }
    }

    async fn type_text(&mut self, text: &str) -> InputResult {
        // The injection worker checks this once at its boundary; this guard
        // is the backstop for a lock or loss that lands between the check and
        // the portal call.
        if !self.shared.text_full() {
            return Err(InputError::new(
                "the full text grant is not active; using layout keycodes",
            ));
        }
        let result = match self.transport.as_mut() {
            Some(transport) => transport.type_text(text).await,
            None => Err(PortalError::unavailable("no active portal session")),
        };
        match result {
            Ok(()) => Ok(()),
            Err(error) => {
                self.events = None;
                if let Some(mut transport) = self.transport.take() {
                    transport.close().await;
                }
                self.shared.apply(Event::SessionLost(error.message));
                self.forget_token();
                Err(InputError::new(
                    "the full text grant was lost; using layout keycodes",
                ))
            }
        }
    }

    /// The desktop closed the live session while it was idle.
    async fn session_closed(&mut self) {
        self.events = None;
        if let Some(mut transport) = self.transport.take() {
            transport.close().await;
        }
        self.shared.apply(Event::SessionLost(
            "the desktop closed the portal session".to_owned(),
        ));
        // A session the desktop ended is revoked; replaying the token would
        // only show a dialog again.
        self.forget_token();
    }

    fn forget_token(&mut self) {
        if let Err(error) = self.store.clear() {
            eprintln!("wandpad: could not delete the stale full text token: {error}");
        }
    }
}

async fn poll_lock(probe: Box<dyn LockProbe>, requests: mpsc::UnboundedSender<Request>) {
    let mut ticker = tokio::time::interval(LOCK_POLL_INTERVAL);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
    // The first tick is immediate; wait for one interval before probing so
    // startup is not delayed by a D-Bus round trip.
    ticker.tick().await;
    let mut last = false;
    loop {
        ticker.tick().await;
        if requests.is_closed() {
            return;
        }
        let Some(locked) = probe.locked().await else {
            continue;
        };
        if locked != last {
            last = locked;
            if requests.send(Request::Locked(locked)).is_err() {
                return;
            }
        }
    }
}

/// Poll logind for a route with no worker (the wlroots clipboard).
///
/// The portal path reports lock changes through [`Request::Locked`]; the
/// clipboard controller has no worker channel, so this applies the event
/// directly. A locked screen suspends the clipboard route and unlock resumes
/// it, without re-probing data-control.
#[cfg(target_os = "linux")]
pub(crate) async fn poll_lock_apply(probe: Box<dyn LockProbe>, controller: TextController) {
    poll_lock_with(probe, controller, LOCK_POLL_INTERVAL).await;
}

#[cfg(target_os = "linux")]
async fn poll_lock_with(probe: Box<dyn LockProbe>, controller: TextController, interval: Duration) {
    let mut ticker = tokio::time::interval(interval);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
    ticker.tick().await;
    let mut last = false;
    loop {
        ticker.tick().await;
        let Some(locked) = probe.locked().await else {
            continue;
        };
        if locked != last {
            last = locked;
            controller.apply_lock(locked);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::*;
    use crate::text::policy::TextState;
    use crate::text::test_support::TempDir;

    #[derive(Default)]
    struct FakeState {
        grants: VecDeque<Result<PortalGrant, PortalError>>,
        open_tokens: Vec<Option<String>>,
        typed: Vec<String>,
        type_error: Option<PortalError>,
        create_error: Option<PortalError>,
        closes: Option<mpsc::UnboundedSender<PortalEvent>>,
    }

    #[derive(Clone, Default)]
    struct Fake {
        state: Arc<Mutex<FakeState>>,
    }

    impl Fake {
        fn with_grant(token: Option<&str>) -> Self {
            let fake = Self::default();
            fake.state.lock().unwrap().grants.push_back(Ok(PortalGrant {
                restore_token: token.map(str::to_owned),
            }));
            fake
        }

        fn push(&self, result: Result<PortalGrant, PortalError>) {
            self.state.lock().unwrap().grants.push_back(result);
        }

        fn fail_next_type(&self, error: PortalError) {
            self.state.lock().unwrap().type_error = Some(error);
        }

        fn create_error(&self, error: PortalError) {
            self.state.lock().unwrap().create_error = Some(error);
        }

        /// Simulate the desktop ending the session while nothing is typed.
        fn close_session(&self) {
            let sender = self.state.lock().unwrap().closes.clone();
            sender
                .expect("a fake transport exists")
                .send(PortalEvent::SessionClosed)
                .expect("the worker still watches the session");
        }

        fn typed(&self) -> Vec<String> {
            self.state.lock().unwrap().typed.clone()
        }

        fn open_tokens(&self) -> Vec<Option<String>> {
            self.state.lock().unwrap().open_tokens.clone()
        }
    }

    struct FakePortal {
        fake: Fake,
        events: Option<mpsc::UnboundedReceiver<PortalEvent>>,
    }

    impl PortalTransport for FakePortal {
        fn open(
            &mut self,
            restore_token: Option<String>,
        ) -> BoxFuture<'_, Result<PortalGrant, PortalError>> {
            Box::pin(async move {
                let mut state = self.fake.state.lock().unwrap();
                state.open_tokens.push(restore_token);
                state
                    .grants
                    .pop_front()
                    .unwrap_or_else(|| Err(PortalError::unavailable("no scripted grant")))
            })
        }

        fn type_text(&mut self, text: &str) -> BoxFuture<'_, Result<(), PortalError>> {
            let text = text.to_owned();
            Box::pin(async move {
                let mut state = self.fake.state.lock().unwrap();
                if let Some(error) = state.type_error.take() {
                    return Err(error);
                }
                state.typed.push(text);
                Ok(())
            })
        }

        fn events(&mut self) -> Option<mpsc::UnboundedReceiver<PortalEvent>> {
            self.events.take()
        }

        fn close(&mut self) -> BoxFuture<'_, ()> {
            Box::pin(async {})
        }
    }

    struct FakeFactory {
        fake: Fake,
    }

    impl PortalFactory for FakeFactory {
        fn create(&mut self) -> BoxFuture<'_, Result<Box<dyn PortalTransport>, PortalError>> {
            Box::pin(async move {
                let mut state = self.fake.state.lock().unwrap();
                if let Some(error) = state.create_error.take() {
                    return Err(error);
                }
                let (closes, events) = mpsc::unbounded_channel();
                state.closes = Some(closes);
                drop(state);
                Ok(Box::new(FakePortal {
                    fake: self.fake.clone(),
                    events: Some(events),
                }) as Box<dyn PortalTransport>)
            })
        }
    }

    fn start(fake: &Fake, store: TokenStore) -> (TextController, StatusHandle) {
        let status = StatusHandle::new(17321);
        let controller = TextController::start(
            &Handle::current(),
            status.clone(),
            store,
            Box::new(FakeFactory { fake: fake.clone() }),
            None,
        );
        (controller, status)
    }

    async fn wait_for(
        controller: &TextController,
        what: &str,
        predicate: impl Fn(&Snapshot) -> bool,
    ) -> Snapshot {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        loop {
            let snapshot = controller.snapshot();
            if predicate(&snapshot) {
                return snapshot;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for {what}; last state {snapshot:?}"
            );
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    }

    async fn wait_state(controller: &TextController, state: TextState) -> Snapshot {
        wait_for(controller, state.label(), |snapshot| {
            snapshot.state == state
        })
        .await
    }

    #[test]
    fn a_native_backend_is_full_text_with_no_portal_or_grant() {
        let status = StatusHandle::new(17321);
        let controller = TextController::native(status.clone());

        assert!(controller.is_full_text());
        assert_eq!(status.snapshot().text_state, TextState::Native);
        assert_eq!(status.snapshot().text_notice, None);
        assert!(status.snapshot().text_full);
        assert!(!controller.snapshot().can_restore);

        controller.request_open();
        assert_eq!(
            status.snapshot().text_state,
            TextState::Native,
            "there is nothing to grant on a native backend"
        );
        assert!(controller.is_full_text());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_clipboard_route_recovers_and_respects_the_lock_screen() {
        let status = StatusHandle::new(17321);
        let controller = TextController::clipboard(status.clone());
        assert!(controller.is_full_text());

        controller.clipboard_lost("the compositor restarted");
        assert!(!controller.is_full_text());
        assert!(controller.is_clipboard_lost());
        assert_eq!(status.snapshot().text_state, TextState::Unavailable);

        // A failed probe leaves the fallback; a successful one restores it.
        assert!(controller.is_clipboard_lost());
        controller.clipboard_ready();
        assert!(controller.is_full_text());
        assert_eq!(status.snapshot().text_state, TextState::Clipboard);

        controller.apply_lock(true);
        assert!(!controller.is_full_text());
        assert_eq!(status.snapshot().text_state, TextState::Unavailable);
        assert!(status.snapshot().text_notice.unwrap().contains("locked"));

        controller.apply_lock(false);
        assert!(controller.is_full_text());
        assert_eq!(status.snapshot().text_state, TextState::Clipboard);
    }

    #[cfg(target_os = "linux")]
    struct FakeLock {
        locked: Arc<std::sync::atomic::AtomicBool>,
    }

    #[cfg(target_os = "linux")]
    impl LockProbe for FakeLock {
        fn locked(&self) -> BoxFuture<'_, Option<bool>> {
            Box::pin(async { Some(self.locked.load(std::sync::atomic::Ordering::SeqCst)) })
        }
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn the_clipboard_lock_watch_suspends_and_resumes_full_text() {
        use std::sync::atomic::{AtomicBool, Ordering};

        let status = StatusHandle::new(17321);
        let controller = TextController::clipboard(status.clone());
        let locked = Arc::new(AtomicBool::new(false));
        let task = tokio::spawn(poll_lock_with(
            Box::new(FakeLock {
                locked: Arc::clone(&locked),
            }),
            controller.clone(),
            Duration::from_millis(2),
        ));

        assert!(controller.is_full_text());
        locked.store(true, Ordering::SeqCst);
        let snapshot = wait_for(&controller, "the locked clipboard", |snapshot| {
            snapshot.state == TextState::Unavailable
        })
        .await;
        assert!(!snapshot.text_full);
        assert!(snapshot.notice.unwrap().contains("locked"));

        locked.store(false, Ordering::SeqCst);
        wait_state(&controller, TextState::Clipboard).await;
        assert!(controller.is_full_text());
        task.abort();
    }

    #[tokio::test]
    async fn startup_probes_the_portal_and_offers_a_grant_without_opening_it() {
        let dir = TempDir::new();
        let fake = Fake::with_grant(Some("token-1"));
        let (controller, status) = start(&fake, dir.store());

        let snapshot = wait_state(&controller, TextState::NeedsGrant).await;

        assert!(!snapshot.text_full);
        assert!(!snapshot.can_restore, "no token was stored yet");
        assert!(
            fake.open_tokens().is_empty(),
            "startup must not open the portal"
        );
        assert_eq!(status.snapshot().text_state, TextState::NeedsGrant);
        assert!(!status.snapshot().text_full);
    }

    #[tokio::test]
    async fn grant_types_text_and_a_lost_session_falls_back() {
        let dir = TempDir::new();
        let fake = Fake::with_grant(Some("token-1"));
        fake.push(Ok(PortalGrant {
            restore_token: Some("token-2".to_owned()),
        }));
        let (controller, status) = start(&fake, dir.store());

        wait_state(&controller, TextState::NeedsGrant).await;
        controller.request_open();
        wait_state(&controller, TextState::Granted).await;
        assert!(controller.is_full_text());
        assert!(status.snapshot().text_full);
        assert_eq!(
            dir.store().load().expect("read the token"),
            Some("token-1".to_owned())
        );

        controller
            .type_text("Привет, мир! 🎉")
            .await
            .expect("submit text");
        let typed = wait_for(&controller, "typed text", |_| !fake.typed().is_empty()).await;
        assert_eq!(typed.state, TextState::Granted);
        assert_eq!(fake.typed(), vec!["Привет, мир! 🎉".to_owned()]);

        fake.fail_next_type(PortalError::unavailable("the session was closed"));
        let error = controller
            .type_text("after loss")
            .await
            .expect_err("the worker reports the loss");
        assert!(error.to_string().contains("layout keycodes"));
        let snapshot = wait_state(&controller, TextState::RestoreFailed).await;
        assert!(!snapshot.text_full, "a lost grant falls back immediately");
        assert!(snapshot.notice.unwrap().contains("again"));
        assert!(!controller.is_full_text());

        controller.request_open();
        wait_state(&controller, TextState::Granted).await;
        assert_eq!(
            dir.store().load().expect("read the refreshed token"),
            Some("token-2".to_owned())
        );
    }

    #[tokio::test]
    async fn a_stored_token_is_restored_only_after_the_user_asks() {
        let dir = TempDir::new();
        dir.store().save("saved-token").expect("store a token");
        let fake = Fake::with_grant(Some("saved-token"));
        let (controller, _status) = start(&fake, dir.store());

        let snapshot = wait_state(&controller, TextState::NeedsGrant).await;
        assert!(snapshot.can_restore, "the window can offer Restore");
        assert!(
            fake.open_tokens().is_empty(),
            "a stored token must not open the portal at startup"
        );

        controller.request_open();
        let snapshot = wait_state(&controller, TextState::Granted).await;

        assert!(snapshot.text_full);
        assert_eq!(
            fake.open_tokens(),
            vec![Some("saved-token".to_owned())],
            "the click passes the stored token to the portal"
        );
    }

    #[tokio::test]
    async fn a_rejected_token_is_deleted_instead_of_replayed_forever() {
        let dir = TempDir::new();
        dir.store().save("stale-token").expect("store a token");
        let fake = Fake::default();
        fake.push(Err(PortalError::denied("token expired")));
        let (controller, status) = start(&fake, dir.store());

        wait_for(&controller, "restore offer", |snapshot| {
            snapshot.can_restore
        })
        .await;

        controller.request_open();
        let snapshot = wait_state(&controller, TextState::RestoreFailed).await;

        assert!(!snapshot.text_full);
        assert!(!snapshot.can_restore);
        assert_eq!(status.snapshot().text_state, TextState::RestoreFailed);
        assert_eq!(fake.open_tokens(), vec![Some("stale-token".to_owned())]);
        assert_eq!(
            dir.store().load().expect("read the token"),
            None,
            "a rejected token must not be retried forever"
        );
    }

    #[tokio::test]
    async fn a_transient_restore_failure_keeps_the_token_for_next_time() {
        let dir = TempDir::new();
        dir.store().save("sleepy-token").expect("store a token");
        let fake = Fake::default();
        fake.push(Err(PortalError::unavailable("the screen is locked")));
        let (controller, _status) = start(&fake, dir.store());

        wait_for(&controller, "restore offer", |snapshot| {
            snapshot.can_restore
        })
        .await;

        controller.request_open();
        let snapshot = wait_state(&controller, TextState::RestoreFailed).await;

        assert!(snapshot.notice.unwrap().contains("locked"));
        assert_eq!(
            dir.store().load().expect("read the token"),
            Some("sleepy-token".to_owned()),
            "a transient failure must not throw the token away"
        );
    }

    #[tokio::test]
    async fn no_portal_is_unavailable_before_any_click() {
        let dir = TempDir::new();
        dir.store().save("token").expect("store a token");
        let fake = Fake::default();
        fake.create_error(PortalError::unavailable(
            "org.freedesktop.portal.Desktop is not running",
        ));
        let (controller, status) = start(&fake, dir.store());

        let snapshot = wait_for(&controller, "the missing portal", |snapshot| {
            snapshot.state == TextState::Unavailable
                && snapshot
                    .notice
                    .as_deref()
                    .is_some_and(|notice| notice.contains("not running"))
        })
        .await;

        assert!(!snapshot.text_full);
        assert!(!snapshot.can_restore);
        assert!(
            !snapshot.state.offers_regrant(),
            "a Host without a portal must not offer an impossible Grant"
        );
        assert!(snapshot.notice.unwrap().contains("not running"));
        assert_eq!(status.snapshot().text_state, TextState::Unavailable);
        assert_eq!(
            dir.store().load().expect("read the token"),
            Some("token".to_owned()),
            "the token survives a Host restarted without a portal"
        );
        assert!(fake.typed().is_empty());
    }

    #[tokio::test]
    async fn the_desktop_closing_the_session_while_idle_marks_the_grant_lost() {
        let dir = TempDir::new();
        let fake = Fake::with_grant(Some("token"));
        let (controller, status) = start(&fake, dir.store());
        wait_state(&controller, TextState::NeedsGrant).await;
        controller.request_open();
        wait_state(&controller, TextState::Granted).await;

        fake.close_session();

        let snapshot = wait_state(&controller, TextState::RestoreFailed).await;
        assert!(
            !snapshot.text_full,
            "a revoked grant must not be advertised, even before the next text"
        );
        assert!(snapshot.notice.unwrap().contains("closed"));
        assert!(!status.snapshot().text_full);
        assert_eq!(
            dir.store().load().expect("read the token"),
            None,
            "a revoked session leaves a dead token"
        );
        assert!(fake.typed().is_empty(), "nothing was typed");
    }

    #[tokio::test]
    async fn denial_falls_back_and_the_grant_can_be_retried() {
        let dir = TempDir::new();
        let fake = Fake::default();
        fake.push(Err(PortalError::cancelled()));
        fake.push(Ok(PortalGrant {
            restore_token: Some("retried".to_owned()),
        }));
        let (controller, _status) = start(&fake, dir.store());
        wait_state(&controller, TextState::NeedsGrant).await;

        controller.request_open();
        let snapshot = wait_for(&controller, "cancellation", |snapshot| {
            snapshot
                .notice
                .as_deref()
                .is_some_and(|notice| notice.contains("cancelled"))
        })
        .await;
        assert_eq!(snapshot.state, TextState::NeedsGrant);
        assert!(!snapshot.text_full);

        controller.request_open();
        wait_state(&controller, TextState::Granted).await;
        assert_eq!(
            dir.store().load().expect("read the token"),
            Some("retried".to_owned())
        );
    }

    #[tokio::test]
    async fn the_lock_screen_disables_full_text_until_unlock() {
        let dir = TempDir::new();
        let fake = Fake::with_grant(Some("token"));
        let (controller, status) = start(&fake, dir.store());
        wait_state(&controller, TextState::NeedsGrant).await;
        controller.request_open();
        wait_state(&controller, TextState::Granted).await;

        controller.set_locked(true);
        let snapshot = wait_state(&controller, TextState::Unavailable).await;
        assert!(!snapshot.text_full);
        assert!(snapshot.notice.unwrap().contains("locked"));
        assert_eq!(status.snapshot().text_state, TextState::Unavailable);

        controller.set_locked(false);
        wait_state(&controller, TextState::Granted).await;
        assert!(controller.is_full_text());
    }

    #[tokio::test]
    async fn text_submitted_before_a_grant_falls_back_instead_of_typing() {
        let dir = TempDir::new();
        let fake = Fake::with_grant(Some("token"));
        let (controller, _status) = start(&fake, dir.store());
        wait_state(&controller, TextState::NeedsGrant).await;

        let error = controller
            .type_text("hello")
            .await
            .expect_err("no grant yet");

        assert!(error.to_string().contains("layout keycodes"));
        assert!(fake.typed().is_empty());
    }

    #[tokio::test]
    async fn a_grant_without_a_token_does_not_leave_a_stale_one_behind() {
        let dir = TempDir::new();
        dir.store().save("old").expect("store a token");
        let fake = Fake::default();
        fake.push(Ok(PortalGrant {
            restore_token: None,
        }));
        let (controller, _status) = start(&fake, dir.store());
        wait_for(&controller, "restore offer", |snapshot| {
            snapshot.can_restore
        })
        .await;

        controller.request_open();
        wait_state(&controller, TextState::Granted).await;

        assert_eq!(
            dir.store().load().expect("read the token"),
            None,
            "an old token must not be replayed after a tokenless grant"
        );
    }

    #[tokio::test]
    async fn a_grant_request_without_a_portal_is_a_no_op() {
        let status = StatusHandle::new(17321);
        let controller = TextController::without_portal(status.clone(), "no portal here");

        controller.request_open();

        assert_eq!(status.snapshot().text_state, TextState::Unavailable);
        assert!(
            status
                .snapshot()
                .text_notice
                .unwrap()
                .contains("no portal here")
        );
    }
}
