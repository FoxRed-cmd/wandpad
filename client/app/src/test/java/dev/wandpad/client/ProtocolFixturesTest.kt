package dev.wandpad.client

import java.io.File
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Test

/**
 * The Client side of the shared protocol fixtures in `protocol/`.
 *
 * The fixtures directory is passed in by Gradle as the `wandpad.fixtures`
 * system property so the same files are tested by both sides.
 */
class ProtocolFixturesTest {
    private val fixtures: File =
        File(checkNotNull(System.getProperty("wandpad.fixtures")) { "wandpad.fixtures is not set" })

    private val fixtureFiles: List<File> =
        fixtures.listFiles { file -> file.extension == "json" }.orEmpty().sortedBy(File::getName)

    private fun messageType(file: File): String =
        Json.parseToJsonElement(file.readText()).jsonObject.getValue("t").jsonPrimitive.content

    private fun indexedMessageTypes(): Set<String> {
        val index = Json
            .parseToJsonElement(File(fixtures.parentFile, "messages.json").readText())
            .jsonObject
        return index.getValue("messages").jsonArray
            .map { it.jsonPrimitive.content }
            .toSet()
    }

    @Test
    fun everyFixtureIsNamedAfterItsMessageType() {
        assertFalse("no protocol fixtures found in $fixtures", fixtureFiles.isEmpty())

        for (file in fixtureFiles) {
            assertEquals("${messageType(file)}.json", file.name)
        }
    }

    @Test
    fun fixturesCoverExactlyTheIndexedMessageTypes() {
        assertEquals(indexedMessageTypes(), fixtureFiles.map(::messageType).toSet())
    }

    @Test
    fun helloFixtureCarriesTheCurrentProtocolVersion() {
        val hello = Json.parseToJsonElement(File(fixtures, "hello.json").readText()).jsonObject

        assertEquals("hello", hello.getValue("t").jsonPrimitive.content)
        assertEquals("1", hello.getValue("proto").jsonPrimitive.content)
    }
}
