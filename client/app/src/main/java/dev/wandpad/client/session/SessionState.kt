package dev.wandpad.client.session

/** What the UI needs to know about the one Session this Client has. */
sealed interface SessionState {
    data object Connecting : SessionState

    data class Connected(
        val hostName: String,
        val version: String,
        val textFull: Boolean,
        val rttMs: Long? = null,
    ) : SessionState

    data class Disconnected(val message: String) : SessionState
}

// M0 has no discovery, pairing or saved Hosts yet. The default Host address is
// loopback through `adb reverse tcp:17321 tcp:17321`; the connect screen lets
// the user type a LAN address instead and persists it together with the Host
// fingerprint shown in the Host window. QR/manual pairing is #8.
