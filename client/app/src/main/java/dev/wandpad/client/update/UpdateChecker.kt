package dev.wandpad.client.update

import java.io.IOException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import okhttp3.HttpUrl
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.HttpUrl.Companion.toHttpUrl
import java.util.concurrent.TimeUnit

/** The newest published release, before it is compared with the installed app. */
data class LatestRelease(
    val version: SemanticVersion,
    val url: String,
)

/** What the update check found. Failures never reach the UI as a banner. */
sealed interface UpdateOutcome {
    data class Available(val version: SemanticVersion, val url: String) : UpdateOutcome
    data class UpToDate(val version: SemanticVersion) : UpdateOutcome
    data object NoRelease : UpdateOutcome
    data class Failed(val reason: String) : UpdateOutcome
}

/** The row the UI may show. It only ever links to the release page. */
data class UpdateNotice(
    val version: String,
    val url: String,
)

/**
 * Pure UI decision: show a link only for a release newer than the installed
 * `VERSION_NAME`. Everything else stays silent and non-blocking.
 */
object UpdateDecision {
    fun decide(latest: LatestRelease?, currentVersion: String): UpdateOutcome {
        if (latest == null) {
            return UpdateOutcome.NoRelease
        }
        val current = SemanticVersion.parse(currentVersion)
            ?: return UpdateOutcome.Failed("malformed current version")
        return if (latest.version > current) {
            UpdateOutcome.Available(latest.version, latest.url)
        } else {
            UpdateOutcome.UpToDate(latest.version)
        }
    }

    fun notice(outcome: UpdateOutcome): UpdateNotice? = when (outcome) {
        is UpdateOutcome.Available -> UpdateNotice(outcome.version.toString(), outcome.url)
        else -> null
    }
}

/**
 * Process-wide cache. A successful check (including "no newer release") is
 * kept so rotating or reopening the app does not hit the GitHub API again.
 * Failures are not cached: the next process can retry.
 */
class UpdateCache {
    @Volatile
    private var outcome: UpdateOutcome? = null

    fun get(): UpdateOutcome? = outcome

    fun put(outcome: UpdateOutcome) {
        if (outcome !is UpdateOutcome.Failed) {
            this.outcome = outcome
        }
    }
}

/**
 * Checks `releases/latest` on GitHub with the same OkHttp stack as the rest of
 * the Client. There is no SDK and no telemetry: one HTTPS GET, parsed locally.
 *
 * The call is always made off the main thread. The app never downloads or
 * installs an APK; the UI only opens the release page in a browser.
 */
class UpdateChecker(
    private val http: OkHttpClient = defaultHttpClient(),
    private val endpoint: HttpUrl = DEFAULT_ENDPOINT,
    private val cache: UpdateCache = UpdateCache(),
) {
    suspend fun check(currentVersion: String): UpdateOutcome {
        cache.get()?.let { return it }
        return withContext(Dispatchers.IO) {
            fetch(currentVersion).also(cache::put)
        }
    }

    private fun fetch(currentVersion: String): UpdateOutcome {
        val request = Request.Builder()
            .url(endpoint)
            .header("Accept", "application/vnd.github+json")
            .header("User-Agent", "Wandpad-Client/$currentVersion")
            .build()
        return try {
            http.newCall(request).execute().use { response ->
                when {
                    response.code == 404 -> UpdateOutcome.NoRelease
                    response.code == 403 || response.code == 429 ->
                        UpdateOutcome.Failed("GitHub API rate limit")
                    !response.isSuccessful ->
                        UpdateOutcome.Failed("GitHub API returned HTTP ${response.code}")
                    else -> {
                        val release = parseRelease(response.body.string())
                            ?: return UpdateOutcome.Failed("malformed release JSON")
                        UpdateDecision.decide(release, currentVersion)
                    }
                }
            }
        } catch (e: IOException) {
            UpdateOutcome.Failed("network unavailable")
        } catch (e: Exception) {
            UpdateOutcome.Failed("update check failed")
        }
    }

    private fun parseRelease(body: String): LatestRelease? {
        val dto = runCatching {
            JSON.decodeFromString<LatestReleaseDto>(body)
        }.getOrNull() ?: return null
        val version = SemanticVersion.parse(dto.tagName) ?: return null
        if (dto.htmlUrl.isBlank()) {
            return null
        }
        return LatestRelease(version, dto.htmlUrl)
    }

    @Serializable
    private data class LatestReleaseDto(
        @SerialName("tag_name") val tagName: String,
        @SerialName("html_url") val htmlUrl: String,
    )

    private companion object {
        const val DEFAULT_ENDPOINT_TEXT =
            "https://api.github.com/repos/FoxRed-cmd/wandpad/releases/latest"
        val DEFAULT_ENDPOINT: HttpUrl = DEFAULT_ENDPOINT_TEXT.toHttpUrl()
        val JSON = Json { ignoreUnknownKeys = true }

        fun defaultHttpClient(): OkHttpClient =
            OkHttpClient.Builder()
                .connectTimeout(3, TimeUnit.SECONDS)
                .readTimeout(3, TimeUnit.SECONDS)
                .callTimeout(5, TimeUnit.SECONDS)
                .build()
    }
}
