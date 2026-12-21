package app.droplink.android.ui.screens.transfer

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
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
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Close
import androidx.compose.material.icons.outlined.Computer
import androidx.compose.material.icons.outlined.InsertDriveFile
import androidx.compose.material.icons.outlined.Laptop
import androidx.compose.material.icons.outlined.Smartphone
import androidx.compose.material.icons.outlined.Tablet
import androidx.compose.material3.Icon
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
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.droplink.android.ui.components.AmbientBackground
import app.droplink.android.ui.components.AppHeader
import app.droplink.android.ui.components.HeaderIconButton
import app.droplink.android.ui.components.LiveDot
import app.droplink.android.ui.components.RingProgress
import app.droplink.android.ui.theme.DLColors
import app.droplink.android.util.formatBytes
import app.droplink.android.util.formatDuration
import app.droplink.android.util.formatSpeed
import androidx.compose.ui.res.stringResource
import it.adaptit.droplink.R
import app.droplink.corebridge.TransferInfo

@Composable
fun TransferProgressScreen(
    transferId: String,
    onCompleted: (String) -> Unit,
    onFailed: (String) -> Unit,
    onCancel: () -> Unit,
    vm: TransferProgressViewModel = hiltViewModel(),
) {
    LaunchedEffect(transferId) { vm.bind(transferId) }

    val state by vm.state.collectAsStateWithLifecycle()

    val failedLabel = stringResource(R.string.transfer_failed)
    LaunchedEffect(state.state) {
        when (state.state) {
            TransferInfo.TransferState.COMPLETED -> onCompleted(state.transferId)
            TransferInfo.TransferState.FAILED -> onFailed(failedLabel)
            TransferInfo.TransferState.CANCELLED -> onCancel()
            else -> Unit
        }
    }

    val isSend = state.direction == TransferInfo.Direction.SEND
    val headerTitle = if (isSend) stringResource(R.string.transfer_title_send) else stringResource(R.string.transfer_title_receive)
    val statusLabel = if (isSend) stringResource(R.string.transfer_status_sending) else stringResource(R.string.transfer_status_receiving)
    val peerBadge = if (isSend) stringResource(R.string.transfer_peer_role_receives) else stringResource(R.string.transfer_peer_role_sends)

    AmbientBackground {
        Column(modifier = Modifier.fillMaxSize()) {
            AppHeader(
                title = headerTitle,
                leading = {
                    HeaderIconButton(
                        icon = Icons.Outlined.Close,
                        contentDescription = stringResource(R.string.button_close),
                        onClick = onCancel,
                    )
                },
            )

            LazyColumn(
                modifier = Modifier.fillMaxSize(),
                contentPadding = PaddingValues(start = 16.dp, end = 16.dp, bottom = 24.dp),
                verticalArrangement = Arrangement.spacedBy(14.dp),
            ) {
                item {
                    ProgressHero(
                        statusLabel = statusLabel,
                        progress = computeProgress(state.sessionBytes, state.sessionTotalBytes),
                        sentBytes = state.sessionBytes,
                        totalBytes = state.sessionTotalBytes,
                        speedBps = state.speedBps,
                        etaSecs = state.etaSecs,
                    )
                }
                item {
                    PeerCard(
                        name = state.peerName.ifBlank { stringResource(R.string.label_default_peer_name) },
                        os = "",
                        network = networkLabel(state.network),
                        badge = peerBadge,
                    )
                }
                item {
                    FileCard(
                        fileName = state.fileName.ifBlank { "—" },
                        sizeBytes = state.totalBytes,
                    )
                }
                item { CancelButton(onClick = { vm.cancel(state.transferId); onCancel() }) }
            }
        }
    }
}

private fun computeProgress(sent: Long, total: Long): Float =
    if (total > 0) (sent.toFloat() / total).coerceIn(0f, 1f) else 0f

@Composable
private fun networkLabel(network: String): String = when (network.lowercase()) {
    "lan" -> stringResource(R.string.transfer_network_lan)
    "p2p" -> stringResource(R.string.transfer_network_p2p)
    "relay" -> stringResource(R.string.transfer_network_relay)
    else -> "—"
}

@Composable
private fun ProgressHero(
    statusLabel: String,
    progress: Float,
    sentBytes: Long,
    totalBytes: Long,
    speedBps: Long,
    etaSecs: Long,
) {
    GlassFrame(padding = 22.dp) {
        Column(modifier = Modifier.fillMaxWidth()) {
            // Status row: live dot + label
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                LiveDot(size = 6, color = DLColors.Accent)
                Text(
                    statusLabel,
                    color = DLColors.OnSurface,
                    fontSize = 10.5.sp,
                    fontWeight = FontWeight.Bold,
                    fontFamily = FontFamily.Monospace,
                    letterSpacing = 1.6.sp,
                )
            }

            Spacer(Modifier.height(14.dp))

            Box(
                modifier = Modifier.fillMaxWidth(),
                contentAlignment = Alignment.Center,
            ) {
                RingProgress(progress = progress, sizeDp = 180) {
                    Column(
                        horizontalAlignment = Alignment.CenterHorizontally,
                        verticalArrangement = Arrangement.spacedBy(2.dp),
                    ) {
                        Row(verticalAlignment = Alignment.Bottom) {
                            Text(
                                "${(progress * 100).toInt()}",
                                color = DLColors.OnSurface,
                                fontSize = 46.sp,
                                fontWeight = FontWeight.Bold,
                                fontFamily = FontFamily.Monospace,
                                letterSpacing = (-1).sp,
                            )
                            Text(
                                "%",
                                color = DLColors.OnSurfaceMuted,
                                fontSize = 22.sp,
                                fontWeight = FontWeight.Bold,
                                fontFamily = FontFamily.Monospace,
                                modifier = Modifier.padding(bottom = 6.dp),
                            )
                        }
                        Text(
                            text = bytesProgressLabel(sentBytes, totalBytes),
                            color = DLColors.OnSurfaceMuted,
                            fontSize = 11.sp,
                            fontFamily = FontFamily.Monospace,
                            letterSpacing = 0.8.sp,
                        )
                    }
                }
            }

            Spacer(Modifier.height(14.dp))

            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                StatTile(
                    label = stringResource(R.string.transfer_stat_speed),
                    value = formatSpeed(speedBps),
                    modifier = Modifier.weight(1f),
                )
                StatTile(
                    label = stringResource(R.string.transfer_stat_remaining),
                    value = if (etaSecs > 0) formatDuration(etaSecs) else "—",
                    modifier = Modifier.weight(1f),
                )
            }
        }
    }
}

private fun bytesProgressLabel(sent: Long, total: Long): String {
    if (total <= 0) return "—"
    return "${formatBytes(sent)} / ${formatBytes(total)}"
}

@Composable
private fun StatTile(label: String, value: String, modifier: Modifier = Modifier) {
    Column(
        modifier = modifier
            .clip(RoundedCornerShape(12.dp))
            .background(Color.White.copy(alpha = 0.025f))
            .border(0.5.dp, Color.White.copy(alpha = 0.05f), RoundedCornerShape(12.dp))
            .padding(horizontal = 12.dp, vertical = 10.dp),
    ) {
        Text(
            label,
            color = DLColors.OnSurfaceMuted,
            fontSize = 9.sp,
            letterSpacing = 1.sp,
            fontFamily = FontFamily.Monospace,
        )
        Spacer(Modifier.height(2.dp))
        Text(
            value,
            color = DLColors.OnSurface,
            fontSize = 16.sp,
            fontWeight = FontWeight.Bold,
            letterSpacing = 0.3.sp,
            fontFamily = FontFamily.Monospace,
        )
    }
}

@Composable
private fun PeerCard(name: String, os: String, network: String, badge: String) {
    GlassFrame(padding = 14.dp) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Box(
                modifier = Modifier
                    .size(42.dp)
                    .clip(RoundedCornerShape(12.dp))
                    .background(DLColors.Accent.copy(alpha = 0.14f))
                    .border(0.5.dp, DLColors.Accent.copy(alpha = 0.22f), RoundedCornerShape(12.dp)),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = iconForOs(os),
                    contentDescription = null,
                    tint = DLColors.Accent,
                    modifier = Modifier.size(20.dp),
                )
            }
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = name,
                    color = DLColors.OnSurface,
                    fontSize = 14.sp,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Spacer(Modifier.height(2.dp))
                Text(
                    text = network,
                    color = DLColors.OnSurfaceMuted,
                    fontSize = 10.5.sp,
                    fontFamily = FontFamily.Monospace,
                    letterSpacing = 0.2.sp,
                )
            }
            Box(
                modifier = Modifier
                    .clip(RoundedCornerShape(6.dp))
                    .background(DLColors.Ok.copy(alpha = 0.16f))
                    .padding(horizontal = 8.dp, vertical = 3.dp),
            ) {
                Text(
                    badge,
                    color = DLColors.Ok,
                    fontSize = 9.5.sp,
                    fontWeight = FontWeight.Bold,
                    fontFamily = FontFamily.Monospace,
                    letterSpacing = 0.5.sp,
                )
            }
        }
    }
}

private fun iconForOs(os: String): ImageVector = when (os.lowercase()) {
    "android", "ios" -> Icons.Outlined.Smartphone
    "ipados", "tablet" -> Icons.Outlined.Tablet
    "macos", "mac" -> Icons.Outlined.Laptop
    "windows" -> Icons.Outlined.Computer
    else -> Icons.Outlined.Laptop
}

@Composable
private fun FileCard(fileName: String, sizeBytes: Long) {
    GlassFrame(padding = 14.dp) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Icon(
                imageVector = Icons.Outlined.InsertDriveFile,
                contentDescription = null,
                tint = DLColors.OnSurfaceMuted,
                modifier = Modifier.size(16.dp),
            )
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = fileName,
                    color = DLColors.OnSurface,
                    fontSize = 12.sp,
                    fontFamily = FontFamily.Monospace,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Spacer(Modifier.height(2.dp))
                Text(
                    stringResource(R.string.transfer_file_count, 1, 1),
                    color = DLColors.OnSurfaceMuted,
                    fontSize = 10.sp,
                    fontFamily = FontFamily.Monospace,
                    letterSpacing = 0.3.sp,
                )
            }
            Text(
                text = if (sizeBytes > 0) formatBytes(sizeBytes) else "—",
                color = DLColors.OnSurfaceMuted,
                fontSize = 10.sp,
                fontFamily = FontFamily.Monospace,
                letterSpacing = 0.5.sp,
            )
        }
    }
}

@Composable
private fun CancelButton(onClick: () -> Unit) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(top = 6.dp)
            .clip(RoundedCornerShape(14.dp))
            .background(DLColors.Danger.copy(alpha = 0.08f))
            .border(0.5.dp, DLColors.Danger.copy(alpha = 0.20f), RoundedCornerShape(14.dp))
            .clickable(onClick = onClick)
            .padding(14.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Spacer(Modifier.weight(1f))
        Icon(
            imageVector = Icons.Outlined.Close,
            contentDescription = null,
            tint = DLColors.Danger,
            modifier = Modifier.size(14.dp),
        )
        Text(
            stringResource(R.string.transfer_button_cancel),
            color = DLColors.Danger,
            fontSize = 14.sp,
            fontWeight = FontWeight.SemiBold,
            letterSpacing = (-0.1).sp,
        )
        Spacer(Modifier.weight(1f))
    }
}

@Composable
private fun GlassFrame(padding: androidx.compose.ui.unit.Dp = 0.dp, content: @Composable () -> Unit) {
    val shape = RoundedCornerShape(18.dp)
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(
                brush = Brush.verticalGradient(
                    colors = listOf(
                        Color.White.copy(alpha = 0.08f),
                        Color.White.copy(alpha = 0.04f),
                    ),
                ),
            )
            .border(0.5.dp, DLColors.GlassStroke, shape)
            .padding(padding),
    ) { content() }
}
