package dev.wandpad.client.update

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** `SemanticVersion` is the strictness boundary for release tags. */
class SemanticVersionTest {
    @Test
    fun requiresAllThreeCoreComponents() {
        assertNull(SemanticVersion.parse("1"))
        assertNull(SemanticVersion.parse("1.2"))
        assertNull(SemanticVersion.parse("v1.2"))
        assertEquals(SemanticVersion.parse("1.2.3"), SemanticVersion.parse("v1.2.3"))
    }

    @Test
    fun rejectsLeadingZeroesInTheCore() {
        assertNull(SemanticVersion.parse("01.2.3"))
        assertNull(SemanticVersion.parse("1.02.3"))
        assertNull(SemanticVersion.parse("1.2.03"))
        assertNull(SemanticVersion.parse("00.0.0"))
        assertEquals(SemanticVersion.parse("0.0.0"), SemanticVersion.parse("v0.0.0"))
    }

    @Test
    fun rejectsLeadingZeroesInNumericPrereleaseIdentifiers() {
        assertNull(SemanticVersion.parse("1.2.3-01"))
        assertNull(SemanticVersion.parse("1.2.3-rc.01"))
        assertEquals(
            SemanticVersion.parse("1.2.3-rc.1"),
            SemanticVersion.parse("v1.2.3-rc.1"),
        )
    }

    @Test
    fun keepsTheVPrefixAndDropsBuildMetadata() {
        assertEquals(
            SemanticVersion.parse("1.2.3+build.7"),
            SemanticVersion.parse("v1.2.3"),
        )
        assertEquals(
            SemanticVersion.parse("1.2.3-rc.1+build.7"),
            SemanticVersion.parse("1.2.3-rc.1"),
        )
    }

    @Test
    fun rejectsMalformedInput() {
        assertNull(SemanticVersion.parse(""))
        assertNull(SemanticVersion.parse("v"))
        assertNull(SemanticVersion.parse("1.x.0"))
        assertNull(SemanticVersion.parse("1.2.3-"))
        assertNull(SemanticVersion.parse("1.2.3-rc..1"))
        assertNull(SemanticVersion.parse("1.2.3.4"))
        assertNull(SemanticVersion.parse("+1.2.3"))
        assertNull(SemanticVersion.parse("1.2.3-rc_1"))
        assertNull(SemanticVersion.parse("1.2.3-rc 1"))
    }

    @Test
    fun comparesNumericallyAndRanksReleasesAbovePrereleases() {
        assertTrue(SemanticVersion.parse("v0.10.0")!! > SemanticVersion.parse("0.9.9")!!)
        assertTrue(SemanticVersion.parse("1.0.0")!! > SemanticVersion.parse("1.0.0-rc.1")!!)
        assertTrue(SemanticVersion.parse("1.0.0-rc.2")!! > SemanticVersion.parse("1.0.0-rc.1")!!)
    }
}
