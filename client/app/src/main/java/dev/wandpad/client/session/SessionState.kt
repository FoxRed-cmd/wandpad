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
