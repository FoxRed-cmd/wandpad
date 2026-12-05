package dev.wandpad.client.session

import android.content.Context

/** The tiny storage seam behind the pinned identities; SharedPreferences now. */
interface PinStorage {
    fun get(key: String): String?
    fun put(key: String, value: String)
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

    /**
     * Save [fingerprint] only when it differs from the stored pin.
     *
     * Connect uses this so re-submitting the prefilled fingerprint verifies
     * the stored identity instead of silently rewriting it. Returns true when
     * the pin was stored.
     */
    fun pinIfChanged(address: HostAddress, fingerprint: Fingerprint): Boolean {
        if (this.fingerprint(address) == fingerprint) {
            return false
        }
        pin(address, fingerprint)
        return true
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

    private companion object {
        const val PREFS = "host_pins"
    }
}
