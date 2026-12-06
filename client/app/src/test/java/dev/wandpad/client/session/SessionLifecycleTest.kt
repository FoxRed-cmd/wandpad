package dev.wandpad.client.session

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * The return-after-teardown paths, without Android or a socket.
 *
 * Every "false" from [SessionLifecycle.start] means the connection is already
 * up; the bug this guards against is a bind-only service that never connects.
 */
class SessionLifecycleTest {
    @Test
    fun aColdStartWithoutAPairingNeverStartsAForegroundService() {
        assertEquals(
            SessionResume.NoPairing,
            SessionLifecycle().resume(hasStoredPairing = false),
        )
    }

    @Test
    fun aColdStartWithAPairingGoesForegroundAndConnects() {
        assertEquals(
            SessionResume.Connect,
            SessionLifecycle().resume(hasStoredPairing = true),
        )
    }

    @Test
    fun aReturnToALiveSessionDoesNotRestartTheForegroundService() {
        val lifecycle = SessionLifecycle()

        assertEquals(SessionResume.Connect, lifecycle.resume(hasStoredPairing = true))
        lifecycle.connected()

        assertEquals(
            SessionResume.AlreadyRunning,
            lifecycle.resume(hasStoredPairing = true),
        )
    }

    @Test
    fun aFreshStartConnects() {
        assertTrue(SessionLifecycle().start())
    }

    @Test
    fun aSecondStartWhileLiveDoesNotReconnect() {
        val lifecycle = SessionLifecycle()

        assertTrue(lifecycle.start())
        lifecycle.connected()
        assertFalse("an already live Session must not be restarted", lifecycle.start())
    }

    @Test
    fun aHostQuitWhileBackgroundedReconnectsWhenTheUiReturns() {
        val lifecycle = SessionLifecycle()

        assertTrue(lifecycle.start())
        lifecycle.connected()
        assertTrue("a Host quit stops the service once", lifecycle.disconnected())

        // The Activity returns: onStart starts the service again, and this
        // must open a new connection instead of spinning forever.
        assertTrue(lifecycle.start())
        lifecycle.connected()
    }

    @Test
    fun aNotificationDisconnectStopsOnceAndTheReturnReconnects() {
        val lifecycle = SessionLifecycle()

        assertTrue(lifecycle.start())
        lifecycle.connected()
        assertTrue("the Disconnect action ends the Session", lifecycle.disconnect())
        assertFalse("stopping twice is a no-op", lifecycle.disconnect())

        assertTrue("returning to the app starts a new Session", lifecycle.start())
    }

    @Test
    fun aServiceDestroyLetsTheNextRecreationConnect() {
        val lifecycle = SessionLifecycle()

        lifecycle.start()
        lifecycle.connected()
        lifecycle.destroyed()

        assertTrue(lifecycle.start())
    }
}
