package dev.wandpad.client.session

/** The 6-digit manual code shown by the Host (a type name, not a term for the Pairing). */
object PairingCode {
    /** Normalise spaces/hyphens and accept only exactly six decimal digits. */
    fun normalize(input: String): String? {
        val digits = input.filterNot { it.isWhitespace() || it == '-' }
        if (digits.length != LENGTH) {
            return null
        }
        if (digits.any { it !in '0'..'9' }) {
            return null
        }
        return digits
    }

    /** Format six raw digits as `123 456` for display. */
    fun format(code: String): String {
        if (code.length != LENGTH || code.any { it !in '0'..'9' }) {
            return code
        }
        return "${code.substring(0, 3)} ${code.substring(3)}"
    }

    const val LENGTH = 6
}
