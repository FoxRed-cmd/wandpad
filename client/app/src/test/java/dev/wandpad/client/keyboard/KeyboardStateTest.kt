package dev.wandpad.client.keyboard

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** The pure keyboard state machine: sticky modifiers, holds, repeat and release-all. */
class KeyboardStateTest {
    private val c = KeyboardKey(code = KeyCode(46), label = "c")

    private fun events(vararg updates: KeyboardUpdate): List<KeyTransition> =
        updates.flatMap { it.events }

    @Test
    fun aStickyModifierIsSentOnlyAroundTheNextKey() {
        val armed = KeyboardState().toggleModifier(KeyModifier.CTRL)
        assertTrue(KeyModifier.CTRL in armed.state.armed)
        assertTrue("arming alone sends nothing", armed.events.isEmpty())

        val down = armed.state.press(c)
        val up = down.state.release(c.code)

        assertEquals(
            listOf(
                KeyTransition(KeyModifier.CTRL.code, down = true),
                KeyTransition(c.code, down = true),
                KeyTransition(c.code, down = false),
                KeyTransition(KeyModifier.CTRL.code, down = false),
            ),
            events(down, up),
        )
        assertTrue(up.state.armed.isEmpty())
        assertTrue(up.state.held.isEmpty())
    }

    @Test
    fun tappingTheSameModifierAgainDisarmsItWithoutWireEvents() {
        val armed = KeyboardState().toggleModifier(KeyModifier.SHIFT)
        val disarmed = armed.state.toggleModifier(KeyModifier.SHIFT)

        assertTrue(disarmed.state.armed.isEmpty())
        assertTrue(disarmed.events.isEmpty())
    }

    @Test
    fun severalArmedModifiersAreReleasedInReverseOrder() {
        val state = KeyboardState()
            .toggleModifier(KeyModifier.CTRL).state
            .toggleModifier(KeyModifier.SHIFT).state

        val down = state.press(c)
        val up = down.state.release(c.code)

        assertEquals(
            listOf(29, 42, 46, 46, 42, 29),
            events(down, up).map { it.code.value },
        )
        assertEquals(
            listOf(true, true, true, false, false, false),
            events(down, up).map { it.down },
        )
    }

    @Test
    fun aLockedModifierStaysDownAcrossSeveralKeys() {
        val locked = KeyboardState().lockModifier(KeyModifier.SHIFT)
        assertEquals(
            listOf(KeyTransition(KeyModifier.SHIFT.code, down = true)),
            locked.events,
        )
        assertTrue(locked.state.isDown(KeyModifier.SHIFT))

        val first = locked.state.press(KeyboardKey(KeyCode(30), "a"))
        val firstUp = first.state.release(KeyCode(30))
        val second = firstUp.state.press(KeyboardKey(KeyCode(48), "b"))
        val secondUp = second.state.release(KeyCode(48))

        assertEquals(
            "the locked Shift is not repeated or released around each key",
            listOf(30, 30, 48, 48),
            events(first, firstUp, second, secondUp).map { it.code.value },
        )
        assertTrue(secondUp.state.isDown(KeyModifier.SHIFT))

        val unlocked = secondUp.state.toggleModifier(KeyModifier.SHIFT)
        assertEquals(
            listOf(KeyTransition(KeyModifier.SHIFT.code, down = false)),
            unlocked.events,
        )
        assertFalse(unlocked.state.isDown(KeyModifier.SHIFT))
    }

    @Test
    fun holdingARepeatableKeySendsPulsesAndNeverLeavesItDown() {
        val arrow = KeyboardKey(KeyCode(106), "→", repeatable = true)
        val down = KeyboardState().tap(arrow)
        val repeat1 = down.state.pulse(arrow.code)
        val repeat2 = repeat1.state.pulse(arrow.code)

        assertEquals(
            "each press is a complete down/up pulse, so X11 cannot auto-repeat",
            listOf(
                KeyTransition(KeyCode(106), true),
                KeyTransition(KeyCode(106), false),
                KeyTransition(KeyCode(106), true),
                KeyTransition(KeyCode(106), false),
                KeyTransition(KeyCode(106), true),
                KeyTransition(KeyCode(106), false),
            ),
            events(down, repeat1, repeat2),
        )
        assertTrue(down.state.held.isEmpty())
        assertTrue("nothing to release after a pulse", down.state.release(arrow.code).events.isEmpty())
    }

    @Test
    fun releaseAllLiftsEveryHeldKeyAndModifierOnce() {
        val shifted = KeyboardState().toggleModifier(KeyModifier.SHIFT).state
        val withA = shifted.press(KeyboardKey(KeyCode(30), "a"))
        val locked = withA.state.lockModifier(KeyModifier.CTRL)
        val withB = locked.state.press(KeyboardKey(KeyCode(48), "b"))

        val released = withB.state.releaseAll()

        assertEquals(
            "newest key first, then every held modifier",
            listOf(48, 30, 29, 42),
            released.events.map { it.code.value },
        )
        assertTrue(released.events.all { !it.down })
        assertTrue(released.state.held.isEmpty())
        assertTrue(released.state.armed.isEmpty())
        assertTrue(released.state.locked.isEmpty())
        assertTrue(released.state.modifierUsers.isEmpty())
        assertTrue(released.state.releaseAll().events.isEmpty())
    }

    @Test
    fun leavingTheKeyboardLiftsHeldKeysButKeepsLockedModifiersForTheNextScreen() {
        val locked = KeyboardState().lockModifier(KeyModifier.SHIFT).state
        val holding = locked.press(KeyboardKey(KeyCode(30), "a")).state

        val released = holding.releaseTemporary()

        assertEquals(
            listOf(KeyTransition(KeyCode(30), down = false)),
            released.events,
        )
        assertTrue(released.state.held.isEmpty())
        assertEquals(
            "a locked Shift survives the Keyboard → Pad/Media switch so both screens can show its bar",
            setOf(KeyModifier.SHIFT),
            released.state.locked,
        )
        assertTrue(released.state.isDown(KeyModifier.SHIFT))
    }

    @Test
    fun tappingALockedModifierOnThePadReleasesIt() {
        val locked = KeyboardState().lockModifier(KeyModifier.SHIFT).state
        val released = locked.releaseTemporary()

        assertTrue(released.state.isDown(KeyModifier.SHIFT))
        val tapped = released.state.toggleModifier(KeyModifier.SHIFT)
        assertEquals(
            listOf(KeyTransition(KeyModifier.SHIFT.code, down = false)),
            tapped.events,
        )
        assertTrue(tapped.state.locked.isEmpty())
        assertFalse(tapped.state.isDown(KeyModifier.SHIFT))
    }

    @Test
    fun pressingAnAlreadyHeldKeyAgainIsIgnored() {
        val first = KeyboardState().press(c)
        val duplicate = first.state.press(c)

        assertTrue(duplicate.events.isEmpty())
        assertEquals(1, duplicate.state.held.size)
    }

    @Test
    fun theRepeatTimingsMatchTheKeyboardContract() {
        assertEquals(400L, KeyboardRepeat.INITIAL_DELAY_MS)
        assertEquals(50L, KeyboardRepeat.INTERVAL_MS)
    }
}
