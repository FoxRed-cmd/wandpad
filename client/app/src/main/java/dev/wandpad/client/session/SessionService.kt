package dev.wandpad.client.session

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.wifi.WifiManager
import android.os.Binder
import android.os.Build
import android.os.IBinder
import dev.wandpad.client.BuildConfig
import dev.wandpad.client.MainActivity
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
 * Keeps the Session alive while the Client is backgrounded.
 *
 * The WebSocket lives here, not in the Activity: the foreground service holds
 * a `connectedDevice` type, a high-performance Wi-Fi lock and a Disconnect
 * action. The UI binds to [state] and never owns the connection.
 *
 * Android may destroy the service while the Activity is backgrounded. The
 * Activity therefore starts it again from `onStart`, and every start request
 * rebuilds or reconnects the [HostConnection] when necessary; this is also the
 * path that resumes after a notification Disconnect or a Host quit.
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
    private var foregroundStarted = false

    private val pairingStore by lazy {
        PairingStore(
            DataStorePairingStorage(this),
            AndroidKeystoreSecretStore(this),
        )
    }

    /** Main-confined: every mutation happens in [onStartCommand], [publish] or [stopSession]. */
    private var stopping = false

    /** The user pressed Disconnect: reopening the app must not reconnect by itself. */
    private var userStopped = false

    override fun onCreate() {
        super.onCreate()
        createNotificationChannel()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_DISCONNECT) {
            disconnect()
            return START_NOT_STICKY
        }

        // Reached on launch, Reconnect, and when the UI returns to a service
        // that Android destroyed while backgrounded. A bind-only recreation
        // never gets here, which is why MainActivity starts on every onStart.
        stopping = false

        if (intent?.action == ACTION_PAIR) {
            startForegroundWithType(
                buildNotification(getString(R.string.session_notification_connecting)),
            )
            acquireWifiLock()
            startPairing(intent)
            return START_NOT_STICKY
        }

        // A started service must go foreground before any work, even if that
        // work later finds no Pairing. The Activity's cold-start path binds
        // instead and uses [resume], so it never starts this service at all.
        startForegroundWithType(
            buildNotification(getString(R.string.session_notification_connecting)),
        )
        acquireWifiLock()
        scope.launch { connectStored() }
        return START_NOT_STICKY
    }

    /**
     * The bound Activity resumed. Connect the stored Pairing only when no
     * budget was spent and the user did not stop the Session on purpose.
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

    /** Returning to the app or an explicit tap should not wait out a backoff. */
    private fun startStoredConnection() {
        cancelReconnect()
        stopping = false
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
            // No pairing, no secret and no plaintext fallback. A bind-only
            // service stays alive for the Pairing form; a started one stops.
            _state.value = SessionState.Disconnected(
                getString(R.string.pair_required),
            )
            lifecycle.destroyed()
            if (foregroundStarted) {
                stopSession()
            }
            return
        }

        when (lifecycle.resume(hasStoredPairing = true)) {
            SessionResume.NoPairing -> Unit
            SessionResume.AlreadyRunning -> return
            SessionResume.Connect -> {
                startForegroundWithType(
                    buildNotification(getString(R.string.session_notification_connecting)),
                )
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
        stopForeground(STOP_FOREGROUND_REMOVE)
        super.onDestroy()
    }

    /**
     * Publish a Session state on the main thread.
     *
     * [HostConnection] calls this from OkHttp reader threads, so it must not
     * touch notifications, the Wi-Fi lock or [stopping] directly.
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
            is SessionState.Connecting -> updateNotification(
                getString(R.string.session_notification_connecting),
            )

            is SessionState.Connected -> {
                lifecycle.connected()
                reconnectPolicy.reset()
                cancelReconnect()
                markSeen()
                updateNotification(
                    getString(R.string.session_notification_connected, next.hostName),
                )
            }

            is SessionState.Busy -> {
                // Keep the foreground service alive: the user may ask for a
                // takeover, and returning to the app must show the same state.
                updateNotification(
                    getString(R.string.session_notification_busy, next.hostName),
                )
            }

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
                    // auto-connect budget runs out: stop and let the user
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

            is SessionState.ConfirmIdentity -> updateNotification(
                getString(R.string.pair_confirm_notification),
            )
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
        updateNotification(getString(R.string.session_notification_retrying, wait / 1_000.0))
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

    /** User asked to end the Session from the notification or the UI. */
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
            startForegroundWithType(
                buildNotification(getString(R.string.session_notification_connecting)),
            )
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

    /** Rename a saved Host; a blank name restores the default label. */
    fun renameHost(pairingId: String, displayName: String) {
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
     * Returns false when [host] and [port] do not form a valid endpoint.
     */
    fun updateHostEndpoint(pairingId: String, host: String, port: String): Boolean {
        val address = HostAddress.parse("$host:$port") ?: return false
        scope.launch {
            val updated = runCatching {
                pairingStore.updateEndpoint(pairingId, address)
            }.getOrNull() ?: return@launch
            hostsChanged()
            if (pairingStore.currentId() != updated.pairingId) {
                return@launch
            }
            val credentials = runCatching { pairingStore.load(updated.pairingId) }
                .getOrNull() ?: return@launch
            reconnectOnNewAddress(credentials)
        }
        return true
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
        startForegroundWithType(
            buildNotification(getString(R.string.session_notification_connecting)),
        )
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

    private fun stopSession() {
        if (stopping) {
            return
        }
        stopping = true
        releaseWifiLock()
        if (foregroundStarted) {
            stopForeground(STOP_FOREGROUND_REMOVE)
            foregroundStarted = false
            stopSelf()
        }
    }

    /**
     * Run one QR/manual pairing exchange. The secret and the fingerprint pin
     * are stored only after the Host reports a successful `pair_result`.
     */
    private fun startPairing(intent: Intent) {
        val host = intent.getStringExtra(EXTRA_HOST) ?: return pairingFailed("The Host address is missing.")
        val port = intent.getIntExtra(EXTRA_PORT, 0)
        val token = intent.getStringExtra(EXTRA_TOKEN) ?: return pairingFailed("The 6-digit code is missing.")
        val hostName = intent.getStringExtra(EXTRA_HOST_NAME) ?: "Wandpad Host"
        val address = HostAddress.parse("$host:$port")
            ?: return pairingFailed("The Host address is invalid.")
        val fingerprint = intent.getStringExtra(EXTRA_FINGERPRINT)?.let {
            Fingerprint.parse(it) ?: return pairingFailed("The Host fingerprint is invalid.")
        }

        cancelReconnect()
        reconnectPolicy.reset()
        userStopped = false
        connection?.close()
        connection = null
        hostPairing = null
        pairingConnection?.cancel()
        _state.value = SessionState.Connecting
        updateNotification(getString(R.string.pair_pairing))

        val request = PairingRequest(
            address = address,
            token = token,
            fingerprint = fingerprint,
            hostName = hostName,
        )
        pairingRequest = request
        val version = packageManager.getPackageInfo(packageName, 0).versionName ?: BuildConfig.VERSION_NAME
        val attempt = PairingConnection(
            scope = scope,
            clientName = Build.MODEL?.ifBlank { "Android" } ?: "Android",
            clientVersion = version,
            request = request,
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
        updateNotification(getString(R.string.pair_confirm_notification))
    }

    fun confirmPairing() {
        val attempt = pairingConnection ?: return
        _state.value = SessionState.Connecting
        updateNotification(getString(R.string.pair_pairing))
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
                updateNotification(getString(R.string.session_notification_connecting))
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

    private fun startForegroundWithType(notification: Notification) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            startForeground(
                NOTIFICATION_ID,
                notification,
                ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE,
            )
        } else {
            startForeground(NOTIFICATION_ID, notification)
        }
        foregroundStarted = true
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

    private fun createNotificationChannel() {
        val manager = getSystemService(NotificationManager::class.java)
        val channel = NotificationChannel(
            CHANNEL_ID,
            getString(R.string.session_channel),
            NotificationManager.IMPORTANCE_LOW,
        )
        channel.setShowBadge(false)
        manager.createNotificationChannel(channel)
    }

    private fun buildNotification(text: String): Notification {
        val open = PendingIntent.getActivity(
            this,
            0,
            Intent(this, MainActivity::class.java).apply {
                flags = Intent.FLAG_ACTIVITY_SINGLE_TOP
            },
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val disconnect = PendingIntent.getService(
            this,
            1,
            Intent(this, SessionService::class.java).setAction(ACTION_DISCONNECT),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        return Notification.Builder(this, CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_notification)
            .setContentTitle(getString(R.string.session_title))
            .setContentText(text)
            .setContentIntent(open)
            .setOngoing(true)
            .setCategory(Notification.CATEGORY_SERVICE)
            .addAction(
                Notification.Action.Builder(
                    null,
                    getString(R.string.session_action_disconnect),
                    disconnect,
                ).build(),
            )
            .build()
    }

    private fun updateNotification(text: String) {
        val manager = getSystemService(NotificationManager::class.java)
        manager.notify(NOTIFICATION_ID, buildNotification(text))
    }

    inner class LocalBinder : Binder() {
        val sessionState: StateFlow<SessionState> get() = state

        val savedHostsRevision: StateFlow<Int> get() = hostsRevision

        fun send(command: PadCommand) = this@SessionService.send(command)

        fun sendText(text: String) = this@SessionService.sendText(text)

        fun sendMedia(action: MediaAction) = this@SessionService.sendMedia(action)

        fun disconnect() = this@SessionService.disconnect()

        fun requestTakeover() = this@SessionService.requestTakeover()

        fun switchHost(pairingId: String) = this@SessionService.switchHost(pairingId)

        fun forgetHost(pairingId: String) = this@SessionService.forgetHost(pairingId)

        fun renameHost(pairingId: String, displayName: String) =
            this@SessionService.renameHost(pairingId, displayName)

        fun updateHostEndpoint(pairingId: String, host: String, port: String): Boolean =
            this@SessionService.updateHostEndpoint(pairingId, host, port)

        /** Connect a stored Pairing, or show the Pairing form without a service. */
        fun resume() = this@SessionService.resume()

        /** Explicit Connect/Reconnect tap: start over after a failure. */
        fun reconnect() = this@SessionService.reconnect()

        fun confirmPairing() = this@SessionService.confirmPairing()

        fun cancelPairing() = this@SessionService.cancelPairing()
    }

    companion object {
        const val ACTION_DISCONNECT = "dev.wandpad.client.action.DISCONNECT"
        const val ACTION_PAIR = "dev.wandpad.client.action.PAIR"
        const val EXTRA_HOST = "dev.wandpad.client.extra.HOST"
        const val EXTRA_PORT = "dev.wandpad.client.extra.PORT"
        const val EXTRA_TOKEN = "dev.wandpad.client.extra.TOKEN"
        const val EXTRA_FINGERPRINT = "dev.wandpad.client.extra.FINGERPRINT"
        const val EXTRA_HOST_NAME = "dev.wandpad.client.extra.HOST_NAME"

        /** Build the intent the Activity uses to start a pairing attempt. */
        fun pairIntent(context: Context, request: PairingRequest): Intent =
            Intent(context, SessionService::class.java).apply {
                action = ACTION_PAIR
                putExtra(EXTRA_HOST, request.address.host)
                putExtra(EXTRA_PORT, request.address.port)
                putExtra(EXTRA_TOKEN, request.token)
                putExtra(EXTRA_HOST_NAME, request.hostName)
                request.fingerprint?.let { putExtra(EXTRA_FINGERPRINT, it.hex) }
            }

        private const val CHANNEL_ID = "session"
        private const val NOTIFICATION_ID = 1
    }
}
