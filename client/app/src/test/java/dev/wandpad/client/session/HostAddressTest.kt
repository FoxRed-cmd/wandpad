package dev.wandpad.client.session

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** The M0 connect field must never turn text into an unsafe URL. */
class HostAddressTest {
    @Test
    fun theDefaultIsLoopbackForAdbReverse() {
        assertEquals("127.0.0.1", HostAddress.DEFAULT.host)
        assertEquals(17321, HostAddress.DEFAULT.port)
        assertEquals("127.0.0.1:17321", HostAddress.DEFAULT.text)
        assertEquals("wss://127.0.0.1:17321/", HostAddress.DEFAULT.url)
    }

    @Test
    fun aHostNameAndPortParse() {
        val address = HostAddress.parse("desk.local:17321")

        assertEquals(HostAddress("desk.local", 17321), address)
        assertEquals("wss://desk.local:17321/", address?.url)
    }

    @Test
    fun aLanIpv4AddressParses() {
        assertEquals(
            HostAddress("192.168.1.42", 9000),
            HostAddress.parse("192.168.1.42:9000"),
        )
    }

    @Test
    fun surroundingWhitespaceIsIgnored() {
        assertEquals(
            HostAddress("10.0.0.7", 17321),
            HostAddress.parse("  10.0.0.7:17321  "),
        )
    }

    @Test
    fun aMissingPortIsRejected() {
        assertNull(HostAddress.parse("127.0.0.1"))
        assertNull(HostAddress.parse("127.0.0.1:"))
        assertNull(HostAddress.parse(":17321"))
    }

    @Test
    fun anOutOfRangeOrNonNumericPortIsRejected() {
        assertNull(HostAddress.parse("127.0.0.1:0"))
        assertNull(HostAddress.parse("127.0.0.1:65536"))
        assertNull(HostAddress.parse("127.0.0.1:http"))
        assertNull(HostAddress.parse("127.0.0.1:-1"))
    }

    @Test
    fun aMalformedHostIsRejected() {
        assertNull(HostAddress.parse("http://127.0.0.1:17321"))
        assertNull(HostAddress.parse("bad host:17321"))
        assertNull(HostAddress.parse("-bad:17321"))
        assertNull(HostAddress.parse("bad-:17321"))
        assertNull(HostAddress.parse("bad_host:17321"))
    }
}
