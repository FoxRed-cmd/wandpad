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
import okhttp3.Handshake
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
 * the Client accepts the first certificate it sees, shows its fingerprint for
 * the user to confirm against the Host window, and only then sends `pair`.
 * The pin and secret are stored only after the Host approves the Pairing.
 * There is still no plaintext fallback.
 *
 * On the manual path the first socket is only a certificate probe: the Host
 * drops a silent upgrade after its short auth deadline, which is far shorter
 * than a person reading a fingerprint. Once the user confirms, the probe socket
 * is closed and a fresh connection is opened with the captured fingerprint
 * pinned, so `hello` arrives well inside the Host's deadline.
 */
class PairingConnection(
    private val scope: CoroutineScope,
    private val clientName: String,
    private val clientVersion: String,
    private val request: PairingRequest,
    private val onOutcome: (PairingOutcome) -> Unit,
    /**
     * Manual pairing only: the certificate was captured and the user must
     * confirm this fingerprint before any `hello`/`pair` frame is sent.
     */
    private val onIdentity: (Fingerprint) -> Unit = {},
) {
    private val finished = AtomicBoolean(false)
    private val capturedFingerprint = AtomicReference<Fingerprint?>(null)
    private val confirmed = AtomicBoolean(request.fingerprint != null)
    private val helloStarted = AtomicBoolean(false)
    private val pinnedStarted = AtomicBoolean(false)
    private val lock = Any()
    @Volatile private var socket: WebSocket? = null
    @Volatile private var http: OkHttpClient = request.fingerprint?.let {
        pinnedClient(it)
    } ?: tofuClient(::captureCertificate)
    private var timeoutJob: Job? = null

    fun connect() {
        val client = http
        val webSocket = client.newWebSocket(
            Request.Builder().url(request.address.url).build(),
            Listener(captureOnly = request.fingerprint == null),
        )
        synchronized(lock) {
            socket = webSocket
        }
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
        val (webSocket, client) = takeSocket()
        webSocket?.close(CODE_NORMAL, "pairing finished")
        client.dispatcher.executorService.shutdown()
        client.connectionPool.evictAll()
        onOutcome(outcome)
    }

    private fun fail(reason: String) {
        finish(PairingOutcome.Failed(reason))
    }

    /**
     * The user confirmed the captured Host identity for a manual Pairing.
     * This is the only point where the manual path starts the protocol.
     */
    fun confirm() {
        if (finished.get() || !confirmed.compareAndSet(false, true)) {
            return
        }
        startPinned()
    }

    /**
     * Replace the certificate probe with a connection pinned to the captured
     * identity, then start the protocol on it.
     */
    private fun startPinned() {
        if (!pinnedStarted.compareAndSet(false, true)) {
            return
        }
        val fingerprint = capturedFingerprint.get()
        if (fingerprint == null) {
            fail("Could not read the Host identity; use the QR path instead.")
            return
        }
        val (probe, probeClient) = synchronized(lock) {
            val previous = socket to http
            socket = null
            http = pinnedClient(fingerprint)
            previous
        }
        probe?.cancel()
        probeClient.dispatcher.executorService.shutdown()
        probeClient.connectionPool.evictAll()
        val client = http
        val webSocket = client.newWebSocket(
            Request.Builder().url(request.address.url).build(),
            Listener(captureOnly = false),
        )
        synchronized(lock) {
            if (finished.get()) {
                webSocket.cancel()
                return
            }
            socket = webSocket
        }
    }

    private fun startHello(webSocket: WebSocket) {
        if (!helloStarted.compareAndSet(false, true)) {
            return
        }
        webSocket.send(Protocol.encode(helloMessage(clientName, clientVersion)))
    }

    /** Stop a pairing attempt without reporting an outcome. */
    fun cancel() {
        if (!finished.compareAndSet(false, true)) {
            return
        }
        timeoutJob?.cancel()
        val (webSocket, client) = takeSocket()
        webSocket?.close(CODE_NORMAL, "pairing cancelled")
        client.dispatcher.executorService.shutdown()
        client.connectionPool.evictAll()
    }

    /**
     * Detach the current socket and its client together.
     *
     * Read the socket before clearing the field: a version that assigned
     * `socket = null` first handed `close` a null socket, so the Host never saw
     * the Client leave and kept the Allow/Deny prompt until the offer expired.
     */
    private fun takeSocket(): kotlin.Pair<WebSocket?, OkHttpClient> = synchronized(lock) {
        val current = socket
        socket = null
        current to http
    }

    /**
     * Record the Host SPKI from the real TLS handshake.
     *
     * OkHttp's WebSocket path forces `EventListener.NONE` and its upgrade
     * response can carry an empty peer-certificate list, so the
     * [TofuTrustManager] is the reliable source: it sees the actual chain
     * before the upgrade response is built. The response is kept as a
     * secondary source for platforms that do expose it.
     */
    private fun capture(handshake: Handshake?) {
        val certificate = handshake?.peerCertificates?.firstOrNull() as? X509Certificate
            ?: return
        captureCertificate(certificate)
    }

    private fun captureCertificate(certificate: X509Certificate) {
        capturedFingerprint.compareAndSet(
            null,
            Fingerprint.ofSubjectPublicKeyInfo(certificate.publicKey.encoded),
        )
    }

    private inner class Listener(
        private val captureOnly: Boolean,
    ) : WebSocketListener() {
        override fun onOpen(webSocket: WebSocket, response: Response) {
            if (captureOnly) {
                capture(response.handshake)
                val fingerprint = capturedFingerprint.get()
                if (fingerprint == null) {
                    fail("Could not read the Host identity; use the QR path instead.")
                    return
                }
                onIdentity(fingerprint)
                // A very fast tap can confirm before this callback returns.
                if (confirmed.get()) {
                    startPinned()
                }
                return
            }
            startHello(webSocket)
        }

        override fun onMessage(webSocket: WebSocket, text: String) {
            if (captureOnly) {
                // The probe socket is silent by design; the Host may expire it
                // before the person has read the fingerprint.
                return
            }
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
            if (captureOnly) {
                // Before the certificate is captured this is a real failure;
                // afterwards the probe may simply be closed or expired.
                if (capturedFingerprint.get() == null) {
                    fail(
                        if (t.isHostIdentityChanged()) {
                            HOST_IDENTITY_CHANGED_MESSAGE
                        } else {
                            t.message ?: "Could not reach the Host."
                        },
                    )
                }
                return
            }
            fail(
                if (t.isHostIdentityChanged()) {
                    HOST_IDENTITY_CHANGED_MESSAGE
                } else {
                    t.message ?: "Could not reach the Host."
                },
            )
        }

        override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
            if (captureOnly) {
                return
            }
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
private class TofuTrustManager(
    private val onCertificate: (X509Certificate) -> Unit,
) : X509TrustManager {
    override fun checkClientTrusted(chain: Array<out X509Certificate>?, authType: String?) {
        throw CertificateException("Wandpad does not use client certificates")
    }

    override fun checkServerTrusted(chain: Array<out X509Certificate>?, authType: String?) {
        val leaf = chain?.firstOrNull()
            ?: throw CertificateException("the Host presented no certificate")
        onCertificate(leaf)
    }

    override fun getAcceptedIssuers(): Array<X509Certificate> = emptyArray()
}

/**
 * Manual TOFU client. The trust manager records the leaf it accepted during
 * the actual handshake; OkHttp's WebSocket upgrade response does not reliably
 * expose the peer chain.
 */
private fun tofuClient(onCertificate: (X509Certificate) -> Unit): OkHttpClient {
    val trustManager = TofuTrustManager(onCertificate)
    val sslContext = SSLContext.getInstance("TLS").apply {
        init(null, arrayOf<TrustManager>(trustManager), SecureRandom())
    }
    val hostnameVerifier = HostnameVerifier { _, _ -> true }
    return OkHttpClient.Builder()
        .sslSocketFactory(sslContext.socketFactory, trustManager)
        .hostnameVerifier(hostnameVerifier)
        .build()
}
