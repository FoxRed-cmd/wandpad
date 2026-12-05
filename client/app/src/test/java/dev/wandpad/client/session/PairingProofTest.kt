package dev.wandpad.client.session

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Test

class PairingProofTest {
    // RFC 4231, test case 1.
    private val key = ByteArray(20) { 0x0b.toByte() }
    private val data = "Hi There"

    @Test
    fun rfc4231CaseOneMatchesTheStandardHmac() {
        assertEquals(
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7",
            PairingProof.mac(key, data),
        )
    }

    @Test
    fun theNonceIsHashedAsUtf8() {
        // HMAC-SHA256(0x0b * 20, "Ж" in UTF-8), computed independently.
        assertEquals(
            "d05cddcb00e3f5d70739851775f665ed4ed76f6af6959ebc0288e00529717f23",
            PairingProof.mac(key, "Ж"),
        )
        assertNotEquals(PairingProof.mac(key, "Ж"), PairingProof.mac(key, "ж"))
    }

    @Test
    fun everyTagIs64LowercaseHexCharacters() {
        assertEquals(64, PairingProof.mac(key, data).length)
        assertEquals(
            PairingProof.mac(key, data).lowercase(),
            PairingProof.mac(key, data),
        )
    }
}
