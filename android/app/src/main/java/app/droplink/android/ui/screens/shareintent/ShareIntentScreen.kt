package app.droplink.android.ui.screens.shareintent

import androidx.activity.compose.BackHandler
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
import androidx.compose.material.icons.outlined.ArrowBack
import androidx.compose.material.icons.outlined.Computer
import androidx.compose.material.icons.outlined.KeyboardArrowRight
import androidx.compose.material.icons.outlined.Laptop
import androidx.compose.material.icons.outlined.Public
import androidx.compose.material.icons.outlined.Send
import androidx.compose.material.icons.outlined.Share
import androidx.compose.material.icons.outlined.Smartphone
import androidx.compose.material.icons.outlined.Tablet
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.droplink.android.ui.components.AmbientBackground
import app.droplink.android.ui.components.AppHeader
import app.droplink.android.ui.components.HeaderIconButton
import app.droplink.android.ui.components.LiveDot
import app.droplink.android.ui.theme.DLColors
import app.droplink.corebridge.PeerInfo
import it.adaptit.droplink.R

/**
 * Schermata-ponte mostrata quando l'app è aperta dallo share sheet di Android
 * (`Intent.ACTION_SEND[_MULTIPLE]`). Stesso linguaggio visivo della
 * `WaitingTransferScreen` (AmbientBackground, header, glass card). Due rotte:
 *  - card "Condividi direttamente" in alto → flusso `ShareScreen`;
 *  - lista peer sotto (come la NearbyCard di Home) → invio diretto al peer
 *    selezionato dei file già ricevuti dall'intent, senza ri-selezione.
 */
@Composable
fun ShareIntentScreen(
    onBack: () -> Unit,
    onShareDirectly: () -> Unit,
    onSentToPeer: () -> Unit,
    vm: ShareIntentViewModel = hiltViewModel(),
) {
    val state by vm.state.collectAsStateWithLifecycle()

    // Anche il back di sistema (gesture/tasto) deve passare per `onBack`, che
    // scarta gli URI pendenti — altrimenti il pop nativo torna a Home e
    // l'entry Home ri-naviga qui in loop.
    BackHandler(onBack = onBack)

    AmbientBackground {
        Column(modifier = Modifier.fillMaxSize()) {
            AppHeader(
                title = stringResource(R.string.share_intent_title),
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
                verticalArrangement = Arrangement.spacedBy(14.dp),
            ) {
                item {
                    ReceivedItemsHeader(count = state.itemCount)
                }

                item {
                    ShareDirectlyCard(
                        enabled = !state.dispatched,
                        onClick = { vm.shareDirectly(onShareDirectly) },
                    )
                }

                item {
                    PeerListCard(
                        peers = state.peers,
                        enabled = !state.dispatched,
                        onSend = { peer -> vm.sendToPeer(peer) { onSentToPeer() } },
                        onScan = { vm.rescanPeers() },
                    )
                }

                item { Spacer(Modifier.height(4.dp)) }
            }
        }
    }
}

// MARK: — Header "N file pronti"

@Composable
private fun ReceivedItemsHeader(count: Int) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(top = 12.dp, bottom = 4.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Box(
            modifier = Modifier
                .size(64.dp)
                .clip(RoundedCornerShape(20.dp))
                .background(
                    brush = Brush.linearGradient(
                        colors = listOf(
                            DLColors.Accent.copy(alpha = 0.25f),
                            DLColors.Accent2.copy(alpha = 0.20f),
                        ),
                    ),
                )
                .border(0.5.dp, DLColors.Accent.copy(alpha = 0.40f), RoundedCornerShape(20.dp)),
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                Icons.Outlined.Share,
                contentDescription = null,
                tint = DLColors.Accent,
                modifier = Modifier.size(28.dp),
            )
        }
        Text(
            text = stringResource(R.string.share_intent_items_ready, count),
            color = DLColors.OnSurface,
            fontSize = 18.sp,
            fontWeight = FontWeight.Bold,
            textAlign = TextAlign.Center,
        )
        Text(
            text = stringResource(R.string.share_intent_subtitle),
            color = DLColors.OnSurfaceMuted,
            fontSize = 12.sp,
            fontFamily = FontFamily.Monospace,
            textAlign = TextAlign.Center,
        )
    }
}

// MARK: — Card "Condividi direttamente"

@Composable
private fun ShareDirectlyCard(enabled: Boolean, onClick: () -> Unit) {
    GlassCard {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .then(if (enabled) Modifier.clickable(onClick = onClick) else Modifier)
                .padding(horizontal = 16.dp, vertical = 16.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Box(
                modifier = Modifier
                    .size(40.dp)
                    .clip(RoundedCornerShape(12.dp))
                    .background(DLColors.Accent.copy(alpha = 0.14f))
                    .border(0.5.dp, DLColors.Accent.copy(alpha = 0.30f), RoundedCornerShape(12.dp)),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    Icons.Outlined.Public,
                    contentDescription = null,
                    tint = DLColors.Accent,
                    modifier = Modifier.size(20.dp),
                )
            }
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    stringResource(R.string.share_intent_share_directly),
                    color = DLColors.OnSurface,
                    fontSize = 15.sp,
                    fontWeight = FontWeight.SemiBold,
                )
                Spacer(Modifier.height(2.dp))
                Text(
                    stringResource(R.string.share_intent_share_directly_hint),
                    color = DLColors.OnSurfaceMuted,
                    fontSize = 11.sp,
                    fontFamily = FontFamily.Monospace,
                )
            }
            Icon(
                Icons.Outlined.KeyboardArrowRight,
                contentDescription = null,
                tint = DLColors.OnSurfaceMuted,
                modifier = Modifier.size(18.dp),
            )
        }
    }
}

// MARK: — Lista peer (mirror della NearbyCard di Home)

@Composable
private fun PeerListCard(
    peers: List<PeerInfo>,
    enabled: Boolean,
    onSend: (PeerInfo) -> Unit,
    onScan: () -> Unit,
) {
    GlassCard {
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
                        .clickable(onClick = onScan)
                        .padding(horizontal = 6.dp, vertical = 4.dp),
                ) {
                    LiveDot(size = 5, color = DLColors.Accent)
                    MonoLabel(stringResource(R.string.home_button_scan))
                }
            }
            Spacer(Modifier.height(6.dp))
            if (peers.isEmpty()) {
                Text(
                    stringResource(R.string.home_empty_no_peers),
                    color = DLColors.OnSurfaceMuted,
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
                        PeerRow(
                            peer = peer,
                            enabled = enabled,
                            onSend = { onSend(peer) },
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun PeerRow(peer: PeerInfo, enabled: Boolean, onSend: () -> Unit) {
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
                .border(0.5.dp, DLColors.Accent.copy(alpha = 0.20f), RoundedCornerShape(10.dp)),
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
            Text(
                text = peer.displayName,
                color = DLColors.OnSurface,
                fontSize = 13.5.sp,
                fontWeight = FontWeight.SemiBold,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Spacer(Modifier.height(1.dp))
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                MonoSmall(peer.os)
                MonoSmall("·")
                MonoSmall(peer.ip)
            }
        }

        Box(
            modifier = Modifier
                .size(36.dp)
                .clip(RoundedCornerShape(10.dp))
                .background(
                    if (sent) Brush.linearGradient(listOf(DLColors.Ok, DLColors.Ok))
                    else Brush.linearGradient(listOf(DLColors.AccentSoft, DLColors.AccentDeep)),
                )
                .then(
                    if (enabled && !sent) Modifier.clickable {
                        sent = true
                        onSend()
                    } else Modifier
                ),
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                imageVector = if (sent) Icons.Filled.Check else Icons.Outlined.Send,
                contentDescription = stringResource(R.string.home_button_send),
                tint = Color.White,
                modifier = Modifier.size(15.dp),
            )
        }
    }
}

// MARK: — Helpers

@Composable
private fun GlassCard(content: @Composable () -> Unit) {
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
            .border(0.5.dp, DLColors.GlassStroke, shape),
    ) {
        content()
    }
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
        fontFamily = FontFamily.Monospace,
    )
}

private fun iconForOs(os: String): ImageVector = when (os.lowercase()) {
    "ios", "android" -> Icons.Outlined.Smartphone
    "ipados", "tablet" -> Icons.Outlined.Tablet
    "macos", "mac" -> Icons.Outlined.Laptop
    "windows" -> Icons.Outlined.Computer
    else -> Icons.Outlined.Computer
}
