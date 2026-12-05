package dev.wandpad.client.protocol

/** The result of comparing protocol majors. */
sealed interface Negotiation {
    /** Both sides speak the same major. */
    data object Compatible : Negotiation

    /** The peer speaks a different major. */
    data class Mismatch(val ours: Int, val theirs: Int) : Negotiation {
        /** A message suitable for showing to the user, then closing the Session. */
        val reason: String
            get() = "incompatible protocol version $theirs (this build speaks $ours); update Wandpad"
    }
}

/** Version-major negotiation for `hello`. A mismatch carries an explicit close decision. */
object ProtocolVersion {
    /** The protocol major version this build speaks. */
    const val CURRENT: Int = PROTO_VERSION

    /** Negotiate the protocol major from a peer's `hello`. */
    fun negotiate(theirs: Int): Negotiation =
        if (theirs == CURRENT) {
            Negotiation.Compatible
        } else {
            Negotiation.Mismatch(ours = CURRENT, theirs = theirs)
        }
}
