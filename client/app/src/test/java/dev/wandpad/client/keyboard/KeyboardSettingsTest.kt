package dev.wandpad.client.keyboard

import org.junit.Assert.assertEquals
import org.junit.Test

/** The RU/EN choice persists locally, independent of Android. */
class KeyboardSettingsTest {
    private class FakeStorage : KeyboardPreferenceStorage {
        val values = mutableMapOf<String, String>()

        override fun readString(key: String): String? = values[key]

        override fun writeString(key: String, value: String) {
            values[key] = value
        }
    }

    @Test
    fun anEmptyStoreDefaultsToEnglish() {
        assertEquals(KeyboardLocale.EN, KeyboardSettings(FakeStorage()).loadLocale())
    }

    @Test
    fun theChosenLayoutRoundTrips() {
        val storage = FakeStorage()
        KeyboardSettings(storage).saveLocale(KeyboardLocale.RU)

        assertEquals(KeyboardLocale.RU, KeyboardSettings(storage).loadLocale())
    }

    @Test
    fun aCorruptStoredLocaleFallsBackToEnglish() {
        val storage = FakeStorage()
        storage.values[KeyboardSettings.KEY_LOCALE] = "Klingon"

        assertEquals(KeyboardLocale.EN, KeyboardSettings(storage).loadLocale())
    }
}
