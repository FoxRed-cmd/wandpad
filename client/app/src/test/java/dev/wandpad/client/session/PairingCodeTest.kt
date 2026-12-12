package dev.wandpad.client.session

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class PairingCodeTest {
    @Test
    fun sixDigitsAreAcceptedWithOptionalSpacesAndHyphens() {
        assertEquals("123456", PairingCode.normalize("123456"))
        assertEquals("123456", PairingCode.normalize("123 456"))
        assertEquals("123456", PairingCode.normalize(" 123-456 "))
    }

    @Test
    fun anythingElseIsRejected() {
        assertNull(PairingCode.normalize(""))
        assertNull(PairingCode.normalize("12345"))
        assertNull(PairingCode.normalize("1234567"))
        assertNull(PairingCode.normalize("12345a"))
        assertNull(PairingCode.normalize("١٢٣٤٥٦"))
    }

    @Test
    fun formattingGroupsTheDigitsForReading() {
        assertEquals("123 456", PairingCode.format("123456"))
        assertEquals("short", PairingCode.format("short"))
    }

    @Test
    fun formattingOnlyGroupsRawDigits() {
        // A value that already contains a separator is not grouped again;
        // that used to add a second space while the user was deleting.
        assertEquals("123 456", PairingCode.format("123 456"))
        assertEquals("12345", PairingCode.format("12345"))
    }
}
