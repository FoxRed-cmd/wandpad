package dev.wandpad.client.session

import android.content.Context

/**
 * The one persisted Host address and identity pin M0 needs; saved Hosts are
 * #9. The address and the fingerprint pinned for it are stored per
 * `host:port`, so changing the address does not reuse another Host's pin.
 */
object HostSettings {
    private const val PREFS = "session"
    private const val KEY_HOST_ADDRESS = "host_address"

    fun load(context: Context): HostAddress {
        val text = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
            .getString(KEY_HOST_ADDRESS, null)
        return text?.let(HostAddress::parse) ?: HostAddress.DEFAULT
    }

    fun save(context: Context, address: HostAddress) {
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
            .edit()
            .putString(KEY_HOST_ADDRESS, address.text)
            .apply()
    }

    /** The identity pinned for [address], or null when it is not pinned yet. */
    fun loadFingerprint(context: Context, address: HostAddress): Fingerprint? =
        pinned(context).fingerprint(address)

    /**
     * Pin [fingerprint] for [address] only when it is a first pin or differs
     * from the stored one. Connect passes the field value; an unchanged field
     * therefore never rewrites the pin it is verifying.
     */
    fun saveFingerprintIfChanged(
        context: Context,
        address: HostAddress,
        fingerprint: Fingerprint,
    ): Boolean = pinned(context).pinIfChanged(address, fingerprint)

    private fun pinned(context: Context) = PinnedHosts(SharedPreferencesPinStorage(context))
}
