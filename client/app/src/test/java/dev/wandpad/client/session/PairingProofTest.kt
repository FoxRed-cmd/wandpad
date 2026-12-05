package dev.wandpad.client.session

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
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
    fun aCorrectProofMatchesAndAWrongOneDoesNot() {
        val mac = PairingProof.mac(key, data)

        assertTrue(PairingProof.matches(key, data, mac))
        assertFalse(PairingProof.matches(key, data, mac.dropLast(1) + "0"))
        assertFalse(PairingProof.matches(key, "other nonce", mac))
    }

    @Test
    fun malformedOrWrongLengthTagsNeverMatch() {
        assertFalse(PairingProof.matches(key, data, ""))
        assertFalse(PairingProof.matches(key, data, "zz"))
        assertFalse(PairingProof.matches(key, data, "00".repeat(31)))
        assertFalse(PairingProof.matches(key, data, "00".repeat(33)))
    }

    @Test
    fun theNonceIsHashedAsUtf8() {
        val mac = PairingProof.mac(key, "Ж")

        assertTrue(PairingProof.matches(key, "Ж", mac))
        assertFalse(PairingProof.matches(key, "ж", mac))
    }
}
