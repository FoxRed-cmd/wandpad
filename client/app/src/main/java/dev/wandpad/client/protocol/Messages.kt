package dev.wandpad.client.protocol

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

/** A capability granted to a Pairing (spec section 4). */
@Serializable
enum class Capability {
    @SerialName("mouse")
    MOUSE,

    @SerialName("keyboard")
    KEYBOARD,

    @SerialName("media")
    MEDIA,
}

/** Mouse buttons understood by the `button` Command. */
@Serializable
enum class MouseButton {
    @SerialName("left")
    LEFT,

    @SerialName("right")
    RIGHT,

    @SerialName("middle")
    MIDDLE,
}

/** A media action understood by the `media` Command. */
@Serializable
enum class MediaAction {
    @SerialName("play_pause")
    PLAY_PAUSE,

    @SerialName("next")
    NEXT,

    @SerialName("prev")
    PREV,

    @SerialName("volume_up")
    VOLUME_UP,

    @SerialName("volume_down")
    VOLUME_DOWN,

    @SerialName("mute")
    MUTE,
    ;

    /** The exact `action` wire value, taken from the single `@SerialName` source. */
    val wireName: String get() = MediaAction.serializer().descriptor.getElementName(ordinal)
}

/** One protocol 1 wire message. The JSON discriminator is `t`. */
@Serializable
sealed class Message {
    /** The wire `t` value for this message. */
    abstract val type: String
}

/** C→H: the first frame of a Session, carrying the Client's protocol version. */
@Serializable
@SerialName("hello")
data class Hello(
    val proto: Int,
    @SerialName("client_name") val clientName: String,
    val version: String,
    val platform: String,
) : Message() {
    override val type: String get() = serializer().descriptor.serialName
}

/** H→C: the Host accepted `hello`. */
@Serializable
@SerialName("hello_ok")
data class HelloOk(
    @SerialName("host_name") val hostName: String,
    val version: String,
    @SerialName("text_full") val textFull: Boolean,
    /**
     * What the Host's chosen input backend can inject. Absent from older
     * Hosts; the Client then assumes mouse-only, which disables pinch.
     */
    val capabilities: List<Capability>? = null,
) : Message() {
    override val type: String get() = serializer().descriptor.serialName
}

/** H→C: the Host asks the Client to prove the stored pairing secret. */
@Serializable
@SerialName("challenge")
data class Challenge(
    @SerialName("host_name") val hostName: String,
    val version: String,
    val nonce: String,
    @SerialName("text_full") val textFull: Boolean,
) : Message() {
    override val type: String get() = serializer().descriptor.serialName
}

/** C→H: one-time pairing token from the QR code. */
@Serializable
@SerialName("pair")
data class Pair(
    val token: String,
    @SerialName("client_name") val clientName: String,
) : Message() {
    override val type: String get() = serializer().descriptor.serialName
}

/** H→C: the outcome of a pairing attempt. */
@Serializable
@SerialName("pair_result")
data class PairResult(
    val ok: Boolean,
    @SerialName("pairing_id") val pairingId: String? = null,
    val secret: String? = null,
    val capabilities: List<Capability>? = null,
    val reason: String? = null,
) : Message() {
    override val type: String get() = serializer().descriptor.serialName
}

/** C→H: the Client's HMAC answer to a `challenge`. */
@Serializable
@SerialName("auth")
data class Auth(
    @SerialName("pairing_id") val pairingId: String,
    val mac: String,
) : Message() {
    override val type: String get() = serializer().descriptor.serialName
}

/** H→C: the pairing secret matched. */
@Serializable
@SerialName("auth_ok")
data class AuthOk(
    val capabilities: List<Capability>,
    @SerialName("host_name") val hostName: String,
    @SerialName("text_full") val textFull: Boolean,
) : Message() {
    override val type: String get() = serializer().descriptor.serialName
}

/** H→C: the pairing secret did not match. */
@Serializable
@SerialName("auth_fail")
data class AuthFail(
    val reason: String,
) : Message() {
    override val type: String get() = serializer().descriptor.serialName
}

/** C→H: relative pointer motion. Fractional and negative deltas are expected. */
@Serializable
@SerialName("move")
data class Move(
    val dx: Double,
    val dy: Double,
) : Message() {
    override val type: String get() = serializer().descriptor.serialName
}

/** C→H: a mouse button transition. */
@Serializable
@SerialName("button")
data class Button(
    val b: MouseButton,
    val down: Boolean,
) : Message() {
    override val type: String get() = serializer().descriptor.serialName
}

/** C→H: relative scroll motion. */
@Serializable
@SerialName("scroll")
data class Scroll(
    val dx: Double,
    val dy: Double,
    val finish: Boolean,
) : Message() {
    override val type: String get() = serializer().descriptor.serialName
}

/** C→H: an evdev-style key transition. */
@Serializable
@SerialName("key")
data class Key(
    val code: Int,
    val down: Boolean,
) : Message() {
    override val type: String get() = serializer().descriptor.serialName
}

/** C→H: a UTF-8 string to type on the Host. */
@Serializable
@SerialName("text")
data class Text(
    val text: String,
) : Message() {
    override val type: String get() = serializer().descriptor.serialName
}

/**
 * H→C: the Host's full-text capability changed while the Session is open.
 *
 * `hello_ok` carries the value at handshake time; this keeps the Client
 * truthful when a grant is made, denied, lost or suspended by the lock
 * screen. The field is `v` so the payload stays a single boolean.
 */
@Serializable
@SerialName("text_full")
data class TextFull(
    val v: Boolean,
) : Message() {
    override val type: String get() = serializer().descriptor.serialName
}

/** C→H: a media key press. */
@Serializable
@SerialName("media")
data class Media(
    val action: MediaAction,
) : Message() {
    override val type: String get() = serializer().descriptor.serialName
}

/** C→H: heartbeat request. */
@Serializable
@SerialName("ping")
data class Ping(
    val id: Long,
    val ts: Long,
) : Message() {
    override val type: String get() = serializer().descriptor.serialName
}

/** H→C: heartbeat answer. */
@Serializable
@SerialName("pong")
data class Pong(
    val id: Long,
    val ts: Long,
) : Message() {
    override val type: String get() = serializer().descriptor.serialName
}

/** C→H: ask to take over an occupied Host. */
@Serializable
@SerialName("takeover")
data class Takeover(
    val request: Boolean,
) : Message() {
    override val type: String get() = serializer().descriptor.serialName
}

/** A stable code for why a Session was evicted; `reason` is display text. */
@Serializable
enum class EvictionReason {
    /** Another Client took over after the Host window allowed it. */
    @SerialName("takeover")
    TAKEOVER,

    /** The same Pairing reconnected and superseded its stale Session. */
    @SerialName("reconnected")
    RECONNECTED,
}

/** H→C: another Client took the Session over. */
@Serializable
@SerialName("evicted")
data class Evicted(
    val reason: String,
    @SerialName("reason_code") val reasonCode: EvictionReason,
) : Message() {
    override val type: String get() = serializer().descriptor.serialName
}

/** A stable code for a `busy` answer; `reason` is display text. */
@Serializable
enum class BusyReason {
    /** Another Session owns the Host; a takeover may be requested. */
    @SerialName("in_use")
    IN_USE,

    /** A takeover request is waiting for the Host window. */
    @SerialName("waiting")
    WAITING,

    /** The request was denied, rate-limited or timed out. */
    @SerialName("denied")
    DENIED,
}

/** H→C: the Host already has a Session. */
@Serializable
@SerialName("busy")
data class Busy(
    val reason: String,
    @SerialName("reason_code") val reasonCode: BusyReason,
) : Message() {
    override val type: String get() = serializer().descriptor.serialName
}

/** Either direction: a protocol-level failure. */
@Serializable
@SerialName("error")
data class ErrorMessage(
    val code: String,
    val message: String,
) : Message() {
    override val type: String get() = serializer().descriptor.serialName
}

/** Either direction: an orderly Session end. */
@Serializable
@SerialName("bye")
data class Bye(
    val code: String,
    val message: String,
) : Message() {
    override val type: String get() = serializer().descriptor.serialName
}
