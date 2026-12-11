package dev.wandpad.client.session

import dev.wandpad.client.protocol.Auth
import dev.wandpad.client.protocol.Busy
import dev.wandpad.client.protocol.BusyReason
import dev.wandpad.client.protocol.Challenge
import dev.wandpad.client.protocol.Capability
import dev.wandpad.client.protocol.Hello
import dev.wandpad.client.protocol.HelloOk
import dev.wandpad.client.protocol.Protocol
import dev.wandpad.client.protocol.Takeover
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import mockwebserver3.MockResponse
import mockwebserver3.MockWebServer
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okhttp3.tls.HandshakeCertificates
import okhttp3.tls.HeldCertificate
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * A real pinned TLS WebSocket Session against a scripted Host.
 *
 * The takeover wait is a live socket too: if it fails while the Client is
 * showing the "waiting for the Host" spinner, the Session must report a
 * `busy` end instead of hanging forever.
 */
class HostConnectionTest {
    @Test
    fun aSocketFailureWhileWaitingForATakeoverEndsTheBusyState() {
        val held = HeldCertificate.Builder()
            .commonName("localhost")
            .addSubjectAlternativeName("localhost")
            .addSubjectAlternativeName("127.0.0.1")
            .build()
        val fingerprint = Fingerprint.ofSubjectPublicKeyInfo(held.certificate.publicKey.encoded)
        val busySent = CountDownLatch(1)
        val waitingSent = CountDownLatch(1)
        val serverSocket = CopyOnWriteArrayList<WebSocket>()

        val server = MockWebServer().apply {
            protocols = listOf(okhttp3.Protocol.HTTP_1_1)
            useHttps(
                HandshakeCertificates.Builder().heldCertificate(held).build().sslSocketFactory(),
            )
            enqueue(
                MockResponse.Builder()
                    .webSocketUpgrade(
                        object : WebSocketListener() {
                            override fun onMessage(webSocket: WebSocket, text: String) {
                                when (Protocol.decode(text)) {
                                    is Hello -> {
                                        webSocket.send(
                                            Protocol.encode(
                                                HelloOk(
                                                    hostName = "desk",
                                                    version = "0.1.0",
                                                    textFull = false,
                                                    capabilities = listOf(Capability.MOUSE),
                                                ),
                                            ),
                                        )
                                        webSocket.send(
                                            Protocol.encode(
                                                Challenge(
                                                    hostName = "desk",
                                                    version = "0.1.0",
                                                    nonce = "nonce",
                                                    textFull = false,
                                                ),
                                            ),
                                        )
                                    }

                                    is Auth -> {
                                        // The HMAC proof passed; the Host is
                                        // already busy with another Session.
                                        webSocket.send(
                                            Protocol.encode(
                                                Busy(
                                                    reason = "the Host is in use",
                                                    reasonCode = BusyReason.IN_USE,
                                                ),
                                            ),
                                        )
                                        serverSocket.add(webSocket)
                                        busySent.countDown()
                                    }

                                    is Takeover -> {
                                        webSocket.send(
                                            Protocol.encode(
                                                Busy(
                                                    reason = "waiting for the Host",
                                                    reasonCode = BusyReason.WAITING,
                                                ),
                                            ),
                                        )
                                        waitingSent.countDown()
                                    }

                                    else -> Unit
                                }
                            }
                        },
                    )
                    .build(),
            )
            start()
        }

        val scope = CoroutineScope(Dispatchers.IO + SupervisorJob())
        val states = CopyOnWriteArrayList<SessionState>()
        val connected = CountDownLatch(1)
        val credentials = PairingCredentials(
            metadata = PairingMetadata(
                pairingId = "pair-1",
                clientName = "Pixel",
                hostName = "desk",
                host = "127.0.0.1",
                port = server.port,
                fingerprintHex = fingerprint.hex,
                capabilities = listOf(Capability.MOUSE),
            ),
            secret = ByteArray(PairingStore.SECRET_BYTES) { it.toByte() },
        )
        val connection = HostConnection(
            scope = scope,
            clientName = "Pixel",
            clientVersion = "0.1.0",
            pinned = PinnedHost(HostAddress("127.0.0.1", server.port), fingerprint),
            pairing = credentials,
            onState = { state ->
                states.add(state)
                if (state is SessionState.Busy) {
                    connected.countDown()
                }
            },
        )

        try {
            connection.connect()
            assertTrue(
                "the Host reports busy; states=$states",
                connected.await(10, TimeUnit.SECONDS),
            )
            assertEquals(
                TakeoverPhase.IN_USE,
                states.filterIsInstance<SessionState.Busy>().last().phase,
            )

            connection.requestTakeover()
            assertTrue(
                "the request reaches the Host",
                waitingSent.await(5, TimeUnit.SECONDS),
            )
            assertTrue(
                "the UI shows the takeover spinner",
                states.filterIsInstance<SessionState.Busy>().last().phase ==
                    TakeoverPhase.REQUESTING,
            )

            // The Wi-Fi drops while the spinner is up.
            dropOpenConnections(server)

            val disconnected = awaitDisconnected(states)
            assertEquals(
                "a failed busy socket ends as BUSY, not an endless spinner",
                SessionEnd.BUSY,
                disconnected.end,
            )
        } finally {
            connection.close()
            scope.cancel()
            // A violently cancelled socket can leave MockWebServer's queue
            // task waiting; the assertions above already checked the Client.
            serverSocket.forEach { runCatching { it.cancel() } }
            runCatching { server.close() }
        }
    }

    @Test
    fun aHostDisconnectCloseIsFinalAtTheSocketSeam() {
        val held = HeldCertificate.Builder()
            .commonName("localhost")
            .addSubjectAlternativeName("localhost")
            .addSubjectAlternativeName("127.0.0.1")
            .build()
        val fingerprint = Fingerprint.ofSubjectPublicKeyInfo(held.certificate.publicKey.encoded)
        val closeSent = CountDownLatch(1)

        val server = MockWebServer().apply {
            protocols = listOf(okhttp3.Protocol.HTTP_1_1)
            useHttps(
                HandshakeCertificates.Builder().heldCertificate(held).build().sslSocketFactory(),
            )
            enqueue(
                MockResponse.Builder()
                    .webSocketUpgrade(
                        object : WebSocketListener() {
                            override fun onMessage(webSocket: WebSocket, text: String) {
                                when (Protocol.decode(text)) {
                                    is Hello -> {
                                        webSocket.send(
                                            Protocol.encode(
                                                HelloOk(
                                                    hostName = "desk",
                                                    version = "0.1.0",
                                                    textFull = false,
                                                ),
                                            ),
                                        )
                                        webSocket.send(
                                            Protocol.encode(
                                                Challenge(
                                                    hostName = "desk",
                                                    version = "0.1.0",
                                                    nonce = "nonce",
                                                    textFull = false,
                                                ),
                                            ),
                                        )
                                    }

                                    is Auth -> {
                                        // The person at the Host pressed
                                        // Disconnect: a normal close on purpose.
                                        webSocket.close(1000, "disconnected by the Host")
                                        closeSent.countDown()
                                    }

                                    else -> Unit
                                }
                            }
                        },
                    )
                    .build(),
            )
            start()
        }

        val scope = CoroutineScope(Dispatchers.IO + SupervisorJob())
        val states = CopyOnWriteArrayList<SessionState>()
        val credentials = PairingCredentials(
            metadata = PairingMetadata(
                pairingId = "pair-1",
                clientName = "Pixel",
                hostName = "desk",
                host = "127.0.0.1",
                port = server.port,
                fingerprintHex = fingerprint.hex,
                capabilities = listOf(Capability.MOUSE),
            ),
            secret = ByteArray(PairingStore.SECRET_BYTES) { it.toByte() },
        )
        val connection = HostConnection(
            scope = scope,
            clientName = "Pixel",
            clientVersion = "0.1.0",
            pinned = PinnedHost(HostAddress("127.0.0.1", server.port), fingerprint),
            pairing = credentials,
            onState = states::add,
        )

        try {
            connection.connect()
            assertTrue("the Host closes the Session", closeSent.await(10, TimeUnit.SECONDS))

            val disconnected = awaitDisconnected(states)
            assertEquals(
                "a deliberate Host disconnect must not be retried",
                SessionEnd.REJECTED,
                disconnected.end,
            )
        } finally {
            connection.close()
            scope.cancel()
            runCatching { server.close() }
        }
    }

    /**
     * Close the accepted TCP socket under the upgraded WebSocket.
     *
     * MockWebServer's server-side `WebSocket.cancel()` cannot be used
     * (its `call` is null), so reach the same abrupt network loss through the
     * socket set the server already tracks.
     */
    private fun dropOpenConnections(server: MockWebServer) {
        val accessor = MockWebServer::class.java.getDeclaredMethod(
            "access\$getOpenClientSockets\$p",
            MockWebServer::class.java,
        )
        accessor.isAccessible = true
        @Suppress("UNCHECKED_CAST")
        val sockets = accessor.invoke(null, server) as Set<java.net.Socket>
        sockets.forEach { socket -> runCatching { socket.close() } }
    }

    private fun awaitDisconnected(states: List<SessionState>): SessionState.Disconnected {
        val deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(10)
        while (System.nanoTime() < deadline) {
            states.filterIsInstance<SessionState.Disconnected>().lastOrNull()?.let { return it }
            Thread.sleep(20)
        }
        throw AssertionError("no Disconnected state; states=$states")
    }
}
