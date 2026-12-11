package dev.wandpad.client.ui

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntRect
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Popup
import androidx.compose.ui.window.PopupPositionProvider
import androidx.compose.ui.window.PopupProperties
import kotlin.math.roundToInt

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

/** Gap between a cap and its bubble. */
private val TOOLTIP_GAP = 4.dp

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
 * The window bounds of a cap, recorded for [PressTooltip].
 *
 * Kept out of the layout chain on purpose: the key itself stays a plain
 * weighted Row child, so four Pad arrows and every keyboard row keep their
 * equal widths. The bounds only feed the separate tooltip window.
 */
@Composable
internal fun rememberPressAnchor(): MutableState<IntRect?> =
    remember { mutableStateOf(null) }

/** Record this cap's window bounds for [rememberPressAnchor]. */
internal fun Modifier.pressAnchor(anchor: MutableState<IntRect?>): Modifier =
    onGloballyPositioned { coordinates ->
        val bounds = coordinates.boundsInWindow()
        anchor.value = IntRect(
            left = bounds.left.roundToInt(),
            top = bounds.top.roundToInt(),
            right = bounds.right.roundToInt(),
            bottom = bounds.bottom.roundToInt(),
        )
    }

/**
 * The compact bubble shown above a held cap.
 *
 * This is a separate `Popup` window, not a container around the key, so it
 * never participates in the Row's measurement. It is non-focusable and
 * non-clickable, so the held key keeps the gesture through hold-to-repeat; it
 * follows [visible] and disappears on lift or cancellation. Position is
 * clamped to the window, and a top-row cap puts its bubble below when there is
 * no room above.
 */
@Composable
internal fun PressTooltip(
    text: String,
    visible: Boolean,
    anchorBounds: IntRect?,
) {
    if (!visible || anchorBounds == null) {
        return
    }
    val gapPx = with(LocalDensity.current) { TOOLTIP_GAP.roundToPx() }
    Popup(
        popupPositionProvider = remember(anchorBounds, gapPx) {
            AboveAnchorPositionProvider(anchorBounds, gapPx)
        },
        properties = PopupProperties(
            focusable = false,
            dismissOnBackPress = false,
            dismissOnClickOutside = false,
            clippingEnabled = true,
        ),
    ) {
        Surface(
            color = MaterialTheme.colorScheme.inverseSurface,
            contentColor = MaterialTheme.colorScheme.inverseOnSurface,
            shape = RoundedCornerShape(6.dp),
            shadowElevation = 3.dp,
            modifier = Modifier.clearAndSetSemantics {},
        ) {
            Text(
                text = text,
                style = MaterialTheme.typography.bodySmall,
                maxLines = 1,
                modifier = Modifier.padding(horizontal = 8.dp, vertical = 4.dp),
            )
        }
    }
}

/** Place the bubble above its cap, or below it when the top edge is close. */
private class AboveAnchorPositionProvider(
    private val anchor: IntRect,
    private val gapPx: Int,
) : PopupPositionProvider {
    override fun calculatePosition(
        anchorBounds: IntRect,
        windowSize: IntSize,
        layoutDirection: LayoutDirection,
        popupContentSize: IntSize,
    ): IntOffset {
        val maximumX = (windowSize.width - popupContentSize.width).coerceAtLeast(0)
        val centeredX = anchor.left + (anchor.width - popupContentSize.width) / 2
        val x = centeredX.coerceIn(0, maximumX)

        val maximumY = (windowSize.height - popupContentSize.height).coerceAtLeast(0)
        val above = anchor.top - popupContentSize.height - gapPx
        val below = anchor.bottom + gapPx
        val y = if (above >= 0) above else below.coerceIn(0, maximumY)
        return IntOffset(x, y)
    }
}
