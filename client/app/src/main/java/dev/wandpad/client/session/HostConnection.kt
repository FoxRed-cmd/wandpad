package dev.wandpad.client.session

import dev.wandpad.client.pad.PadCommand
import dev.wandpad.client.protocol.Bye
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
 * handshake it sends `hello`, waits for `hello_ok` and then forwards Pad
 * Commands. A heartbeat `ping` every second keeps the Host's Session alive;
 * `pong` also supplies the RTT shown in the UI.
 */
class HostConnection(
    private val scope: CoroutineScope,
    private val clientName: String,
    private val clientVersion: String,
    private val pinned: PinnedHost,
    private val onState: (SessionState) -> Unit,
) {
    val url: String = pinned.address.url
    private val http = pinnedClient(pinned.fingerprint)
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
    private var host: HelloOk? = null

    /**
     * The Host's live full-text capability. `hello_ok` seeds it and a
     * `text_full` message updates it while the Session is open.
     */
    @Volatile
    private var textFull = false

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
    fun send(command: PadCommand) {
        send(command.toMessage())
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
        host = null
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

    private fun connectedState(rttMs: Long? = lastRttMs): SessionState.Connected? {
        val hello = host ?: return null
        return SessionState.Connected(
            hostName = hello.hostName,
            version = hello.version,
            textFull = textFull,
            rttMs = rttMs,
            // An older Host sends no capabilities. Treat that as mouse-only:
            // never emit a key the Host may reject while still scrolling.
            capabilities = hello.capabilities?.toSet() ?: emptySet(),
        )
    }

    private fun onHelloOk(hello: HelloOk) {
        host = hello
        textFull = hello.textFull
        connected = true
        connecting = false
        lastPongMs = System.currentTimeMillis()
        onState(connectedState() ?: return)
        startHeartbeat()
    }

    /** The Host's grant was made, lost, denied or suspended by the lock screen. */
    private fun onTextFull(update: TextFull) {
        textFull = update.v
        connectedState()?.let(onState)
    }

    private fun onPong(pong: Pong) {
        lastPongMs = System.currentTimeMillis()
        val rtt = (lastPongMs - pong.ts).coerceAtLeast(0L)
        lastRttMs = rtt
        connectedState(rtt)?.let(onState)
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
                is Pong -> onPong(message)

                is ErrorMessage -> {
                    disconnect(message.message)
                    webSocket.close(CODE_PROTOCOL_ERROR, "host error")
                }

                is Bye -> {
                    disconnect(message.message.ifBlank { "Session ended" })
                    webSocket.close(CODE_NORMAL, "bye")
                }

                is Evicted -> {
                    disconnect(message.reason)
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
                disconnect(reason.ifBlank { "Session closed" })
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
    }
}
