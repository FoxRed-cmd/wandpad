package dev.wandpad.client.media

import android.os.SystemClock
import android.view.HapticFeedbackConstants
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.SkipNext
import androidx.compose.material.icons.filled.SkipPrevious
import androidx.compose.material.icons.filled.VolumeDown
import androidx.compose.material.icons.filled.VolumeOff
import androidx.compose.material.icons.filled.VolumeUp
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.disabled
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.wandpad.client.R
import dev.wandpad.client.protocol.MediaAction
import dev.wandpad.client.ui.holdRepeat

/** The order the six controls appear in, one row on phones and a grid on wide screens. */
private val MEDIA_ORDER = listOf(
    MediaControl.PREV,
    MediaControl.PLAY_PAUSE,
    MediaControl.NEXT,
    MediaControl.VOLUME_DOWN,
    MediaControl.MUTE,
    MediaControl.VOLUME_UP,
)

/**
 * The compact Media strip on the Pad screen: round icon-only keys.
 *
 * A completed tap sends exactly one `media` Command. The volume steps send
 * immediately on press and then repeat while held after
 * [MediaRepeat.INITIAL_DELAY_MS]; transport and mute wait for the release and
 * never repeat. Only one control can repeat at a time: a second finger replaces
 * the first, and the replaced control sends nothing more.
 *
 * The controls are disabled with an explanation when this Host or Pairing
 * cannot send media right now. That set comes from `auth_ok`, which is the
 * stored Pairing intersected with the Host backend, so it covers both a Pairing
 * without media and a Host whose backend cannot inject media keys. The Host
 * would reject such a Command and close the Session, so the strip never sends
 * one.
 *
 * [columns] and [keySize] let the Pad keep the strip on one compact row in the
 * short landscape column without dropping any control.
 */
@Composable
fun CompactMediaControls(
    state: MediaScreenState,
    onAction: (MediaAction) -> Unit,
    modifier: Modifier = Modifier,
    columns: Int = MEDIA_ORDER.size,
    keySize: Dp = 44.dp,
) {
    val hold = remember { MediaHoldController() }
    Column(
        modifier = modifier,
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        MEDIA_ORDER.chunked(columns).forEach { row ->
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceEvenly,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                for (control in row) {
                    MediaKey(control, state.available, hold, onAction, keySize)
                }
            }
        }
        if (!state.available) {
            Text(
                text = stringResource(R.string.media_unavailable),
                color = MaterialTheme.colorScheme.error,
                style = MaterialTheme.typography.labelSmall,
                textAlign = TextAlign.Center,
            )
        }
    }
}

/**
 * The strip's one hold state, lifted out of the individual buttons.
 *
 * Sharing it is what makes a second finger cancel the first control: the
 * controller only remembers one held control, and the replaced button's ticks
 * and release are ignored.
 */
private class MediaHoldController {
    var state by mutableStateOf(MediaHoldState())
        private set

    fun press(control: MediaControl, now: Long): List<MediaAction> = apply(state.press(control, now))

    fun tick(control: MediaControl, now: Long): List<MediaAction> = apply(state.tick(control, now))

    fun release(control: MediaControl, completed: Boolean): List<MediaAction> =
        apply(state.release(control, completed))

    private fun apply(update: MediaUpdate): List<MediaAction> {
        state = update.state
        return update.actions
    }
}

@Composable
private fun MediaKey(
    control: MediaControl,
    enabled: Boolean,
    hold: MediaHoldController,
    onAction: (MediaAction) -> Unit,
    keySize: Dp,
) {
    val view = LocalView.current
    val latestAction by rememberUpdatedState(onAction)
    val label = stringResource(control.labelRes)
    val container = if (enabled) {
        MaterialTheme.colorScheme.surfaceContainerHighest
    } else {
        MaterialTheme.colorScheme.surfaceContainerHighest.copy(alpha = 0.4f)
    }
    val content = if (enabled) {
        MaterialTheme.colorScheme.onSurface
    } else {
        MaterialTheme.colorScheme.onSurface.copy(alpha = 0.35f)
    }
    Box(
        modifier = Modifier
            .size(keySize)
            .clip(CircleShape)
            .background(container)
            .clearAndSetSemantics {
                role = Role.Button
                contentDescription = label
                if (enabled) {
                    onClick(label = label) {
                        latestAction(control.action)
                        true
                    }
                } else {
                    disabled()
                }
            }
            .pointerInput(control, enabled) {
                if (!enabled) {
                    return@pointerInput
                }
                detectTapGestures(
                    onPress = {
                        view.performHapticFeedback(HapticFeedbackConstants.VIRTUAL_KEY)
                        fun emit(actions: List<MediaAction>) {
                            for (action in actions) {
                                latestAction(action)
                            }
                        }

                        holdRepeat(
                            initialDelayMs = MediaRepeat.INITIAL_DELAY_MS,
                            intervalMs = MediaRepeat.INTERVAL_MS,
                            repeat = control.repeats,
                            onPress = {
                                emit(hold.press(control, SystemClock.elapsedRealtime()))
                            },
                            onRepeat = {
                                emit(hold.tick(control, SystemClock.elapsedRealtime()))
                            },
                            onRelease = { completed ->
                                emit(hold.release(control, completed))
                            },
                        )
                    },
                )
            },
        contentAlignment = Alignment.Center,
    ) {
        Icon(
            imageVector = control.icon,
            contentDescription = null,
            tint = content,
            modifier = Modifier.size(22.dp),
        )
    }
}

/** The Material icon that matches each transport or volume action. */
private val MediaControl.icon: ImageVector
    get() = when (this) {
        MediaControl.PREV -> Icons.Filled.SkipPrevious
        MediaControl.PLAY_PAUSE -> Icons.Filled.PlayArrow
        MediaControl.NEXT -> Icons.Filled.SkipNext
        MediaControl.VOLUME_DOWN -> Icons.Filled.VolumeDown
        MediaControl.MUTE -> Icons.Filled.VolumeOff
        MediaControl.VOLUME_UP -> Icons.Filled.VolumeUp
    }
