package dev.wandpad.client.session

/** Why a Session ended, for the auto-connect decision. */
enum class SessionEnd {
    /** Wi-Fi loss, a dropped socket or a missed heartbeat: try again. */
    TRANSIENT,

    /** The Host deliberately ended the Session (quit, kill switch, bye). */
    REJECTED,

    /** Someone else took the Host over. Do not race them. */
    EVICTED,

    /** The Host is busy and the user has not asked to take over. */
    BUSY,

    /** The user pressed Disconnect or Forget. */
    USER,
}

/**
 * Auto-connect backoff: 0.5 s, 1 s, 2 s, 4 s, then a 5 s ceiling.
 *
 * A temporary Wi-Fi loss therefore produces a handful of spaced retries
 * instead of a tight loop. A Host that rejects the Pairing or a Session that
 * was taken over is not retried automatically; the user decides.
 */
class ReconnectPolicy(
    private val baseMs: Long = 500L,
    private val maxMs: Long = 5_000L,
) {
    private var attempt = 0

    /** The delay before the next transient retry, then count it. */
    fun nextDelay(): Long {
        val shift = attempt.coerceAtMost(MAX_SHIFT)
        val delay = (baseMs shl shift).coerceAtMost(maxMs)
        attempt = (attempt + 1).coerceAtMost(MAX_SHIFT)
        return delay
    }

    /** A live Session resets the schedule for the next loss. */
    fun onConnected() {
        attempt = 0
    }

    /**
     * Whether this end should reconnect on its own.
     *
     * Eviction is deliberately suppressed: retrying while the other Client
     * owns the Host would be a takeover race, and the user can press
     * Reconnect if they still want it.
     */
    fun shouldRetry(end: SessionEnd): Boolean = when (end) {
        SessionEnd.TRANSIENT -> true
        SessionEnd.REJECTED, SessionEnd.EVICTED, SessionEnd.BUSY, SessionEnd.USER -> {
            attempt = 0
            false
        }
    }

    /** The number of transient failures already scheduled. */
    fun failures(): Int = attempt

    private companion object {
        const val MAX_SHIFT = 10
    }
}
