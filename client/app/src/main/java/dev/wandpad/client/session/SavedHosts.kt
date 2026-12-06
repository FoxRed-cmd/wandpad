package dev.wandpad.client.session

/** A coarse age bucket for a saved Host's last successful Session. */
enum class HostAgeBucket {
    NEVER,
    JUST_NOW,
    MINUTES,
    HOURS,
    DAYS,
}

/** The last-seen label the Hosts screen renders, kept free of Android. */
data class HostAge(val bucket: HostAgeBucket, val amount: Long = 0L)

/**
 * Turn a stored `lastSeenAt` into something a person can read.
 *
 * Future timestamps (a clock change between runs) read as "just now" rather
 * than a negative age.
 */
fun hostAge(lastSeenAt: Long?, now: Long): HostAge {
    if (lastSeenAt == null) {
        return HostAge(HostAgeBucket.NEVER)
    }
    val ageMs = (now - lastSeenAt).coerceAtLeast(0L)
    val minutes = ageMs / 60_000L
    val hours = ageMs / 3_600_000L
    val days = ageMs / 86_400_000L
    return when {
        minutes < 1L -> HostAge(HostAgeBucket.JUST_NOW)
        minutes < 60L -> HostAge(HostAgeBucket.MINUTES, minutes)
        hours < 24L -> HostAge(HostAgeBucket.HOURS, hours)
        else -> HostAge(HostAgeBucket.DAYS, days)
    }
}
