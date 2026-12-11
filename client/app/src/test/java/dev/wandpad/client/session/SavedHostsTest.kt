package dev.wandpad.client.session

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class SavedHostsTest {
    private val now = 1_000_000_000_000L

    @Test
    fun aHostNeverSeenIsLabelledNever() {
        assertEquals(HostAgeBucket.NEVER, hostAge(null, now).bucket)
    }

    @Test
    fun lastSeenUsesMinutesHoursAndDays() {
        assertEquals(
            HostAge(HostAgeBucket.JUST_NOW),
            hostAge(now - 30_000L, now),
        )
        assertEquals(
            HostAge(HostAgeBucket.MINUTES, 5),
            hostAge(now - 5 * 60_000L, now),
        )
        assertEquals(
            HostAge(HostAgeBucket.HOURS, 3),
            hostAge(now - 3 * 3_600_000L, now),
        )
        assertEquals(
            HostAge(HostAgeBucket.DAYS, 2),
            hostAge(now - 2 * 86_400_000L, now),
        )
    }

    @Test
    fun aClockThatMovedBackwardsDoesNotProduceANegativeAge() {
        assertEquals(HostAgeBucket.JUST_NOW, hostAge(now + 60_000L, now).bucket)
    }

    @Test
    fun aNewConnectionIsNamedAfterTheLastIpv4Octet() {
        assertEquals("wandpad 22", defaultPairingName("192.168.3.22"))
        assertEquals("wandpad 1", defaultPairingName("10.0.0.1"))
        assertEquals("wandpad 7", defaultPairingName("127.0.0.7"))
    }

    @Test
    fun aDnsHostFallsBackToItsOwnName() {
        assertEquals("wandpad desk.local", defaultPairingName("desk.local"))
    }

    @Test
    fun aBlankOrMalformedHostStillGetsAName() {
        assertEquals("wandpad", defaultPairingName("   "))
        assertEquals("wandpad 999.1.1.1", defaultPairingName("999.1.1.1"))
    }

    @Test
    fun anUntouchedDefaultOrBlankNameIsNotPinned() {
        assertNull(customPairingName("wandpad 42", "192.168.1.42"))
        assertNull(customPairingName("  wandpad 42  ", "192.168.1.42"))
        assertNull(customPairingName("   ", "192.168.1.42"))
    }

    @Test
    fun aCustomNameIsTrimmedAndStored() {
        assertEquals("Studio", customPairingName("  Studio  ", "192.168.1.42"))
        assertEquals(
            "a name that only looks like another Host's default stays custom",
            "wandpad 43",
            customPairingName("wandpad 43", "192.168.1.42"),
        )
    }

    @Test
    fun aCustomNameReplacesTheDefaultLabel() {
        val unnamed = PairingMetadata(
            pairingId = "pair-1",
            clientName = "Pixel 9",
            hostName = "Desk",
            host = "192.168.1.42",
            port = 17321,
            fingerprintHex = "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD",
            capabilities = emptyList(),
        )

        assertEquals("wandpad 42", unnamed.pairingLabel)
        assertEquals("Studio", unnamed.copy(displayName = "Studio").pairingLabel)
        assertEquals(
            "wandpad 42",
            unnamed.copy(displayName = "   ").pairingLabel,
        )
    }
}
