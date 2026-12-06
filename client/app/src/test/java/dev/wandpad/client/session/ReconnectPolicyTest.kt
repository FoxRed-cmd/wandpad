package dev.wandpad.client.session

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** The 0.5–5 s auto-connect schedule and what must not be retried. */
class ReconnectPolicyTest {
    @Test
    fun transientLossBacksOffToFiveSecondsAndStaysThere() {
        val policy = ReconnectPolicy()

        assertEquals(
            listOf(500L, 1_000L, 2_000L, 4_000L, 5_000L, 5_000L),
            List(6) { policy.nextDelay() },
        )
    }

    @Test
    fun aLiveSessionResetsTheSchedule() {
        val policy = ReconnectPolicy()
        repeat(4) { policy.nextDelay() }

        policy.onConnected()

        assertEquals(500L, policy.nextDelay())
    }

    @Test
    fun aTemporaryWifiLossIsRetried() {
        assertTrue(ReconnectPolicy().shouldRetry(SessionEnd.TRANSIENT))
    }

    @Test
    fun evictionSuppressesAutomaticRetries() {
        val policy = ReconnectPolicy()
        policy.nextDelay()

        assertFalse(
            "retrying would race the Client that just won the Host",
            policy.shouldRetry(SessionEnd.EVICTED),
        )
        assertEquals("the suppressed attempt is not consumed", 0, policy.failures())
    }

    @Test
    fun rejectedAndBusySessionsAreNotRetriedInATightLoop() {
        assertFalse(ReconnectPolicy().shouldRetry(SessionEnd.REJECTED))
        assertFalse(ReconnectPolicy().shouldRetry(SessionEnd.BUSY))
        assertFalse(ReconnectPolicy().shouldRetry(SessionEnd.USER))
    }
}
