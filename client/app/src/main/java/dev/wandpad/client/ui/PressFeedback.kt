package dev.wandpad.client.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntRect
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlin.math.roundToInt

/** Opacity of the pressed shade laid over a cap's own container. */
private const val PRESS_TINT_ALPHA = 0.18f

/** Gap between a cap and its preview bubble. */
private val TOOLTIP_GAP = 2.dp

/** Room around the bubble for its shadow; the bubble is inset by this much. */
private val TOOLTIP_SHADOW_PAD = 8.dp

private val TOOLTIP_MIN_WIDTH = 44.dp
private val TOOLTIP_MAX_WIDTH = 76.dp
private val TOOLTIP_WIDTH_GROWTH = 8.dp
private val TOOLTIP_HEIGHT = 52.dp
private val TOOLTIP_CORNER = 12.dp
private val TOOLTIP_ICON_SIZE = 28.dp

/**
 * A translucent pressed shade drawn over whatever container the cap already
 * uses. Layering it instead of swapping the container keeps selected and locked
 * modifiers readable while they are held.
 *
 * The shade is the whole press cue on the cap: its size and position never
 * change, so a neighbour cannot move no matter how quickly keys are tapped.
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
 * The colour of the pressed shade, for custom single-pass key plates.
 */
@Composable
internal fun pressTintColor(): Color =
    MaterialTheme.colorScheme.onSurface.copy(alpha = PRESS_TINT_ALPHA)

/**
 * Draw a cap's plate in a single pass instead of stacking `clip`, `background`
 * and a tint layer. Each of those was a separate node (and the clip asked for a
 * graphics layer), which is expensive when a screen carries ~110 caps. The
 * plate is a rounded rect that already has the final colour, so no content has
 * to be clipped.
 */
@Composable
internal fun Modifier.keyPlate(
    color: Color,
    pressed: Boolean,
    corner: Dp,
): Modifier {
    val tint = MaterialTheme.colorScheme.onSurface.copy(alpha = PRESS_TINT_ALPHA)
    return drawBehind {
        val radius = CornerRadius(corner.toPx(), corner.toPx())
        drawRoundRect(color = color, cornerRadius = radius)
        if (pressed) {
            drawRoundRect(color = tint, cornerRadius = radius)
        }
    }
}

/**
 * The window bounds of a cap, recorded for [PressPreviewHost].
 *
 * Kept out of the layout chain on purpose: the key itself stays a plain
 * weighted Row child, so four Pad arrows and every keyboard row keep their
 * equal widths. The bounds only feed the overlay preview.
 */
@Composable
internal fun rememberPressAnchor(): MutableState<IntRect?> =
    remember { mutableStateOf(null) }

/** Record this cap's window bounds for [rememberPressAnchor]. */
internal fun Modifier.pressAnchor(anchor: MutableState<IntRect?>): Modifier =
    onGloballyPositioned { coordinates ->
        val bounds = coordinates.boundsInWindow()
        val next = IntRect(
            left = bounds.left.roundToInt(),
            top = bounds.top.roundToInt(),
            right = bounds.right.roundToInt(),
            bottom = bounds.bottom.roundToInt(),
        )
        // Every positioning pass fires this callback; writing an unchanged
        // rect would invalidate observers for no reason on each scroll or tab
        // move.
        if (anchor.value != next) {
            anchor.value = next
        }
    }

/**
 * The one preview bubble the whole control surface shares.
 *
 * Keys publish their label and bounds here on touch-down. The surface draws a
 * single overlay in its own composition, so showing a preview is just a
 * recomposition: no popup window is created on the touch frame, which is what
 * makes it appear immediately.
 */
@Composable
internal fun rememberPressPreview(): PressPreviewState =
    remember { PressPreviewState() }

internal class PressPreviewState {
    private var owner: Any? = null
    var anchor by mutableStateOf<IntRect?>(null)
        private set
    var text by mutableStateOf<String?>(null)
        private set
    var textSize by mutableStateOf(16.sp)
        private set
    var icon by mutableStateOf<ImageVector?>(null)
        private set
    var visible by mutableStateOf(false)
        private set

    fun show(
        owner: Any,
        anchor: IntRect,
        text: String?,
        textSize: TextUnit,
        icon: ImageVector?,
    ) {
        this.owner = owner
        this.anchor = anchor
        this.text = text
        this.textSize = textSize
        this.icon = icon
        visible = true
    }

    fun hide(owner: Any) {
        if (this.owner === owner) {
            this.owner = null
            visible = false
        }
    }
}

/** The preview state for the current control surface, if it has one. */
internal val LocalPressPreview = staticCompositionLocalOf<PressPreviewState?> { null }

/**
 * Draw the Gboard-style key preview above the held cap.
 *
 * The host fills the surface and stays in the composition, so its window
 * bounds are already known when a key is pressed. The bubble is a key-sized
 * raised plate with the cap's label or icon enlarged. [PressPreviewState.text]
 * is used for letter and named caps; an icon-only cap publishes an icon so a
 * long TalkBack sentence never has to squeeze into the bubble. The label size
 * steps down for longer names while single characters stay big.
 */
@Composable
internal fun PressPreviewHost(
    state: PressPreviewState,
    modifier: Modifier = Modifier,
) {
    var hostBounds by remember { mutableStateOf<IntRect?>(null) }
    val density = LocalDensity.current
    val bubbleColor = raisedKeyColor()
    val shape = RoundedCornerShape(TOOLTIP_CORNER)

    Box(
        modifier = modifier
            .fillMaxSize()
            .onGloballyPositioned { coordinates ->
                val bounds = coordinates.boundsInWindow()
                hostBounds = IntRect(
                    left = bounds.left.roundToInt(),
                    top = bounds.top.roundToInt(),
                    right = bounds.right.roundToInt(),
                    bottom = bounds.bottom.roundToInt(),
                )
            },
    ) {
        val anchor = state.anchor
        val host = hostBounds
        if (!state.visible || anchor == null || host == null) {
            return@Box
        }
        val gapPx = with(density) { TOOLTIP_GAP.roundToPx() }
        val padPx = with(density) { TOOLTIP_SHADOW_PAD.roundToPx() }
        val bubbleWidth = with(density) {
            (anchor.width.toDp() + TOOLTIP_WIDTH_GROWTH)
                .coerceIn(TOOLTIP_MIN_WIDTH, TOOLTIP_MAX_WIDTH)
        }
        val boxWidth = bubbleWidth + TOOLTIP_SHADOW_PAD * 2
        val boxHeight = TOOLTIP_HEIGHT + TOOLTIP_SHADOW_PAD * 2
        val boxWidthPx = with(density) { boxWidth.roundToPx() }
        val boxHeightPx = with(density) { boxHeight.roundToPx() }

        val maxX = (host.width - boxWidthPx).coerceAtLeast(0)
        val centeredX = anchor.left + (anchor.width - boxWidthPx) / 2 - host.left
        val x = centeredX.coerceIn(0, maxX)

        val above = anchor.top - gapPx - boxHeightPx + padPx - host.top
        val below = anchor.bottom + gapPx - padPx - host.top
        val maxY = (host.height - boxHeightPx).coerceAtLeast(0)
        val y = if (above >= 0) above else below.coerceIn(0, maxY)

        Box(
            modifier = Modifier
                .offset { IntOffset(x, y) }
                .width(boxWidth)
                .height(boxHeight)
                .padding(TOOLTIP_SHADOW_PAD),
        ) {
            Surface(
                modifier = Modifier
                    .fillMaxSize()
                    .clearAndSetSemantics {},
                shape = shape,
                color = bubbleColor,
                contentColor = MaterialTheme.colorScheme.onSurface,
                border = BorderStroke(
                    1.dp,
                    MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.6f),
                ),
                shadowElevation = 8.dp,
            ) {
                Box(
                    modifier = Modifier.fillMaxSize(),
                    contentAlignment = Alignment.Center,
                ) {
                    val icon = state.icon
                    val text = state.text
                    if (icon != null) {
                        Icon(
                            imageVector = icon,
                            contentDescription = null,
                            tint = MaterialTheme.colorScheme.onSurface,
                            modifier = Modifier.size(TOOLTIP_ICON_SIZE),
                        )
                    } else if (text != null) {
                        Text(
                            text = text,
                            fontSize = state.textSize,
                            fontWeight = FontWeight.Medium,
                            textAlign = TextAlign.Center,
                            maxLines = 1,
                            softWrap = false,
                            modifier = Modifier.padding(horizontal = 4.dp),
                        )
                    }
                }
            }
        }
    }
}

/**
 * The preview plate reads as the same key lifted one step: lighter than the
 * key cap in dark mode, almost white in light mode.
 */
@Composable
private fun raisedKeyColor(): Color {
    val key = MaterialTheme.colorScheme.surfaceVariant
    return if (LocalWandpadDark.current) {
        lerp(key, MaterialTheme.colorScheme.onSurface, 0.1f)
    } else {
        lerp(key, MaterialTheme.colorScheme.surfaceBright, 0.7f)
    }
}
