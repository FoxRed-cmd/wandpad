package dev.wandpad.client.update

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.runBlocking
import mockwebserver3.MockResponse
import mockwebserver3.MockWebServer
import okhttp3.OkHttpClient
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * The in-app update check: fetch `releases/latest`, compare semver, and only
 * ever offer a link. Nothing here downloads or installs an APK.
 */
class UpdateCheckerTest {
    @Test
    fun aNewerReleaseIsOfferedAsALink() = withServer { server ->
        server.enqueue(releaseResponse("v0.2.0"))

        val outcome = runBlocking { checker(server).check("0.1.0") }

        assertTrue(outcome is UpdateOutcome.Available)
        val available = outcome as UpdateOutcome.Available
        assertEquals("0.2.0", available.release.version.toString())
        assertEquals(
            "https://github.com/FoxRed-cmd/wandpad/releases/tag/v0.2.0",
            available.release.url,
        )
        val notice = UpdateDecision.notice(outcome)
        assertNotNull(notice)
        assertEquals(available.release.version, notice?.version)
    }

    @Test
    fun theSameVersionIsNotOffered() = withServer { server ->
        server.enqueue(releaseResponse("v0.1.0"))

        val outcome = runBlocking { checker(server).check("0.1.0") }

        assertEquals(UpdateOutcome.UpToDate(SemanticVersion.parse("0.1.0")!!), outcome)
        assertNull(UpdateDecision.notice(outcome))
    }

    @Test
    fun anOlderReleaseIsNotOffered() = withServer { server ->
        server.enqueue(releaseResponse("v0.1.0"))

        val outcome = runBlocking { checker(server).check("1.0.0") }

        assertEquals(UpdateOutcome.UpToDate(SemanticVersion.parse("0.1.0")!!), outcome)
        assertNull(UpdateDecision.notice(outcome))
    }

    @Test
    fun malformedJsonIsIgnored() = withServer { server ->
        server.enqueue(MockResponse.Builder().code(200).body("</not json>").build())

        val outcome = runBlocking { checker(server).check("0.1.0") }

        assertTrue(outcome is UpdateOutcome.Failed)
        assertNull(UpdateDecision.notice(outcome))
    }

    @Test
    fun aMalformedTagIsIgnored() = withServer { server ->
        server.enqueue(releaseResponse("release-of-the-day"))

        val outcome = runBlocking { checker(server).check("0.1.0") }

        assertTrue(outcome is UpdateOutcome.Failed)
        assertNull(UpdateDecision.notice(outcome))
    }

    @Test
    fun aReleaseUrlOutsideTheWandpadRepositoryIsIgnored() = withServer { server ->
        val urls = listOf(
            "intent://github.com/FoxRed-cmd/wandpad/releases/tag/v0.2.0#Intent;end",
            "http://github.com/FoxRed-cmd/wandpad/releases/tag/v0.2.0",
            "https://evil.example/FoxRed-cmd/wandpad/releases/tag/v0.2.0",
            "https://github.com/FoxRed-cmd/wandpad/releases-evil/tag/v0.2.0",
            "https://github.com/other/repo/releases/tag/v0.2.0",
        )
        for (url in urls) {
            server.enqueue(releaseResponse("v0.2.0", url))

            val outcome = runBlocking { checker(server).check("0.1.0") }

            assertTrue("accepted $url", outcome is UpdateOutcome.Failed)
            assertNull(UpdateDecision.notice(outcome))
        }
    }

    @Test
    fun anHttpErrorIsIgnored() = withServer { server ->
        server.enqueue(MockResponse.Builder().code(403).body("""{"message":"rate limited"}""").build())

        val outcome = runBlocking { checker(server).check("0.1.0") }

        assertTrue(outcome is UpdateOutcome.Failed)
        assertNull(UpdateDecision.notice(outcome))
    }

    @Test
    fun noPublishedReleaseIsIgnored() = withServer { server ->
        server.enqueue(MockResponse.Builder().code(404).body("""{"message":"Not Found"}""").build())

        val outcome = runBlocking { checker(server).check("0.1.0") }

        assertEquals(UpdateOutcome.NoRelease, outcome)
        assertNull(UpdateDecision.notice(outcome))
    }

    @Test
    fun anOfflineDeviceFailsQuietly() {
        val server = MockWebServer()
        server.start()
        val url = server.url("/repos/FoxRed-cmd/wandpad/releases/latest")
        server.close()

        val outcome = runBlocking { UpdateChecker(OkHttpClient(), url).check("0.1.0") }

        assertTrue(outcome is UpdateOutcome.Failed)
        assertNull(UpdateDecision.notice(outcome))
    }

    @Test
    fun cancellationIsNotReportedAsANetworkFailure() = withServer { server ->
        val cancelled = OkHttpClient.Builder()
            .addInterceptor { throw CancellationException("cancelled") }
            .build()
        val checker = UpdateChecker(
            http = cancelled,
            endpoint = server.url("/repos/FoxRed-cmd/wandpad/releases/latest"),
            cache = UpdateCache(),
        )

        var rethrown = false
        try {
            runBlocking { checker.check("0.1.0") }
        } catch (e: CancellationException) {
            rethrown = true
        }

        assertTrue(rethrown)
    }

    @Test
    fun theApplicationScopedCheckerIsSharedByEveryScreen() = withServer { server ->
        server.enqueue(releaseResponse("v0.2.0"))
        var created = 0
        val provider = UpdateCheckerProvider {
            created += 1
            checker(server)
        }

        // Two screens ask the same application-owned provider for the checker.
        val firstScreen = provider.checker
        val secondScreen = provider.checker
        val first = runBlocking { firstScreen.check("0.1.0") }
        val second = runBlocking { secondScreen.check("0.1.0") }

        assertEquals(first, second)
        assertEquals(1, created)
        assertEquals(1, server.requestCount)
    }

    @Test
    fun aDismissedVersionIsNotShownAgainButANewerOneIs() {
        val release = Release(
            SemanticVersion.parse("0.2.0")!!,
            "https://github.com/FoxRed-cmd/wandpad/releases/tag/v0.2.0",
        )
        val outcome = UpdateOutcome.Available(release)

        assertNull(UpdateDecision.notice(outcome, dismissedVersion = "0.2.0"))
        assertNotNull(UpdateDecision.notice(outcome, dismissedVersion = "0.1.0"))
        assertNotNull(UpdateDecision.notice(outcome, dismissedVersion = null))
    }

    @Test
    fun aDismissalSurvivesANewInstance() {
        val storage = FakeDismissalStorage()
        UpdateDismissal(storage).dismiss("0.2.0")

        assertEquals("0.2.0", UpdateDismissal(storage).dismissedVersion())
    }

    @Test
    fun theNoticeIsShownOnlyForANewerVersion() {
        val release = Release(
            SemanticVersion.parse("0.2.0")!!,
            "https://github.com/FoxRed-cmd/wandpad/releases/tag/v0.2.0",
        )
        val newer = UpdateDecision.decide(release, "0.1.0")
        val same = UpdateDecision.decide(release, "0.2.0")
        val older = UpdateDecision.decide(release, "0.3.0")

        assertEquals("0.2.0", UpdateDecision.notice(newer)?.version.toString())
        assertNull(UpdateDecision.notice(same))
        assertNull(UpdateDecision.notice(older))
        assertNull(UpdateDecision.notice(UpdateOutcome.Failed("offline")))
        assertNull(UpdateDecision.notice(UpdateOutcome.NoRelease))
    }

    @Test
    fun releaseUrlsMustStayOnTheWandpadGitHubReleasesPage() {
        assertTrue(
            ReleaseUrl.isAllowed(
                "https://github.com/FoxRed-cmd/wandpad/releases/tag/v0.2.0",
            ),
        )
        assertTrue(
            ReleaseUrl.isAllowed(
                "https://github.com/FoxRed-cmd/wandpad/releases/latest",
            ),
        )
        assertTrue(!ReleaseUrl.isAllowed("intent://scan/#Intent;scheme=zxing;end"))
        assertTrue(!ReleaseUrl.isAllowed("http://github.com/FoxRed-cmd/wandpad/releases/tag/v0.2.0"))
        assertTrue(!ReleaseUrl.isAllowed("https://evil.example/FoxRed-cmd/wandpad/releases/x"))
        assertTrue(!ReleaseUrl.isAllowed("https://github.com/FoxRed-cmd/wandpad/releases-evil/x"))
        assertTrue(!ReleaseUrl.isAllowed("https://github.com/FoxRed-cmd/other/releases/x"))
        assertTrue(!ReleaseUrl.isAllowed("javascript:alert(1)"))
    }

    private class FakeDismissalStorage : UpdateDismissalStorage {
        private var version: String? = null
        override fun readVersion(): String? = version
        override fun writeVersion(version: String) {
            this.version = version
        }
    }

    private fun checker(server: MockWebServer, cache: UpdateCache = UpdateCache()) =
        UpdateChecker(
            http = OkHttpClient(),
            endpoint = server.url("/repos/FoxRed-cmd/wandpad/releases/latest"),
            cache = cache,
        )

    private fun releaseResponse(
        tag: String,
        htmlUrl: String = "https://github.com/FoxRed-cmd/wandpad/releases/tag/$tag",
    ): MockResponse =
        MockResponse.Builder()
            .code(200)
            .body("""{"tag_name":"$tag","html_url":"$htmlUrl"}""")
            .build()

    private fun withServer(block: (MockWebServer) -> Unit) {
        val server = MockWebServer()
        server.start()
        try {
            block(server)
        } finally {
            server.close()
        }
    }
}
