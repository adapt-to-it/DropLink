package app.droplink.android.ui.screens.settings

import android.content.Intent
import android.net.Uri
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
import androidx.compose.material.icons.outlined.BugReport
import androidx.compose.material.icons.outlined.Description
import androidx.compose.material.icons.outlined.Email
import androidx.compose.material.icons.outlined.Info
import androidx.compose.material.icons.outlined.KeyboardArrowRight
import androidx.compose.material.icons.outlined.Lock
import androidx.compose.material.icons.outlined.Shield
import androidx.compose.material.icons.outlined.Smartphone
import androidx.compose.material.icons.outlined.Visibility
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import it.adaptit.droplink.R
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.droplink.android.ui.components.AmbientBackground
import app.droplink.android.ui.components.AppHeader
import app.droplink.android.ui.components.DeviceNameSheetContent
import app.droplink.android.ui.components.HeaderIconButton
import app.droplink.android.ui.components.PasswordSheetContent
import app.droplink.android.clipboard.ClipboardSendActivity
import app.droplink.android.ui.theme.DLColors

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SettingsScreen(
    onBack: () -> Unit,
    vm: SettingsViewModel = hiltViewModel(),
) {
    val cfg by vm.config.collectAsStateWithLifecycle()
    val net by vm.network.collectAsStateWithLifecycle()
    val fp by vm.fingerprint.collectAsStateWithLifecycle()
    val nameSheet by vm.nameSheetVisible.collectAsStateWithLifecycle()
    val namePrefs by vm.deviceNamePrefs.collectAsStateWithLifecycle()
    val pwdSheet by vm.passwordSheetVisible.collectAsStateWithLifecycle()
    val pwdState by vm.passwordState.collectAsStateWithLifecycle()
    val clip by vm.clipboardState.collectAsStateWithLifecycle()
    val clipPair by vm.clipboardPair.collectAsStateWithLifecycle()
    val context = LocalContext.current

    AmbientBackground {
        Column(modifier = Modifier.fillMaxSize()) {
            AppHeader(
                title = stringResource(R.string.settings_title),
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
                    DeviceCard(
                        deviceName = namePrefs.displayName,
                        ip = net.lanIp ?: "—",
                        port = cfg?.port?.toString() ?: "—",
                        id = fp?.let { it.take(12) } ?: "—",
                        version = vm.version,
                        onEditName = { vm.openNameSheet() },
                    )
                }

                item {
                    SecurityCard(
                        passwordOn = pwdState.enabled,
                        passwordSet = pwdState.value.isNotBlank(),
                        discoverable = cfg?.discoverable == true,
                        onTogglePassword = { v -> vm.togglePassword(v) },
                        onEditPassword = { vm.openPasswordSheet() },
                        onToggleDiscoverable = { v -> vm.toggleDiscoverable(v) },
                    )
                }

                item {
                    ClipboardCard(
                        state = clip,
                        pair = clipPair,
                        onToggleEnabled = { v -> vm.setClipboardEnabled(v) },
                        onOpenSend = {
                            context.startActivity(
                                Intent(context, ClipboardSendActivity::class.java)
                                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
                            )
                        },
                        onToggleDevice = { id, v -> vm.setClipboardDeviceEnabled(id, v) },
                        onUnpair = { id -> vm.unpairClipboardDevice(id) },
                        onPair = { peer -> vm.pairClipboardWith(peer) },
                        onAnswer = { v -> vm.answerClipboardPair(v) },
                        onRetry = { vm.retryClipboardPairing() },
                        onPairingMode = { v -> vm.setClipboardPairing(v) },
                    )
                }

                item {
                    InfoCard(
                        onFeedback = { context.openMail(FEEDBACK_SUBJECT) },
                        onReportBug = { context.openMail(BUG_SUBJECT) },
                        onPrivacy = { context.openInBrowser(PRIVACY_URL) },
                    )
                }
            }
        }

        if (nameSheet) {
            val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
            ModalBottomSheet(
                onDismissRequest = { vm.closeNameSheet() },
                sheetState = sheetState,
                containerColor = DLColors.SurfaceContainer,
            ) {
                DeviceNameSheetContent(
                    initialName = namePrefs.displayName,
                    showDontAskAgain = false,
                    onConfirm = { name, _ -> vm.confirmName(name) },
                    onCancel = { vm.closeNameSheet() },
                )
            }
        }

        if (pwdSheet) {
            val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
            ModalBottomSheet(
                onDismissRequest = { vm.closePasswordSheet() },
                sheetState = sheetState,
                containerColor = DLColors.SurfaceContainer,
            ) {
                PasswordSheetContent(
                    initialValue = pwdState.value,
                    onConfirm = { value -> vm.confirmPassword(value) },
                    onCancel = { vm.closePasswordSheet() },
                )
            }
        }
    }
}

private const val FEEDBACK_SUBJECT = "DropLink — Feedback"
private const val BUG_SUBJECT = "DropLink — Bug report"
private const val SUPPORT_EMAIL = "info@droplnk.app"
private const val PRIVACY_URL = "https://droplnk.app/privacy"

private fun android.content.Context.openMail(subject: String) {
    val uri = Uri.parse(
        "mailto:" + SUPPORT_EMAIL + "?subject=" + Uri.encode(subject),
    )
    val intent = Intent(Intent.ACTION_SENDTO, uri).apply {
        addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
    }
    runCatching { startActivity(intent) }
}

private fun android.content.Context.openInBrowser(url: String) {
    // Custom Tab quando disponibile, fallback ACTION_VIEW. Niente dipendenza
    // androidx.browser per evitare aggiunte gradle: gli OEM moderni risolvono
    // ACTION_VIEW http(s) sul browser di sistema, sufficiente per privacy policy.
    val intent = Intent(Intent.ACTION_VIEW, Uri.parse(url)).apply {
        addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
    }
    runCatching { startActivity(intent) }
}

// MARK: — DEVICE CARD

@Composable
private fun DeviceCard(
    deviceName: String,
    ip: String,
    port: String,
    id: String,
    version: String,
    onEditName: () -> Unit,
) {
    GlassFrame {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            CardHeader(icon = Icons.Outlined.Smartphone, label = stringResource(R.string.settings_section_device))

            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(10.dp))
                    .background(Color.Black.copy(alpha = 0.25f))
                    .border(0.5.dp, Color.White.copy(alpha = 0.05f), RoundedCornerShape(10.dp))
                    .clickable(onClick = onEditName)
                    .padding(10.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Icon(
                    Icons.Outlined.Smartphone,
                    contentDescription = null,
                    tint = DLColors.Accent,
                    modifier = Modifier.size(18.dp),
                )
                Column(modifier = Modifier.weight(1f)) {
                    MonoLabelXS(stringResource(R.string.settings_label_device_name))
                    Spacer(Modifier.height(1.dp))
                    Text(
                        deviceName,
                        color = DLColors.OnSurface,
                        fontSize = 14.sp,
                        fontWeight = FontWeight.SemiBold,
                    )
                }
                Icon(
                    Icons.Outlined.KeyboardArrowRight,
                    contentDescription = null,
                    tint = DLColors.OnSurfaceMuted,
                    modifier = Modifier.size(16.dp),
                )
            }

            // Meta grid 2 col
            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    MetaTile(k = "IP", v = ip, modifier = Modifier.weight(1f))
                    MetaTile(k = "PORT", v = port, modifier = Modifier.weight(1f))
                }
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    MetaTile(k = "ID", v = id, modifier = Modifier.weight(1f))
                    MetaTile(k = "VER.", v = version, modifier = Modifier.weight(1f))
                }
            }
        }
    }
}

@Composable
private fun MetaTile(k: String, v: String, modifier: Modifier = Modifier) {
    Column(
        modifier = modifier
            .clip(RoundedCornerShape(8.dp))
            .background(Color.Black.copy(alpha = 0.25f))
            .border(0.5.dp, Color.White.copy(alpha = 0.04f), RoundedCornerShape(8.dp))
            .padding(horizontal = 8.dp, vertical = 6.dp),
    ) {
        Text(
            k,
            color = DLColors.OnSurfaceMuted,
            fontSize = 8.5.sp,
            letterSpacing = 1.sp,
            fontFamily = FontFamily.Monospace,
        )
        Spacer(Modifier.height(1.dp))
        Text(
            v,
            color = DLColors.OnSurface,
            fontSize = 11.sp,
            fontFamily = FontFamily.Monospace,
        )
    }
}

// MARK: — SECURITY CARD

@Composable
private fun SecurityCard(
    passwordOn: Boolean,
    passwordSet: Boolean,
    discoverable: Boolean,
    onTogglePassword: (Boolean) -> Unit,
    onEditPassword: () -> Unit,
    onToggleDiscoverable: (Boolean) -> Unit,
) {
    GlassFrame {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            CardHeader(icon = Icons.Outlined.Shield, label = stringResource(R.string.settings_section_security))
            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                ToggleSettingsRow(
                    icon = Icons.Outlined.Lock,
                    title = stringResource(R.string.settings_password_default),
                    meta = when {
                        passwordOn && passwordSet -> stringResource(R.string.settings_password_active)
                        passwordOn -> stringResource(R.string.settings_password_missing)
                        else -> stringResource(R.string.settings_password_inactive)
                    },
                    on = passwordOn,
                    onChange = onTogglePassword,
                    onRowClick = if (passwordSet) onEditPassword else null,
                )
                ToggleSettingsRow(
                    icon = Icons.Outlined.Visibility,
                    title = stringResource(R.string.settings_discoverable),
                    meta = if (discoverable)
                        stringResource(R.string.settings_discoverable_on)
                    else
                        stringResource(R.string.settings_discoverable_off),
                    on = discoverable,
                    onChange = onToggleDiscoverable,
                )
            }
        }
    }
}

// MARK: — INFO CARD

@Composable
private fun InfoCard(
    onFeedback: () -> Unit,
    onReportBug: () -> Unit,
    onPrivacy: () -> Unit,
) {
    GlassFrame {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            CardHeader(icon = Icons.Outlined.Info, label = stringResource(R.string.settings_section_info))
            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                SettingsRow(
                    icon = Icons.Outlined.Email,
                    title = stringResource(R.string.settings_send_feedback),
                    meta = stringResource(R.string.settings_support_email),
                    onClick = onFeedback,
                )
                SettingsRow(
                    icon = Icons.Outlined.BugReport,
                    title = stringResource(R.string.settings_report_bug),
                    meta = stringResource(R.string.settings_support_email),
                    onClick = onReportBug,
                )
                SettingsRow(
                    icon = Icons.Outlined.Description,
                    title = stringResource(R.string.settings_privacy_policy),
                    meta = stringResource(R.string.settings_privacy_url),
                    onClick = onPrivacy,
                )
            }
        }
    }
}

// MARK: — Generic rows

@Composable
internal fun SettingsRow(
    icon: ImageVector,
    title: String,
    meta: String?,
    onClick: () -> Unit,
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(10.dp))
            .background(Color.White.copy(alpha = 0.02f))
            .border(0.5.dp, Color.White.copy(alpha = 0.04f), RoundedCornerShape(10.dp))
            .clickable(onClick = onClick)
            .padding(10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Icon(icon, contentDescription = null, tint = DLColors.OnSurfaceMuted, modifier = Modifier.size(16.dp))
        Column(modifier = Modifier.weight(1f)) {
            Text(
                title,
                color = DLColors.OnSurface,
                fontSize = 13.5.sp,
                fontWeight = FontWeight.Medium,
            )
            if (meta != null) {
                Spacer(Modifier.height(1.dp))
                Text(
                    meta,
                    color = DLColors.OnSurfaceMuted,
                    fontSize = 10.sp,
                    fontFamily = FontFamily.Monospace,
                )
            }
        }
        Icon(
            Icons.Outlined.KeyboardArrowRight,
            contentDescription = null,
            tint = DLColors.OnSurfaceMuted,
            modifier = Modifier.size(14.dp),
        )
    }
}

@Composable
internal fun ToggleSettingsRow(
    icon: ImageVector,
    title: String,
    meta: String,
    on: Boolean,
    onChange: (Boolean) -> Unit,
    onRowClick: (() -> Unit)? = null,
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(10.dp))
            .background(Color.White.copy(alpha = 0.02f))
            .border(0.5.dp, Color.White.copy(alpha = 0.04f), RoundedCornerShape(10.dp))
            .clickable { onRowClick?.invoke() ?: onChange(!on) }
            .padding(10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Icon(icon, contentDescription = null, tint = DLColors.OnSurfaceMuted, modifier = Modifier.size(16.dp))
        Column(modifier = Modifier.weight(1f)) {
            Text(
                title,
                color = DLColors.OnSurface,
                fontSize = 13.5.sp,
                fontWeight = FontWeight.Medium,
            )
            Spacer(Modifier.height(1.dp))
            Text(
                meta,
                color = DLColors.OnSurfaceMuted,
                fontSize = 10.sp,
                fontFamily = FontFamily.Monospace,
            )
        }
        MiniToggle(on = on, onChange = onChange)
    }
}

@Composable
internal fun MiniToggle(on: Boolean, onChange: (Boolean) -> Unit) {
    val trackColor = if (on) DLColors.Accent else Color.White.copy(alpha = 0.10f)
    Box(
        modifier = Modifier
            .size(width = 36.dp, height = 20.dp)
            .clip(RoundedCornerShape(10.dp))
            .background(trackColor)
            .clickable { onChange(!on) }
            .padding(2.dp),
        contentAlignment = if (on) Alignment.CenterEnd else Alignment.CenterStart,
    ) {
        Box(
            modifier = Modifier
                .size(16.dp)
                .clip(CircleShape)
                .background(Color.White),
        )
    }
}

// MARK: — Helpers

@Composable
internal fun GlassFrame(content: @Composable () -> Unit) {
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
internal fun CardHeader(icon: ImageVector, label: String) {
    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Icon(icon, contentDescription = null, tint = DLColors.OnSurfaceMuted, modifier = Modifier.size(14.dp))
        Text(
            label,
            color = DLColors.OnSurfaceMuted,
            fontSize = 10.sp,
            letterSpacing = 0.4.sp,
            fontWeight = FontWeight.SemiBold,
            fontFamily = FontFamily.Monospace,
        )
    }
}

@Composable
internal fun MonoLabelXS(text: String) {
    Text(
        text,
        color = DLColors.OnSurfaceMuted,
        fontSize = 9.5.sp,
        letterSpacing = 1.sp,
        fontFamily = FontFamily.Monospace,
    )
}

