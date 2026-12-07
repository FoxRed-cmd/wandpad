package dev.wandpad.client.session

import dev.wandpad.client.protocol.Capability

/** What the UI needs to know about the one Session this Client has. */
sealed interface SessionState {
    data object Connecting : SessionState

    data class Connected(
        val hostName: String,
        val version: String,
        val textFull: Boolean,
        val rttMs: Long? = null,
        /**
         * Capabilities the Host's backend and this Pairing both allow, from
         * `auth_ok` (narrowed from the informational `hello_ok`).
         */
        val capabilities: Set<Capability> = emptySet(),
        /**
         * The Host rejected a `text` Command (for example `text_too_long`)
         * without ending the Session. The text field shows it until the draft
         * changes or `text_full` flips.
         */
        val textError: String? = null,
        /**
         * A non-text Command failed (`injection_failed`): a key, button,
         * scroll or media action. Shown as a Session notice, never as a text
         * error, and it expires.
         */
        val notice: String? = null,
    ) : SessionState

    data class Disconnected(
        val message: String,
        /** Why it ended; the service auto-retries only [SessionEnd.TRANSIENT]. */
        val end: SessionEnd = SessionEnd.REJECTED,
        /** A transient retry is scheduled and can still be cancelled. */
        val retrying: Boolean = false,
    ) : SessionState

    /**
     * The Host has another Session. The Client may ask the person at the Host
     * window to allow a takeover; nothing happens until they say yes.
     */
    data class Busy(
        val hostName: String,
        val reason: String,
        val phase: TakeoverPhase = TakeoverPhase.IN_USE,
    ) : SessionState

    /**
     * Manual pairing captured the Host certificate. The user must compare this
     * fingerprint with the Host window before the Client sends `pair`.
     */
    data class ConfirmIdentity(
        val hostName: String,
        val address: String,
        val fingerprint: Fingerprint,
    ) : SessionState
}

/** What the busy screen is doing, one explicit state instead of flag pairs. */
enum class TakeoverPhase {
    /** Another Session owns the Host; the user may ask to take over. */
    IN_USE,

    /** The request is waiting for the person at the Host window. */
    REQUESTING,

    /** The Host, the rate limit or the deadline refused the request. */
    DENIED,
}

// The Client keeps several saved Hosts, auto-connects the selected one, and
// can ask a busy Host for a confirmed takeover. The Pad, Keyboard and text
// screens only care about Connected.
