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
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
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
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.disabled
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.wandpad.client.R
import dev.wandpad.client.protocol.MediaAction
import dev.wandpad.client.ui.holdRepeat

/**
 * The Media screen: six OS media keys, nothing else.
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
 * would reject such a Command and close the Session, so the screen never sends
 * one.
 */
@Composable
fun MediaPanel(
    state: MediaScreenState,
    onAction: (MediaAction) -> Unit,
    modifier: Modifier = Modifier,
) {
    val hold = remember { MediaHoldController() }
    Column(
        modifier = modifier.padding(horizontal = 12.dp, vertical = 16.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        if (!state.available) {
            Text(
                text = stringResource(R.string.media_not_granted),
                color = MaterialTheme.colorScheme.error,
                style = MaterialTheme.typography.bodyMedium,
            )
        }
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            MediaKey(MediaControl.PREV, state.available, hold, onAction, Modifier.weight(1f))
            MediaKey(MediaControl.PLAY_PAUSE, state.available, hold, onAction, Modifier.weight(1f))
            MediaKey(MediaControl.NEXT, state.available, hold, onAction, Modifier.weight(1f))
        }
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            MediaKey(MediaControl.VOLUME_DOWN, state.available, hold, onAction, Modifier.weight(1f))
            MediaKey(MediaControl.MUTE, state.available, hold, onAction, Modifier.weight(1f))
            MediaKey(MediaControl.VOLUME_UP, state.available, hold, onAction, Modifier.weight(1f))
        }
        Text(
            text = stringResource(R.string.media_volume_hint),
            style = MaterialTheme.typography.labelSmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Text(
            text = stringResource(R.string.media_keys_only),
            style = MaterialTheme.typography.labelSmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

/**
 * The panel's one hold state, lifted out of the individual buttons.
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
    modifier: Modifier = Modifier,
) {
    val view = LocalView.current
    val latestAction by rememberUpdatedState(onAction)
    val label = stringResource(control.labelRes)
    val symbol = stringResource(control.symbolRes)
    val container = if (enabled) {
        MaterialTheme.colorScheme.surfaceVariant
    } else {
        MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.4f)
    }
    val content = if (enabled) {
        MaterialTheme.colorScheme.onSurfaceVariant
    } else {
        MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.4f)
    }
    Box(
        modifier = modifier
            .heightIn(min = 84.dp)
            .clip(RoundedCornerShape(14.dp))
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
            }
            .padding(horizontal = 6.dp, vertical = 10.dp),
        contentAlignment = Alignment.Center,
    ) {
        Column(
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            Text(
                text = symbol,
                color = content,
                fontSize = 24.sp,
                maxLines = 1,
            )
            Text(
                text = label,
                color = content,
                fontWeight = FontWeight.SemiBold,
                fontSize = 12.sp,
                maxLines = 1,
                textAlign = TextAlign.Center,
            )
        }
    }
}
