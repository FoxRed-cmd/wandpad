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
    ) : SessionState

    data class Disconnected(val message: String) : SessionState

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

// One paired Host is enough for #8: the QR/manual pairing screen stores its
// pin and secret, and the service auto-connects it. Saved Hosts and takeover
// are #9.
