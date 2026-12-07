package dev.wandpad.client.keyboard

import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.pointerInput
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
import dev.wandpad.client.ui.holdRepeat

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
 */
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
    Box(
        modifier = modifier
            .then(if (fillHeight) Modifier.fillMaxHeight() else Modifier.height(height))
            .clip(RoundedCornerShape(corner))
            .background(MaterialTheme.colorScheme.surfaceVariant)
            .then(semantics)
            .pointerInput(key.code, key.repeatable) {
                detectTapGestures(
                    onPress = {
                        val current = latest.value
                        holdRepeat(
                            initialDelayMs = KeyboardRepeat.INITIAL_DELAY_MS,
                            intervalMs = KeyboardRepeat.INTERVAL_MS,
                            repeat = current.repeatable,
                            onPress = { controller.press(current) },
                            onRepeat = { controller.repeat(current) },
                            onRelease = { controller.release(current.code) },
                        )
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
