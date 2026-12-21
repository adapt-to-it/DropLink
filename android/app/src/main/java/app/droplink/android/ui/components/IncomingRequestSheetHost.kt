package app.droplink.android.ui.components

import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.droplink.android.ui.theme.DLColors

/**
 * Host globale del bottom sheet per richieste di trasferimento in arrivo.
 *
 * Da invocare a livello root (sopra il NavHost) così il sheet appare in
 * qualsiasi schermata.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun IncomingRequestSheetHost(
    vm: IncomingRequestSheetViewModel = hiltViewModel(),
) {
    val request by vm.first.collectAsStateWithLifecycle()
    val current = request ?: return

    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)

    ModalBottomSheet(
        onDismissRequest = { vm.reject(current.id) },
        sheetState = sheetState,
        containerColor = DLColors.SurfaceContainer,
    ) {
        IncomingRequestSheet(
            request = current,
            onAccept = { vm.accept(current.id) },
            onReject = { vm.reject(current.id) },
        )
    }
}
