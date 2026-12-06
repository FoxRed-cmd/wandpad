package dev.wandpad.client.media

import dev.wandpad.client.protocol.Capability
import dev.wandpad.client.protocol.MediaAction
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The pure hold-repeat machine behind the Media screen. */
class MediaStateTest {
    @Test
    fun aVolumeTapSendsOneStepImmediatelyAndRepeatsOnlyAfterTheInitialDelay() {
        var update = MediaHoldState().press(MediaControl.VOLUME_UP, now = 1_000)
        assertEquals(listOf(MediaAction.VOLUME_UP), update.actions)

        update = update.state.tick(now = 1_399)
        assertTrue("before 400 ms there is no repeat", update.actions.isEmpty())

        update = update.state.tick(now = 1_400)
        assertEquals(listOf(MediaAction.VOLUME_UP), update.actions)

        update = update.state.tick(now = 1_519)
        assertTrue("the next repeat waits 120 ms", update.actions.isEmpty())

        update = update.state.tick(now = 1_520)
        assertEquals(listOf(MediaAction.VOLUME_UP), update.actions)
    }

    @Test
    fun releasingOrCancellingStopsTheRepeatWithoutSendingAnotherAction() {
        val held = MediaHoldState().press(MediaControl.VOLUME_DOWN, now = 0).state

        val released = held.release()
        assertTrue(released.actions.isEmpty())
        assertNull(released.state.control)
        assertTrue("a released button never ticks again", released.state.tick(10_000).actions.isEmpty())

        val cancelled = held.cancel()
        assertTrue(cancelled.actions.isEmpty())
        assertNull(cancelled.state.control)
    }

    @Test
    fun transportAndMuteAreSingleShotNoMatterHowLongTheyAreHeld() {
        for (control in MediaControl.entries.filterNot { it.repeats }) {
            val pressed = MediaHoldState().press(control, now = 0)
            assertEquals("${control.name} sends once on press", listOf(control.action), pressed.actions)

            val ticked = pressed.state.tick(now = 10_000)
            assertTrue("${control.name} must not repeat", ticked.actions.isEmpty())

            val released = ticked.state.release()
            assertTrue("${control.name} sends nothing on release", released.actions.isEmpty())
        }
    }

    @Test
    fun onlyVolumeStepsRepeat() {
        assertEquals(
            setOf(MediaControl.VOLUME_UP, MediaControl.VOLUME_DOWN),
            MediaControl.entries.filter { it.repeats }.toSet(),
        )
    }

    @Test
    fun allSixControlsMapToTheSixDistinctWireActions() {
        assertEquals(MediaAction.entries.toSet(), MediaControl.entries.map { it.action }.toSet())
        assertEquals(6, MediaControl.entries.size)
    }

    @Test
    fun theRepeatTimingsMatchTheMediaContract() {
        assertEquals(400L, MediaRepeat.INITIAL_DELAY_MS)
        assertEquals(120L, MediaRepeat.INTERVAL_MS)
    }

    @Test
    fun mediaRequiresTheMediaCapabilityAndTheScreenExplainsWhy() {
        val granted = MediaScreenState.from(
            setOf(Capability.MOUSE, Capability.KEYBOARD, Capability.MEDIA),
        )
        assertTrue(granted.available)
        assertTrue(MediaControl.entries.all(granted::enabled))

        val missing = MediaScreenState.from(setOf(Capability.MOUSE, Capability.KEYBOARD))
        assertFalse(missing.available)
        assertFalse(MediaControl.entries.any(missing::enabled))
        assertTrue("the screen must explain the missing Capability", missing.explainsMissingCapability)
    }
}
