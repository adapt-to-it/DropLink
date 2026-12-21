package app.droplink.android.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Computer
import androidx.compose.material.icons.outlined.Laptop
import androidx.compose.material.icons.outlined.Smartphone
import androidx.compose.material.icons.outlined.Tablet
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.unit.dp
import app.droplink.android.ui.theme.DLColors

@Composable
fun DeviceRow(
    name: String,
    osLabel: String,
    online: Boolean = true,
    onClick: () -> Unit = {},
    modifier: Modifier = Modifier,
) {
    val icon = iconForOs(osLabel)
    Row(
        modifier = modifier
            .fillMaxWidth()
            .clickable(onClick = onClick)
            .padding(vertical = 12.dp, horizontal = 14.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        Box(
            modifier = Modifier
                .size(40.dp)
                .background(DLColors.SurfaceContainerHigh, RoundedCornerShape(12.dp)),
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                imageVector = icon,
                contentDescription = osLabel,
                tint = DLColors.OnSurface,
            )
        }
        Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(name, style = MaterialTheme.typography.titleMedium, color = DLColors.OnSurface)
            Text(
                text = osLabel,
                style = MaterialTheme.typography.bodySmall,
                color = DLColors.OnSurfaceMuted,
            )
        }
        if (online) LiveDot()
    }
}

private fun iconForOs(os: String): ImageVector = when (os.lowercase()) {
    "ios" -> Icons.Outlined.Smartphone
    "android" -> Icons.Outlined.Smartphone
    "ipados", "tablet" -> Icons.Outlined.Tablet
    "macos", "mac" -> Icons.Outlined.Laptop
    "windows" -> Icons.Outlined.Computer
    else -> Icons.Outlined.Computer
}
