package dev.wandpad.client.ui

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.PlainTooltip
import androidx.compose.material3.Text
import androidx.compose.material3.TooltipAnchorPosition
import androidx.compose.material3.TooltipBox
import androidx.compose.material3.TooltipDefaults
import androidx.compose.material3.TooltipState
import androidx.compose.material3.rememberTooltipState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp

/**
 * How far a cap grows while a finger holds it.
 *
 * Kept just above 1 so the scale reads as a press without spilling into the
 * neighbouring row: a 42 dp cap grows by about 1.5 dp on each side, which still
 * fits the 4–5 dp row gap.
 */
internal const val PRESS_SCALE = 1.07f

/** Opacity of the pressed shade laid over a cap's own container. */
private const val PRESS_TINT_ALPHA = 0.12f

private const val PRESS_ANIMATION_MS = 90

/**
 * Quick grow-and-settle for a held cap, shared by the keyboard's caps, modifier
 * keys and locale chips. Compose reads the target from [pressed], so release
 * and gesture cancellation animate back exactly like a lift.
 */
@Composable
internal fun rememberPressScale(pressed: Boolean): Float {
    val scale by animateFloatAsState(
        targetValue = if (pressed) PRESS_SCALE else 1f,
        animationSpec = tween(durationMillis = PRESS_ANIMATION_MS),
        label = "pressScale",
    )
    return scale
}

/**
 * A translucent pressed shade drawn over whatever container the cap already
 * uses. Layering it instead of swapping the container keeps selected and locked
 * modifiers readable while they are held.
 */
@Composable
internal fun Modifier.pressTint(pressed: Boolean): Modifier {
    val tint: Color = if (pressed) {
        MaterialTheme.colorScheme.onSurface.copy(alpha = PRESS_TINT_ALPHA)
    } else {
        Color.Transparent
    }
    return background(tint)
}

/**
 * A tooltip state that follows a cap's press state: shown while [pressed] is
 * true, dismissed on lift or gesture cancellation. The caller keeps the state
 * for its [PressTooltipBox], and the effect is scoped to the composition so
 * leaving the screen never leaves a bubble behind.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun rememberPressTooltip(pressed: Boolean): TooltipState {
    val state = rememberTooltipState(isPersistent = true)
    LaunchedEffect(pressed) {
        if (pressed) {
            state.show()
        } else {
            state.dismiss()
        }
    }
    return state
}

/**
 * The compact bubble shown above a cap while it is held.
 *
 * The caller owns [state] and drives it from the press gesture, so a held key
 * keeps the bubble through its repeat ticks and dismisses it on lift or cancel.
 * The popup is neither focusable nor hover-interactive: it must never take the
 * gesture away from the cap that is repeating.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun PressTooltipBox(
    text: String,
    state: TooltipState,
    modifier: Modifier = Modifier,
    content: @Composable () -> Unit,
) {
    TooltipBox(
        positionProvider = TooltipDefaults.rememberTooltipPositionProvider(
            positioning = TooltipAnchorPosition.Above,
            spacingBetweenTooltipAndAnchor = 4.dp,
        ),
        tooltip = {
            PlainTooltip {
                Text(
                    text = text,
                    maxLines = 1,
                )
            }
        },
        state = state,
        modifier = modifier,
        focusable = false,
        enableUserInput = false,
        content = content,
    )
}
