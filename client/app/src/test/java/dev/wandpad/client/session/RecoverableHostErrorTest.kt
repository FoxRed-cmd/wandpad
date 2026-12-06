package dev.wandpad.client.session

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** Recoverable Host errors go to the surface that can fix them. */
class RecoverableHostErrorTest {
    @Test
    fun aTooLongTextGoesToTheTextField() {
        assertEquals(
            RecoverableHostError.Text("text is 1100 characters; the limit is 1024"),
            RecoverableHostError.classify(
                "text_too_long",
                "text is 1100 characters; the limit is 1024",
            ),
        )
    }

    @Test
    fun aFailedKeyOrButtonIsNotBlamedOnTheTextDraft() {
        assertEquals(
            RecoverableHostError.Input(
                "evdev key code 30 has no X11 mapping; keyboard injection is disabled",
            ),
            RecoverableHostError.classify(
                "injection_failed",
                "evdev key code 30 has no X11 mapping; keyboard injection is disabled",
            ),
        )
    }

    @Test
    fun anyOtherErrorStillEndsTheSession() {
        assertNull(RecoverableHostError.classify("capability_denied", "no keyboard"))
        assertNull(RecoverableHostError.classify("bad_message", "not json"))
    }
}
