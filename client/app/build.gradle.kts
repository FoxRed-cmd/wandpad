import com.android.build.api.artifact.SingleArtifact

plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
    alias(libs.plugins.kotlin.serialization)
}

// Release signing comes from the environment (CI) or the user's
// ~/.gradle/gradle.properties. Nothing secret is ever written into the repo:
// the keystore path points outside it and the passwords stay in Gradle
// properties or CI secrets.
fun releaseSigningValue(environment: String, property: String): String? =
    providers.environmentVariable(environment).orNull
        ?: providers.gradleProperty(property).orNull

val releaseKeystorePath =
    releaseSigningValue("WANDPAD_KEYSTORE_PATH", "wandpad.keystore.path")
val releaseKeystorePassword =
    releaseSigningValue("WANDPAD_KEYSTORE_PASSWORD", "wandpad.keystore.password")
val releaseKeyAlias =
    releaseSigningValue("WANDPAD_KEY_ALIAS", "wandpad.key.alias")
val releaseKeyPassword =
    releaseSigningValue("WANDPAD_KEY_PASSWORD", "wandpad.key.password")
val hasReleaseSigning = listOf(
    releaseKeystorePath,
    releaseKeystorePassword,
    releaseKeyAlias,
    releaseKeyPassword,
).all { !it.isNullOrBlank() }

// One source of truth for the app version. The release workflow compares the
// pushed vX.Y.Z tag with this value before it builds anything.
val appVersion = providers.gradleProperty("wandpad.version").orNull
    ?.takeIf { it.isNotBlank() }
    ?: error("wandpad.version must be set in client/gradle.properties")

if (!hasReleaseSigning) {
    logger.warn(
        "Release signing is not configured: assembleRelease produces an explicitly " +
            "unsigned app-release-unsigned.apk. Set WANDPAD_KEYSTORE_PATH, " +
            "WANDPAD_KEYSTORE_PASSWORD, WANDPAD_KEY_ALIAS and WANDPAD_KEY_PASSWORD " +
            "(or the wandpad.keystore.path, wandpad.keystore.password, " +
            "wandpad.key.alias and wandpad.key.password Gradle properties).",
    )
}

android {
    namespace = "dev.wandpad.client"
    compileSdk = 36

    defaultConfig {
        applicationId = "dev.wandpad.client"
        minSdk = 26
        targetSdk = 36
        versionCode = 3
        versionName = appVersion
    }

    buildFeatures {
        compose = true
        // BuildConfig.VERSION_NAME feeds the in-app update comparison.
        buildConfig = true
    }

    signingConfigs {
        if (hasReleaseSigning) {
            create("release") {
                storeFile = rootProject.file(releaseKeystorePath!!)
                storePassword = releaseKeystorePassword
                keyAlias = releaseKeyAlias
                keyPassword = releaseKeyPassword
            }
        }
    }

    buildTypes {
        release {
            if (hasReleaseSigning) {
                signingConfig = signingConfigs.getByName("release")
            }
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

tasks.withType<Test>().configureEach {
    // Shared with the Host: both test suites validate the same fixtures.
    systemProperty(
        "wandpad.fixtures",
        rootProject.file("../protocol/fixtures").absolutePath,
    )
}

// Android unit tests run on the JVM. Resolve OkHttp's JVM artifact there so
// MockWebServer and the real TLS handshake tests do not pick the Android
// platform (which needs Robolectric).
configurations.configureEach {
    if (name.contains("UnitTest", ignoreCase = true)) {
        resolutionStrategy.dependencySubstitution {
            substitute(module("com.squareup.okhttp3:okhttp-android"))
                .using(module("com.squareup.okhttp3:okhttp-jvm:${libs.versions.okhttp.get()}"))
        }
    }
}

dependencies {
    implementation(platform(libs.androidx.compose.bom))
    implementation(libs.androidx.activity.compose)
    implementation(libs.androidx.compose.material3)
    implementation(libs.androidx.compose.material.icons.extended)
    implementation(libs.androidx.compose.ui)
    implementation(libs.androidx.compose.ui.tooling.preview)
    implementation(libs.kotlinx.serialization.json)
    implementation(libs.kotlinx.coroutines.android)
    implementation(libs.androidx.datastore.preferences)
    implementation(libs.okhttp)
    // API 26–28 platform TLS stops at 1.2; the bundled provider supplies 1.3.
    implementation(libs.conscrypt.android)
    // Embedded ZXing: Apache-2.0 and works without Google Play Services.
    implementation(libs.zxing.embedded)

    testImplementation(libs.junit)
    // The Android unit-test classpath otherwise resolves OkHttp's Android
    // platform, which needs Robolectric; the real-handshake tests use the JVM
    // platform so MockWebServer and OkHttp run as they do in production.
    testImplementation(libs.okhttp.jvm)
    testImplementation(libs.okhttp.tls)
    testImplementation(libs.mockwebserver3)
}

// No Play Services, Firebase, analytics or crash reporting may enter the
// release APK. This is a hard CI gate, not a documentation-only grep.
androidComponents {
    onVariants { variant ->
        if (variant.buildType != "release") {
            return@onVariants
        }
        // CI also greps the release runtime classpath; this task gates the
        // dependency SDKs that actually reached the merged release manifest.
        val forbidden = listOf("play-services", "firebase", "analytics", "crashlytics")
        val mergedManifest = variant.artifacts.get(SingleArtifact.MERGED_MANIFEST)
        tasks.register("checkNoPlayServices") {
            group = "verification"
            description = "Fails if the merged release manifest has Play Services, " +
                "Firebase, analytics or Crashlytics."
            inputs.property("forbidden", forbidden)
            inputs.file(mergedManifest)
            doLast {
                val manifest = mergedManifest.get().asFile.readText()
                val found = forbidden.filter { name ->
                    manifest.contains(name, ignoreCase = true)
                }
                if (found.isNotEmpty()) {
                    throw GradleException(
                        "Forbidden SDKs in the merged manifest: ${found.joinToString()}",
                    )
                }
            }
        }
    }
}
