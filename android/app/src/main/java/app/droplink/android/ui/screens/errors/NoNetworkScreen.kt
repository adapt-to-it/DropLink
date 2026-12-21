package app.droplink.android.ui.screens.errors

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.WifiOff
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.stringResource
import it.adaptit.droplink.R
import androidx.compose.ui.unit.dp
import app.droplink.android.ui.components.AmbientBackground
import app.droplink.android.ui.components.EmptyState
import app.droplink.android.ui.theme.DLColors

@Composable
fun NoNetworkScreen(onRetry: () -> Unit) {
    AmbientBackground {
        Column(
            modifier = Modifier.fillMaxSize().padding(24.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.Center,
        ) {
            EmptyState(
                title = stringResource(R.string.no_network_title),
                description = stringResource(R.string.no_network_message),
                icon = Icons.Outlined.WifiOff,
            )
            Spacer(Modifier.height(24.dp))
            Button(
                onClick = onRetry,
                modifier = Modifier.fillMaxWidth(),
                colors = ButtonDefaults.buttonColors(containerColor = DLColors.Accent, contentColor = Color.Black),
            ) {
                Text(stringResource(R.string.button_retry))
            }
        }
    }
}
