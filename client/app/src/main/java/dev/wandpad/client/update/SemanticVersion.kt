package dev.wandpad.client.update

/**
 * A `MAJOR.MINOR.PATCH` version with an optional `-prerelease` suffix.
 *
 * The GitHub tag is stripped of its leading `v`, so `v1.2.3` and `1.2.3`
 * compare equal. Build metadata (`+build`) is ignored, as semver requires.
 */
data class SemanticVersion(
    private val major: Int,
    private val minor: Int,
    private val patch: Int,
    private val preRelease: List<String> = emptyList(),
) : Comparable<SemanticVersion> {
    override fun compareTo(other: SemanticVersion): Int {
        compareValues(major, other.major).let { if (it != 0) return it }
        compareValues(minor, other.minor).let { if (it != 0) return it }
        compareValues(patch, other.patch).let { if (it != 0) return it }
        return comparePreRelease(preRelease, other.preRelease)
    }

    override fun toString(): String {
        val core = "$major.$minor.$patch"
        return if (preRelease.isEmpty()) core else "$core-${preRelease.joinToString(".")}"
    }

    companion object {
        /**
         * Parse `v1.2.3` or `1.2.3-rc.1`; null unless it is full semver.
         * Requires exactly three numeric components and rejects leading zeroes.
         */
        fun parse(raw: String): SemanticVersion? {
            val trimmed = raw.trim().removePrefix("v").removePrefix("V")
            if (trimmed.isEmpty()) {
                return null
            }
            val withoutBuild = trimmed.substringBefore('+')
            val core = withoutBuild.substringBefore('-')
            val preRelease = if ('-' in withoutBuild) {
                withoutBuild.substringAfter('-').split('.')
            } else {
                emptyList()
            }
            if (preRelease.any { it.isEmpty() || !it.isIdentifier() }) {
                return null
            }
            val numbers = core.split('.').map { part ->
                if (part.isEmpty() || !part.all { it in '0'..'9' }) {
                    return null
                }
                part.toIntOrNull()?.takeIf { !part.isNumericWithLeadingZero() } ?: return null
            }
            if (numbers.size != 3) {
                return null
            }
            return SemanticVersion(
                major = numbers[0],
                minor = numbers[1],
                patch = numbers[2],
                preRelease = preRelease,
            )
        }

        private fun String.isIdentifier(): Boolean =
            all { it in '0'..'9' || it in 'a'..'z' || it in 'A'..'Z' || it == '-' } &&
                !isNumericWithLeadingZero()

        private fun String.isNumericWithLeadingZero(): Boolean =
            length > 1 && this[0] == '0' && all { it.isDigit() }

        private fun comparePreRelease(left: List<String>, right: List<String>): Int {
            // A release outranks any of its pre-releases.
            if (left.isEmpty() && right.isEmpty()) return 0
            if (left.isEmpty()) return 1
            if (right.isEmpty()) return -1
            for (index in 0 until minOf(left.size, right.size)) {
                val a = left[index]
                val b = right[index]
                val aNumber = a.toIntOrNull()
                val bNumber = b.toIntOrNull()
                val compared = when {
                    aNumber != null && bNumber != null -> aNumber.compareTo(bNumber)
                    // Numeric identifiers rank below alphanumeric ones.
                    aNumber != null -> -1
                    bNumber != null -> 1
                    else -> a.compareTo(b)
                }
                if (compared != 0) return compared
            }
            return left.size.compareTo(right.size)
        }
    }
}
