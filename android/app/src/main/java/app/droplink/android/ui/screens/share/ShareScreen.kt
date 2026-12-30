package app.droplink.android.ui.screens.share

import android.content.Intent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.ui.draw.blur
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
import androidx.compose.material.icons.outlined.ArrowBack
import androidx.compose.material.icons.outlined.ContentCopy
import androidx.compose.material.icons.outlined.InsertDriveFile
import androidx.compose.material.icons.outlined.KeyboardArrowDown
import androidx.compose.material.icons.outlined.KeyboardArrowRight
import androidx.compose.material.icons.outlined.Lock
import androidx.compose.material.icons.outlined.Public
import androidx.compose.material.icons.outlined.Share
import androidx.compose.material.icons.outlined.Wifi
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.droplink.android.ui.components.AmbientBackground
import app.droplink.android.ui.components.AppHeader
import app.droplink.android.ui.components.BannerKind
import app.droplink.android.ui.components.HeaderIconButton
import app.droplink.android.ui.components.InlineBanner
import app.droplink.android.ui.components.LiveDot
import app.droplink.android.ui.components.ProtectCard
import app.droplink.android.ui.components.QrCodeView
import app.droplink.android.ui.errorTextRes
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import it.adaptit.droplink.R
import app.droplink.android.ui.theme.DLColors
import app.droplink.android.util.FileResolver
import app.droplink.android.util.formatBytes
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext

private enum class ExpandedSection { LOCAL, REMOTE, NONE }

@Composable
fun ShareScreen(
    onBack: () -> Unit,
    onCompress: () -> Unit,
    onTransferStart: (String) -> Unit,
    onOpenSettings: () -> Unit = {},
    vm: ShareViewModel = hiltViewModel(),
) {
    val state by vm.state.collectAsStateWithLifecycle()
    var expanded by rememberSaveable { mutableStateOf(ExpandedSection.LOCAL) }
    val context = LocalContext.current
    val scope = androidx.compose.runtime.rememberCoroutineScope()

    val pickFile = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri == null) return@rememberLauncherForActivityResult
        scope.launch {
            val resolved = withContext(Dispatchers.IO) { FileResolver.resolveToFile(context, uri) }
            if (resolved != null) vm.onFilesPicked(resolved)
        }
    }

    AmbientBackground {
        Column(modifier = Modifier.fillMaxSize()) {
            AppHeader(
                title = stringResource(R.string.share_title),
                leading = {
                    HeaderIconButton(
                        icon = Icons.Outlined.ArrowBack,
                        contentDescription = stringResource(R.string.button_back),
                        onClick = onBack,
                    )
                },
            )

            LazyColumn(
                modifier = Modifier.fillMaxSize(),
                contentPadding = PaddingValues(start = 16.dp, end = 16.dp, bottom = 24.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                if (state.passwordRequired) {
                    item {
                        InlineBanner(
                            text = stringResource(R.string.share_banner_password_required),
                            kind = BannerKind.WARN,
                            modifier = Modifier
                                .fillMaxWidth()
                                .clickable(onClick = onOpenSettings),
                        )
                    }
                }

                if (state.apIsolation.showWarning) {
                    item {
                        val suggestRemote = state.apIsolation.suggestRemote
                        InlineBanner(
                            text = stringResource(
                                if (suggestRemote) R.string.share_banner_ap_isolation_remote
                                else R.string.share_banner_ap_isolation,
                            ),
                            kind = BannerKind.WARN,
                            modifier = Modifier
                                .fillMaxWidth()
                                .then(
                                    if (suggestRemote) {
                                        // CTA: porta alla condivisione remota già esistente.
                                        Modifier.clickable { expanded = ExpandedSection.REMOTE }
                                    } else Modifier,
                                ),
                        )
                    }
                }

                item { FilePreviewCard(state = state, onPick = { pickFile.launch(arrayOf("*/*")) }) }

                item {
                    val lanIp = state.lanIp ?: "—"
                    val port = 8080 // TODO(core-wiring): porta reale da CoreConfig
                    LocalSection(
                        expanded = expanded == ExpandedSection.LOCAL,
                        ssid = state.ssid,
                        lanIp = state.lanIp,
                        port = port,
                        // Mostra la base URL (home della UI web servita dal core),
                        // non il deep link `/download/<file_id>`. Il destinatario
                        // apre la home, vede tutti i file condivisi e sceglie.
                        shareUrl = "http://$lanIp:$port",
                        onToggle = {
                            expanded = if (expanded == ExpandedSection.LOCAL) ExpandedSection.NONE
                            else ExpandedSection.LOCAL
                        },
                    )
                }

                item {
                    RemoteSection(
                        expanded = expanded == ExpandedSection.REMOTE,
                        connected = state.remoteConnected,
                        code = state.remote?.code,
                        remoteError = state.remoteError,
                        remoteUrl = state.remote?.shareUrl ?: "—",
                        onToggle = {
                            expanded = if (expanded == ExpandedSection.REMOTE) ExpandedSection.NONE
                            else ExpandedSection.REMOTE
                        },
                    )
                }

                item {
                    ProtectCard(
                        enabled = state.passwordEnabled,
                        password = state.password,
                        onToggle = vm::setPasswordEnabled,
                        onPasswordChange = vm::setPassword,
                    )
                }
            }
        }
    }
}

// MARK: — FILE PREVIEW

@Composable
private fun FilePreviewCard(state: ShareUiState, onPick: () -> Unit) {
    GlassFrame {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .clickable(onClick = onPick)
                .padding(14.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Box(
                modifier = Modifier
                    .size(48.dp)
                    .clip(RoundedCornerShape(12.dp))
                    .background(
                        brush = Brush.linearGradient(
                            colors = listOf(
                                Color.White.copy(alpha = 0.06f),
                                Color.White.copy(alpha = 0.02f),
                            ),
                        ),
                    )
                    .border(0.5.dp, Color.White.copy(alpha = 0.08f), RoundedCornerShape(12.dp)),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    Icons.Outlined.InsertDriveFile,
                    contentDescription = null,
                    tint = DLColors.Accent,
                    modifier = Modifier.size(22.dp),
                )
                val ext = state.selectedFile?.name?.substringAfterLast('.', "")?.uppercase()
                if (!ext.isNullOrBlank() && ext.length <= 4) {
                    Box(
                        modifier = Modifier
                            .align(Alignment.BottomEnd)
                            .clip(RoundedCornerShape(4.dp))
                            .background(DLColors.Accent)
                            .padding(horizontal = 5.dp, vertical = 1.dp),
                    ) {
                        Text(
                            ext,
                            color = Color(0xFF0A0F1C),
                            fontSize = 8.sp,
                            fontWeight = FontWeight.Bold,
                            fontFamily = FontFamily.Monospace,
                            letterSpacing = 0.3.sp,
                        )
                    }
                }
            }
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = state.selectedFile?.name ?: stringResource(R.string.share_placeholder_select_file),
                    color = DLColors.OnSurface,
                    fontSize = 15.sp,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Spacer(Modifier.height(2.dp))
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    val size = state.selectedFile?.sizeBytes ?: 0L
                    MonoSmall(if (size > 0) formatBytes(size) else "—")
                }
            }
            Icon(
                Icons.Outlined.KeyboardArrowRight,
                contentDescription = null,
                tint = DLColors.OnSurfaceMuted,
                modifier = Modifier.size(16.dp),
            )
        }
    }
}

// MARK: — RETE LOCALE

@Composable
private fun LocalSection(
    expanded: Boolean,
    ssid: String?,
    lanIp: String?,
    port: Int,
    shareUrl: String,
    onToggle: () -> Unit,
) {
    GlassFrame(accentTint = expanded) {
        Column(modifier = Modifier.fillMaxWidth()) {
            // Header riga
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .clickable(onClick = onToggle)
                    .padding(horizontal = 16.dp, vertical = 14.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Icon(
                    Icons.Outlined.Wifi,
                    contentDescription = null,
                    tint = DLColors.Accent,
                    modifier = Modifier.size(16.dp),
                )
                Text(
                    stringResource(R.string.share_section_local),
                    color = DLColors.OnSurface,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.Bold,
                    fontFamily = FontFamily.Monospace,
                    letterSpacing = 1.6.sp,
                )
                SsidPill(ssid = ssid?.uppercase() ?: "WIFI")
                Spacer(Modifier.weight(1f))
                Icon(
                    if (expanded) Icons.Outlined.KeyboardArrowDown
                    else Icons.Outlined.KeyboardArrowRight,
                    contentDescription = null,
                    tint = DLColors.OnSurfaceMuted,
                    modifier = Modifier.size(16.dp),
                )
            }

            AnimatedVisibility(
                visible = expanded,
                enter = expandVertically(animationSpec = tween(220)) + fadeIn(animationSpec = tween(180)),
                exit = shrinkVertically(animationSpec = tween(180)) + fadeOut(animationSpec = tween(140)),
            ) {
                Column {
                    Divider()
                    LocalExpanded(
                        shareUrl = shareUrl,
                        lanIp = lanIp,
                        port = port,
                    )
                }
            }
        }
    }
}

@Composable
private fun LocalExpanded(shareUrl: String, lanIp: String?, port: Int) {
    val payload = "http://${lanIp ?: "localhost"}:$port"
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(start = 16.dp, end = 16.dp, top = 10.dp, bottom = 16.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        // QR
        Box(
            modifier = Modifier.fillMaxWidth(),
            contentAlignment = Alignment.Center,
        ) {
            QrCodeView(payload = payload, sizeDp = 168)
        }
        Text(
            stringResource(R.string.share_hint_local_qr),
            color = DLColors.OnSurfaceMuted,
            fontSize = 10.sp,
            fontFamily = FontFamily.Monospace,
            textAlign = TextAlign.Center,
            maxLines = 1,
            modifier = Modifier.fillMaxWidth(),
        )

        UrlRow(url = shareUrl)

        ActionRow(
            copyTarget = shareUrl,
            shareLabel = stringResource(R.string.share_button_share),
        )
    }
}

// MARK: — REMOTO

@Composable
private fun RemoteSection(
    expanded: Boolean,
    connected: Boolean,
    code: String?,
    remoteError: String?,
    remoteUrl: String,
    onToggle: () -> Unit,
) {
    GlassFrame(accentTint = expanded) {
        Column(modifier = Modifier.fillMaxWidth()) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .clickable(onClick = onToggle)
                    .padding(horizontal = 16.dp, vertical = 14.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Icon(
                    Icons.Outlined.Public,
                    contentDescription = null,
                    tint = DLColors.Accent2,
                    modifier = Modifier.size(16.dp),
                )
                Text(
                    stringResource(R.string.share_section_remote),
                    color = DLColors.OnSurface,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.Bold,
                    fontFamily = FontFamily.Monospace,
                    letterSpacing = 1.6.sp,
                )
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(5.dp),
                ) {
                    LiveDot(size = 5, color = if (connected) DLColors.Ok else DLColors.OnSurfaceFaint)
                    Text(
                        if (connected) stringResource(R.string.share_status_connected) else stringResource(R.string.share_status_offline),
                        color = if (connected) DLColors.Ok else DLColors.OnSurfaceFaint,
                        fontSize = 10.sp,
                        fontWeight = FontWeight.SemiBold,
                        fontFamily = FontFamily.Monospace,
                        letterSpacing = 0.5.sp,
                    )
                }
                Spacer(Modifier.weight(1f))
                Icon(
                    if (expanded) Icons.Outlined.KeyboardArrowDown
                    else Icons.Outlined.KeyboardArrowRight,
                    contentDescription = null,
                    tint = DLColors.OnSurfaceMuted,
                    modifier = Modifier.size(16.dp),
                )
            }

            AnimatedVisibility(
                visible = expanded,
                enter = expandVertically(animationSpec = tween(220)) + fadeIn(animationSpec = tween(180)),
                exit = shrinkVertically(animationSpec = tween(180)) + fadeOut(animationSpec = tween(140)),
            ) {
                Column {
                    Divider()
                    RemoteExpanded(code = code, remoteError = remoteError, remoteUrl = remoteUrl)
                }
            }
        }
    }
}

@Composable
private fun RemoteExpanded(code: String?, remoteError: String?, remoteUrl: String) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 16.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        // Big code (or matrix scroll while pending)
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .padding(top = 12.dp, bottom = 4.dp),
            contentAlignment = Alignment.Center,
        ) {
            if (code != null) {
                Text(
                    text = formatCode(code),
                    color = DLColors.Accent,
                    fontSize = 36.sp,
                    fontWeight = FontWeight.Bold,
                    fontFamily = FontFamily.Monospace,
                    letterSpacing = 3.sp,
                )
            } else {
                MatrixCodePlaceholder()
            }
        }

        remoteError?.let { err ->
            Text(
                stringResource(errorTextRes(err)),
                color = DLColors.OnSurfaceMuted,
                fontSize = 11.5.sp,
                textAlign = TextAlign.Center,
                modifier = Modifier.fillMaxWidth(),
            )
        }

        UrlRow(url = remoteUrl)

        ActionRow(
            copyTarget = remoteUrl,
            shareLabel = stringResource(R.string.share_button_share),
        )

        Text(
            stringResource(R.string.share_hint_remote_code),
            color = DLColors.OnSurfaceMuted,
            fontSize = 11.5.sp,
            textAlign = TextAlign.Center,
            modifier = Modifier
                .fillMaxWidth()
                .padding(top = 4.dp),
        )
    }
}

/**
 * 6 colonne (+ separatore visivo) di caratteri che scorrono verticalmente,
 * mostrate solo dentro la riga del codice e con blur accentuato — placeholder
 * mentre il core non ha ancora restituito il codice di share.
 */
@Composable
private fun MatrixCodePlaceholder() {
    val cols = 6
    val charSet = remember { (('A'..'Z').toList() + ('0'..'9').toList()) }
    val seeds = remember { List(cols) { it * 31 + 7 } }

    // 2 cambi/sec → tick avanza di 1 ogni 500ms; targetValue = N step in animazione lunga (N*500ms)
    val totalSteps = 60
    val transition = rememberInfiniteTransition(label = "matrix")
    val tick by transition.animateFloat(
        initialValue = 0f,
        targetValue = totalSteps.toFloat(),
        animationSpec = infiniteRepeatable(
            animation = tween(durationMillis = totalSteps * 500, easing = LinearEasing),
            repeatMode = RepeatMode.Restart,
        ),
        label = "tick",
    )

    val rowHeight = 44.dp
    val step = tick.toInt()

    Row(
        modifier = Modifier
            .height(rowHeight)
            .clip(RoundedCornerShape(8.dp))
            .blurCompat(3.dp),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        repeat(cols) { i ->
            if (i == 3) {
                Text(
                    "-",
                    color = DLColors.Accent.copy(alpha = 0.55f),
                    fontSize = 32.sp,
                    fontWeight = FontWeight.Bold,
                    fontFamily = FontFamily.Monospace,
                    modifier = Modifier.padding(horizontal = 2.dp),
                )
            }
            val s = seeds[i]
            val a = charSet[((step + s) % charSet.size + charSet.size) % charSet.size]
            val b = charSet[((step + s + 5) % charSet.size + charSet.size) % charSet.size]
            val c = charSet[((step + s + 11) % charSet.size + charSet.size) % charSet.size]

            Column(
                modifier = Modifier.height(rowHeight),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy((-6).dp, Alignment.CenterVertically),
            ) {
                Text(
                    a.toString(),
                    color = DLColors.Accent.copy(alpha = 0.30f),
                    fontSize = 18.sp,
                    fontFamily = FontFamily.Monospace,
                    fontWeight = FontWeight.Bold,
                )
                Text(
                    b.toString(),
                    color = DLColors.Accent.copy(alpha = 0.85f),
                    fontSize = 28.sp,
                    fontFamily = FontFamily.Monospace,
                    fontWeight = FontWeight.Bold,
                )
                Text(
                    c.toString(),
                    color = DLColors.Accent.copy(alpha = 0.20f),
                    fontSize = 16.sp,
                    fontFamily = FontFamily.Monospace,
                    fontWeight = FontWeight.Bold,
                )
            }
        }
    }
}

/** Blur Compose: noop su API <31. */
private fun Modifier.blurCompat(radius: androidx.compose.ui.unit.Dp): Modifier =
    if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.S) this.blur(radius)
    else this

private fun formatCode(raw: String): String {
    val clean = raw.replace("-", "").take(6)
    return if (clean.length > 3) "${clean.substring(0, 3)}-${clean.substring(3)}" else clean
}

// MARK: — Shared rows

@Composable
private fun UrlRow(url: String) {
    val clipboard = LocalClipboardManager.current
    var copied by remember { mutableStateOf(false) }
    LaunchedAfterTrue(copied) { copied = false }

    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(10.dp))
            .background(Color.Black.copy(alpha = 0.30f))
            .border(0.5.dp, Color.White.copy(alpha = 0.06f), RoundedCornerShape(10.dp))
            .padding(horizontal = 12.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Icon(
            Icons.Outlined.Public,
            contentDescription = null,
            tint = DLColors.OnSurfaceMuted,
            modifier = Modifier.size(13.dp),
        )
        Text(
            url.substringBefore('#').substringAfter("://"), // schema e chiave si copiano ma non si mostrano
            color = DLColors.OnSurface,
            fontSize = 12.5.sp,
            fontFamily = FontFamily.Monospace,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f),
        )
        Box(
            modifier = Modifier
                .clip(RoundedCornerShape(7.dp))
                .background(if (copied) DLColors.Ok else Color.White.copy(alpha = 0.06f))
                .clickable {
                    clipboard.setText(AnnotatedString(url))
                    copied = true
                }
                .padding(horizontal = 8.dp, vertical = 4.dp),
        ) {
            Text(
                if (copied) stringResource(R.string.button_copied) else stringResource(R.string.button_copy),
                color = if (copied) Color(0xFF0A0F1C) else DLColors.OnSurface,
                fontSize = 10.sp,
                fontWeight = FontWeight.SemiBold,
                fontFamily = FontFamily.Monospace,
                letterSpacing = 0.5.sp,
            )
        }
    }
}

@Composable
private fun LaunchedAfterTrue(flag: Boolean, action: () -> Unit) {
    androidx.compose.runtime.LaunchedEffect(flag) {
        if (flag) {
            delay(1400)
            action()
        }
    }
}

@Composable
private fun ActionRow(
    copyTarget: String,
    shareLabel: String,
) {
    val clipboard = LocalClipboardManager.current
    val context = LocalContext.current
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        ActionButton(
            icon = Icons.Outlined.ContentCopy,
            label = stringResource(R.string.share_copy_link),
            modifier = Modifier.weight(1f),
            accent = false,
            onClick = {
                clipboard.setText(AnnotatedString(copyTarget))
            },
        )
        ActionButton(
            icon = Icons.Outlined.Share,
            label = shareLabel,
            modifier = Modifier.weight(1f),
            accent = true,
            onClick = {
                // Senza link remoto il testo è «—»: niente da condividere.
                if (copyTarget.startsWith("http")) {
                    val send = Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, copyTarget)
                    context.startActivity(Intent.createChooser(send, null))
                }
            },
        )
    }
}

@Composable
private fun ActionButton(
    icon: ImageVector,
    label: String,
    accent: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val bg = if (accent) Brush.linearGradient(
        colors = listOf(
            DLColors.AccentSoft.copy(alpha = 0.30f),
            DLColors.AccentDeep.copy(alpha = 0.25f),
        ),
    ) else Brush.linearGradient(
        colors = listOf(
            Color.White.copy(alpha = 0.03f),
            Color.White.copy(alpha = 0.03f),
        ),
    )
    val borderColor = if (accent) DLColors.Accent.copy(alpha = 0.35f)
    else Color.White.copy(alpha = 0.08f)
    val tint = if (accent) DLColors.Accent else DLColors.OnSurface

    Row(
        modifier = modifier
            .clip(RoundedCornerShape(12.dp))
            .background(bg)
            .border(0.5.dp, borderColor, RoundedCornerShape(12.dp))
            .clickable(onClick = onClick)
            .padding(horizontal = 10.dp, vertical = 11.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Spacer(Modifier.weight(1f))
        Icon(icon, contentDescription = null, tint = tint, modifier = Modifier.size(14.dp))
        Text(
            label,
            color = tint,
            fontSize = 13.sp,
            fontWeight = FontWeight.SemiBold,
        )
        Spacer(Modifier.weight(1f))
    }
}

// MARK: — Helpers

@Composable
private fun GlassFrame(
    accentTint: Boolean = false,
    content: @Composable () -> Unit,
) {
    val shape = RoundedCornerShape(18.dp)
    val borderColor = if (accentTint) DLColors.Accent.copy(alpha = 0.25f) else DLColors.GlassStroke
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(
                brush = Brush.verticalGradient(
                    colors = listOf(
                        Color.White.copy(alpha = if (accentTint) 0.10f else 0.08f),
                        Color.White.copy(alpha = 0.04f),
                    ),
                ),
            )
            .border(0.5.dp, borderColor, shape),
    ) {
        content()
    }
}

@Composable
private fun Divider() {
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .height(0.5.dp)
            .background(Color.White.copy(alpha = 0.05f)),
    )
}

@Composable
private fun SsidPill(ssid: String) {
    Box(
        modifier = Modifier
            .clip(RoundedCornerShape(5.dp))
            .background(DLColors.Accent.copy(alpha = 0.14f))
            .padding(horizontal = 7.dp, vertical = 2.dp),
    ) {
        Text(
            ssid,
            color = DLColors.Accent,
            fontSize = 9.5.sp,
            fontWeight = FontWeight.SemiBold,
            fontFamily = FontFamily.Monospace,
            letterSpacing = 0.5.sp,
        )
    }
}

@Composable
private fun MonoSmall(text: String) {
    Text(
        text = text,
        color = DLColors.OnSurfaceMuted,
        fontSize = 10.sp,
        letterSpacing = 0.2.sp,
        fontFamily = FontFamily.Monospace,
    )
}
