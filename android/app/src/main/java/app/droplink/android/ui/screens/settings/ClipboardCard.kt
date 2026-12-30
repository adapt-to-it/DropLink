package app.droplink.android.ui.screens.settings

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.ContentPaste
import androidx.compose.material.icons.outlined.Send
import androidx.compose.material.icons.outlined.Smartphone
import androidx.compose.material3.Button
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalLifecycleOwner
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import app.droplink.android.data.ClipboardNearby
import app.droplink.android.data.ClipboardState
import app.droplink.android.ui.theme.DLColors
import app.droplink.corebridge.CoreEvent
import it.adaptit.droplink.R

/**
 * Card "Appunti condivisi" nelle Impostazioni.
 *
 * Con [onPairingMode] la modalità abbinamento è attiva solo mentre la card è
 * visibile, abilitata e l'app è in primo piano.
 */
@Composable
internal fun ClipboardCard(
    state: ClipboardState?,
    pair: CoreEvent.ClipboardPairState?,
    onToggleEnabled: (Boolean) -> Unit,
    onOpenSend: () -> Unit,
    onToggleDevice: (String, Boolean) -> Unit,
    onUnpair: (String) -> Unit,
    onPair: (ClipboardNearby) -> Unit,
    onAnswer: (Boolean) -> Unit,
    onRetry: () -> Unit,
    onPairingMode: (Boolean) -> Unit,
) {
    // Stato non ancora ricevuto dal core: la card non viene mostrata.
    val s = state ?: return
    val lifecycleOwner = LocalLifecycleOwner.current
    var foreground by remember {
        mutableStateOf(lifecycleOwner.lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED))
    }
    DisposableEffect(lifecycleOwner) {
        val observer = LifecycleEventObserver { _, event ->
            when (event) {
                Lifecycle.Event.ON_RESUME -> foreground = true
                Lifecycle.Event.ON_PAUSE -> foreground = false
                else -> Unit
            }
        }
        lifecycleOwner.lifecycle.addObserver(observer)
        onDispose { lifecycleOwner.lifecycle.removeObserver(observer) }
    }
    DisposableEffect(s.enabled, foreground) {
        if (s.enabled && foreground) {
            onPairingMode(true)
            onDispose { onPairingMode(false) }
        } else {
            onDispose { }
        }
    }

    GlassFrame {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            CardHeader(icon = Icons.Outlined.ContentPaste, label = stringResource(R.string.clip_section))
            ToggleSettingsRow(
                icon = Icons.Outlined.ContentPaste,
                title = stringResource(R.string.clip_title),
                meta = stringResource(R.string.clip_subtitle),
                on = s.enabled,
                onChange = onToggleEnabled,
            )
            if (s.enabled) {
                Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    SettingsRow(
                        icon = Icons.Outlined.Send,
                        title = stringResource(R.string.clip_send),
                        meta = null,
                        onClick = onOpenSend,
                    )

                    MonoLabelXS(stringResource(R.string.clip_devices))
                    if (s.devices.isEmpty()) {
                        Text(
                            stringResource(R.string.clip_no_devices),
                            color = DLColors.OnSurfaceMuted,
                            fontSize = 11.sp,
                        )
                    }
                    s.devices.forEach { device ->
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(horizontal = 10.dp, vertical = 6.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(10.dp),
                        ) {
                            Text(
                                device.name,
                                modifier = Modifier.weight(1f),
                                color = DLColors.OnSurface,
                                fontSize = 13.5.sp,
                                fontWeight = FontWeight.Medium,
                            )
                            MiniToggle(on = device.enabled, onChange = { onToggleDevice(device.id, it) })
                            TextButton(onClick = { onUnpair(device.id) }) {
                                Text(
                                    stringResource(R.string.clip_remove),
                                    color = DLColors.OnSurfaceMuted,
                                    fontSize = 11.sp,
                                    fontFamily = FontFamily.Monospace,
                                )
                            }
                        }
                    }

                    if (s.nearby.isNotEmpty()) {
                        MonoLabelXS(stringResource(R.string.clip_nearby))
                        s.nearby.forEach { peer ->
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(horizontal = 10.dp, vertical = 6.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(10.dp),
                            ) {
                                Icon(
                                    Icons.Outlined.Smartphone,
                                    contentDescription = null,
                                    tint = DLColors.OnSurfaceMuted,
                                    modifier = Modifier.size(16.dp),
                                )
                                Text(
                                    peer.name,
                                    modifier = Modifier.weight(1f),
                                    color = DLColors.OnSurface,
                                    fontSize = 13.5.sp,
                                    fontWeight = FontWeight.Medium,
                                )
                                TextButton(onClick = { onPair(peer) }) {
                                    Text(
                                        stringResource(R.string.clip_pair),
                                        color = DLColors.Accent,
                                        fontSize = 11.sp,
                                        fontFamily = FontFamily.Monospace,
                                    )
                                }
                            }
                        }
                        Text(
                            stringResource(R.string.clip_nearby_hint),
                            color = DLColors.OnSurfaceMuted,
                            fontSize = 10.sp,
                        )
                    }

                    if (pair != null && pair.phase != PHASE_DONE) {
                        PairSection(pair = pair, onAnswer = onAnswer, onRetry = onRetry)
                    }
                }
            }
        }
    }
}

/** Sezione di abbinamento: codice da confermare, attesa o errore. */
@Composable
private fun PairSection(
    pair: CoreEvent.ClipboardPairState,
    onAnswer: (Boolean) -> Unit,
    onRetry: () -> Unit,
) {
    var confirmed by remember(pair) { mutableStateOf(false) }
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(10.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        when (pair.phase) {
            PHASE_CODE -> {
                Text(
                    pair.peerName,
                    color = DLColors.OnSurface,
                    fontSize = 13.5.sp,
                    fontWeight = FontWeight.Medium,
                )
                Text(
                    pair.code.orEmpty().chunked(3).joinToString("  "),
                    color = DLColors.OnSurface,
                    fontSize = 28.sp,
                    fontWeight = FontWeight.SemiBold,
                    fontFamily = FontFamily.Monospace,
                )
                Text(
                    stringResource(R.string.clip_code_hint),
                    color = DLColors.OnSurfaceMuted,
                    fontSize = 10.sp,
                )
                Spacer(Modifier.height(2.dp))
                if (confirmed) {
                    Text(
                        stringResource(R.string.clip_waiting),
                        color = DLColors.OnSurfaceMuted,
                        fontSize = 11.sp,
                    )
                } else {
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        TextButton(onClick = { onAnswer(false) }) {
                            Text(stringResource(R.string.button_cancel), color = DLColors.OnSurfaceMuted)
                        }
                        Button(onClick = {
                            confirmed = true
                            onAnswer(true)
                        }) {
                            Text(stringResource(R.string.button_confirm))
                        }
                    }
                }
            }
            PHASE_ERROR -> {
                Text(
                    stringResource(errorText(pair.error)),
                    color = DLColors.OnSurfaceMuted,
                    fontSize = 11.sp,
                )
                Button(onClick = onRetry) {
                    Text(stringResource(R.string.button_retry))
                }
            }
            else -> Unit
        }
    }
}

private fun errorText(code: String?): Int = when (code) {
    "not_ready" -> R.string.clip_err_not_ready
    "busy" -> R.string.clip_err_busy
    "rejected" -> R.string.clip_err_rejected
    "cancelled" -> R.string.clip_err_cancelled
    "timeout" -> R.string.clip_err_timeout
    "unreachable" -> R.string.clip_err_unreachable
    "unsupported" -> R.string.clip_err_unsupported
    else -> R.string.clip_err_other
}

private const val PHASE_CODE = "code"
private const val PHASE_ERROR = "error"
private const val PHASE_DONE = "done"
