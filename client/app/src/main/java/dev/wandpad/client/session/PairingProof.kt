package dev.wandpad.client.session

import javax.crypto.Mac
import javax.crypto.spec.SecretKeySpec

/**
 * The reconnect proof: `HMAC-SHA256(pairing secret, challenge nonce)`.
 *
 * The secret never leaves the Client's Keystore-backed store. The tag is the
 * lower-case hex the Host verifies with its constant-time comparison.
 */
object PairingProof {
    /** Compute the lowercase hex tag over the raw nonce bytes. */
    fun mac(secret: ByteArray, nonce: String): String {
        val mac = Mac.getInstance(ALGORITHM)
        mac.init(SecretKeySpec(secret, ALGORITHM))
        return Hex.encode(mac.doFinal(nonce.toByteArray(Charsets.UTF_8)))
    }

    private const val ALGORITHM = "HmacSHA256"
}
