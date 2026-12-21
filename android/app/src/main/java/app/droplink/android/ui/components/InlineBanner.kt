package app.droplink.android.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.CheckCircle
import androidx.compose.material.icons.outlined.ErrorOutline
import androidx.compose.material.icons.outlined.Info
import androidx.compose.material.icons.outlined.WarningAmber
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.unit.dp
import app.droplink.android.ui.theme.DLColors

enum class BannerKind { INFO, OK, WARN, ERROR }

@Composable
fun InlineBanner(
    text: String,
    kind: BannerKind = BannerKind.INFO,
    modifier: Modifier = Modifier,
) {
    val (color, icon) = when (kind) {
        BannerKind.INFO -> DLColors.Info to Icons.Outlined.Info
        BannerKind.OK -> DLColors.Ok to Icons.Outlined.CheckCircle
        BannerKind.WARN -> DLColors.Warn to Icons.Outlined.WarningAmber
        BannerKind.ERROR -> DLColors.Danger to Icons.Outlined.ErrorOutline
    }
    val shape = RoundedCornerShape(14.dp)

    Row(
        modifier = modifier
            .background(color.copy(alpha = 0.12f), shape)
            .border(0.5.dp, color.copy(alpha = 0.35f), shape)
            .padding(horizontal = 14.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Icon(imageVector = icon, contentDescription = null, tint = color)
        Text(
            text = text,
            style = MaterialTheme.typography.bodyMedium,
            color = DLColors.OnSurface,
        )
    }
}

private fun pair(c: Color, i: ImageVector) = c to i
