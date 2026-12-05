package dev.wandpad.client.pad

import dev.wandpad.client.protocol.MouseButton
import kotlin.math.abs
import kotlin.math.hypot
import kotlin.math.max
import kotlin.math.sqrt

/**
 * One touch pointer as the Pad saw it at a point in time.
 *
 * The View converts the current and historical samples of a `MotionEvent`
 * into frames, so all sampling detail stays out of the gesture math.
 */
data class PadPoint(
    val id: Int,
    val x: Float,
    val y: Float,
)

/** All pointers of one touch sample. */
data class PadFrame(
    val timeMs: Long,
    val points: List<PadPoint>,
) {
    val centroid: PadPoint?
        get() = if (points.isEmpty()) {
            null
        } else {
            PadPoint(
                id = -1,
                x = points.sumOf { it.x.toDouble() }.toFloat() / points.size,
                y = points.sumOf { it.y.toDouble() }.toFloat() / points.size,
            )
        }
}

/** One Command the Pad produces for the Session. */
sealed interface PadCommand {
    /** Relative pointer motion in desktop pixels. */
    data class Move(val dx: Float, val dy: Float) : PadCommand

    /** A mouse button transition. */
    data class Button(val button: MouseButton, val down: Boolean) : PadCommand

    /** Scroll in wheel notches; positive follows the finger down/right. */
    data class Scroll(val dx: Float, val dy: Float, val finish: Boolean) : PadCommand
}

/**
 * A deliberately small acceleration curve: direct 1:1 at rest, up to
 * [MAX_GAIN] for fast flicks.
 *
 * The Client owns this curve; the Host adds the desktop's own pointer
 * acceleration on top (spec section 6). #16 can replace the exact curve
 * without touching the Session or the wire protocol.
 */
object PointerAcceleration {
    const val MAX_GAIN: Float = 2.8f
    private const val GAIN_PER_PX_PER_MS: Float = 0.12f

    /** Pointer gain for a finger speed in pixels per millisecond. */
    fun gain(speedPxPerMs: Float): Float =
        (1.0f + max(speedPxPerMs, 0.0f) * GAIN_PER_PX_PER_MS).coerceAtMost(MAX_GAIN)
}

/**
 * Turns Pad touch frames into mouse Commands.
 *
 * M0 recognises one-finger relative motion, one-finger tap (left), two-finger
 * tap (right) and two-finger drag (scroll). Double-tap-drag, pinch, palm
 * rejection and inertia are #16; the mode machine and the pure frame input
 * are shaped so that slice can extend this class without changing [PadView].
 */
class PadGesture(
    private val pixelsPerNotch: Float = 48f,
    private val tapSlopPx: Float = 14f,
    private val scrollSlopPx: Float = 18f,
    private val tapTimeoutMs: Long = 320L,
) {
    private enum class Mode {
        Idle,
        OneFinger,
        Moving,
        TwoFingerUndecided,
        Scrolling,
        IgnoreUntilUp,
    }

    private var mode = Mode.Idle

    private var startTimeMs = 0L
    private var startX = 0f
    private var startY = 0f
    private var lastX = 0f
    private var lastY = 0f
    private var lastTimeMs = 0L

    /** Raw movement accumulated while the gesture is still undecided. */
    private var pendingX = 0f
    private var pendingY = 0f

    /** Centroid of the last two-finger sample, for scroll deltas. */
    private var lastCentroidX = 0f
    private var lastCentroidY = 0f

    /** The one button a hold gesture would currently be keeping down, if any. */
    private var heldButton: MouseButton? = null

    /** One-finger state from a fresh touch down. */
    fun onDown(frame: PadFrame): List<PadCommand> {
        val points = frame.points
        if (points.size >= 3) {
            mode = Mode.IgnoreUntilUp
            return emptyList()
        }
        if (points.size == 2) {
            val centroid = frame.centroid ?: return emptyList()
            when (mode) {
                Mode.OneFinger -> {
                    mode = Mode.TwoFingerUndecided
                    startTimeMs = frame.timeMs
                    startX = centroid.x
                    startY = centroid.y
                    pendingX = 0f
                    pendingY = 0f
                }

                Mode.Moving, Mode.Scrolling -> {
                    // The second finger reframes the gesture as a scroll even
                    // if the first finger had already moved. A click must not
                    // fire at the end.
                    mode = Mode.Scrolling
                }

                else -> Unit
            }
            lastCentroidX = centroid.x
            lastCentroidY = centroid.y
            lastTimeMs = frame.timeMs
            return emptyList()
        }

        if (points.size != 1 || mode != Mode.Idle) {
            return emptyList()
        }
        val point = points.single()
        mode = Mode.OneFinger
        startTimeMs = frame.timeMs
        startX = point.x
        startY = point.y
        lastX = point.x
        lastY = point.y
        lastTimeMs = frame.timeMs
        pendingX = 0f
        pendingY = 0f
        return emptyList()
    }

    /** Current and historical move samples, oldest first. */
    fun onMove(frames: List<PadFrame>): List<PadCommand> {
        val commands = mutableListOf<PadCommand>()
        for (frame in frames) {
            when (mode) {
                Mode.OneFinger, Mode.Moving -> moveOneFinger(frame, commands)
                Mode.TwoFingerUndecided, Mode.Scrolling -> moveTwoFingers(frame, commands)
                Mode.Idle, Mode.IgnoreUntilUp -> Unit
            }
        }
        return commands
    }

    /**
     * One pointer went up; the frame may still contain other pointers.
     *
     * [final] is true only for the system's last pointer-up (`ACTION_UP`),
     * whose frame still carries the last pointer. The recogniser therefore
     * cannot rely on an empty frame to know the gesture ended: an intermediate
     * pointer-up parks it in [Mode.IgnoreUntilUp], and only this explicit
     * signal returns it to [Mode.Idle] for the next touch.
     */
    fun onUp(frame: PadFrame, final: Boolean): List<PadCommand> {
        val commands = mutableListOf<PadCommand>()
        when (mode) {
            Mode.OneFinger -> {
                val point = frame.points.firstOrNull() ?: PadPoint(0, lastX, lastY)
                val duration = frame.timeMs - startTimeMs
                val travel = hypot((point.x - startX).toDouble(), (point.y - startY).toDouble())
                if (duration <= tapTimeoutMs && travel <= tapSlopPx) {
                    click(MouseButton.LEFT, commands)
                }
            }

            Mode.Moving -> Unit

            Mode.TwoFingerUndecided -> {
                val duration = frame.timeMs - startTimeMs
                val travel = hypot(
                    (lastCentroidX - startX).toDouble(),
                    (lastCentroidY - startY).toDouble(),
                )
                if (duration <= tapTimeoutMs && travel <= tapSlopPx) {
                    click(MouseButton.RIGHT, commands)
                }
            }

            Mode.Scrolling -> commands += PadCommand.Scroll(0f, 0f, finish = true)

            Mode.Idle, Mode.IgnoreUntilUp -> Unit
        }

        lastTimeMs = frame.timeMs
        mode = when {
            final -> Mode.Idle
            mode == Mode.Idle -> Mode.Idle
            else -> Mode.IgnoreUntilUp
        }
        return commands
    }

    /** The system took the gesture away; never synthesize a click. */
    fun onCancel(): List<PadCommand> {
        val commands = mutableListOf<PadCommand>()
        if (mode == Mode.Scrolling) {
            commands += PadCommand.Scroll(0f, 0f, finish = true)
        }
        heldButton?.let { button ->
            commands += PadCommand.Button(button, down = false)
        }
        heldButton = null
        mode = Mode.Idle
        return commands
    }

    private fun moveOneFinger(frame: PadFrame, commands: MutableList<PadCommand>) {
        val point = frame.points.firstOrNull() ?: return
        val dx = point.x - lastX
        val dy = point.y - lastY
        val dt = max(frame.timeMs - lastTimeMs, 1L)

        lastX = point.x
        lastY = point.y
        lastTimeMs = frame.timeMs

        if (mode == Mode.OneFinger) {
            pendingX += dx
            pendingY += dy
            val travel = hypot(pendingX.toDouble(), pendingY.toDouble())
            if (travel <= tapSlopPx) {
                return
            }
            // Emit the whole movement since touch down so the first motion
            // after crossing the slop is not lost. Use the whole undecided
            // interval, not just the last sample, for the speed estimate.
            mode = Mode.Moving
            val undecidedMs = max(frame.timeMs - startTimeMs, 1L)
            val speed = (travel / undecidedMs).toFloat()
            val gain = PointerAcceleration.gain(speed)
            commands += PadCommand.Move(pendingX * gain, pendingY * gain)
            pendingX = 0f
            pendingY = 0f
            return
        }

        if (dx == 0f && dy == 0f) {
            return
        }
        val speed = (sqrt((dx * dx + dy * dy).toDouble()) / dt).toFloat()
        val gain = PointerAcceleration.gain(speed)
        commands += PadCommand.Move(dx * gain, dy * gain)
    }

    private fun moveTwoFingers(frame: PadFrame, commands: MutableList<PadCommand>) {
        val centroid = frame.centroid ?: return
        val dx = centroid.x - lastCentroidX
        val dy = centroid.y - lastCentroidY
        lastCentroidX = centroid.x
        lastCentroidY = centroid.y
        lastTimeMs = frame.timeMs

        if (mode == Mode.TwoFingerUndecided) {
            pendingX += dx
            pendingY += dy
            val travel = hypot(pendingX.toDouble(), pendingY.toDouble())
            if (travel <= scrollSlopPx) {
                return
            }
            mode = Mode.Scrolling
            commands += PadCommand.Scroll(
                dx = pendingX / pixelsPerNotch,
                dy = pendingY / pixelsPerNotch,
                finish = false,
            )
            pendingX = 0f
            pendingY = 0f
            return
        }

        if (abs(dx) < 0.01f && abs(dy) < 0.01f) {
            return
        }
        commands += PadCommand.Scroll(
            dx = dx / pixelsPerNotch,
            dy = dy / pixelsPerNotch,
            finish = false,
        )
    }

    private fun click(button: MouseButton, commands: MutableList<PadCommand>) {
        commands += PadCommand.Button(button, down = true)
        heldButton = button
        commands += PadCommand.Button(button, down = false)
        heldButton = null
    }
}
