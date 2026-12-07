package dev.wandpad.client.pad

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** Persisted Pad calibration and haptics, against an in-memory store. */
class PadSettingsTest {
    private class FakeStorage : PadPreferenceStorage {
        val floats = mutableMapOf<String, Float>()
        val booleans = mutableMapOf<String, Boolean>()

        override fun readFloat(key: String): Float? = floats[key]
        override fun readBoolean(key: String): Boolean? = booleans[key]
        override fun writeFloat(key: String, value: Float) {
            floats[key] = value
        }

        override fun writeBoolean(key: String, value: Boolean) {
            booleans[key] = value
        }
    }

    @Test
    fun anEmptyStoreLoadsTheSafeDefaults() {
        val preferences = PadSettings(FakeStorage()).load()

        assertEquals(1f, preferences.sensitivity, 0.001f)
        assertTrue(preferences.hapticsEnabled)
        assertTrue(preferences.inertiaEnabled)
        assertFalse("scroll inversion must default to the familiar direction", preferences.invertScroll)
    }

    @Test
    fun calibrationHapticsInertiaAndInversionRoundTripThroughTheStore() {
        val storage = FakeStorage()
        val settings = PadSettings(storage)
        val saved = PadPreferences(
            sensitivity = 1.7f,
            hapticsEnabled = false,
            inertiaEnabled = false,
            invertScroll = true,
        )

        settings.save(saved)

        assertEquals(saved, PadSettings(storage).load())
    }

    @Test
    fun sensitivityIsClampedToTheUsableRange() {
        val low = PadPreferences(sensitivity = 0.001f).normalized()
        val high = PadPreferences(sensitivity = 99f).normalized()

        assertEquals(PadPreferences.MIN_SENSITIVITY, low.sensitivity, 0.001f)
        assertEquals(PadPreferences.MAX_SENSITIVITY, high.sensitivity, 0.001f)
    }

    @Test
    fun aCorruptStoredSensitivityIsClampedOnLoad() {
        val storage = FakeStorage()
        storage.floats[PadSettings.KEY_SENSITIVITY] = 100f

        assertEquals(
            PadPreferences.MAX_SENSITIVITY,
            PadSettings(storage).load().sensitivity,
            0.001f,
        )
    }

    @Test
    fun theSensitivityStepIsBoundedAndRounded() {
        val start = PadPreferences(sensitivity = 1f)
        val up = start.withSensitivityDelta(steps = 3)
        assertEquals(1.3f, up.sensitivity, 0.001f)
        assertEquals(PadPreferences.MAX_SENSITIVITY, start.withSensitivityDelta(1000).sensitivity, 0.001f)
        assertEquals(PadPreferences.MIN_SENSITIVITY, start.withSensitivityDelta(-1000).sensitivity, 0.001f)
    }

    @Test
    fun disablingTheTogglesIsPersistedIndependently() {
        val storage = FakeStorage()
        val settings = PadSettings(storage)

        settings.save(settings.load().copy(hapticsEnabled = false))
        settings.save(settings.load().copy(inertiaEnabled = false))
        settings.save(settings.load().copy(invertScroll = true))

        val reloaded = PadSettings(storage).load()
        assertFalse("haptics must stay off after a save", reloaded.hapticsEnabled)
        assertFalse("inertia must stay off after a save", reloaded.inertiaEnabled)
        assertTrue("scroll inversion must stay on after a save", reloaded.invertScroll)
        assertEquals(1f, reloaded.sensitivity, 0.001f)
    }
}
