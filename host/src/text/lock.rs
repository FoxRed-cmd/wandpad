//! Lock-screen detection through logind (Linux only).
//!
//! The RemoteDesktop keysym path is unavailable while the session is locked,
//! so the Host treats a locked logind session as "full text unavailable" and
//! falls back to layout keycodes until it unlocks. The hint is read over the
//! system bus, outside the UI thread; any error means "unknown" and never
//! blocks text.

use ashpd::zbus;

use crate::input::BoxFuture;

use super::controller::LockProbe;

/// Reads `org.freedesktop.login1.Session.LockedHint` for this process.
pub(crate) struct LogindLock;

impl LockProbe for LogindLock {
    fn locked(&self) -> BoxFuture<'_, Option<bool>> {
        Box::pin(async {
            let connection = zbus::Connection::system().await.ok()?;
            let manager = zbus::Proxy::new(
                &connection,
                "org.freedesktop.login1",
                "/org/freedesktop/login1",
                "org.freedesktop.login1.Manager",
            )
            .await
            .ok()?;
            let session_path: zbus::zvariant::OwnedObjectPath = manager
                .call("GetSessionByPID", &(std::process::id()))
                .await
                .ok()?;
            let session = zbus::Proxy::new(
                &connection,
                "org.freedesktop.login1",
                session_path,
                "org.freedesktop.login1.Session",
            )
            .await
            .ok()?;
            let locked: bool = session.get_property("LockedHint").await.ok()?;
            Some(locked)
        })
    }
}

#[cfg(test)]
mod tests {
    // The probe is a thin D-Bus read; its pure counterpart (the lock
    // transitions) is covered by `text::policy` tests and the controller lock
    // test. A live logind check would depend on whether this test machine is
    // logged in, so it stays manual.
}
