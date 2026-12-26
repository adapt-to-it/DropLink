package app.droplink.android.ui.screens.splash

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.border
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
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
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.outlined.Bolt
import androidx.compose.material.icons.outlined.Keyboard
import androidx.compose.material.icons.outlined.Search
import androidx.compose.material.icons.outlined.Settings
import androidx.compose.material.icons.outlined.Shield
import androidx.compose.material.icons.outlined.Storage
import androidx.compose.material.icons.outlined.VerifiedUser
import androidx.compose.material.icons.outlined.WifiTethering
import androidx.compose.foundation.Image
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import it.adaptit.droplink.R
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.droplink.android.ui.components.AmbientBackground
import app.droplink.android.ui.components.DLSpinner
import app.droplink.android.ui.theme.DLColors

@Composable
fun SplashScreen(
    onReady: () -> Unit,
    vm: SplashViewModel = hiltViewModel(),
) {
    val state by vm.state.collectAsStateWithLifecycle()

    LaunchedEffect(state.complete) {
        if (state.complete) onReady()
    }

    AmbientBackground {
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(horizontal = 20.dp)
                .padding(top = 80.dp, bottom = 24.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(28.dp),
        ) {
            HeroLogo()

            BootChecklist(state.steps)
        }
    }
}

@Composable
private fun HeroLogo() {
    Column(
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        Image(
            painter = painterResource(R.drawable.dl_app_icon),
            contentDescription = "DropLink",
            modifier = Modifier
                .size(96.dp)
                .clip(RoundedCornerShape(22.dp)),
        )
        Text(
            text = "DropLink",
            color = DLColors.OnSurface,
            fontSize = 28.sp,
            fontWeight = FontWeight.ExtraBold,
            style = MaterialTheme.typography.displaySmall.copy(
                fontWeight = FontWeight.ExtraBold,
            ),
        )
    }
}

@Composable
private fun BootChecklist(steps: List<SplashStep>) {
    val firstRunningIdx = steps.indexOfFirst { !it.done }

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(20.dp))
            .background(Color.White.copy(alpha = 0.025f))
            .border(
                width = 0.5.dp,
                color = Color.White.copy(alpha = 0.06f),
                shape = RoundedCornerShape(20.dp),
            )
            .padding(18.dp),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        steps.forEachIndexed { idx, step ->
            val running = idx == firstRunningIdx
            BootChecklistRow(step = step, running = running)
        }
    }
}

@Composable
private fun BootChecklistRow(step: SplashStep, running: Boolean) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 6.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        StatusCircle(done = step.done, running = running)

        Icon(
            imageVector = iconFor(step.id),
            contentDescription = null,
            tint = when {
                step.done -> DLColors.Ok
                running -> DLColors.Accent
                else -> Color.White.copy(alpha = 0.28f)
            },
            modifier = Modifier.size(18.dp),
        )

        Text(
            text = stringResource(step.label),
            fontSize = 14.5.sp,
            fontWeight = FontWeight.Medium,
            color = if (step.done || running) DLColors.OnSurface else Color.White.copy(alpha = 0.34f),
        )
    }
}

@Composable
private fun StatusCircle(done: Boolean, running: Boolean) {
    val bg = when {
        done -> DLColors.Ok.copy(alpha = 0.85f)
        running -> Color.White.copy(alpha = 0.04f)
        else -> Color.White.copy(alpha = 0.02f)
    }
    Box(
        modifier = Modifier
            .size(22.dp)
            .clip(CircleShape)
            .background(bg)
            .then(
                if (running) Modifier.border(
                    width = 1.dp,
                    color = DLColors.Accent.copy(alpha = 0.50f),
                    shape = CircleShape,
                ) else Modifier,
            ),
        contentAlignment = Alignment.Center,
    ) {
        when {
            done -> Icon(
                imageVector = Icons.Filled.Check,
                contentDescription = null,
                tint = Color(0xFF052014),
                modifier = Modifier.size(13.dp),
            )
            running -> DLSpinner(sizeDp = 12, strokeWidth = 1.6f)
            else -> {}
        }
    }
}

private fun iconFor(id: String): ImageVector = when (id) {
    "cert" -> Icons.Outlined.VerifiedUser
    "perms" -> Icons.Outlined.Shield
    "settings" -> Icons.Outlined.Settings
    "server" -> Icons.Outlined.Storage
    "radio" -> Icons.Outlined.WifiTethering
    "events" -> Icons.Outlined.Bolt
    "search" -> Icons.Outlined.Search
    "keyboard" -> Icons.Outlined.Keyboard
    else -> Icons.Outlined.Bolt
}
