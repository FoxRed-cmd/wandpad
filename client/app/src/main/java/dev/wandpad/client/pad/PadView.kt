package dev.wandpad.client.pad

import android.content.Context
import android.graphics.Rect
import android.os.Build
import android.util.AttributeSet
import android.view.HapticFeedbackConstants
import android.view.MotionEvent
import android.view.View
import androidx.annotation.RequiresApi
import dev.wandpad.client.R

/**
 * The touch surface.
 *
 * A plain [View] rather than Compose `pointerInput`: M0 needs
 * `getHistoricalX/Y` and exact multi-touch, and the pure [PadGesture] keeps
 * this class a thin adapter. Future gestures (#16) extend [PadGesture], not
 * the event plumbing here.
 */
class PadView @JvmOverloads constructor(
    context: Context,
    attrs: AttributeSet? = null,
    defStyleAttr: Int = 0,
) : View(context, attrs, defStyleAttr) {
    private val gesture = PadGesture()

    /** Receives the Commands the Pad recognises. */
    var onCommand: ((PadCommand) -> Unit)? = null

    init {
        isClickable = true
        isFocusable = true
        contentDescription = context.getString(R.string.pad_content_description)
    }

    override fun onSizeChanged(width: Int, height: Int, oldWidth: Int, oldHeight: Int) {
        super.onSizeChanged(width, height, oldWidth, oldHeight)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            excludeSystemGestures(width, height)
        }
    }

    @RequiresApi(Build.VERSION_CODES.Q)
    private fun excludeSystemGestures(width: Int, height: Int) {
        // The Pad sits at both screen edges; keep Android's back gesture from
        // stealing the first few pixels of a drag. (#16 does the full edge
        // dead-zone work.)
        systemGestureExclusionRects = listOf(Rect(0, 0, width, height))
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
        return true
    }

    override fun performClick(): Boolean = super.performClick()

    private fun emit(commands: List<PadCommand>) {
        for (command in commands) {
            if (command is PadCommand.Button && command.down) {
                performHapticFeedback(HapticFeedbackConstants.VIRTUAL_KEY)
            }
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
                )
            }
            frames += PadFrame(event.getHistoricalEventTime(history), points)
        }
        frames += frameOf(event)
        return frames
    }
}
