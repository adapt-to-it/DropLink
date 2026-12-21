package app.droplink.android.data

import app.droplink.corebridge.CoreBridge
import app.droplink.corebridge.CoreEvent
import app.droplink.corebridge.PeerInfo
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import javax.inject.Inject
import javax.inject.Singleton

@Singleton
class PeerRepository @Inject constructor(
    private val core: CoreBridge,
) {
    private val _peers = MutableStateFlow<List<PeerInfo>>(emptyList())
    val peers: StateFlow<List<PeerInfo>> = _peers.asStateFlow()

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)

    init {
        scope.launch {
            core.events.collect { event ->
                when (event) {
                    is CoreEvent.PeerAdded -> _peers.update { list ->
                        if (list.any { it.id == event.peer.id }) list
                        else list + event.peer
                    }
                    is CoreEvent.PeerRemoved -> _peers.update { list ->
                        list.filterNot { it.id == event.peerId }
                    }
                    is CoreEvent.PeerUpdated -> _peers.update { list ->
                        // peer_updated porta solo {id, status, display_name}: merge
                        // dei campi valorizzati sul peer esistente, mai replace
                        // (perderemmo ip/port/certFp e i send fallirebbero).
                        list.map { existing ->
                            if (existing.id != event.peer.id) existing
                            else existing.copy(
                                displayName = event.peer.displayName.ifEmpty { existing.displayName },
                                online = event.peer.online,
                            )
                        }
                    }
                    else -> Unit
                }
            }
        }
    }
}
