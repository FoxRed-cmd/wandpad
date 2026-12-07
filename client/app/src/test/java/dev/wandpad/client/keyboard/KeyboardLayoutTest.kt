package dev.wandpad.client.keyboard

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** RU/EN labels and the evdev codes they send, independent of the Compose UI. */
class KeyboardLayoutTest {
    private fun allKeys(locale: KeyboardLocale): List<KeyboardKey> =
        KeyboardLayouts.rows(locale).flatten() + KeyboardLayouts.grave(locale)

    @Test
    fun englishLettersMapToTheirPhysicalEvdevCodes() {
        val expected = mapOf(
            'q' to 16, 'w' to 17, 'e' to 18, 'r' to 19, 't' to 20,
            'y' to 21, 'u' to 22, 'i' to 23, 'o' to 24, 'p' to 25,
            'a' to 30, 's' to 31, 'd' to 32, 'f' to 33, 'g' to 34,
            'h' to 35, 'j' to 36, 'k' to 37, 'l' to 38,
            'z' to 44, 'x' to 45, 'c' to 46, 'v' to 47, 'b' to 48,
            'n' to 49, 'm' to 50,
        )

        val actual = allKeys(KeyboardLocale.EN)
            .filter { it.label.length == 1 && it.label[0] in 'a'..'z' }
            .associate { it.label[0] to it.code.value }

        assertEquals(expected, actual)
    }

    @Test
    fun russianLettersMapToTheSamePhysicalKeysAsTheRuLayout() {
        val expected = mapOf(
            'й' to 16, 'ц' to 17, 'у' to 18, 'к' to 19, 'е' to 20,
            'н' to 21, 'г' to 22, 'ш' to 23, 'щ' to 24, 'з' to 25,
            'х' to 26, 'ъ' to 27,
            'ф' to 30, 'ы' to 31, 'в' to 32, 'а' to 33, 'п' to 34,
            'р' to 35, 'о' to 36, 'л' to 37, 'д' to 38, 'ж' to 39, 'э' to 40,
            'ё' to 41,
            'я' to 44, 'ч' to 45, 'с' to 46, 'м' to 47, 'и' to 48,
            'т' to 49, 'ь' to 50, 'б' to 51, 'ю' to 52,
        )

        val letters = allKeys(KeyboardLocale.RU).filter { key ->
            key.label.length == 1 && key.label[0] in 'а'..'я' || key.label == "ё"
        }
        val actual = letters.associate { it.label[0] to it.code.value }

        assertEquals(33, actual.size)
        assertEquals(expected, actual)
    }

    @Test
    fun switchingLocaleChangesTheLabelAndCodeThatTheSamePositionSends() {
        val enByCode = allKeys(KeyboardLocale.EN).associateBy { it.code.value }
        val ruByCode = allKeys(KeyboardLocale.RU).associateBy { it.code.value }

        assertEquals("/", enByCode.getValue(53).label)
        assertEquals(".", ruByCode.getValue(53).label)
        assertEquals("`", enByCode.getValue(41).label)
        assertEquals("ё", ruByCode.getValue(41).label)
        assertEquals("q", enByCode.getValue(16).label)
        assertEquals("й", ruByCode.getValue(16).label)
    }

    @Test
    fun backslashIsAvailableInBothLayoutsBecauseTheHostSupportsCode43() {
        for (locale in KeyboardLocale.entries) {
            val backslash = allKeys(locale).single { it.code == KeyCode(43) }
            assertEquals("\\", backslash.label)
        }
    }

    @Test
    fun numbersPunctuationAndSpaceAreShared() {
        for (locale in KeyboardLocale.entries) {
            val keys = allKeys(locale)
            for ((code, label) in listOf(2 to "1", 11 to "0", 12 to "-", 13 to "=")) {
                assertEquals("$locale $code", label, keys.first { it.code.value == code }.label)
            }
            assertEquals("Space", KeyboardLayouts.space.label)
            assertEquals(57, KeyboardLayouts.space.code.value)
        }
    }

    @Test
    fun theFunctionKeysAndArrowsAreCodesAndRepeatWhenHeld() {
        val functions = KeyboardLayouts.functionRows().flatten()

        assertEquals(12, functions.size)
        assertEquals(
            listOf(59, 60, 61, 62, 63, 64, 65, 66, 67, 68, 87, 88),
            functions.map { it.code.value },
        )
        assertTrue(functions.all { it.repeatable })

        val arrows = KeyboardLayouts.arrowRow()
        assertEquals(listOf(105, 103, 108, 106), arrows.map { it.code.value })
        assertTrue(arrows.all { it.repeatable })

        assertFalse(KeyboardLayouts.rows(KeyboardLocale.EN).flatten().any { it.repeatable })
    }

    @Test
    fun navigationAndEditingKeysCoverTheAcceptanceCriteria() {
        val codes = (KeyboardLayouts.navigationRow() + KeyboardLayouts.editingRow())
            .map { it.code.value }
            .toSet()

        assertTrue(codes.containsAll(setOf(102, 107, 104, 109, 110, 111)))
        assertTrue(codes.containsAll(setOf(1, 15, 14, 28)))
    }

    @Test
    fun spaceMovesIntoTheEditingRowWithoutLosingOrDuplicatingAKey() {
        for (locale in KeyboardLocale.entries) {
            val row = KeyboardLayouts.editingRowWithSpace(locale)
            val editing = KeyboardLayouts.editingRow()

            assertEquals(6, row.size)
            assertEquals(KeyboardLayouts.space, row[KeyboardLayouts.SPACE_INDEX_IN_EDITING_ROW])
            assertEquals(KeyboardLayouts.grave(locale), row.first())
            // Every editing key is still there, in its original order.
            assertEquals(editing, row.filter { it in editing })
            assertEquals(1, row.count { it.code == KeyboardLayouts.space.code })
        }
    }

    @Test
    fun modifiersUseLeftCtrlAltShiftAndWinCodes() {
        assertEquals(29, KeyModifier.CTRL.code.value)
        assertEquals(56, KeyModifier.ALT.code.value)
        assertEquals(42, KeyModifier.SHIFT.code.value)
        assertEquals(125, KeyModifier.WIN.code.value)
        assertEquals(4, KeyModifier.entries.size)
    }
}
