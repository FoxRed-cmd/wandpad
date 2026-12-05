package dev.wandpad.client.session

import android.content.Context

/** The one persisted Host address M0 needs; saved Hosts are #9. */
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

    /** Pin [fingerprint] for [address]; a deliberate re-pin replaces the old one. */
    fun saveFingerprint(context: Context, address: HostAddress, fingerprint: Fingerprint) {
        pinned(context).pin(address, fingerprint)
    }

    private fun pinned(context: Context) = PinnedHosts(SharedPreferencesPinStorage(context))
}
