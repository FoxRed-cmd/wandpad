package dev.wandpad.client.ui

import android.app.Activity
import android.content.Context
import android.content.ContextWrapper
import android.os.Build
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalView
import androidx.core.view.WindowCompat

/**
 * Warm, low-glare palettes for the Client.
 *
 * The light side is cream and clay rather than pure white, and the dark side
 * is roasted brown rather than neutral grey. Status accents are olive,
 * amber and brick so the whole surface stays in the same family.
 */
private val WarmLightColors = lightColorScheme(
    primary = Color(0xFF9B4A2F),
    onPrimary = Color(0xFFFFFFFF),
    primaryContainer = Color(0xFFFFDBCE),
    onPrimaryContainer = Color(0xFF3B0A00),
    inversePrimary = Color(0xFFFFB59A),
    secondary = Color(0xFF775A2E),
    onSecondary = Color(0xFFFFFFFF),
    secondaryContainer = Color(0xFFF4E0BC),
    onSecondaryContainer = Color(0xFF2A1B00),
    tertiary = Color(0xFF5F6B4E),
    onTertiary = Color(0xFFFFFFFF),
    tertiaryContainer = Color(0xFFE0EBCB),
    onTertiaryContainer = Color(0xFF1B2A11),
    background = Color(0xFFFFF8F1),
    onBackground = Color(0xFF231A14),
    surface = Color(0xFFFFF8F1),
    onSurface = Color(0xFF231A14),
    surfaceVariant = Color(0xFFF4E2D4),
    onSurfaceVariant = Color(0xFF564337),
    surfaceTint = Color(0xFF9B4A2F),
    inverseSurface = Color(0xFF392E27),
    inverseOnSurface = Color(0xFFFFEDE3),
    error = Color(0xFFB3261E),
    onError = Color(0xFFFFFFFF),
    errorContainer = Color(0xFFF9DEDC),
    onErrorContainer = Color(0xFF410E0B),
    outline = Color(0xFF8A7263),
    outlineVariant = Color(0xFFDDC2B1),
    scrim = Color(0xFF000000),
    surfaceBright = Color(0xFFFFF8F1),
    surfaceDim = Color(0xFFE8D6C7),
    surfaceContainerLowest = Color(0xFFFFFFFF),
    surfaceContainerLow = Color(0xFFFFF2E7),
    surfaceContainer = Color(0xFFFCEADC),
    surfaceContainerHigh = Color(0xFFF6E3D4),
    surfaceContainerHighest = Color(0xFFF0DCCD),
)

private val WarmDarkColors = darkColorScheme(
    primary = Color(0xFFFFB59A),
    onPrimary = Color(0xFF5A1B00),
    primaryContainer = Color(0xFF7B2F15),
    onPrimaryContainer = Color(0xFFFFDBCE),
    inversePrimary = Color(0xFF9B4A2F),
    secondary = Color(0xFFE4C18C),
    onSecondary = Color(0xFF3F2D09),
    secondaryContainer = Color(0xFF57431B),
    onSecondaryContainer = Color(0xFFF4E0BC),
    tertiary = Color(0xFFC2D4A8),
    onTertiary = Color(0xFF2A381F),
    tertiaryContainer = Color(0xFF404E34),
    onTertiaryContainer = Color(0xFFE0EBCB),
    background = Color(0xFF1B1613),
    onBackground = Color(0xFFF0E0D5),
    surface = Color(0xFF1B1613),
    onSurface = Color(0xFFF0E0D5),
    surfaceVariant = Color(0xFF3A2E27),
    onSurfaceVariant = Color(0xFFDAC2B2),
    surfaceTint = Color(0xFFFFB59A),
    inverseSurface = Color(0xFFF0E0D5),
    inverseOnSurface = Color(0xFF392E27),
    error = Color(0xFFFFB4AB),
    onError = Color(0xFF690005),
    errorContainer = Color(0xFF93000A),
    onErrorContainer = Color(0xFFFFDAD6),
    outline = Color(0xFFA88E7D),
    outlineVariant = Color(0xFF55443A),
    scrim = Color(0xFF000000),
    surfaceBright = Color(0xFF443832),
    surfaceDim = Color(0xFF1B1613),
    surfaceContainerLowest = Color(0xFF140F0D),
    surfaceContainerLow = Color(0xFF231D19),
    surfaceContainer = Color(0xFF28211C),
    surfaceContainerHigh = Color(0xFF332A24),
    surfaceContainerHighest = Color(0xFF3E342D),
)

/** Non-Material status colours that still fit the warm palettes. */
@Immutable
data class WandpadAccents(
    val success: Color,
    val warning: Color,
    val danger: Color,
)

private val LightAccents = WandpadAccents(
    success = Color(0xFF4F6B2E),
    warning = Color(0xFF9A6512),
    danger = Color(0xFFB3261E),
)

private val DarkAccents = WandpadAccents(
    success = Color(0xFFB6D48A),
    warning = Color(0xFFF0BE71),
    danger = Color(0xFFFFB4AB),
)

/** Whether the resolved palette is dark; used by the theme button. */
val LocalWandpadDark = staticCompositionLocalOf { false }

/** Status colours for the status dot and the saved-Hosts states. */
val LocalWandpadAccents = staticCompositionLocalOf { LightAccents }

/** The warm light/dark theme, plus the system-bar icon appearance. */
@Composable
fun WandpadTheme(
    mode: ThemeMode,
    content: @Composable () -> Unit,
) {
    val dark = mode.isDark(isSystemInDarkTheme())
    val colorScheme = if (dark) WarmDarkColors else WarmLightColors
    val view = LocalView.current
    if (!view.isInEditMode) {
        SideEffect {
            val activity = view.context.findActivity() ?: return@SideEffect
            val window = activity.window
            val controller = WindowCompat.getInsetsController(window, view)
            @Suppress("DEPRECATION")
            window.statusBarColor = colorScheme.background.toArgb()
            controller.isAppearanceLightStatusBars = !dark
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O_MR1) {
                @Suppress("DEPRECATION")
                window.navigationBarColor = colorScheme.background.toArgb()
                controller.isAppearanceLightNavigationBars = !dark
            } else {
                // API 26 has no light navigation-bar icons; keep that one
                // legacy bar dark so the icons stay readable.
                @Suppress("DEPRECATION")
                window.navigationBarColor = WarmDarkColors.background.toArgb()
            }
        }
    }
    CompositionLocalProvider(
        LocalWandpadDark provides dark,
        LocalWandpadAccents provides if (dark) DarkAccents else LightAccents,
    ) {
        MaterialTheme(
            colorScheme = colorScheme,
            content = content,
        )
    }
}

private fun Context.findActivity(): Activity? = when (this) {
    is Activity -> this
    is ContextWrapper -> baseContext.findActivity()
    else -> null
}
