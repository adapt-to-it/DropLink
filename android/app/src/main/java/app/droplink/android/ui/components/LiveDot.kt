package app.droplink.android.ui.components

import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.State
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import app.droplink.android.ui.theme.DLColors

/**
 * Dot pulsante per stato online.
 *
 * Performance: usa `Modifier.drawBehind` invece di `Canvas` composable.
 * Le letture di pulse/ring avvengono dentro il blocco draw che gira in
 * fase di draw, NON in fase di composition. L'animazione triggera SOLO
 * ridraw del LiveDot (skip composition + skip layout) invece di forzare
 * ricomposizione del parent ogni 16ms come faceva il vecchio Canvas
 * composable che leggeva gli stati in fase di composition.
 *
 * Pre-fix: 2 LiveDot in Home → ~75% del framerate idle (45fps sostenuto)
 * con CPU main 60-70%. Post-fix: stesso 60% CPU residuo era causato dal
 * glow animato di AmbientBackground; LiveDot da solo costa <5% CPU.
 */
@Composable
fun LiveDot(
    modifier: Modifier = Modifier,
    color: Color = DLColors.Accent,
    size: Int = 10,
) {
    val transition = rememberInfiniteTransition(label = "live-dot")
    // NOTA: NON unwrap con `by` — vogliamo State<Float>, non Float. Leggere
    // .value dentro drawBehind permette al sistema Compose di osservare la
    // dipendenza in DRAW phase invece che in COMPOSITION phase.
    val pulseState: State<Float> = transition.animateFloat(
        initialValue = 0.4f,
        targetValue = 1f,
        animationSpec = infiniteRepeatable(
            animation = tween(1200, easing = LinearEasing),
            repeatMode = RepeatMode.Reverse,
        ),
        label = "pulse",
    )
    val ringState: State<Float> = transition.animateFloat(
        initialValue = 0f,
        targetValue = 1f,
        animationSpec = infiniteRepeatable(
            animation = tween(1500, easing = LinearEasing),
            repeatMode = RepeatMode.Restart,
        ),
        label = "ring",
    )

    Spacer(
        modifier = modifier
            .size(size.dp)
            .drawBehind {
                val pulse = pulseState.value
                val ring = ringState.value
                drawCircle(
                    color = color.copy(alpha = (1f - ring) * 0.5f),
                    radius = (this.size.minDimension / 2f) * (0.5f + ring),
                )
                drawCircle(
                    color = color.copy(alpha = pulse),
                    radius = this.size.minDimension / 2.2f,
                )
            },
    )
}
