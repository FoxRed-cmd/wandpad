package dev.wandpad.client.keyboard

/** The two in-app layouts. This is a label/layout choice, not the UI locale. */
enum class KeyboardLocale {
    EN,
    RU,
}

/**
 * Pure RU/EN key tables.
 *
 * Codes are physical evdev codes: the Host's own keyboard layout translates
 * them. On a Host configured for Russian, the RU table types Russian; on an
 * English Host the same physical key types the English letter. Switching the
 * table changes both the label and, for punctuation slots, the code (for
 * example EN `/` is 53 while RU `.` is also 53 but RU `ё` is 41 instead of the
 * EN backtick).
 */
object KeyboardLayouts {
    private fun key(code: Int, label: String, repeatable: Boolean = false) =
        KeyboardKey(code = code, label = label, repeatable = repeatable)

    /** Number row, letter rows and the grave/ё key. */
    fun rows(locale: KeyboardLocale): List<List<KeyboardKey>> = listOf(
        listOf(
            key(2, "1"), key(3, "2"), key(4, "3"), key(5, "4"), key(6, "5"),
            key(7, "6"), key(8, "7"), key(9, "8"), key(10, "9"), key(11, "0"),
            key(12, "-"), key(13, "="),
        ),
        when (locale) {
            KeyboardLocale.EN -> listOf(
                key(16, "q"), key(17, "w"), key(18, "e"), key(19, "r"),
                key(20, "t"), key(21, "y"), key(22, "u"), key(23, "i"),
                key(24, "o"), key(25, "p"), key(26, "["), key(27, "]"),
            )

            KeyboardLocale.RU -> listOf(
                key(16, "й"), key(17, "ц"), key(18, "у"), key(19, "к"),
                key(20, "е"), key(21, "н"), key(22, "г"), key(23, "ш"),
                key(24, "щ"), key(25, "з"), key(26, "х"), key(27, "ъ"),
            )
        },
        when (locale) {
            KeyboardLocale.EN -> listOf(
                key(30, "a"), key(31, "s"), key(32, "d"), key(33, "f"),
                key(34, "g"), key(35, "h"), key(36, "j"), key(37, "k"),
                key(38, "l"), key(39, ";"), key(40, "'"),
            )

            KeyboardLocale.RU -> listOf(
                key(30, "ф"), key(31, "ы"), key(32, "в"), key(33, "а"),
                key(34, "п"), key(35, "р"), key(36, "о"), key(37, "л"),
                key(38, "д"), key(39, "ж"), key(40, "э"),
            )
        },
        when (locale) {
            KeyboardLocale.EN -> listOf(
                key(44, "z"), key(45, "x"), key(46, "c"), key(47, "v"),
                key(48, "b"), key(49, "n"), key(50, "m"), key(51, ","),
                key(52, "."), key(53, "/"),
            )

            KeyboardLocale.RU -> listOf(
                key(44, "я"), key(45, "ч"), key(46, "с"), key(47, "м"),
                key(48, "и"), key(49, "т"), key(50, "ь"), key(51, "б"),
                key(52, "ю"), key(53, "."),
            )
        },
    )

    /** The key left of `1`: backtick in EN, ё in RU. */
    fun grave(locale: KeyboardLocale): KeyboardKey = when (locale) {
        KeyboardLocale.EN -> key(41, "`")
        KeyboardLocale.RU -> key(41, "ё")
    }

    val space: KeyboardKey = key(57, "Space")

    /** Esc, Tab, Backspace and Enter. Backspace repeats while held. */
    fun editingRow(): List<KeyboardKey> = listOf(
        key(1, "Esc"),
        key(15, "Tab"),
        key(14, "⌫", repeatable = true),
        key(28, "⏎"),
    )

    /** Home/End/PgUp/PgDn/Insert/Delete. Delete repeats while held. */
    fun navigationRow(): List<KeyboardKey> = listOf(
        key(102, "Home"),
        key(107, "End"),
        key(104, "PgUp"),
        key(109, "PgDn"),
        key(110, "Ins"),
        key(111, "Del", repeatable = true),
    )

    /** Left, Up, Down, Right; all repeat while held. */
    fun arrowRow(): List<KeyboardKey> = listOf(
        key(105, "←", repeatable = true),
        key(103, "↑", repeatable = true),
        key(108, "↓", repeatable = true),
        key(106, "→", repeatable = true),
    )

    /** F1–F12 in two rows of six; all repeat while held. */
    fun functionRows(): List<List<KeyboardKey>> {
        val codes = listOf(59, 60, 61, 62, 63, 64, 65, 66, 67, 68, 87, 88)
        return codes
            .mapIndexed { index, code -> key(code, "F${index + 1}", repeatable = true) }
            .chunked(6)
    }
}
