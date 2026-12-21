package app.droplink.android.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import app.droplink.android.ui.theme.DLColors

/** Display di un codice OTP (box separati). */
@Composable
fun CodeDisplay(
    code: String,
    modifier: Modifier = Modifier,
) {
    Row(
        modifier = modifier,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        code.forEach { ch ->
            Box(
                modifier = Modifier
                    .size(width = 30.dp, height = 40.dp)
                    .background(DLColors.SurfaceContainerHigh, RoundedCornerShape(8.dp)),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    text = ch.toString(),
                    style = MaterialTheme.typography.titleLarge,
                    color = DLColors.Accent,
                )
            }
        }
    }
}
