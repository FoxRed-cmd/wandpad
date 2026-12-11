package dev.wandpad.client.keyboard

import android.view.HapticFeedbackConstants
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.rememberTooltipState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.wandpad.client.ui.PressTooltipBox
import dev.wandpad.client.ui.holdRepeat
import dev.wandpad.client.ui.pressTint
import dev.wandpad.client.ui.rememberPressScale

/**
 * One key cap that sends a tap, repeats while held and releases on lift.
 *
 * Shared by the in-app Keyboard and the Pad's compact arrow row, so holding an
 * arrow behaves exactly like holding the same key on the Keyboard screen.
 * [contentDescription] is set for controls outside the Keyboard, where a bare
 * arrow glyph is not a useful TalkBack label. [icon] replaces the text label
 * for controls that should use a Material icon instead. [fillHeight] makes the
 * cap take the height its row grants it instead of [height], which is how the
 * Keyboard's weighted rows fit without scrolling.
 *
 * While a finger is down the cap grows slightly, takes a pressed tint, ticks
 * the haptic motor and shows its label in a tooltip above the cap. The bubble
 * follows the press state rather than the repeat ticks, so hold-to-repeat keeps
 * working and the tooltip disappears on lift or cancel.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun KeyCap(
    key: KeyboardKey,
    controller: KeyboardController,
    modifier: Modifier = Modifier,
    height: Dp = 42.dp,
    fillHeight: Boolean = false,
    corner: Dp = 7.dp,
    fontSize: TextUnit = 12.sp,
    contentDescription: String? = null,
    icon: ImageVector? = null,
) {
    val latest = rememberUpdatedState(key)
    var pressed by remember { mutableStateOf(false) }
    val scale = rememberPressScale(pressed)
    val tooltipState = rememberTooltipState(isPersistent = true)
    val view = LocalView.current
    val tooltipLabel = keyTooltipLabel(
        label = key.label,
        contentDescription = contentDescription,
        iconOnly = icon != null,
    )
    val semantics = if (contentDescription == null) {
        Modifier
    } else {
        Modifier.clearAndSetSemantics {
            this.contentDescription = contentDescription
            role = Role.Button
            onClick(label = contentDescription) {
                controller.press(latest.value)
                true
            }
        }
    }
    // The bubble lives exactly as long as the finger: press shows it, lift or
    // cancellation hides it, and leaving the screen cancels this effect.
    LaunchedEffect(pressed) {
        if (pressed) {
            tooltipState.show()
        } else {
            tooltipState.dismiss()
        }
    }
    PressTooltipBox(
        text = tooltipLabel,
        state = tooltipState,
        modifier = modifier,
    ) {
        Box(
            modifier = Modifier
                .then(if (fillHeight) Modifier.fillMaxSize() else Modifier.fillMaxWidth().height(height))
                .graphicsLayer {
                    scaleX = scale
                    scaleY = scale
                }
                .clip(RoundedCornerShape(corner))
                .background(MaterialTheme.colorScheme.surfaceVariant)
                .pressTint(pressed)
                .then(semantics)
                .pointerInput(key.code, key.repeatable) {
                    detectTapGestures(
                        onPress = {
                            val current = latest.value
                            pressed = true
                            view.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
                            try {
                                holdRepeat(
                                    initialDelayMs = KeyboardRepeat.INITIAL_DELAY_MS,
                                    intervalMs = KeyboardRepeat.INTERVAL_MS,
                                    repeat = current.repeatable,
                                    onPress = { controller.press(current) },
                                    onRepeat = { controller.repeat(current) },
                                    onRelease = { controller.release(current.code) },
                                )
                            } finally {
                                pressed = false
                            }
                        },
                    )
                },
            contentAlignment = Alignment.Center,
        ) {
            if (icon != null) {
                Icon(
                    imageVector = icon,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.size(22.dp),
                )
            } else {
                Text(
                    text = key.label,
                    fontSize = fontSize,
                    maxLines = 1,
                    textAlign = TextAlign.Center,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
    }
}
