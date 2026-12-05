package dev.wandpad.client.pad

import dev.wandpad.client.protocol.MouseButton

/**
 * One touch pointer as the Pad saw it at a point in time.
 *
 * The View converts the current and historical samples of a `MotionEvent`
 * into frames, so all sampling detail stays out of the gesture math.
 *
 * [touchMajor] is Android's contact major axis in physical pixels. Zero means
 * the platform did not report a size (the pure tests use that); a large value
 * marks a palm.
 */
data class PadPoint(
    val id: Int,
    val x: Float,
    val y: Float,
    val touchMajor: Float = 0f,
)

/** All pointers of one touch sample. */
data class PadFrame(
    val timeMs: Long,
    val points: List<PadPoint>,
)

/** One Command the Pad produces for the Session. */
sealed interface PadCommand {
    /** Relative pointer motion in desktop pixels. */
    data class Move(val dx: Float, val dy: Float) : PadCommand

    /** A mouse button transition. */
    data class Button(val button: MouseButton, val down: Boolean) : PadCommand

    /** Scroll in wheel notches; positive follows the finger down/right. */
    data class Scroll(val dx: Float, val dy: Float, val finish: Boolean) : PadCommand

    /**
     * A modifier as an ordinary evdev key transition. Pinch holds
     * [PadGesture.KEY_LEFTCTRL] around its wheel Commands.
     */
    data class Key(val code: Int, val down: Boolean) : PadCommand
}
