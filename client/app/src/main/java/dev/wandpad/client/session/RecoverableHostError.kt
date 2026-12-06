package dev.wandpad.client.session

/**
 * A recoverable Host `error` frame, placed where the user can act on it.
 *
 * `text_too_long` belongs to the text field; `injection_failed` is about some
 * other Command (a key, button, scroll or media action) and must never be
 * shown as "the Host could not type the text". Anything else is a protocol
 * error and still ends the Session.
 */
sealed interface RecoverableHostError {
    /** The `text` Command itself was rejected; the text field shows it. */
    data class Text(val message: String) : RecoverableHostError

    /** Another Command failed without ending the Session. */
    data class Input(val message: String) : RecoverableHostError

    companion object {
        const val TEXT_TOO_LONG = "text_too_long"
        const val INJECTION_FAILED = "injection_failed"

        /** `null` means the error is not recoverable and the Session ends. */
        fun classify(code: String, message: String): RecoverableHostError? = when (code) {
            TEXT_TOO_LONG -> Text(message)
            INJECTION_FAILED -> Input(message)
            else -> null
        }
    }
}
