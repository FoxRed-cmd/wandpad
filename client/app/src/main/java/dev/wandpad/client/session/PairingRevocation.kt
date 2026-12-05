package dev.wandpad.client.session

/**
 * How the Host tells a Client that its Pairing no longer exists.
 *
 * The Host persists the removal, ends the live Session with the close reason
 * below, and answers a later `auth` with `auth_fail{"unknown pairing"}`. The
 * Client recognises both so it can drop the stored pairing and secret instead
 * of retrying a credential the Host will never accept again.
 */
object PairingRevocation {
    /** Close-frame reason used by the Host when it revokes a live Session. */
    const val HOST_REASON = "pairing revoked"

    /** `auth_fail` reason for a pairing the Host does not know. */
    const val UNKNOWN_PAIRING = "unknown pairing"

    fun isRevocationClose(reason: String): Boolean = reason.trim() == HOST_REASON

    fun isUnknownPairing(authFailReason: String): Boolean =
        authFailReason.trim() == UNKNOWN_PAIRING
}
