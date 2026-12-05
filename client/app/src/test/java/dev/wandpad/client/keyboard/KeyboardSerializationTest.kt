package dev.wandpad.client.keyboard

import dev.wandpad.client.protocol.Protocol
import org.junit.Assert.assertEquals
import org.junit.Test

/** Key transitions become ordinary `key` Commands with explicit down/up. */
class KeyboardSerializationTest {
    @Test
    fun aTransitionEncodesAsTheSharedKeyCommand() {
        val frame = Protocol.encode(KeyTransition(29, down = true).toMessage())

        assertEquals("""{"t":"key","code":29,"down":true}""", frame)
    }

    @Test
    fun modifiersAreOrdinaryKeyEventsNotAHiddenBitmask() {
        val chord = listOf(
            KeyTransition(KeyModifier.CTRL.code, down = true),
            KeyTransition(46, down = true),
            KeyTransition(46, down = false),
            KeyTransition(KeyModifier.CTRL.code, down = false),
        )

        assertEquals(
            listOf(
                """{"t":"key","code":29,"down":true}""",
                """{"t":"key","code":46,"down":true}""",
                """{"t":"key","code":46,"down":false}""",
                """{"t":"key","code":29,"down":false}""",
            ),
            chord.map { Protocol.encode(it.toMessage()) },
        )
    }
}
