package dev.wandpad.client.session

/**
 * Maps a WebSocket close code to the auto-reconnect decision.
 *
 * The Host uses normal closes for every deliberate end of a Session: its
 * Disconnect button, a protocol `bye`, a lost takeover, a revoked Pairing or an
 * eviction. A going-away, protocol or server close is also a deliberate end,
 * not a reason to re-open what the Host just closed, so only the abnormal
 * codes that mean the socket vanished are `TRANSIENT`. A missed heartbeat
 * reports its own `TRANSIENT` end before the socket closes; close reasons are
 * display text and never decide a retry (#45).
 */
object HostCloseReason {
    /** The connection dropped without a close frame (RFC 6455 §7.1.5). */
    private const val CODE_ABNORMAL = 1006

    /** The TLS handshake failed; retrying is the same kind of transient loss. */
    private const val CODE_TLS_HANDSHAKE = 1015

    fun classify(code: Int): SessionEnd =
        if (code == CODE_ABNORMAL || code == CODE_TLS_HANDSHAKE) {
            SessionEnd.TRANSIENT
        } else {
            SessionEnd.REJECTED
        }
}
