package dev.wandpad.client.protocol

import java.io.File
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** The typed Client side of the shared protocol contract in `protocol/`. */
class ProtocolContractTest {
    private val fixtures: File =
        File(checkNotNull(System.getProperty("wandpad.fixtures")) { "wandpad.fixtures is not set" })

    private val fixtureFiles: List<File> =
        fixtures.listFiles { file -> file.extension == "json" }.orEmpty().sortedBy(File::getName)

    private fun indexedMessageTypes(): Set<String> {
        val index = Json
            .parseToJsonElement(File(fixtures.parentFile, "messages.json").readText())
            .jsonObject
        return index.getValue("messages").jsonArray.map { it.jsonPrimitive.content }.toSet()
    }

    @Test
    fun typedMessageTypesMatchTheSharedIndex() {
        assertEquals(indexedMessageTypes(), Protocol.messageTypes)
    }

    @Test
    fun everyFixtureRoundTripsThroughTypedMessages() {
        for (file in fixtureFiles) {
            val original = Json.parseToJsonElement(file.readText()).jsonObject
            val message = Protocol.decode(file.readText())
            val encoded = Protocol.encode(message)
            val encodedValue = Json.parseToJsonElement(encoded).jsonObject

            assertEquals("${file.name} round-trips unchanged", original, encodedValue)
            assertEquals("${file.name} decodes stably", message, Protocol.decode(encoded))
            assertEquals(
                "${file.name} keeps its type",
                original.getValue("t").jsonPrimitive.content,
                message.type,
            )
        }
    }

    @Test
    fun helloOkCarriesTheHostCapabilitiesThatGatePinch() {
        val helloOk = Protocol.decode(File(fixtures, "hello_ok.json").readText()) as HelloOk

        assertEquals(
            setOf(Capability.MOUSE, Capability.KEYBOARD, Capability.MEDIA),
            helloOk.capabilities?.toSet(),
        )
    }

    @Test
    fun textFullUpdatesCarryTheLiveCapability() {
        val revoked = Protocol.decode(File(fixtures, "text_full.json").readText())
        assertTrue("expected TextFull, got $revoked", revoked is TextFull)
        assertEquals(false, (revoked as TextFull).v)

        val granted = Protocol.decode("""{"t":"text_full","v":true}""") as TextFull
        assertEquals(true, granted.v)
    }

    @Test
    fun theMediaFixtureDecodesAsPlayPauseAndEveryActionRoundTrips() {
        val fixture = Protocol.decode(File(fixtures, "media.json").readText())
        assertEquals(Media(MediaAction.PLAY_PAUSE), fixture)

        for ((action, wire) in listOf(
            MediaAction.PLAY_PAUSE to "play_pause",
            MediaAction.NEXT to "next",
            MediaAction.PREV to "prev",
            MediaAction.VOLUME_UP to "volume_up",
            MediaAction.VOLUME_DOWN to "volume_down",
            MediaAction.MUTE to "mute",
        )) {
            val frame = Protocol.encode(Media(action))
            assertEquals("""{"t":"media","action":"$wire"}""", frame)
            assertEquals(Media(action), Protocol.decode(frame))
        }
    }

    @Test
    fun helloNegotiatesProtocolVersionOne() {
        val hello = Protocol.decode(File(fixtures, "hello.json").readText()) as Hello

        assertEquals(ProtocolVersion.CURRENT, hello.proto)
        assertEquals(Negotiation.Compatible, ProtocolVersion.negotiate(hello.proto))
    }

    @Test
    fun aDifferentMajorAsksTheUserToUpdateWandpad() {
        val mismatch = ProtocolVersion.negotiate(ProtocolVersion.CURRENT + 1)

        assertTrue("expected a mismatch, got $mismatch", mismatch is Negotiation.Mismatch)
        mismatch as Negotiation.Mismatch
        assertEquals(ProtocolVersion.CURRENT, mismatch.ours)
        assertEquals(ProtocolVersion.CURRENT + 1, mismatch.theirs)
        assertTrue(
            "reason was: ${mismatch.reason}",
            mismatch.reason.contains("update Wandpad"),
        )
        assertTrue(
            "reason was: ${mismatch.reason}",
            mismatch.reason.contains((ProtocolVersion.CURRENT + 1).toString()),
        )
        assertTrue(
            "reason was: ${mismatch.reason}",
            mismatch.reason.contains(ProtocolVersion.CURRENT.toString()),
        )
    }

    @Test
    fun unknownMessageTypesProduceATypedErrorWithoutPanicking() {
        val error = runCatching {
            Protocol.decode("""{"t":"hologram","beam":true}""")
        }.exceptionOrNull()

        assertTrue("expected ProtocolError, got $error", error is ProtocolError.UnknownMessageType)
        assertEquals("hologram", (error as ProtocolError.UnknownMessageType).type)
    }

    @Test
    fun malformedEnvelopesProduceATypedErrorWithoutPanicking() {
        val malformed = listOf(
            "",
            "not json",
            "[]",
            "null",
            "{}",
            """{"t":42}""",
            """{"t":"move"}""",
            """{"t":"move","dx":"left","dy":0}""",
            """{"t":"button","b":"thumbs","down":true}""",
        )

        for (frame in malformed) {
            val error = runCatching { Protocol.decode(frame) }.exceptionOrNull()
            assertTrue(
                "$frame produced $error",
                error is ProtocolError.MalformedEnvelope,
            )
        }
    }

    @Test
    fun protocolFailuresProduceValidErrorMessages() {
        val failures = listOf(
            runCatching { Protocol.decode("""{"t":"hologram"}""") }.exceptionOrNull(),
            runCatching { Protocol.decode("""{"t":"move"}""") }.exceptionOrNull(),
            runCatching { Protocol.decode("not json") }.exceptionOrNull(),
        )

        for (failure in failures) {
            val error = (failure as ProtocolError).toMessage()
            assertTrue("error code must not be empty", error.code.isNotEmpty())
            assertTrue("error message must not be empty", error.message.isNotEmpty())

            val frame = Protocol.encode(error)
            assertTrue(
                "error message decodes back: $frame",
                Protocol.decode(frame) is ErrorMessage,
            )
        }
    }

    @Test
    fun rejectedDecodeFailuresProduceAnErrorAndACloseDecision() {
        val failures = listOf(
            runCatching { Protocol.decode("""{"t":"hologram","beam":true}""") }.exceptionOrNull(),
            runCatching { Protocol.decode("""{"t":"move"}""") }.exceptionOrNull(),
            runCatching { Protocol.decode("not json") }.exceptionOrNull(),
        )

        for (failure in failures) {
            val rejection = (failure as ProtocolError).toRejection()

            assertEquals(CloseDecision.AFTER_ERROR, rejection.close)
            assertTrue("error code must not be empty", rejection.error.code.isNotEmpty())
            assertTrue("error message must not be empty", rejection.error.message.isNotEmpty())
            assertTrue(
                "error message decodes back",
                Protocol.decode(Protocol.encode(rejection.error)) is ErrorMessage,
            )
        }
    }

    @Test
    fun rejectedVersionMismatchProducesAnUpdateWandpadErrorAndACloseDecision() {
        val mismatch = ProtocolVersion.negotiate(ProtocolVersion.CURRENT + 1) as Negotiation.Mismatch
        val rejection = mismatch.toRejection()

        assertEquals(CloseDecision.AFTER_ERROR, rejection.close)
        assertEquals("version_mismatch", rejection.error.code)
        assertTrue(
            "error was: ${rejection.error.message}",
            rejection.error.message.contains("update Wandpad"),
        )
        assertTrue(
            "error was: ${rejection.error.message}",
            rejection.error.message.contains((ProtocolVersion.CURRENT + 1).toString()),
        )
        assertTrue(
            "error message decodes back",
            Protocol.decode(Protocol.encode(rejection.error)) is ErrorMessage,
        )
    }

    @Test
    fun unknownFieldsAreIgnoredSoNewFieldsDoNotBreakOldParsers() {
        val frame = """
            {
              "t": "hello",
              "proto": 1,
              "client_name": "Pixel 9",
              "version": "0.1.0",
              "platform": "android",
              "future_field": {"nested": ["anything"]}
            }
        """.trimIndent()

        val message = Protocol.decode(frame)

        assertTrue("expected Hello, got $message", message is Hello)
        assertEquals("hello", message.type)
    }

    @Test
    fun protocolMessagesAreDistinctTypes() {
        val hello = Protocol.decode(File(fixtures, "hello.json").readText())
        val move = Protocol.decode(File(fixtures, "move.json").readText())

        assertNotEquals(hello, move)
        assertNotEquals(hello.type, move.type)
    }

    @Test
    fun jsonRoundTripsPreserveUnicodeText() {
        val text = Protocol.decode(File(fixtures, "text.json").readText()) as Text

        assertTrue("fixture should carry non-ASCII text", text.text.any { it.code > 0x7f })
        val encoded: JsonObject = Json.parseToJsonElement(Protocol.encode(text)).jsonObject
        assertEquals(text.text, encoded.getValue("text").jsonPrimitive.content)
    }
}
