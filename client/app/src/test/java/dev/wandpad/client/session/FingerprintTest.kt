package dev.wandpad.client.session

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The pinned identity is parsed and compared, never guessed. */
class FingerprintTest {
    // Independent SHA-256 test vector for the bytes "abc" (FIPS 180-4).
    private val abc = "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD"

    @Test
    fun aFingerprintIsTheSha256OfTheSubjectPublicKeyInfo() {
        val fingerprint = Fingerprint.ofSubjectPublicKeyInfo("abc".toByteArray())

        assertEquals(abc, fingerprint.hex)
    }

    @Test
    fun colonSeparatedUppercaseHexParsesToTheCanonicalValue() {
        val text = abc.chunked(2).joinToString(":")

        assertEquals(abc, Fingerprint.parse(text)?.hex)
    }

    @Test
    fun lowercaseAndBareHexParseToTheSameValue() {
        assertEquals(abc, Fingerprint.parse(abc.lowercase())?.hex)
        assertEquals(abc, Fingerprint.parse(abc.lowercase().chunked(2).joinToString(":"))?.hex)
    }

    @Test
    fun whitespaceFromACopiedDisplayValueIsIgnored() {
        val wrapped = abc.chunked(16).joinToString(":\n")

        assertEquals(abc, Fingerprint.parse("  $wrapped  ")?.hex)
    }

    @Test
    fun theDisplayFormIsColonSeparatedUppercaseHex() {
        val display = Fingerprint.parse(abc)?.display

        assertEquals(95, display?.length)
        assertEquals(31, display?.count { it == ':' })
        assertTrue(display!!.startsWith("BA:78:16:BF"))
    }

    @Test
    fun aMalformedFingerprintIsRejected() {
        assertNull(Fingerprint.parse(""))
        assertNull(Fingerprint.parse(abc.dropLast(1)))
        assertNull(Fingerprint.parse(abc + "00"))
        assertNull(Fingerprint.parse(abc.dropLast(1) + "G"))
        assertNull(Fingerprint.parse("zz"))
    }

    @Test
    fun thePinnedValueMatchesOnlyItsOwnPublicKey() {
        val fingerprint = Fingerprint.ofSubjectPublicKeyInfo("abc".toByteArray())

        assertTrue(fingerprint.matchesSubjectPublicKeyInfo("abc".toByteArray()))
        assertFalse(fingerprint.matchesSubjectPublicKeyInfo("abd".toByteArray()))
    }
}
