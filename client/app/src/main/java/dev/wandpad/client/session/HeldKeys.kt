package dev.wandpad.client.session

import dev.wandpad.client.pad.PadCommand

/**
 * The wire-level ledger of keys the Client has pressed and not released.
 *
 * [HostConnection] owns it: every outgoing [PadCommand.Key] updates it, and
 * teardown asks it for the compensating ups. The UI keeps its own keyboard
 * state machine to build chords; this ledger is the single owner of "what is
 * still down on the wire", so the service and the Activity do not each track a
 * separate set.
 */
internal class HeldKeys {
    private val codes = LinkedHashSet<Int>()

    fun record(command: PadCommand) {
        if (command !is PadCommand.Key) {
            return
        }
        if (command.down) {
            codes.add(command.code)
        } else {
            codes.remove(command.code)
        }
    }

    /** Release commands for everything still down, newest first; clears the ledger. */
    fun releaseCommands(): List<PadCommand> {
        val releases = codes.toList().asReversed().map { code ->
            PadCommand.Key(code = code, down = false)
        }
        codes.clear()
        return releases
    }
}
