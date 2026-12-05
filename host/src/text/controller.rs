//! The grant worker: a background task that owns the portal session.
//!
//! The window and the input backend never call D-Bus. They share an
//! [`Arc`]-based [`TextController`]: the UI asks for a grant, the uinput
//! backend submits text, and the worker serializes both behind one portal
//! session. A fake [`PortalFactory`] drives the same worker in tests, so the
//! grant → type → revoke flow is exercised without a desktop.
//!
//! Failures never panic and never block the input worker: the worker updates
//! the pure [`GrantPolicy`] and the text path falls back to layout keycodes.
//! Keysyms and typed text are never logged.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::runtime::Handle;
use tokio::sync::mpsc;
use tokio::time::MissedTickBehavior;

use crate::input::{InputError, InputResult, TextInjector};
use crate::status::StatusHandle;

use super::policy::{Event, GrantPolicy, Snapshot};
use super::token::TokenStore;

/// A boxed, sendable future returned by the portal seams.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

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
pub struct Grant {
    /// The token the portal issued for a silent restore next time, if any.
    pub restore_token: Option<String>,
}

/// One live RemoteDesktop session with keyboard access.
///
/// The implementation is the `ashpd` adapter in [`super::portal`]; tests use
/// an in-memory fake. Methods take `&mut self` because the worker owns the
/// session and serializes every call.
pub trait PortalTransport: Send {
    /// Create a session and request keyboard access. A restore token is
    /// passed when the Host is trying a silent startup restore.
    fn open(&mut self, restore_token: Option<String>) -> BoxFuture<'_, Result<Grant, PortalError>>;

    /// Type one whole string through the portal, key by key.
    fn type_text(&mut self, text: &str) -> BoxFuture<'_, Result<(), PortalError>>;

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
    Grant,
    Type(String),
    Locked(bool),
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
        self.status.set_text(snapshot.state, snapshot.notice);
    }

    fn snapshot(&self) -> Snapshot {
        self.policy.lock().expect("text policy lock").snapshot()
    }

    fn text_full(&self) -> bool {
        self.snapshot().text_full
    }
}

/// The Host's handle to the full-text worker.
///
/// Cloning is cheap and shares the same worker and state.
#[derive(Clone)]
pub struct TextController {
    shared: Arc<Shared>,
    requests: mpsc::UnboundedSender<Request>,
}

impl TextController {
    /// A controller for a backend that has no portal (X11, Windows, fake).
    ///
    /// It publishes `unavailable` so `text_full` is truthful, and keeps the
    /// worker channel closed: a grant request is a no-op.
    pub fn without_portal(status: StatusHandle, reason: impl Into<String>) -> Self {
        let shared = Arc::new(Shared {
            policy: Mutex::new(GrantPolicy::new()),
            status,
        });
        shared.apply(Event::NoPortal(reason.into()));
        let (requests, _receiver) = mpsc::unbounded_channel();
        Self { shared, requests }
    }

    /// Start the worker on `runtime` and, when a token exists, restore it
    /// silently before any window action.
    pub fn start(
        runtime: &Handle,
        status: StatusHandle,
        store: TokenStore,
        factory: Box<dyn PortalFactory>,
        lock: Option<Box<dyn LockProbe>>,
    ) -> Self {
        let initial = match store.load() {
            Ok(token) => token,
            Err(error) => {
                eprintln!("wandpad: {error}; full text needs a new grant");
                None
            }
        };
        let shared = Arc::new(Shared {
            policy: Mutex::new(GrantPolicy::new()),
            status,
        });
        // Publish the initial state before the window can read it; the
        // worker then performs the restore or waits for a grant.
        shared.apply(if initial.is_some() {
            Event::RestoreStarted
        } else {
            Event::NeedsGrant
        });
        let (requests, receiver) = mpsc::unbounded_channel();
        let controller = Self {
            shared: Arc::clone(&shared),
            requests: requests.clone(),
        };
        let actor = Actor {
            shared,
            store,
            factory,
            transport: None,
        };
        runtime.spawn(actor.run(receiver, initial));
        if let Some(probe) = lock {
            runtime.spawn(poll_lock(probe, requests));
        }
        controller
    }

    /// Ask for an explicit grant. This is called only by the Host window.
    pub fn request_grant(&self) {
        let _ = self.requests.send(Request::Grant);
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

    fn type_text(&self, text: &str) -> InputResult {
        if !self.shared.text_full() {
            return Err(InputError::new(
                "the full text grant is not active; using layout keycodes",
            ));
        }
        self.requests
            .send(Request::Type(text.to_owned()))
            .map_err(|_| InputError::new("the full text worker is not running"))
    }
}

struct Actor {
    shared: Arc<Shared>,
    store: TokenStore,
    factory: Box<dyn PortalFactory>,
    transport: Option<Box<dyn PortalTransport>>,
}

impl Actor {
    async fn run(
        mut self,
        mut requests: mpsc::UnboundedReceiver<Request>,
        initial: Option<String>,
    ) {
        if let Some(token) = initial {
            self.restore(token).await;
        }

        while let Some(request) = requests.recv().await {
            match request {
                Request::Grant => self.grant().await,
                Request::Type(text) => self.type_text(&text).await,
                Request::Locked(locked) => {
                    self.shared.apply(if locked {
                        Event::Locked
                    } else {
                        Event::Unlocked
                    });
                }
            }
        }

        if let Some(mut transport) = self.transport.take() {
            transport.close().await;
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

    async fn restore(&mut self, token: String) {
        if !self.ensure_transport().await {
            return;
        }
        let result = match self.transport.as_mut() {
            Some(transport) => transport.open(Some(token)).await,
            None => return,
        };
        self.finish_open(result, true).await;
    }

    async fn grant(&mut self) {
        if self.shared.text_full() {
            return;
        }
        if !self.ensure_transport().await {
            return;
        }
        let result = match self.transport.as_mut() {
            Some(transport) => transport.open(None).await,
            None => return,
        };
        self.finish_open(result, false).await;
    }

    async fn finish_open(&mut self, result: Result<Grant, PortalError>, restoring: bool) {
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
                    transport.close().await;
                }
                if restoring && kind != PortalErrorKind::Unavailable {
                    self.shared.apply(Event::RestoreFailed(message));
                } else if kind == PortalErrorKind::Unavailable {
                    self.shared.apply(Event::NoPortal(message));
                } else if kind == PortalErrorKind::Cancelled {
                    self.shared.apply(Event::Cancelled);
                } else {
                    self.shared.apply(Event::GrantFailed(message));
                }
            }
        }
    }

    async fn type_text(&mut self, text: &str) {
        if !self.shared.text_full() {
            return;
        }
        let result = match self.transport.as_mut() {
            Some(transport) => transport.type_text(text).await,
            None => Err(PortalError::unavailable("no active portal session")),
        };
        if let Err(error) = result {
            self.shared.apply(Event::SessionLost(error.message));
            if let Some(mut transport) = self.transport.take() {
                transport.close().await;
            }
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

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::env;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;
    use crate::text::policy::TextState;
    use crate::text::token::TOKEN_FILE_NAME;

    static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

    struct TempDir(std::path::PathBuf);

    impl TempDir {
        fn new() -> Self {
            let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
            let path =
                env::temp_dir().join(format!("wandpad-text-test-{}-{id}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("create the temp directory");
            Self(path)
        }

        fn store(&self) -> TokenStore {
            TokenStore::at(self.0.join(TOKEN_FILE_NAME))
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[derive(Default)]
    struct FakeState {
        grants: VecDeque<Result<Grant, PortalError>>,
        open_tokens: Vec<Option<String>>,
        typed: Vec<String>,
        type_error: Option<PortalError>,
        create_error: Option<PortalError>,
    }

    #[derive(Clone, Default)]
    struct Fake {
        state: Arc<Mutex<FakeState>>,
    }

    impl Fake {
        fn with_grant(token: Option<&str>) -> Self {
            let fake = Self::default();
            fake.state.lock().unwrap().grants.push_back(Ok(Grant {
                restore_token: token.map(str::to_owned),
            }));
            fake
        }

        fn push(&self, result: Result<Grant, PortalError>) {
            self.state.lock().unwrap().grants.push_back(result);
        }

        fn fail_next_type(&self, error: PortalError) {
            self.state.lock().unwrap().type_error = Some(error);
        }

        fn create_error(&self, error: PortalError) {
            self.state.lock().unwrap().create_error = Some(error);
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
    }

    impl PortalTransport for FakePortal {
        fn open(
            &mut self,
            restore_token: Option<String>,
        ) -> BoxFuture<'_, Result<Grant, PortalError>> {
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
                if let Some(error) = self.fake.state.lock().unwrap().create_error.take() {
                    return Err(error);
                }
                Ok(Box::new(FakePortal {
                    fake: self.fake.clone(),
                }) as Box<dyn PortalTransport>)
            })
        }
    }

    fn start(fake: &Fake, store: TokenStore) -> (TextController, StatusHandle) {
        let status = StatusHandle::new(17321, false);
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

    #[tokio::test]
    async fn grant_types_text_and_a_lost_session_falls_back() {
        let dir = TempDir::new();
        let fake = Fake::with_grant(Some("token-1"));
        fake.push(Ok(Grant {
            restore_token: Some("token-2".to_owned()),
        }));
        let (controller, status) = start(&fake, dir.store());

        let snapshot = wait_state(&controller, TextState::NeedsGrant).await;
        assert!(!snapshot.text_full);
        assert_eq!(
            status.snapshot().text_state,
            TextState::NeedsGrant,
            "the status handle and controller agree"
        );

        controller.request_grant();
        wait_state(&controller, TextState::Granted).await;
        assert!(controller.is_full_text());
        assert_eq!(
            dir.store().load().expect("read the token"),
            Some("token-1".to_owned())
        );

        controller
            .type_text("Привет, мир! 🎉")
            .expect("submit text");
        let typed = wait_for(&controller, "typed text", |_| !fake.typed().is_empty()).await;
        assert_eq!(typed.state, TextState::Granted);
        assert_eq!(fake.typed(), vec!["Привет, мир! 🎉".to_owned()]);

        fake.fail_next_type(PortalError::unavailable("the session was closed"));
        controller
            .type_text("after loss")
            .expect("the first submission is accepted");
        let snapshot = wait_state(&controller, TextState::RestoreFailed).await;
        assert!(!snapshot.text_full, "a lost grant falls back immediately");
        assert!(snapshot.notice.unwrap().contains("again"));
        assert!(!controller.is_full_text());

        controller.request_grant();
        wait_state(&controller, TextState::Granted).await;
        assert_eq!(
            dir.store().load().expect("read the refreshed token"),
            Some("token-2".to_owned())
        );
    }

    #[tokio::test]
    async fn startup_restores_a_stored_token_silently() {
        let dir = TempDir::new();
        dir.store().save("saved-token").expect("store a token");
        let fake = Fake::with_grant(Some("saved-token"));
        let (controller, _status) = start(&fake, dir.store());

        let snapshot = wait_state(&controller, TextState::Granted).await;

        assert!(snapshot.text_full);
        assert_eq!(
            fake.open_tokens(),
            vec![Some("saved-token".to_owned())],
            "the token is passed to the portal without a window action"
        );
    }

    #[tokio::test]
    async fn a_stale_token_shows_restore_failed_instead_of_a_surprise_dialog() {
        let dir = TempDir::new();
        dir.store().save("stale-token").expect("store a token");
        let fake = Fake::default();
        fake.push(Err(PortalError::denied("token expired")));
        let (controller, status) = start(&fake, dir.store());

        let snapshot = wait_state(&controller, TextState::RestoreFailed).await;

        assert!(!snapshot.text_full);
        assert_eq!(status.snapshot().text_state, TextState::RestoreFailed);
        assert_eq!(fake.open_tokens(), vec![Some("stale-token".to_owned())]);
    }

    #[tokio::test]
    async fn no_portal_is_unavailable_and_never_claims_full_text() {
        let dir = TempDir::new();
        dir.store().save("token").expect("store a token");
        let fake = Fake::default();
        fake.create_error(PortalError::unavailable(
            "org.freedesktop.portal.Desktop is not running",
        ));
        let (controller, status) = start(&fake, dir.store());

        let snapshot = wait_state(&controller, TextState::Unavailable).await;

        assert!(!snapshot.text_full);
        assert!(snapshot.notice.unwrap().contains("not running"));
        assert_eq!(status.snapshot().text_state, TextState::Unavailable);
        assert!(fake.typed().is_empty());
    }

    #[tokio::test]
    async fn denial_falls_back_and_the_grant_can_be_retried() {
        let dir = TempDir::new();
        let fake = Fake::default();
        fake.push(Err(PortalError::cancelled()));
        fake.push(Ok(Grant {
            restore_token: Some("retried".to_owned()),
        }));
        let (controller, _status) = start(&fake, dir.store());
        wait_state(&controller, TextState::NeedsGrant).await;

        controller.request_grant();
        let snapshot = wait_for(&controller, "cancellation", |snapshot| {
            snapshot
                .notice
                .as_deref()
                .is_some_and(|notice| notice.contains("cancelled"))
        })
        .await;
        assert_eq!(snapshot.state, TextState::NeedsGrant);
        assert!(!snapshot.text_full);

        controller.request_grant();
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
        controller.request_grant();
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
    async fn text_submitted_before_a_grant_is_refused_and_falls_back() {
        let dir = TempDir::new();
        let fake = Fake::with_grant(Some("token"));
        let (controller, _status) = start(&fake, dir.store());
        wait_state(&controller, TextState::NeedsGrant).await;

        let error = controller.type_text("hello").expect_err("no grant yet");

        assert!(error.to_string().contains("layout keycodes"));
        assert!(fake.typed().is_empty());
    }

    #[tokio::test]
    async fn a_grant_without_a_token_does_not_leave_a_stale_one_behind() {
        let dir = TempDir::new();
        dir.store().save("old").expect("store a token");
        let fake = Fake::default();
        fake.push(Ok(Grant {
            restore_token: None,
        }));
        let (controller, _status) = start(&fake, dir.store());
        wait_state(&controller, TextState::NeedsGrant).await;

        controller.request_grant();
        wait_state(&controller, TextState::Granted).await;

        assert_eq!(
            dir.store().load().expect("read the token"),
            None,
            "an old token must not be replayed after a tokenless grant"
        );
    }

    #[tokio::test]
    async fn a_grant_request_without_a_portal_is_a_no_op() {
        let status = StatusHandle::new(17321, false);
        let controller = TextController::without_portal(status.clone(), "no portal here");

        controller.request_grant();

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
