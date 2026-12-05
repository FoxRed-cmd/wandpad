plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
    alias(libs.plugins.kotlin.serialization)
}

android {
    namespace = "dev.wandpad.client"
    compileSdk = 36

    defaultConfig {
        applicationId = "dev.wandpad.client"
        minSdk = 26
        targetSdk = 36
        versionCode = 1
        versionName = "0.1.0"
    }

    buildFeatures {
        compose = true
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
