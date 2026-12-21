package app.droplink.android.ui.screens.history

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.ArrowBack
import androidx.compose.material.icons.outlined.InsertDriveFile
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import app.droplink.android.ui.components.AmbientBackground
import app.droplink.android.ui.components.AppHeader
import app.droplink.android.ui.components.EmptyState
import app.droplink.android.ui.components.GlassCard
import app.droplink.android.ui.components.HeaderIconButton
import app.droplink.android.ui.components.SectionHeader
import app.droplink.android.ui.components.StatCell
import app.droplink.android.ui.theme.DLColors
import app.droplink.android.util.formatBytes

private data class HistoryItem(val name: String, val sizeBytes: Long, val from: String, val whenLabel: String)

@Composable
fun ReceivedHistoryScreen(
    onBack: () -> Unit,
) {
    // TODO(core-wiring): leggere da Room db locale che ascolta CoreEvent.FileReceived
    val items = listOf(
        HistoryItem("contratto.pdf", 1_240_000, "MacBook di Marco", "Oggi 10:24"),
        HistoryItem("vacanze.zip", 412_000_000, "iPhone 15", "Ieri"),
        HistoryItem("logo.svg", 18_500, "ThinkPad", "Lun 12 mag"),
    )
    val totalBytes = items.sumOf { it.sizeBytes }

    Scaffold(containerColor = DLColors.Surface) { padding ->
        AmbientBackground {
            Column(modifier = Modifier.fillMaxSize().padding(padding)) {
                AppHeader(
                    title = "Cronologia",
                    leading = {
                        HeaderIconButton(
                            icon = Icons.Outlined.ArrowBack,
                            contentDescription = "Indietro",
                            onClick = onBack,
                        )
                    },
                )

                LazyColumn(
                    contentPadding = androidx.compose.foundation.layout.PaddingValues(20.dp),
                    verticalArrangement = Arrangement.spacedBy(12.dp),
                    modifier = Modifier.fillMaxSize(),
                ) {
                    item {
                        GlassCard {
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.SpaceBetween,
                            ) {
                                StatCell(value = items.size.toString(), label = "File")
                                StatCell(value = formatBytes(totalBytes), label = "Totale")
                                StatCell(value = items.firstOrNull()?.whenLabel ?: "—", label = "Ultimo")
                            }
                        }
                    }

                    item { SectionHeader("Ricevuti") }

                    if (items.isEmpty()) {
                        item { GlassCard { EmptyState(title = "Nessun file ricevuto", description = "Quando ricevi qualcosa, lo trovi qui.") } }
                    } else {
                        items(items) { item ->
                            GlassCard {
                                Row(
                                    modifier = Modifier.fillMaxWidth(),
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                                ) {
                                    Icon(Icons.Outlined.InsertDriveFile, contentDescription = null, tint = DLColors.Accent)
                                    Column(modifier = Modifier.weight(1f)) {
                                        Text(item.name, style = MaterialTheme.typography.titleMedium, color = DLColors.OnSurface)
                                        Text(
                                            "${formatBytes(item.sizeBytes)} • ${item.from}",
                                            style = MaterialTheme.typography.bodySmall,
                                            color = DLColors.OnSurfaceMuted,
                                        )
                                    }
                                    Text(item.whenLabel, style = MaterialTheme.typography.labelMedium, color = DLColors.OnSurfaceMuted)
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
