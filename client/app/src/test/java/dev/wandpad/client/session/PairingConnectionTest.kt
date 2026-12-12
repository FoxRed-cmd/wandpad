package dev.wandpad.client.session

import dev.wandpad.client.protocol.Capability
import dev.wandpad.client.protocol.Challenge
import dev.wandpad.client.protocol.Hello
import dev.wandpad.client.protocol.HelloOk
import dev.wandpad.client.protocol.Pair
import dev.wandpad.client.protocol.PairResult
import dev.wandpad.client.protocol.Protocol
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
 * The manual TOFU path against a real TLS WebSocket handshake.
 *
 * The manual path must capture the Host SPKI from the handshake, show it, and
 * send nothing until the user confirms. Only after `pair_result{ok}` may the
 * fingerprint and secret become credentials.
 */
class PairingConnectionTest {
    @Test
    fun manualPairingCapturesTheHandshakeAndWaitsForConfirmation() {
        val held = HeldCertificate.Builder()
            .commonName("localhost")
            .addSubjectAlternativeName("localhost")
            .addSubjectAlternativeName("127.0.0.1")
            .build()
        val expected = Fingerprint.ofSubjectPublicKeyInfo(held.certificate.publicKey.encoded)
        val serverMessages = CopyOnWriteArrayList<String>()
        val serverEvents = CopyOnWriteArrayList<String>()
        val pairSeen = CountDownLatch(1)
        fun upgrade() = MockResponse.Builder()
            .webSocketUpgrade(
                object : WebSocketListener() {
                    override fun onOpen(webSocket: WebSocket, response: okhttp3.Response) {
                        serverEvents.add("open")
                    }

                    override fun onFailure(
                        webSocket: WebSocket,
                        t: Throwable,
                        response: okhttp3.Response?,
                    ) {
                        serverEvents.add("failure: $t")
                    }

                    override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
                        webSocket.close(code, null)
                    }

                    override fun onMessage(webSocket: WebSocket, text: String) {
                        serverMessages.add(text)
                        when (val message = Protocol.decode(text)) {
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

                            is Pair -> {
                                pairSeen.countDown()
                                webSocket.send(
                                    Protocol.encode(
                                        PairResult(
                                            ok = true,
                                            pairingId = "pair-1",
                                            secret = "ab".repeat(32),
                                            capabilities = listOf(Capability.MOUSE),
                                        ),
                                    ),
                                )
                            }

                            else -> Unit
                        }
                    }
                },
            )
            .build()
        val server = MockWebServer().apply {
            protocols = listOf(okhttp3.Protocol.HTTP_1_1)
            useHttps(
                HandshakeCertificates.Builder().heldCertificate(held).build().sslSocketFactory(),
            )
            // The first upgrade is only the certificate probe; the Client opens
            // a second, pinned connection once the user confirms.
            enqueue(upgrade())
            enqueue(upgrade())
            start()
        }
        val scope = CoroutineScope(Dispatchers.IO + SupervisorJob())
        val captured = CountDownLatch(1)
        val paired = CountDownLatch(1)
        val seenIdentities = CopyOnWriteArrayList<Fingerprint>()
        val outcomes = CopyOnWriteArrayList<PairingOutcome>()
        val connection = PairingConnection(
            scope = scope,
            clientName = "Pixel",
            clientVersion = "0.1.0",
            request = PairingRequest(
                address = HostAddress("127.0.0.1", server.port),
                token = "123456",
                fingerprint = null,
                hostName = "desk",
            ),
            onOutcome = { outcome ->
                outcomes.add(outcome)
                paired.countDown()
            },
            onIdentity = { fingerprint ->
                seenIdentities.add(fingerprint)
                captured.countDown()
            },
        )
        try {
            connection.connect()

            assertTrue(
                "the identity is captured before the user confirms; outcomes=$outcomes server=$serverEvents",
                captured.await(10, TimeUnit.SECONDS),
            )
            assertEquals(expected, seenIdentities.single())
            Thread.sleep(150)
            assertTrue(
                "a manual Pairing must not send hello or pair before confirmation",
                serverMessages.isEmpty(),
            )

            connection.confirm()

            assertTrue("pair reaches the Host after confirmation", pairSeen.await(5, TimeUnit.SECONDS))
            assertEquals(
                listOf("hello", "pair"),
                serverMessages.map { Protocol.decode(it).type },
            )
            assertTrue(
                "the probe socket is replaced by a pinned connection; events=$serverEvents",
                serverEvents.count { it == "open" } >= 2,
            )
            assertTrue("the outcome arrives", paired.await(5, TimeUnit.SECONDS))
            val outcome = outcomes.single() as PairingOutcome.Paired
            assertEquals(expected.hex, outcome.credentials.metadata.fingerprintHex)
            assertEquals(32, outcome.credentials.secret.size)
        } finally {
            connection.cancel()
            scope.cancel()
            server.close()
        }
    }

    @Test
    fun cancellingAPendingPairingClosesTheHostSocket() {
        val held = HeldCertificate.Builder()
            .commonName("localhost")
            .addSubjectAlternativeName("localhost")
            .addSubjectAlternativeName("127.0.0.1")
            .build()
        val fingerprint = Fingerprint.ofSubjectPublicKeyInfo(held.certificate.publicKey.encoded)
        val pairSeen = CountDownLatch(1)
        val closed = CountDownLatch(1)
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

                                    is Pair -> pairSeen.countDown()
                                    else -> Unit
                                }
                            }

                            override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
                                closed.countDown()
                                webSocket.close(code, null)
                            }

                            override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
                                closed.countDown()
                            }

                            override fun onFailure(
                                webSocket: WebSocket,
                                t: Throwable,
                                response: okhttp3.Response?,
                            ) {
                                closed.countDown()
                            }
                        },
                    )
                    .build(),
            )
            start()
        }
        val scope = CoroutineScope(Dispatchers.IO + SupervisorJob())
        val connection = PairingConnection(
            scope = scope,
            clientName = "Pixel",
            clientVersion = "0.1.0",
            request = PairingRequest(
                address = HostAddress("127.0.0.1", server.port),
                token = "123456",
                fingerprint = fingerprint,
                hostName = "desk",
            ),
            onOutcome = {},
        )
        try {
            connection.connect()
            assertTrue("pair reaches the Host", pairSeen.await(5, TimeUnit.SECONDS))

            connection.cancel()

            assertTrue(
                "cancelling a pending pairing must close the host-side socket instead of leaving a ghost prompt",
                closed.await(2, TimeUnit.SECONDS),
            )
        } finally {
            scope.cancel()
            server.close()
        }
    }
}
