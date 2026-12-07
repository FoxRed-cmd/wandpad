package dev.wandpad.client.pad

import android.content.Context
import android.graphics.Rect
import android.os.Build
import android.os.SystemClock
import android.util.AttributeSet
import android.view.HapticFeedbackConstants
import android.view.MotionEvent
import android.view.View
import android.view.WindowInsets
import androidx.annotation.RequiresApi
import dev.wandpad.client.R

/**
 * The touch surface.
 *
 * A plain [View] rather than Compose `pointerInput`: the Pad needs
 * `getHistoricalX/Y` and the contact size for palm rejection, and the pure
 * [PadGesture] keeps this class a thin adapter. It also drives the inertial
 * scroll animation, which the pure recogniser cannot schedule itself.
 */
class PadView @JvmOverloads constructor(
    context: Context,
    attrs: AttributeSet? = null,
    defStyleAttr: Int = 0,
) : View(context, attrs, defStyleAttr) {
    private val gesture = PadGesture(density = resources.displayMetrics.density)

    /** Receives the Commands the Pad recognises. */
    var onCommand: ((PadCommand) -> Unit)? = null

    /** Persisted gain multiplier from [PadPreferences.sensitivity]. */
    var sensitivity: Float
        get() = gesture.sensitivity
        set(value) {
            gesture.sensitivity = value
        }

    /** Whether a click vibrates. Persisted in [PadPreferences.hapticsEnabled]. */
    var hapticsEnabled: Boolean = true

    /**
     * Whether a two-finger flick keeps gliding after release.
     *
     * A plain value, also set through [updatePreferences]. Toggling it during
     * composition must not emit Commands or touch the ticker; the next
     * gesture-end or release decision reads it.
     */
    var inertiaEnabled: Boolean
        get() = gesture.inertiaEnabled
        set(value) {
            gesture.inertiaEnabled = value
        }

    /**
     * Whether the Host can press Ctrl, i.e. report the keyboard capability.
     * Mouse-only Hosts get scrolling instead of a pinch.
     */
    var pinchEnabled: Boolean
        get() = gesture.pinchEnabled
        set(value) {
            gesture.pinchEnabled = value
        }

    /** Whether a two-finger drag scrolls the opposite way. */
    var invertScroll: Boolean
        get() = gesture.invertScroll
        set(value) {
            gesture.invertScroll = value
        }

    /**
     * Apply persisted preferences. Idempotent and free of protocol side
     * effects, so Compose may call it on every recomposition.
     */
    fun updatePreferences(preferences: PadPreferences) {
        sensitivity = preferences.sensitivity
        hapticsEnabled = preferences.hapticsEnabled
        inertiaEnabled = preferences.inertiaEnabled
        invertScroll = preferences.invertScroll
    }

    /** True while the inertial scroll animation is scheduled. */
    private var inertiaScheduled = false

    private val inertiaTicker = object : Runnable {
        override fun run() {
            if (!gesture.hasInertia) {
                inertiaScheduled = false
                return
            }
            emit(gesture.onInertiaTick(SystemClock.uptimeMillis()))
            if (gesture.hasInertia) {
                postOnAnimation(this)
            } else {
                inertiaScheduled = false
            }
        }
    }

    init {
        isClickable = true
        isFocusable = true
        contentDescription = context.getString(R.string.pad_content_description)
    }

    override fun onSizeChanged(width: Int, height: Int, oldWidth: Int, oldHeight: Int) {
        super.onSizeChanged(width, height, oldWidth, oldHeight)
        gesture.setViewport(width.toFloat())
        updateEdgeZones()
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            excludeSystemGestures(width, height)
        }
    }

    override fun onApplyWindowInsets(insets: WindowInsets): WindowInsets {
        val consumed = super.onApplyWindowInsets(insets)
        updateEdgeZones()
        return consumed
    }

    override fun onDetachedFromWindow() {
        removeCallbacks(inertiaTicker)
        inertiaScheduled = false
        // Finish the glide now; otherwise the closing scroll{finish} waits for
        // a touch that may never come.
        emit(gesture.onDetach())
        super.onDetachedFromWindow()
    }

    @RequiresApi(Build.VERSION_CODES.Q)
    private fun excludeSystemGestures(width: Int, height: Int) {
        // Ask Android not to turn the Pad's edges into a back gesture. The
        // recogniser independently ignores new gestures started in its own
        // dead zones, so a lower-priority exclusion still feels predictable.
        systemGestureExclusionRects = listOf(Rect(0, 0, width, height))
    }

    /**
     * Map the real system-back insets to Pad-local dead strips. The Pad sits
     * 8 dp inside the window, so only the overlap with the system strip is
     * dead; before API 30 (or when the inset is unreported) both sides use
     * the 24 dp fallback.
     */
    private fun updateEdgeZones() {
        if (width <= 0) {
            return
        }
        val location = IntArray(2)
        getLocationInWindow(location)
        val windowWidth = rootView?.width?.takeIf { it > 0 }
            ?: (location[0] + width)
        val insets = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            systemGestureInsetsPx()
        } else {
            0 to 0
        }
        val zones = PadEdgeZones.fromSystemGestures(
            leftInsetPx = insets.first,
            rightInsetPx = insets.second,
            viewLeftPx = location[0],
            viewRightPx = location[0] + width,
            windowWidthPx = windowWidth,
            density = resources.displayMetrics.density,
        )
        gesture.setEdgeZones(zones.leftDp, zones.rightDp)
    }

    /** Window-relative left/right system gesture insets, in pixels. */
    @RequiresApi(Build.VERSION_CODES.R)
    private fun systemGestureInsetsPx(): Pair<Int, Int> {
        val insets = rootWindowInsets?.getInsets(WindowInsets.Type.systemGestures())
        return (insets?.left ?: 0) to (insets?.right ?: 0)
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN,
            MotionEvent.ACTION_POINTER_DOWN,
            -> emit(gesture.onDown(frameOf(event)))

            MotionEvent.ACTION_MOVE -> emit(gesture.onMove(framesOf(event)))

            // An ACTION_POINTER_UP still has other pointers down; only
            // ACTION_UP is the final signal, even though its frame still
            // carries the last pointer.
            MotionEvent.ACTION_POINTER_UP -> emit(gesture.onUp(frameOf(event), final = false))

            MotionEvent.ACTION_UP -> {
                emit(gesture.onUp(frameOf(event), final = true))
                performClick()
            }

            MotionEvent.ACTION_CANCEL -> emit(gesture.onCancel())
        }
        driveInertia()
        return true
    }

    override fun performClick(): Boolean = super.performClick()

    private fun driveInertia() {
        if (!gesture.hasInertia) {
            if (inertiaScheduled) {
                removeCallbacks(inertiaTicker)
                inertiaScheduled = false
            }
            return
        }
        if (!inertiaScheduled) {
            inertiaScheduled = true
            postOnAnimation(inertiaTicker)
        }
    }

    private fun emit(output: PadOutput) {
        if (hapticsEnabled && output.clickHaptic) {
            performHapticFeedback(HapticFeedbackConstants.VIRTUAL_KEY)
        }
        for (command in output) {
            onCommand?.invoke(command)
        }
    }

    /** The current sample, including every pointer. */
    private fun frameOf(event: MotionEvent): PadFrame {
        val points = (0 until event.pointerCount).map { index ->
            PadPoint(
                id = event.getPointerId(index),
                x = event.getX(index),
                y = event.getY(index),
                touchMajor = event.getTouchMajor(index),
            )
        }
        return PadFrame(event.eventTime, points)
    }

    /** Historical samples followed by the current one, as Android batched them. */
    private fun framesOf(event: MotionEvent): List<PadFrame> {
        val frames = ArrayList<PadFrame>(event.historySize + 1)
        for (history in 0 until event.historySize) {
            val points = (0 until event.pointerCount).map { index ->
                PadPoint(
                    id = event.getPointerId(index),
                    x = event.getHistoricalX(index, history),
                    y = event.getHistoricalY(index, history),
                    touchMajor = event.getHistoricalTouchMajor(index, history),
                )
            }
            frames += PadFrame(event.getHistoricalEventTime(history), points)
        }
        frames += frameOf(event)
        return frames
    }
}
