package dev.wandpad.client.pad

import dev.wandpad.client.protocol.MouseButton
import kotlin.math.abs
import kotlin.math.hypot
import kotlin.math.max

/**
 * Turns Pad touch frames into mouse Commands.
 *
 * Gestures:
 *  - one finger moves; a short still touch is a left click;
 *  - two-finger tap is a right click;
 *  - two-finger drag scrolls, with a decaying inertial glide after release;
 *  - three-finger tap is a middle click;
 *  - two fingers moving apart/together pinch: Ctrl held around wheel notches,
 *    only when the Host has a keyboard capability ([pinchEnabled]);
 *  - a second one-finger tap within the double-tap window is a double click.
 *    Releasing it without moving sends the second down/up at release. Moving
 *    it first nudges the pointer clear of the Host's double-click rectangle
 *    and only then presses, so a tap-tap-drag drags a window instead of
 *    maximising it while a plain tap-tap still maximises;
 *  - palms ([PadPoint.touchMajor] over [PadThresholds.palmThresholdDp]) are
 *    rejected, as are gestures that start in the system-back edge strips.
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
    private val thresholds: PadThresholds = PadThresholds(),
    density: Float = 1f,
    inertiaEnabled: Boolean = true,
    invertScroll: Boolean = false,
    pinchEnabled: Boolean = true,
    sensitivity: Float = thresholds.sensitivity,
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
        ThreeFingerUndecided,
        Inertia,
        IgnoreUntilUp,
    }

    /** Pointer gain multiplier from the persisted calibration. */
    var sensitivity: Float = sensitivity.coerceAtLeast(0.0f)

    /** Inertia can be switched off in the Pad settings. */
    var inertiaEnabled: Boolean = inertiaEnabled

    /**
     * Whether a two-finger drag scrolls the opposite way.
     *
     * The setting flips both drag axes and the glide that follows, but never
     * the pinch: spreading fingers must still zoom in.
     */
    var invertScroll: Boolean = invertScroll

    /**
     * Whether the Host reports keyboard capability, i.e. a real Ctrl key.
     *
     * Mouse-only M0 Hosts reject `key` but still apply the wheel, so a pinch
     * would silently scroll the page. With this false, a two-finger span
     * change is never a pinch and Ctrl is never pressed; centroid motion is
     * still an ordinary scroll.
     */
    var pinchEnabled: Boolean = pinchEnabled

    private val scale = 1f / density.coerceAtLeast(0.01f)
    private val palmThresholdPx =
        thresholds.palmThresholdDp * density.coerceAtLeast(0.01f)
    private val inertia = Inertia(thresholds.inertia, thresholds.notchDp)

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

    /** Whether the two-finger span moved enough to rule out a right tap. */
    private var twoFingerSpanMoved = false

    /** Last sample velocity of a scroll, in dp/ms, for the inertial glide. */
    private var scrollVelocityX = 0f
    private var scrollVelocityY = 0f
    private var scrollTravelDp = 0f

    /** The one button a hold gesture would currently be keeping down, if any. */
    private var heldButton: MouseButton? = null

    /** Whether a three-finger candidate moved too far to be a tap. */
    private var threeFingerMoved = false

    /** Three-finger contact origins in dp, keyed by pointer id. */
    private var threeFingerStartPoints: List<PadPoint> = emptyList()

    /** Whether the pinch has already pressed Ctrl. */
    private var ctrlHeld = false

    /** The last completed one-finger tap, for double-tap detection. */
    private var lastTapTimeMs = 0L
    private var lastTapX = 0f
    private var lastTapY = 0f
    private var hasLastTap = false

    /** Physical Pad width; zero disables edge dead zones. */
    private var viewportWidthPx = 0f

    /** Dead strips in dp, derived from the system gesture insets. */
    private var edgeLeftDp = thresholds.edgeLeftDp
    private var edgeRightDp = thresholds.edgeRightDp

    /** True while a decaying scroll continuation is running. */
    val hasInertia: Boolean get() = mode == Mode.Inertia

    /** Tell the recogniser how wide the Pad is, for the edge dead zones. */
    fun setViewport(widthPx: Float) {
        viewportWidthPx = widthPx
    }

    /**
     * Set the Pad-local dead strips, normally from
     * [PadEdgeZones.fromSystemGestures]. Zero disables that side.
     */
    fun setEdgeZones(leftDp: Float, rightDp: Float) {
        edgeLeftDp = leftDp.coerceAtLeast(0f)
        edgeRightDp = rightDp.coerceAtLeast(0f)
    }

    /** A new contact (or an additional pointer) went down. */
    fun onDown(frame: PadFrame): PadOutput {
        val commands = mutableListOf<PadCommand>()
        // A new gesture always wins over an older glide.
        if (mode == Mode.Inertia) {
            finishInertia(commands)
        }

        val valid = frame.points.filterNot(::isPalm)
        val palmPresent = valid.size != frame.points.size
        val starting = mode == Mode.Idle

        if (starting) {
            if (valid.isEmpty() || palmPresent || valid.size > 3 || valid.any(::inEdgeZone)) {
                // A palm or an edge start must never become a click or scroll.
                clearLastTap()
                mode = Mode.IgnoreUntilUp
                return PadOutput(commands)
            }
            if (valid.size == 2) {
                beginTwoFinger(frame, valid)
                return PadOutput(commands)
            }
            if (valid.size == 3) {
                beginThreeFinger(frame, valid)
                return PadOutput(commands)
            }
        }

        if (valid.size > 3) {
            abandonActive(commands)
            clearLastTap()
            mode = Mode.IgnoreUntilUp
            return PadOutput(commands)
        }
        if (valid.isEmpty()) {
            return PadOutput(commands)
        }

        if (valid.size == 3) {
            when (mode) {
                Mode.OneFinger, Mode.TwoFingerUndecided -> {
                    // Two resting fingers plus a third are a middle-click
                    // candidate.
                    abandonActive(commands)
                    beginThreeFinger(frame, valid)
                }

                Mode.ThreeFingerUndecided -> Unit

                else -> {
                    // A third finger joining an established move, scroll,
                    // pinch or drag is not a tap; finish what was held and
                    // ignore the rest of this gesture.
                    abandonActive(commands)
                    clearLastTap()
                    mode = Mode.IgnoreUntilUp
                }
            }
            return PadOutput(commands)
        }

        if (valid.size == 2) {
            when (mode) {
                Mode.OneFinger, Mode.DoubleTapPending -> beginTwoFinger(frame, valid)

                Mode.DragHeld -> {
                    // A second finger interrupts a double-tap drag; never
                    // leave its left button held through a right click/scroll.
                    releaseHeld(commands)
                    beginTwoFinger(frame, valid)
                }

                Mode.Moving -> {
                    // The second finger reframes the gesture as a scroll even
                    // if the first finger had already moved. A click must not
                    // fire at the end.
                    mode = Mode.Scrolling
                    resetScroll(frame, valid)
                }

                else -> Unit
            }
            return PadOutput(commands)
        }

        if (starting) {
            startOneFinger(frame, valid.single())
        }
        return PadOutput(commands)
    }

    /** Current and historical move samples, oldest first. */
    fun onMove(frames: List<PadFrame>): PadOutput {
        val commands = mutableListOf<PadCommand>()
        for (frame in frames) {
            when (mode) {
                Mode.OneFinger, Mode.Moving, Mode.DoubleTapPending, Mode.DragHeld ->
                    moveOneFinger(frame, commands)

                Mode.TwoFingerUndecided, Mode.Scrolling, Mode.Pinching ->
                    moveTwoFingers(frame, commands)

                Mode.ThreeFingerUndecided -> moveThreeFingers(frame)

                Mode.Idle, Mode.Inertia, Mode.IgnoreUntilUp -> Unit
            }
        }
        return PadOutput(commands)
    }

    /**
     * One pointer went up; the frame may still contain other pointers.
     *
     * [final] is true only for the system's last pointer-up (`ACTION_UP`),
     * whose frame still carries the last pointer. An intermediate pointer-up
     * may start inertia or park the recogniser in [Mode.IgnoreUntilUp]; only
     * the explicit final signal returns it to [Mode.Idle] for the next touch.
     */
    fun onUp(frame: PadFrame, final: Boolean): PadOutput {
        val commands = mutableListOf<PadCommand>()
        val valid = frame.points.filterNot(::isPalm)
        var rememberedTap = false
        var clickHaptic = false

        when (mode) {
            Mode.OneFinger -> {
                val point = valid.firstOrNull()
                val x = point?.x?.times(scale) ?: lastX
                val y = point?.y?.times(scale) ?: lastY
                val duration = frame.timeMs - startTimeMs
                val travel = hypot((x - startX).toDouble(), (y - startY).toDouble())
                if (duration <= thresholds.tapTimeoutMs && travel <= thresholds.tapSlopDp) {
                    clickHaptic = click(MouseButton.LEFT, commands)
                    rememberTap(frame.timeMs)
                    rememberedTap = true
                }
            }

            Mode.DragHeld -> {
                // Reached only after the pending double tap moved, so this is
                // a real drag and never a click.
                releaseHeld(commands)
            }

            Mode.DoubleTapPending -> {
                // Released without moving: this is the delayed second click
                // of a double click. Sending down and up together keeps the
                // pair inside the Host's double-click window. A tap held too
                // long is neither a double click nor a drag, and stays
                // silent.
                if (frame.timeMs - startTimeMs <= thresholds.doubleTapHoldTimeoutMs) {
                    clickHaptic = click(MouseButton.LEFT, commands)
                    rememberTap(frame.timeMs)
                    rememberedTap = true
                }
            }

            Mode.Moving -> releaseHeld(commands)

            Mode.ThreeFingerUndecided -> {
                val duration = frame.timeMs - startTimeMs
                if (!threeFingerMoved && duration <= thresholds.threeFingerTimeoutMs) {
                    clickHaptic = click(MouseButton.MIDDLE, commands)
                }
            }

            Mode.TwoFingerUndecided -> {
                val duration = frame.timeMs - startTimeMs
                val travel = hypot(
                    (lastCentroidX - startX).toDouble(),
                    (lastCentroidY - startY).toDouble(),
                )
                if (
                    !twoFingerSpanMoved &&
                    duration <= thresholds.tapTimeoutMs &&
                    travel <= thresholds.tapSlopDp
                ) {
                    clickHaptic = click(MouseButton.RIGHT, commands)
                }
            }

            Mode.Scrolling -> {
                endScroll(frame.timeMs, final, commands)
                lastTimeMs = frame.timeMs
                return PadOutput(commands)
            }

            Mode.Pinching -> {
                finishPinch(commands)
                mode = if (final) Mode.Idle else Mode.IgnoreUntilUp
                lastTimeMs = frame.timeMs
                return PadOutput(commands)
            }

            Mode.Inertia -> {
                // The glide outlives the final pointer-up; a new touch or the
                // ticker ends it.
                lastTimeMs = frame.timeMs
                return PadOutput(commands)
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
        return PadOutput(commands, clickHaptic)
    }

    /**
     * The system took the gesture away; never synthesize a click, and always
     * release a held button/modifier or finish a scroll.
     */
    fun onCancel(): PadOutput {
        val commands = mutableListOf<PadCommand>()
        when (mode) {
            Mode.Scrolling -> commands += scrollCommand(0f, 0f, finish = true)
            Mode.Pinching -> finishPinch(commands)
            Mode.Inertia -> finishInertia(commands)
            else -> Unit
        }
        releaseHeld(commands)
        clearLastTap()
        mode = Mode.Idle
        return PadOutput(commands)
    }

    /**
     * The View is leaving the window. Finish a glide now so the closing
     * `scroll{finish}` is not deferred until the next touch, and release any
     * held button or Ctrl through the same path as a cancel.
     */
    fun onDetach(): PadOutput = onCancel()

    /**
     * Advance the inertial scroll to [timeMs]. The View calls this on every
     * animation frame while [hasInertia] is true. Emits exactly one
     * `finish = true` Scroll when the glide ends; after that it is a no-op.
     */
    fun onInertiaTick(timeMs: Long): PadOutput {
        if (mode != Mode.Inertia) {
            return PadOutput()
        }
        val commands = inertia.tick(timeMs)
        if (!inertia.active) {
            mode = Mode.Idle
        }
        return PadOutput(commands)
    }

    // ----- down/start helpers -------------------------------------------

    private fun startOneFinger(
        frame: PadFrame,
        point: PadPoint,
    ) {
        val x = point.x * scale
        val y = point.y * scale
        val doubleTap = hasLastTap &&
            frame.timeMs - lastTapTimeMs <= thresholds.tapTimeoutMs &&
            hypot((x - lastTapX).toDouble(), (y - lastTapY).toDouble()) <=
            thresholds.doubleTapSlopDp
        clearLastTap()

        startTimeMs = frame.timeMs
        startX = x
        startY = y
        lastX = x
        lastY = y
        lastTimeMs = frame.timeMs
        pendingX = 0f
        pendingY = 0f

        if (doubleTap) {
            // Laptop semantics without a second press yet: a release without
            // movement becomes a double click at the up event, while a move
            // first pushes the pointer out of the Host's double-click
            // rectangle and only then presses.
            mode = Mode.DoubleTapPending
        } else {
            mode = Mode.OneFinger
        }
    }

    private fun beginThreeFinger(frame: PadFrame, points: List<PadPoint>) {
        beginCentroid(frame, points) ?: return
        mode = Mode.ThreeFingerUndecided
        threeFingerMoved = false
        threeFingerStartPoints = points.map { PadPoint(it.id, it.x * scale, it.y * scale) }
        clearLastTap()
    }

    private fun beginTwoFinger(frame: PadFrame, points: List<PadPoint>) {
        beginCentroid(frame, points) ?: return
        mode = Mode.TwoFingerUndecided
        pendingX = 0f
        pendingY = 0f
        startSpanDp = spanDp(points)
        lastSpanDp = startSpanDp
        twoFingerSpanMoved = false
        scrollTravelDp = 0f
        scrollVelocityX = 0f
        scrollVelocityY = 0f
        clearLastTap()
    }

    /** Record the shared start of a multi-finger gesture. */
    private fun beginCentroid(frame: PadFrame, points: List<PadPoint>): PadPoint? {
        val centroid = centroidDp(points) ?: return null
        startTimeMs = frame.timeMs
        startX = centroid.x
        startY = centroid.y
        lastCentroidX = centroid.x
        lastCentroidY = centroid.y
        lastTimeMs = frame.timeMs
        return centroid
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
            val travel = hypot(pendingX.toDouble(), pendingY.toDouble()).toFloat()
            if (travel <= thresholds.tapSlopDp) {
                return
            }
            val undecidedMs = max(frame.timeMs - startTimeMs, 1L)
            val gain = gainFor(pendingX, pendingY, undecidedMs)
            if (mode == Mode.DoubleTapPending) {
                // Move before pressing. The first pointer move must clear the
                // Host's double-click rectangle even at the lowest sensitivity,
                // otherwise the press would be read as a double click and
                // maximise the window instead of starting a drag.
                val escapeGain = max(gain, DOUBLE_CLICK_ESCAPE_PX / travel)
                mode = Mode.DragHeld
                commands += PadCommand.Move(pendingX * escapeGain, pendingY * escapeGain)
                pressHeld(MouseButton.LEFT, commands)
            } else {
                mode = Mode.Moving
                commands += PadCommand.Move(pendingX * gain, pendingY * gain)
            }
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

    // ----- three fingers -------------------------------------------------

    private fun moveThreeFingers(frame: PadFrame) {
        val points = frame.points.filterNot(::isPalm)
        if (points.isEmpty()) {
            return
        }
        lastTimeMs = frame.timeMs
        // A tap needs every fingertip to stay put. Checking only the centroid
        // would accept a twist or a pinch where the two motions cancel.
        for (start in threeFingerStartPoints) {
            val current = points.firstOrNull { it.id == start.id } ?: continue
            val x = current.x * scale
            val y = current.y * scale
            val travel = hypot((x - start.x).toDouble(), (y - start.y).toDouble())
            if (travel > thresholds.threeFingerSlopDp) {
                threeFingerMoved = true
                return
            }
        }
    }

    // ----- two fingers --------------------------------------------------

    private fun moveTwoFingers(frame: PadFrame, commands: MutableList<PadCommand>) {
        val points = frame.points.filterNot(::isPalm)
        if (points.size < 2) {
            // A pointer vanished without a matching up; never leave a scroll
            // or modifier dangling.
            when (mode) {
                Mode.Scrolling -> commands += scrollCommand(0f, 0f, finish = true)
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
            if (spanChange > thresholds.pinchSlopDp) {
                // A two-finger tap never changes the span this much.
                twoFingerSpanMoved = true
            }

            if (
                pinchEnabled &&
                spanChange > thresholds.pinchSlopDp &&
                spanChange >= centroidTravel
            ) {
                startPinch(commands)
                emitPinchDelta(startSpanDp - span, commands)
                lastSpanDp = span
                return
            }
            if (centroidTravel > thresholds.scrollSlopDp) {
                mode = Mode.Scrolling
                scrollTravelDp = centroidTravel
                scrollVelocityX = pendingX / dt
                scrollVelocityY = pendingY / dt
                commands += scrollCommand(
                    dx = pendingX / thresholds.notchDp,
                    dy = pendingY / thresholds.notchDp,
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
            commands += scrollCommand(
                dx = dx / thresholds.notchDp,
                dy = dy / thresholds.notchDp,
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
            dy = deltaDp / thresholds.pinchNotchDp,
            finish = false,
        )
    }

    /** Finish the pinch; the Ctrl release belongs to this one place. */
    private fun finishPinch(commands: MutableList<PadCommand>) {
        commands += PadCommand.Scroll(0f, 0f, finish = true)
        releaseCtrl(commands)
    }

    // ----- scroll end and inertia ---------------------------------------

    /**
     * One drag-scroll Command, flipped when [invertScroll] is on.
     *
     * A pinch builds its own Command so zooming never depends on the scroll
     * direction; the inertial glide reads the same setting when it starts.
     */
    private fun scrollCommand(
        dx: Float,
        dy: Float,
        finish: Boolean = false,
    ): PadCommand.Scroll {
        val sign = scrollSign()
        return PadCommand.Scroll(dx * sign, dy * sign, finish)
    }

    /** The direction multiplier of the current scroll setting. */
    private fun scrollSign(): Float = if (invertScroll) -1f else 1f

    private fun endScroll(
        timeMs: Long,
        final: Boolean,
        commands: MutableList<PadCommand>,
    ) {
        val speed = hypot(scrollVelocityX.toDouble(), scrollVelocityY.toDouble()).toFloat()
        if (
            inertiaEnabled &&
            speed >= thresholds.inertia.minSpeedDpPerMs &&
            scrollTravelDp >= thresholds.inertia.minTravelDp
        ) {
            mode = Mode.Inertia
            // The glide decays in the direction the drag scrolled, so the
            // flipped sense is baked into the velocity it starts with.
            val sign = scrollSign()
            inertia.start(scrollVelocityX * sign, scrollVelocityY * sign, timeMs)
            return
        }
        commands += scrollCommand(0f, 0f, finish = true)
        mode = if (final) Mode.Idle else Mode.IgnoreUntilUp
    }

    private fun finishInertia(commands: MutableList<PadCommand>) {
        if (mode != Mode.Inertia) {
            return
        }
        inertia.finish()?.let { commands += it }
        mode = Mode.Idle
    }

    // ----- buttons, keys and helpers ------------------------------------

    /** Emit a click pair and report that the View should vibrate once. */
    private fun click(button: MouseButton, commands: MutableList<PadCommand>): Boolean {
        pressHeld(button, commands)
        releaseHeld(commands)
        return true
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
            Mode.Scrolling -> commands += scrollCommand(0f, 0f, finish = true)
            Mode.Pinching -> finishPinch(commands)
            Mode.Inertia -> finishInertia(commands)
            else -> Unit
        }
        releaseHeld(commands)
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
        if (viewportWidthPx <= 0f) {
            return false
        }
        val xDp = point.x * scale
        val widthDp = viewportWidthPx * scale
        return (edgeLeftDp > 0f && xDp < edgeLeftDp) ||
            (edgeRightDp > 0f && xDp > widthDp - edgeRightDp)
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
         * Pointer travel the delayed second tap emits before pressing.
         *
         * Windows and X11 both treat a press within a few pixels of the
         * previous click as a double click. Moving at least twelve desktop
         * pixels first keeps the Host from maximising the window when a double
         * tap turns into a drag. The value is on the wire, after sensitivity.
         */
        const val DOUBLE_CLICK_ESCAPE_PX = 12f
    }
}
