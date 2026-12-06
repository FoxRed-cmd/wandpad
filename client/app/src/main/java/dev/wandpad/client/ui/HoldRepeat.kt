package dev.wandpad.client.ui

import androidx.compose.foundation.gestures.PressGestureScope
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

/**
 * One press gesture with optional hold-to-repeat, shared by the Keyboard and
 * Media screens.
 *
 * [onPress] runs immediately. When [repeat] is true, [onRepeat] runs after
 * [initialDelayMs] and then every [intervalMs] until the finger lifts or the
 * gesture is cancelled. [onRelease] receives whether the tap completed, so a
 * screen can tell a real tap from a cancelled press. The repeat loop is
 * cancelled before [onRelease] runs, so nothing can fire after the release.
 *
 * The caller owns the timing constants: the two screens repeat at different
 * intervals and must keep their existing feel.
 */
internal suspend fun PressGestureScope.holdRepeat(
    initialDelayMs: Long,
    intervalMs: Long,
    repeat: Boolean,
    onPress: () -> Unit,
    onRepeat: () -> Unit,
    onRelease: (completed: Boolean) -> Unit,
) {
    onPress()
    if (!repeat) {
        var completed = false
        try {
            completed = tryAwaitRelease()
        } finally {
            onRelease(completed)
        }
        return
    }
    coroutineScope {
        val repeating = launch {
            delay(initialDelayMs)
            while (isActive) {
                onRepeat()
                delay(intervalMs)
            }
        }
        var completed = false
        try {
            completed = tryAwaitRelease()
        } finally {
            repeating.cancel()
            onRelease(completed)
        }
    }
}
