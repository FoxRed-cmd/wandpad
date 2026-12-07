package dev.wandpad.client.ui

/**
 * The Client's palette choice.
 *
 * [SYSTEM] is the first-launch default, so the app matches the phone until
 * the user picks a side with the theme button. From then on the explicit
 * choice wins over the system setting.
 */
enum class ThemeMode {
    SYSTEM,
    LIGHT,
    DARK;

    /** Resolve the palette against the current system setting. */
    fun isDark(systemDark: Boolean): Boolean = when (this) {
        SYSTEM -> systemDark
        LIGHT -> false
        DARK -> true
    }

    companion object {
        /** Parse a stored value, falling back to [SYSTEM]. */
        fun parse(value: String?): ThemeMode =
            entries.firstOrNull { it.name == value } ?: SYSTEM
    }
}
