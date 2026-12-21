package app.droplink.android.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import app.droplink.android.ui.theme.DLColors

@Composable
fun OtpInput(
    value: String,
    onValueChange: (String) -> Unit,
    length: Int = 9,
    modifier: Modifier = Modifier,
) {
    BasicTextField(
        value = value.take(length),
        onValueChange = { raw ->
            val cleaned = raw.filter(Char::isDigit).take(length)
            onValueChange(cleaned)
        },
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.NumberPassword),
        textStyle = TextStyle(color = Color.Transparent),
        cursorBrush = androidx.compose.ui.graphics.SolidColor(Color.Transparent),
        decorationBox = {
            Row(
                modifier = modifier,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                for (i in 0 until length) {
                    val ch = value.getOrNull(i)?.toString() ?: ""
                    val active = i == value.length
                    Box(
                        modifier = Modifier
                            .size(width = 32.dp, height = 44.dp)
                            .background(
                                if (active) DLColors.Accent.copy(alpha = 0.10f)
                                else DLColors.SurfaceContainerHigh,
                                RoundedCornerShape(10.dp),
                            )
                            .border(
                                0.5.dp,
                                if (active) DLColors.Accent else DLColors.OutlineVariant,
                                RoundedCornerShape(10.dp),
                            ),
                        contentAlignment = Alignment.Center,
                    ) {
                        Text(
                            text = ch,
                            style = MaterialTheme.typography.headlineMedium,
                            color = DLColors.OnSurface,
                            modifier = Modifier.alpha(if (ch.isEmpty()) 0f else 1f),
                        )
                    }
                }
            }
        },
    )
}
