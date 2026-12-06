package dev.wandpad.client.keyboard

/**
 * The Host's per-Command text limit (`docs/spec.md` section 5).
 *
 * It counts Unicode code points, not UTF-16 units, so an emoji is one
 * character and a draft is judged exactly the way the Host judges it. The Host
 * constant is `session::MAX_TEXT_CHARS` (1024); protocol 1 has no shared
 * fixture for the limit, so the two comments point at each other. Keep them
 * equal.
 */
const val MAX_TEXT_CODE_POINTS = 1024

/** What one Send produced: at most one `text` Command. */
sealed interface TextSend {
    /** Nothing to send: the draft was blank. */
    data object Nothing : TextSend

    /** The whole draft goes out as one `text` Command. */
    data class Send(val text: String) : TextSend

    /**
     * The draft exceeds [MAX_TEXT_CODE_POINTS]; nothing was sent. The count
     * lives once, in [TextFieldError.TooLong].
     */
    data object TooLong : TextSend
}

/** A visible failure in the text field. */
sealed interface TextFieldError {
    /** The draft is too long; the Host would reject it with `text_too_long`. */
    data class TooLong(val codePoints: Int) : TextFieldError

    /** The Host rejected the `text` Command (for example `text_too_long`). */
    data class Host(val message: String) : TextFieldError
}

/**
 * Pure state of the Client's text field.
 *
 * `textFull` is the Host's live capability: false means only layout-mapped
 * keycodes are available, so mixed scripts and emoji may not arrive. A Send
 * takes the whole draft as one `text` Command; there is no per-keystroke
 * streaming in v1. Keeping this away from Compose is what lets the Send,
 * limit and warning behaviour be unit-tested.
 */
data class TextFieldState(
    val draft: String = "",
    val textFull: Boolean = true,
    val error: TextFieldError? = null,
) {
    /** The Host's degraded-mode warning: only its layout is available. */
    val degradedWarning: Boolean get() = !textFull

    /** The user typed or pasted; an old error no longer describes the draft. */
    fun edit(value: String): TextFieldState = copy(draft = value, error = null)

    /**
     * A live `text_full` value arrived from the Host. A capability change
     * retires a Host error raised by the previous state; a local TooLong
     * still describes the draft and stays.
     */
    fun capabilityChanged(full: Boolean): TextFieldState = copy(
        textFull = full,
        error = if (error is TextFieldError.Host) null else error,
    )

    /** The Host reported a text failure for this Session. */
    fun hostFailed(message: String): TextFieldState =
        copy(error = TextFieldError.Host(message))

    /**
     * The Host's text failure no longer applies (a new Session state or a
     * capability update). Local draft validation is left alone.
     */
    fun errorResolved(): TextFieldState =
        if (error is TextFieldError.Host) copy(error = null) else this

    /**
     * One Send. Returns the cleared state and at most one Command.
     *
     * A blank draft and an over-limit draft send nothing; the latter keeps
     * the text so the user can shorten it instead of losing it.
     */
    fun submit(): Pair<TextFieldState, TextSend> {
        val codePoints = draft.codePointCount()
        return when {
            draft.isBlank() -> this to TextSend.Nothing
            codePoints > MAX_TEXT_CODE_POINTS -> {
                copy(error = TextFieldError.TooLong(codePoints)) to TextSend.TooLong
            }
            else -> copy(draft = "", error = null) to TextSend.Send(draft)
        }
    }
}

/** Count Unicode code points the way the Host counts `char`s. */
fun String.codePointCount(): Int = codePointCount(0, length)
