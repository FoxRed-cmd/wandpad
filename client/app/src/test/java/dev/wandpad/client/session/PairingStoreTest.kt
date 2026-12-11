package dev.wandpad.client.session

import dev.wandpad.client.protocol.Capability
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PairingStoreTest {
    private val fingerprint = "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD"

    private fun metadata(id: String = "pair-1"): PairingMetadata = PairingMetadata(
        pairingId = id,
        clientName = "Pixel 9",
        hostName = "Desk",
        host = "192.168.1.42",
        port = 17321,
        fingerprintHex = fingerprint,
        capabilities = listOf(Capability.MOUSE, Capability.KEYBOARD, Capability.MEDIA),
    )

    @Test
    fun aSavedPairingRoundTripsWithItsSecret() = runBlocking {
        val storage = MapMetadataStorage()
        val secrets = MapSecretStore()
        val store = PairingStore(storage, secrets)
        val secret = ByteArray(PairingStore.SECRET_BYTES) { it.toByte() }

        store.save(metadata(), secret)

        val loaded = store.current()
        assertEquals(metadata(), loaded?.metadata)
        assertArrayEquals(secret, loaded?.secret)
        assertEquals(HostAddress("192.168.1.42", 17321), loaded?.metadata?.address)
        assertEquals(fingerprint, loaded?.metadata?.fingerprint?.hex)
    }

    @Test
    fun theSecretIsNeverInTheMetadataStorage() = runBlocking {
        val storage = MapMetadataStorage()
        val store = PairingStore(storage, MapSecretStore())
        val secret = ByteArray(PairingStore.SECRET_BYTES) { 0x5a }

        store.save(metadata(), secret)

        val allMetadata = storage.values.values.joinToString("\n")
        assertFalse(allMetadata.contains("5a5a5a5a"))
        assertTrue(
            "metadata mentions the pairing id",
            allMetadata.contains("pair-1"),
        )
    }

    @Test
    fun aPinIsVisibleOnlyAfterASuccessfulSave() = runBlocking {
        val store = PairingStore(MapMetadataStorage(), MapSecretStore())

        assertNull("nothing is pinned before pair_result ok", store.current())
        store.save(metadata(), ByteArray(PairingStore.SECRET_BYTES))
        assertEquals("pair-1", store.current()?.metadata?.pairingId)
    }

    @Test
    fun theStorageShapeAllowsSeveralSavedPairings() = runBlocking {
        val store = PairingStore(MapMetadataStorage(), MapSecretStore())

        store.save(metadata("one"), ByteArray(PairingStore.SECRET_BYTES))
        store.save(metadata("two"), ByteArray(PairingStore.SECRET_BYTES))

        assertEquals("two", store.current()?.metadata?.pairingId)
        assertEquals("one", store.load("one")?.metadata?.pairingId)
        assertEquals("two", store.load("two")?.metadata?.pairingId)
    }

    @Test
    fun forgettingRemovesMetadataSecretAndTheCurrentPointer() = runBlocking {
        val storage = MapMetadataStorage()
        val secrets = MapSecretStore()
        val store = PairingStore(storage, secrets)
        store.save(metadata("one"), ByteArray(PairingStore.SECRET_BYTES))

        store.forget("one")

        assertNull(store.current())
        assertNull(store.load("one"))
        assertFalse(secrets.values.containsKey(PairingStore.secretHandle("one")))
        assertFalse(storage.values.containsKey(PairingStore.recordKey("one")))
    }

    @Test
    fun corruptMetadataOrAWrongLengthSecretReadsAsUnpaired() = runBlocking {
        val storage = MapMetadataStorage()
        val secrets = MapSecretStore()
        val store = PairingStore(storage, secrets)
        storage.put(PairingStore.recordKey("bad"), "{not json")
        storage.put(PairingStore.recordKey("short"), JsonMetadata(metadata("short")))
        storage.put("pairing_current", "short")
        secrets.put(PairingStore.secretHandle("short"), ByteArray(4))

        assertNull(store.load("bad"))
        assertNull(store.current())
    }

    @Test
    fun aSecretOfTheWrongSizeIsNotSaved() = runBlocking {
        val store = PairingStore(MapMetadataStorage(), MapSecretStore())

        val failure = runCatching { store.save(metadata(), ByteArray(16)) }

        assertTrue(failure.isFailure)
        assertNull(store.current())
    }

    @Test
    fun listingSavedHostsDoesNotReadTheKeystoreSecret() = runBlocking {
        val secrets = MapSecretStore()
        val store = PairingStore(MapMetadataStorage(), secrets)
        store.save(metadata("one"), ByteArray(PairingStore.SECRET_BYTES))
        store.save(metadata("two"), ByteArray(PairingStore.SECRET_BYTES))
        secrets.reads = 0

        assertEquals(2, store.list().size)

        assertEquals(
            "list() must use metadata() only; the secret is read for HMAC auth",
            0,
            secrets.reads,
        )
    }

    @Test
    fun savedHostsListShowsEveryPairingMostRecentlyUsedFirst() = runBlocking {
        val store = PairingStore(MapMetadataStorage(), MapSecretStore())
        store.save(metadata("one"), ByteArray(PairingStore.SECRET_BYTES))
        store.save(metadata("two"), ByteArray(PairingStore.SECRET_BYTES))
        store.save(metadata("three"), ByteArray(PairingStore.SECRET_BYTES))

        store.setCurrent("one", at = 3_000L)

        assertEquals(
            listOf("one", "two", "three"),
            store.list().map { it.pairingId },
        )
    }

    @Test
    fun aSuccessfulSessionRecordsLastSeenWithoutTouchingTheSecret() = runBlocking {
        val secrets = MapSecretStore()
        val store = PairingStore(MapMetadataStorage(), secrets)
        store.save(metadata("one"), ByteArray(PairingStore.SECRET_BYTES))

        store.markSeen("one", at = 42_000L)

        val metadata = store.list().single()
        assertEquals(42_000L, metadata.lastSeenAt)
        assertEquals(42_000L, metadata.lastUsedAt)
        assertArrayEquals(ByteArray(PairingStore.SECRET_BYTES), store.load("one")?.secret)
    }

    @Test
    fun switchingHostChangesTheAutoConnectTargetAndForgetSelectsAnother() = runBlocking {
        val store = PairingStore(MapMetadataStorage(), MapSecretStore())
        store.save(metadata("one"), ByteArray(PairingStore.SECRET_BYTES))
        store.save(metadata("two"), ByteArray(PairingStore.SECRET_BYTES))

        assertTrue(store.setCurrent("one"))
        assertEquals("one", store.currentId())

        store.forget("one")

        assertEquals("two", store.currentId())
        assertEquals(listOf("two"), store.list().map { it.pairingId })
    }

    @Test
    fun renamingKeepsTheSecretAndShowsTheNameInTheList() = runBlocking {
        val store = PairingStore(MapMetadataStorage(), MapSecretStore())
        val secret = ByteArray(PairingStore.SECRET_BYTES) { it.toByte() }
        store.save(metadata(), secret)

        val updated = store.rename("pair-1", "  Studio  ")

        assertEquals("Studio", updated?.displayName)
        assertEquals("Studio", store.list().single().pairingLabel)
        assertEquals("pair-1", store.currentId())
        assertArrayEquals(secret, store.load("pair-1")?.secret)
    }

    @Test
    fun savingTheDefaultNameLeavesItTrackingTheAddress() = runBlocking {
        val store = PairingStore(MapMetadataStorage(), MapSecretStore())
        store.save(metadata(), ByteArray(PairingStore.SECRET_BYTES))

        val updated = store.rename("pair-1", "wandpad 42")

        assertNull(updated?.displayName)
        assertEquals("wandpad 42", store.list().single().pairingLabel)

        store.updateEndpoint("pair-1", HostAddress("192.168.1.99", 17321))

        assertEquals(
            "an untouched default must follow the address instead of pinning it",
            "wandpad 99",
            store.list().single().pairingLabel,
        )
    }

    @Test
    fun aBlankRenameResetsToTheDefaultName() = runBlocking {
        val store = PairingStore(MapMetadataStorage(), MapSecretStore())
        store.save(metadata().copy(displayName = "Studio"), ByteArray(PairingStore.SECRET_BYTES))

        store.rename("pair-1", "   ")

        assertNull(store.list().single().displayName)
        assertEquals("wandpad 42", store.list().single().pairingLabel)
    }

    @Test
    fun renamingAMissingPairingChangesNothing() = runBlocking {
        val store = PairingStore(MapMetadataStorage(), MapSecretStore())

        assertNull(store.rename("missing", "Studio"))
        assertTrue(store.list().isEmpty())
    }

    @Test
    fun anEndpointUpdateKeepsIdentityPinSecretAndCurrentSelection() = runBlocking {
        val store = PairingStore(MapMetadataStorage(), MapSecretStore())
        val secret = ByteArray(PairingStore.SECRET_BYTES) { it.toByte() }
        store.save(metadata(), secret)

        val updated = store.updateEndpoint("pair-1", HostAddress("10.0.0.9", 18000))

        assertEquals("pair-1", updated?.pairingId)
        assertEquals(fingerprint, updated?.fingerprintHex)
        assertEquals("10.0.0.9", updated?.host)
        assertEquals(18000, updated?.port)
        assertEquals("pair-1", store.currentId())
        assertEquals(
            HostAddress("10.0.0.9", 18000),
            store.current()?.metadata?.address,
        )
        assertEquals(
            HostAddress("10.0.0.9", 18000),
            store.list().single().address,
        )
        assertArrayEquals(secret, store.load("pair-1")?.secret)
    }

    @Test
    fun updatingANonCurrentEndpointLeavesTheCurrentTargetAlone() = runBlocking {
        val store = PairingStore(MapMetadataStorage(), MapSecretStore())
        store.save(metadata("one"), ByteArray(PairingStore.SECRET_BYTES))
        store.save(metadata("two"), ByteArray(PairingStore.SECRET_BYTES))
        store.setCurrent("two")

        store.updateEndpoint("one", HostAddress("10.0.0.9", 18000))

        assertEquals("two", store.currentId())
        assertEquals(
            HostAddress("10.0.0.9", 18000),
            store.load("one")?.metadata?.address,
        )
    }

    @Test
    fun updatingAMissingEndpointChangesNothing() = runBlocking {
        val store = PairingStore(MapMetadataStorage(), MapSecretStore())

        assertNull(store.updateEndpoint("missing", HostAddress("10.0.0.9", 18000)))
        assertTrue(store.list().isEmpty())
    }
}

private class MapMetadataStorage : PairingMetadataStorage {
    val values = mutableMapOf<String, String>()

    override suspend fun get(key: String): String? = values[key]

    override suspend fun put(key: String, value: String) {
        values[key] = value
    }

    override suspend fun remove(key: String) {
        values.remove(key)
    }
}

private class MapSecretStore : SecretStore {
    val values = mutableMapOf<String, ByteArray>()
    var reads = 0

    override fun put(handle: String, secret: ByteArray) {
        values[handle] = secret.copyOf()
    }

    override fun get(handle: String): ByteArray? {
        reads += 1
        return values[handle]?.copyOf()
    }

    override fun remove(handle: String) {
        values.remove(handle)
    }
}

private object JsonMetadata {
    /** Serialise through the production shape without exposing its Json instance. */
    operator fun invoke(metadata: PairingMetadata): String =
        kotlinx.serialization.json.Json.encodeToString(
            PairingMetadata.serializer(),
            metadata,
        )
}
