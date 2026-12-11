package dev.wandpad.client.session

/**
 * Maps a WebSocket close frame to the auto-reconnect decision.
 *
 * The Host uses normal closes for every deliberate end of a Session: its
 * Disconnect button (`disconnected by the Host`), a protocol `bye`, a lost
 * takeover, a revoked Pairing or an eviction. Retrying those would immediately
 * re-open the Session the person at the Host just closed, so they are final.
 * Only abnormal close codes and a missed heartbeat are `TRANSIENT`.
 */
object HostCloseReason {
    /** Normal WebSocket closure: whoever closed it meant to end the Session. */
    private const val CODE_NORMAL = 1000

    private const val HOST_DISCONNECT = "disconnected by the Host"
    private const val BYE = "bye"
    private const val EVICTED = "evicted"
    private const val HEARTBEAT_TIMEOUT = "heartbeat timeout"

    fun classify(code: Int, reason: String): SessionEnd {
        if (code != CODE_NORMAL) {
            // 1001 going away, 1002 protocol error, 1011 server error and
            // abnormal 1006/1015 all mean the link broke, not that a person
            // chose to end this Session.
            return SessionEnd.TRANSIENT
        }
        return when (reason.trim()) {
            HEARTBEAT_TIMEOUT -> SessionEnd.TRANSIENT
            EVICTED -> SessionEnd.EVICTED
            // `disconnected by the Host`, `bye`, `pairing revoked`,
            // `takeover denied`, `pairing request ended` and any other normal
            // close: the Host deliberately ended the Session.
            else -> SessionEnd.REJECTED
        }
    }
}
