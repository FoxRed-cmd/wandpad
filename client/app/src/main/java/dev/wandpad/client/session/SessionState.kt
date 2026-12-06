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
         * A failure the Host reported without ending the Session, such as a
         * rejected `text_too_long` or an `injection_failed` Command. The text
         * field shows it until the user edits the draft.
         */
        val notice: String? = null,
    ) : SessionState

    data class Disconnected(val message: String) : SessionState
}

// One paired Host is enough for #8: the QR/manual pairing screen stores its
// pin and secret, and the service auto-connects it. Saved Hosts and takeover
// are #9.
