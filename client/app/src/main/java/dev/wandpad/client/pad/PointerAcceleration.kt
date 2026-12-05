package dev.wandpad.client.pad

import kotlin.math.max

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
