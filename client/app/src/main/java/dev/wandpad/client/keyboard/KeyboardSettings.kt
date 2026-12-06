package dev.wandpad.client.keyboard

import android.content.Context
import android.content.SharedPreferences

/** The tiny key/value seam behind [KeyboardSettings]; fakeable in JVM tests. */
interface KeyboardPreferenceStorage {
    fun readString(key: String): String?
    fun writeString(key: String, value: String)
}

/** Persisted RU/EN keyboard choice; #9 may later store it per Host. */
class KeyboardSettings(private val storage: KeyboardPreferenceStorage) {
    fun loadLocale(): KeyboardLocale {
        val stored = storage.readString(KEY_LOCALE) ?: return KeyboardLocale.EN
        return KeyboardLocale.entries.firstOrNull { it.name == stored } ?: KeyboardLocale.EN
    }

    fun saveLocale(locale: KeyboardLocale) {
        storage.writeString(KEY_LOCALE, locale.name)
    }

    companion object {
        const val PREFS = "keyboard_settings"
        const val KEY_LOCALE = "locale"

        fun from(context: Context): KeyboardSettings = KeyboardSettings(
            SharedPreferencesStorage(
                context.getSharedPreferences(PREFS, Context.MODE_PRIVATE),
            ),
        )
    }
}

private class SharedPreferencesStorage(
    private val preferences: SharedPreferences,
) : KeyboardPreferenceStorage {
    override fun readString(key: String): String? = preferences.getString(key, null)

    override fun writeString(key: String, value: String) {
        preferences.edit().putString(key, value).apply()
    }
}
