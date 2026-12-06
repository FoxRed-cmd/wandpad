package dev.wandpad.client.session

import dev.wandpad.client.pad.PadCommand
import dev.wandpad.client.pad.PadGesture
import dev.wandpad.client.protocol.Button
import dev.wandpad.client.protocol.Hello
import dev.wandpad.client.protocol.Key
import dev.wandpad.client.protocol.Message
import dev.wandpad.client.protocol.MouseButton
import dev.wandpad.client.protocol.Move
import dev.wandpad.client.protocol.Protocol
import dev.wandpad.client.protocol.Scroll
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.double
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** The M0 Session's outgoing frames, checked against the shared protocol. */
class SessionMessagesTest {
    private fun fields(message: Message) =
        Json.parseToJsonElement(Protocol.encode(message)).jsonObject

    @Test
    fun aPadMoveBecomesAProtocolMove() {
        val message = PadCommand.Move(3.5f, -1.25f).toMessage()

        assertTrue(message is Move)
        val json = fields(message)
        assertEquals("move", json.getValue("t").jsonPrimitive.content)
        assertEquals(3.5, json.getValue("dx").jsonPrimitive.double, 0.0001)
        assertEquals(-1.25, json.getValue("dy").jsonPrimitive.double, 0.0001)
    }

    @Test
    fun aPadButtonKeepsItsButtonAndTransition() {
        val message = PadCommand.Button(MouseButton.RIGHT, down = true).toMessage()

        assertTrue(message is Button)
        val json = fields(message)
        assertEquals("right", json.getValue("b").jsonPrimitive.content)
        assertEquals("true", json.getValue("down").jsonPrimitive.content)
    }

    @Test
    fun aPadScrollKeepsItsDirectionAndFinishFlag() {
        val message = PadCommand.Scroll(0.5f, -2f, finish = true).toMessage()

        assertTrue(message is Scroll)
        val json = fields(message)
        assertEquals(0.5, json.getValue("dx").jsonPrimitive.double, 0.0001)
        assertEquals(-2.0, json.getValue("dy").jsonPrimitive.double, 0.0001)
        assertEquals("true", json.getValue("finish").jsonPrimitive.content)
    }

    @Test
    fun aPadKeyBecomesAProtocolKeyTransition() {
        val message = PadCommand.Key(PadGesture.KEY_LEFTCTRL, down = true).toMessage()

        assertTrue(message is Key)
        val json = fields(message)
        assertEquals("key", json.getValue("t").jsonPrimitive.content)
        assertEquals("29", json.getValue("code").jsonPrimitive.content)
        assertEquals("true", json.getValue("down").jsonPrimitive.content)
    }

    @Test
    fun aTakeoverRequestIsAProtocolTakeover() {
        val json = fields(takeoverMessage())

        assertEquals("takeover", json.getValue("t").jsonPrimitive.content)
        assertEquals("true", json.getValue("request").jsonPrimitive.content)
    }

    @Test
    fun busyAndEvictedCarryATypedCodeAlongsideTheDisplayReason() {
        val busy = Protocol.decode(
            """{"t":"busy","reason":"the Host is in use","reason_code":"waiting"}""",
        ) as dev.wandpad.client.protocol.Busy
        assertEquals("the Host is in use", busy.reason)
        assertEquals(dev.wandpad.client.protocol.BusyReason.WAITING, busy.reasonCode)

        val evicted = Protocol.decode(
            """{"t":"evicted","reason":"taken over by Pixel","reason_code":"takeover"}""",
        ) as dev.wandpad.client.protocol.Evicted
        assertEquals("taken over by Pixel", evicted.reason)
        assertEquals(
            dev.wandpad.client.protocol.EvictionReason.TAKEOVER,
            evicted.reasonCode,
        )
    }

    @Test
    fun helloAnnouncesProtocolOneAndAndroid() {
        val hello = helloMessage(clientName = "Pixel", version = "0.1.0")

        assertTrue(hello is Hello)
        val json = fields(hello)
        assertEquals("1", json.getValue("proto").jsonPrimitive.content)
        assertEquals("Pixel", json.getValue("client_name").jsonPrimitive.content)
        assertEquals("android", json.getValue("platform").jsonPrimitive.content)
        assertEquals("hello", json.getValue("t").jsonPrimitive.content)
    }
}
