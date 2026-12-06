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
    fun aVolumePressSendsOneStepImmediatelyAndRepeatsOnlyAfterTheInitialDelay() {
        var update = MediaHoldState().press(MediaControl.VOLUME_UP, now = 1_000)
        assertEquals(listOf(MediaAction.VOLUME_UP), update.actions)

        update = update.state.tick(MediaControl.VOLUME_UP, now = 1_399)
        assertTrue("before 400 ms there is no repeat", update.actions.isEmpty())

        update = update.state.tick(MediaControl.VOLUME_UP, now = 1_400)
        assertEquals(listOf(MediaAction.VOLUME_UP), update.actions)

        update = update.state.tick(MediaControl.VOLUME_UP, now = 1_519)
        assertTrue("the next repeat waits 120 ms", update.actions.isEmpty())

        update = update.state.tick(MediaControl.VOLUME_UP, now = 1_520)
        assertEquals(listOf(MediaAction.VOLUME_UP), update.actions)
    }

    @Test
    fun releasingOrCancellingAVolumeHoldStopsWithoutSendingAnotherAction() {
        val held = MediaHoldState().press(MediaControl.VOLUME_DOWN, now = 0).state

        val released = held.release(MediaControl.VOLUME_DOWN, completed = true)
        assertTrue(released.actions.isEmpty())
        assertNull(released.state.control)
        assertTrue(
            "a released button never ticks again",
            released.state.tick(MediaControl.VOLUME_DOWN, 10_000).actions.isEmpty(),
        )

        val cancelled = held.release(MediaControl.VOLUME_DOWN, completed = false)
        assertTrue(cancelled.actions.isEmpty())
        assertNull(cancelled.state.control)
    }

    @Test
    fun singleShotControlsSendExactlyOneActionWhenTheTapCompletes() {
        for (control in MediaControl.entries.filterNot { it.repeats }) {
            val pressed = MediaHoldState().press(control, now = 0)
            assertTrue("${control.name} waits for the release", pressed.actions.isEmpty())

            val ticked = pressed.state.tick(control, now = 10_000)
            assertTrue("${control.name} must not repeat", ticked.actions.isEmpty())

            val released = ticked.state.release(control, completed = true)
            assertEquals(
                "${control.name} sends once when the tap completes",
                listOf(control.action),
                released.actions,
            )
        }
    }

    @Test
    fun aCancelledSingleShotPressSendsNothing() {
        for (control in MediaControl.entries.filterNot { it.repeats }) {
            val pressed = MediaHoldState().press(control, now = 0)

            val cancelled = pressed.state.release(control, completed = false)

            assertTrue("${control.name} sends nothing on cancel", cancelled.actions.isEmpty())
            assertNull(cancelled.state.control)
        }
    }

    @Test
    fun aSecondFingerReplacesTheHeldControlSoOnlyOneRepeatStreamRuns() {
        var update = MediaHoldState().press(MediaControl.VOLUME_UP, now = 1_000)
        update = update.state.tick(MediaControl.VOLUME_UP, now = 1_400)
        assertEquals(listOf(MediaAction.VOLUME_UP), update.actions)

        // The second finger lands on Volume − while Volume + is still held.
        update = update.state.press(MediaControl.VOLUME_DOWN, now = 1_500)
        assertEquals(listOf(MediaAction.VOLUME_DOWN), update.actions)

        // The replaced Volume + finger cannot tick or clear Volume −.
        assertTrue(update.state.tick(MediaControl.VOLUME_UP, now = 2_000).actions.isEmpty())
        val staleRelease = update.state.release(MediaControl.VOLUME_UP, completed = true)
        assertTrue(staleRelease.actions.isEmpty())
        assertEquals(MediaControl.VOLUME_DOWN, staleRelease.state.control)

        // Volume − keeps its own schedule and then releases cleanly.
        var down = staleRelease.state.tick(MediaControl.VOLUME_DOWN, now = 1_899)
        assertTrue("the replacement restarted its own delay", down.actions.isEmpty())
        down = down.state.tick(MediaControl.VOLUME_DOWN, now = 1_900)
        assertEquals(listOf(MediaAction.VOLUME_DOWN), down.actions)

        val released = down.state.release(MediaControl.VOLUME_DOWN, completed = true)
        assertTrue(released.actions.isEmpty())
        assertNull(released.state.control)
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
    fun theMediaScreenIsEnabledOnlyWhenTheSessionGrantsMedia() {
        val granted = MediaScreenState.from(
            setOf(Capability.MOUSE, Capability.KEYBOARD, Capability.MEDIA),
        )
        assertTrue(granted.available)

        val missing = MediaScreenState.from(setOf(Capability.MOUSE, Capability.KEYBOARD))
        assertFalse(missing.available)
    }
}
