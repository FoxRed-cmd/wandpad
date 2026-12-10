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
 * Neutral, host-matched palettes for the Client.
 *
 * The Host window is a quiet grey surface with one blue accent on Windows and
 * GNOME (WinUI 3 and libadwaita respectively). The Client follows the same
 * family: near-black neutral surfaces, cards one step lighter, the Adwaita
 * blue for actions and a standard set of status colours. Keeping both halves
 * in one palette makes a phone and a computer on the same desk read as one
 * product rather than two unrelated apps.
 */
private val HostLightColors = lightColorScheme(
    primary = Color(0xFF1C71D8),
    onPrimary = Color(0xFFFFFFFF),
    primaryContainer = Color(0xFFD7E8FF),
    onPrimaryContainer = Color(0xFF00264D),
    inversePrimary = Color(0xFF8AB8F4),
    secondary = Color(0xFF4A5C70),
    onSecondary = Color(0xFFFFFFFF),
    secondaryContainer = Color(0xFFDCE5EF),
    onSecondaryContainer = Color(0xFF0B1D2E),
    tertiary = Color(0xFF3F6360),
    onTertiary = Color(0xFFFFFFFF),
    tertiaryContainer = Color(0xFFD3E9E6),
    onTertiaryContainer = Color(0xFF0B211F),
    background = Color(0xFFF6F6F9),
    onBackground = Color(0xFF1D1D20),
    surface = Color(0xFFF6F6F9),
    onSurface = Color(0xFF1D1D20),
    surfaceVariant = Color(0xFFE4E4EA),
    onSurfaceVariant = Color(0xFF55555E),
    surfaceTint = Color(0xFF1C71D8),
    inverseSurface = Color(0xFF2E2E32),
    inverseOnSurface = Color(0xFFF0F0F4),
    error = Color(0xFFC01C28),
    onError = Color(0xFFFFFFFF),
    errorContainer = Color(0xFFFFDAD6),
    onErrorContainer = Color(0xFF410002),
    outline = Color(0xFF77777F),
    outlineVariant = Color(0xFFC9C9D1),
    scrim = Color(0xFF000000),
    surfaceBright = Color(0xFFFFFFFF),
    surfaceDim = Color(0xFFDEDEE4),
    surfaceContainerLowest = Color(0xFFFFFFFF),
    surfaceContainerLow = Color(0xFFF0F0F4),
    surfaceContainer = Color(0xFFEAEAEF),
    surfaceContainerHigh = Color(0xFFE3E3E9),
    surfaceContainerHighest = Color(0xFFDDDDE4),
)

private val HostDarkColors = darkColorScheme(
    primary = Color(0xFF62A0EA),
    onPrimary = Color(0xFF00264D),
    primaryContainer = Color(0xFF1B4E86),
    onPrimaryContainer = Color(0xFFD7E8FF),
    inversePrimary = Color(0xFF1C71D8),
    secondary = Color(0xFFB6C8DA),
    onSecondary = Color(0xFF203243),
    secondaryContainer = Color(0xFF34495D),
    onSecondaryContainer = Color(0xFFD5E5F5),
    tertiary = Color(0xFF9ED2CD),
    onTertiary = Color(0xFF123331),
    tertiaryContainer = Color(0xFF2C4B48),
    onTertiaryContainer = Color(0xFFD3E9E6),
    background = Color(0xFF202022),
    onBackground = Color(0xFFF0F0F3),
    surface = Color(0xFF202022),
    onSurface = Color(0xFFF0F0F3),
    surfaceVariant = Color(0xFF38383D),
    onSurfaceVariant = Color(0xFFC5C5CC),
    surfaceTint = Color(0xFF62A0EA),
    inverseSurface = Color(0xFFF0F0F3),
    inverseOnSurface = Color(0xFF2E2E32),
    error = Color(0xFFFFB4AB),
    onError = Color(0xFF690005),
    errorContainer = Color(0xFF93000A),
    onErrorContainer = Color(0xFFFFDAD6),
    outline = Color(0xFF8B8B94),
    outlineVariant = Color(0xFF4A4A51),
    scrim = Color(0xFF000000),
    surfaceBright = Color(0xFF3A3A3F),
    surfaceDim = Color(0xFF202022),
    surfaceContainerLowest = Color(0xFF1A1A1C),
    surfaceContainerLow = Color(0xFF262629),
    surfaceContainer = Color(0xFF2C2C30),
    surfaceContainerHigh = Color(0xFF333338),
    surfaceContainerHighest = Color(0xFF3A3A40),
)

/** Non-Material status colours that still fit the neutral palettes. */
@Immutable
data class WandpadAccents(
    val success: Color,
    val warning: Color,
    val danger: Color,
)

private val LightAccents = WandpadAccents(
    success = Color(0xFF1A7F37),
    warning = Color(0xFF9A6700),
    danger = Color(0xFFC01C28),
)

private val DarkAccents = WandpadAccents(
    success = Color(0xFF57D977),
    warning = Color(0xFFF5C211),
    danger = Color(0xFFFF7B72),
)

/** Whether the resolved palette is dark; used by the theme button. */
val LocalWandpadDark = staticCompositionLocalOf { false }

/** Status colours for the status dot and the saved-Hosts states. */
val LocalWandpadAccents = staticCompositionLocalOf { LightAccents }

/** The Host-matched light/dark theme, plus the system-bar icon appearance. */
@Composable
fun WandpadTheme(
    mode: ThemeMode,
    content: @Composable () -> Unit,
) {
    val dark = mode.isDark(isSystemInDarkTheme())
    val colorScheme = if (dark) HostDarkColors else HostLightColors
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
                window.navigationBarColor = HostDarkColors.background.toArgb()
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
