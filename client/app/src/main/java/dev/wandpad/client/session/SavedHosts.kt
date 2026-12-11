package dev.wandpad.client.session

/**
 * The Pairing label a newly paired Host gets until the user renames it.
 *
 * IPv4 addresses use the last octet, so `192.168.3.22` reads as
 * `wandpad 22`. A name such as `desk.local` is kept as a suffix, and an empty
 * address still gets the bare `wandpad` rather than a blank label.
 */
fun defaultPairingName(host: String): String {
    val trimmed = host.trim()
    if (trimmed.isEmpty()) {
        return "wandpad"
    }
    val octets = trimmed.split('.')
    val ipv4 = octets.size == 4 && octets.all { octet ->
        octet.isNotEmpty() &&
            octet.length <= 3 &&
            octet.all(Char::isDigit) &&
            octet.toInt() in 0..255
    }
    return if (ipv4) "wandpad ${octets.last()}" else "wandpad $trimmed"
}

/**
 * The stored `displayName` for what the user typed in the rename field.
 *
 * A blank name and the current default both mean "no custom name", so the
 * label keeps tracking the address. Returning null here is what stops an
 * untouched rename dialog from pinning `wandpad 22` to a Host that later moves.
 */
fun customPairingName(input: String, host: String): String? {
    val trimmed = input.trim()
    if (trimmed.isEmpty() || trimmed == defaultPairingName(host)) {
        return null
    }
    return trimmed
}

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
