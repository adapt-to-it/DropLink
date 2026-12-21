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
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.outlined.Computer
import androidx.compose.material.icons.outlined.InsertDriveFile
import androidx.compose.material.icons.outlined.Laptop
import androidx.compose.material.icons.outlined.OpenInNew
import androidx.compose.material.icons.outlined.Smartphone
import androidx.compose.material.icons.outlined.Tablet
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import it.adaptit.droplink.R
import androidx.core.content.FileProvider
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import android.content.Intent
import android.net.Uri
import android.webkit.MimeTypeMap
import android.widget.Toast
import app.droplink.android.data.TransferRepository
import app.droplink.android.ui.components.AmbientBackground
import app.droplink.android.ui.components.AppHeader
import app.droplink.android.ui.theme.DLColors
import app.droplink.android.util.formatBytes
import app.droplink.android.util.formatDuration
import app.droplink.android.util.formatSpeed
import app.droplink.corebridge.TransferInfo
import java.io.File

@Composable
fun TransferCompletedScreen(
    transferId: String,
    onDone: () -> Unit,
    vm: TransferCompletedViewModel = hiltViewModel(),
) {
    val last by vm.lastCompleted.collectAsStateWithLifecycle(initialValue = null)
    val received by vm.lastReceived.collectAsStateWithLifecycle()
    val info: TransferInfo? = last?.takeIf { it.id == transferId } ?: last

    val session by vm.session.collectAsStateWithLifecycle()
    val filesDone = (session?.filesDone ?: 0L).toInt()
    val filesTotal = (session?.filesTotal ?: 0L).toInt()
    // La sessione somma tutti i file; transfer_completed porta solo l'ultimo (60 file → «200 kB»).
    val totalBytes = session?.bytes ?: info?.totalBytes ?: 0L
    val elapsed = session?.elapsedSecs?.toLong() ?: 0L
    val avgBps = session?.avgSpeedBps ?: 0L
    val title = if (session?.outcome == "partial") {
        stringResource(R.string.partial, filesDone, filesTotal)
    } else {
        stringResource(R.string.completed_message)
    }
    val peerName = session?.peerName?.takeIf { it.isNotBlank() }
        ?: info?.peerId?.takeIf { it.isNotBlank() } ?: stringResource(R.string.label_default_peer_name)
    val isReceive = info?.direction == TransferInfo.Direction.RECEIVE

    AmbientBackground {
        Column(modifier = Modifier.fillMaxSize()) {
            AppHeader(title = stringResource(R.string.completed_title))

            LazyColumn(
                modifier = Modifier.fillMaxSize(),
                contentPadding = PaddingValues(start = 16.dp, end = 16.dp, bottom = 24.dp),
                verticalArrangement = Arrangement.spacedBy(14.dp),
            ) {
                item { CompletedHero(title = title, fileCount = filesDone, totalBytes = totalBytes, elapsedSecs = elapsed) }
                if (isReceive && received != null) {
                    item { ReceivedFileCard(received = received!!, fallbackName = info?.fileName) }
                }
                item { StatsRow(filesDone = filesDone, filesTotal = filesTotal, avgBps = avgBps, elapsedSecs = elapsed) }
                item { PeerCard(name = peerName, os = info?.network ?: "") }
                item { DoneButton(onClick = onDone) }
            }
        }
    }
}

@Composable
private fun ReceivedFileCard(
    received: TransferRepository.ReceivedFile,
    fallbackName: String?,
) {
    val context = LocalContext.current
    val file = remember(received.path) { File(received.path) }
    val displayName = received.path.substringAfterLast('/')
        .ifEmpty { fallbackName.orEmpty() }
        .ifEmpty { stringResource(R.string.completed_default_file_name) }
    val ext = displayName.substringAfterLast('.', "").lowercase()
    val mime = remember(ext) {
        MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext) ?: "*/*"
    }

    GlassFrame(padding = 12.dp) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Box(
                modifier = Modifier
                    .size(40.dp)
                    .clip(RoundedCornerShape(10.dp))
                    .background(DLColors.Accent.copy(alpha = 0.16f))
                    .border(0.5.dp, DLColors.Accent.copy(alpha = 0.28f), RoundedCornerShape(10.dp)),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = Icons.Outlined.InsertDriveFile,
                    contentDescription = null,
                    tint = DLColors.Accent,
                    modifier = Modifier.size(18.dp),
                )
                if (ext.isNotBlank() && ext.length <= 4) {
                    Box(
                        modifier = Modifier
                            .align(Alignment.BottomEnd)
                            .clip(RoundedCornerShape(3.dp))
                            .background(DLColors.Accent)
                            .padding(horizontal = 3.dp, vertical = 1.dp),
                    ) {
                        Text(
                            ext.uppercase(),
                            color = Color(0xFF0A0F1C),
                            fontSize = 6.5.sp,
                            fontWeight = FontWeight.Bold,
                            fontFamily = FontFamily.Monospace,
                            letterSpacing = 0.3.sp,
                        )
                    }
                }
            }
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = displayName,
                    color = DLColors.OnSurface,
                    fontSize = 13.sp,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 1,
                )
                Spacer(Modifier.height(2.dp))
                Text(
                    text = if (received.sizeBytes > 0) formatBytes(received.sizeBytes) else "—",
                    color = DLColors.OnSurfaceMuted,
                    fontSize = 10.5.sp,
                    fontFamily = FontFamily.Monospace,
                )
            }
            OpenInlineButton(onClick = { openReceived(context, received, file, mime) })
        }
    }
}

@Composable
private fun OpenInlineButton(onClick: () -> Unit) {
    Column(
        modifier = Modifier
            .clip(RoundedCornerShape(10.dp))
            .clickable(onClick = onClick)
            .padding(horizontal = 8.dp, vertical = 4.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        Box(
            modifier = Modifier
                .size(28.dp)
                .clip(RoundedCornerShape(8.dp))
                .background(
                    brush = Brush.linearGradient(
                        colors = listOf(
                            DLColors.AccentSoft.copy(alpha = 0.30f),
                            DLColors.AccentDeep.copy(alpha = 0.25f),
                        ),
                    ),
                )
                .border(0.5.dp, DLColors.Accent.copy(alpha = 0.35f), RoundedCornerShape(8.dp)),
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                imageVector = Icons.Outlined.OpenInNew,
                contentDescription = stringResource(R.string.completed_button_open),
                tint = DLColors.Accent,
                modifier = Modifier.size(14.dp),
            )
        }
        Text(
            stringResource(R.string.completed_button_open),
            color = DLColors.OnSurfaceMuted,
            fontSize = 8.5.sp,
            fontWeight = FontWeight.Medium,
            letterSpacing = 0.3.sp,
        )
    }
}

private fun fileProviderUri(context: android.content.Context, file: File): Uri? = runCatching {
    FileProvider.getUriForFile(
        context,
        "${context.packageName}.fileprovider",
        file,
    )
}.getOrNull()

private fun openReceived(
    context: android.content.Context,
    received: TransferRepository.ReceivedFile,
    file: File,
    mime: String,
) {
    // Preferenza: URI MediaStore (file pubblicato in Downloads/DropLink).
    // Fallback: FileProvider su file scoped (caso publish fallita).
    val uri: Uri? = received.contentUri?.let { Uri.parse(it) }
        ?: if (file.exists()) fileProviderUri(context, file) else null
    if (uri == null) {
        Toast.makeText(context, context.getString(R.string.completed_error_file_not_found), Toast.LENGTH_SHORT).show()
        return
    }
    val intent = Intent(Intent.ACTION_VIEW).apply {
        setDataAndType(uri, mime)
        addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
    }
    val chooser = Intent.createChooser(intent, context.getString(R.string.completed_chooser_open_with))
        .apply { addFlags(Intent.FLAG_ACTIVITY_NEW_TASK) }
    runCatching { context.startActivity(chooser) }.onFailure {
        Toast.makeText(context, context.getString(R.string.completed_error_no_app), Toast.LENGTH_SHORT).show()
    }
}

@Composable
private fun CompletedHero(title: String, fileCount: Int, totalBytes: Long, elapsedSecs: Long) {
    GlassFrame(padding = 24.dp) {
        Column(
            modifier = Modifier.fillMaxWidth().padding(vertical = 14.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Box(
                modifier = Modifier
                    .size(96.dp)
                    .clip(CircleShape)
                    .background(
                        brush = Brush.linearGradient(
                            colors = listOf(
                                DLColors.Ok.copy(alpha = 0.30f),
                                DLColors.Ok.copy(alpha = 0.15f),
                            ),
                        ),
                    )
                    .border(0.5.dp, DLColors.Ok.copy(alpha = 0.45f), CircleShape),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = Icons.Filled.Check,
                    contentDescription = null,
                    tint = DLColors.Ok,
                    modifier = Modifier.size(44.dp),
                )
            }

            Column(horizontalAlignment = Alignment.CenterHorizontally) {
                Text(
                    text = title,
                    color = DLColors.OnSurface,
                    fontSize = 26.sp,
                    fontWeight = FontWeight.Bold,
                    letterSpacing = (-0.5).sp,
                    textAlign = TextAlign.Center,
                )
                Spacer(Modifier.height(6.dp))
                Text(
                    text = subtitle(fileCount, totalBytes, elapsedSecs),
                    color = DLColors.OnSurfaceMuted,
                    fontSize = 13.5.sp,
                    textAlign = TextAlign.Center,
                )
            }
        }
    }
}

private fun subtitle(fileCount: Int, totalBytes: Long, elapsedSecs: Long): String {
    val sizeStr = if (totalBytes > 0) formatBytes(totalBytes) else null
    val verb = if (fileCount == 1) "consegnato" else "consegnati"
    val base = if (sizeStr != null) "$fileCount file · $sizeStr $verb" else "$fileCount file $verb"
    return if (elapsedSecs > 0) "$base in ${elapsedSecs}s" else base
}

@Composable
private fun StatsRow(filesDone: Int, filesTotal: Int, avgBps: Long, elapsedSecs: Long) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        StatTile(
            label = stringResource(R.string.transfer_stat_file),
            value = stringResource(R.string.transfer_file_count, filesDone, filesTotal),
            modifier = Modifier.weight(1f),
        )
        StatTile(
            label = stringResource(R.string.transfer_stat_speed),
            value = formatSpeed(avgBps),
            modifier = Modifier.weight(1f),
        )
        StatTile(
            label = stringResource(R.string.transfer_stat_time),
            value = if (elapsedSecs > 0) formatDuration(elapsedSecs) else "—",
            modifier = Modifier.weight(1f),
        )
    }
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
private fun PeerCard(name: String, os: String) {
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
                    .background(DLColors.Ok.copy(alpha = 0.16f))
                    .border(0.5.dp, DLColors.Ok.copy(alpha = 0.28f), RoundedCornerShape(12.dp)),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = iconForOs(os),
                    contentDescription = null,
                    tint = DLColors.Ok,
                    modifier = Modifier.size(20.dp),
                )
            }
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = name,
                    color = DLColors.OnSurface,
                    fontSize = 14.sp,
                    fontWeight = FontWeight.SemiBold,
                )
                Spacer(Modifier.height(2.dp))
                Text(
                    text = stringResource(R.string.completed_peer_status_delivered),
                    color = DLColors.OnSurfaceMuted,
                    fontSize = 10.5.sp,
                    fontFamily = FontFamily.Monospace,
                )
            }
            Icon(
                imageVector = Icons.Filled.Check,
                contentDescription = null,
                tint = DLColors.Ok,
                modifier = Modifier.size(18.dp),
            )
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
private fun DoneButton(onClick: () -> Unit) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(top = 4.dp)
            .clip(RoundedCornerShape(14.dp))
            .background(
                brush = Brush.linearGradient(
                    colors = listOf(DLColors.Accent, DLColors.Accent2),
                ),
            )
            .clickable(onClick = onClick)
            .padding(horizontal = 10.dp, vertical = 13.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Spacer(Modifier.weight(1f))
        Icon(Icons.Filled.Check, contentDescription = null, tint = Color.White, modifier = Modifier.size(14.dp))
        Text(stringResource(R.string.button_done), color = Color.White, fontSize = 13.sp, fontWeight = FontWeight.SemiBold)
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
