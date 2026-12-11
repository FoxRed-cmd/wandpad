package dev.wandpad.client.session

import org.junit.Assert.assertEquals
import org.junit.Test

/**
 * What a WebSocket close means for reconnecting.
 *
 * The Host ends a Session with a normal close after its Disconnect button, a
 * `bye`, a takeover or a revocation. Retrying any of those would immediately
 * re-open the Session the person at the Host just closed, so only a network
 * failure or a missed heartbeat may stay `TRANSIENT`.
 */
class HostCloseReasonTest {
    @Test
    fun aDeliberateHostDisconnectIsNotRetried() {
        assertEquals(
            SessionEnd.REJECTED,
            HostCloseReason.classify(1000, "disconnected by the Host"),
        )
    }

    @Test
    fun byeAndOtherNormalClosesAreNotRetried() {
        assertEquals(SessionEnd.REJECTED, HostCloseReason.classify(1000, "bye"))
        assertEquals(SessionEnd.REJECTED, HostCloseReason.classify(1000, "takeover denied"))
        assertEquals(SessionEnd.REJECTED, HostCloseReason.classify(1000, "pairing request ended"))
        assertEquals(
            "an unknown normal close is still deliberate",
            SessionEnd.REJECTED,
            HostCloseReason.classify(1000, "the Host closed the Session"),
        )
    }

    @Test
    fun pairingRevocationIsRejected() {
        assertEquals(
            SessionEnd.REJECTED,
            HostCloseReason.classify(1000, "pairing revoked"),
        )
    }

    @Test
    fun evictionIsReportedAsEviction() {
        assertEquals(SessionEnd.EVICTED, HostCloseReason.classify(1000, "evicted"))
    }

    @Test
    fun aHeartbeatTimeoutIsRetried() {
        assertEquals(
            SessionEnd.TRANSIENT,
            HostCloseReason.classify(1000, "heartbeat timeout"),
        )
    }

    @Test
    fun abnormalCloseCodesAreRetried() {
        assertEquals(SessionEnd.TRANSIENT, HostCloseReason.classify(1002, "protocol error"))
        assertEquals(SessionEnd.TRANSIENT, HostCloseReason.classify(1001, "going away"))
        assertEquals(SessionEnd.TRANSIENT, HostCloseReason.classify(1011, ""))
    }

    @Test
    fun theReasonIsComparedWithoutSurroundingWhitespace() {
        assertEquals(
            SessionEnd.REJECTED,
            HostCloseReason.classify(1000, "  disconnected by the Host  "),
        )
    }
}
