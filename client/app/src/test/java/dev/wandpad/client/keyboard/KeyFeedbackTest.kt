package dev.wandpad.client.keyboard

import org.junit.Assert.assertEquals
import org.junit.Test

/**
 * The label a held key shows in its tooltip: a letter cap shows the character it
 * types, while an icon-only cap shows the description TalkBack already uses.
 */
class KeyFeedbackTest {
    @Test
    fun letterCapShowsItsOwnLabelEvenWhenADescriptionExists() {
        assertEquals(
            "a",
            keyTooltipLabel(label = "a", contentDescription = "Key A", iconOnly = false),
        )
    }

    @Test
    fun iconCapShowsItsContentDescription() {
        assertEquals(
            "Arrow left",
            keyTooltipLabel(label = "←", contentDescription = "Arrow left", iconOnly = true),
        )
    }

    @Test
    fun iconCapWithoutDescriptionFallsBackToItsGlyph() {
        assertEquals(
            "←",
            keyTooltipLabel(label = "←", contentDescription = null, iconOnly = true),
        )
    }

    @Test
    fun blankDescriptionFallsBackToTheGlyph() {
        assertEquals(
            "←",
            keyTooltipLabel(label = "←", contentDescription = "  ", iconOnly = true),
        )
    }
}
