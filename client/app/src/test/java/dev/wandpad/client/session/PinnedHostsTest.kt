package dev.wandpad.client.session

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** Pins are stored per Host address and survive a new store instance. */
class PinnedHostsTest {
    private val fingerprint = Fingerprint.parse(
        "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD",
    )!!

    @Test
    fun aPinRoundTripsThroughStorage() {
        val storage = MapPinStorage()
        val hosts = PinnedHosts(storage)
        val address = HostAddress("192.168.1.42", 17321)

        hosts.pin(address, fingerprint)

        assertEquals(fingerprint, PinnedHosts(storage).fingerprint(address))
    }

    @Test
    fun eachAddressKeepsItsOwnIdentity() {
        val hosts = PinnedHosts(MapPinStorage())
        val desk = HostAddress("desk.local", 17321)
        val loopback = HostAddress("127.0.0.1", 17321)
        val other = Fingerprint.parse(fingerprint.hex.reversed())!!

        hosts.pin(desk, fingerprint)
        hosts.pin(loopback, other)

        assertEquals(fingerprint, hosts.fingerprint(desk))
        assertEquals(other, hosts.fingerprint(loopback))
    }

    @Test
    fun thePortIsPartOfTheAddressKey() {
        val hosts = PinnedHosts(MapPinStorage())
        val first = HostAddress("127.0.0.1", 17321)
        val second = HostAddress("127.0.0.1", 18000)

        hosts.pin(first, fingerprint)

        assertEquals(fingerprint, hosts.fingerprint(first))
        assertNull(hosts.fingerprint(second))
    }

    @Test
    fun anUnpinnedAddressHasNoIdentity() {
        assertNull(PinnedHosts(MapPinStorage()).fingerprint(HostAddress.DEFAULT))
    }

    @Test
    fun aCorruptStoredPinIsTreatedAsUnpinned() {
        val storage = MapPinStorage()
        val address = HostAddress.DEFAULT
        storage.put(PinnedHosts.key(address), "not-a-fingerprint")

        assertNull(PinnedHosts(storage).fingerprint(address))
    }

    @Test
    fun forgettingAnIdentityRemovesOnlyThatAddress() {
        val hosts = PinnedHosts(MapPinStorage())
        val desk = HostAddress("desk.local", 17321)
        val loopback = HostAddress.DEFAULT
        hosts.pin(desk, fingerprint)
        hosts.pin(loopback, fingerprint)

        hosts.forget(desk)

        assertNull(hosts.fingerprint(desk))
        assertEquals(fingerprint, hosts.fingerprint(loopback))
    }
}

private class MapPinStorage : PinStorage {
    private val values = mutableMapOf<String, String>()

    override fun get(key: String): String? = values[key]

    override fun put(key: String, value: String) {
        values[key] = value
    }

    override fun remove(key: String) {
        values.remove(key)
    }
}
