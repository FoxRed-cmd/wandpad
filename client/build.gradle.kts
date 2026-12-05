plugins {
    alias(libs.plugins.android.application) apply false
    // Declared but never applied: AGP 9 builds Kotlin in, and this pins the
    // Kotlin version that built-in support uses.
    alias(libs.plugins.kotlin.android) apply false
    alias(libs.plugins.kotlin.compose) apply false
}
