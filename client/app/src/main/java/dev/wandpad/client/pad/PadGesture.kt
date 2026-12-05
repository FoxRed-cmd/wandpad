package dev.wandpad.client.pad

import dev.wandpad.client.protocol.MouseButton
import kotlin.math.abs
import kotlin.math.hypot
import kotlin.math.max
import kotlin.math.pow
import kotlin.math.sqrt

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

    /**
     * A modifier as an ordinary evdev key transition. Pinch holds
     * [PadGesture.KEY_LEFTCTRL] around its wheel Commands.
     */
    data class Key(val code: Int, val down: Boolean) : PadCommand
}

/**
 * A deliberately small acceleration curve: direct 1:1 at rest, up to
 * [MAX_GAIN] for fast flicks.
 *
 * The speed is in **density-independent pixels per millisecond**, so the same
 * physical finger speed produces the same gain on every screen. The Client
 * owns this curve; the Host adds the desktop's own pointer acceleration on
 * top (spec section 6).
 */
object PointerAcceleration {
    const val MAX_GAIN: Float = 2.8f
    private const val GAIN_PER_DP_PER_MS: Float = 0.12f

    /** Pointer gain for a finger speed in dp per millisecond. */
    fun gain(speedDpPerMs: Float): Float =
        (1.0f + max(speedDpPerMs, 0.0f) * GAIN_PER_DP_PER_MS).coerceAtMost(MAX_GAIN)
}

/**
 * Turns Pad touch frames into mouse Commands.
 *
 * Gestures:
 *  - one finger moves; a short still touch is a left click;
 *  - two-finger tap is a right click;
 *  - two-finger drag scrolls, with a decaying inertial glide after release;
 *  - two fingers moving apart/together pinch: Ctrl held around wheel notches;
 *  - double-tap then move drags with the left button held;
 *  - palms ([PadPoint.touchMajor] over [DEFAULT_PALM_TOUCH_MAJOR_DP]) are
 *    rejected, as are gestures that start in the horizontal edge dead zones.
 *
 * All geometry is converted to density-independent pixels on entry, so the
 * thresholds, gain and scroll notches do not depend on the screen density.
 * With `density = 1f` (the default) the units are the same as the raw frame
 * pixels used by the M0 tests.
 *
 * The recogniser owns time only as frame timestamps: [onInertiaTick] is
 * driven by the View after [hasInertia] turns true. It never emits a Command
 * after the glide has finished, and a new touch/cancel finishes it first.
 */
class PadGesture(
    private val notchDp: Float = 48f,
    private val tapSlopDp: Float = 14f,
    private val scrollSlopDp: Float = 18f,
    private val tapTimeoutMs: Long = 320L,
    private val density: Float = 1f,
    private val palmThresholdDp: Float = DEFAULT_PALM_TOUCH_MAJOR_DP,
    private val edgeMarginDp: Float = DEFAULT_EDGE_MARGIN_DP,
    private val pinchSlopDp: Float = 16f,
    private val pinchNotchDp: Float = 64f,
    inertiaEnabled: Boolean = true,
    private val inertiaMinSpeedDpPerMs: Float = 0.25f,
    private val inertiaMinTravelDp: Float = 6f,
    private val inertiaDecayPerMs: Float = 0.998f,
    private val inertiaStopSpeedDpPerMs: Float = 0.02f,
    private val inertiaMaxDurationMs: Long = 1_200L,
    sensitivity: Float = 1f,
) {
    private enum class Mode {
        Idle,
        OneFinger,
        Moving,
        TwoFingerUndecided,
        Scrolling,
        Pinching,
        DoubleTapPending,
        DragHeld,
        Inertia,
        IgnoreUntilUp,
    }

    /** Pointer gain multiplier from the persisted calibration. */
    var sensitivity: Float = sensitivity.coerceAtLeast(0.0f)

    /** Inertia can be switched off in the Pad settings. */
    var inertiaEnabled: Boolean = inertiaEnabled

    private val scale = 1f / density.coerceAtLeast(0.01f)
    private val doubleTapSlopDp = tapSlopDp * 2f
    private val palmThresholdPx = palmThresholdDp * density.coerceAtLeast(0.01f)

    private var mode = Mode.Idle

    private var startTimeMs = 0L
    private var startX = 0f
    private var startY = 0f
    private var lastX = 0f
    private var lastY = 0f
    private var lastTimeMs = 0L

    /** Raw movement accumulated while the gesture is still undecided (dp). */
    private var pendingX = 0f
    private var pendingY = 0f

    /** Centroid of the last two-finger sample, in dp, for scroll deltas. */
    private var lastCentroidX = 0f
    private var lastCentroidY = 0f

    /** Finger separation in dp at the start of a two-finger gesture. */
    private var startSpanDp = 0f
    private var lastSpanDp = 0f

    /** Last sample velocity of a scroll, in dp/ms, for the inertial glide. */
    private var scrollVelocityX = 0f
    private var scrollVelocityY = 0f
    private var scrollTravelDp = 0f

    private var inertiaVelocityX = 0f
    private var inertiaVelocityY = 0f
    private var inertiaLastTickMs = 0L
    private var inertiaElapsedMs = 0L

    /** The one button a hold gesture would currently be keeping down, if any. */
    private var heldButton: MouseButton? = null

    /** Whether the pinch has already pressed Ctrl. */
    private var ctrlHeld = false

    /** The last completed one-finger tap, for double-tap detection. */
    private var lastTapTimeMs = 0L
    private var lastTapX = 0f
    private var lastTapY = 0f
    private var hasLastTap = false

    /** Physical Pad width/height; zero disables edge dead zones. */
    private var viewportWidthPx = 0f
    private var viewportHeightPx = 0f

    /** True while a decaying scroll continuation is running. */
    val hasInertia: Boolean get() = mode == Mode.Inertia

    /**
     * Tell the recogniser how large the Pad is, so the horizontal edge dead
     * zones can be applied. Called from the View's `onSizeChanged`.
     */
    fun setViewport(widthPx: Float, heightPx: Float) {
        viewportWidthPx = widthPx
        viewportHeightPx = heightPx
    }

    /** A new contact (or an additional pointer) went down. */
    fun onDown(frame: PadFrame): List<PadCommand> {
        val commands = mutableListOf<PadCommand>()
        // A new gesture always wins over an older glide.
        if (mode == Mode.Inertia) {
            finishInertia(commands)
        }

        val valid = frame.points.filterNot(::isPalm)
        val palmPresent = valid.size != frame.points.size
        val starting = mode == Mode.Idle

        if (starting) {
            if (valid.isEmpty() || palmPresent || valid.size >= 3 || valid.any(::inEdgeZone)) {
                // A palm or an edge start must never become a click or scroll.
                clearLastTap()
                mode = Mode.IgnoreUntilUp
                return commands
            }
            if (valid.size == 2) {
                beginTwoFinger(frame, valid)
                return commands
            }
        }

        if (valid.size >= 3) {
            abandonActive(commands)
            clearLastTap()
            mode = Mode.IgnoreUntilUp
            return commands
        }
        if (valid.isEmpty()) {
            return commands
        }

        if (valid.size == 2) {
            when (mode) {
                Mode.OneFinger, Mode.DoubleTapPending -> beginTwoFinger(frame, valid)

                Mode.Moving -> {
                    // The second finger reframes the gesture as a scroll even
                    // if the first finger had already moved. A click must not
                    // fire at the end.
                    mode = Mode.Scrolling
                    resetScroll(frame, valid)
                }

                else -> Unit
            }
            return commands
        }

        if (starting) {
            startOneFinger(frame, valid.single())
        }
        return commands
    }

    /** Current and historical move samples, oldest first. */
    fun onMove(frames: List<PadFrame>): List<PadCommand> {
        val commands = mutableListOf<PadCommand>()
        for (frame in frames) {
            when (mode) {
                Mode.OneFinger, Mode.Moving, Mode.DragHeld, Mode.DoubleTapPending ->
                    moveOneFinger(frame, commands)

                Mode.TwoFingerUndecided, Mode.Scrolling, Mode.Pinching ->
                    moveTwoFingers(frame, commands)

                Mode.Idle, Mode.Inertia, Mode.IgnoreUntilUp -> Unit
            }
        }
        return commands
    }

    /**
     * One pointer went up; the frame may still contain other pointers.
     *
     * [final] is true only for the system's last pointer-up (`ACTION_UP`),
     * whose frame still carries the last pointer. An intermediate pointer-up
     * may start inertia or park the recogniser in [Mode.IgnoreUntilUp]; only
     * the explicit final signal returns it to [Mode.Idle] for the next touch.
     */
    fun onUp(frame: PadFrame, final: Boolean): List<PadCommand> {
        val commands = mutableListOf<PadCommand>()
        val valid = frame.points.filterNot(::isPalm)
        var rememberedTap = false

        when (mode) {
            Mode.OneFinger -> {
                val point = valid.firstOrNull()
                val x = point?.x?.times(scale) ?: lastX
                val y = point?.y?.times(scale) ?: lastY
                val duration = frame.timeMs - startTimeMs
                val travel = hypot((x - startX).toDouble(), (y - startY).toDouble())
                if (duration <= tapTimeoutMs && travel <= tapSlopDp) {
                    click(MouseButton.LEFT, commands)
                    rememberTap(frame.timeMs)
                    rememberedTap = true
                }
            }

            Mode.DoubleTapPending -> {
                // A double tap that never moved is simply another click.
                click(MouseButton.LEFT, commands)
                rememberTap(frame.timeMs)
                rememberedTap = true
            }

            Mode.Moving, Mode.DragHeld -> releaseHeld(commands)

            Mode.TwoFingerUndecided -> {
                val duration = frame.timeMs - startTimeMs
                val travel = hypot(
                    (lastCentroidX - startX).toDouble(),
                    (lastCentroidY - startY).toDouble(),
                )
                if (duration <= tapTimeoutMs && travel <= tapSlopDp) {
                    click(MouseButton.RIGHT, commands)
                }
            }

            Mode.Scrolling -> {
                endScroll(frame.timeMs, final, commands)
                lastTimeMs = frame.timeMs
                return commands
            }

            Mode.Pinching -> {
                finishPinch(commands)
                mode = if (final) Mode.Idle else Mode.IgnoreUntilUp
                lastTimeMs = frame.timeMs
                return commands
            }

            Mode.Inertia -> {
                // The glide outlives the final pointer-up; a new touch or the
                // ticker ends it.
                lastTimeMs = frame.timeMs
                return commands
            }

            Mode.Idle, Mode.IgnoreUntilUp -> Unit
        }

        if (!rememberedTap) {
            clearLastTap()
        }
        lastTimeMs = frame.timeMs
        mode = when {
            final -> Mode.Idle
            mode == Mode.Idle -> Mode.Idle
            else -> Mode.IgnoreUntilUp
        }
        return commands
    }

    /**
     * The system took the gesture away; never synthesize a click, and always
     * release a held button/modifier or finish a scroll.
     */
    fun onCancel(): List<PadCommand> {
        val commands = mutableListOf<PadCommand>()
        when (mode) {
            Mode.Scrolling -> commands += PadCommand.Scroll(0f, 0f, finish = true)
            Mode.Pinching -> finishPinch(commands)
            Mode.Inertia -> finishInertia(commands)
            else -> Unit
        }
        releaseHeld(commands)
        releaseCtrl(commands)
        clearLastTap()
        mode = Mode.Idle
        return commands
    }

    /**
     * Advance the inertial scroll to [timeMs]. The View calls this on every
     * animation frame while [hasInertia] is true. Emits exactly one
     * `finish = true` Scroll when the glide ends; after that it is a no-op.
     */
    fun onInertiaTick(timeMs: Long): List<PadCommand> {
        val commands = mutableListOf<PadCommand>()
        if (mode != Mode.Inertia) {
            return commands
        }
        val dt = (timeMs - inertiaLastTickMs).coerceIn(1L, 100L)
        inertiaLastTickMs = timeMs

        val speed = hypot(inertiaVelocityX.toDouble(), inertiaVelocityY.toDouble()).toFloat()
        if (speed < inertiaStopSpeedDpPerMs) {
            finishInertia(commands)
            return commands
        }

        val dx = inertiaVelocityX * dt
        val dy = inertiaVelocityY * dt
        val decay = inertiaDecayPerMs.coerceIn(0.9f, 0.99999f).pow(dt.toInt())
        inertiaVelocityX *= decay
        inertiaVelocityY *= decay
        inertiaElapsedMs += dt

        commands += PadCommand.Scroll(
            dx = dx / notchDp,
            dy = dy / notchDp,
            finish = false,
        )

        val nextSpeed =
            hypot(inertiaVelocityX.toDouble(), inertiaVelocityY.toDouble()).toFloat()
        if (nextSpeed < inertiaStopSpeedDpPerMs || inertiaElapsedMs >= inertiaMaxDurationMs) {
            finishInertia(commands)
        }
        return commands
    }

    // ----- down/start helpers -------------------------------------------

    private fun startOneFinger(frame: PadFrame, point: PadPoint) {
        val x = point.x * scale
        val y = point.y * scale
        val doubleTap = hasLastTap &&
            frame.timeMs - lastTapTimeMs <= tapTimeoutMs &&
            hypot((x - lastTapX).toDouble(), (y - lastTapY).toDouble()) <= doubleTapSlopDp
        clearLastTap()

        mode = if (doubleTap) Mode.DoubleTapPending else Mode.OneFinger
        startTimeMs = frame.timeMs
        startX = x
        startY = y
        lastX = x
        lastY = y
        lastTimeMs = frame.timeMs
        pendingX = 0f
        pendingY = 0f
    }

    private fun beginTwoFinger(frame: PadFrame, points: List<PadPoint>) {
        val centroid = centroidDp(points) ?: return
        mode = Mode.TwoFingerUndecided
        startTimeMs = frame.timeMs
        startX = centroid.x
        startY = centroid.y
        lastCentroidX = centroid.x
        lastCentroidY = centroid.y
        lastTimeMs = frame.timeMs
        pendingX = 0f
        pendingY = 0f
        startSpanDp = spanDp(points)
        lastSpanDp = startSpanDp
        scrollTravelDp = 0f
        scrollVelocityX = 0f
        scrollVelocityY = 0f
        clearLastTap()
    }

    private fun resetScroll(frame: PadFrame, points: List<PadPoint>) {
        val centroid = centroidDp(points) ?: return
        lastCentroidX = centroid.x
        lastCentroidY = centroid.y
        lastTimeMs = frame.timeMs
        pendingX = 0f
        pendingY = 0f
        scrollTravelDp = 0f
        scrollVelocityX = 0f
        scrollVelocityY = 0f
    }

    // ----- one finger ---------------------------------------------------

    private fun moveOneFinger(frame: PadFrame, commands: MutableList<PadCommand>) {
        val point = frame.points.firstOrNull { !isPalm(it) } ?: return
        val x = point.x * scale
        val y = point.y * scale
        val dx = x - lastX
        val dy = y - lastY
        val dt = max(frame.timeMs - lastTimeMs, 1L)

        lastX = x
        lastY = y
        lastTimeMs = frame.timeMs

        if (mode == Mode.OneFinger || mode == Mode.DoubleTapPending) {
            pendingX += dx
            pendingY += dy
            val travel = hypot(pendingX.toDouble(), pendingY.toDouble())
            if (travel <= tapSlopDp) {
                return
            }
            val undecidedMs = max(frame.timeMs - startTimeMs, 1L)
            val gain = gainFor(pendingX, pendingY, undecidedMs)
            if (mode == Mode.DoubleTapPending) {
                pressHeld(MouseButton.LEFT, commands)
                mode = Mode.DragHeld
            } else {
                mode = Mode.Moving
            }
            commands += PadCommand.Move(pendingX * gain, pendingY * gain)
            pendingX = 0f
            pendingY = 0f
            return
        }

        if (mode != Mode.Moving && mode != Mode.DragHeld) {
            return
        }
        if (dx == 0f && dy == 0f) {
            return
        }
        val gain = gainFor(dx, dy, dt)
        commands += PadCommand.Move(dx * gain, dy * gain)
    }

    // ----- two fingers --------------------------------------------------

    private fun moveTwoFingers(frame: PadFrame, commands: MutableList<PadCommand>) {
        val points = frame.points.filterNot(::isPalm)
        if (points.size < 2) {
            // A pointer vanished without a matching up; never leave a scroll
            // or modifier dangling.
            when (mode) {
                Mode.Scrolling -> commands += PadCommand.Scroll(0f, 0f, finish = true)
                Mode.Pinching -> finishPinch(commands)
                else -> Unit
            }
            if (mode != Mode.IgnoreUntilUp) {
                mode = Mode.IgnoreUntilUp
            }
            return
        }

        val centroid = centroidDp(points) ?: return
        val dx = centroid.x - lastCentroidX
        val dy = centroid.y - lastCentroidY
        val span = spanDp(points)
        lastCentroidX = centroid.x
        lastCentroidY = centroid.y
        val dt = max(frame.timeMs - lastTimeMs, 1L)
        lastTimeMs = frame.timeMs

        if (mode == Mode.TwoFingerUndecided) {
            pendingX += dx
            pendingY += dy
            val centroidTravel = hypot(pendingX.toDouble(), pendingY.toDouble()).toFloat()
            val spanChange = abs(span - startSpanDp)

            if (spanChange > pinchSlopDp && spanChange >= centroidTravel) {
                startPinch(commands)
                emitPinchDelta(startSpanDp - span, commands)
                lastSpanDp = span
                return
            }
            if (centroidTravel > scrollSlopDp) {
                mode = Mode.Scrolling
                scrollTravelDp = centroidTravel
                scrollVelocityX = pendingX / dt
                scrollVelocityY = pendingY / dt
                commands += PadCommand.Scroll(
                    dx = pendingX / notchDp,
                    dy = pendingY / notchDp,
                    finish = false,
                )
                pendingX = 0f
                pendingY = 0f
            }
            return
        }

        if (mode == Mode.Scrolling) {
            if (abs(dx) < 0.01f && abs(dy) < 0.01f) {
                return
            }
            scrollTravelDp += hypot(dx.toDouble(), dy.toDouble()).toFloat()
            scrollVelocityX = dx / dt
            scrollVelocityY = dy / dt
            commands += PadCommand.Scroll(
                dx = dx / notchDp,
                dy = dy / notchDp,
                finish = false,
            )
            return
        }

        if (mode == Mode.Pinching) {
            val delta = lastSpanDp - span
            lastSpanDp = span
            if (abs(delta) < 0.01f) {
                return
            }
            emitPinchDelta(delta, commands)
        }
    }

    private fun startPinch(commands: MutableList<PadCommand>) {
        mode = Mode.Pinching
        if (!ctrlHeld) {
            ctrlHeld = true
            commands += PadCommand.Key(KEY_LEFTCTRL, down = true)
        }
    }

    private fun emitPinchDelta(deltaDp: Float, commands: MutableList<PadCommand>) {
        // Fingers apart (positive delta) means zoom in: Ctrl+wheel up, which
        // is a negative scroll dy on the wire.
        commands += PadCommand.Scroll(
            dx = 0f,
            dy = deltaDp / pinchNotchDp,
            finish = false,
        )
    }

    private fun finishPinch(commands: MutableList<PadCommand>) {
        commands += PadCommand.Scroll(0f, 0f, finish = true)
        releaseCtrl(commands)
    }

    // ----- scroll end and inertia ---------------------------------------

    private fun endScroll(timeMs: Long, final: Boolean, commands: MutableList<PadCommand>) {
        val speed = hypot(scrollVelocityX.toDouble(), scrollVelocityY.toDouble()).toFloat()
        val glide = inertiaEnabled &&
            speed >= inertiaMinSpeedDpPerMs &&
            scrollTravelDp >= inertiaMinTravelDp
        if (glide) {
            mode = Mode.Inertia
            inertiaVelocityX = scrollVelocityX
            inertiaVelocityY = scrollVelocityY
            inertiaLastTickMs = timeMs
            inertiaElapsedMs = 0L
            return
        }
        commands += PadCommand.Scroll(0f, 0f, finish = true)
        mode = if (final) Mode.Idle else Mode.IgnoreUntilUp
    }

    private fun finishInertia(commands: MutableList<PadCommand>) {
        if (mode != Mode.Inertia) {
            return
        }
        commands += PadCommand.Scroll(0f, 0f, finish = true)
        mode = Mode.Idle
    }

    // ----- buttons, keys and helpers ------------------------------------

    private fun click(button: MouseButton, commands: MutableList<PadCommand>) {
        pressHeld(button, commands)
        releaseHeld(commands)
    }

    private fun pressHeld(button: MouseButton, commands: MutableList<PadCommand>) {
        if (heldButton == button) {
            return
        }
        releaseHeld(commands)
        heldButton = button
        commands += PadCommand.Button(button, down = true)
    }

    private fun releaseHeld(commands: MutableList<PadCommand>) {
        heldButton?.let { button ->
            commands += PadCommand.Button(button, down = false)
            heldButton = null
        }
    }

    private fun releaseCtrl(commands: MutableList<PadCommand>) {
        if (ctrlHeld) {
            ctrlHeld = false
            commands += PadCommand.Key(KEY_LEFTCTRL, down = false)
        }
    }

    /** Finish or release everything an interrupted gesture may hold. */
    private fun abandonActive(commands: MutableList<PadCommand>) {
        when (mode) {
            Mode.Scrolling -> commands += PadCommand.Scroll(0f, 0f, finish = true)
            Mode.Pinching -> finishPinch(commands)
            Mode.Inertia -> finishInertia(commands)
            else -> Unit
        }
        releaseHeld(commands)
        releaseCtrl(commands)
    }

    private fun rememberTap(timeMs: Long) {
        lastTapTimeMs = timeMs
        lastTapX = startX
        lastTapY = startY
        hasLastTap = true
    }

    private fun clearLastTap() {
        hasLastTap = false
    }

    private fun gainFor(dx: Float, dy: Float, dtMs: Long): Float {
        val speed = (hypot(dx.toDouble(), dy.toDouble()) / max(dtMs, 1L)).toFloat()
        return PointerAcceleration.gain(speed) * sensitivity.coerceAtLeast(0f)
    }

    private fun isPalm(point: PadPoint): Boolean =
        point.touchMajor > 0f && point.touchMajor >= palmThresholdPx

    private fun inEdgeZone(point: PadPoint): Boolean {
        if (viewportWidthPx <= 0f || edgeMarginDp <= 0f) {
            return false
        }
        val marginPx = edgeMarginDp * density
        return point.x < marginPx || point.x > viewportWidthPx - marginPx
    }

    private fun centroidDp(points: List<PadPoint>): PadPoint? {
        if (points.isEmpty()) {
            return null
        }
        val x = points.sumOf { (it.x * scale).toDouble() }.toFloat() / points.size
        val y = points.sumOf { (it.y * scale).toDouble() }.toFloat() / points.size
        return PadPoint(id = -1, x = x, y = y)
    }

    private fun spanDp(points: List<PadPoint>): Float {
        if (points.size < 2) {
            return 0f
        }
        val a = points[0]
        val b = points[1]
        return hypot((a.x - b.x).toDouble(), (a.y - b.y).toDouble()).toFloat() * scale
    }

    companion object {
        /** Linux `KEY_LEFTCTRL`; modifiers are ordinary key Commands. */
        const val KEY_LEFTCTRL = 29

        /**
         * A contact wider than 48 dp is a palm. Android reports `touchMajor`
         * in physical pixels, so the View relies on this dp threshold being
         * scaled by the display density inside the recogniser.
         */
        const val DEFAULT_PALM_TOUCH_MAJOR_DP = 48f

        /**
         * The horizontal strips Android's back gesture owns. Starting a new
         * gesture there is ignored; vertical motion everywhere else still
         * works, and a gesture that started in the middle may move through.
         */
        const val DEFAULT_EDGE_MARGIN_DP = 24f
    }
}
