package app.droplink.android.ui.components

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import app.droplink.android.ui.theme.DLColors

/**
 * Sfondo ambient: gradiente dark + blob glow statici per profondità.
 *
 * Performance: due layer Canvas, entrambi statici (zero ricomposizione,
 * zero animazione). Disegnati una volta al primo layout, poi non più
 * ridipinti finché la dimensione cambia.
 *
 * Composizione visiva: 3 blob radialGradient di colore brand sparsi
 * sullo schermo per dare profondità senza pesare. Un blob grande accent
 * verde in alto-centro, un blob medio viola/magenta in basso-destra,
 * un blob piccolo accent verde in basso-sinistra.
 *
 * Storico:
 * - Pre-perf: dot grid mesh ridipinta 20fps (≈156k drawCircle/s, ~80% CPU)
 * - Step 1: dot grid statica + glow animato (~60% CPU residuo per
 *   Brush.radialGradient ricreato ad ogni frame)
 * - Step 2: glow statico singolo (~17% CPU residuo, 60fps stabili)
 * - Ora: niente dot grid + 3 blob statici (analogo a iOS hero gradient)
 */
@Composable
fun AmbientBackground(
    modifier: Modifier = Modifier,
    @Suppress("UNUSED_PARAMETER") intensity: Float = 0.06f, // legacy, mantenuto per compat callsites
    accentGlowEnabled: Boolean = true,
    content: @Composable () -> Unit,
) {
    Box(
        modifier = modifier
            .fillMaxSize()
            .background(DLColors.Surface),
    ) {
        // Layer 0: gradient base verticale dark.
        Canvas(modifier = Modifier.fillMaxSize()) {
            drawRect(
                brush = Brush.verticalGradient(
                    colors = listOf(
                        Color(0xFF1A1820),
                        DLColors.Surface,
                        Color(0xFF0F0D13),
                    ),
                ),
                size = size,
            )
        }

        // Layer 1: blob glow statici per profondità.
        if (accentGlowEnabled) {
            Canvas(modifier = Modifier.fillMaxSize()) {
                val w = size.width
                val h = size.height
                val minDim = size.minDimension

                // Blob 1: verde brand grande, alto-centro (focus visivo principale)
                drawBlob(
                    color = DLColors.AmbientGlow,
                    cx = w * 0.5f,
                    cy = h * 0.18f,
                    radius = minDim * 0.65f,
                )

                // Blob 2: viola/magenta medio, basso-destra (accent2 per dualità)
                drawBlob(
                    color = DLColors.Accent2.copy(alpha = 0.18f),
                    cx = w * 0.85f,
                    cy = h * 0.78f,
                    radius = minDim * 0.45f,
                )

                // Blob 3: verde brand piccolo, basso-sinistra (bilanciamento)
                drawBlob(
                    color = DLColors.AmbientGlow.copy(alpha = 0.30f),
                    cx = w * 0.10f,
                    cy = h * 0.88f,
                    radius = minDim * 0.35f,
                )
            }
        }

        Box(modifier = Modifier.fillMaxSize()) { content() }
    }
}

private fun androidx.compose.ui.graphics.drawscope.DrawScope.drawBlob(
    color: Color,
    cx: Float,
    cy: Float,
    radius: Float,
) {
    drawCircle(
        brush = Brush.radialGradient(
            colors = listOf(color, Color.Transparent),
            center = Offset(cx, cy),
            radius = radius,
        ),
        radius = radius,
        center = Offset(cx, cy),
    )
}
