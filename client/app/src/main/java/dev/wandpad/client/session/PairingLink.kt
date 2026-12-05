package dev.wandpad.client.session

import java.net.URI
import java.net.URLDecoder
import java.nio.charset.StandardCharsets
import java.util.Locale

/** A scanned `wandpad://pair` QR. */
data class PairingOffer(
    val address: HostAddress,
    val fingerprint: Fingerprint,
    val token: String,
    /** The Host's display name from the QR. */
    val hostName: String,
) {
    /** Convert the QR into the request the service handles. */
    fun toRequest(): PairingRequest = PairingRequest(
        address = address,
        token = token,
        fingerprint = fingerprint,
        hostName = hostName,
    )
}

/**
 * A pairing attempt. [fingerprint] is null only for the documented manual
 * path, where the Client has no identity to verify before its first connect.
 */
data class PairingRequest(
    val address: HostAddress,
    val token: String,
    val fingerprint: Fingerprint?,
    val hostName: String,
)

/** Why a scanned link was refused; safe to show verbatim. */
sealed interface PairingLinkResult {
    data class Ok(val offer: PairingOffer) : PairingLinkResult
    data class Invalid(val reason: String) : PairingLinkResult
}

/**
 * Strict parser for the Host's QR link.
 *
 * Required query keys are `host`, `port`, `fp`, `token` and `name`. The scheme
 * and path are fixed; a malformed fingerprint, port, token or name is refused
 * rather than guessed. The parser never connects and never trusts a partial
 * value.
 */
object PairingLink {
    fun parse(raw: String): PairingLinkResult {
        val uri = try {
            URI(raw.trim())
        } catch (_: Exception) {
            return PairingLinkResult.Invalid("The QR is not a valid link.")
        }
        if (!"wandpad".equals(uri.scheme, ignoreCase = true)) {
            return PairingLinkResult.Invalid("The QR is not a Wandpad pairing link.")
        }
        if (!"pair".equals(uri.host ?: uri.rawAuthority, ignoreCase = true) &&
            !"pair".equals(uri.path?.trimStart('/'), ignoreCase = true)
        ) {
            return PairingLinkResult.Invalid("The QR is not a pairing link.")
        }

        val values = try {
            parseQuery(uri.rawQuery)
        } catch (_: Exception) {
            return PairingLinkResult.Invalid("The pairing link has malformed parameters.")
        }
        fun required(key: String): String? = values[key]?.takeIf { it.isNotBlank() }

        val host = required("host")
            ?: return PairingLinkResult.Invalid("The pairing link has no Host address.")
        val port = required("port")
            ?: return PairingLinkResult.Invalid("The pairing link has no port.")
        val fingerprint = required("fp")
            ?: return PairingLinkResult.Invalid("The pairing link has no fingerprint.")
        val token = required("token")
            ?: return PairingLinkResult.Invalid("The pairing link has no token.")
        val name = required("name")
            ?: return PairingLinkResult.Invalid("The pairing link has no Host name.")

        if (port.toIntOrNull() !in 1..65535) {
            return PairingLinkResult.Invalid("The pairing link has an invalid port.")
        }
        if (host.any { it.isWhitespace() } || host.contains('/')) {
            return PairingLinkResult.Invalid("The pairing link has an invalid Host address.")
        }
        val address = HostAddress.parse("$host:$port")
            ?: return PairingLinkResult.Invalid("The pairing link has an invalid Host address.")
        val parsedFingerprint = Fingerprint.parse(fingerprint)
            ?: return PairingLinkResult.Invalid("The pairing link has an invalid fingerprint.")
        val normalisedToken = token.lowercase(Locale.ROOT)
        if (normalisedToken.length != TOKEN_HEX_LENGTH ||
            normalisedToken.any { it.digitToIntOrNull(16) == null }
        ) {
            return PairingLinkResult.Invalid("The pairing link has an invalid token.")
        }
        if (name.length > 64) {
            return PairingLinkResult.Invalid("The Host name in the link is too long.")
        }

        return PairingLinkResult.Ok(
            PairingOffer(
                address = address,
                fingerprint = parsedFingerprint,
                token = normalisedToken,
                hostName = name,
            ),
        )
    }

    private fun parseQuery(rawQuery: String?): Map<String, String> {
        if (rawQuery.isNullOrEmpty()) {
            return emptyMap()
        }
        val values = LinkedHashMap<String, String>()
        for (pair in rawQuery.split('&')) {
            if (pair.isEmpty()) {
                continue
            }
            val separator = pair.indexOf('=')
            if (separator <= 0) {
                throw IllegalArgumentException("a parameter has no value")
            }
            val key = decode(pair.substring(0, separator))
            val value = decode(pair.substring(separator + 1))
            if (values.put(key, value) != null) {
                throw IllegalArgumentException("duplicate parameter $key")
            }
        }
        return values
    }

    private fun decode(value: String): String =
        URLDecoder.decode(value, StandardCharsets.UTF_8.name())

    const val TOKEN_HEX_LENGTH = 32
}
