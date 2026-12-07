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
 * Bounded auto-connect: at most [maxAttempts] connection attempts in a row,
 * with a 0.5 s, 1 s, 2 s, 4 s, then 5 s ceiling between them.
 *
 * A phone that opens the app to a Host that is off must not spin forever:
 * three failed attempts are enough, then the Hosts screen waits for the user.
 * A rejected Pairing or a Session that was taken over is not retried
 * automatically at all; the user decides.
 *
 * The policy counts *failed* attempts. The first connection made by the
 * service is attempt one, so [shouldRetry] answers for the failure of that
 * attempt and [failures] reports how many have failed.
 */
class ReconnectPolicy(
    private val baseMs: Long = 500L,
    private val maxMs: Long = 5_000L,
    private val maxAttempts: Int = 3,
) {
    private var failures = 0

    /**
     * Whether this end should reconnect on its own.
     *
     * A [SessionEnd.TRANSIENT] failure consumes one attempt; anything else
     * resets the budget because the next attempt will be user-initiated.
     */
    fun shouldRetry(end: SessionEnd): Boolean = when (end) {
        SessionEnd.TRANSIENT -> {
            failures += 1
            failures < maxAttempts
        }

        SessionEnd.REJECTED, SessionEnd.EVICTED, SessionEnd.BUSY, SessionEnd.USER -> {
            failures = 0
            false
        }
    }

    /** The delay before the next transient retry, based on failed attempts. */
    fun nextDelay(): Long {
        val shift = (failures - 1).coerceIn(0, MAX_SHIFT)
        return (baseMs shl shift).coerceAtMost(maxMs)
    }

    /** A live Session, a manual connect or a fresh app start resets the budget. */
    fun onConnected() {
        failures = 0
    }

    /** The number of consecutive failed attempts in the current budget. */
    fun failures(): Int = failures

    /** True after [maxAttempts] consecutive failures; no auto-retry remains. */
    fun exhausted(): Boolean = failures >= maxAttempts

    private companion object {
        const val MAX_SHIFT = 10
    }
}
