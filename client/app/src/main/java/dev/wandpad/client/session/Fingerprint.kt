package dev.wandpad.client.session

import java.security.MessageDigest
import java.security.cert.X509Certificate
import java.util.Locale

/**
 * The pinned Host identity: the SHA-256 of the certificate's
 * SubjectPublicKeyInfo.
 *
 * The same value is shown by the Host window and `wandpad status` as
 * uppercase colon-separated hex (a `sha256/` pin in OkHttp terms). Parsing is
 * deliberately lenient about case and separators, but strict about the digest
 * itself: a malformed value is never silently truncated or padded.
 */
@ConsistentCopyVisibility
data class Fingerprint private constructor(val hex: String) {
    /** The form people copy from the Host: `AA:BB:...`. */
    val display: String get() = hex.chunked(2).joinToString(":")

    /** The raw digest, for OkHttp's `sha256/` pin format. */
    val bytes: ByteArray get() = hexToBytes(hex)

    /** Whether this digest matches one certificate's SubjectPublicKeyInfo. */
    fun matchesSubjectPublicKeyInfo(spki: ByteArray): Boolean =
        MessageDigest.getInstance("SHA-256").digest(spki).contentEquals(bytes)

    /** Whether this digest matches [certificate]'s SubjectPublicKeyInfo. */
    fun matchesCertificate(certificate: X509Certificate): Boolean =
        matchesSubjectPublicKeyInfo(certificate.publicKey.encoded)

    companion object {
        private const val HEX_LENGTH = 64

        /**
         * Parse uppercase or lowercase hex, with colon separators or none.
         * Whitespace is ignored, so a value copied across lines still parses.
         */
        fun parse(text: String): Fingerprint? {
            val hex = text
                .filterNot { it.isWhitespace() || it == ':' }
                .uppercase(Locale.ROOT)
            if (hex.length != HEX_LENGTH) {
                return null
            }
            if (hex.any { it !in '0'..'9' && it !in 'A'..'F' }) {
                return null
            }
            return Fingerprint(hex)
        }

        /** Compute the identity of a certificate's SubjectPublicKeyInfo. */
        fun ofSubjectPublicKeyInfo(spki: ByteArray): Fingerprint {
            val digest = MessageDigest.getInstance("SHA-256").digest(spki)
            return Fingerprint(
                digest.joinToString("") { "%02X".format(it.toInt() and 0xFF) },
            )
        }
    }
}

private fun hexToBytes(hex: String): ByteArray =
    ByteArray(hex.length / 2) { index ->
        hex.substring(index * 2, index * 2 + 2).toInt(16).toByte()
    }
