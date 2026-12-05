package dev.wandpad.client.keyboard

import dev.wandpad.client.protocol.Key
import dev.wandpad.client.protocol.Message

/**
 * One explicit evdev key transition sent to the Host.
 *
 * Modifiers are ordinary transitions, not a bitmask on another Command: a
 * chord is exactly the ordered down/up stream a physical keyboard produces.
 */
data class KeyTransition(val code: Int, val down: Boolean) {
    fun toMessage(): Message = Key(code = code, down = down)
}

/** A modifier the keyboard can arm or lock. Codes are the left-hand evdev keys. */
enum class KeyModifier(val code: Int) {
    CTRL(29),
    ALT(56),
    SHIFT(42),
    WIN(125),
}

/** One key cap: the evdev code it sends, its label and whether holding repeats. */
data class KeyboardKey(
    val code: Int,
    val label: String,
    val repeatable: Boolean = false,
)

/** A held physical key and the temporary modifiers pressed together with it. */
data class HeldKey(val code: Int, val modifiers: List<KeyModifier>)

/** A new state plus the wire transitions that move the Host to it. */
data class KeyboardUpdate(
    val state: KeyboardState,
    val events: List<KeyTransition>,
)

/**
 * Pure keyboard state: sticky and locked modifiers, held keys and release-all.
 *
 * A tap on a modifier arms it for the next key only ([toggleModifier]); a long
 * press locks it down across any number of keys ([lockModifier]). Armed
 * modifiers are pressed around the key, so Ctrl+C is exactly
 * `ctrl-down, c-down, c-up, ctrl-up`. Locked modifiers stay down while Pad
 * clicks happen, which is what makes Shift+click work.
 */
data class KeyboardState(
    val armed: Set<KeyModifier> = emptySet(),
    val locked: Set<KeyModifier> = emptySet(),
    val held: List<HeldKey> = emptyList(),
    val modifierUsers: Map<KeyModifier, Int> = emptyMap(),
) {
    /** Whether the Host currently holds this modifier down. */
    fun isDown(modifier: KeyModifier): Boolean =
        modifier in locked || (modifierUsers[modifier] ?: 0) > 0

    /** Short tap: arm for the next key, disarm, or unlock a locked modifier. */
    fun toggleModifier(modifier: KeyModifier): KeyboardUpdate {
        if (modifier in locked) {
            return unlock(modifier)
        }
        val next = if (modifier in armed) armed - modifier else armed + modifier
        return KeyboardUpdate(copy(armed = next), emptyList())
    }

    /** Long press: hold the modifier down until it is tapped again. */
    fun lockModifier(modifier: KeyModifier): KeyboardUpdate {
        if (modifier in locked) {
            return unlock(modifier)
        }
        val alreadyDown = isDown(modifier)
        val next = copy(armed = armed - modifier, locked = locked + modifier)
        return KeyboardUpdate(
            next,
            if (alreadyDown) emptyList() else listOf(KeyTransition(modifier.code, true)),
        )
    }

    /** Press a key, wrapping it in every armed modifier. */
    fun press(key: KeyboardKey): KeyboardUpdate {
        if (held.any { it.code == key.code }) {
            return KeyboardUpdate(this, emptyList())
        }
        val chord = armed.toList()
        val events = chord
            .filterNot(::isDown)
            .map { KeyTransition(it.code, true) }
            .toMutableList()
        events += KeyTransition(key.code, true)

        val users = modifierUsers.toMutableMap()
        chord.forEach { modifier -> users[modifier] = (users[modifier] ?: 0) + 1 }

        return KeyboardUpdate(
            copy(
                armed = emptySet(),
                held = held + HeldKey(key.code, chord),
                modifierUsers = users,
            ),
            events,
        )
    }

    /** Release a held key and any modifier that only it was using. */
    fun release(code: Int): KeyboardUpdate {
        val index = held.indexOfLast { it.code == code }
        if (index < 0) {
            return KeyboardUpdate(this, emptyList())
        }
        val key = held[index]
        val events = mutableListOf(KeyTransition(code, false))
        val users = modifierUsers.toMutableMap()
        for (modifier in key.modifiers.asReversed()) {
            val remaining = (users[modifier] ?: 1) - 1
            if (remaining <= 0) {
                users.remove(modifier)
                if (modifier !in locked) {
                    events += KeyTransition(modifier.code, false)
                }
            } else {
                users[modifier] = remaining
            }
        }
        val nextHeld = held.toMutableList().apply { removeAt(index) }
        return KeyboardUpdate(copy(held = nextHeld, modifierUsers = users), events)
    }

    /** A client-side repeat tick: release then press the same key again. */
    fun repeat(code: Int): KeyboardUpdate {
        if (held.none { it.code == code }) {
            return KeyboardUpdate(this, emptyList())
        }
        return KeyboardUpdate(
            this,
            listOf(KeyTransition(code, false), KeyTransition(code, true)),
        )
    }

    /**
     * Lift held keys and temporary modifiers while keeping locked modifiers.
     *
     * Switching from the keyboard back to the Pad must not drop a locked
     * Shift (that is what makes Shift+click work), but it also must not leave
     * a held letter stuck down.
     */
    fun releaseTemporary(): KeyboardUpdate {
        if (held.isEmpty() && modifierUsers.isEmpty()) {
            return KeyboardUpdate(this, emptyList())
        }
        val events = mutableListOf<KeyTransition>()
        held.asReversed().forEach { events += KeyTransition(it.code, false) }
        modifierUsers.keys
            .filterNot { it in locked }
            .sortedBy { it.code }
            .forEach { events += KeyTransition(it.code, false) }
        return KeyboardUpdate(
            copy(held = emptyList(), modifierUsers = emptyMap()),
            events,
        )
    }

    /** Lift every key and modifier. Safe to call repeatedly. */
    fun releaseAll(): KeyboardUpdate {
        if (held.isEmpty() && armed.isEmpty() && locked.isEmpty() && modifierUsers.isEmpty()) {
            return KeyboardUpdate(this, emptyList())
        }
        val events = mutableListOf<KeyTransition>()
        held.asReversed().forEach { events += KeyTransition(it.code, false) }
        (modifierUsers.keys + locked)
            .sortedBy { it.code }
            .forEach { events += KeyTransition(it.code, false) }
        return KeyboardUpdate(KeyboardState(), events)
    }

    private fun unlock(modifier: KeyModifier): KeyboardUpdate {
        val stillDown = (modifierUsers[modifier] ?: 0) > 0
        val next = copy(locked = locked - modifier)
        return KeyboardUpdate(
            next,
            if (stillDown) emptyList() else listOf(KeyTransition(modifier.code, false)),
        )
    }
}

/** The hold-to-repeat timings shown to the user and used by the panel. */
object KeyboardRepeat {
    const val INITIAL_DELAY_MS = 400L
    const val INTERVAL_MS = 50L
}
