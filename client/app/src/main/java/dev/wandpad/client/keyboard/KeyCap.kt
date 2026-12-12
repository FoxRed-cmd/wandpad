package dev.wandpad.client.keyboard

import android.graphics.Paint
import android.graphics.Typeface
import android.view.HapticFeedbackConstants
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.wandpad.client.ui.LocalPressPreview
import dev.wandpad.client.ui.holdRepeat
import dev.wandpad.client.ui.pressAnchor
import dev.wandpad.client.ui.pressTintColor
import dev.wandpad.client.ui.rememberPressAnchor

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
 * While a finger is down the cap darkens, ticks the haptic motor and shows its
 * label or icon in a key-sized preview above the cap. The bubble follows the
 * press state rather than the repeat ticks, so hold-to-repeat keeps working and
 * the preview disappears on lift or cancel. The cap's size and position never
 * change, so neighbouring caps cannot move either.
 */
@Composable
fun KeyCap(
    key: KeyboardKey,
    controller: KeyboardController,
    modifier: Modifier = Modifier,
    height: Dp = 42.dp,
    fillHeight: Boolean = false,
    corner: Dp = 12.dp,
    fontSize: TextUnit = 12.sp,
    contentDescription: String? = null,
    icon: ImageVector? = null,
) {
    var pressed by remember { mutableStateOf(false) }
    val anchor = rememberPressAnchor()
    val preview = LocalPressPreview.current
    val previewOwner = remember { Any() }
    val view = LocalView.current
    val plateColor = MaterialTheme.colorScheme.surfaceVariant
    val contentColor = MaterialTheme.colorScheme.onSurfaceVariant
    val tintColor = pressTintColor()
    // Labels are painted with the plate in one draw pass. A Compose text node
    // per cap made the first Keyboard layout noticeably slower: ~110 caps meant
    // ~110 extra layout nodes and text measurements.
    val labelPaint = remember {
        Paint().apply {
            isAntiAlias = true
            textAlign = Paint.Align.CENTER
            typeface = Typeface.DEFAULT
        }
    }
    val semantics = if (contentDescription == null) {
        Modifier.semantics {
            this.contentDescription = key.label
            role = Role.Button
            onClick(label = key.label) {
                controller.press(key)
                controller.release(key.code)
                true
            }
        }
    } else {
        Modifier.clearAndSetSemantics {
            this.contentDescription = contentDescription
            role = Role.Button
            onClick(label = contentDescription) {
                controller.press(key)
                true
            }
        }
    }
    // Pressing only darkens the plate and publishes the preview; the cap keeps
    // its exact size, so no neighbour can move. The overlay lives in the
    // control surface, so the preview appears without a popup window.
    Box(
        modifier = modifier
            .then(if (fillHeight) Modifier.fillMaxSize() else Modifier.fillMaxWidth().height(height))
            .drawBehind {
                val radius = CornerRadius(corner.toPx(), corner.toPx())
                drawRoundRect(color = plateColor, cornerRadius = radius)
                if (pressed) {
                    drawRoundRect(color = tintColor, cornerRadius = radius)
                }
                if (icon == null) {
                    labelPaint.textSize = fontSize.toPx()
                    labelPaint.color = contentColor.toArgb()
                    drawContext.canvas.nativeCanvas.drawText(
                        key.label,
                        size.width / 2f,
                        size.height / 2f - (labelPaint.ascent() + labelPaint.descent()) / 2f,
                        labelPaint,
                    )
                }
            }
            .pressAnchor(anchor)
            .then(semantics)
            // Keyed on the whole key: a locale switch changes the label, and
            // this restarts the gesture with the current one instead of
            // keeping a stale tooltip captured by a long-lived coroutine.
            .pointerInput(key) {
                detectTapGestures(
                    onPress = {
                        pressed = true
                        anchor.value?.let { bounds ->
                            preview?.show(
                                owner = previewOwner,
                                anchor = bounds,
                                text = if (icon == null) key.label else null,
                                textSize = keyTooltipTextSize(key.label),
                                icon = icon,
                            )
                        }
                        view.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
                        try {
                            holdRepeat(
                                initialDelayMs = KeyboardRepeat.INITIAL_DELAY_MS,
                                intervalMs = KeyboardRepeat.INTERVAL_MS,
                                repeat = key.repeatable,
                                onPress = { controller.press(key) },
                                onRepeat = { controller.repeat(key) },
                                onRelease = { controller.release(key.code) },
                            )
                        } finally {
                            pressed = false
                            preview?.hide(previewOwner)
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
                tint = contentColor,
                modifier = Modifier.size(22.dp),
            )
        }
    }
}
