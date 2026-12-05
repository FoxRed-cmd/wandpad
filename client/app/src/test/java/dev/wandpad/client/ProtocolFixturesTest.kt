package dev.wandpad.client

import java.io.File
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * The Client side of the shared protocol fixtures in `protocol/fixtures`.
 *
 * The directory is passed in by Gradle as the `wandpad.fixtures` system
 * property so the same files are tested by both sides.
 */
class ProtocolFixturesTest {
    private val fixtures: File =
        File(checkNotNull(System.getProperty("wandpad.fixtures")) { "wandpad.fixtures is not set" })

    @Test
    fun everyFixtureCarriesAMessageType() {
        val files = fixtures.listFiles { file -> file.extension == "json" }.orEmpty()
        assertFalse("no protocol fixtures found in $fixtures", files.isEmpty())

        for (file in files) {
            val message = Json.parseToJsonElement(file.readText()).jsonObject
            val type = message["t"]?.jsonPrimitive?.content.orEmpty()
            assertTrue("${file.name} must have a non-empty string `t`", type.isNotEmpty())
        }
    }

    @Test
    fun helloFixtureCarriesTheCurrentProtocolVersion() {
        val hello = Json.parseToJsonElement(File(fixtures, "hello.json").readText()).jsonObject

        assertEquals("hello", hello.getValue("t").jsonPrimitive.content)
        assertEquals("1", hello.getValue("proto").jsonPrimitive.content)
    }
}
