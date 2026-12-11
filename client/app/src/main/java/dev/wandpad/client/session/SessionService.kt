package dev.wandpad.client.session

import android.app.Service
import android.content.Context
import android.content.Intent
import android.net.wifi.WifiManager
import android.os.Binder
import android.os.Build
import android.os.IBinder
import android.util.Log
import dev.wandpad.client.BuildConfig
import dev.wandpad.client.R
import dev.wandpad.client.pad.PadCommand
import dev.wandpad.client.protocol.Media
import dev.wandpad.client.protocol.MediaAction
import dev.wandpad.client.protocol.Text
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch

/**
 * Owns the one live Session while the Activity is visible.
 *
 * The service is bound-only: `MainActivity` binds in `onStart` and calls
 * [pause] in `onStop`, so the WebSocket, held keys, pairing attempt, retries
 * and Wi-Fi lock never outlive the visible app. There is no foreground
 * notification and no notification permission.
 *
 * The UI binds to [state] and never owns the connection. Reopening the app
 * binds a fresh (or paused) service and [resume] connects the stored Host
 * again; a deliberate Host close is not retried.
 */
class SessionService : Service() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val binder = LocalBinder()

    private val _state = MutableStateFlow<SessionState>(SessionState.Connecting)
    val state: StateFlow<SessionState> = _state.asStateFlow()

    /** Bumped whenever saved-Host metadata changes; the UI reloads its list. */
    private val _hostsRevision = MutableStateFlow(0)
    val hostsRevision: StateFlow<Int> = _hostsRevision.asStateFlow()

    private val lifecycle = SessionLifecycle()
    private val reconnectPolicy = ReconnectPolicy()
    private var reconnectJob: Job? = null
    private var connection: HostConnection? = null
    private var pairingConnection: PairingConnection? = null
    private var pairingRequest: PairingRequest? = null
    private var pinnedHost: PinnedHost? = null
    private var hostPairing: PairingCredentials? = null
    private var wifiLock: WifiManager.WifiLock? = null

    private val pairingStore by lazy {
        PairingStore(
            DataStorePairingStorage(this),
            AndroidKeystoreSecretStore(this),
        )
    }

    /** Main-confined: every mutation happens on the service's main scope. */
    private var stopping = false

    /** The user pressed Disconnect: reopening the app must not reconnect by itself. */
    private var userStopped = false

    /**
     * The bound Activity resumed. Connect the stored Pairing only when the
     * user did not stop the Session on purpose.
     */
    fun resume() {
        if (pairingConnection != null || userStopped || reconnectPolicy.exhausted()) {
            return
        }
        startStoredConnection()
    }

    /** An explicit Connect/Reconnect tap: start a fresh three-attempt budget. */
    fun reconnect() {
        if (pairingConnection != null) {
            return
        }
        userStopped = false
        reconnectPolicy.reset()
        startStoredConnection()
    }

    /**
     * The Activity is leaving the foreground.
     *
     * End the Session without marking it user-stopped, so the next bind
     * resumes the stored Host. Release held keys while the socket still
     * exists, then close it and cancel any in-flight pairing or retry. The
     * bound service is destroyed after the last unbind; [onDestroy] repeats
     * the cleanup defensively.
     */
    fun pause() {
        // Suppress late callbacks from the socket we are about to close.
        stopping = true
        cancelReconnect()
        // Do not reset the auto-connect budget: backgrounding must not grant a
        // fresh three attempts. Only an explicit Reconnect/select/connect does.
        pairingConnection?.cancel()
        pairingConnection = null
        pairingRequest = null
        connection?.releaseHeldKeys()
        connection?.close()
        connection = null
        hostPairing = null
        pinnedHost = null
        lifecycle.destroyed()
        releaseWifiLock()
    }

    /** Returning to the app or an explicit tap should not wait out a backoff. */
    private fun startStoredConnection() {
        cancelReconnect()
        stopping = false
        if (connection == null) {
            _state.value = SessionState.Connecting
        }
        scope.launch { connectStored() }
    }

    /** Load the saved Pairing and open its Session; runs on the service scope. */
    private suspend fun connectStored() {
        val credentials = runCatching { pairingStore.current() }.getOrElse { error ->
            _state.value = SessionState.Disconnected(
                getString(R.string.pair_pair_store_failed, error.message ?: "Keystore error"),
            )
            lifecycle.destroyed()
            stopSession()
            return
        }
        if (credentials == null) {
            // No pairing, no secret and no plaintext fallback. The bound
            // service stays alive for the Pairing form.
            _state.value = SessionState.Disconnected(
                getString(R.string.pair_required),
            )
            lifecycle.destroyed()
            stopSession()
            return
        }

        when (lifecycle.resume(hasStoredPairing = true)) {
            SessionResume.NoPairing -> Unit
            SessionResume.AlreadyRunning -> return
            SessionResume.Connect -> {
                acquireWifiLock()
                if (ensureConnection(credentials)) {
                    connection?.connect()
                }
            }
        }
    }

    override fun onBind(intent: Intent?): IBinder = binder

    override fun onDestroy() {
        lifecycle.destroyed()
        cancelReconnect()
        connection?.releaseHeldKeys()
        pairingConnection?.cancel()
        connection?.close()
        releaseWifiLock()
        scope.cancel()
        super.onDestroy()
    }

    /**
     * Publish a Session state on the main thread.
     *
     * [HostConnection] calls this from OkHttp reader threads, so it must not
     * touch the Wi-Fi lock or [stopping] directly.
     */
    private fun publish(next: SessionState) {
        scope.launch { applyState(next) }
    }

    /** Main-confined state change. */
    private fun applyState(next: SessionState) {
        if (stopping) {
            return
        }
        _state.value = next
        when (next) {
            is SessionState.Connecting -> Unit

            is SessionState.Connected -> {
                lifecycle.connected()
                reconnectPolicy.reset()
                cancelReconnect()
                markSeen()
            }

            is SessionState.Busy -> Unit

            is SessionState.Disconnected -> {
                lifecycle.disconnected()
                // The connection owns the held-key ledger; if the socket is
                // already gone the Host's release-all covers the other end.
                connection?.releaseHeldKeys()
                if (reconnectPolicy.consumeAttempt(next.end)) {
                    connection?.close()
                    connection = null
                    scheduleReconnect()
                } else {
                    // A rejected, evicted or busy Session must not leave a
                    // half-open connection that makes a later resume think it
                    // is already running. The same is true after the bounded
                    // auto-connect budget runs out: wait for the user to
                    // choose a Host or press Reconnect.
                    connection?.close()
                    connection = null
                    cancelReconnect()
                    if (next.end == SessionEnd.TRANSIENT && reconnectPolicy.exhausted()) {
                        _state.value = next.copy(
                            message = getString(
                                R.string.session_connect_failed,
                                reconnectPolicy.failures(),
                            ),
                        )
                    }
                    stopSession()
                }
            }

            is SessionState.ConfirmIdentity -> Unit
        }
    }

    /** A successful authentication refreshes the Hosts list's last-seen. */
    private fun markSeen() {
        val pairingId = hostPairing?.metadata?.pairingId ?: return
        scope.launch {
            runCatching { pairingStore.markSeen(pairingId) }
            _hostsRevision.value += 1
        }
    }

    private fun hostsChanged() {
        _hostsRevision.value += 1
    }

    /** Retry a transient loss after the bounded backoff. */
    private fun scheduleReconnect() {
        if (stopping) {
            return
        }
        cancelReconnect()
        val wait = reconnectPolicy.nextDelay()
        reconnectJob = scope.launch {
            delay(wait)
            if (stopping) {
                return@launch
            }
            reconnectJob = null
            connectStored()
        }
        (_state.value as? SessionState.Disconnected)?.let {
            _state.value = it.copy(retrying = true)
        }
    }

    private fun cancelReconnect() {
        reconnectJob?.cancel()
        reconnectJob = null
        (_state.value as? SessionState.Disconnected)?.takeIf { it.retrying }?.let {
            _state.value = it.copy(retrying = false)
        }
    }

    /** User asked to end the Session from the UI. */
    fun disconnect() {
        userStopped = true
        cancelReconnect()
        reconnectPolicy.reset()
        connection?.releaseHeldKeys()
        pairingConnection?.cancel()
        pairingConnection = null
        connection?.close()
        connection = null
        _state.value = SessionState.Disconnected(
            getString(R.string.session_disconnected),
            SessionEnd.USER,
        )
        lifecycle.disconnect()
        stopSession()
    }

    /** Ask the Host window to confirm taking over an occupied Host. */
    fun requestTakeover() {
        connection?.requestTakeover()
    }

    /** Switch to another saved Host and connect it. */
    fun switchHost(pairingId: String) {
        scope.launch {
            val credentials = runCatching { pairingStore.load(pairingId) }.getOrNull()
            if (credentials == null) {
                _state.value = SessionState.Disconnected(
                    getString(R.string.hosts_missing),
                    SessionEnd.REJECTED,
                )
                return@launch
            }
            runCatching { pairingStore.setCurrent(pairingId) }
            hostsChanged()
            cancelReconnect()
            reconnectPolicy.reset()
            stopping = false
            userStopped = false
            connection?.releaseHeldKeys()
            connection?.close()
            connection = null
            hostPairing = null
            pinnedHost = null
            pairingConnection?.cancel()
            pairingConnection = null
            lifecycle.destroyed()
            acquireWifiLock()
            _state.value = SessionState.Connecting
            lifecycle.start()
            if (ensureConnection(credentials)) {
                connection?.connect()
            }
        }
    }

    /** Forget one saved Host, including its secret. */
    fun forgetHost(pairingId: String) {
        scope.launch {
            val wasCurrent = pairingStore.currentId() == pairingId
            runCatching { pairingStore.forget(pairingId) }
            hostsChanged()
            if (wasCurrent) {
                disconnect()
            }
        }
    }

    /** Rename a saved Host; a blank or unchanged default name restores the default label. */
    fun renameHost(pairingId: String, displayName: String?) {
        scope.launch {
            runCatching { pairingStore.rename(pairingId, displayName) }
            hostsChanged()
        }
    }

    /**
     * Point a saved Host at another address without re-pairing. The pairing id,
     * fingerprint pin and Keystore secret stay the same; the current Host
     * reconnects on its new address.
     *
     * The caller validates and supplies a typed [address]; a missing Pairing is
     * logged rather than reported as a successful edit.
     */
    fun updateHostEndpoint(pairingId: String, address: HostAddress) {
        scope.launch {
            val updated = runCatching {
                pairingStore.updateEndpoint(pairingId, address)
            }.getOrNull()
            if (updated == null) {
                Log.w("Wandpad", "Cannot update the endpoint of missing Pairing $pairingId")
                return@launch
            }
            hostsChanged()
            if (pairingStore.currentId() != updated.pairingId) {
                return@launch
            }
            val credentials = runCatching { pairingStore.load(updated.pairingId) }
                .getOrNull() ?: return@launch
            reconnectOnNewAddress(credentials)
        }
    }

    /** Close the old socket and open the same paired identity at its new address. */
    private suspend fun reconnectOnNewAddress(credentials: PairingCredentials) {
        cancelReconnect()
        reconnectPolicy.reset()
        stopping = false
        userStopped = false
        connection?.releaseHeldKeys()
        connection?.close()
        connection = null
        hostPairing = null
        pinnedHost = null
        pairingConnection?.cancel()
        pairingConnection = null
        lifecycle.destroyed()
        acquireWifiLock()
        _state.value = SessionState.Connecting
        lifecycle.start()
        if (ensureConnection(credentials)) {
            connection?.connect()
        }
    }

    fun send(command: PadCommand) {
        connection?.send(command)
    }

    /** Send one whole string as one `text` Command. */
    fun sendText(text: String) {
        connection?.send(Text(text))
    }

    /** Send one `media` Command: one OS media key per tap or repeat step. */
    fun sendMedia(action: MediaAction) {
        connection?.send(Media(action))
    }

    /** End the Session but keep the bound service available to the UI. */
    private fun stopSession() {
        if (stopping) {
            return
        }
        stopping = true
        releaseWifiLock()
    }

    /**
     * Run one QR/manual pairing exchange. The secret and the fingerprint pin
     * are stored only after the Host reports a successful `pair_result`.
     */
    fun pair(request: PairingRequest) {
        val normalized = request.copy(
            hostName = request.hostName.ifBlank { "Wandpad Host" },
        )

        stopping = false
        cancelReconnect()
        reconnectPolicy.reset()
        userStopped = false
        connection?.releaseHeldKeys()
        connection?.close()
        connection = null
        hostPairing = null
        pinnedHost = null
        pairingConnection?.cancel()
        acquireWifiLock()
        _state.value = SessionState.Connecting

        pairingRequest = normalized
        val version = packageManager.getPackageInfo(packageName, 0).versionName ?: BuildConfig.VERSION_NAME
        val attempt = PairingConnection(
            scope = scope,
            clientName = Build.MODEL?.ifBlank { "Android" } ?: "Android",
            clientVersion = version,
            request = normalized,
            onOutcome = { outcome -> scope.launch { onPairingOutcome(outcome) } },
            onIdentity = { captured -> scope.launch { onIdentityCaptured(captured) } },
        )
        pairingConnection = attempt
        attempt.connect()
    }

    /** Manual pairing: show the captured identity and wait for the user. */
    private fun onIdentityCaptured(fingerprint: Fingerprint) {
        val request = pairingRequest ?: return
        if (stopping) {
            return
        }
        _state.value = SessionState.ConfirmIdentity(
            hostName = request.hostName,
            address = request.address.text,
            fingerprint = fingerprint,
        )
    }

    fun confirmPairing() {
        val attempt = pairingConnection ?: return
        _state.value = SessionState.Connecting
        attempt.confirm()
    }

    fun cancelPairing() {
        pairingConnection?.cancel()
        pairingConnection = null
        pairingRequest = null
        _state.value = SessionState.Disconnected(getString(R.string.pair_cancelled))
        lifecycle.disconnect()
        stopSession()
    }

    private suspend fun onPairingOutcome(outcome: PairingOutcome) {
        pairingConnection = null
        pairingRequest = null
        if (stopping) {
            return
        }
        when (outcome) {
            is PairingOutcome.Failed -> pairingFailed(outcome.reason)
            is PairingOutcome.Paired -> {
                try {
                    pairingStore.save(outcome.credentials.metadata, outcome.credentials.secret)
                    hostsChanged()
                } catch (error: Exception) {
                    pairingFailed(
                        getString(R.string.pair_pair_store_failed, error.message ?: "Keystore error"),
                    )
                    return
                }
                // Pairing is done; authenticate the new credential now.
                lifecycle.destroyed()
                lifecycle.start()
                reconnectPolicy.reset()
                _state.value = SessionState.Connecting
                if (ensureConnection(outcome.credentials)) {
                    connection?.connect()
                }
            }
        }
    }

    private fun pairingFailed(message: String) {
        _state.value = SessionState.Disconnected(message)
        lifecycle.disconnect()
        stopSession()
    }

    /**
     * Return the connection for the stored Pairing, replacing the old one when
     * the address, identity or secret changed, or the old connection closed.
     *
     * Returns true when a new [HostConnection] was built and must be
     * connected.
     */
    private fun ensureConnection(credentials: PairingCredentials): Boolean {
        val address = credentials.metadata.address
        val fingerprint = credentials.metadata.fingerprint ?: run {
            pairingFailed(getString(R.string.session_identity_missing))
            return false
        }
        val pinned = PinnedHost(address, fingerprint)
        val current = connection
        if (
            current != null &&
            !current.isClosed &&
            pinned == pinnedHost &&
            credentials == hostPairing
        ) {
            return false
        }
        current?.close()
        pinnedHost = pinned
        hostPairing = credentials
        val version = packageManager.getPackageInfo(packageName, 0).versionName ?: BuildConfig.VERSION_NAME
        connection = HostConnection(
            scope = scope,
            clientName = Build.MODEL?.ifBlank { "Android" } ?: "Android",
            clientVersion = version,
            pinned = pinned,
            pairing = credentials,
            onState = ::publish,
            onPairingRevoked = ::forgetRevokedPairing,
        )
        return true
    }

    /**
     * The Host no longer knows this Pairing. Drop the local metadata and the
     * Keystore-wrapped secret so the next launch asks to pair again.
     */
    private fun forgetRevokedPairing() {
        val pairingId = hostPairing?.metadata?.pairingId ?: return
        hostPairing = null
        scope.launch {
            runCatching { pairingStore.forget(pairingId) }
        }
    }

    @Suppress("DEPRECATION")
    @Synchronized
    private fun acquireWifiLock() {
        if (wifiLock != null) {
            return
        }
        val wifi = applicationContext.getSystemService(Context.WIFI_SERVICE) as WifiManager
        // The spec asks for WIFI_MODE_FULL_HIGH_PERF; it is deprecated on newer
        // APIs but still the requested mode for a low-latency control Session.
        wifiLock = wifi.createWifiLock(
            WifiManager.WIFI_MODE_FULL_HIGH_PERF,
            "wandpad:session",
        ).apply {
            setReferenceCounted(false)
            acquire()
        }
    }

    @Synchronized
    private fun releaseWifiLock() {
        wifiLock?.let { lock ->
            if (lock.isHeld) {
                lock.release()
            }
        }
        wifiLock = null
    }

    inner class LocalBinder : Binder() {
        val sessionState: StateFlow<SessionState> get() = state

        val savedHostsRevision: StateFlow<Int> get() = hostsRevision

        fun send(command: PadCommand) = this@SessionService.send(command)

        fun sendText(text: String) = this@SessionService.sendText(text)

        fun sendMedia(action: MediaAction) = this@SessionService.sendMedia(action)

        fun disconnect() = this@SessionService.disconnect()

        fun pause() = this@SessionService.pause()

        fun requestTakeover() = this@SessionService.requestTakeover()

        fun switchHost(pairingId: String) = this@SessionService.switchHost(pairingId)

        fun forgetHost(pairingId: String) = this@SessionService.forgetHost(pairingId)

        fun renameHost(pairingId: String, displayName: String?) =
            this@SessionService.renameHost(pairingId, displayName)

        fun updateHostEndpoint(pairingId: String, address: HostAddress) =
            this@SessionService.updateHostEndpoint(pairingId, address)

        /** Connect a stored Pairing, or show the Pairing form without a service. */
        fun resume() = this@SessionService.resume()

        /** Explicit Connect/Reconnect tap: start over after a failure. */
        fun reconnect() = this@SessionService.reconnect()

        /** Run a pairing exchange on the bound service. */
        fun pair(request: PairingRequest) = this@SessionService.pair(request)

        fun confirmPairing() = this@SessionService.confirmPairing()

        fun cancelPairing() = this@SessionService.cancelPairing()
    }
}
