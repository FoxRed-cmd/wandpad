package dev.wandpad.client.keyboard

/**
 * The text a press tooltip shows above a cap.
 *
 * A text cap names the character it types, which is exactly what the user
 * expects to see. An icon-only cap has no useful glyph, so its tooltip reuses
 * [contentDescription] — the same words TalkBack reads — and falls back to the
 * label when no description was supplied.
 */
internal fun keyTooltipLabel(
    label: String,
    contentDescription: String?,
    iconOnly: Boolean,
): String = if (iconOnly && !contentDescription.isNullOrBlank()) {
    contentDescription
} else {
    label
}
