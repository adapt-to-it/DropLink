package app.droplink.android.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Close
import androidx.compose.material.icons.outlined.Laptop
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.droplink.android.ui.theme.DLColors
import app.droplink.android.util.formatBytes
import app.droplink.corebridge.TransferRequest
import it.adaptit.droplink.R

/**
 * Sheet di richiesta trasferimento in arrivo.
 *
 * Porting fedele di `flows.jsx:240-289` (TransferRequestSheet) e
 * iOS `TransferRequestView.swift`.
 */
@Composable
fun IncomingRequestSheet(
    request: TransferRequest,
    onAccept: () -> Unit,
    onReject: () -> Unit,
) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 20.dp, vertical = 16.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        // Header
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                stringResource(R.string.request_title),
                color = DLColors.OnSurface,
                fontSize = 17.sp,
                fontWeight = FontWeight.SemiBold,
            )
            Spacer(Modifier.weight(1f))
            Box(
                modifier = Modifier
                    .size(30.dp)
                    .clip(RoundedCornerShape(10.dp))
                    .background(Color.White.copy(alpha = 0.04f))
                    .clickable { onReject() },
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    Icons.Outlined.Close,
                    contentDescription = stringResource(R.string.button_close),
                    tint = DLColors.OnSurfaceMuted,
                    modifier = Modifier.size(14.dp),
                )
            }
        }

        // Peer header
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Box(
                modifier = Modifier
                    .size(48.dp)
                    .clip(RoundedCornerShape(14.dp))
                    .background(DLColors.Accent.copy(alpha = 0.16f))
                    .border(
                        0.5.dp,
                        DLColors.Accent.copy(alpha = 0.25f),
                        RoundedCornerShape(14.dp),
                    ),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    Icons.Outlined.Laptop,
                    contentDescription = null,
                    tint = DLColors.Accent,
                    modifier = Modifier.size(22.dp),
                )
            }
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    request.peerName.ifEmpty { stringResource(R.string.label_default_peer_name) },
                    color = DLColors.OnSurface,
                    fontSize = 15.sp,
                    fontWeight = FontWeight.Bold,
                    maxLines = 1,
                )
                Spacer(Modifier.height(2.dp))
                Text(
                    stringResource(if (request.isMultiFile) R.string.request_many_files else R.string.request_one_file),
                    color = DLColors.OnSurfaceMuted,
                    fontSize = 10.5.sp,
                    fontFamily = FontFamily.Monospace,
                )
            }
        }

        // Card meta
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(12.dp))
                .background(Color.Black.copy(alpha = 0.25f))
                .border(
                    0.5.dp,
                    Color.White.copy(alpha = 0.05f),
                    RoundedCornerShape(12.dp),
                )
                .padding(12.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            MetaRow(
                key = stringResource(R.string.request_size),
                value = if (request.totalBytes > 0) formatBytes(request.totalBytes) else "—",
            )
            MetaRow(
                key = stringResource(R.string.transfer_stat_file),
                value = guessTypeFromName(request.fileName),
            )
            MetaRow(
                key = "E2E",
                value = "TLS 1.3 ✓",
                valueColor = DLColors.Ok,
            )
        }

        // Azioni
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            ActionButton(
                label = stringResource(R.string.notification_action_reject),
                modifier = Modifier.weight(1f),
                onClick = onReject,
                bg = Brush.linearGradient(
                    colors = listOf(
                        DLColors.Danger.copy(alpha = 0.10f),
                        DLColors.Danger.copy(alpha = 0.10f),
                    ),
                ),
                borderColor = DLColors.Danger.copy(alpha = 0.35f),
                textColor = DLColors.Danger,
            )
            ActionButton(
                label = stringResource(R.string.notification_action_accept),
                modifier = Modifier.weight(1f),
                onClick = onAccept,
                bg = Brush.linearGradient(
                    colors = listOf(DLColors.AccentSoft, DLColors.AccentDeep),
                ),
                borderColor = DLColors.Accent.copy(alpha = 0.50f),
                textColor = Color.White,
            )
        }

        Spacer(Modifier.height(4.dp))
    }
}

@Composable
private fun MetaRow(key: String, value: String, valueColor: Color = DLColors.OnSurface) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            key,
            color = DLColors.OnSurfaceMuted,
            fontSize = 10.sp,
            fontFamily = FontFamily.Monospace,
            letterSpacing = 1.0.sp,
        )
        Spacer(Modifier.weight(1f))
        Text(
            value,
            color = valueColor,
            fontSize = 12.sp,
            fontFamily = FontFamily.Monospace,
        )
    }
}

@Composable
private fun ActionButton(
    label: String,
    modifier: Modifier,
    onClick: () -> Unit,
    bg: Brush,
    borderColor: Color,
    textColor: Color,
) {
    Box(
        modifier = modifier
            .clip(RoundedCornerShape(14.dp))
            .background(bg)
            .border(0.8.dp, borderColor, RoundedCornerShape(14.dp))
            .clickable(onClick = onClick)
            .padding(vertical = 14.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            label,
            color = textColor,
            fontSize = 15.sp,
            fontWeight = FontWeight.SemiBold,
        )
    }
}

private fun guessTypeFromName(name: String): String {
    val ext = name.substringAfterLast('.', "").uppercase()
    return if (ext.isBlank() || ext.length > 5) name.ifEmpty { "—" } else ext
}
