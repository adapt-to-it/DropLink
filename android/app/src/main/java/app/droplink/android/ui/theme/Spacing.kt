package app.droplink.android.ui.theme

import androidx.compose.runtime.Immutable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

/**
 * Spacing scale DropLink. Densità "comoda" → padding base 16.dp.
 * Per usare in screen non-comoda, override il CompositionLocal.
 */
@Immutable
data class DLSpacing(
    val xxs: Dp = 2.dp,
    val xs: Dp = 4.dp,
    val sm: Dp = 8.dp,
    val md: Dp = 12.dp,
    val lg: Dp = 16.dp,
    val xl: Dp = 20.dp,
    val xxl: Dp = 24.dp,
    val xxxl: Dp = 32.dp,
    val huge: Dp = 48.dp,

    // Padding semantici (densità comoda)
    val screenHorizontal: Dp = 20.dp,
    val sectionVertical: Dp = 24.dp,
    val cardPadding: Dp = 18.dp,
    val sheetPadding: Dp = 20.dp,
)

val LocalDLSpacing = staticCompositionLocalOf { DLSpacing() }
