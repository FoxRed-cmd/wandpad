package dev.wandpad.client.session

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PairingRevocationTest {
    @Test
    fun theHostRevocationCloseReasonIsRecognised() {
        assertTrue(PairingRevocation.isRevocationClose("pairing revoked"))
        assertTrue(PairingRevocation.isRevocationClose(" pairing revoked "))
        assertFalse(PairingRevocation.isRevocationClose("bye"))
        assertFalse(PairingRevocation.isRevocationClose("heartbeat timeout"))
    }

    @Test
    fun anUnknownPairingAuthFailureIsRecognised() {
        assertTrue(PairingRevocation.isUnknownPairing("unknown pairing"))
        assertFalse(PairingRevocation.isUnknownPairing("authentication failed"))
        assertFalse(PairingRevocation.isUnknownPairing("too many failed attempts"))
    }

    @Test
    fun theClientWaitsForTheWholeHostOfferBeforeGivingUp() {
        assertTrue(
            "the Client must outlast the Host's 120 s offer",
            PairingConnection.PAIRING_TIMEOUT_MS > PairingConnection.OFFER_TTL_MS,
        )
    }
}
