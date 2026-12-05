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
import dev.wandpad.client.MainActivity
import dev.wandpad.client.R
import dev.wandpad.client.pad.PadCommand
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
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

    private val lifecycle = SessionLifecycle()
    private var connection: HostConnection? = null
    private var pinnedHost: PinnedHost? = null
    private var wifiLock: WifiManager.WifiLock? = null

    /**
     * Keys this service sent down and has not yet seen up. The UI releases its
     * own state, but teardown can race the Activity; these ups are the
     * service's defensive half (the Host's release-all is the other half).
     */
    private val heldKeys = mutableSetOf<Int>()

    /** Main-confined: every mutation happens in [onStartCommand], [publish] or [stopSession]. */
    private var stopping = false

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

        val address = HostSettings.load(this)
        val fingerprint = HostSettings.loadFingerprint(this, address)
        if (fingerprint == null) {
            // No TOFU and no plaintext fallback: until a fingerprint is
            // entered there is no identity to verify. Check before starting
            // the foreground notification, so a first launch does not flash
            // it only to stop again.
            _state.value = SessionState.Disconnected(
                getString(R.string.session_identity_missing),
            )
            lifecycle.disconnect()
            stopSession()
            return START_NOT_STICKY
        }

        startForegroundWithType(buildNotification(getString(R.string.session_notification_connecting)))
        acquireWifiLock()

        val pinned = PinnedHost(address, fingerprint)
        val shouldConnect = lifecycle.start()
        val rebuilt = ensureConnection(pinned)
        if (shouldConnect || rebuilt) {
            connection?.connect()
        }
        return START_NOT_STICKY
    }

    override fun onBind(intent: Intent?): IBinder = binder

    override fun onDestroy() {
        lifecycle.destroyed()
        releaseHeldKeys()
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
                updateNotification(
                    getString(R.string.session_notification_connected, next.hostName),
                )
            }

            is SessionState.Disconnected -> {
                lifecycle.disconnected()
                releaseHeldKeys()
                stopSession()
            }
        }
    }

    /** User asked to end the Session from the notification or the UI. */
    fun disconnect() {
        releaseHeldKeys()
        connection?.close()
        _state.value = SessionState.Disconnected(getString(R.string.session_disconnected))
        lifecycle.disconnect()
        stopSession()
    }

    fun send(command: PadCommand) {
        if (command is PadCommand.Key) {
            if (command.down) heldKeys.add(command.code) else heldKeys.remove(command.code)
        }
        connection?.send(command)
    }

    /** Send ups for keys the service still believes are down. */
    private fun releaseHeldKeys() {
        if (heldKeys.isEmpty()) {
            return
        }
        for (code in heldKeys.toList()) {
            connection?.send(PadCommand.Key(code = code, down = false))
        }
        heldKeys.clear()
    }

    private fun stopSession() {
        if (stopping) {
            return
        }
        stopping = true
        releaseWifiLock()
        stopForeground(STOP_FOREGROUND_REMOVE)
        stopSelf()
    }

    /**
     * Return the connection for [pinned], replacing the old one when the
     * address or pinned identity changed or the old connection was closed.
     *
     * Returns true when a new [HostConnection] was built and must be
     * connected.
     */
    private fun ensureConnection(pinned: PinnedHost): Boolean {
        val current = connection
        if (current != null && !current.isClosed && pinned == pinnedHost) {
            return false
        }
        current?.close()
        pinnedHost = pinned
        val version = packageManager.getPackageInfo(packageName, 0).versionName ?: "0.1.0"
        connection = HostConnection(
            scope = scope,
            clientName = Build.MODEL?.ifBlank { "Android" } ?: "Android",
            clientVersion = version,
            pinned = pinned,
            onState = ::publish,        )
        return true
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

        fun send(command: PadCommand) = this@SessionService.send(command)

        fun disconnect() = this@SessionService.disconnect()
    }

    companion object {
        const val ACTION_DISCONNECT = "dev.wandpad.client.action.DISCONNECT"
        private const val CHANNEL_ID = "session"
        private const val NOTIFICATION_ID = 1
    }
}
