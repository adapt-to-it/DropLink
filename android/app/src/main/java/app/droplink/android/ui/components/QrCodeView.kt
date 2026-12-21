package app.droplink.android.ui.components

import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import io.github.alexzhirkevich.qrose.options.QrBallShape
import io.github.alexzhirkevich.qrose.options.QrFrameShape
import io.github.alexzhirkevich.qrose.options.QrPixelShape
import io.github.alexzhirkevich.qrose.options.circle
import io.github.alexzhirkevich.qrose.options.roundCorners
import io.github.alexzhirkevich.qrose.rememberQrCodePainter

@Composable
fun QrCodeView(
    payload: String,
    modifier: Modifier = Modifier,
    sizeDp: Int = 220,
) {
    val painter = rememberQrCodePainter(data = payload) {
        shapes {
            ball = QrBallShape.circle()
            frame = QrFrameShape.roundCorners(0.25f)
            darkPixel = QrPixelShape.roundCorners()
        }
    }
    Image(
        painter = painter,
        contentDescription = "QR code",
        modifier = modifier
            .size(sizeDp.dp)
            .background(Color.White, RoundedCornerShape(16.dp))
            .padding(12.dp),
    )
}
