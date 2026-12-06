package dev.wandpad.client.session

/**
 * The service's Session lifecycle, free of Android so the teardown and
 * return-to-app paths can be unit-tested.
 *
 * A Session is either not started, starting, live or ended. An ended Session
 * must be started again when the UI returns, and a `Disconnected` report stops
 * the service exactly once. This is the state machine that makes a bind-only
 * recreation connect instead of leaving the UI on an endless spinner.
 */
/** What a bound Activity's resume request should do to the service. */
sealed interface SessionResume {
    /** There is no stored Pairing: show the Pairing form, no foreground service. */
    data object NoPairing : SessionResume

    /** The Session is already starting or live; leave it alone. */
    data object AlreadyRunning : SessionResume

    /** A stored Pairing exists and the service must go foreground and connect. */
    data object Connect : SessionResume
}

class SessionLifecycle {
    private enum class Phase {
        Ended,
        Starting,
        Live,
    }

    private var phase = Phase.Ended

    /**
     * A cold start or return-to-app request from the bound Activity.
     *
     * A missing Pairing must never start a foreground service: the Android
     * service then has nothing to connect and would stop without calling
     * `startForeground`, which is the CP2 ANR.
     */
    fun resume(hasStoredPairing: Boolean): SessionResume {
        if (!hasStoredPairing) {
            phase = Phase.Ended
            return SessionResume.NoPairing
        }
        return if (start()) SessionResume.Connect else SessionResume.AlreadyRunning
    }

    /** A foreground start request; true when the connection must be opened. */
    fun start(): Boolean = when (phase) {
        Phase.Ended -> {
            phase = Phase.Starting
            true
        }

        Phase.Starting, Phase.Live -> false
    }

    /** The Host handshake finished. */
    fun connected() {
        phase = Phase.Live
    }

    /** The Session ended; true when the service should stop itself. */
    fun disconnected(): Boolean {
        val stop = phase != Phase.Ended
        phase = Phase.Ended
        return stop
    }

    /** The user pressed Disconnect. */
    fun disconnect(): Boolean = disconnected()

    /** The service is being destroyed; a later recreation starts over. */
    fun destroyed() {
        phase = Phase.Ended
    }
}
