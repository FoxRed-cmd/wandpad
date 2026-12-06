package dev.wandpad.client.session

import org.junit.Assert.assertEquals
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
}
