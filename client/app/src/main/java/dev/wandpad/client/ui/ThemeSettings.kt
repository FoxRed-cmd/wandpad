package dev.wandpad.client.ui

import android.content.Context
import android.content.SharedPreferences

/** The tiny key/value seam behind [ThemeSettings]; fakeable in JVM tests. */
interface ThemePreferenceStorage {
    fun readString(key: String): String?
    fun writeString(key: String, value: String)
}

/** Persisted light/dark choice; [ThemeMode.SYSTEM] until the user picks. */
class ThemeSettings(private val storage: ThemePreferenceStorage) {
    fun load(): ThemeMode = ThemeMode.parse(storage.readString(KEY_MODE))

    fun save(mode: ThemeMode) {
        storage.writeString(KEY_MODE, mode.name)
    }

    companion object {
        const val PREFS = "theme_settings"
        const val KEY_MODE = "mode"

        fun from(context: Context): ThemeSettings = ThemeSettings(
            SharedPreferencesStorage(
                context.getSharedPreferences(PREFS, Context.MODE_PRIVATE),
            ),
        )
    }
}

private class SharedPreferencesStorage(
    private val preferences: SharedPreferences,
) : ThemePreferenceStorage {
    override fun readString(key: String): String? = preferences.getString(key, null)

    override fun writeString(key: String, value: String) {
        preferences.edit().putString(key, value).apply()
    }
}
