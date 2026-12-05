package dev.wandpad.client.session

import java.net.ConnectException
import java.security.cert.CertificateException
import javax.net.ssl.SSLHandshakeException
import javax.net.ssl.SSLPeerUnverifiedException
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** Only a real pin failure is reported as "host identity changed". */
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
    fun okHttpCertificatePinnerMismatchIsAnIdentityChange() {
        assertTrue(SSLPeerUnverifiedException("certificate pinning failure").isHostIdentityChanged())
    }

    @Test
    fun networkAndProtocolFailuresAreNotIdentityChanges() {
        assertFalse(ConnectException("connection refused").isHostIdentityChanged())
        assertFalse(CertificateException("expired").isHostIdentityChanged())
        assertFalse(RuntimeException("protocol error").isHostIdentityChanged())
    }
}
