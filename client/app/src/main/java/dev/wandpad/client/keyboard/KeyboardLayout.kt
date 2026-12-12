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
        KeyboardKey(code = KeyCode(code), label = label, repeatable = repeatable)

    /** Codes shared by both layouts, in the order the labels appear. */
    private val numberCodes = listOf(2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13)
    private val numberLabels = listOf("1", "2", "3", "4", "5", "6", "7", "8", "9", "0", "-", "=")
    private val topCodes = listOf(16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27)
    private val homeCodes = listOf(30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40)
    private val bottomCodes = listOf(43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53)

    /** One locale's letter labels for the three letter rows. */
    private class LetterRows(
        val top: List<String>,
        val home: List<String>,
        val bottom: List<String>,
    )

    private val letters = mapOf(
        KeyboardLocale.EN to LetterRows(
            top = listOf("q", "w", "e", "r", "t", "y", "u", "i", "o", "p", "[", "]"),
            home = listOf("a", "s", "d", "f", "g", "h", "j", "k", "l", ";", "'"),
            bottom = listOf("\\", "z", "x", "c", "v", "b", "n", "m", ",", ".", "/"),
        ),
        KeyboardLocale.RU to LetterRows(
            top = listOf("й", "ц", "у", "к", "е", "н", "г", "ш", "щ", "з", "х", "ъ"),
            home = listOf("ф", "ы", "в", "а", "п", "р", "о", "л", "д", "ж", "э"),
            bottom = listOf("\\", "я", "ч", "с", "м", "и", "т", "ь", "б", "ю", "."),
        ),
    )

    private fun row(codes: List<Int>, labels: List<String>): List<KeyboardKey> =
        codes.zip(labels) { code, label -> key(code, label) }

    /**
     * Number row and the three letter rows for [locale].
     *
     * Built once per locale: returning fresh lists on every recomposition made
     * every key row look unstable to Compose, so typing re-ran the whole block.
     */
    private val rowsByLocale: Map<KeyboardLocale, List<List<KeyboardKey>>> =
        KeyboardLocale.entries.associateWith { locale ->
            val table = letters.getValue(locale)
            listOf(
                row(numberCodes, numberLabels),
                row(topCodes, table.top),
                row(homeCodes, table.home),
                row(bottomCodes, table.bottom),
            )
        }

    fun rows(locale: KeyboardLocale): List<List<KeyboardKey>> =
        rowsByLocale.getValue(locale)

    /** The key left of `1`: backtick in EN, ё in RU. */
    fun grave(locale: KeyboardLocale): KeyboardKey = when (locale) {
        KeyboardLocale.EN -> key(41, "`")
        KeyboardLocale.RU -> key(41, "ё")
    }

    val space: KeyboardKey = key(57, "Space")

    /** Esc, Tab, Backspace and Enter. Backspace repeats while held. */
    private val editingKeys: List<KeyboardKey> = listOf(
        key(1, "Esc"),
        key(15, "Tab"),
        key(14, "⌫", repeatable = true),
        key(28, "⏎"),
    )

    fun editingRow(): List<KeyboardKey> = editingKeys

    /**
     * The grave/backtick key, editing keys and Space in one row.
     *
     * Portrait phones have no vertical room for a separate Space row, so the
     * narrow Space cap sits between Tab and Backspace. It keeps its own code
     * and label; only its position changed.
     */
    private val editingWithSpace: Map<KeyboardLocale, List<KeyboardKey>> =
        KeyboardLocale.entries.associateWith { locale ->
            listOf(grave(locale), editingKeys[0], editingKeys[1], space, editingKeys[2], editingKeys[3])
        }

    fun editingRowWithSpace(locale: KeyboardLocale): List<KeyboardKey> =
        editingWithSpace.getValue(locale)

    /** The space cap's index inside [editingRowWithSpace]. */
    const val SPACE_INDEX_IN_EDITING_ROW = 3

    /** Home/End/PgUp/PgDn/Insert/Delete. Delete repeats while held. */
    private val navigationKeys: List<KeyboardKey> = listOf(
        key(102, "Home"),
        key(107, "End"),
        key(104, "PgUp"),
        key(109, "PgDn"),
        key(110, "Ins"),
        key(111, "Del", repeatable = true),
    )

    fun navigationRow(): List<KeyboardKey> = navigationKeys

    /** Left, Up, Down, Right; all repeat while held. */
    private val arrowKeys: List<KeyboardKey> = listOf(
        key(105, "←", repeatable = true),
        key(103, "↑", repeatable = true),
        key(108, "↓", repeatable = true),
        key(106, "→", repeatable = true),
    )

    fun arrowRow(): List<KeyboardKey> = arrowKeys

    /** F1–F12 in two rows of six; all repeat while held. */
    private val functionKeyRows: List<List<KeyboardKey>> = listOf(59, 60, 61, 62, 63, 64, 65, 66, 67, 68, 87, 88)
        .mapIndexed { index, code -> key(code, "F${index + 1}", repeatable = true) }
        .chunked(6)

    fun functionRows(): List<List<KeyboardKey>> = functionKeyRows
}
