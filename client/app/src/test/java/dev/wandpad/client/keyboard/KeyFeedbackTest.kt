package dev.wandpad.client.keyboard

import androidx.compose.ui.unit.sp
import org.junit.Assert.assertEquals
import org.junit.Test

/**
 * The key preview is key-sized, so its label steps down with length: a single
 * character is large like Gboard's popup, while "Home" or "Shift" still fits.
 */
class KeyFeedbackTest {
    @Test
    fun singleCharacterIsLarge() {
        assertEquals(26.sp, keyTooltipTextSize("a"))
    }

    @Test
    fun twoCharactersStepDown() {
        assertEquals(22.sp, keyTooltipTextSize("F1"))
    }

    @Test
    fun threeCharactersStepDownAgain() {
        assertEquals(19.sp, keyTooltipTextSize("Ins"))
    }

    @Test
    fun fourOrMoreCharactersFitTheBubble() {
        assertEquals(16.sp, keyTooltipTextSize("Home"))
        assertEquals(16.sp, keyTooltipTextSize("Space"))
    }
}
