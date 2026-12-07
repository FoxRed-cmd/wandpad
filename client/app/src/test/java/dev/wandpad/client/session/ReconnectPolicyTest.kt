package dev.wandpad.client.session

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** The bounded auto-connect schedule and what must not be retried. */
class ReconnectPolicyTest {
    @Test
    fun aTransientLossIsRetriedTwiceAndThenStops() {
        val policy = ReconnectPolicy()

        assertTrue(
            "the first failed attempt may be retried",
            policy.shouldRetry(SessionEnd.TRANSIENT),
        )
        assertEquals(500L, policy.nextDelay())
        assertTrue(
            "the second failed attempt may be retried",
            policy.shouldRetry(SessionEnd.TRANSIENT),
        )
        assertEquals(1_000L, policy.nextDelay())
        assertFalse(
            "three automatic attempts are enough; the user decides after that",
            policy.shouldRetry(SessionEnd.TRANSIENT),
        )
        assertEquals(3, policy.failures())
        assertTrue(policy.exhausted())
    }

    @Test
    fun backoffGrowsToFiveSecondsWhenMoreAttemptsAreAllowed() {
        val policy = ReconnectPolicy(maxAttempts = 6)
        val delays = mutableListOf<Long>()

        while (policy.shouldRetry(SessionEnd.TRANSIENT)) {
            delays += policy.nextDelay()
        }

        assertEquals(listOf(500L, 1_000L, 2_000L, 4_000L, 5_000L), delays)
    }

    @Test
    fun aLiveSessionResetsTheSchedule() {
        val policy = ReconnectPolicy()
        policy.shouldRetry(SessionEnd.TRANSIENT)
        policy.nextDelay()

        policy.onConnected()

        assertFalse(policy.exhausted())
        assertTrue(policy.shouldRetry(SessionEnd.TRANSIENT))
        assertEquals(500L, policy.nextDelay())
    }

    @Test
    fun aTemporaryWifiLossIsRetried() {
        assertTrue(ReconnectPolicy().shouldRetry(SessionEnd.TRANSIENT))
    }

    @Test
    fun evictionSuppressesAutomaticRetries() {
        val policy = ReconnectPolicy()
        policy.shouldRetry(SessionEnd.TRANSIENT)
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
