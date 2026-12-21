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
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Check
import androidx.compose.material.icons.outlined.Smartphone
import androidx.compose.material3.Icon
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
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.stringResource
import it.adaptit.droplink.R
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.droplink.android.ui.theme.DLColors

/**
 * Contenuto del ModalBottomSheet "Nome dispositivo".
 *
 * - `initialName`: nome corrente / default Build.MODEL.
 * - `showDontAskAgain`: true al primo prompt allo startup, false in Settings.
 * - `onConfirm(name, dontShowAgain)`: persiste e ri-annuncia mDNS.
 * - `onDismissForever`: dal pulsante "Non mostrare più" (solo prompt).
 * - `onCancel`: chiude senza salvare (solo Settings).
 */
@Composable
fun DeviceNameSheetContent(
    initialName: String,
    showDontAskAgain: Boolean,
    onConfirm: (name: String, dontShowAgain: Boolean) -> Unit,
    onDismissForever: () -> Unit = {},
    onCancel: () -> Unit = {},
) {
    var name by remember { mutableStateOf(initialName) }
    var dontShow by remember { mutableStateOf(false) }

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 20.dp, vertical = 12.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Box(
                modifier = Modifier
                    .size(32.dp)
                    .clip(CircleShape)
                    .background(DLColors.Accent.copy(alpha = 0.18f)),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    Icons.Outlined.Smartphone,
                    contentDescription = null,
                    tint = DLColors.Accent,
                    modifier = Modifier.size(18.dp),
                )
            }
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    stringResource(R.string.sheet_device_name_title),
                    color = DLColors.OnSurface,
                    fontSize = 17.sp,
                    fontWeight = FontWeight.SemiBold,
                )
                Spacer(Modifier.height(2.dp))
                Text(
                    stringResource(R.string.sheet_device_name_desc),
                    color = DLColors.OnSurfaceMuted,
                    fontSize = 12.sp,
                    fontFamily = FontFamily.Monospace,
                )
            }
        }

        OutlinedTextField(
            value = name,
            onValueChange = { name = it.take(40) },
            singleLine = true,
            label = { Text(stringResource(R.string.sheet_device_name_field_label)) },
            placeholder = { Text(initialName) },
            modifier = Modifier.fillMaxWidth(),
            keyboardOptions = KeyboardOptions(
                capitalization = KeyboardCapitalization.Words,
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
            ),
        )

        if (showDontAskAgain) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(10.dp))
                    .clickable { dontShow = !dontShow }
                    .padding(vertical = 6.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Box(
                    modifier = Modifier
                        .size(20.dp)
                        .clip(RoundedCornerShape(5.dp))
                        .background(if (dontShow) DLColors.Accent else Color.Transparent)
                        .border(
                            1.dp,
                            if (dontShow) DLColors.Accent else Color.White.copy(alpha = 0.25f),
                            RoundedCornerShape(5.dp),
                        ),
                    contentAlignment = Alignment.Center,
                ) {
                    if (dontShow) {
                        Icon(
                            Icons.Outlined.Check,
                            contentDescription = null,
                            tint = Color.Black,
                            modifier = Modifier.size(14.dp),
                        )
                    }
                }
                Text(
                    stringResource(R.string.sheet_dont_ask_again),
                    color = DLColors.OnSurface,
                    fontSize = 13.sp,
                )
            }
        }

        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            if (showDontAskAgain) {
                SheetButton(
                    label = stringResource(R.string.button_dont_show_again),
                    primary = false,
                    modifier = Modifier.weight(1f),
                    onClick = onDismissForever,
                )
            } else {
                SheetButton(
                    label = stringResource(R.string.button_cancel),
                    primary = false,
                    modifier = Modifier.weight(1f),
                    onClick = onCancel,
                )
            }
            SheetButton(
                label = stringResource(R.string.button_confirm),
                primary = true,
                enabled = name.trim().isNotEmpty(),
                modifier = Modifier.weight(1f),
                onClick = { onConfirm(name.trim(), dontShow) },
            )
        }
        Spacer(Modifier.height(4.dp))
    }
}

@Composable
private fun SheetButton(
    label: String,
    primary: Boolean,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    onClick: () -> Unit,
) {
    val bg = when {
        !enabled -> Color.White.copy(alpha = 0.06f)
        primary -> DLColors.Accent
        else -> Color.White.copy(alpha = 0.08f)
    }
    val fg = when {
        !enabled -> DLColors.OnSurfaceMuted
        primary -> Color.Black
        else -> DLColors.OnSurface
    }
    Box(
        modifier = modifier
            .clip(RoundedCornerShape(12.dp))
            .background(bg)
            .clickable(enabled = enabled, onClick = onClick)
            .padding(vertical = 12.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            label,
            color = fg,
            fontSize = 14.sp,
            fontWeight = FontWeight.SemiBold,
        )
    }
}
