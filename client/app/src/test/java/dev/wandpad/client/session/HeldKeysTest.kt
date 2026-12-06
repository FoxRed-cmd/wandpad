package dev.wandpad.client.session

import dev.wandpad.client.pad.PadCommand
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** The connection-owned ledger sends compensating ups exactly once. */
class HeldKeysTest {
    @Test
    fun everyKeyStillDownIsReleasedNewestFirst() {
        val ledger = HeldKeys()
        ledger.record(PadCommand.Key(29, down = true))
        ledger.record(PadCommand.Move(1f, 0f))
        ledger.record(PadCommand.Key(30, down = true))
        ledger.record(PadCommand.Key(47, down = true))
        ledger.record(PadCommand.Key(29, down = false))

        assertEquals(
            listOf(
                PadCommand.Key(47, down = false),
                PadCommand.Key(30, down = false),
            ),
            ledger.releaseCommands(),
        )
        assertTrue("a second release sends nothing", ledger.releaseCommands().isEmpty())
    }

    @Test
    fun nonKeyCommandsDoNotEnterTheLedger() {
        val ledger = HeldKeys()
        ledger.record(PadCommand.Button(dev.wandpad.client.protocol.MouseButton.LEFT, down = true))

        assertTrue(ledger.releaseCommands().isEmpty())
    }
}
