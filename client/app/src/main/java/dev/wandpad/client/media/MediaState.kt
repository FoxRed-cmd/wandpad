package dev.wandpad.client.media

import dev.wandpad.client.protocol.Capability
import dev.wandpad.client.protocol.MediaAction

/**
 * The six controls on the Media screen.
 *
 * Only the volume steps repeat while held; transport and mute are one action
 * per tap, exactly like a physical media key.
 */
enum class MediaControl(val action: MediaAction) {
    PLAY_PAUSE(MediaAction.PLAY_PAUSE),
    PREV(MediaAction.PREV),
    NEXT(MediaAction.NEXT),
    VOLUME_DOWN(MediaAction.VOLUME_DOWN),
    MUTE(MediaAction.MUTE),
    VOLUME_UP(MediaAction.VOLUME_UP),
    ;

    /** Whether holding this control repeats it after [MediaRepeat.INITIAL_DELAY_MS]. */
    val repeats: Boolean get() = this == VOLUME_UP || this == VOLUME_DOWN
}

/** The hold-repeat timings shared by the UI and its tests. */
object MediaRepeat {
    /** Wait before the first repeated volume step. */
    const val INITIAL_DELAY_MS = 400L

    /** Gap between repeated volume steps. */
    const val INTERVAL_MS = 120L
}

/** The result of one state-machine input: the new state plus any actions to send. */
data class MediaUpdate(
    val state: MediaHoldState,
    val actions: List<MediaAction> = emptyList(),
)

/**
 * One button's press/hold state.
 *
 * Pure Kotlin: it never reads a clock itself, so a test can drive exact
 * timestamps. The UI feeds `press` with the press instant, `tick` while the
 * finger stays down, and `release`/`cancel` when it lifts or the gesture is
 * cancelled.
 */
data class MediaHoldState(
    /** The control currently down, or null when idle. */
    val control: MediaControl? = null,
    /** When the next repeat is due; null for a single-shot control. */
    val nextRepeatAt: Long? = null,
) {
    /** A press sends its action immediately and schedules repeats when it repeats. */
    fun press(control: MediaControl, now: Long): MediaUpdate {
        if (this.control != null) {
            // A second finger on the same button while it is held is the same
            // press; do not send a duplicate action.
            return MediaUpdate(this)
        }
        val next = if (control.repeats) now + MediaRepeat.INITIAL_DELAY_MS else null
        return MediaUpdate(
            state = MediaHoldState(control = control, nextRepeatAt = next),
            actions = listOf(control.action),
        )
    }

    /** Emit one repeat when the delay has elapsed; otherwise do nothing. */
    fun tick(now: Long): MediaUpdate {
        val control = control ?: return MediaUpdate(this)
        val next = nextRepeatAt ?: return MediaUpdate(this)
        if (now < next) {
            return MediaUpdate(this)
        }
        return MediaUpdate(
            state = copy(nextRepeatAt = now + MediaRepeat.INTERVAL_MS),
            actions = listOf(control.action),
        )
    }

    /** Release or cancel: stop repeating and send nothing more. */
    fun release(): MediaUpdate = MediaUpdate(MediaHoldState())

    /** An explicit cancel is the same as releasing; kept for readable call sites. */
    fun cancel(): MediaUpdate = release()
}

/**
 * Whether the Media screen may send Commands.
 *
 * The Session's granted Capabilities are the only input: a Pairing without
 * `media` gets a visible explanation instead of controls that the Host would
 * reject and close the Session over.
 */
data class MediaScreenState(
    val available: Boolean,
) {
    val enabled: Boolean get() = available

    /** The screen shows this whenever media is not granted. */
    val explainsMissingCapability: Boolean get() = !available

    fun enabled(control: MediaControl): Boolean = available

    companion object {
        fun from(capabilities: Set<Capability>): MediaScreenState =
            MediaScreenState(available = Capability.MEDIA in capabilities)
    }
}
