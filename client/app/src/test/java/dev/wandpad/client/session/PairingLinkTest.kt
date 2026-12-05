package dev.wandpad.client.session

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PairingLinkTest {
    private val fingerprint = "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD"
    private val token = "0123456789abcdef0123456789abcdef"

    private fun link(
        host: String = "192.168.1.42",
        port: Int = 17321,
        fp: String = fingerprint,
        token: String = this.token,
        name: String = "Desk%20PC",
    ): String = "wandpad://pair?host=$host&port=$port&fp=$fp&token=$token&name=$name"

    @Test
    fun aValidQrProducesAFullyCheckedOffer() {
        val result = PairingLink.parse(link())

        assertTrue("got $result", result is PairingLinkResult.Ok)
        val offer = (result as PairingLinkResult.Ok).offer
        assertEquals(HostAddress("192.168.1.42", 17321), offer.address)
        assertEquals(fingerprint, offer.fingerprint.hex)
        assertEquals(token, offer.token)
        assertEquals("Desk PC", offer.hostName)
        assertEquals(token, offer.toRequest().token)
        assertEquals(fingerprint, offer.toRequest().fingerprint?.hex)
    }

    @Test
    fun aColonFingerprintAndHostNameAreAccepted() {
        val colon = fingerprint.chunked(2).joinToString(":")
        val result = PairingLink.parse(link(fp = colon, name = "desk.local"))

        assertTrue(result is PairingLinkResult.Ok)
        assertEquals(
            fingerprint,
            (result as PairingLinkResult.Ok).offer.fingerprint.hex,
        )
    }

    @Test
    fun theTokenIsCanonicalisedToLowerCaseHex() {
        val result = PairingLink.parse(link(token = token.uppercase()))

        assertEquals(token, (result as PairingLinkResult.Ok).offer.token)
    }

    @Test
    fun aWrongSchemeOrAuthorityIsRejected() {
        assertTrue(PairingLink.parse("https://pair?host=x") is PairingLinkResult.Invalid)
        assertTrue(PairingLink.parse("wandpad://notpair?host=x") is PairingLinkResult.Invalid)
        assertTrue(PairingLink.parse("not a uri") is PairingLinkResult.Invalid)
    }

    @Test
    fun everyRequiredFieldIsEnforced() {
        assertTrue(PairingLink.parse("wandpad://pair") is PairingLinkResult.Invalid)
        assertTrue(PairingLink.parse(link(host = "")) is PairingLinkResult.Invalid)
        assertTrue(PairingLink.parse(link(port = 0)) is PairingLinkResult.Invalid)
        assertTrue(PairingLink.parse(link(port = 70000)) is PairingLinkResult.Invalid)
        assertTrue(PairingLink.parse(link(fp = "1234")) is PairingLinkResult.Invalid)
        assertTrue(PairingLink.parse(link(token = "short")) is PairingLinkResult.Invalid)
        assertTrue(PairingLink.parse(link(token = "z".repeat(32))) is PairingLinkResult.Invalid)
        assertTrue(PairingLink.parse(link(name = "")) is PairingLinkResult.Invalid)
    }

    @Test
    fun duplicateOrMalformedParametersAreRejected() {
        assertTrue(
            PairingLink.parse("${link()}&host=evil") is PairingLinkResult.Invalid,
        )
        assertTrue(PairingLink.parse("wandpad://pair?hostonly") is PairingLinkResult.Invalid)
    }

    @Test
    fun aMalformedAddressIsRejected() {
        assertTrue(PairingLink.parse(link(host = "bad host")) is PairingLinkResult.Invalid)
        assertTrue(PairingLink.parse(link(host = "http://x")) is PairingLinkResult.Invalid)
    }

    @Test
    fun aManualRequestHasNoFingerprintUntilPairingSucceeds() {
        val request = PairingRequest(
            address = HostAddress("192.168.1.42", 17321),
            token = "123456",
            fingerprint = null,
            hostName = "192.168.1.42",
        )

        assertNull(request.fingerprint)
        assertEquals("123456", request.token)
    }
}
