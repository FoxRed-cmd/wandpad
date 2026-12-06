package dev.wandpad.client.update

import java.io.IOException
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.OkHttpClient
import okhttp3.Request

/** A published release: its version and the release page the Client may open. */
data class Release(
    val version: SemanticVersion,
    val url: String,
)

/** What the update check found. Failures never reach the UI as a banner. */
sealed interface UpdateOutcome {
    data class Available(val release: Release) : UpdateOutcome
    data class UpToDate(val version: SemanticVersion) : UpdateOutcome
    data object NoRelease : UpdateOutcome
    data class Failed(val reason: String) : UpdateOutcome
}

/**
 * The only release URL the Client accepts. Parsing this before the UI sees the
 * release keeps `intent:`, custom schemes and other repositories out.
 */
object ReleaseUrl {
    private const val RELEASES_PATH = "/FoxRed-cmd/wandpad/releases/"

    fun isAllowed(raw: String): Boolean {
        val url = raw.toHttpUrlOrNull() ?: return false
        return url.scheme == "https" &&
            url.host == "github.com" &&
            url.port == 443 &&
            url.username.isEmpty() &&
            url.password.isEmpty() &&
            url.encodedPath.startsWith(RELEASES_PATH)
    }
}

/**
 * Pure UI decision: show a link only for a release newer than the installed
 * `VERSION_NAME` and not dismissed for that version. Everything else stays
 * silent and non-blocking.
 */
object UpdateDecision {
    fun decide(latest: Release?, currentVersion: String): UpdateOutcome {
        if (latest == null) {
            return UpdateOutcome.NoRelease
        }
        val current = SemanticVersion.parse(currentVersion)
            ?: return UpdateOutcome.Failed("malformed current version")
        return if (latest.version > current) {
            UpdateOutcome.Available(latest)
        } else {
            UpdateOutcome.UpToDate(latest.version)
        }
    }

    fun notice(
        outcome: UpdateOutcome,
        dismissedVersion: String? = null,
    ): Release? = when (outcome) {
        is UpdateOutcome.Available ->
            outcome.release.takeUnless { it.version.toString() == dismissedVersion }

        else -> null
    }
}

/**
 * Process-wide cache. A successful check (including "no newer release") is
 * kept so rotating or reopening the app does not hit the GitHub API again.
 * Failures are not cached: the next check can retry.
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
 * Owns the one checker for the process. [dev.wandpad.client.WandpadApplication]
 * keeps a single instance; the factory exists so tests can point that same
 * application-scoped path at a MockWebServer.
 */
class UpdateCheckerProvider(
    private val factory: () -> UpdateChecker = { UpdateChecker() },
) {
    val checker: UpdateChecker by lazy(factory)
}

/**
 * Checks `releases/latest` on GitHub with the same OkHttp stack as the rest of
 * the Client. There is no SDK and no telemetry: one HTTPS GET, parsed locally.
 *
 * The call is always made off the main thread. The app never downloads or
 * installs an APK; the UI only opens the release page in a browser.
 */
class UpdateChecker(
    private val http: OkHttpClient = processHttpClient,
    private val endpoint: HttpUrl = DEFAULT_ENDPOINT,
    private val cache: UpdateCache = processCache,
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
        } catch (e: CancellationException) {
            throw e
        } catch (e: IOException) {
            UpdateOutcome.Failed("network unavailable")
        } catch (e: Exception) {
            UpdateOutcome.Failed("update check failed")
        }
    }

    private fun parseRelease(body: String): Release? {
        val dto = runCatching {
            JSON.decodeFromString<LatestReleaseDto>(body)
        }.getOrNull() ?: return null
        val version = SemanticVersion.parse(dto.tagName) ?: return null
        if (!ReleaseUrl.isAllowed(dto.htmlUrl)) {
            return null
        }
        return Release(version, dto.htmlUrl)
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

        /** One cache and one HTTP client for the process, not per Activity. */
        val processCache = UpdateCache()
        val processHttpClient: OkHttpClient by lazy(::defaultHttpClient)

        fun defaultHttpClient(): OkHttpClient =
            OkHttpClient.Builder()
                .connectTimeout(3, TimeUnit.SECONDS)
                .readTimeout(3, TimeUnit.SECONDS)
                .callTimeout(5, TimeUnit.SECONDS)
                .build()
    }
}
