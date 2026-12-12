package dev.wandpad.client.ui

import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.input.OffsetMapping
import androidx.compose.ui.text.input.TransformedText
import androidx.compose.ui.text.input.VisualTransformation
import dev.wandpad.client.session.PairingCode

/**
 * Groups a complete pairing code as `123 456` without touching the stored
 * digits.
 *
 * The field keeps raw digits, and only the drawn text gains the separator.
 * Rewriting the value inside `onValueChange` put the cursor before the last
 * digit and left stray spaces behind when the user deleted, because every
 * six-character string (including one that already had the space) was
 * re-grouped. A visual transformation keeps the cursor in original coordinates:
 * after the sixth digit it is at the end, and backspace deletes real digits.
 */
internal val PairingCodeVisualTransformation = VisualTransformation { text ->
    if (text.length != PairingCode.LENGTH) {
        TransformedText(text, OffsetMapping.Identity)
    } else {
        TransformedText(
            AnnotatedString(PairingCode.format(text.text)),
            PairingCodeOffsetMapping,
        )
    }
}

/** Maps between six raw digits and their `123 456` rendering. */
private object PairingCodeOffsetMapping : OffsetMapping {
    override fun originalToTransformed(offset: Int): Int =
        if (offset <= GROUP_GAP) offset else offset + 1

    override fun transformedToOriginal(offset: Int): Int = when {
        offset <= GROUP_GAP -> offset
        offset == GROUP_GAP + 1 -> GROUP_GAP
        else -> offset - 1
    }
}

/** The separator sits after this many digits. */
private const val GROUP_GAP = 3
