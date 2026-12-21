package app.droplink.android.ui.theme

import android.app.Activity
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.SideEffect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalView
import androidx.core.view.WindowCompat

private val DarkScheme = darkColorScheme(
    primary = DLColors.Accent,
    onPrimary = Color.Black,
    primaryContainer = DLColors.AccentDeep,
    onPrimaryContainer = Color.White,

    secondary = DLColors.Accent2,
    onSecondary = Color.Black,

    tertiary = DLColors.Accent3,
    onTertiary = Color.Black,

    background = DLColors.Surface,
    onBackground = DLColors.OnSurface,

    surface = DLColors.Surface,
    onSurface = DLColors.OnSurface,
    surfaceVariant = DLColors.SurfaceContainer,
    onSurfaceVariant = DLColors.OnSurfaceVariant,
    surfaceContainer = DLColors.SurfaceContainer,
    surfaceContainerHigh = DLColors.SurfaceContainerHigh,
    surfaceContainerHighest = DLColors.SurfaceContainerHighest,

    error = DLColors.Danger,
    onError = Color.White,

    outline = DLColors.Outline,
    outlineVariant = DLColors.OutlineVariant,
)

// Light theme: derivato. Focus dark first per MVP.
private val LightScheme = lightColorScheme(
    primary = DLColors.AccentDeep,
    onPrimary = Color.White,
    background = Color(0xFFFAFAFA),
    surface = Color(0xFFFFFFFF),
    surfaceVariant = Color(0xFFF2F0F4),
    error = Color(0xFFD0322B),
)

@Composable
fun DLTheme(
    darkTheme: Boolean = isSystemInDarkTheme(),
    content: @Composable () -> Unit,
) {
    val colorScheme = if (darkTheme) DarkScheme else LightScheme

    val view = LocalView.current
    if (!view.isInEditMode) {
        SideEffect {
            val window = (view.context as? Activity)?.window
            window?.let { w ->
                WindowCompat.getInsetsController(w, view).apply {
                    isAppearanceLightStatusBars = !darkTheme
                    isAppearanceLightNavigationBars = !darkTheme
                }
            }
        }
    }

    CompositionLocalProvider(
        LocalDLSpacing provides DLSpacing(),
    ) {
        MaterialTheme(
            colorScheme = colorScheme,
            typography = DLTypography,
            shapes = DLShapes,
            content = content,
        )
    }
}
