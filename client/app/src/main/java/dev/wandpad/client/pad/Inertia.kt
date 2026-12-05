package dev.wandpad.client.pad

import kotlin.math.hypot
import kotlin.math.pow

/**
 * The inertial continuation of a two-finger scroll.
 *
 * It owns only the physics and its clock; [PadGesture] owns when a scroll may
 * start gliding and when a new touch or cancel ends it.
 */
internal class Inertia(
    private val thresholds: InertiaThresholds,
    private val notchDp: Float,
) {
    private var velocityX = 0f
    private var velocityY = 0f
    private var lastTickMs = 0L
    private var elapsedMs = 0L

    /** True while [tick] still has velocity to spend. */
    var active: Boolean = false
        private set

    fun start(velocityX: Float, velocityY: Float, timeMs: Long) {
        this.velocityX = velocityX
        this.velocityY = velocityY
        lastTickMs = timeMs
        elapsedMs = 0L
        active = true
    }

    fun tick(timeMs: Long): List<PadCommand.Scroll> {
        if (!active) {
            return emptyList()
        }
        val commands = mutableListOf<PadCommand.Scroll>()
        val dt = (timeMs - lastTickMs).coerceIn(1L, 100L)
        lastTickMs = timeMs

        val speed = hypot(velocityX.toDouble(), velocityY.toDouble()).toFloat()
        if (speed < thresholds.stopSpeedDpPerMs) {
            finish()?.let { commands += it }
            return commands
        }

        val dx = velocityX * dt
        val dy = velocityY * dt
        val decay = thresholds.decayPerMs.coerceIn(0.9f, 0.99999f).pow(dt.toInt())
        velocityX *= decay
        velocityY *= decay
        elapsedMs += dt

        commands += PadCommand.Scroll(
            dx = dx / notchDp,
            dy = dy / notchDp,
            finish = false,
        )

        val nextSpeed = hypot(velocityX.toDouble(), velocityY.toDouble()).toFloat()
        if (nextSpeed < thresholds.stopSpeedDpPerMs || elapsedMs >= thresholds.maxDurationMs) {
            finish()?.let { commands += it }
        }
        return commands
    }

    /** Stop the glide and return its single closing `scroll{finish}`. */
    fun finish(): PadCommand.Scroll? {
        if (!active) {
            return null
        }
        active = false
        return PadCommand.Scroll(0f, 0f, finish = true)
    }
}
