package app.droplink.android.ui.screens.waiting

import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Computer
import androidx.compose.material.icons.outlined.Laptop
import androidx.compose.material.icons.outlined.Smartphone
import androidx.compose.material.icons.outlined.Tablet
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.scale
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.res.stringResource
import it.adaptit.droplink.R
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.droplink.android.data.WaitingPhase
import app.droplink.android.data.WaitingState
import app.droplink.android.ui.components.AmbientBackground
import app.droplink.android.ui.theme.DLColors
import kotlinx.coroutines.delay

@Composable
fun WaitingTransferScreen(
    onClosed: () -> Unit,
    vm: WaitingViewModel = hiltViewModel(),
) {
    val state by vm.state.collectAsStateWithLifecycle()

    // Quando lo state diventa null:
    //  - per Started/Failed (caso comune) il TransferRouter sta già navigando
    //    (popUpTo Home) e ci rimuove dallo stack — non dobbiamo popare noi,
    //    altrimenti vinciamo la race e l'utente torna a Home.
    //  - per cancel utente, il bottone Annulla chiama direttamente onClosed.
    //  - per error path edge (es. publish fallita, timeout): non c'è router
    //    che ci toglie. Aspettiamo 1.5s e se siamo ancora qui facciamo pop.
    LaunchedEffect(state) {
        if (state == null) {
            kotlinx.coroutines.delay(1500)
            onClosed()
        }
    }

    val s = state ?: return

    AmbientBackground {
        Column(
            modifier = Modifier.fillMaxSize().padding(horizontal = 24.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Spacer(Modifier.height(60.dp))
            val title = when (s.phase) {
                WaitingPhase.PREPARING -> stringResource(R.string.waiting_status_preparing)
                WaitingPhase.WAITING -> stringResource(R.string.waiting_status_waiting_accept)
            }
            Text(
                title,
                color = DLColors.OnSurface,
                fontSize = 22.sp,
                fontWeight = FontWeight.Bold,
                textAlign = TextAlign.Center,
            )
            Spacer(Modifier.height(28.dp))

            PulseRings(peerOs = s.peerOs)

            Spacer(Modifier.height(28.dp))

            PeerCard(state = s)

            Spacer(Modifier.height(20.dp))

            ElapsedTimer(startedAtMs = s.startedAtMs, phase = s.phase)

            Spacer(Modifier.weight(1f))

            Text(
                stringResource(R.string.button_cancel),
                color = DLColors.Danger,
                fontSize = 16.sp,
                fontWeight = FontWeight.SemiBold,
                modifier = Modifier
                    .padding(bottom = 24.dp)
                    .clickable {
                        vm.cancel()
                        onClosed()
                    },
            )
        }
    }
}

@Composable
private fun PulseRings(peerOs: String) {
    val transition = rememberInfiniteTransition(label = "waiting-pulse")
    val scaleA by transition.animateFloat(
        initialValue = 1f,
        targetValue = 1.10f,
        animationSpec = infiniteRepeatable(
            animation = tween(durationMillis = 1400, easing = LinearEasing),
            repeatMode = RepeatMode.Reverse,
        ),
        label = "scaleA",
    )
    val scaleB by transition.animateFloat(
        initialValue = 1f,
        targetValue = 1.15f,
        animationSpec = infiniteRepeatable(
            animation = tween(durationMillis = 1400, easing = LinearEasing),
            repeatMode = RepeatMode.Reverse,
        ),
        label = "scaleB",
    )

    Box(
        modifier = Modifier.size(220.dp),
        contentAlignment = Alignment.Center,
    ) {
        // Outer 220
        Box(
            modifier = Modifier
                .size(220.dp)
                .clip(CircleShape)
                .border(1.dp, DLColors.Accent.copy(alpha = 0.15f), CircleShape),
        )
        Box(
            modifier = Modifier
                .size(170.dp)
                .scale(scaleA)
                .clip(CircleShape)
                .border(1.dp, DLColors.Accent.copy(alpha = 0.30f), CircleShape),
        )
        Box(
            modifier = Modifier
                .size(120.dp)
                .scale(scaleB)
                .clip(CircleShape)
                .border(1.dp, DLColors.Accent.copy(alpha = 0.50f), CircleShape),
        )
        // Inner filled 80
        Box(
            modifier = Modifier
                .size(80.dp)
                .clip(CircleShape)
                .background(DLColors.Accent.copy(alpha = 0.18f))
                .border(1.dp, DLColors.Accent, CircleShape),
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                imageVector = iconForOs(peerOs),
                contentDescription = null,
                tint = DLColors.Accent,
                modifier = Modifier.size(38.dp),
            )
        }
    }
}

@Composable
private fun PeerCard(state: WaitingState) {
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(18.dp))
            .background(
                brush = Brush.verticalGradient(
                    colors = listOf(
                        Color.White.copy(alpha = 0.08f),
                        Color.White.copy(alpha = 0.04f),
                    ),
                ),
            )
            .border(0.5.dp, DLColors.GlassStroke, RoundedCornerShape(18.dp))
            .padding(horizontal = 20.dp, vertical = 16.dp),
        contentAlignment = Alignment.Center,
    ) {
        Column(horizontalAlignment = Alignment.CenterHorizontally) {
            Text(
                state.peerName,
                color = DLColors.OnSurface,
                fontSize = 16.sp,
                fontWeight = FontWeight.SemiBold,
            )
            Spacer(Modifier.height(4.dp))
            Row(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                if (state.peerIp.isNotEmpty()) {
                    MonoMuted(state.peerIp)
                }
                if (state.peerIp.isNotEmpty() && state.peerOs.isNotEmpty()) {
                    Text("·", color = DLColors.OnSurfaceFaint, fontSize = 9.sp)
                }
                if (state.peerOs.isNotEmpty()) {
                    MonoMuted(state.peerOs.uppercase())
                }
            }
        }
    }
}

@Composable
private fun ElapsedTimer(startedAtMs: Long, phase: WaitingPhase) {
    var nowMs by remember { mutableLongStateOf(System.currentTimeMillis()) }
    LaunchedEffect(startedAtMs) {
        while (true) {
            nowMs = System.currentTimeMillis()
            delay(1000)
        }
    }
    val elapsedSec = ((nowMs - startedAtMs) / 1000L).coerceAtLeast(0)
    val mm = elapsedSec / 60
    val ss = elapsedSec % 60
    val timer = "%02d:%02d".format(mm, ss)

    val hint = when (phase) {
        WaitingPhase.PREPARING -> stringResource(R.string.waiting_hint_encrypting)
        WaitingPhase.WAITING -> stringResource(R.string.waiting_hint_waiting_response)
    }

    Column(horizontalAlignment = Alignment.CenterHorizontally) {
        Text(
            timer,
            color = DLColors.OnSurfaceMuted,
            fontSize = 13.sp,
            fontWeight = FontWeight.SemiBold,
            fontFamily = FontFamily.Monospace,
        )
        Spacer(Modifier.height(4.dp))
        Text(
            hint,
            color = DLColors.OnSurfaceFaint,
            fontSize = 10.sp,
            fontFamily = FontFamily.Monospace,
            textAlign = TextAlign.Center,
        )
    }
}

@Composable
private fun MonoMuted(text: String) {
    Text(
        text = text,
        color = DLColors.OnSurfaceMuted,
        fontSize = 11.sp,
        fontFamily = FontFamily.Monospace,
    )
}

private fun iconForOs(os: String): ImageVector = when (os.lowercase()) {
    "ios", "android" -> Icons.Outlined.Smartphone
    "ipados", "tablet" -> Icons.Outlined.Tablet
    "macos", "mac" -> Icons.Outlined.Laptop
    "windows" -> Icons.Outlined.Computer
    else -> Icons.Outlined.Laptop
}
