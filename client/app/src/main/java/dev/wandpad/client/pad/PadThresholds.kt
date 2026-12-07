package dev.wandpad.client.pad

/**
 * The fixed heuristics of the Pad recogniser, in density-independent pixels
 * and milliseconds.
 *
 * The values live in one immutable object so calibration (sensitivity) can be
 * stored beside them without turning [PadGesture] into an eighteen-parameter
 * constructor. Changing them is a deliberate feel decision, not a runtime
 * setting except for [sensitivity].
 */
data class PadThresholds(
    /** Finger travel per wheel notch, positive follows the finger down/right. */
    val notchDp: Float = 48f,
    /** Movement above this is a drag rather than a tap. */
    val tapSlopDp: Float = 14f,
    /** Centroid movement that commits a two-finger gesture to scrolling. */
    val scrollSlopDp: Float = 18f,
    /** Longest still contact that still counts as a tap (both taps). */
    val tapTimeoutMs: Long = 320L,
    /** Span change per pinch wheel notch. */
    val pinchNotchDp: Float = 64f,
    /** Span change that commits a two-finger gesture to pinching. */
    val pinchSlopDp: Float = 16f,
    /**
     * Contacts at least this wide are palms.
     *
     * `touchMajor` is a physical-pixel diameter. 96 dp is about 15 mm at the
     * platform's 160 dpi reference, comfortably above the 5–10 mm of a normal
     * fingertip (which is commonly 30–63 dp) and well below a palm. A value of
     * zero means Android did not report a size and is treated as unknown, not
     * as a palm.
     */
    val palmThresholdDp: Float = DEFAULT_PALM_TOUCH_MAJOR_DP,
    /** Width of the left system-back dead strip, in dp. */
    val edgeLeftDp: Float = DEFAULT_EDGE_MARGIN_DP,
    /** Width of the right system-back dead strip, in dp. */
    val edgeRightDp: Float = DEFAULT_EDGE_MARGIN_DP,
    /** Physics of the scroll glide. */
    val inertia: InertiaThresholds = InertiaThresholds(),
    /** Persisted gain multiplier; the recogniser may update this at runtime. */
    val sensitivity: Float = 1f,
) {
    /** A second tap farther than this from the first is a new gesture. */
    val doubleTapSlopDp: Float get() = tapSlopDp * 2f

    /**
     * Movement that cancels a three-finger tap.
     *
     * Three fingertips never settle as still as one, so this is deliberately
     * more generous than [tapSlopDp] while still far below a three-finger
     * swipe.
     */
    val threeFingerSlopDp: Float get() = tapSlopDp * 2f

    /**
     * Longest second tap that can still complete a double click.
     *
     * A drag may start after a longer hold, but releasing a second tap that
     * sat still this long must not produce a surprise lone click.
     */
    val doubleTapHoldTimeoutMs: Long get() = tapTimeoutMs * 2

    /**
     * Longest three-finger contact that still counts as a tap.
     *
     * Three fingers land and lift less in unison than one, especially with
     * the far fingers of a thumb-and-fingers grip, so this is twice the
     * one-finger tap window.
     */
    val threeFingerTimeoutMs: Long get() = tapTimeoutMs * 2

    companion object {
        /**
         * About 15 mm at 160 dpi. See [palmThresholdDp] for the rationale.
         */
        const val DEFAULT_PALM_TOUCH_MAJOR_DP = 96f

        /** Conservative fallback when the platform reports no gesture inset. */
        const val DEFAULT_EDGE_MARGIN_DP = 24f
    }
}

/** Tunables for the inertial scroll continuation. */
data class InertiaThresholds(
    /** Minimum release speed that may glide, in dp/ms. */
    val minSpeedDpPerMs: Float = 0.25f,
    /** Minimum travel a scroll needs before it may glide, in dp. */
    val minTravelDp: Float = 6f,
    /** Velocity multiplier per elapsed millisecond. */
    val decayPerMs: Float = 0.998f,
    /** Below this speed the glide stops, in dp/ms. */
    val stopSpeedDpPerMs: Float = 0.02f,
    /** Hard upper bound on one glide, in milliseconds. */
    val maxDurationMs: Long = 1_200L,
)

/**
 * Dead strips at the Pad's left and right edges, in dp.
 *
 * Android owns the screen edges with the system back gesture. The Pad is
 * inset from the window (12 dp in the Session layout), so the part of the
 * system gesture area that still overlaps the Pad is
 * `systemInset - viewOffset`, not a fixed number. When the platform cannot
 * report the inset, [FALLBACK_DP] is used on that side.
 */
data class PadEdgeZones(val leftDp: Float, val rightDp: Float) {
    companion object {
        const val FALLBACK_DP: Float = PadThresholds.DEFAULT_EDGE_MARGIN_DP

        /**
         * Map window-relative system gesture insets to Pad-local dead strips.
         *
         * All pixel values are window coordinates; [viewLeftPx] is the Pad's
         * left edge and [viewRightPx] its right edge. A side whose inset is
         * zero or missing (the platform did not report it) falls back to
         * [FALLBACK_DP]. A Pad already outside the system strip gets no dead
         * zone on that side.
         */
        fun fromSystemGestures(
            leftInsetPx: Int,
            rightInsetPx: Int,
            viewLeftPx: Int,
            viewRightPx: Int,
            windowWidthPx: Int,
            density: Float,
        ): PadEdgeZones {
            val scale = 1f / density.coerceAtLeast(0.01f)
            val left = if (leftInsetPx > 0) {
                ((leftInsetPx - viewLeftPx).coerceAtLeast(0) * scale)
            } else {
                FALLBACK_DP
            }
            val right = if (rightInsetPx > 0) {
                ((viewRightPx - (windowWidthPx - rightInsetPx)).coerceAtLeast(0) * scale)
            } else {
                FALLBACK_DP
            }
            return PadEdgeZones(leftDp = left, rightDp = right)
        }
    }
}
