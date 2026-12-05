//! The `ashpd` adapter for the RemoteDesktop portal (Linux only).
//!
//! One session is created per grant with keyboard access only. The restore
//! token returned by the portal is persisted by the worker, not here. Typing
//! sends a keysym press/release pair per character with a short delay, as
//! `docs/spec.md` §6 describes; it is compose-then-send, not live typing.
//!
//! The parent-window identifier is deliberately `None`: the portal then uses
//! an empty identifier, which is accepted by GNOME and KDE and documented as
//! such. Wiring the egui window's Wayland surface would add a `wayland-client`
//! dependency for a cosmetic dialog-parenting detail; the dialog is still
//! modal to the desktop and the Host window stays the only surface that asks.
//!
//! The portal is used only for text. Motion, buttons, scroll, keys and media
//! stay on uinput, so this module never touches `NotifyPointer*`.

use std::time::Duration;

use ashpd::desktop::remote_desktop::{
    DeviceType, KeyState, NotifyKeyboardKeysymOptions, RemoteDesktop, SelectDevicesOptions,
};
use ashpd::desktop::{CreateSessionOptions, PersistMode, Session};
use ashpd::zbus;
use futures_util::StreamExt;
use tokio::sync::mpsc;

use crate::input::BoxFuture;

use super::controller::{PortalError, PortalEvent, PortalFactory, PortalGrant, PortalTransport};
use super::keysym;

/// Pause between characters. The spec asks for 1–5 ms; 2 ms is comfortably
/// inside that range and keeps a 30-character word well under 100 ms.
const KEY_DELAY: Duration = Duration::from_millis(2);

/// Creates the real portal transport. The portal proxy is connected lazily so
/// a Host without `xdg-desktop-portal` still starts.
pub(crate) struct AshpdFactory;

impl PortalFactory for AshpdFactory {
    fn create(&mut self) -> BoxFuture<'_, Result<Box<dyn PortalTransport>, PortalError>> {
        Box::pin(async move {
            let proxy = RemoteDesktop::new().await.map_err(|error| {
                PortalError::unavailable(format!(
                    "the RemoteDesktop portal is unavailable: {error}"
                ))
            })?;
            Ok(Box::new(AshpdTransport {
                proxy,
                session: None,
                events: None,
                watcher: None,
            }) as Box<dyn PortalTransport>)
        })
    }
}

struct AshpdTransport {
    proxy: RemoteDesktop,
    session: Option<Session<RemoteDesktop>>,
    events: Option<mpsc::UnboundedReceiver<PortalEvent>>,
    /// Watches the session's `Closed` signal while the worker is idle.
    watcher: Option<tokio::task::JoinHandle<()>>,
}

impl AshpdTransport {
    async fn open_inner(
        &mut self,
        restore_token: Option<String>,
    ) -> Result<PortalGrant, PortalError> {
        self.close_inner().await;

        let session = self
            .proxy
            .create_session(CreateSessionOptions::default())
            .await
            .map_err(map_error)?;

        let mut options = SelectDevicesOptions::default()
            .set_devices(Some(DeviceType::Keyboard.into()))
            // Persistent until revoked: the point of the token is surviving
            // a reboot. GNOME 46+ honours this; KDE may still re-prompt
            // (KDE bug 480235), which is a documented manual case.
            .set_persist_mode(PersistMode::ExplicitlyRevoked);
        if let Some(token) = restore_token.as_deref() {
            options = options.set_restore_token(token);
        }

        self.proxy
            .select_devices(&session, options)
            .await
            .map_err(map_error)?
            .response()
            .map_err(map_error)?;

        let devices = self
            .proxy
            .start(&session, None, Default::default())
            .await
            .map_err(map_error)?
            .response()
            .map_err(map_error)?;

        if !devices.devices().contains(DeviceType::Keyboard) {
            let _ = session.close().await;
            return Err(PortalError::denied(
                "the desktop did not grant keyboard access",
            ));
        }

        let restore_token = devices.restore_token().map(str::to_owned);
        self.session = Some(session);
        self.watch_closed();
        Ok(PortalGrant { restore_token })
    }

    /// Report a revocation as soon as the desktop closes the session.
    ///
    /// `Session::receive_closed` borrows the session, so its stream cannot be
    /// moved into the worker's task. The session is also a public object path
    /// (it serialises as one), so a dedicated proxy can own the signal stream
    /// and wake the worker while it is idle.
    fn watch_closed(&mut self) {
        let Some(session) = self.session.as_ref() else {
            return;
        };
        let path = match serde_json::to_value(session) {
            Ok(serde_json::Value::String(path)) => path,
            _ => {
                eprintln!(
                    "wandpad: could not read the portal session path; \
                     a revocation is only noticed when typing next"
                );
                return;
            }
        };
        let (sender, receiver) = mpsc::unbounded_channel();
        let watcher = tokio::spawn(async move {
            let Ok(connection) = zbus::Connection::session().await else {
                return;
            };
            let Ok(proxy) = zbus::Proxy::new(
                &connection,
                "org.freedesktop.portal.Desktop",
                path.as_str(),
                "org.freedesktop.portal.Session",
            )
            .await
            else {
                return;
            };
            let Ok(mut closed) = proxy.receive_signal("Closed").await else {
                return;
            };
            let _ = closed.next().await;
            let _ = sender.send(PortalEvent::SessionClosed);
        });
        self.events = Some(receiver);
        self.watcher = Some(watcher);
    }

    async fn type_inner(&mut self, text: &str) -> Result<(), PortalError> {
        let session = self
            .session
            .as_ref()
            .ok_or_else(|| PortalError::unavailable("no active portal session for full text"))?;

        for character in text.chars() {
            let keysym = keysym::keysym(character) as i32;
            self.proxy
                .notify_keyboard_keysym(
                    session,
                    keysym,
                    KeyState::Pressed,
                    NotifyKeyboardKeysymOptions::default(),
                )
                .await
                .map_err(session_lost)?;
            self.proxy
                .notify_keyboard_keysym(
                    session,
                    keysym,
                    KeyState::Released,
                    NotifyKeyboardKeysymOptions::default(),
                )
                .await
                .map_err(session_lost)?;
            tokio::time::sleep(KEY_DELAY).await;
        }
        Ok(())
    }

    async fn close_inner(&mut self) {
        // Stop watching before closing: our own close is not a revocation.
        if let Some(watcher) = self.watcher.take() {
            watcher.abort();
        }
        self.events = None;
        if let Some(session) = self.session.take() {
            let _ = session.close().await;
        }
    }
}

impl PortalTransport for AshpdTransport {
    fn open(
        &mut self,
        restore_token: Option<String>,
    ) -> BoxFuture<'_, Result<PortalGrant, PortalError>> {
        Box::pin(async move { self.open_inner(restore_token).await })
    }

    fn type_text(&mut self, text: &str) -> BoxFuture<'_, Result<(), PortalError>> {
        let text = text.to_owned();
        Box::pin(async move { self.type_inner(&text).await })
    }

    fn events(&mut self) -> Option<mpsc::UnboundedReceiver<PortalEvent>> {
        self.events.take()
    }

    fn close(&mut self) -> BoxFuture<'_, ()> {
        Box::pin(async move { self.close_inner().await })
    }
}

/// Map a portal error to the worker's three outcomes.
fn map_error(error: ashpd::Error) -> PortalError {
    match &error {
        ashpd::Error::Response(ashpd::desktop::ResponseError::Cancelled) => {
            PortalError::cancelled()
        }
        ashpd::Error::Response(ashpd::desktop::ResponseError::Other) => {
            PortalError::denied(format!("the desktop refused the full text grant: {error}"))
        }
        _ => PortalError::unavailable(format!("the desktop portal failed: {error}")),
    }
}

/// Any failure while typing means the live grant is no longer usable.
fn session_lost(error: ashpd::Error) -> PortalError {
    PortalError::unavailable(format!("the portal session ended: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Manual check that a portal is reachable without asking the user for
    /// anything. The real grant + typing flow needs a human click and a
    /// focused application; see `docs/wayland.md`.
    #[tokio::test]
    #[ignore = "needs a live xdg-desktop-portal; manual check on GNOME/KDE Wayland"]
    async fn the_remote_desktop_portal_is_reachable() {
        RemoteDesktop::new()
            .await
            .expect("xdg-desktop-portal RemoteDesktop should be available");
    }

    #[test]
    fn delay_is_in_the_documented_range() {
        assert!(KEY_DELAY >= Duration::from_millis(1));
        assert!(KEY_DELAY <= Duration::from_millis(5));
    }
}
