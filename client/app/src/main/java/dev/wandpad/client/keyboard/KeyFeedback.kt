package dev.wandpad.client.keyboard

import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.sp

/**
 * The font size a key preview uses for its label.
 *
 * The preview is a key-sized bubble, not a paragraph: a single character can be
 * large like Gboard's key popup, while longer names ("Space", "Shift", "PgUp")
 * step down so they stay on one line inside the same bubble.
 */
internal fun keyTooltipTextSize(label: String): TextUnit = when {
    label.length <= 1 -> 26.sp
    label.length <= 2 -> 22.sp
    label.length <= 3 -> 19.sp
    else -> 16.sp
}
