package dev.wandpad.client.session

import java.io.IOException
import java.net.ConnectException
import java.security.cert.CertificateException
import javax.net.ssl.SSLHandshakeException
import javax.net.ssl.SSLPeerUnverifiedException
import mockwebserver3.MockResponse
import mockwebserver3.MockWebServer
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.tls.HandshakeCertificates
import okhttp3.tls.HeldCertificate
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

/** The pin is exercised against a real TLS handshake, not just exception types. */
class PinnedTlsTest {
    @Test
    fun thePinnedTrustManagerFailureIsAnIdentityChange() {
        assertTrue(HostIdentityChangedException().isHostIdentityChanged())
    }

    @Test
    fun anIdentityFailureWrappedByTheTlsStackIsStillAnIdentityChange() {
        val tls = SSLHandshakeException("handshake failed").apply {
            initCause(HostIdentityChangedException())
        }
        val outer = RuntimeException("connection failed", tls)

        assertTrue(outer.isHostIdentityChanged())
    }

    @Test
    fun peerUnverifiedIsAnIdentityChange() {
        assertTrue(SSLPeerUnverifiedException("certificate pinning failure").isHostIdentityChanged())
    }

    @Test
    fun networkAndProtocolFailuresAreNotIdentityChanges() {
        assertFalse(ConnectException("connection refused").isHostIdentityChanged())
        assertFalse(CertificateException("expired").isHostIdentityChanged())
        assertFalse(RuntimeException("protocol error").isHostIdentityChanged())
    }

    @Test
    fun aMatchingSpkiPinConnectsThroughTheRealHandshake() {
        val held = certificate()
        val server = serverServing(held)
        val client = pinnedClient(fingerprintOf(held))
        try {
            client.newCall(request(server)).execute().use { response ->
                assertEquals(200, response.code)
            }        } finally {
            close(client, server)
        }
    }

    @Test
    fun aDifferentCertificateFailsWithTheDistinctIdentityError() {
        val pinned = certificate()
        val served = certificate()
        val server = serverServing(served)
        val client = pinnedClient(fingerprintOf(pinned))
        try {
            val error = assertThrows(IOException::class.java) {
                client.newCall(request(server)).execute().close()
            }
            assertTrue(
                "expected the host identity changed error, got $error",
                error.isHostIdentityChanged(),
            )
            assertFalse(
                "a TLS certificate failure is not a generic connection error",
                error is ConnectException,
            )
        } finally {
            close(client, server)
        }
    }

    @Test
    fun theTrustManagerItselfRejectsAnUnpinnedCertificate() {
        val pinned = certificate()
        val served = certificate()
        val manager = PinnedTrustManager(fingerprintOf(pinned))

        manager.checkServerTrusted(arrayOf(pinned.certificate), AUTH_TYPE)

        val error = assertThrows(CertificateException::class.java) {
            manager.checkServerTrusted(arrayOf(served.certificate), AUTH_TYPE)
        }
        assertTrue(
            "a trust-all regression must fail this test, got ${error.message}",
            error is HostIdentityChangedException,
        )
    }

    @Test
    fun aFailedConnectDoesNotReplaceTheStoredPin() {
        val stored = certificate()
        val served = certificate()
        val address = HostAddress.DEFAULT
        val hosts = PinnedHosts(TlsMapPinStorage())
        hosts.pin(address, fingerprintOf(stored))
        val server = serverServing(served)
        val client = pinnedClient(hosts.fingerprint(address)!!)
        try {
            val error = assertThrows(IOException::class.java) {
                client.newCall(request(server)).execute().close()
            }
            assertTrue(error.isHostIdentityChanged())
            assertEquals(
                "the stored pin is verified, never silently overwritten on Connect",
                fingerprintOf(stored),
                hosts.fingerprint(address),
            )
        } finally {
            close(client, server)
        }
    }

    private fun certificate(): HeldCertificate =
        HeldCertificate.Builder()
            .commonName("localhost")
            .addSubjectAlternativeName("localhost")
            .addSubjectAlternativeName("127.0.0.1")
            .build()

    private fun fingerprintOf(certificate: HeldCertificate): Fingerprint =
        Fingerprint.ofSubjectPublicKeyInfo(certificate.certificate.publicKey.encoded)

    private fun serverServing(certificate: HeldCertificate): MockWebServer {
        val handshake = HandshakeCertificates.Builder()
            .heldCertificate(certificate)
            .build()
        return MockWebServer().apply {
            useHttps(handshake.sslSocketFactory())
            enqueue(MockResponse.Builder().code(200).body("ok").build())
            start()
        }
    }

    private fun request(server: MockWebServer) =
        Request.Builder().url("https://127.0.0.1:${server.port}/").build()

    private fun close(client: OkHttpClient, server: MockWebServer) {
        client.dispatcher.executorService.shutdown()
        client.connectionPool.evictAll()
        server.close()
    }

    private companion object {
        const val AUTH_TYPE = "ECDHE_ECDSA"
    }
}

private class TlsMapPinStorage : PinStorage {
    private val values = mutableMapOf<String, String>()

    override fun get(key: String): String? = values[key]

    override fun put(key: String, value: String) {
        values[key] = value
    }
}
