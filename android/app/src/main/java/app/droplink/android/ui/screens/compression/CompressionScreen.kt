package app.droplink.android.ui.screens.compression

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.droplink.android.ui.components.AmbientBackground
import app.droplink.android.ui.theme.DLColors
import it.adaptit.droplink.R

/**
 * Schermata "Preparando il file" — porting di
 * `Droplink APP android/onboarding.jsx:PreparingScreen`. Visibile durante:
 *
 *  1. Copia URI → cacheDir per file grandi (Kotlin, `FileResolver`).
 *  2. Compressione zip multi-file (core Rust, eventi `compression_*`).
 *
 * Lo stato vive in `PreparingRepository` (singleton). Quando il flag
 * `state.completed` diventa `true` triggeriamo `onCompleted()`; quando
 * `state.error != null` triggeriamo `onCompleted()` ma con la decisione UX
 * lasciata al chiamante (per ora chiude e torna alla Home).
 */
@Composable
fun CompressionScreen(
    onCancel: () -> Unit,
    onCompleted: () -> Unit,
    vm: PreparingViewModel = hiltViewModel(),
) {
    val state by vm.state.collectAsStateWithLifecycle()
    val animatedProgress by animateFloatAsState(
        targetValue = state.progress.coerceIn(0f, 1f),
        animationSpec = tween(durationMillis = 150),
        label = "preparing-progress",
    )

    LaunchedEffect(state.completed, state.error) {
        if (state.completed || state.error != null) onCompleted()
    }

    AmbientBackground {
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(start = 20.dp, end = 20.dp, top = 60.dp, bottom = 24.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(32.dp),
        ) {
            Spacer(Modifier.height(60.dp))

            // Title gradient
            Box(modifier = Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
                Text(
                    text = stringResource(R.string.preparing_title),
                    fontSize = 32.sp,
                    fontWeight = FontWeight.ExtraBold,
                    letterSpacing = (-0.8).sp,
                    textAlign = TextAlign.Center,
                    color = DLColors.Accent, // fallback color (gradient text non nativo Compose)
                )
            }

            // Card progress
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(20.dp))
                    .background(Color.White.copy(alpha = 0.025f))
                    .border(0.5.dp, Color.White.copy(alpha = 0.07f), RoundedCornerShape(20.dp))
                    .padding(horizontal = 18.dp, vertical = 20.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(14.dp),
            ) {
                LinearTrack(progress = animatedProgress)

                Text(
                    text = state.currentFile.ifBlank { "—" },
                    color = DLColors.OnSurfaceMuted,
                    fontSize = 12.sp,
                    fontFamily = FontFamily.Monospace,
                    letterSpacing = 0.3.sp,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )

                if (state.total > 0) {
                    Text(
                        text = stringResource(R.string.preparing_count, state.processed.coerceAtLeast(1), state.total),
                        color = DLColors.OnSurface,
                        fontSize = 15.sp,
                        fontWeight = FontWeight.Medium,
                    )
                }

                Text(
                    text = "${(animatedProgress * 100).toInt()}%",
                    color = DLColors.Accent,
                    fontSize = 16.sp,
                    fontWeight = FontWeight.Bold,
                    fontFamily = FontFamily.Monospace,
                    letterSpacing = 0.4.sp,
                )
            }

            Spacer(Modifier.weight(1f))

            // Cancel
            Box(
                modifier = Modifier
                    .clickable {
                        vm.cancel()
                        onCancel()
                    }
                    .padding(horizontal = 20.dp, vertical = 12.dp),
            ) {
                Text(
                    text = stringResource(R.string.button_cancel),
                    color = DLColors.Danger,
                    fontSize = 16.sp,
                    fontWeight = FontWeight.SemiBold,
                    letterSpacing = (-0.1).sp,
                )
            }
        }
    }
}

@Composable
private fun LinearTrack(progress: Float) {
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .height(8.dp)
            .clip(RoundedCornerShape(99.dp))
            .background(Color.Black.copy(alpha = 0.35f)),
    ) {
        Box(
            modifier = Modifier
                .fillMaxHeight()
                .fillMaxWidth(progress.coerceIn(0f, 1f))
                .clip(RoundedCornerShape(99.dp))
                .background(
                    brush = Brush.horizontalGradient(
                        colors = listOf(DLColors.Accent, DLColors.Accent2),
                    ),
                ),
        )
    }
}
