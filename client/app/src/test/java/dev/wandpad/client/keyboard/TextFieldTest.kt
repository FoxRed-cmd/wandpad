package dev.wandpad.client.keyboard

import dev.wandpad.client.protocol.Protocol
import dev.wandpad.client.protocol.Text
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The pure text-field model: one Send, one `text` Command, live warning. */
class TextFieldTest {
    private fun oneFrame(result: TextSend): String {
        val sent = result as TextSend.Send
        return Protocol.encode(Text(sent.text))
    }

    private fun fields(frame: String) =
        Json.parseToJsonElement(frame).jsonObject

    @Test
    fun oneSendProducesExactlyOneTextCommandWithMultilineContent() {
        val field = TextFieldState(draft = "Привет, мир! 🎉\nвторая строка")

        val (after, result) = field.submit()
        val json = fields(oneFrame(result))

        assertEquals("text", json.getValue("t").jsonPrimitive.content)
        assertEquals(
            "Привет, мир! 🎉\nвторая строка",
            json.getValue("text").jsonPrimitive.content,
        )
        assertEquals("a sent draft is cleared", "", after.draft)
        assertTrue(
            "a second Send on the cleared field emits nothing",
            after.submit().second == TextSend.Nothing,
        )
    }

    @Test
    fun blankOrWhitespaceOnlyDraftsAreNotSent() {
        assertTrue(TextFieldState().submit().second == TextSend.Nothing)
        assertTrue(
            "a Send with no visible text must not open a Command on the Host",
            TextFieldState(draft = "  \n\t").submit().second == TextSend.Nothing,
        )
    }

    @Test
    fun textLongerThanTheHostLimitIsRejectedWithTheCodePointCount() {
        val emoji = "🎉".repeat(MAX_TEXT_CODE_POINTS + 1)

        val (after, result) = emoji.let { TextFieldState(draft = it).submit() }

        assertTrue(result == TextSend.TooLong)
        assertEquals("the rejected draft stays editable", emoji, after.draft)
        assertTrue(after.error == TextFieldError.TooLong(MAX_TEXT_CODE_POINTS + 1))
    }

    @Test
    fun theTextLimitIsTheHostProtocolLimit() {
        // docs/spec.md section 5 and host/src/session.rs::MAX_TEXT_CHARS.
        assertEquals(1024, MAX_TEXT_CODE_POINTS)
    }

    @Test
    fun aDraftExactlyAtTheLimitIsAccepted() {
        val atLimit = "a".repeat(MAX_TEXT_CODE_POINTS)

        val (_, result) = TextFieldState(draft = atLimit).submit()

        assertTrue(result == TextSend.Send(atLimit))
    }

    @Test
    fun theDegradedWarningFollowsTheLiveTextFullValue() {
        val native = TextFieldState()
        assertFalse(native.degradedWarning)
        assertTrue(native.textFull)

        val degraded = native.capabilityChanged(false)
        assertTrue(degraded.degradedWarning)
        assertFalse(
            "a live text_full=true message clears the warning",
            degraded.capabilityChanged(true).degradedWarning,
        )
    }

    @Test
    fun aHostFailureIsVisibleUntilTheUserEdits() {
        val failed = TextFieldState().hostFailed("text is 1100 characters; the limit is 1024")

        assertTrue(
            failed.error == TextFieldError.Host("text is 1100 characters; the limit is 1024"),
        )
        assertNull(failed.edit("short").error)
    }

    @Test
    fun aHostFailureIsRetiredByAStateChangeButALocalLimitIsNot() {
        val hostFailure = TextFieldState().hostFailed("the Host lost the text grant")
        assertNull(
            "a text_full flip is a new state",
            hostFailure.capabilityChanged(true).error,
        )

        val tooLong = TextFieldState(draft = "x".repeat(MAX_TEXT_CODE_POINTS + 1))
            .submit().first
        assertTrue(
            "a draft-local error still describes the draft",
            tooLong.capabilityChanged(true).error is TextFieldError.TooLong,
        )
        assertNull(hostFailure.errorResolved().error)
        assertTrue(tooLong.errorResolved().error is TextFieldError.TooLong)
    }
}
