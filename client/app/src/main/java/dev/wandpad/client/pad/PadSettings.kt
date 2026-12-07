package dev.wandpad.client.pad

import android.content.Context
import android.content.SharedPreferences
import kotlin.math.roundToInt

/**
 * The Pad preferences the user can change on the Session screen.
 *
 * Sensitivity is a gain multiplier: 1.0 is the calibrated default, lower is
 * slower and higher reaches the far edge sooner. It is stored globally until
 * #9 owns per-Host settings.
 *
 * [invertScroll] flips both axes of the two-finger drag (and the glide that
 * follows) without touching the pinch, so a user who expects the opposite
 * sense of "follow the finger" can have it while zoom stays natural.
 */
data class PadPreferences(
    val sensitivity: Float = DEFAULT_SENSITIVITY,
    val hapticsEnabled: Boolean = true,
    val inertiaEnabled: Boolean = true,
    val invertScroll: Boolean = false,
) {
    /** Clamp a stored or edited value into the usable range. */
    fun normalized(): PadPreferences = copy(
        sensitivity = sensitivity.coerceIn(MIN_SENSITIVITY, MAX_SENSITIVITY),
    )

    /** Move the slider by whole [STEP]s, rounded to one decimal. */
    fun withSensitivityDelta(steps: Int): PadPreferences {
        val tenths = (sensitivity * 10f).roundToInt() + steps * (STEP * 10f).roundToInt()
        return copy(
            sensitivity = (tenths / 10f).coerceIn(MIN_SENSITIVITY, MAX_SENSITIVITY),
        )
    }

    companion object {
        const val DEFAULT_SENSITIVITY = 1f
        const val MIN_SENSITIVITY = 0.4f
        const val MAX_SENSITIVITY = 2.5f
        const val STEP = 0.1f
    }
}

/** The tiny key/value seam behind [PadSettings]; fakeable in JVM tests. */
interface PadPreferenceStorage {
    fun readFloat(key: String): Float?
    fun readBoolean(key: String): Boolean?
    fun writeFloat(key: String, value: Float)
    fun writeBoolean(key: String, value: Boolean)
}

/** Persisted Pad calibration, haptics, inertia and scroll direction. */
class PadSettings(private val storage: PadPreferenceStorage) {
    fun load(): PadPreferences {
        val stored = PadPreferences(
            sensitivity = storage.readFloat(KEY_SENSITIVITY) ?: PadPreferences.DEFAULT_SENSITIVITY,
            hapticsEnabled = storage.readBoolean(KEY_HAPTICS) ?: true,
            inertiaEnabled = storage.readBoolean(KEY_INERTIA) ?: true,
            invertScroll = storage.readBoolean(KEY_INVERT_SCROLL) ?: false,
        )
        return stored.normalized()
    }

    fun save(preferences: PadPreferences) {
        val normalized = preferences.normalized()
        storage.writeFloat(KEY_SENSITIVITY, normalized.sensitivity)
        storage.writeBoolean(KEY_HAPTICS, normalized.hapticsEnabled)
        storage.writeBoolean(KEY_INERTIA, normalized.inertiaEnabled)
        storage.writeBoolean(KEY_INVERT_SCROLL, normalized.invertScroll)
    }

    companion object {
        const val PREFS = "pad_settings"
        const val KEY_SENSITIVITY = "sensitivity"
        const val KEY_HAPTICS = "haptics"
        const val KEY_INERTIA = "inertia"
        const val KEY_INVERT_SCROLL = "invert_scroll"

        /** The Android implementation; #9 will move this to per-Host storage. */
        fun from(context: Context): PadSettings = PadSettings(
            SharedPreferencesStorage(
                context.getSharedPreferences(PREFS, Context.MODE_PRIVATE),
            ),
        )
    }
}

private class SharedPreferencesStorage(
    private val preferences: SharedPreferences,
) : PadPreferenceStorage {
    override fun readFloat(key: String): Float? =
        if (preferences.contains(key)) preferences.getFloat(key, 0f) else null

    override fun readBoolean(key: String): Boolean? =
        if (preferences.contains(key)) preferences.getBoolean(key, false) else null

    override fun writeFloat(key: String, value: Float) {
        preferences.edit().putFloat(key, value).apply()
    }

    override fun writeBoolean(key: String, value: Boolean) {
        preferences.edit().putBoolean(key, value).apply()
    }
}
