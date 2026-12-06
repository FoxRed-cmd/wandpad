package dev.wandpad.client.keyboard

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.wandpad.client.R
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

/**
 * The in-app keyboard panel.
 *
 * KeyModifier taps arm the modifier for the next key; long-pressing a modifier
 * locks it down (which is how Shift+click works on the Pad). Repeatable keys
 * repeat client-side after [KeyboardRepeat.INITIAL_DELAY_MS] as discrete
 * down/up pulses: injected key-downs do not auto-repeat on Windows, and on X11
 * a held XTest key could repeat on its own and double every tick.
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
) {
    val state = controller.state
    Column(
        modifier = modifier
            .verticalScroll(rememberScrollState())
            .padding(horizontal = 8.dp, vertical = 6.dp),
        verticalArrangement = Arrangement.spacedBy(5.dp),
    ) {
        TextComposer(textField, onTextChange, onSend)

        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            LocaleChip("EN", KeyboardLocale.EN, locale, onLocaleChange)
            LocaleChip("РУ", KeyboardLocale.RU, locale, onLocaleChange)
            Spacer(Modifier.weight(1f))
            Text(
                text = stringResource(R.string.keyboard_hint),
                style = MaterialTheme.typography.labelSmall,
                textAlign = TextAlign.End,
            )
        }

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
                    modifier = Modifier.weight(1f),
                )
            }
        }

        for (row in KeyboardLayouts.rows(locale)) {
            KeyRow(row, controller)
        }

        KeyRow(
            keys = listOf(KeyboardLayouts.grave(locale)) + KeyboardLayouts.editingRow(),
            controller = controller,
        )
        KeyRow(listOf(KeyboardLayouts.space), controller = controller)
        KeyRow(KeyboardLayouts.navigationRow(), controller)
        KeyRow(KeyboardLayouts.arrowRow(), controller)
        for (row in KeyboardLayouts.functionRows()) {
            KeyRow(row, controller)
        }
        Spacer(Modifier.height(4.dp))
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
) {
    val error = textField.error
    OutlinedTextField(
        value = textField.draft,
        onValueChange = onTextChange,
        modifier = Modifier.fillMaxWidth(),
        label = { Text(stringResource(R.string.keyboard_text_label)) },
        minLines = 1,
        maxLines = 4,
        isError = error != null,
        supportingText = {
            when (error) {
                is TextFieldError.TooLong -> Text(
                    pluralStringResource(
                        R.plurals.keyboard_text_too_long,
                        error.codePoints,
                        error.codePoints,
                        MAX_TEXT_CODE_POINTS,
                    ),
                )

                is TextFieldError.Host -> Text(
                    stringResource(R.string.keyboard_text_host_error, error.message),
                )

                null -> if (textField.degradedWarning) {
                    Text(stringResource(R.string.keyboard_text_degraded))
                }
            }
        },
    )
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.End,
    ) {
        Button(
            onClick = onSend,
            enabled = textField.draft.isNotBlank(),
        ) {
            Text(stringResource(R.string.keyboard_text_send))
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

@Composable
private fun LocaleChip(
    label: String,
    value: KeyboardLocale,
    selected: KeyboardLocale,
    onLocaleChange: (KeyboardLocale) -> Unit,
) {
    val active = value == selected
    Box(
        modifier = Modifier
            .clip(RoundedCornerShape(8.dp))
            .background(
                if (active) {
                    MaterialTheme.colorScheme.primary
                } else {
                    MaterialTheme.colorScheme.surfaceVariant
                },
            )
            .clickable { onLocaleChange(value) }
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

@Composable
private fun KeyRow(keys: List<KeyboardKey>, controller: KeyboardController) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        for (key in keys) {
            KeyCap(key, controller, Modifier.weight(1f))
        }
    }
}

@Composable
private fun KeyCap(
    key: KeyboardKey,
    controller: KeyboardController,
    modifier: Modifier = Modifier,
) {
    val latest = rememberUpdatedState(key)
    Box(
        modifier = modifier
            .height(42.dp)
            .clip(RoundedCornerShape(7.dp))
            .background(MaterialTheme.colorScheme.surfaceVariant)
            .pointerInput(key.code, key.repeatable) {
                detectTapGestures(
                    onPress = {
                        val current = latest.value
                        controller.press(current)
                        if (current.repeatable) {
                            coroutineScope {
                                val repeating = launch {
                                    delay(KeyboardRepeat.INITIAL_DELAY_MS)
                                    while (isActive) {
                                        controller.repeat(current)
                                        delay(KeyboardRepeat.INTERVAL_MS)
                                    }
                                }
                                try {
                                    tryAwaitRelease()
                                } finally {
                                    repeating.cancel()
                                    controller.release(current.code)
                                }
                            }
                        } else {
                            try {
                                tryAwaitRelease()
                            } finally {
                                controller.release(current.code)
                            }
                        }
                    },
                )
            },
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = key.label,
            fontSize = 12.sp,
            maxLines = 1,
            textAlign = TextAlign.Center,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

@Composable
private fun ModifierKey(
    label: String,
    keyModifier: KeyModifier,
    controller: KeyboardController,
    highlight: Boolean,
    selected: Boolean,
    modifier: Modifier = Modifier,
) {
    val container: Color = when {
        highlight -> MaterialTheme.colorScheme.primary
        selected -> MaterialTheme.colorScheme.secondaryContainer
        else -> MaterialTheme.colorScheme.surfaceVariant
    }
    val content = when {
        highlight -> MaterialTheme.colorScheme.onPrimary
        else -> MaterialTheme.colorScheme.onSurfaceVariant
    }
    Box(
        modifier = modifier
            .height(40.dp)
            .clip(RoundedCornerShape(7.dp))
            .background(container)
            .pointerInput(keyModifier) {
                detectTapGestures(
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
