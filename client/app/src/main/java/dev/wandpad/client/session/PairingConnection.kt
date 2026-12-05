package dev.wandpad.client.session

import java.security.SecureRandom
import java.security.cert.CertificateException
import java.security.cert.X509Certificate
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicReference
import javax.net.ssl.HostnameVerifier
import javax.net.ssl.SSLContext
import javax.net.ssl.TrustManager
import javax.net.ssl.X509TrustManager
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import dev.wandpad.client.protocol.AuthFail
import dev.wandpad.client.protocol.Bye
import dev.wandpad.client.protocol.Challenge
import dev.wandpad.client.protocol.ErrorMessage
import dev.wandpad.client.protocol.HelloOk
import dev.wandpad.client.protocol.Message
import dev.wandpad.client.protocol.Pair
import dev.wandpad.client.protocol.PairResult
import dev.wandpad.client.protocol.Protocol
import dev.wandpad.client.protocol.ProtocolError

/** The result of one `pair` attempt. */
sealed interface PairingOutcome {
    data class Paired(val credentials: PairingCredentials) : PairingOutcome
    data class Failed(val reason: String) : PairingOutcome
}

/**
 * One TLS `hello` → `challenge` → `pair` exchange.
 *
 * A QR offer always pins the fingerprint before any frame is sent. The manual
 * path has no fingerprint yet; it is the documented TOFU lower-assurance path:
 * the Client accepts the first certificate it sees, records its fingerprint
 * and stores it only after the Host approves the Pairing. There is still no
 * plaintext fallback.
 */
class PairingConnection(
    private val scope: CoroutineScope,
    private val clientName: String,
    private val clientVersion: String,
    private val request: PairingRequest,
    private val onOutcome: (PairingOutcome) -> Unit,
) {
    private val finished = AtomicBoolean(false)
    private val capturedFingerprint = AtomicReference<Fingerprint?>(null)
    private val http: OkHttpClient = request.fingerprint?.let {
        pinnedClient(it)
    } ?: tofuClient()
    private var socket: WebSocket? = null
    private var timeoutJob: Job? = null

    fun connect() {
        val url = request.address.url
        val socket = http.newWebSocket(Request.Builder().url(url).build(), Listener())
        this.socket = socket
        timeoutJob = scope.launch {
            delay(PAIRING_TIMEOUT_MS)
            finish(PairingOutcome.Failed("Pairing timed out. Create a new 6-digit code on the Host."))
        }
    }

    private fun finish(outcome: PairingOutcome) {
        if (!finished.compareAndSet(false, true)) {
            return
        }
        timeoutJob?.cancel()
        socket?.close(CODE_NORMAL, "pairing finished")
        socket = null
        http.dispatcher.executorService.shutdown()
        http.connectionPool.evictAll()
        onOutcome(outcome)
    }

    private fun fail(reason: String) {
        finish(PairingOutcome.Failed(reason))
    }

    /** Stop a pairing attempt without reporting an outcome. */
    fun cancel() {
        if (!finished.compareAndSet(false, true)) {
            return
        }
        timeoutJob?.cancel()
        socket?.close(CODE_NORMAL, "pairing cancelled")
        socket = null
        http.dispatcher.executorService.shutdown()
        http.connectionPool.evictAll()
    }

    private fun capture(response: Response) {
        val certificate = response.handshake?.peerCertificates?.firstOrNull() as? X509Certificate
            ?: return
        capturedFingerprint.set(
            Fingerprint.ofSubjectPublicKeyInfo(certificate.publicKey.encoded),
        )
    }

    private inner class Listener : WebSocketListener() {
        override fun onOpen(webSocket: WebSocket, response: Response) {
            capture(response)
            if (request.fingerprint == null && capturedFingerprint.get() == null) {
                fail("Could not read the Host identity; use the QR path instead.")
                return
            }
            webSocket.send(Protocol.encode(helloMessage(clientName, clientVersion)))
        }

        override fun onMessage(webSocket: WebSocket, text: String) {
            val message = try {
                Protocol.decode(text)
            } catch (error: ProtocolError) {
                fail("The Host sent an invalid frame: ${error.message}")
                return
            }
            when (message) {
                is Challenge -> {
                    webSocket.send(
                        Protocol.encode(Pair(token = request.token, clientName = clientName)),
                    )
                }

                // Informational only; the Host still requires Allow.
                is HelloOk -> Unit
                is PairResult -> onPairResult(message)
                is AuthFail -> fail("The Host refused pairing: ${message.reason}")
                is ErrorMessage -> fail("The Host refused pairing: ${message.message}")
                is Bye -> fail(message.message.ifBlank { "The Host closed the pairing request." })
                else -> Unit
            }
        }

        override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
            fail(
                if (t.isHostIdentityChanged()) {
                    HOST_IDENTITY_CHANGED_MESSAGE
                } else {
                    t.message ?: "Could not reach the Host."
                },
            )
        }

        override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
            if (!finished.get()) {
                fail(reason.ifBlank { "The Host closed the pairing request." })
            }
        }
    }

    private fun onPairResult(result: PairResult) {
        if (!result.ok) {
            fail(result.reason ?: "The Host denied the pairing request.")
            return
        }
        val pairingId = result.pairingId
        val secretHex = result.secret
        val capabilities = result.capabilities
        if (pairingId.isNullOrBlank() || secretHex.isNullOrBlank() || capabilities == null) {
            fail("The Host's pairing response is incomplete.")
            return
        }
        val secret = Hex.decode(secretHex)
        if (secret == null || secret.size != PairingStore.SECRET_BYTES) {
            fail("The Host sent an invalid pairing secret.")
            return
        }
        val fingerprint = request.fingerprint ?: capturedFingerprint.get()
        if (fingerprint == null) {
            fail("The Host identity could not be verified.")
            return
        }
        finish(
            PairingOutcome.Paired(
                PairingCredentials(
                    metadata = PairingMetadata(
                        pairingId = pairingId,
                        clientName = clientName,
                        hostName = request.hostName,
                        host = request.address.host,
                        port = request.address.port,
                        fingerprintHex = fingerprint.hex,
                        capabilities = capabilities,
                    ),
                    secret = secret,
                ),
            ),
        )
    }

    companion object {
        /** The Host's offer lives 120 s; wait for its decision with network slack. */
        internal const val OFFER_TTL_MS = 120_000L
        internal const val PAIRING_TIMEOUT_MS = OFFER_TTL_MS + 15_000L
        private const val CODE_NORMAL = 1000
    }
}

/**
 * Manual pairing has no fingerprint yet. This trust manager accepts the first
 * certificate only so the Client can record its identity; the Pairing is still
 * unapproved until the user clicks Allow on the Host, and every later
 * connection is pinned.
 */
private class TofuTrustManager : X509TrustManager {
    override fun checkClientTrusted(chain: Array<out X509Certificate>?, authType: String?) {
        throw CertificateException("Wandpad does not use client certificates")
    }

    override fun checkServerTrusted(chain: Array<out X509Certificate>?, authType: String?) {
        if (chain.isNullOrEmpty()) {
            throw CertificateException("the Host presented no certificate")
        }
    }

    override fun getAcceptedIssuers(): Array<X509Certificate> = emptyArray()
}

private fun tofuClient(): OkHttpClient {
    val trustManager = TofuTrustManager()
    val sslContext = SSLContext.getInstance("TLS").apply {
        init(null, arrayOf<TrustManager>(trustManager), SecureRandom())
    }
    val hostnameVerifier = HostnameVerifier { _, _ -> true }
    return OkHttpClient.Builder()
        .sslSocketFactory(sslContext.socketFactory, trustManager)
        .hostnameVerifier(hostnameVerifier)
        .build()
}
