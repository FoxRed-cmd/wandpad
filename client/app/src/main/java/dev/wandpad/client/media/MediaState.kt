package dev.wandpad.client.media

import androidx.annotation.StringRes
import dev.wandpad.client.R
import dev.wandpad.client.protocol.Capability
import dev.wandpad.client.protocol.MediaAction

/**
 * The six controls on the Media screen, with the icon and label they show.
 *
 * Only the volume steps repeat while held; transport and mute send one action
 * when the tap completes, exactly like a physical media key.
 */
enum class MediaControl(
    val action: MediaAction,
    @StringRes val symbolRes: Int,
    @StringRes val labelRes: Int,
) {
    PLAY_PAUSE(
        MediaAction.PLAY_PAUSE,
        R.string.media_symbol_play_pause,
        R.string.media_play_pause,
    ),
    PREV(
        MediaAction.PREV,
        R.string.media_symbol_prev,
        R.string.media_prev,
    ),
    NEXT(
        MediaAction.NEXT,
        R.string.media_symbol_next,
        R.string.media_next,
    ),
    VOLUME_DOWN(
        MediaAction.VOLUME_DOWN,
        R.string.media_symbol_volume_down,
        R.string.media_volume_down,
    ),
    MUTE(
        MediaAction.MUTE,
        R.string.media_symbol_mute,
        R.string.media_mute,
    ),
    VOLUME_UP(
        MediaAction.VOLUME_UP,
        R.string.media_symbol_volume_up,
        R.string.media_volume_up,
    ),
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
 * The Media screen's single press/hold state, shared by all six controls.
 *
 * Pure Kotlin: it never reads a clock itself, so a test can drive exact
 * timestamps. The UI calls `press` with the press instant, `tick` while that
 * control stays down, and `release` when it lifts or the gesture is cancelled.
 *
 * A press replaces whatever was held, so two fingers cannot run independent
 * repeat streams: the second control cancels the first and only it repeats.
 * The replaced control's later ticks and release are ignored.
 */
data class MediaHoldState(
    /** The control currently down, or null when idle. */
    val control: MediaControl? = null,
    /** When the next repeat is due; null for a single-shot control. */
    val nextRepeatAt: Long? = null,
) {
    /**
     * Start holding [control].
     *
     * A repeating control sends its first step immediately; a single-shot
     * control waits for a completed release, matching the Pad's tap-on-release.
     */
    fun press(control: MediaControl, now: Long): MediaUpdate {
        val next = if (control.repeats) now + MediaRepeat.INITIAL_DELAY_MS else null
        return MediaUpdate(
            state = MediaHoldState(control = control, nextRepeatAt = next),
            actions = if (control.repeats) listOf(control.action) else emptyList(),
        )
    }

    /** Emit one repeat for [control] when due; a replaced control does nothing. */
    fun tick(control: MediaControl, now: Long): MediaUpdate {
        if (this.control != control) {
            return MediaUpdate(this)
        }
        val next = nextRepeatAt ?: return MediaUpdate(this)
        if (now < next) {
            return MediaUpdate(this)
        }
        return MediaUpdate(
            state = copy(nextRepeatAt = now + MediaRepeat.INTERVAL_MS),
            actions = listOf(control.action),
        )
    }

    /**
     * Finish [control]'s hold.
     *
     * A completed tap of a single-shot control sends its action here; volume
     * repeats never send on release, and a cancelled gesture sends nothing.
     * A release from a control that was already replaced is ignored.
     */
    fun release(control: MediaControl, completed: Boolean): MediaUpdate {
        if (this.control != control) {
            return MediaUpdate(this)
        }
        return MediaUpdate(
            state = MediaHoldState(),
            actions = if (completed && !control.repeats) listOf(control.action) else emptyList(),
        )
    }
}

/**
 * Whether the Media screen may send Commands.
 *
 * The Session's `auth_ok` Capabilities are the only input. That set is the
 * stored Pairing intersected with the Host's chosen backend, so media can be
 * missing because the Pairing did not grant it *or* because this Host cannot
 * inject media keys right now. Either way the screen explains the state
 * instead of sending Commands the Host would reject and close the Session over.
 */
data class MediaScreenState(
    val available: Boolean,
) {
    companion object {
        fun from(capabilities: Set<Capability>): MediaScreenState =
            MediaScreenState(available = Capability.MEDIA in capabilities)
    }
}
