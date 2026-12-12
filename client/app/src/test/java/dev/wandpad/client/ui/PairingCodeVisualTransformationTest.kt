package dev.wandpad.client.ui

import androidx.compose.ui.text.AnnotatedString
import org.junit.Assert.assertEquals
import org.junit.Test

/**
 * The pairing code field keeps six raw digits and only draws the separator.
 * That keeps the caret at the end after the sixth digit and lets backspace
 * delete real digits instead of re-grouping the string.
 */
class PairingCodeVisualTransformationTest {
    private fun map(code: String) =
        PairingCodeVisualTransformation.filter(AnnotatedString(code)).offsetMapping

    @Test
    fun completeCodeIsDrawnInTwoGroups() {
        val rendered = PairingCodeVisualTransformation.filter(AnnotatedString("123456"))
        assertEquals("123 456", rendered.text.text)
    }

    @Test
    fun partialCodeIsDrawnAsTyped() {
        val rendered = PairingCodeVisualTransformation.filter(AnnotatedString("1234"))
        assertEquals("1234", rendered.text.text)
    }

    @Test
    fun caretAfterTheSixthDigitIsAtTheEnd() {
        assertEquals(7, map("123456").originalToTransformed(6))
    }

    @Test
    fun caretNextToTheSeparatorMapsBackToRealDigits() {
        val mapping = map("123456")
        // Position 4 is just after the drawn space, between "123" and "456".
        assertEquals(3, mapping.transformedToOriginal(4))
        assertEquals(4, mapping.transformedToOriginal(5))
        assertEquals(6, mapping.transformedToOriginal(7))
    }
}
