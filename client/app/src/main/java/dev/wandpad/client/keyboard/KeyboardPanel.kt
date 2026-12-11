package dev.wandpad.client.keyboard

import android.view.HapticFeedbackConstants
import androidx.compose.foundation.LocalIndication
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.rememberTooltipState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.wandpad.client.R
import dev.wandpad.client.ui.PanelCard
import dev.wandpad.client.ui.PressTooltipBox
import dev.wandpad.client.ui.pressTint
import dev.wandpad.client.ui.rememberPressScale

/**
 * The in-app keyboard panel.
 *
 * KeyModifier taps arm the modifier for the next key; long-pressing a modifier
 * locks it down (which is how Shift+click works on the Pad). Repeatable keys
 * repeat client-side after [KeyboardRepeat.INITIAL_DELAY_MS] as discrete
 * down/up pulses: injected key-downs do not auto-repeat on Windows, and on X11
 * a held XTest key could repeat on its own and double every tick.
 *
 * The panel never scrolls. Portrait stacks the text composer, modifiers,
 * function/navigation keys and then the letter block, and the key rows share
 * the remaining height. Landscape has too little height for that stack, so it
 * splits into two columns: the text composer, locale, modifiers and the
 * secondary keys on the left, and the letter block with Space on the right.
 */
@Composable
fun KeyboardPanel(
    locale: KeyboardLocale,
    onLocaleChange: (KeyboardLocale) -> Unit,
    controller: KeyboardController,
    textField: TextFieldState,
    onTextChange: (String) -> Unit,
    onSend: () -> Unit,
    modifier: Modifier = Modifier,
    landscape: Boolean = false,
) {
    if (landscape) {
        LandscapeKeyboard(locale, onLocaleChange, controller, textField, onTextChange, onSend, modifier)
    } else {
        PortraitKeyboard(locale, onLocaleChange, controller, textField, onTextChange, onSend, modifier)
    }
}

/** Space is wider than the editing keys but still fits one portrait row. */
private const val WIDE_SPACE_WEIGHT = 1.5f

@Composable
private fun PortraitKeyboard(
    locale: KeyboardLocale,
    onLocaleChange: (KeyboardLocale) -> Unit,
    controller: KeyboardController,
    textField: TextFieldState,
    onTextChange: (String) -> Unit,
    onSend: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Column(
        modifier = modifier.padding(horizontal = 8.dp, vertical = 6.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        PanelCard(
            label = stringResource(R.string.keyboard_section_text),
            contentPadding = PaddingValues(horizontal = 8.dp, vertical = 8.dp),
            contentSpacing = 4.dp,
        ) {
            TextComposer(textField, onTextChange, onSend, compact = false)
            LocaleRow(locale, onLocaleChange, showHint = true)
        }
        PanelCard(
            label = stringResource(R.string.keyboard_section_modifiers),
            contentPadding = PaddingValues(horizontal = 6.dp, vertical = 6.dp),
            contentSpacing = 0.dp,
        ) {
            ModifierRow(controller, height = 34.dp)
        }
        // Weighted rows always share the height that is left, so a long draft
        // or a warning line shrinks the caps instead of pushing the last row
        // behind the bottom bar. The function/navigation card and the letter
        // card keep the old 4:5 row proportions.
        Column(
            modifier = Modifier
                .weight(1f)
                .fillMaxWidth(),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            // Function and navigation keys stay at the top, closest to the
            // status bar, and the letter block sits at the bottom where the
            // thumbs already are. Typing words is the common case, so the
            // keys that are used all the time must be the easiest to reach.
            PanelCard(
                label = stringResource(R.string.keyboard_section_keys),
                modifier = Modifier
                    .weight(4f)
                    .fillMaxWidth(),
                fillHeight = true,
                contentPadding = PaddingValues(6.dp),
                contentSpacing = 4.dp,
            ) {
                for (row in KeyboardLayouts.functionRows()) {
                    KeyRow(row, controller, Modifier.weight(1f))
                }
                KeyRow(KeyboardLayouts.navigationRow(), controller, Modifier.weight(1f))
                KeyRow(KeyboardLayouts.arrowRow(), controller, Modifier.weight(1f))
            }
            PanelCard(
                label = stringResource(R.string.keyboard_section_letters),
                modifier = Modifier
                    .weight(5f)
                    .fillMaxWidth(),
                fillHeight = true,
                contentPadding = PaddingValues(6.dp),
                contentSpacing = 4.dp,
            ) {
                LetterRows(locale, controller)
            }
        }
    }
}

@Composable
private fun LandscapeKeyboard(
    locale: KeyboardLocale,
    onLocaleChange: (KeyboardLocale) -> Unit,
    controller: KeyboardController,
    textField: TextFieldState,
    onTextChange: (String) -> Unit,
    onSend: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Row(
        modifier = modifier.padding(horizontal = 8.dp, vertical = 4.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Column(
            modifier = Modifier
                .weight(0.5f)
                .fillMaxHeight(),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            PanelCard(
                label = stringResource(R.string.keyboard_section_text),
                contentPadding = PaddingValues(horizontal = 6.dp, vertical = 6.dp),
                contentSpacing = 4.dp,
            ) {
                TextComposer(textField, onTextChange, onSend, compact = true)
                LocaleRow(locale, onLocaleChange, showHint = false)
            }
            PanelCard(
                label = stringResource(R.string.keyboard_section_modifiers),
                contentPadding = PaddingValues(horizontal = 6.dp, vertical = 6.dp),
                contentSpacing = 0.dp,
            ) {
                ModifierRow(controller, height = 30.dp)
            }
            // Function keys stay on the left as asked; navigation and arrow
            // keys are secondary and the Pad already carries the arrows, so
            // landscape drops them rather than shrinking every row into an
            // untappable strip.
            PanelCard(
                label = stringResource(R.string.keyboard_section_keys),
                modifier = Modifier
                    .weight(1f)
                    .fillMaxWidth(),
                fillHeight = true,
                contentPadding = PaddingValues(6.dp),
                contentSpacing = 3.dp,
            ) {
                for (row in KeyboardLayouts.functionRows()) {
                    KeyRow(row, controller, Modifier.weight(1f), fontSize = 10.sp)
                }
            }
        }
        PanelCard(
            label = stringResource(R.string.keyboard_section_letters),
            modifier = Modifier
                .weight(1f)
                .fillMaxHeight(),
            fillHeight = true,
            contentPadding = PaddingValues(6.dp),
            contentSpacing = 4.dp,
        ) {
            LetterRows(locale, controller)
        }
    }
}

/**
 * The multiline text draft and its one Send action.
 *
 * Text is composed locally and sent as a whole `text` Command, exactly like a
 * paste; the Host types it on the same ordered path as keys and clicks. The
 * supporting line carries the Host's degraded-mode warning when `text_full`
 * is false, or the reason a Send failed, without hiding the draft.
 */
@Composable
private fun TextComposer(
    textField: TextFieldState,
    onTextChange: (String) -> Unit,
    onSend: () -> Unit,
    compact: Boolean,
) {
    val error = textField.error
    val support: String? = when (error) {
        is TextFieldError.TooLong -> pluralStringResource(
            R.plurals.keyboard_text_too_long,
            error.codePoints,
            error.codePoints,
            MAX_TEXT_CODE_POINTS,
        )

        is TextFieldError.Host -> stringResource(R.string.keyboard_text_host_error, error.message)

        null -> if (textField.degradedWarning) {
            stringResource(R.string.keyboard_text_degraded)
        } else {
            null
        }
    }
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        OutlinedTextField(
            value = textField.draft,
            onValueChange = onTextChange,
            modifier = Modifier.weight(1f),
            label = { Text(stringResource(R.string.keyboard_text_label)) },
            minLines = 1,
            maxLines = if (compact) 1 else 2,
            isError = error != null,
            supportingText = support?.let { message ->
                {
                    Text(
                        text = message,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            },
        )
        Button(
            onClick = onSend,
            enabled = textField.draft.isNotBlank(),
            contentPadding = PaddingValues(horizontal = 12.dp, vertical = 6.dp),
            modifier = Modifier.height(if (compact) 44.dp else 48.dp),
        ) {
            Text(
                text = stringResource(R.string.keyboard_text_send),
                maxLines = 1,
            )
        }
    }
}

@Composable
private fun LocaleRow(
    locale: KeyboardLocale,
    onLocaleChange: (KeyboardLocale) -> Unit,
    showHint: Boolean,
) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        LocaleChip("EN", KeyboardLocale.EN, locale, onLocaleChange)
        LocaleChip("РУ", KeyboardLocale.RU, locale, onLocaleChange)
        if (showHint) {
            Text(
                text = stringResource(R.string.keyboard_hint),
                style = MaterialTheme.typography.labelSmall,
                textAlign = TextAlign.End,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
        }
    }
}

@Composable
private fun ModifierRow(
    controller: KeyboardController,
    height: Dp,
) {
    val state = controller.state
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(5.dp),
    ) {
        for (mod in KeyModifier.entries) {
            ModifierKey(
                label = stringResource(modifierLabel(mod)),
                keyModifier = mod,
                controller = controller,
                highlight = mod in state.locked,
                selected = mod in state.armed || mod in state.locked,
                height = height,
                modifier = Modifier.weight(1f),
            )
        }
    }
}

private fun modifierLabel(modifier: KeyModifier): Int = when (modifier) {
    KeyModifier.CTRL -> R.string.keyboard_ctrl
    KeyModifier.ALT -> R.string.keyboard_alt
    KeyModifier.SHIFT -> R.string.keyboard_shift
    KeyModifier.WIN -> R.string.keyboard_win
}

/**
 * Visible chips for locked modifiers outside the keyboard.
 *
 * A locked Shift stays down on purpose so Pad clicks can be Shift+click, but
 * it must never be invisible: each chip names the modifier and a tap lifts it.
 */
@Composable
fun LockedModifierBar(
    controller: KeyboardController,
    modifier: Modifier = Modifier,
) {
    val locked = controller.state.locked
    if (locked.isEmpty()) {
        return
    }
    Row(
        modifier = modifier
            .fillMaxWidth()
            .padding(horizontal = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        for (keyModifier in KeyModifier.entries.filter { it in locked }) {
            Box(
                modifier = Modifier
                    .clip(RoundedCornerShape(8.dp))
                    .background(MaterialTheme.colorScheme.primary)
                    .clickable { controller.toggleModifier(keyModifier) }
                    .padding(horizontal = 12.dp, vertical = 8.dp),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    text = "${stringResource(modifierLabel(keyModifier))} ×",
                    color = MaterialTheme.colorScheme.onPrimary,
                    fontWeight = FontWeight.SemiBold,
                    style = MaterialTheme.typography.labelLarge,
                )
            }
        }
    }
}

/**
 * A locale chip carries the same quiet press cue as the keys — a small grow,
 * a tint and a haptic tick — but no tooltip: its own label already names it.
 */
@Composable
private fun LocaleChip(
    label: String,
    value: KeyboardLocale,
    selected: KeyboardLocale,
    onLocaleChange: (KeyboardLocale) -> Unit,
) {
    val active = value == selected
    val interaction = remember { MutableInteractionSource() }
    val pressed by interaction.collectIsPressedAsState()
    val scale = rememberPressScale(pressed)
    val view = LocalView.current
    LaunchedEffect(pressed) {
        if (pressed) {
            view.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
        }
    }
    Box(
        modifier = Modifier
            .graphicsLayer {
                scaleX = scale
                scaleY = scale
            }
            .clip(RoundedCornerShape(8.dp))
            .background(
                if (active) {
                    MaterialTheme.colorScheme.primary
                } else {
                    MaterialTheme.colorScheme.surfaceVariant
                },
            )
            .pressTint(pressed)
            .clickable(
                interactionSource = interaction,
                indication = LocalIndication.current,
                onClick = { onLocaleChange(value) },
            )
            .padding(horizontal = 12.dp, vertical = 8.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = label,
            color = if (active) {
                MaterialTheme.colorScheme.onPrimary
            } else {
                MaterialTheme.colorScheme.onSurfaceVariant
            },
            fontWeight = FontWeight.SemiBold,
            style = MaterialTheme.typography.labelLarge,
        )
    }
}

/**
 * The letter block and the editing row with Space.
 *
 * It is a [ColumnScope] extension so each row can take an equal share of the
 * surrounding column: portrait adds the secondary rows below it, landscape
 * keeps only this block in the right column.
 */
@Composable
private fun ColumnScope.LetterRows(
    locale: KeyboardLocale,
    controller: KeyboardController,
) {
    for (row in KeyboardLayouts.rows(locale)) {
        KeyRow(row, controller, Modifier.weight(1f))
    }
    KeyRow(
        keys = KeyboardLayouts.editingRowWithSpace(locale),
        controller = controller,
        modifier = Modifier.weight(1f),
        wideKeyIndex = KeyboardLayouts.SPACE_INDEX_IN_EDITING_ROW,
    )
}

/**
 * One row of caps that fills whatever height its weight grants it.
 *
 * [wideKeyIndex] gives that one key a wider cap without a separate row; the
 * editing row uses it for Space.
 */
@Composable
private fun KeyRow(
    keys: List<KeyboardKey>,
    controller: KeyboardController,
    modifier: Modifier = Modifier,
    wideKeyIndex: Int? = null,
    fontSize: TextUnit = 12.sp,
) {
    Row(
        modifier = modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        keys.forEachIndexed { index, key ->
            KeyCap(
                key = key,
                controller = controller,
                modifier = Modifier.weight(
                    if (index == wideKeyIndex) WIDE_SPACE_WEIGHT else 1f,
                ),
                fillHeight = true,
                fontSize = fontSize,
            )
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun ModifierKey(
    label: String,
    keyModifier: KeyModifier,
    controller: KeyboardController,
    highlight: Boolean,
    selected: Boolean,
    height: Dp = 40.dp,
    modifier: Modifier = Modifier,
) {
    var pressed by remember { mutableStateOf(false) }
    val scale = rememberPressScale(pressed)
    val tooltipState = rememberTooltipState(isPersistent = true)
    val view = LocalView.current
    val container: Color = when {
        highlight -> MaterialTheme.colorScheme.primary
        selected -> MaterialTheme.colorScheme.secondaryContainer
        else -> MaterialTheme.colorScheme.surfaceVariant
    }
    val content = when {
        highlight -> MaterialTheme.colorScheme.onPrimary
        else -> MaterialTheme.colorScheme.onSurfaceVariant
    }
    LaunchedEffect(pressed) {
        if (pressed) {
            tooltipState.show()
        } else {
            tooltipState.dismiss()
        }
    }
    PressTooltipBox(
        text = label,
        state = tooltipState,
        modifier = modifier,
    ) {
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .height(height)
                .graphicsLayer {
                    scaleX = scale
                    scaleY = scale
                }
                .clip(RoundedCornerShape(7.dp))
                .background(container)
                .pressTint(pressed)
                .pointerInput(keyModifier) {
                    detectTapGestures(
                        onPress = {
                            pressed = true
                            view.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
                            try {
                                tryAwaitRelease()
                            } finally {
                                pressed = false
                            }
                        },
                        onTap = { controller.toggleModifier(keyModifier) },
                        onLongPress = { controller.lockModifier(keyModifier) },
                    )
                },
            contentAlignment = Alignment.Center,
        ) {
            Text(
                text = label,
                color = content,
                fontWeight = FontWeight.SemiBold,
                fontSize = 12.sp,
                maxLines = 1,
            )
        }
    }
}
