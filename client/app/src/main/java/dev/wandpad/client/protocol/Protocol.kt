package dev.wandpad.client.protocol

import kotlinx.serialization.SerializationException
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive

/** The protocol major version this build speaks. */
const val PROTO_VERSION: Int = 1

/** A decoding failure. Malformed input never panics. */
sealed class ProtocolError(message: String, cause: Throwable? = null) : Exception(message, cause) {
    /** The frame was not the expected JSON envelope, or a known message had the wrong shape. */
    class MalformedEnvelope(message: String, cause: Throwable? = null) :
        ProtocolError(message, cause)

    /** The envelope named a message type this build does not implement. */
    class UnknownMessageType(val type: String) : ProtocolError("unknown message type: $type")

    /** The wire `error` message to send to the peer for this failure. */
    fun toMessage(): ErrorMessage = when (this) {
        is MalformedEnvelope -> ErrorMessage(
            code = "bad_message",
            message = "malformed envelope: ${this.message}",
        )

        is UnknownMessageType -> ErrorMessage(
            code = "unknown_type",
            message = "unknown message type: $type",
        )
    }
}

/**
 * What the transport must do after the protocol boundary rejects a frame.
 */
enum class CloseDecision {
    /** Send the accompanying `error` frame, then close the connection. */
    AFTER_ERROR,
}

/**
 * A rejected frame as the protocol boundary reports it: the wire `error` to
 * send and the explicit decision to close the connection afterwards.
 *
 * The protocol layer only makes the decision; the transport performs the send
 * and the close.
 */
data class Rejection(
    /** The wire `error` frame to send to the peer. */
    val error: ErrorMessage,
    /** The transport must send [error] and then close. */
    val close: CloseDecision,
)

/** Turn a decode failure into the wire `error` and a close decision. */
fun ProtocolError.toRejection(): Rejection = Rejection(
    error = toMessage(),
    close = CloseDecision.AFTER_ERROR,
)

/** Turn a version mismatch into an "update Wandpad" `error` and a close decision. */
fun Negotiation.Mismatch.toRejection(): Rejection = Rejection(
    error = ErrorMessage(code = "version_mismatch", message = reason),
    close = CloseDecision.AFTER_ERROR,
)

/**
 * Typed encode/decode for protocol 1 frames.
 *
 * Unknown fields are ignored so newer peers can add data without breaking
 * older parsers. Unknown message types and malformed envelopes raise a
 * [ProtocolError] instead of returning a half-parsed message.
 */
object Protocol {
    /** Every message type in protocol 1, matching `protocol/messages.json`. */
    val messageTypes: Set<String> = setOf(
        "auth",
        "auth_fail",
        "auth_ok",
        "busy",
        "button",
        "bye",
        "challenge",
        "error",
        "evicted",
        "hello",
        "hello_ok",
        "key",
        "media",
        "move",
        "pair",
        "pair_result",
        "ping",
        "pong",
        "scroll",
        "takeover",
        "text",
        "text_full",
    )

    private val json = Json {
        ignoreUnknownKeys = true
        classDiscriminator = "t"
        explicitNulls = false
    }

    /** Encode one message as a JSON text frame. */
    fun encode(message: Message): String = json.encodeToString(message)

    /** Decode one JSON text frame into a typed message. */
    fun decode(frame: String): Message {
        val element = try {
            Json.parseToJsonElement(frame)
        } catch (error: Exception) {
            throw ProtocolError.MalformedEnvelope(
                error.message ?: "envelope is not valid JSON",
                error,
            )
        }

        val envelope = element as? JsonObject
            ?: throw ProtocolError.MalformedEnvelope("envelope is not a JSON object")
        val typeElement = envelope["t"] as? JsonPrimitive
        if (typeElement == null || !typeElement.isString) {
            throw ProtocolError.MalformedEnvelope("envelope has no string `t`")
        }
        val type = typeElement.content
        if (type !in messageTypes) {
            throw ProtocolError.UnknownMessageType(type)
        }

        return try {
            json.decodeFromString(Message.serializer(), frame)
        } catch (error: SerializationException) {
            throw ProtocolError.MalformedEnvelope(
                error.message ?: "invalid $type message",
                error,
            )
        } catch (error: IllegalArgumentException) {
            throw ProtocolError.MalformedEnvelope(
                error.message ?: "invalid $type message",
                error,
            )
        }
    }
}
