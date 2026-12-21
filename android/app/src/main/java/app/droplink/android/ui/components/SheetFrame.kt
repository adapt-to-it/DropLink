package app.droplink.android.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import app.droplink.android.ui.theme.DLColors
import app.droplink.android.ui.theme.LocalDLSpacing
import app.droplink.android.ui.theme.ShapeSheet

/**
 * Frame interno per ModalBottomSheet Material 3.
 * Drag indicator nativo è gestito da ModalBottomSheet stesso.
 */
@Composable
fun SheetFrame(
    title: String? = null,
    subtitle: String? = null,
    modifier: Modifier = Modifier,
    content: @Composable () -> Unit,
) {
    val pad = LocalDLSpacing.current.sheetPadding
    Column(
        modifier = modifier
            .fillMaxWidth()
            .background(DLColors.SurfaceContainer, ShapeSheet)
            .padding(horizontal = pad, vertical = 8.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        // Drag handle redundante ma fallback se host non lo mostra
        Box(
            modifier = Modifier
                .align(Alignment.CenterHorizontally)
                .size(width = 36.dp, height = 4.dp)
                .background(DLColors.OutlineVariant, RoundedCornerShape(2.dp)),
        )
        if (title != null) {
            Text(title, style = MaterialTheme.typography.titleLarge, color = DLColors.OnSurface)
        }
        if (subtitle != null) {
            Text(subtitle, style = MaterialTheme.typography.bodyMedium, color = DLColors.OnSurfaceMuted)
        }
        content()
    }
}
