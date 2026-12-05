package dev.wandpad.client.session

import java.security.SecureRandom
import java.security.cert.CertificateException
import java.security.cert.X509Certificate
import java.util.Base64
import java.util.Locale
import javax.net.ssl.HostnameVerifier
import javax.net.ssl.SSLContext
import javax.net.ssl.SSLPeerUnverifiedException
import javax.net.ssl.TrustManager
import javax.net.ssl.X509TrustManager
import okhttp3.CertificatePinner
import okhttp3.OkHttpClient

/** The Host presented a certificate that is not the pinned identity. */
class HostIdentityChangedException : CertificateException("host identity changed")

/** A clear, non-network error message for the UI. */
const val HOST_IDENTITY_CHANGED_MESSAGE =
    "Host identity changed. The Host certificate does not match the pinned fingerprint."

/**
 * A certificate verifier that accepts exactly one pinned identity.
 *
 * This is not a trust-all manager: the leaf certificate's SubjectPublicKeyInfo
 * must hash to the pinned digest, and every other certificate is rejected. The
 * Host certificate is self-signed, so the platform CA store cannot validate it;
 * the pin is the trust anchor instead.
 */
class PinnedTrustManager(private val fingerprint: Fingerprint) : X509TrustManager {
    override fun checkClientTrusted(chain: Array<out X509Certificate>?, authType: String?) {
        throw CertificateException("Wandpad does not use client certificates")
    }

    override fun checkServerTrusted(chain: Array<out X509Certificate>?, authType: String?) {
        val leaf = chain?.firstOrNull()
            ?: throw CertificateException("the Host presented no certificate")
        if (!fingerprint.matchesCertificate(leaf)) {
            throw HostIdentityChangedException()
        }
    }

    override fun getAcceptedIssuers(): Array<X509Certificate> = emptyArray()
}

/** Build the one OkHttp client this Client uses for a pinned Host. */
fun pinnedClient(fingerprint: Fingerprint, host: String): OkHttpClient {
    val trustManager = PinnedTrustManager(fingerprint)
    val sslContext = SSLContext.getInstance("TLS").apply {
        init(null, arrayOf<TrustManager>(trustManager), SecureRandom())
    }

    // OkHttp's pinner uses the same SHA-256/SPKI value as the TrustManager.
    // It is a second check after the handshake, not a replacement for it.
    val pin = "sha256/" + Base64.getEncoder().encodeToString(fingerprint.bytes)
    val certificatePinner = CertificatePinner.Builder()
        .add(host.lowercase(Locale.ROOT), pin)
        .build()

    // A self-signed certificate cannot carry the LAN address the user typed.
    // The hostname is accepted only when it presents the pinned public key.
    val hostnameVerifier = HostnameVerifier { _, session ->
        try {
            session.peerCertificates.any { certificate ->
                certificate is X509Certificate && fingerprint.matchesCertificate(certificate)
            }
        } catch (_: SSLPeerUnverifiedException) {
            false
        }
    }

    return OkHttpClient.Builder()
        .sslSocketFactory(sslContext.socketFactory, trustManager)
        .certificatePinner(certificatePinner)
        .hostnameVerifier(hostnameVerifier)
        .build()
}

/** Whether a connection failure means the Host identity did not match. */
fun Throwable.isHostIdentityChanged(): Boolean =
    generateSequence(this) { it.cause }.any { failure ->
        failure is HostIdentityChangedException ||
            failure is SSLPeerUnverifiedException
    }
