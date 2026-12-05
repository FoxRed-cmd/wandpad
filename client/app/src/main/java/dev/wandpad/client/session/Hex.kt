package dev.wandpad.client.session

/** Lower-case hex helpers shared by fingerprints, pairing secrets and HMAC tags. */
internal object Hex {
    /** Decode an even-length hex string, or null when it is malformed. */
    fun decode(text: String): ByteArray? {
        val trimmed = text.trim()
        if (trimmed.length % 2 != 0) {
            return null
        }
        if (trimmed.any { it.digitToIntOrNull(16) == null }) {
            return null
        }
        return ByteArray(trimmed.length / 2) { index ->
            trimmed.substring(index * 2, index * 2 + 2).toInt(16).toByte()
        }
    }

    /** Lower-case hex, two digits per byte. */
    fun encode(bytes: ByteArray): String =
        buildString(bytes.size * 2) {
            for (byte in bytes) {
                val value = byte.toInt() and 0xFF
                append(HEX_DIGITS[value ushr 4])
                append(HEX_DIGITS[value and 0x0F])
            }
        }

    private const val HEX_DIGITS = "0123456789abcdef"
}
