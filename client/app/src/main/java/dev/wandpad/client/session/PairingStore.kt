package dev.wandpad.client.session

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import androidx.datastore.core.DataStore
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.stringPreferencesKey
import androidx.datastore.preferences.preferencesDataStore
import dev.wandpad.client.protocol.Capability
import java.security.KeyStore
import java.util.Base64
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import kotlinx.coroutines.flow.first
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

/** What a Pairing remembers besides its secret. */
@Serializable
data class PairingMetadata(
    val pairingId: String,
    /** The name shown by the Host for this Client. */
    val clientName: String,
    /** The Host's display name. */
    val hostName: String,
    val host: String,
    val port: Int,
    val fingerprintHex: String,
    val capabilities: List<Capability>,
    /** Epoch millis of the last successful `auth_ok`, if ever. */
    val lastSeenAt: Long? = null,
    /** Epoch millis of the last time this Host was selected or used. */
    val lastUsedAt: Long? = null,
    /** The user's name for this Host; null keeps the address-based default. */
    val displayName: String? = null,
) {
    val address: HostAddress get() = HostAddress(host, port)
    val fingerprint: Fingerprint?
        get() = Fingerprint.parse(fingerprintHex)

    /** The user name when set, otherwise the address-based default Pairing name. */
    val pairingLabel: String
        get() = displayName?.trim()?.takeIf { it.isNotEmpty() }
            ?: defaultPairingName(host)
}

/** Metadata plus the raw 32-byte secret used for HMAC proofs. */
data class PairingCredentials(
    val metadata: PairingMetadata,
    val secret: ByteArray,
) {
    override fun equals(other: Any?): Boolean =
        other is PairingCredentials &&
            metadata == other.metadata &&
            secret.contentEquals(other.secret)

    override fun hashCode(): Int = 31 * metadata.hashCode() + secret.contentHashCode()
}

/** The tiny storage seam behind Pairing metadata. */
interface PairingMetadataStorage {
    suspend fun get(key: String): String?
    suspend fun put(key: String, value: String)
    suspend fun remove(key: String)
}

/** The tiny storage seam behind the Keystore-backed secret. */
interface SecretStore {
    fun put(handle: String, secret: ByteArray)
    fun get(handle: String): ByteArray?
    fun remove(handle: String)
}

/**
 * Persisted Pairings.
 *
 * Shape is list-capable for saved Hosts (#9): each record lives under
 * `pairing.<id>`, an index lists the ids, and `current` names the one #8
 * auto-connects. The secret is never in this storage; only a handle into the
 * [SecretStore] is implied by the id. Metadata lives in DataStore; the wrapped
 * secret blob stays in SharedPreferences (it is ciphertext, not the key).
 */
class PairingStore(
    private val storage: PairingMetadataStorage,
    private val secrets: SecretStore,
) {
    private val json = Json { ignoreUnknownKeys = true }

    /** Persist a Pairing and make it current. */
    suspend fun save(metadata: PairingMetadata, secret: ByteArray) {
        require(secret.size == SECRET_BYTES) { "a pairing secret is 32 bytes" }
        storage.put(recordKey(metadata.pairingId), json.encodeToString(metadata))
        secrets.put(secretHandle(metadata.pairingId), secret)
        val ids = ids().toMutableList()
        if (metadata.pairingId !in ids) {
            ids.add(metadata.pairingId)
        }
        storage.put(INDEX, ids.joinToString(","))
        storage.put(CURRENT, metadata.pairingId)
    }

    /** The Pairing the Client auto-connects, or null before pairing. */
    suspend fun current(): PairingCredentials? {
        val id = storage.get(CURRENT) ?: return null
        return load(id)
    }

    /** One Pairing by id. */
    suspend fun load(pairingId: String): PairingCredentials? {
        val metadata = metadata(pairingId) ?: return null
        val secret = secrets.get(secretHandle(pairingId)) ?: return null
        if (secret.size != SECRET_BYTES) {
            return null
        }
        return PairingCredentials(metadata, secret)
    }

    /** One Pairing's metadata without reading its secret. */
    suspend fun metadata(pairingId: String): PairingMetadata? {
        val text = storage.get(recordKey(pairingId)) ?: return null
        return try {
            json.decodeFromString<PairingMetadata>(text)
        } catch (_: Exception) {
            null
        }
    }

    /**
     * Every saved Host, most recently used first. Corrupt records are omitted
     * rather than breaking the list; the user can still pair again.
     */
    suspend fun list(): List<PairingMetadata> = ids()
        // Metadata only: listing saved Hosts must not unwrap the Keystore
        // secret, which is read solely for the HMAC proof (ADR-0004).
        .mapNotNull { metadata(it) }
        .sortedWith(
            compareByDescending<PairingMetadata> { it.lastUsedAt ?: 0L }
                .thenBy { it.hostName.lowercase() },
        )

    /** The Pairing id the Client auto-connects, if one is selected. */
    suspend fun currentId(): String? = storage.get(CURRENT)

    /** Record a successful authentication so the Hosts list shows last-seen. */
    suspend fun markSeen(pairingId: String, at: Long = System.currentTimeMillis()) {
        val metadata = metadata(pairingId) ?: return
        val updated = metadata.copy(lastSeenAt = at, lastUsedAt = at)
        storage.put(recordKey(pairingId), json.encodeToString(updated))
    }

    /**
     * Rename a saved Host. A blank name or the current default label resets the
     * custom name, so the label keeps tracking the address until the user names
     * it something else.
     */
    suspend fun rename(pairingId: String, displayName: String?): PairingMetadata? {
        val metadata = metadata(pairingId) ?: return null
        val updated = metadata.copy(
            displayName = customPairingName(displayName ?: "", metadata.host),
        )
        storage.put(recordKey(pairingId), json.encodeToString(updated))
        return updated
    }

    /**
     * Point a saved Host at another endpoint without re-pairing: the id,
     * fingerprint pin and Keystore secret are untouched.
     */
    suspend fun updateEndpoint(pairingId: String, address: HostAddress): PairingMetadata? {
        val metadata = metadata(pairingId) ?: return null
        val updated = metadata.copy(host = address.host, port = address.port)
        storage.put(recordKey(pairingId), json.encodeToString(updated))
        return updated
    }

    /** Select an existing Host for the next auto-connect. */
    suspend fun setCurrent(
        pairingId: String,
        at: Long = System.currentTimeMillis(),
    ): Boolean {
        val metadata = metadata(pairingId) ?: return false
        storage.put(CURRENT, pairingId)
        storage.put(
            recordKey(pairingId),
            json.encodeToString(metadata.copy(lastUsedAt = at)),
        )
        return true
    }

    /** Forget one Pairing, including its Keystore-wrapped secret. */
    suspend fun forget(pairingId: String) {
        storage.remove(recordKey(pairingId))
        secrets.remove(secretHandle(pairingId))
        val remaining = ids().filterNot { it == pairingId }
        storage.put(INDEX, remaining.joinToString(","))
        if (storage.get(CURRENT) == pairingId) {
            val next = remaining.firstOrNull()
            if (next == null) {
                storage.remove(CURRENT)
            } else {
                storage.put(CURRENT, next)
            }
        }
    }

    private suspend fun ids(): List<String> =
        storage.get(INDEX)?.split(',')?.filter { it.isNotBlank() } ?: emptyList()

    companion object {
        const val SECRET_BYTES = 32
        private const val INDEX = "pairing_index"
        private const val CURRENT = "pairing_current"

        fun recordKey(pairingId: String): String = "pairing.$pairingId"
        fun secretHandle(pairingId: String): String = "pairing.$pairingId"
    }
}

private val Context.pairingDataStore: DataStore<Preferences> by
    preferencesDataStore(name = "pairings")

/** DataStore-backed metadata store; secrets go to the Keystore. */
class DataStorePairingStorage(context: Context) : PairingMetadataStorage {
    private val store = context.applicationContext.pairingDataStore

    override suspend fun get(key: String): String? =
        store.data.first()[stringPreferencesKey(key)]

    override suspend fun put(key: String, value: String) {
        store.edit { preferences -> preferences[stringPreferencesKey(key)] = value }
    }

    override suspend fun remove(key: String) {
        store.edit { preferences -> preferences.remove(stringPreferencesKey(key)) }
    }
}

/**
 * AES-256-GCM wrapping of pairing secrets with a non-exportable Android
 * Keystore key.
 *
 * The Keystore key never leaves the secure element/TEE. Only the random IV and
 * ciphertext are written to SharedPreferences; the raw secret is never stored
 * there. A missing or corrupt blob reads as `null` so the Client asks to pair
 * again instead of guessing.
 *
 * Instrumented Keystore verification needs a real device/emulator and is not
 * part of the JVM gate; [PairingStoreTest] uses an in-memory [SecretStore] for
 * the same store logic.
 */
class AndroidKeystoreSecretStore(context: Context) : SecretStore {
    private val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
    private val keyStore: KeyStore = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }

    override fun put(handle: String, secret: ByteArray) {
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.ENCRYPT_MODE, key())
        val iv = cipher.iv
        val ciphertext = cipher.doFinal(secret)
        val blob = ByteArray(iv.size + ciphertext.size)
        iv.copyInto(blob, 0)
        ciphertext.copyInto(blob, iv.size)
        prefs.edit()
            .putString(handle, Base64.getEncoder().encodeToString(blob))
            .apply()
    }

    override fun get(handle: String): ByteArray? = try {
        val blob = prefs.getString(handle, null)?.let { Base64.getDecoder().decode(it) }
            ?: return null
        if (blob.size <= IV_BYTES) {
            return null
        }
        val iv = blob.copyOfRange(0, IV_BYTES)
        val ciphertext = blob.copyOfRange(IV_BYTES, blob.size)
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(TAG_BITS, iv))
        cipher.doFinal(ciphertext)
    } catch (_: Exception) {
        null
    }

    override fun remove(handle: String) {
        prefs.edit().remove(handle).apply()
    }

    private fun key(): SecretKey {
        (keyStore.getKey(KEY_ALIAS, null) as? SecretKey)?.let { return it }
        val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, ANDROID_KEYSTORE)
        generator.init(
            KeyGenParameterSpec.Builder(
                KEY_ALIAS,
                KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
            )
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .setRandomizedEncryptionRequired(true)
                .build(),
        )
        return generator.generateKey()
    }

    private companion object {
        const val PREFS = "pairing_secrets"
        const val ANDROID_KEYSTORE = "AndroidKeyStore"
        const val KEY_ALIAS = "wandpad.pairing.v1"
        const val TRANSFORMATION = "AES/GCM/NoPadding"
        const val IV_BYTES = 12
        const val TAG_BITS = 128
    }
}
