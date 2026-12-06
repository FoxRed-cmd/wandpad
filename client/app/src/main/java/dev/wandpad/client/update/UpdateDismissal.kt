package dev.wandpad.client.update

import android.content.Context
import android.content.SharedPreferences

/** The tiny key/value seam behind [UpdateDismissal]; fakeable in JVM tests. */
interface UpdateDismissalStorage {
    fun readVersion(): String?
    fun writeVersion(version: String)
}

/**
 * Remembers the release version whose banner the user closed. Dismissing a
 * version never hides a newer one.
 */
class UpdateDismissal(private val storage: UpdateDismissalStorage) {
    fun dismissedVersion(): String? = storage.readVersion()

    fun dismiss(version: String) {
        storage.writeVersion(version)
    }

    companion object {
        const val PREFS = "update_check"
        const val KEY_DISMISSED_VERSION = "dismissed_version"

        fun from(context: Context): UpdateDismissal = UpdateDismissal(
            SharedPreferencesStorage(
                context.getSharedPreferences(PREFS, Context.MODE_PRIVATE),
            ),
        )
    }
}

private class SharedPreferencesStorage(
    private val preferences: SharedPreferences,
) : UpdateDismissalStorage {
    override fun readVersion(): String? =
        preferences.getString(UpdateDismissal.KEY_DISMISSED_VERSION, null)

    override fun writeVersion(version: String) {
        preferences.edit().putString(UpdateDismissal.KEY_DISMISSED_VERSION, version).apply()
    }
}
