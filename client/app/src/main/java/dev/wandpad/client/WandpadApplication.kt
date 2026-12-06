package dev.wandpad.client

import android.app.Application
import android.os.Build
import dev.wandpad.client.update.UpdateCheckerProvider
import java.security.Security
import org.conscrypt.Conscrypt

/**
 * Installs the bundled Conscrypt provider before any TLS use on Android 8–9.
 *
 * The Host is TLS 1.3-only, but the platform TLS stack only enables TLS 1.3
 * from Android 10 (API 29). Conscrypt supports API 21+ and TLS 1.0–1.3, so
 * installing it at the top of the JCA list keeps API 26–28 on TLS 1.3 without
 * raising `minSdk` or weakening the Host. See ADR-0003.
 */
class WandpadApplication : Application() {
    /**
     * The one update checker for the process. Activities ask this provider, so
     * rotation and process recreation reuse the cached result and one HTTP
     * client instead of re-hitting `releases/latest`.
     */
    val updateCheckerProvider = UpdateCheckerProvider()

    override fun onCreate() {
        super.onCreate()
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q && Conscrypt.isAvailable()) {
            // A distinct name keeps the bundled provider from colliding with
            // the older platform Conscrypt that is already registered.
            val provider = Conscrypt.newProviderBuilder()
                .setName("ConscryptWandpad")
                .build()
            Security.insertProviderAt(provider, 1)
        }
    }
}
