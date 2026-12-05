package dev.wandpad.client.session

import dev.wandpad.client.protocol.Auth
import dev.wandpad.client.protocol.AuthOk
import dev.wandpad.client.protocol.Challenge
import dev.wandpad.client.protocol.Pair
import dev.wandpad.client.protocol.PairResult
import dev.wandpad.client.protocol.Protocol
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class PairingMessagesTest {
    @Test
    fun theAuthFrameUsesTheSpecFieldNames() {
        val encoded = Protocol.encode(
            Auth(pairingId = "pair-1", mac = "ab".repeat(32)),
        )

        assertTrue(encoded.contains("\"t\":\"auth\""))
        assertTrue(encoded.contains("\"pairing_id\":\"pair-1\""))
        assertTrue(encoded.contains("\"mac\":\"${"ab".repeat(32)}\""))
        assertEquals(Auth("pair-1", "ab".repeat(32)), Protocol.decode(encoded))
    }

    @Test
    fun challengeAndPairDecodeFromTheSharedContract() {
        val challenge = Protocol.decode(
            """{"t":"challenge","host_name":"desk","version":"0.1.0","nonce":"n","text_full":true}""",
        ) as Challenge
        assertEquals("desk", challenge.hostName)
        assertEquals("n", challenge.nonce)

        val pair = Protocol.decode(
            """{"t":"pair","token":"0123456789abcdef0123456789abcdef","client_name":"Pixel 9"}""",
        ) as Pair
        assertEquals("Pixel 9", pair.clientName)
    }

    @Test
    fun pairResultAndAuthOkCarryTheStoredCapabilities() {
        val result = Protocol.decode(
            """{"t":"pair_result","ok":true,"pairing_id":"p","secret":"00","capabilities":["mouse","keyboard"]}""",
        ) as PairResult
        assertTrue(result.ok)
        assertEquals(listOf("mouse", "keyboard"), result.capabilities?.map { it.name.lowercase() })

        val ok = Protocol.decode(
            """{"t":"auth_ok","host_name":"desk","text_full":true,"capabilities":["mouse"]}""",
        ) as AuthOk
        assertEquals("desk", ok.hostName)
        assertTrue(ok.textFull)
    }
}
