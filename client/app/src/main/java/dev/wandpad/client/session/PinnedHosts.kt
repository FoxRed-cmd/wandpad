package dev.wandpad.client.session

import android.content.Context

/** The tiny storage seam behind the pinned identities; SharedPreferences now. */
interface PinStorage {
    fun get(key: String): String?
    fun put(key: String, value: String)
    fun remove(key: String)
}

/** Pins one Host identity per `host:port`. Saved Hosts are #9; the map is ready. */
class PinnedHosts(private val storage: PinStorage) {
    /** The identity saved for [address], or null when it is not pinned yet. */
    fun fingerprint(address: HostAddress): Fingerprint? =
        storage.get(key(address))?.let(Fingerprint::parse)

    /** Save (or deliberately replace) the identity pinned for [address]. */
    fun pin(address: HostAddress, fingerprint: Fingerprint) {
        storage.put(key(address), fingerprint.hex)
    }

    /** Remove the pin, for example after the Host identity was rotated on purpose. */
    fun forget(address: HostAddress) {
        storage.remove(key(address))
    }

    companion object {
        private const val PREFIX = "pin:"

        fun key(address: HostAddress): String = PREFIX + address.text
    }
}

/** SharedPreferences-backed pin storage. */
class SharedPreferencesPinStorage(context: Context) : PinStorage {
    private val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

    override fun get(key: String): String? = prefs.getString(key, null)

    override fun put(key: String, value: String) {
        prefs.edit().putString(key, value).apply()
    }

    override fun remove(key: String) {
        prefs.edit().remove(key).apply()
    }

    private companion object {
        const val PREFS = "host_pins"
    }
}
