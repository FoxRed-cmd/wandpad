package dev.wandpad.client.session

import org.junit.Assert.assertEquals
import org.junit.Test

/**
 * What a WebSocket close means for reconnecting.
 *
 * The Host ends a Session with a normal close after its Disconnect button, a
 * `bye`, a takeover or a revocation, and a going-away/protocol/server close is
 * still a deliberate end rather than a broken link. None of those may retry.
 * Only the abnormal close codes that mean the socket vanished are `TRANSIENT`;
 * a missed heartbeat reports its own `TRANSIENT` end before the socket closes,
 * so it never reaches the close-code classifier.
 */
class HostCloseReasonTest {
    @Test
    fun onlyAbnormalCloseCodesAreRetried() {
        assertEquals(SessionEnd.TRANSIENT, HostCloseReason.classify(1006))
        assertEquals(SessionEnd.TRANSIENT, HostCloseReason.classify(1015))
    }

    @Test
    fun deliberateNormalAndGoingAwayClosesAreNotRetried() {
        assertEquals(SessionEnd.REJECTED, HostCloseReason.classify(1000))
        assertEquals(SessionEnd.REJECTED, HostCloseReason.classify(1001))
    }

    @Test
    fun protocolAndServerClosesAreNotRetried() {
        assertEquals(SessionEnd.REJECTED, HostCloseReason.classify(1002))
        assertEquals(SessionEnd.REJECTED, HostCloseReason.classify(1011))
    }

    @Test
    fun anUnknownCloseCodeIsTreatedAsDeliberate() {
        assertEquals(SessionEnd.REJECTED, HostCloseReason.classify(3000))
    }
}
