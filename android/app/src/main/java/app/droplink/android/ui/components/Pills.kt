package app.droplink.android.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import app.droplink.android.ui.theme.DLColors
import app.droplink.android.ui.theme.ShapePill

@Composable
fun Pill(
    text: String,
    modifier: Modifier = Modifier,
    color: Color = DLColors.Accent,
    leading: @Composable (() -> Unit)? = null,
) {
    Row(
        modifier = modifier
            .background(color.copy(alpha = 0.16f), ShapePill)
            .border(0.5.dp, color.copy(alpha = 0.4f), ShapePill)
            .padding(horizontal = 10.dp, vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        leading?.invoke()
        Text(
            text = text,
            style = MaterialTheme.typography.labelSmall,
            color = color,
        )
    }
}
