package app.droplink.android.ui.screens.home

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.animation.core.tween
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
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.outlined.CameraAlt
import androidx.compose.material.icons.outlined.Computer
import androidx.compose.material.icons.outlined.Download
import androidx.compose.material.icons.outlined.FileUpload
import androidx.compose.material.icons.outlined.FolderOpen
import androidx.compose.material.icons.outlined.Image
import androidx.compose.material.icons.outlined.Laptop
import androidx.compose.material.icons.outlined.Lock
import androidx.compose.material.icons.outlined.Public
import androidx.compose.material.icons.outlined.Send
import androidx.compose.material.icons.outlined.Settings
import androidx.compose.material.icons.outlined.Smartphone
import androidx.compose.material.icons.outlined.Tablet
import androidx.compose.material.icons.outlined.Upload
import androidx.compose.material.icons.outlined.Visibility
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import it.adaptit.droplink.R
import app.droplink.android.ui.components.AmbientBackground
import app.droplink.android.ui.components.AppHeader
import app.droplink.android.ui.components.HeaderIconButton
import app.droplink.android.ui.components.LiveDot
import app.droplink.android.ui.components.ProtectCard
import app.droplink.android.ui.theme.DLColors
import app.droplink.android.util.FileResolver
import app.droplink.corebridge.PeerInfo

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun HomeScreen(
    onOpenShare: () -> Unit,
    onOpenReceive: () -> Unit,
    onOpenSettings: () -> Unit,
    onOpenHistory: () -> Unit,
    onOpenWaiting: () -> Unit,
    onOpenPreparing: () -> Unit,
    vm: HomeViewModel = hiltViewModel(),
) {
    val state by vm.state.collectAsStateWithLifecycle()
    val pendingPeer by vm.pendingTargetPeer.collectAsStateWithLifecycle()
    val deviceNamePrefs by vm.deviceNamePrefs.collectAsStateWithLifecycle()
    var showNamePrompt by rememberSaveable {
        // Auto-apri al primo avvio finché non `confirmed` o `dontShowAgain`.
        // rememberSaveable: dopo dismiss il sheet non riappare nello stesso processo.
        mutableStateOf(vm.shouldPromptDeviceName)
    }
    val context = LocalContext.current

    val pickFiles = rememberLauncherForActivityResult(
        ActivityResultContracts.OpenMultipleDocuments()
    ) { uris ->
        if (uris.isNullOrEmpty()) return@rememberLauncherForActivityResult
        if (pendingPeer != null) {
            // Send diretto: la WaitingScreen viene aperta dal VM
            // (`outgoing.startPreparing`) ed è osservata via NavRouter.
            onOpenWaiting()
            vm.onUrisPicked(uris)
        } else {
            // Flow normale: spinner di preparazione, poi Share screen.
            onOpenPreparing()
            vm.onUrisPicked(uris)
        }
    }

    val pickPhotos = rememberLauncherForActivityResult(
        ActivityResultContracts.PickMultipleVisualMedia()
    ) { uris ->
        if (uris.isEmpty()) return@rememberLauncherForActivityResult
        if (pendingPeer != null) {
            onOpenWaiting()
            vm.onUrisPicked(uris)
        } else {
            onOpenPreparing()
            vm.onUrisPicked(uris)
        }
    }

    var pendingCameraFile by remember { mutableStateOf<java.io.File?>(null) }
    val takePicture = rememberLauncherForActivityResult(
        ActivityResultContracts.TakePicture()
    ) { success ->
        val file = pendingCameraFile
        pendingCameraFile = null
        if (!success || file == null) return@rememberLauncherForActivityResult
        val selected = FileResolver.cameraResultToSelected(file) ?: return@rememberLauncherForActivityResult
        if (pendingPeer != null) {
            onOpenWaiting()
            vm.onFilesPicked(selected)
        } else {
            vm.onFilesPicked(selected)
            onOpenShare()
        }
    }

    val launchPickFile: () -> Unit = {
        pickFiles.launch(arrayOf("*/*"))
    }
    val launchPickPhoto: () -> Unit = {
        pickPhotos.launch(
            androidx.activity.result.PickVisualMediaRequest(
                ActivityResultContracts.PickVisualMedia.ImageAndVideo
            )
        )
    }
    val launchTakePhoto: () -> Unit = {
        val out = FileResolver.newCameraOutput(context)
        pendingCameraFile = out.file
        takePicture.launch(out.uri)
    }

    AmbientBackground {
        Column(modifier = Modifier.fillMaxSize()) {
            AppHeader(
                title = "DropLink",
                trailing = {
                    HeaderIconButton(
                        icon = Icons.Outlined.Settings,
                        contentDescription = stringResource(R.string.button_settings),
                        onClick = onOpenSettings,
                    )
                },
            )

            LazyColumn(
                modifier = Modifier.fillMaxSize(),
                contentPadding = PaddingValues(start = 16.dp, end = 16.dp, bottom = 24.dp),
                verticalArrangement = Arrangement.spacedBy(14.dp),
            ) {
                item {
                    HeroDropzone(
                        onShare = onOpenShare,
                        ssid = state.ssid,
                        lanIp = state.lanIp,
                        onPickFile = launchPickFile,
                        onPickPhoto = launchPickPhoto,
                        onTakePhoto = launchTakePhoto,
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

                item {
                    NearbyCard(
                        peers = state.peers,
                        apIsolated = state.apIsolated,
                        onSend = { peer ->
                            val handled = vm.sendActiveShareTo(peer) { onOpenWaiting() }
                            if (!handled) {
                                // Nessuno share attivo → apri sheet "Scegli sorgente"
                                // per il peer selezionato. Quando l'utente sceglie
                                // un file, la send parte automaticamente verso
                                // questo peer.
                                vm.requestSendTo(peer)
                            }
                        },
                        onScan = { vm.rescanPeers() },
                    )
                }

                item { ReceiveCta(onClick = onOpenReceive) }

                item { Spacer(Modifier.height(4.dp)) }
            }
        }

        // Sheet "Nome dispositivo" — auto-prompt al primo avvio finché non
        // confermato o dismissato per sempre. Stesso composable del Settings ma
        // con checkbox "non mostrare più".
        if (showNamePrompt) {
            val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
            ModalBottomSheet(
                onDismissRequest = {
                    // Swipe via senza conferma: chiude solo per la sessione,
                    // riappare al prossimo avvio finché non confermato/dismissato.
                    showNamePrompt = false
                },
                sheetState = sheetState,
                containerColor = DLColors.SurfaceContainer,
            ) {
                app.droplink.android.ui.components.DeviceNameSheetContent(
                    initialName = deviceNamePrefs.displayName,
                    showDontAskAgain = true,
                    onConfirm = { name, dontShow ->
                        vm.confirmDeviceName(name, dontShow)
                        showNamePrompt = false
                    },
                    onDismissForever = {
                        vm.dismissDeviceNamePromptForever()
                        showNamePrompt = false
                    },
                )
            }
        }

        // Sheet "Scegli sorgente" — appare quando l'utente preme Invia su un
        // peer Nearby senza avere uno share attivo. Dopo la scelta del file
        // il VM invia automaticamente la transfer request a quel peer.
        val targetPeer = pendingPeer
        if (targetPeer != null) {
            val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
            ModalBottomSheet(
                onDismissRequest = { vm.cancelPendingTarget() },
                sheetState = sheetState,
                containerColor = DLColors.SurfaceContainer,
            ) {
                SourcePickerSheet(
                    peerName = targetPeer.displayName,
                    onPickFile = launchPickFile,
                    onPickPhoto = launchPickPhoto,
                    onTakePhoto = launchTakePhoto,
                )
            }
        }
    }
}

@Composable
private fun SourcePickerSheet(
    peerName: String,
    onPickFile: () -> Unit,
    onPickPhoto: () -> Unit,
    onTakePhoto: () -> Unit,
) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 20.dp, vertical = 16.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        Text(
            stringResource(R.string.home_sheet_send_to, peerName),
            color = DLColors.OnSurface,
            fontSize = 17.sp,
            fontWeight = FontWeight.SemiBold,
        )
        Text(
            stringResource(R.string.home_sheet_send_instructions),
            color = DLColors.OnSurfaceMuted,
            fontSize = 12.sp,
            fontFamily = androidx.compose.ui.text.font.FontFamily.Monospace,
        )
        SourceButtonsRow(
            onPickFile = onPickFile,
            onPickPhoto = onPickPhoto,
            onTakePhoto = onTakePhoto,
        )
        Spacer(Modifier.height(8.dp))
    }
}

// MARK: — HERO

@Composable
private fun HeroDropzone(
    onShare: () -> Unit,
    ssid: String?,
    lanIp: String?,
    onPickFile: () -> Unit,
    onPickPhoto: () -> Unit,
    onTakePhoto: () -> Unit,
) {
    GlassCardRaw(cornerRadius = 18.dp) {
        Box(modifier = Modifier.fillMaxWidth()) {
            // radial sweep behind
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(220.dp)
                    .background(
                        brush = Brush.radialGradient(
                            colors = listOf(
                                DLColors.Accent.copy(alpha = 0.18f),
                                Color.Transparent,
                            ),
                        ),
                    ),
            )

            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(start = 20.dp, end = 20.dp, top = 24.dp, bottom = 20.dp),
                verticalArrangement = Arrangement.spacedBy(16.dp),
            ) {
                StatStrip(ssid = ssid, lanIp = lanIp)

                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 8.dp, vertical = 6.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(14.dp),
                ) {
                    BigUploadGlyph()
                    Text(
                        stringResource(R.string.home_hero_title),
                        color = DLColors.OnSurface,
                        fontSize = 26.sp,
                        fontWeight = FontWeight.Bold,
                        style = MaterialTheme.typography.headlineSmall.copy(
                            fontWeight = FontWeight.Bold,
                        ),
                    )
                    Text(
                        stringResource(R.string.home_hero_subtitle),
                        color = DLColors.OnSurfaceMuted,
                        fontSize = 13.5.sp,
                        fontFamily = androidx.compose.ui.text.font.FontFamily.Monospace,
                        textAlign = androidx.compose.ui.text.style.TextAlign.Center,
                        modifier = Modifier.widthIn(max = 280.dp),
                    )
                }

                SourceButtonsRow(
                    onPickFile = onPickFile,
                    onPickPhoto = onPickPhoto,
                    onTakePhoto = onTakePhoto,
                )
            }
        }
    }
}

@Composable
private fun StatStrip(ssid: String?, lanIp: String?) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            LiveDot(size = 6, color = DLColors.Accent)
            MonoText(ssid?.uppercase() ?: "WIFI")
        }
        Spacer(Modifier.weight(1f))
        MonoText(lanIp ?: "—")
    }
}

@Composable
private fun BigUploadGlyph() {
    Box(
        modifier = Modifier
            .size(76.dp)
            .clip(RoundedCornerShape(24.dp))
            .background(
                brush = Brush.linearGradient(
                    colors = listOf(
                        DLColors.Accent.copy(alpha = 0.25f),
                        DLColors.Accent2.copy(alpha = 0.20f),
                    ),
                ),
            )
            .border(
                width = 0.5.dp,
                color = DLColors.Accent.copy(alpha = 0.40f),
                shape = RoundedCornerShape(24.dp),
            ),
        contentAlignment = Alignment.Center,
    ) {
        Icon(
            imageVector = Icons.Outlined.FileUpload,
            contentDescription = null,
            tint = DLColors.Accent,
            modifier = Modifier.size(32.dp),
        )
    }
}

@Composable
private fun SourceButtonsRow(
    onPickFile: () -> Unit,
    onPickPhoto: () -> Unit,
    onTakePhoto: () -> Unit,
) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        SourceButton(icon = Icons.Outlined.FolderOpen, label = stringResource(R.string.home_source_file), onClick = onPickFile, modifier = Modifier.weight(1f))
        SourceButton(icon = Icons.Outlined.Image, label = stringResource(R.string.home_source_photo), onClick = onPickPhoto, modifier = Modifier.weight(1f))
        SourceButton(icon = Icons.Outlined.CameraAlt, label = stringResource(R.string.home_source_camera), onClick = onTakePhoto, modifier = Modifier.weight(1f))
    }
}

@Composable
private fun SourceButton(
    icon: ImageVector,
    label: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Column(
        modifier = modifier
            .clip(RoundedCornerShape(14.dp))
            .background(Color.White.copy(alpha = 0.03f))
            .border(0.5.dp, Color.White.copy(alpha = 0.06f), RoundedCornerShape(14.dp))
            .clickable(onClick = onClick)
            .padding(horizontal = 8.dp, vertical = 12.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Icon(icon, contentDescription = null, tint = DLColors.OnSurface, modifier = Modifier.size(18.dp))
        Text(
            label,
            color = DLColors.OnSurface,
            fontSize = 12.sp,
            fontWeight = FontWeight.Medium,
        )
    }
}

// MARK: — NEARBY

@Composable
private fun NearbyCard(
    peers: List<PeerInfo>,
    apIsolated: Boolean,
    onSend: (PeerInfo) -> Unit,
    onScan: () -> Unit,
) {
    var lastScanAt by remember { mutableStateOf(0L) }
    val scanning = remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()

    GlassCardRaw(cornerRadius = 18.dp) {
        Column(modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp)) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Icon(
                        Icons.Outlined.Public,
                        contentDescription = null,
                        tint = DLColors.OnSurfaceMuted,
                        modifier = Modifier.size(12.dp),
                    )
                    MonoLabel(stringResource(R.string.home_section_nearby_peers, peers.size))
                }
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    modifier = Modifier
                        .clip(RoundedCornerShape(8.dp))
                        .clickable {
                            // Debounce 1.5s: evita tap accidentali multipli
                            // (kickDiscover lavora già in background per ~80s
                            // post-tap, ulteriori click sarebbero no-op utili).
                            val now = System.currentTimeMillis()
                            if (now - lastScanAt < 1_500) return@clickable
                            lastScanAt = now
                            scanning.value = true
                            onScan()
                            scope.launch {
                                delay(800)
                                scanning.value = false
                            }
                        }
                        .padding(horizontal = 6.dp, vertical = 4.dp),
                ) {
                    LiveDot(
                        size = 5,
                        color = if (scanning.value) DLColors.AccentSoft else DLColors.Accent,
                    )
                    MonoLabel(if (scanning.value) stringResource(R.string.home_button_scanning) else stringResource(R.string.home_button_scan))
                }
            }
            Spacer(Modifier.height(6.dp))
            if (peers.isEmpty()) {
                Text(
                    // Hint contestuale: con AP isolation confermata la rete
                    // blocca la comunicazione tra dispositivi (AP-11).
                    stringResource(
                        if (apIsolated) R.string.home_empty_ap_isolation
                        else R.string.home_empty_no_peers,
                    ),
                    color = if (apIsolated) DLColors.Warn else DLColors.OnSurfaceMuted,
                    fontSize = 11.5.sp,
                    modifier = Modifier.padding(vertical = 8.dp),
                )
            } else {
                Column(modifier = Modifier.fillMaxWidth()) {
                    peers.forEachIndexed { i, peer ->
                        if (i > 0) {
                            Box(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .height(0.5.dp)
                                    .padding(horizontal = 4.dp)
                                    .background(Color.White.copy(alpha = 0.05f)),
                            )
                        }
                        DeviceRowHome(peer = peer, onSend = { onSend(peer) })
                    }
                }
            }
        }
    }
}

@Composable
private fun DeviceRowHome(peer: PeerInfo, onSend: () -> Unit) {
    var sent by remember(peer.id) { mutableStateOf(false) }
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 2.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Box(
            modifier = Modifier
                .size(36.dp)
                .clip(RoundedCornerShape(10.dp))
                .background(
                    brush = Brush.linearGradient(
                        colors = listOf(
                            DLColors.Accent.copy(alpha = 0.12f),
                            Color.White.copy(alpha = 0.03f),
                        ),
                    ),
                )
                .border(
                    0.5.dp,
                    DLColors.Accent.copy(alpha = 0.20f),
                    RoundedCornerShape(10.dp),
                ),
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                imageVector = iconForOs(peer.os),
                contentDescription = peer.os,
                tint = DLColors.Accent,
                modifier = Modifier.size(18.dp),
            )
        }

        Column(modifier = Modifier.weight(1f)) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Text(
                    text = peer.displayName,
                    color = DLColors.OnSurface,
                    fontSize = 13.5.sp,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f, fill = false),
                )
                if (peer.online) OnlinePill()
            }
            Spacer(Modifier.height(1.dp))
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                MonoSmall(peer.os)
                MonoSmallDim("·")
                // TODO(core-wiring): distanza stimata (RSSI / hop) da PeerInfo metadata
                MonoSmall("LAN")
                MonoSmallDim("·")
                // TODO(core-wiring): throughput stimato per peer
                MonoSmall("∞")
            }
        }

        Box(
            modifier = Modifier
                .size(36.dp)
                .clip(RoundedCornerShape(10.dp))
                .background(
                    if (sent) Brush.linearGradient(
                        colors = listOf(DLColors.Ok, DLColors.Ok),
                    )
                    else Brush.linearGradient(
                        colors = listOf(DLColors.AccentSoft, DLColors.AccentDeep),
                    ),
                )
                .clickable {
                    sent = true
                    onSend()
                },
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                imageVector = if (sent) Icons.Filled.Check else Icons.Outlined.Send,
                contentDescription = if (sent) stringResource(R.string.home_button_sent) else stringResource(R.string.home_button_send),
                tint = Color.White,
                modifier = Modifier.size(15.dp),
            )
        }
    }
}

@Composable
private fun OnlinePill() {
    Row(
        modifier = Modifier
            .clip(RoundedCornerShape(6.dp))
            .background(DLColors.Ok.copy(alpha = 0.16f))
            .border(0.5.dp, DLColors.Ok.copy(alpha = 0.30f), RoundedCornerShape(6.dp))
            .padding(horizontal = 5.dp, vertical = 1.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(3.dp),
    ) {
        Box(
            modifier = Modifier
                .size(4.dp)
                .clip(CircleShape)
                .background(DLColors.Ok),
        )
        Text(
            "ONLINE",
            color = DLColors.Ok,
            fontSize = 9.5.sp,
            fontWeight = FontWeight.SemiBold,
            letterSpacing = 0.5.sp,
        )
    }
}

private fun iconForOs(os: String): ImageVector = when (os.lowercase()) {
    "ios", "android" -> Icons.Outlined.Smartphone
    "ipados", "tablet" -> Icons.Outlined.Tablet
    "macos", "mac" -> Icons.Outlined.Laptop
    "windows" -> Icons.Outlined.Computer
    else -> Icons.Outlined.Computer
}

// MARK: — RECEIVE CTA

@Composable
private fun ReceiveCta(onClick: () -> Unit) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(16.dp))
            .background(Color.White.copy(alpha = 0.03f))
            .border(
                0.5.dp,
                Color.White.copy(alpha = 0.14f),
                RoundedCornerShape(16.dp),
            )
            .clickable(onClick = onClick)
            .padding(horizontal = 16.dp, vertical = 14.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Spacer(Modifier.weight(1f))
        Icon(
            Icons.Outlined.Download,
            contentDescription = null,
            tint = DLColors.OnSurface,
            modifier = Modifier.size(16.dp),
        )
        Text(
            stringResource(R.string.home_button_receive),
            color = DLColors.OnSurface,
            fontSize = 14.sp,
            fontWeight = FontWeight.SemiBold,
        )
        Spacer(Modifier.width(4.dp))
        MonoLabel(stringResource(R.string.home_receive_hint))
        Spacer(Modifier.weight(1f))
    }
}

// MARK: — Helpers

@Composable
private fun GlassCardRaw(
    cornerRadius: androidx.compose.ui.unit.Dp,
    accentTint: Boolean = false,
    content: @Composable () -> Unit,
) {
    val shape = RoundedCornerShape(cornerRadius)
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
private fun MonoText(text: String) {
    Text(
        text = text,
        color = DLColors.OnSurfaceMuted,
        fontSize = 10.sp,
        letterSpacing = 0.4.sp,
        fontWeight = FontWeight.Medium,
    )
}

@Composable
private fun MonoLabel(text: String) {
    Text(
        text = text,
        color = DLColors.OnSurfaceMuted,
        fontSize = 10.sp,
        letterSpacing = 0.3.sp,
        fontWeight = FontWeight.SemiBold,
    )
}

@Composable
private fun MonoSmall(text: String) {
    Text(
        text = text,
        color = DLColors.OnSurfaceMuted,
        fontSize = 10.5.sp,
        letterSpacing = 0.2.sp,
    )
}

@Composable
private fun MonoSmallDim(text: String) {
    Text(
        text = text,
        color = DLColors.OnSurfaceFaint,
        fontSize = 10.5.sp,
    )
}

