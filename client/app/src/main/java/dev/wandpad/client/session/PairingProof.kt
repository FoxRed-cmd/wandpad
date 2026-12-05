package dev.wandpad.client.session

import java.security.MessageDigest
import javax.crypto.Mac
import javax.crypto.spec.SecretKeySpec

/**
 * The reconnect proof: `HMAC-SHA256(pairing secret, challenge nonce)`.
 *
 * The secret never leaves the Client's Keystore-backed store. Comparison uses
 * [MessageDigest.isEqual], which is constant-time for the same length, instead
 * of String equality.
 */
object PairingProof {
    /** Hex length of one HMAC-SHA256 tag. */
    const val MAC_HEX_LENGTH = 64

    /** Compute the lowercase hex tag over the raw nonce bytes. */
    fun mac(secret: ByteArray, nonce: String): String {
        val mac = Mac.getInstance(ALGORITHM)
        mac.init(SecretKeySpec(secret, ALGORITHM))
        return mac.doFinal(nonce.toByteArray(Charsets.UTF_8)).toHex()
    }

    /** Constant-time check of a received tag. Malformed hex never matches. */
    fun matches(secret: ByteArray, nonce: String, mac: String): Boolean {
        val received = macHexToBytes(mac) ?: return false
        val expected = macHexToBytes(mac(secret, nonce)) ?: return false
        return MessageDigest.isEqual(expected, received)
    }

    private fun macHexToBytes(hex: String): ByteArray? {
        val trimmed = hex.trim()
        if (trimmed.length != MAC_HEX_LENGTH || trimmed.any { it.digitToIntOrNull(16) == null }) {
            return null
        }
        return ByteArray(MAC_HEX_LENGTH / 2) { index ->
            trimmed.substring(index * 2, index * 2 + 2).toInt(16).toByte()
        }
    }

    private fun ByteArray.toHex(): String =
        joinToString("") { "%02x".format(it.toInt() and 0xFF) }

    private const val ALGORITHM = "HmacSHA256"
}
