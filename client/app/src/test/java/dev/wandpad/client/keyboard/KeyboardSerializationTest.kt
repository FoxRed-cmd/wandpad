package dev.wandpad.client.keyboard

import dev.wandpad.client.protocol.Key
import dev.wandpad.client.protocol.Protocol
import org.junit.Assert.assertEquals
import org.junit.Test

/** Key transitions become ordinary `key` Commands with explicit down/up. */
class KeyboardSerializationTest {
    @Test
    fun aTransitionEncodesAsTheSharedKeyCommand() {
        val frame = Protocol.encode(Key(KeyTransition(KeyCode(29), down = true).code.value, true))

        assertEquals("""{"t":"key","code":29,"down":true}""", frame)
    }

    @Test
    fun modifiersAreOrdinaryKeyEventsNotAHiddenBitmask() {
        val chord = listOf(
            KeyTransition(KeyModifier.CTRL.code, down = true),
            KeyTransition(KeyCode(46), down = true),
            KeyTransition(KeyCode(46), down = false),
            KeyTransition(KeyModifier.CTRL.code, down = false),
        )

        assertEquals(
            listOf(
                """{"t":"key","code":29,"down":true}""",
                """{"t":"key","code":46,"down":true}""",
                """{"t":"key","code":46,"down":false}""",
                """{"t":"key","code":29,"down":false}""",
            ),
            chord.map { Protocol.encode(Key(it.code.value, it.down)) },
        )
    }
}
