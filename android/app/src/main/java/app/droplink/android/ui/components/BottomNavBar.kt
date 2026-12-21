package app.droplink.android.ui.components

import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Download
import androidx.compose.material.icons.outlined.Settings
import androidx.compose.material.icons.outlined.Upload
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.NavigationBarItemDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.vector.ImageVector
import app.droplink.android.ui.theme.DLColors

enum class HomeTab(val title: String, val icon: ImageVector) {
    SHARE("Condividi", Icons.Outlined.Upload),
    RECEIVE("Ricevi", Icons.Outlined.Download),
    SETTINGS("Impostazioni", Icons.Outlined.Settings),
}

@Composable
fun DLBottomNavBar(
    selected: HomeTab,
    onSelect: (HomeTab) -> Unit,
) {
    NavigationBar(
        containerColor = DLColors.SurfaceContainer,
        contentColor = DLColors.OnSurface,
    ) {
        HomeTab.entries.forEach { tab ->
            NavigationBarItem(
                selected = tab == selected,
                onClick = { onSelect(tab) },
                icon = { Icon(tab.icon, contentDescription = tab.title) },
                label = { Text(tab.title, style = MaterialTheme.typography.labelMedium) },
                colors = NavigationBarItemDefaults.colors(
                    selectedIconColor = DLColors.Accent,
                    selectedTextColor = DLColors.Accent,
                    indicatorColor = DLColors.Accent.copy(alpha = 0.16f),
                    unselectedIconColor = DLColors.OnSurfaceMuted,
                    unselectedTextColor = DLColors.OnSurfaceMuted,
                ),
            )
        }
    }
}
