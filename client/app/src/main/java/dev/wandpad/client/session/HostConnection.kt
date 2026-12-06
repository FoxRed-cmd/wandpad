package dev.wandpad.client.session

import android.util.Log
import dev.wandpad.client.pad.PadCommand
import dev.wandpad.client.protocol.Auth
import dev.wandpad.client.protocol.AuthFail
import dev.wandpad.client.protocol.AuthOk
import dev.wandpad.client.protocol.Busy
import dev.wandpad.client.protocol.Bye
import dev.wandpad.client.protocol.Challenge
import dev.wandpad.client.protocol.ErrorMessage
import dev.wandpad.client.protocol.Evicted
import dev.wandpad.client.protocol.HelloOk
import dev.wandpad.client.protocol.Message
import dev.wandpad.client.protocol.Ping
import dev.wandpad.client.protocol.Pong
import dev.wandpad.client.protocol.Protocol
import dev.wandpad.client.protocol.ProtocolError
import dev.wandpad.client.protocol.TextFull
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener

/**
 * One pinned TLS WebSocket Session with the Host.
 *
 * The Client trusts exactly the fingerprint saved for the address: a matching
 * certificate connects, any other certificate aborts with a distinct "host
 * identity changed" error, and plaintext is never attempted. After the
 * handshake it sends `hello`, answers the Host's `challenge` with
 * `HMAC-SHA256(secret, nonce)` and only then forwards Pad Commands. A
 * heartbeat `ping` every second keeps the Host's Session alive; `pong` also
 * supplies the RTT shown in the UI.
 */
class HostConnection(
    private val scope: CoroutineScope,
    private val clientName: String,
    private val clientVersion: String,
    private val pinned: PinnedHost,
    private val pairing: PairingCredentials,
    private val onState: (SessionState) -> Unit,
    /** The Host no longer knows this Pairing; the caller should forget it. */
    private val onPairingRevoked: () -> Unit = {},
) {
    val url: String = pinned.address.url
    private val http = pinnedClient(pinned.fingerprint)
    private val heldKeys = HeldKeys()
    private var socket: WebSocket? = null
    private var heartbeat: Job? = null
    private var pingId = 0L

    @Volatile
    private var closed = false

    /** A closed connection cannot be reopened; the service builds a new one. */
    val isClosed: Boolean get() = closed

    @Volatile
    private var connecting = false

    @Volatile
    private var connected = false

    @Volatile
    private var hostName: String = pairing.metadata.hostName

    @Volatile
    private var hostVersion: String = ""

    /**
     * The Host's live full-text capability. `hello_ok`/`challenge`/`auth_ok`
     * seed it and a `text_full` message updates it while the Session is open.
     */
    @Volatile
    private var textFull: Boolean = false

    @Volatile
    private var capabilities: Set<dev.wandpad.client.protocol.Capability> = emptySet()

    /**
     * A text Command the Host rejected. It is shown in the text field, which
     * is the surface the user can correct.
     */
    @Volatile
    private var textError: String? = null

    /**
     * A non-text per-Command failure (key, button, scroll, media). It is shown
     * as a Session notice, never as a text-field error.
     */
    @Volatile
    private var notice: String? = null

    @Volatile
    private var noticeAtMs = 0L

    @Volatile
    private var lastRttMs: Long? = null

    @Volatile
    private var lastPongMs = 0L

    /** Open the Session. Calling this while one is live is a no-op. */
    fun connect() {
        if (closed || connecting || connected) {
            return
        }
        connecting = true
        onState(SessionState.Connecting)
        val request = Request.Builder().url(url).build()
        socket = http.newWebSocket(request, Listener())
    }

    /** Send one Pad Command; ignored until `hello_ok` arrives. */
    @Synchronized
    fun send(command: PadCommand) {
        heldKeys.record(command)
        send(command.toMessage())
    }

    /** Send ups for keys this connection still has down, newest first. */
    @Synchronized
    fun releaseHeldKeys() {
        for (command in heldKeys.releaseCommands()) {
            send(command.toMessage())
        }
    }

    /** Send one protocol message; ignored while the Session is not live. */
    fun send(message: Message) {
        if (!connected) {
            return
        }
        socket?.send(Protocol.encode(message))
    }

    /** Close the Session on purpose and release the HTTP client's threads. */
    fun close() {
        if (closed) {
            return
        }
        closed = true
        connected = false
        connecting = false
        heartbeat?.cancel()
        heartbeat = null
        socket?.close(CODE_NORMAL, "client closed")
        socket = null
        capabilities = emptySet()
        http.dispatcher.executorService.shutdown()
        http.connectionPool.evictAll()
    }

    private fun startHeartbeat() {
        heartbeat?.cancel()
        lastPongMs = System.currentTimeMillis()
        heartbeat = scope.launch {
            while (isActive && connected) {
                delay(HEARTBEAT_MS)
                if (!connected) {
                    break
                }
                if (System.currentTimeMillis() - lastPongMs >= HEARTBEAT_TIMEOUT_MS) {
                    disconnect("Host stopped responding")
                    socket?.close(CODE_NORMAL, "heartbeat timeout")
                    break
                }
                val id = pingId++
                send(Ping(id = id, ts = System.currentTimeMillis()))
            }
        }
    }

    private fun connectedState(rttMs: Long? = lastRttMs): SessionState.Connected =
        SessionState.Connected(
            hostName = hostName,
            version = hostVersion,
            textFull = textFull,
            rttMs = rttMs,
            capabilities = capabilities,
            textError = textError,
            notice = notice,
        )

    /**
     * `hello_ok` is informational: host metadata and the backend
     * capabilities. It never authenticates the Session; `auth_ok` still must
     * follow the `challenge`.
     */
    private fun onHelloOk(ok: HelloOk) {
        if (connected) {
            return
        }
        hostName = ok.hostName
        hostVersion = ok.version
        textFull = ok.textFull
        ok.capabilities?.let { capabilities = it.toSet() }
    }

    private fun onChallenge(challenge: Challenge) {
        if (connected) {
            return
        }
        hostName = challenge.hostName
        hostVersion = challenge.version
        textFull = challenge.textFull
        socket?.send(
            Protocol.encode(
                Auth(
                    pairingId = pairing.metadata.pairingId,
                    mac = PairingProof.mac(pairing.secret, challenge.nonce),
                ),
            ),
        )
    }

    private fun onAuthOk(ok: AuthOk) {
        hostName = ok.hostName
        textFull = ok.textFull
        capabilities = ok.capabilities.toSet()
        connected = true
        connecting = false
        textError = null
        notice = null
        lastPongMs = System.currentTimeMillis()
        onState(connectedState())
        startHeartbeat()
    }

    /** The Host's grant was made, lost, denied or suspended by the lock screen. */
    private fun onTextFull(update: TextFull) {
        // Only an authenticated Session may update the capability; a frame
        // before `auth_ok` must not make the UI look connected.
        if (!connected) {
            return
        }
        textFull = update.v
        // A capability flip is a state change: a text failure from the old
        // state no longer describes what the Host can do.
        textError = null
        onState(connectedState())
    }

    private fun onPong(pong: Pong) {
        lastPongMs = System.currentTimeMillis()
        val rtt = (lastPongMs - pong.ts).coerceAtLeast(0L)
        lastRttMs = rtt
        // Generic injection notices expire; a text error stays until the
        // draft changes or the capability does.
        if (notice != null && lastPongMs - noticeAtMs >= NOTICE_TTL_MS) {
            notice = null
        }
        onState(connectedState(rtt))
    }

    private fun disconnect(message: String) {
        connected = false
        connecting = false
        heartbeat?.cancel()
        heartbeat = null
        onState(SessionState.Disconnected(message))
    }

    private inner class Listener : WebSocketListener() {
        override fun onOpen(webSocket: WebSocket, response: Response) {
            if (webSocket !== socket) {
                return
            }
            webSocket.send(Protocol.encode(helloMessage(clientName, clientVersion)))
        }

        override fun onMessage(webSocket: WebSocket, text: String) {
            if (webSocket !== socket) {
                return
            }
            val message = try {
                Protocol.decode(text)
            } catch (error: ProtocolError) {
                // The Host only sends protocol 1 frames; a malformed frame is
                // not worth keeping the Session for.
                disconnect("protocol error: ${error.message}")
                webSocket.close(CODE_PROTOCOL_ERROR, "bad message")
                return
            }

            when (message) {
                is HelloOk -> onHelloOk(message)
                is TextFull -> onTextFull(message)
                is Challenge -> onChallenge(message)
                is AuthOk -> onAuthOk(message)
                is AuthFail -> {
                    if (PairingRevocation.isUnknownPairing(message.reason)) {
                        onPairingRevoked()
                        disconnect(REVOKED_MESSAGE)
                    } else {
                        disconnect("Authentication failed: ${message.reason}")
                    }
                    webSocket.close(CODE_NORMAL, "auth failed")
                }

                is Busy -> {
                    disconnect(message.reason)
                    webSocket.close(CODE_NORMAL, "busy")
                }

                is Pong -> onPong(message)

                is ErrorMessage -> {
                    // Per-Command failures are reported for the Client's
                    // benefit and do not end the Session; the Host keeps
                    // reading so the next gesture still works. Text failures
                    // go to the text field, everything else to the Session
                    // notice, so a key failure is not blamed on the draft.
                    when (val failure = RecoverableHostError.classify(message.code, message.message)) {
                        is RecoverableHostError.Text -> {
                            textError = failure.message
                            notice = null
                            onState(connectedState())
                            Log.w("Wandpad", "Host rejected text: ${failure.message}")
                        }

                        is RecoverableHostError.Input -> {
                            notice = failure.message
                            noticeAtMs = System.currentTimeMillis()
                            onState(connectedState())
                            Log.w("Wandpad", "Host rejected input: ${failure.message}")
                        }

                        null -> {
                            disconnect(message.message)
                            webSocket.close(CODE_PROTOCOL_ERROR, "host error")
                        }
                    }
                }

                is Bye -> {
                    disconnect(message.message.ifBlank { "Session ended" })
                    webSocket.close(CODE_NORMAL, "bye")
                }

                is Evicted -> {
                    if (PairingRevocation.isRevocationClose(message.reason)) {
                        onPairingRevoked()
                        disconnect(REVOKED_MESSAGE)
                    } else {
                        disconnect(message.reason)
                    }
                    webSocket.close(CODE_NORMAL, "evicted")
                }

                else -> Unit
            }
        }

        override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
            webSocket.close(code, reason)
        }

        override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
            if (webSocket === socket && (connected || connecting)) {
                if (PairingRevocation.isRevocationClose(reason)) {
                    onPairingRevoked()
                    disconnect(REVOKED_MESSAGE)
                } else {
                    disconnect(reason.ifBlank { "Session closed" })
                }
            }
        }

        override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
            if (webSocket === socket && (connected || connecting)) {
                disconnect(
                    if (t.isHostIdentityChanged()) {
                        HOST_IDENTITY_CHANGED_MESSAGE
                    } else {
                        t.message ?: "connection failed"
                    },
                )
            }
        }
    }

    private companion object {
        const val HEARTBEAT_MS = 1_000L
        const val HEARTBEAT_TIMEOUT_MS = 4_000L
        const val CODE_NORMAL = 1000
        const val CODE_PROTOCOL_ERROR = 1002
        const val NOTICE_TTL_MS = 8_000L
        const val REVOKED_MESSAGE = "The Host revoked this Pairing. Pair again to reconnect."
    }
}
