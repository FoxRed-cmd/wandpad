package dev.wandpad.client.pad

/**
 * What one gesture step produced.
 *
 * It behaves as the Command list it carries, plus the one non-wire fact the
 * View needs: whether this step completed a click and should vibrate once.
 * Keeping the flag here avoids making the View infer haptics from the shape
 * of the emitted list.
 */
class PadOutput(
    private val commands: List<PadCommand> = emptyList(),
    val clickHaptic: Boolean = false,
) : List<PadCommand> by commands {
    override fun equals(other: Any?): Boolean =
        if (other is List<*>) commands == other else false

    override fun hashCode(): Int = commands.hashCode()

    override fun toString(): String =
        "PadOutput(commands=$commands, clickHaptic=$clickHaptic)"
}
