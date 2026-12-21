package app.droplink.android.ui.components

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import app.droplink.android.ui.theme.DLColors
import app.droplink.android.ui.theme.LocalDLSpacing

/**
 * Card glassmorphic dark — equivalente Compose di GlassCard.swift.
 * Background semi-trasparente bianco + hairline outline.
 */
@Composable
fun GlassCard(
    modifier: Modifier = Modifier,
    cornerRadius: Int = 18,
    padded: Boolean = true,
    content: @Composable () -> Unit,
) {
    val shape = RoundedCornerShape(cornerRadius.dp)
    val pad = LocalDLSpacing.current.cardPadding

    Surface(
        modifier = modifier.clip(shape),
        shape = shape,
        color = Color.Transparent,
        border = BorderStroke(0.5.dp, DLColors.GlassStroke),
    ) {
        androidx.compose.foundation.layout.Box(
            modifier = Modifier
                .background(
                    brush = Brush.verticalGradient(
                        colors = listOf(
                            Color(0x14FFFFFF),
                            Color(0x0AFFFFFF),
                        ),
                    ),
                )
                .then(if (padded) Modifier.padding(pad) else Modifier),
        ) {
            content()
        }
    }
}
