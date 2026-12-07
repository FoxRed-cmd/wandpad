package dev.wandpad.client.ui

import android.content.Context

/** Persisted light/dark choice; [ThemeMode.SYSTEM] until the user picks. */
class ThemeSettings(context: Context) {
    private val preferences =
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

    fun load(): ThemeMode = ThemeMode.parse(preferences.getString(KEY_MODE, null))

    fun save(mode: ThemeMode) {
        preferences.edit().putString(KEY_MODE, mode.name).apply()
    }

    companion object {
        const val PREFS = "theme_settings"
        const val KEY_MODE = "mode"
    }
}
