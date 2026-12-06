package dev.wandpad.client.session

import dev.wandpad.client.pad.PadCommand
import dev.wandpad.client.protocol.Button
import dev.wandpad.client.protocol.Hello
import dev.wandpad.client.protocol.Key
import dev.wandpad.client.protocol.Message
import dev.wandpad.client.protocol.Move
import dev.wandpad.client.protocol.PROTO_VERSION
import dev.wandpad.client.protocol.Scroll
import dev.wandpad.client.protocol.Takeover

/** Translate a Pad Command into the wire message that carries it. */
fun PadCommand.toMessage(): Message = when (this) {
    is PadCommand.Move -> Move(dx.toDouble(), dy.toDouble())
    is PadCommand.Button -> Button(b = button, down = down)
    is PadCommand.Scroll -> Scroll(dx.toDouble(), dy.toDouble(), finish = finish)
    is PadCommand.Key -> Key(code = code, down = down)
}

/**
 * Ask the Host window to confirm a takeover after a `busy`.
 *
 * The Host does not act on the request alone: it shows the requester's name
 * and waits for Allow/Deny.
 */
fun takeoverMessage(): Message = Takeover(request = true)

/** The first frame of every M0 Session. */
fun helloMessage(clientName: String, version: String): Message = Hello(
    proto = PROTO_VERSION,
    clientName = clientName,
    version = version,
    platform = "android",
)
