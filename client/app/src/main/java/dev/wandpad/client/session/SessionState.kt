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

/** Where the M0 Client looks for the Host. */
const val DEFAULT_HOST_URL = "ws://127.0.0.1:17321/"

// M0 has no discovery or pairing yet. On a device, forward the Host port over
// USB before launching the app:
//
//     adb reverse tcp:17321 tcp:17321
//
// The Client then reaches the Host at 127.0.0.1:17321 exactly as it does on
// loopback. TLS and a real address arrive with the pairing slices.
