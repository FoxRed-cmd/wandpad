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
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.wandpad.client.R
import dev.wandpad.client.protocol.MediaAction
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

/**
 * The Media screen: six OS media keys, nothing else.
 *
 * A tap sends exactly one `media` Command. The volume steps send immediately
 * and then repeat while held after [MediaRepeat.INITIAL_DELAY_MS]; transport
 * and mute never repeat. The controls are disabled with an explanation when
 * the Pairing lacks the media Capability, because the Host would reject such a
 * Command and close the Session.
 */
@Composable
fun MediaPanel(
    state: MediaScreenState,
    onAction: (MediaAction) -> Unit,
    modifier: Modifier = Modifier,
) {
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
            MediaKey(MediaControl.PREV, state.enabled, onAction, Modifier.weight(1f))
            MediaKey(MediaControl.PLAY_PAUSE, state.enabled, onAction, Modifier.weight(1f))
            MediaKey(MediaControl.NEXT, state.enabled, onAction, Modifier.weight(1f))
        }
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            MediaKey(MediaControl.VOLUME_DOWN, state.enabled, onAction, Modifier.weight(1f))
            MediaKey(MediaControl.MUTE, state.enabled, onAction, Modifier.weight(1f))
            MediaKey(MediaControl.VOLUME_UP, state.enabled, onAction, Modifier.weight(1f))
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

@Composable
private fun MediaKey(
    control: MediaControl,
    enabled: Boolean,
    onAction: (MediaAction) -> Unit,
    modifier: Modifier = Modifier,
) {
    val view = LocalView.current
    val latestAction by rememberUpdatedState(onAction)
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
            .pointerInput(control, enabled) {
                if (!enabled) {
                    return@pointerInput
                }
                detectTapGestures(
                    onPress = {
                        view.performHapticFeedback(HapticFeedbackConstants.VIRTUAL_KEY)
                        var hold = MediaHoldState()
                        fun emit(update: MediaUpdate) {
                            hold = update.state
                            for (action in update.actions) {
                                latestAction(action)
                            }
                        }

                        emit(hold.press(control, SystemClock.elapsedRealtime()))
                        if (control.repeats) {
                            coroutineScope {
                                val repeating = launch {
                                    delay(MediaRepeat.INITIAL_DELAY_MS)
                                    while (isActive) {
                                        emit(hold.tick(SystemClock.elapsedRealtime()))
                                        delay(MediaRepeat.INTERVAL_MS)
                                    }
                                }
                                try {
                                    tryAwaitRelease()
                                } finally {
                                    repeating.cancel()
                                    hold = hold.release().state
                                }
                            }
                        } else {
                            try {
                                tryAwaitRelease()
                            } finally {
                                hold = hold.release().state
                            }
                        }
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
                text = stringResource(control.symbol()),
                color = content,
                fontSize = 24.sp,
                maxLines = 1,
            )
            Text(
                text = stringResource(control.label()),
                color = content,
                fontWeight = FontWeight.SemiBold,
                fontSize = 12.sp,
                maxLines = 1,
                textAlign = TextAlign.Center,
            )
        }
    }
}

private fun MediaControl.symbol(): Int = when (this) {
    MediaControl.PREV -> R.string.media_symbol_prev
    MediaControl.PLAY_PAUSE -> R.string.media_symbol_play_pause
    MediaControl.NEXT -> R.string.media_symbol_next
    MediaControl.VOLUME_DOWN -> R.string.media_symbol_volume_down
    MediaControl.MUTE -> R.string.media_symbol_mute
    MediaControl.VOLUME_UP -> R.string.media_symbol_volume_up
}

private fun MediaControl.label(): Int = when (this) {
    MediaControl.PREV -> R.string.media_prev
    MediaControl.PLAY_PAUSE -> R.string.media_play_pause
    MediaControl.NEXT -> R.string.media_next
    MediaControl.VOLUME_DOWN -> R.string.media_volume_down
    MediaControl.MUTE -> R.string.media_mute
    MediaControl.VOLUME_UP -> R.string.media_volume_up
}
