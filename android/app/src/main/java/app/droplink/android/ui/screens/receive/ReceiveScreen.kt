package app.droplink.android.ui.screens.receive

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
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.ArrowBack
import androidx.compose.material.icons.outlined.Download
import androidx.compose.material.icons.outlined.Lock
import androidx.compose.material.icons.outlined.Public
import androidx.compose.material.icons.outlined.QrCode
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.res.stringResource
import it.adaptit.droplink.R
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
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
import app.droplink.android.ui.components.QrCodeView
import app.droplink.android.ui.theme.DLColors
import kotlinx.coroutines.delay

@Composable
fun ReceiveScreen(
    onBack: () -> Unit,
    onTransferStart: (String) -> Unit,
    onOpenHistory: () -> Unit,
    onOpenSettings: () -> Unit = {},
    vm: ReceiveViewModel = hiltViewModel(),
) {
    val state by vm.state.collectAsStateWithLifecycle()

    AmbientBackground {
        Column(modifier = Modifier.fillMaxSize()) {
            AppHeader(
                title = stringResource(R.string.receive_title),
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
                contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 24.dp),
                verticalArrangement = Arrangement.spacedBy(16.dp),
            ) {
                if (state.passwordRequired) {
                    item {
                        InlineBanner(
                            text = stringResource(R.string.receive_banner_password_required),
                            kind = BannerKind.WARN,
                            modifier = Modifier
                                .fillMaxWidth()
                                .clickable(onClick = onOpenSettings),
                        )
                    }
                }
                item {
                    InsertCodeCard(
                        input = state.remoteInput,
                        resolving = state.resolving,
                        errorMessage = state.codeError,
                        onChange = vm::onInputChange,
                        onContinue = { vm.submitCode(onTransferStart) },
                    )
                }
                if (state.passwordPromptVisible) {
                    item {
                        PasswordPromptCard(
                            error = state.passwordError,
                            resolving = state.resolving,
                            onConfirm = { pw -> vm.submitPassword(pw, onTransferStart) },
                        )
                    }
                }
                item { OrDivider() }
                item {
                    QrReceiveCard(
                        lanIp = state.lanIp,
                        port = 8080, // TODO(core-wiring): porta reale da CoreConfig
                    )
                }
            }
        }
    }
}

// MARK: — INSERISCI CODICE

@Composable
private fun InsertCodeCard(
    input: String,
    resolving: Boolean,
    errorMessage: String?,
    onChange: (String) -> Unit,
    onContinue: () -> Unit,
) {
    GlassFrame {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 24.dp, vertical = 24.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            CardHeader(icon = Icons.Outlined.Download, label = stringResource(R.string.receive_section_insert_code))

            OtpAlphaInput(
                value = input,
                onValueChange = onChange,
                length = 6,
            )

            if (errorMessage != null) {
                Text(
                    errorMessage,
                    color = DLColors.Danger,
                    fontSize = 12.sp,
                    textAlign = TextAlign.Center,
                    modifier = Modifier.fillMaxWidth(),
                )
            } else {
                Text(
                    stringResource(R.string.receive_hint_code_format),
                    color = DLColors.OnSurfaceMuted,
                    fontSize = 11.sp,
                    fontFamily = FontFamily.Monospace,
                    letterSpacing = 0.8.sp,
                    textAlign = TextAlign.Center,
                    modifier = Modifier.fillMaxWidth(),
                )
            }

            Spacer(Modifier.height(4.dp))

            ContinueButton(enabled = input.isNotBlank() && !resolving, loading = resolving, onClick = onContinue)
        }
    }
}

@Composable
private fun OtpAlphaInput(
    value: String,
    onValueChange: (String) -> Unit,
    length: Int,
) {
    // Un testo più lungo di un codice è un link: si vede al posto delle caselle.
    val isLink = value.length > length
    BasicTextField(
        value = value,
        onValueChange = onValueChange,
        singleLine = true,
        keyboardOptions = KeyboardOptions(
            keyboardType = KeyboardType.Ascii,
            capitalization = KeyboardCapitalization.None,
            autoCorrectEnabled = false,
        ),
        textStyle = TextStyle(color = if (isLink) DLColors.Accent else Color.Transparent, fontFamily = FontFamily.Monospace),
        cursorBrush = SolidColor(if (isLink) DLColors.Accent else Color.Transparent),
        decorationBox = { innerTextField ->
            if (isLink) Box(Modifier.fillMaxWidth().height(56.dp), contentAlignment = Alignment.CenterStart) { innerTextField() }
            else Row(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Spacer(Modifier.weight(1f))
                for (i in 0 until length) {
                    val ch = value.getOrNull(i)?.uppercase() ?: ""
                    val filled = ch.isNotEmpty()
                    val active = i == value.length
                    Box(
                        modifier = Modifier
                            .size(width = 44.dp, height = 56.dp)
                            .clip(RoundedCornerShape(12.dp))
                            .background(
                                if (filled || active) DLColors.Accent.copy(alpha = 0.14f)
                                else Color.White.copy(alpha = 0.06f),
                            )
                            .border(
                                width = 1.dp,
                                color = if (filled || active) DLColors.Accent.copy(alpha = 0.50f)
                                else Color.White.copy(alpha = 0.20f),
                                shape = RoundedCornerShape(12.dp),
                            ),
                        contentAlignment = Alignment.Center,
                    ) {
                        Text(
                            text = ch,
                            color = DLColors.Accent,
                            fontSize = 22.sp,
                            fontWeight = FontWeight.SemiBold,
                            fontFamily = FontFamily.Monospace,
                        )
                    }
                }
                Spacer(Modifier.weight(1f))
            }
        },
    )
}

@Composable
private fun ContinueButton(enabled: Boolean, loading: Boolean = false, onClick: () -> Unit) {
    val bg: Brush = if (enabled) {
        Brush.linearGradient(colors = listOf(DLColors.Accent, DLColors.AccentDeep))
    } else {
        Brush.linearGradient(colors = listOf(Color.White.copy(alpha = 0.08f), Color.White.copy(alpha = 0.08f)))
    }
    val tint = if (enabled) Color(0xFF0F1419) else DLColors.OnSurfaceMuted

    Row(
        modifier = Modifier
            .fillMaxWidth()
            .height(40.dp)
            .clip(RoundedCornerShape(100.dp))
            .background(bg)
            .clickable(enabled = enabled, onClick = onClick),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Spacer(Modifier.weight(1f))
        if (loading) {
            androidx.compose.material3.CircularProgressIndicator(
                color = tint,
                strokeWidth = 2.dp,
                modifier = Modifier.size(16.dp),
            )
        } else {
            Icon(Icons.Outlined.Download, contentDescription = null, tint = tint, modifier = Modifier.size(18.dp))
        }
        Text(
            stringResource(R.string.button_continue),
            color = tint,
            fontSize = 14.sp,
            fontWeight = FontWeight.Medium,
        )
        Spacer(Modifier.weight(1f))
    }
}

// MARK: — PASSWORD RICHIESTA (share remoto protetto)

@Composable
private fun PasswordPromptCard(
    error: String?,
    resolving: Boolean,
    onConfirm: (String) -> Unit,
) {
    var value by remember { mutableStateOf("") }

    GlassFrame {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 24.dp, vertical = 24.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            CardHeader(icon = Icons.Outlined.Lock, label = stringResource(R.string.receive_section_password))

            Text(
                stringResource(R.string.receive_password_hint),
                color = DLColors.OnSurfaceMuted,
                fontSize = 12.sp,
            )

            OutlinedTextField(
                value = value,
                onValueChange = { value = it.take(64) },
                singleLine = true,
                label = { Text(stringResource(R.string.sheet_password_field_label)) },
                visualTransformation = PasswordVisualTransformation(),
                isError = error != null,
                keyboardOptions = KeyboardOptions(
                    keyboardType = KeyboardType.Password,
                    imeAction = ImeAction.Done,
                ),
                colors = OutlinedTextFieldDefaults.colors(
                    focusedTextColor = DLColors.OnSurface,
                    unfocusedTextColor = DLColors.OnSurface,
                    focusedBorderColor = DLColors.Accent,
                    unfocusedBorderColor = Color.White.copy(alpha = 0.18f),
                    focusedLabelColor = DLColors.Accent,
                    unfocusedLabelColor = DLColors.OnSurfaceMuted,
                    cursorColor = DLColors.Accent,
                    errorBorderColor = DLColors.Danger,
                    errorLabelColor = DLColors.Danger,
                ),
                modifier = Modifier.fillMaxWidth(),
            )

            if (error != null) {
                Text(
                    error,
                    color = DLColors.Danger,
                    fontSize = 12.sp,
                )
            }

            ContinueButton(
                enabled = value.isNotBlank() && !resolving,
                loading = resolving,
                onClick = { onConfirm(value.trim()) },
            )
        }
    }
}

// MARK: — OPPURE divider

@Composable
private fun OrDivider() {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Box(
            modifier = Modifier
                .weight(1f)
                .height(1.dp)
                .background(Color.White.copy(alpha = 0.10f)),
        )
        Text(
            stringResource(R.string.label_or),
            color = DLColors.OnSurfaceMuted,
            fontSize = 10.5.sp,
            fontFamily = FontFamily.Monospace,
            letterSpacing = 1.2.sp,
        )
        Box(
            modifier = Modifier
                .weight(1f)
                .height(1.dp)
                .background(Color.White.copy(alpha = 0.10f)),
        )
    }
}

// MARK: — IL TUO QR · RICEVI

@Composable
private fun QrReceiveCard(lanIp: String?, port: Int) {
    val url = "${lanIp ?: "—"}:$port"
    val payload = "http://${lanIp ?: "localhost"}:$port"

    GlassFrame {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 24.dp, vertical = 24.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            CardHeader(icon = Icons.Outlined.QrCode, label = stringResource(R.string.receive_section_your_qr))

            Box(
                modifier = Modifier.fillMaxWidth(),
                contentAlignment = Alignment.Center,
            ) {
                QrCodeView(payload = payload, sizeDp = 168)
            }

            Text(
                stringResource(R.string.receive_hint_show_qr_to_sender),
                color = DLColors.OnSurfaceMuted,
                fontSize = 13.sp,
                textAlign = TextAlign.Center,
                modifier = Modifier.fillMaxWidth(),
            )

            Spacer(Modifier.height(2.dp))

            UrlRow(url = url)
        }
    }
}

@Composable
private fun UrlRow(url: String) {
    val clipboard = LocalClipboardManager.current
    var copied by remember { mutableStateOf(false) }
    androidx.compose.runtime.LaunchedEffect(copied) {
        if (copied) { delay(1400); copied = false }
    }

    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(16.dp))
            .background(Color.White.copy(alpha = 0.06f))
            .border(1.dp, Color.White.copy(alpha = 0.10f), RoundedCornerShape(16.dp))
            .padding(horizontal = 14.dp, vertical = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Icon(
            Icons.Outlined.Public,
            contentDescription = null,
            tint = DLColors.OnSurfaceMuted,
            modifier = Modifier.size(14.dp),
        )
        Text(
            url,
            color = DLColors.OnSurface,
            fontSize = 13.sp,
            fontFamily = FontFamily.Monospace,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f),
        )
        Box(
            modifier = Modifier
                .clip(RoundedCornerShape(100.dp))
                .background(if (copied) DLColors.Ok.copy(alpha = 0.30f) else DLColors.Accent.copy(alpha = 0.22f))
                .clickable {
                    clipboard.setText(AnnotatedString(url))
                    copied = true
                }
                .padding(horizontal = 12.dp, vertical = 6.dp),
        ) {
            Text(
                if (copied) stringResource(R.string.button_copied) else stringResource(R.string.button_copy),
                color = if (copied) DLColors.Ok else DLColors.Accent,
                fontSize = 11.sp,
                fontWeight = FontWeight.SemiBold,
                letterSpacing = 0.5.sp,
            )
        }
    }
}

// MARK: — Helpers

@Composable
private fun GlassFrame(content: @Composable () -> Unit) {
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
private fun CardHeader(icon: ImageVector, label: String) {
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
