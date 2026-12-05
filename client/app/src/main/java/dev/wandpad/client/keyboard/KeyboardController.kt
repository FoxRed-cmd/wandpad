package dev.wandpad.client.keyboard

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue

/**
 * Holds the current [KeyboardState] for the UI and forwards transitions.
 *
 * The controller is Compose state, but the state machine itself stays a pure,
 * unit-tested value: the panel only presses, repeats and releases keys.
 */
class KeyboardController(
    private val onEvents: (List<KeyTransition>) -> Unit,
) {
    var state by mutableStateOf(KeyboardState())
        private set

    fun toggleModifier(modifier: KeyModifier) = apply(state.toggleModifier(modifier))

    fun lockModifier(modifier: KeyModifier) = apply(state.lockModifier(modifier))

    fun press(key: KeyboardKey) = apply(if (key.repeatable) state.tap(key) else state.press(key))

    fun repeat(key: KeyboardKey) = apply(state.pulse(key.code))

    fun release(code: KeyCode) = apply(state.release(code))

    /** Leaving the keyboard panel: drop held keys, keep locked modifiers. */
    fun releaseTemporary() = apply(state.releaseTemporary())

    /** Backgrounding, rotation or a lost Session must not leave anything down. */
    fun releaseAll() = apply(state.releaseAll())

    private fun apply(update: KeyboardUpdate) {
        state = update.state
        if (update.events.isNotEmpty()) {
            onEvents(update.events)
        }
    }
}
