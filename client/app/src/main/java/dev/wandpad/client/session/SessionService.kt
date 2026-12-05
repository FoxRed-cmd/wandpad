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

/**
 * Keeps the Session alive while the Client is backgrounded.
 *
 * The WebSocket lives here, not in the Activity: the foreground service holds
 * a `connectedDevice` type, a high-performance Wi-Fi lock and a Disconnect
 * action. The UI binds to [state] and never owns the connection.
 */
class SessionService : Service() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val binder = LocalBinder()

    private val _state = MutableStateFlow<SessionState>(SessionState.Connecting)
    val state: StateFlow<SessionState> = _state.asStateFlow()

    private var connection: HostConnection? = null
    private var wifiLock: WifiManager.WifiLock? = null
    private var stopping = false

    override fun onCreate() {
        super.onCreate()
        createNotificationChannel()
        val version = packageManager.getPackageInfo(packageName, 0).versionName ?: "0.1.0"
        connection = HostConnection(
            scope = scope,
            clientName = Build.MODEL?.ifBlank { "Android" } ?: "Android",
            clientVersion = version,
            onState = ::publish,
        )
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_DISCONNECT) {
            disconnect()
            return START_NOT_STICKY
        }

        stopping = false
        startForegroundWithType(buildNotification(getString(R.string.session_notification_connecting)))
        acquireWifiLock()
        connection?.connect()
        return START_NOT_STICKY
    }

    override fun onBind(intent: Intent?): IBinder = binder

    override fun onDestroy() {
        connection?.close()
        releaseWifiLock()
        scope.cancel()
        stopForeground(STOP_FOREGROUND_REMOVE)
        super.onDestroy()
    }

    private fun publish(next: SessionState) {
        _state.value = next
        when (next) {
            is SessionState.Connecting -> updateNotification(
                getString(R.string.session_notification_connecting),
            )

            is SessionState.Connected -> updateNotification(
                getString(R.string.session_notification_connected, next.hostName),
            )

            is SessionState.Disconnected -> stopSession()
        }
    }

    /** User asked to end the Session from the notification or the UI. */
    fun disconnect() {
        connection?.close()
        _state.value = SessionState.Disconnected(getString(R.string.session_disconnected))
        stopSession()
    }

    fun send(command: PadCommand) {
        connection?.send(command)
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
