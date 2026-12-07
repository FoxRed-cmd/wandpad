package dev.wandpad.client.ui

import org.junit.Assert.assertEquals
import org.junit.Test

class ThemeSettingsTest {
    private class FakeStorage(
        var value: String? = null,
    ) : ThemePreferenceStorage {
        override fun readString(key: String): String? = value

        override fun writeString(key: String, value: String) {
            this.value = value
        }
    }

    @Test
    fun anUnsetPreferenceFallsBackToSystem() {
        assertEquals(ThemeMode.SYSTEM, ThemeSettings(FakeStorage()).load())
    }

    @Test
    fun anExplicitChoiceRoundTrips() {
        val storage = FakeStorage()
        val settings = ThemeSettings(storage)

        settings.save(ThemeMode.DARK)

        assertEquals("DARK", storage.value)
        assertEquals(ThemeMode.DARK, settings.load())
    }

    @Test
    fun aGarbageValueStillLoadsTheDefault() {
        assertEquals(ThemeMode.SYSTEM, ThemeSettings(FakeStorage("PURPLE")).load())
    }
}
