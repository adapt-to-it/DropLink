// DiscoveryManager.swift
// Local network discovery per iOS via NWBrowser (browse) + NetService (advertise).
// Modello a 3 operazioni atomiche (allineato cross-platform):
//   - OP-A DISCOVER (cold)   : trigger event-driven (start, NWPathMonitor, didBecomeActive)
//   - OP-B REANNOUNCE (reflex): su nuovo peer, soft via setTXTRecord + debounce per-burst 1.5s
//   - OP-C PING              : gestito dal core Rust, niente lato Swift
//
// Niente timer periodici (advertiseRefreshTimer / healthCheckTimer), niente kick-burst,
// niente kickOnNetworkEvent multi-delay, niente soft-status / grace.

import Network
import Foundation
import Darwin
import dnssd

/// Gestisce advertising e discovery Bonjour per DropLink su iOS.
/// Il core Rust NON fa discovery su iOS — Swift lo fa e notifica Rust via FFI.
@MainActor
final class DiscoveryManager: NSObject, ObservableObject {
    static let shared = DiscoveryManager()

    static let serviceType = "_droplink._udp"
    static let serviceDomain = "local."

    private var browser: NWBrowser?
    private var netService: NetService?      // advertising via Bonjour, porta reale senza socket
    /// ID di istanza persistito in App Group UserDefaults: stabile tra cold start
    /// dell'app. Se rigenerato ad ogni avvio (come era in precedenza con
    /// `UUID().uuidString` inline), gli annunci mDNS residui (cache del router /
    /// peer vicini) venivano visti come peer esterni — perché il loro `iid` nel
    /// TXT record non corrispondeva al nuovo `ownInstanceId` del processo.
    private let ownInstanceId: String = {
        let key = "DiscoveryManager.ownInstanceId"
        let defaults = UserDefaults(suiteName: "group.it.mabba.DropLink") ?? .standard
        if let saved = defaults.string(forKey: key), !saved.isEmpty {
            return saved
        }
        let new = UUID().uuidString
        defaults.set(new, forKey: key)
        return new
    }()

    /// True solo dopo `netServiceDidPublish` confermato dal sistema.
    /// Tutti i guard di `setTXTRecord` e `reannounceForNewPeer` controllano
    /// questo flag. Senza, scriviamo TXT su un servizio non ancora pubblicato
    /// e l'update va perso silenziosamente.
    @Published var isAdvertising: Bool = false
    @Published var isBrowsing: Bool = false
    /// true quando iOS nega il permesso rete locale (browser in .waiting PolicyDenied).
    @Published var isLocalNetworkDenied = false
    /// True mentre un transfer è attivo e abbiamo sospeso advertising/browse.
    /// Consumer UI che leggono `isBrowsing` per mostrare banner di errore
    /// (es. `isBrowseHealthFailed`) devono guardare anche questo flag per
    /// non segnalare falsi errori di rete durante la sospensione.
    @Published var isSuspendedForTransfer: Bool = false

    private var publishRetryCount: Int = 0
    private static let maxPublishRetry: Int = 3

    private var currentStatus: String = "available"
    private var advertisedName: String = ""
    private var advertisedPort: UInt16 = 8080
    /// IPv4 LAN corrente, propagato dal `ContentViewModel` via `setLocalIp`.
    /// Inserito nella chiave TXT `ip`: bypassa l'hostname `<UUID>.local` su
    /// Android (NsdManager) che alcune build risolvono con latenza.
    private var advertisedIp: String = ""

    /// Source of truth per la UI è `vm.discoveredDevices`, alimentato da
    /// event bus `peer_added/removed/updated`. DiscoveryManager è puro
    /// browser + advertiser + notifier verso il core Rust (zero stato UI).

    /// Cache di peer già completamente notificati al core Rust, con i
    /// metadati TXT per cui abbiamo già fatto resolve+notify. Usato per
    /// skippare il re-resolve quando NWBrowser re-emette .added per lo
    /// stesso peer dopo refresh().
    private struct NotifiedPeerKey: Hashable {
        let instanceId: String
        let certFp: String
        let status: String
        let displayName: String
    }
    private var notifiedPeers: [String: NotifiedPeerKey] = [:]
    /// Mappa "ip:port" (chiave usata dal core / event bus PeerRemoved) →
    /// Bonjour service name (chiave di `notifiedPeers`).
    private var coreIdToName: [String: String] = [:]

    struct ResolveMetadata {
        let instanceId: String
        let version: String
        let platform: String
        let displayName: String
        let certFp: String
        let status: String
        let endpoint: NWEndpoint
    }

    struct DropLinkPeer: Identifiable, Hashable {
        let id = UUID()
        let name: String        // Bonjour instance name (ID interno per matching)
        let displayName: String // Nome user-friendly dal TXT display_name
        let endpoint: NWEndpoint
        let version: String
        let platform: String
        let port: UInt16
        let status: String      // "available" | "busy"
        let ip: String          // IP risolto (vuoto se non ancora risolto)
        let certFp: String      // QUIC certificate fingerprint (from TXT cert_fp)

        var url: String { ip.isEmpty ? "" : "http://\(ip):\(port)" }
        var isBusy: Bool { status == "busy" }
        var isResolved: Bool { !ip.isEmpty }

        func hash(into hasher: inout Hasher) {
            hasher.combine(name)
        }

        static func == (lhs: DropLinkPeer, rhs: DropLinkPeer) -> Bool {
            lhs.name == rhs.name && lhs.status == rhs.status
        }
    }

    // MARK: - Reflex re-announce (OP-B)

    /// Timestamp dell'ultimo reflex re-announce. Per debounce per-burst 1.5s.
    private var lastReannounceAt: Date?
    /// True se almeno 1 nuovo peer è stato scoperto dentro la finestra di debounce.
    private var pendingReflex: Bool = false
    private var reflexWindowTask: DispatchWorkItem?
    private static let reflexDebounceSeconds: TimeInterval = 1.5
    /// Cache dell'ultimo TXT pubblicato. Se makeTxtRecord produce lo stesso
    /// byte array, skippiamo setTXTRecord per evitare wakeups inutili.
    private var lastTxtData: Data?

    // MARK: - Resolve queue (serializzata via Swift actor)

    private lazy var resolveQueue = ResolveQueue(owner: self)
    /// Mantiene alive i NetService + delegate durante il resolve.
    fileprivate var activeResolvers: [String: (NetService, ServiceResolverDelegate)] = [:]
    /// Metadati indicizzati per Bonjour name, consumati al resolve completato.
    fileprivate var resolveMetadata: [String: ResolveMetadata] = [:]

    // MARK: - Start / Stop

    func start(deviceName: String, port: UInt16 = 8080, status: String = "available") {
        currentStatus = status
        advertisedName = deviceName
        advertisedPort = port
        // Registra il nostro instance_id nel core Rust per filtrare se stessi
        _ = ownInstanceId.withCString { droplink_set_instance_id($0) }
        // Avvia heartbeat PeerManager (discovery gestita da NWBrowser su iOS)
        ownInstanceId.withCString { droplink_start_peer_heartbeat($0) }
        startAdvertising(name: deviceName, port: port, status: status)
        startBrowser()
    }

    /// Aggiorna lo status mDNS annunciato ("available" o "busy").
    /// Soft via setTXTRecord, niente stop+publish.
    func updateStatus(_ status: String) {
        guard status != currentStatus else { return }
        currentStatus = status
        guard isAdvertising, let svc = netService else { return }
        let txt = makeTxtRecord(name: advertisedName, port: advertisedPort, status: status)
        if txt == lastTxtData { return }
        svc.setTXTRecord(txt)
        lastTxtData = txt
    }

    /// Propaga l'IPv4 LAN corrente al TXT record (chiave `ip`).
    /// Se cambia, re-emette il TXT via setTXTRecord (soft, no stop+publish).
    func setLocalIp(_ ip: String) {
        guard ip != advertisedIp else { return }
        advertisedIp = ip
        guard isAdvertising, let svc = netService else { return }
        let txt = makeTxtRecord(name: advertisedName, port: advertisedPort, status: currentStatus)
        if txt == lastTxtData { return }
        svc.setTXTRecord(txt)
        lastTxtData = txt
        AppLogger.debug(.discovery, "TXT updated with local ip=\(ip)")
    }

    /// Re-publish soft del TXT con il fingerprint QUIC corrente.
    /// Chiamato dopo che il core Rust ha avviato il transport QUIC.
    func refreshAdvertising(newName: String? = nil, newPort: UInt16? = nil) {
        if let newName { advertisedName = newName }
        if let newPort { advertisedPort = newPort }
        guard isAdvertising, let svc = netService else {
            // Ancora nessun servizio: prima publish.
            startAdvertising(name: advertisedName, port: advertisedPort, status: currentStatus)
            return
        }
        let txt = makeTxtRecord(name: advertisedName, port: advertisedPort, status: currentStatus)
        if txt == lastTxtData { return }
        svc.setTXTRecord(txt)
        lastTxtData = txt
    }

    func stop() {
        cancelReflexWindow()
        netService?.stop()
        netService = nil
        browser?.cancel()
        browser = nil
        isAdvertising = false
        isBrowsing = false
        notifiedPeers.removeAll()
        coreIdToName.removeAll()
        resolveMetadata.removeAll()
        lastTxtData = nil
        for (_, entry) in activeResolvers {
            entry.0.stop()
        }
        activeResolvers.removeAll()
        Task { await resolveQueue.cancelAll() }
    }

    /// Ferma solo l'advertising Bonjour, lasciando attivo il browsing.
    /// Usato dal toggle "Rilevabile" in Settings: l'utente continua a vedere
    /// gli altri peer, ma il proprio dispositivo non si annuncia in mDNS.
    func stopAdvertisingOnly() {
        guard isAdvertising || netService != nil else { return }
        AppLogger.info(.discovery, "Stopping advertising (discoverable=false)")
        netService?.stop()
        netService = nil
        isAdvertising = false
        lastTxtData = nil
    }

    /// Riavvia l'advertising Bonjour usando i parametri correnti.
    func startAdvertisingOnly() {
        guard !isAdvertising else { return }
        guard !advertisedName.isEmpty else { return }
        guard !isSuspendedForTransfer else { return }
        AppLogger.info(.discovery, "Resuming advertising (discoverable=true)")
        startAdvertising(name: advertisedName, port: advertisedPort, status: currentStatus)
    }

    /// Sospende advertising + browsing durante un transfer.
    func suspendForTransfer() {
        guard isAdvertising || isBrowsing else { return }
        AppLogger.info(.discovery, "Suspending discovery for transfer")
        cancelReflexWindow()
        netService?.stop()
        netService = nil
        browser?.cancel()
        browser = nil
        isAdvertising = false
        isBrowsing = false
        isSuspendedForTransfer = true
        notifiedPeers.removeAll()
        coreIdToName.removeAll()
        resolveMetadata.removeAll()
        lastTxtData = nil
        for (_, entry) in activeResolvers {
            entry.0.stop()
        }
        activeResolvers.removeAll()
        Task { await resolveQueue.cancelAll() }
    }

    /// Riavvia advertising + browsing dopo la fine del transfer.
    func resume() {
        guard isSuspendedForTransfer else { return }
        guard !advertisedName.isEmpty else { return }
        AppLogger.info(.discovery, "Resuming discovery after transfer")
        isSuspendedForTransfer = false
        startAdvertising(name: advertisedName, port: advertisedPort, status: currentStatus)
        startBrowser()
    }

    // MARK: - Advertising (NetService)

    /// Costruisce il TXT record con lo stato corrente (cert_fp, status, …).
    private func makeTxtRecord(name: String, port: UInt16, status: String) -> Data {
        let certFp: String = {
            guard let ptr = droplink_get_quic_fingerprint() else { return "" }
            let s = String(cString: ptr)
            droplink_free_string(ptr)
            return s
        }()
        let quicPort = "\(port + 1)"
        // Una sola chiave "os" (non "platform"): NWBrowser di iOS non tollera
        // chiavi duplicate nel TXT. Solo `instance_id` (no `iid` duplicato).
        // Chiave `ip` con IPv4 LAN corrente: bypassa la risoluzione hostname
        // `<UUID>.local` su Android NsdManager. Vuota fino a quando
        // `setLocalIp` non viene chiamato dal ContentViewModel.
        var txtDict: [String: Data] = [
            "version":      Data("2.0".utf8),
            "os":           Data("ios".utf8),
            "instance_id":  Data(ownInstanceId.utf8),
            "display_name": Data(name.utf8),
            "status":       Data(status.utf8),
            "cert_fp":      Data(certFp.utf8),
            "quic_port":    Data(quicPort.utf8),
        ]
        if !advertisedIp.isEmpty {
            txtDict["ip"] = Data(advertisedIp.utf8)
        }
        return NetService.data(fromTXTRecord: txtDict)
    }

    private func startAdvertising(name: String, port: UInt16, status: String = "available") {
        netService?.stop()
        netService = nil
        isAdvertising = false
        publishRetryCount = 0
        lastTxtData = nil

        let svc = NetService(
            domain: Self.serviceDomain,
            type: Self.serviceType,
            name: name,
            port: Int32(port)
        )
        svc.delegate = self
        let txt = makeTxtRecord(name: name, port: port, status: status)
        svc.setTXTRecord(txt)
        lastTxtData = txt
        svc.includesPeerToPeer = true
        svc.publish(options: .noAutoRename)
        netService = svc

        let certFpPreview: String = {
            guard let ptr = droplink_get_quic_fingerprint() else { return "" }
            let s = String(cString: ptr)
            droplink_free_string(ptr)
            return String(s.prefix(8))
        }()
        AppLogger.info(.discovery, "Publishing (NetService) as '\(name)' port \(port) status=\(status) cert_fp=\(certFpPreview)... (waiting didPublish)")
    }

    // MARK: - Browser (NWBrowser)

    private func startBrowser() {
        cancelBrowser()

        let params = NWParameters()
        params.includePeerToPeer = true

        browser = NWBrowser(
            for: .bonjourWithTXTRecord(type: Self.serviceType, domain: nil),
            using: params
        )

        browser?.stateUpdateHandler = { [weak self] state in
            DispatchQueue.main.async {
                switch state {
                case .ready:
                    self?.isBrowsing = true
                    self?.isLocalNetworkDenied = false
                    AppLogger.info(.discovery, "Browser ready")
                case .failed(let error):
                    self?.isBrowsing = false
                    AppLogger.error(.discovery, "Browser failed: \(error)")
                    self?.browser?.cancel()
                    // OP-A su prossimo network change ritenta — niente retry timer qui.
                case .cancelled:
                    self?.isBrowsing = false
                case .waiting(let error):
                    if error == .dns(DNSServiceErrorType(kDNSServiceErr_PolicyDenied)) {
                        self?.isLocalNetworkDenied = true
                    }
                default:
                    break
                }
            }
        }

        browser?.browseResultsChangedHandler = { [weak self] _, changes in
            DispatchQueue.main.async {
                self?.applyChanges(changes)
            }
        }

        browser?.start(queue: .global(qos: .utility))
    }

    private func cancelBrowser() {
        browser?.cancel()
        browser = nil
        isBrowsing = false
    }

    // MARK: - Apply NWBrowser changes

    private func applyChanges(_ changes: Set<NWBrowser.Result.Change>) {
        for change in changes {
            switch change {
            case .added(let result):
                addPeer(from: result)
            case .removed(let result):
                // NWBrowser .removed: solo dedup interno. Il PING (core Rust, OP-C)
                // è l'unico decisore di rimozione.
                guard case let .service(name, _, _, _) = result.endpoint else { continue }
                AppLogger.debug(.discovery, "NWBrowser removed: \(name) — ignored (PING decides)")
                notifiedPeers.removeValue(forKey: name)
                resolveMetadata.removeValue(forKey: name)
                if let coreId = coreIdToName.first(where: { $0.value == name })?.key {
                    coreIdToName.removeValue(forKey: coreId)
                }
                if let (svc, _) = activeResolvers.removeValue(forKey: name) {
                    svc.stop()
                }
            case .changed(_, let new, _):
                addPeer(from: new)
            case .identical:
                break
            @unknown default:
                break
            }
        }
    }

    private func addPeer(from result: NWBrowser.Result) {
        guard case let .service(name, _, _, _) = result.endpoint else {
            AppLogger.debug(.discovery, "Ignored non-service endpoint: \(result.endpoint)")
            return
        }

        // Estrai metadati dal TXT record
        var version = "unknown"
        var platform = "unknown"
        var port: UInt16 = 8080
        var instanceId = ""
        var rawStatus = "available"
        var displayName = ""
        var certFp = ""

        if case .bonjour(let txt) = result.metadata {
            version = txt.dictionary["version"] ?? "unknown"
            platform = txt.dictionary["platform"] ?? txt.dictionary["os"] ?? "unknown"
            instanceId = txt.dictionary["iid"] ?? txt.dictionary["instance_id"] ?? ""
            rawStatus = txt.dictionary["status"] ?? "available"
            displayName = txt.dictionary["display_name"] ?? ""
            certFp = txt.dictionary["cert_fp"] ?? ""
            if let portStr = txt.dictionary["port"], let p = UInt16(portStr) {
                port = p
            }
        } else if resolveMetadata[name] != nil {
            // NWBrowser emette spesso .changed con TXT corrotto in burst dopo il
            // primo discovery riuscito. Il peer è già stato notificato al core
            // via notifiedPeers; ignoriamo l'evento per non spammare resolve.
            return
        } else {
            AppLogger.debug(.discovery, "TXT not parseable for \(name) and no cached metadata, skipping")
            return
        }

        let peerName = displayName.isEmpty ? name : displayName

        // Backward compat: vecchi client con "sharing"/"receiving" → "busy"
        let status: String
        switch rawStatus {
        case "busy", "sharing", "receiving": status = "busy"
        case "available":                    status = "available"
        default:                             status = "available"
        }

        // Filtra se stessi tramite instance_id (match primario).
        if instanceId == ownInstanceId {
            return
        }
        // Fallback robusto sul nome (mDNS stale: cache router / peer mdns-sd).
        if !advertisedName.isEmpty
            && (displayName == advertisedName || name.lowercased() == advertisedName.lowercased()) {
            AppLogger.debug(.discovery, "Filtered self by name: \(name) (matches advertisedName=\(advertisedName))")
            return
        }

        // Skip se il peer è già stato notificato al core con questi stessi
        // metadati: evita re-resolve + ri-notify ad ogni refresh / changed.
        let key = NotifiedPeerKey(
            instanceId: instanceId,
            certFp: certFp,
            status: status,
            displayName: peerName
        )
        if notifiedPeers[name] == key {
            return
        }

        let metadata = ResolveMetadata(
            instanceId: instanceId,
            version: version,
            platform: platform,
            displayName: peerName,
            certFp: certFp,
            status: status,
            endpoint: result.endpoint
        )
        _ = port  // catturato dal TXT ma non usato direttamente: il resolve
                  // produce la porta reale via NetService.resolve.
        resolveMetadata[name] = metadata

        AppLogger.info(.discovery, "Peer added: \(name) (\(platform) v\(version)) status=\(status) — enqueuing resolve…")

        // Enqueue resolve via queue serializzata. Trasportiamo solo
        // i parametri scalari (Sendable): NetService non e' Sendable e
        // viene ricostruito in `startResolve` sul MainActor.
        guard case let .service(_, type_, domain, _) = result.endpoint else { return }
        let resolvedDomain = domain.isEmpty ? "local." : domain
        Task { await resolveQueue.enqueue(domain: resolvedDomain, type: type_, peerName: name) }

        // OP-B REANNOUNCE: soft re-publish del proprio TXT su nuovo peer,
        // debounce per-burst 1.5s.
        reannounceForNewPeer(reason: "peer_added:\(name)")
    }

    /// Notifica il PeerManager del core Rust che un peer è stato scoperto.
    /// Il PeerManager farà un ping QUIC per confermare prima di aggiungerlo.
    private func notifyPeerManager(name: String, ip: String, port: UInt16,
                                   displayName: String, platform: String,
                                   version: String, instanceId: String,
                                   certFp: String = "",
                                   status: String = "available") {
        name.withCString { nameCStr in
            ip.withCString { ipCStr in
                displayName.withCString { dnCStr in
                    platform.withCString { osCStr in
                        version.withCString { vCStr in
                            instanceId.withCString { iidCStr in
                                certFp.withCString { cfpCStr in
                                    status.withCString { stCStr in
                                        droplink_on_peer_discovered_with_status(
                                            nameCStr, ipCStr, port,
                                            dnCStr, osCStr, vCStr,
                                            iidCStr, cfpCStr, stCStr
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // MARK: - Endpoint Resolution (chiamato da ResolveQueue)

    /// Avvia resolve costruendo `NetService` sul MainActor. La completion
    /// arriva indipendentemente da successo/fallimento (sempre invocata).
    fileprivate func startResolve(domain: String, type: String, peerName: String, completion: @escaping @Sendable () -> Void) {
        let svc = NetService(domain: domain, type: type, name: peerName)
        let delegate = ServiceResolverDelegate(
            onResolved: { [weak self] ip, port in
                DispatchQueue.main.async {
                    self?.handleResolved(name: peerName, ip: ip, port: port)
                    completion()
                }
            },
            onFailed: { [weak self] errorDict in
                DispatchQueue.main.async {
                    AppLogger.warning(.discovery, "Resolve failed for \(peerName): \(errorDict) — give up; refresh will retry")
                    self?.activeResolvers.removeValue(forKey: peerName)
                    self?.resolveMetadata.removeValue(forKey: peerName)
                    completion()
                }
            }
        )
        activeResolvers[peerName] = (svc, delegate)
        svc.delegate = delegate
        svc.schedule(in: .main, forMode: .common)
        svc.resolve(withTimeout: 5.0)
    }

    /// Cancella un resolve in corso (chiamato da `ResolveQueue.cancelAll`).
    fileprivate func cancelResolve(peerName: String) {
        if let (svc, _) = activeResolvers.removeValue(forKey: peerName) {
            svc.stop()
        }
    }

    private func handleResolved(name: String, ip: String, port: UInt16) {
        activeResolvers.removeValue(forKey: name)

        guard let metadata = resolveMetadata.removeValue(forKey: name) else {
            AppLogger.debug(.discovery, "Resolved \(name) but metadata gone — skipping notify")
            return
        }

        AppLogger.info(.discovery, "Resolved \(name): \(ip):\(port)")

        notifyPeerManager(
            name: name,
            ip: ip,
            port: port,
            displayName: metadata.displayName,
            platform: metadata.platform,
            version: metadata.version,
            instanceId: metadata.instanceId,
            certFp: metadata.certFp,
            status: metadata.status
        )

        notifiedPeers[name] = NotifiedPeerKey(
            instanceId: metadata.instanceId,
            certFp: metadata.certFp,
            status: metadata.status,
            displayName: metadata.displayName
        )
        coreIdToName["\(ip):\(port)"] = name
    }

    // MARK: - OP-B REANNOUNCE (soft via setTXTRecord)

    /// Su nuovo peer, soft re-publish via setTXTRecord.
    /// Debounce per-burst 1.5s: se più peer arrivano in burst, viene emesso
    /// un singolo re-announce dopo l'ultimo.
    private func reannounceForNewPeer(reason: String) {
        guard isAdvertising, netService != nil else {
            AppLogger.debug(.discovery, "reannounce skipped (not advertising) reason=\(reason)")
            return
        }

        let now = Date()
        if let last = lastReannounceAt,
           now.timeIntervalSince(last) < Self.reflexDebounceSeconds {
            pendingReflex = true
            AppLogger.debug(.discovery, "reannounce coalesced into open window reason=\(reason)")
            return
        }

        if reflexWindowTask != nil {
            pendingReflex = true
            return
        }

        pendingReflex = true
        let task = DispatchWorkItem { [weak self] in
            guard let self else { return }
            self.reflexWindowTask = nil
            guard self.isAdvertising, let svc = self.netService else { return }
            guard self.pendingReflex else { return }

            let txt = self.makeTxtRecord(
                name: self.advertisedName,
                port: self.advertisedPort,
                status: self.currentStatus
            )
            if txt == self.lastTxtData {
                AppLogger.debug(.discovery, "reannounce skipped (TXT identical to last)")
                self.pendingReflex = false
                return
            }
            svc.setTXTRecord(txt)
            self.lastTxtData = txt
            self.lastReannounceAt = Date()
            self.pendingReflex = false
            AppLogger.info(.discovery, "reannounce emitted (burst end)")
        }
        reflexWindowTask = task
        DispatchQueue.main.asyncAfter(deadline: .now() + Self.reflexDebounceSeconds, execute: task)
    }

    private func cancelReflexWindow() {
        reflexWindowTask?.cancel()
        reflexWindowTask = nil
        pendingReflex = false
    }

    // MARK: - OP-A trigger on demand

    /// OP-A trigger event-driven. Chiamato su:
    /// - NWPathMonitor cambio path (debounce 2s lato caller)
    /// - didBecomeActive (return-from-background)
    /// - tap utente "scan" (userTriggeredRescan)
    ///
    /// Effetto: cancella browser corrente, ricrea browser, refresh TXT del
    /// proprio annuncio. NON ricrea il NetService (l'announce vive).
    /// Idempotente.
    func refresh() {
        guard !isSuspendedForTransfer else { return }
        AppLogger.info(.discovery, "OP-A refresh")
        cancelBrowser()
        startBrowser()
        if isAdvertising, let svc = netService {
            let txt = makeTxtRecord(
                name: advertisedName,
                port: advertisedPort,
                status: currentStatus
            )
            if txt != lastTxtData {
                svc.setTXTRecord(txt)
                lastTxtData = txt
                AppLogger.debug(.discovery, "refresh: TXT re-emitted")
            }
        }
    }

    /// Tap sulla card "DROPLINK VICINI": forza un refresh.
    /// Invalida la cache `notifiedPeers` perché l'utente vuole esplicitamente
    /// rinfrescare. Triggera anche replay snapshot del core: se ha peer noti
    /// che la UI ha perso, re-emette `PeerAdded` per riallineare.
    func userTriggeredRescan() {
        notifiedPeers.removeAll()
        coreIdToName.removeAll()
        droplink_replay_event_snapshot()
        refresh()
    }

    /// Notifica dal ContentViewModel quando il core Rust ha rimosso un peer
    /// (event bus `peer_removed`): invalida la cache `notifiedPeers` per
    /// quel peer, così se NWBrowser lo riannuncia (perché è ancora vivo
    /// in mDNS ma non ha risposto al ping QUIC) facciamo di nuovo
    /// resolve+notify e lo riportiamo nella lista UI.
    /// `id` è la chiave del core: `"ip:port"`.
    func notifyCoreRemovedPeer(id: String) {
        if let name = coreIdToName.removeValue(forKey: id) {
            notifiedPeers.removeValue(forKey: name)
        } else {
            // Fallback: mappa non popolata (race su resolve in corso).
            notifiedPeers.removeAll()
            coreIdToName.removeAll()
        }
    }
}

// MARK: - NetServiceDelegate

extension DiscoveryManager: NetServiceDelegate {
    nonisolated func netServiceDidPublish(_ sender: NetService) {
        Task { @MainActor [weak self] in
            guard let self else { return }
            AppLogger.info(.discovery, "NetService didPublish: \(sender.name)")
            self.isAdvertising = true
            self.publishRetryCount = 0
        }
    }

    nonisolated func netService(_ sender: NetService, didNotPublish errorDict: [String: NSNumber]) {
        Task { @MainActor [weak self] in
            guard let self else { return }
            AppLogger.warning(.discovery, "NetService didNotPublish: \(errorDict)")
            self.isAdvertising = false
            if self.publishRetryCount < Self.maxPublishRetry {
                self.publishRetryCount += 1
                let delay = 2.0 * Double(self.publishRetryCount)
                let name = self.advertisedName
                let port = self.advertisedPort
                let status = self.currentStatus
                DispatchQueue.main.asyncAfter(deadline: .now() + delay) { [weak self] in
                    guard let self else { return }
                    if !name.isEmpty {
                        self.startAdvertising(name: name, port: port, status: status)
                    }
                }
            } else {
                AppLogger.error(.discovery, "NetService publish failed \(Self.maxPublishRetry) times — give up; OP-A on next network change will retry")
            }
        }
    }

    nonisolated func netServiceDidStop(_ sender: NetService) {
        Task { @MainActor [weak self] in
            AppLogger.info(.discovery, "NetService didStop: \(sender.name)")
            self?.isAdvertising = false
        }
    }
}

// MARK: - ResolveQueue (serializza NetService.resolve)

/// Serializza le NetService.resolve(...) richieste. Una alla volta, con timeout.
/// Risolve la fragilità delle resolve concorrenti (drop on lifecycle, race con
/// suspendForTransfer).
actor ResolveQueue {
    private struct Pending: Sendable {
        let domain: String
        let type: String
        let peerName: String
    }
    private weak var owner: DiscoveryManager?
    private var pending: [Pending] = []
    private var inFlightPeerName: String?

    init(owner: DiscoveryManager) {
        self.owner = owner
    }

    func enqueue(domain: String, type: String, peerName: String) {
        pending.append(Pending(domain: domain, type: type, peerName: peerName))
        Task { await processNext() }
    }

    private func processNext() async {
        guard inFlightPeerName == nil, !pending.isEmpty else { return }
        let next = pending.removeFirst()
        inFlightPeerName = next.peerName

        await withCheckedContinuation { (cont: CheckedContinuation<Void, Never>) in
            Task { @MainActor [weak owner] in
                guard let owner else { cont.resume(); return }
                owner.startResolve(domain: next.domain, type: next.type, peerName: next.peerName) {
                    cont.resume()
                }
            }
        }

        await markFinished()
    }

    private func markFinished() async {
        inFlightPeerName = nil
        await processNext()
    }

    func cancelAll() {
        pending.removeAll()
        if let peerName = inFlightPeerName {
            Task { @MainActor [weak owner] in
                owner?.cancelResolve(peerName: peerName)
            }
            inFlightPeerName = nil
        }
    }
}

// MARK: - NetService Resolver Delegate

/// Delegate one-shot per NetService.resolve() — estrae IPv4 e porta al primo risultato.
final class ServiceResolverDelegate: NSObject, NetServiceDelegate {
    private let onResolved: (String, UInt16) -> Void
    private let onFailed: ([String: NSNumber]) -> Void

    init(onResolved: @escaping (String, UInt16) -> Void,
         onFailed: @escaping ([String: NSNumber]) -> Void) {
        self.onResolved = onResolved
        self.onFailed = onFailed
    }

    func netServiceDidResolveAddress(_ sender: NetService) {
        let port = UInt16(sender.port)

        // Estrai IPv4 dalle socket addresses
        if let addresses = sender.addresses {
            for data in addresses {
                if let ip = ipv4String(from: data) {
                    onResolved(ip, port)
                    sender.remove(from: .main, forMode: .common)
                    sender.stop()
                    return
                }
            }
        }

        // Nessun IPv4 trovato → trattiamo come fallimento.
        sender.remove(from: .main, forMode: .common)
        sender.stop()
        onFailed(["noIPv4": 1 as NSNumber])
    }

    func netService(_ sender: NetService, didNotResolve errorDict: [String: NSNumber]) {
        AppLogger.error(.discovery, "NetService resolve failed for \(sender.name): \(errorDict)")
        sender.remove(from: .main, forMode: .common)
        sender.stop()
        onFailed(errorDict)
    }

    /// Estrae stringa IPv4 da sockaddr_in Data.
    private func ipv4String(from data: Data) -> String? {
        guard data.count >= MemoryLayout<sockaddr_in>.size else { return nil }
        return data.withUnsafeBytes { ptr in
            guard let addr = ptr.baseAddress?.assumingMemoryBound(to: sockaddr.self),
                  addr.pointee.sa_family == AF_INET else { return nil }
            let sin = ptr.baseAddress!.assumingMemoryBound(to: sockaddr_in.self).pointee
            var ipBuf = [CChar](repeating: 0, count: Int(INET_ADDRSTRLEN))
            var inAddr = sin.sin_addr
            inet_ntop(AF_INET, &inAddr, &ipBuf, socklen_t(INET_ADDRSTRLEN))
            return String(cString: ipBuf)
        }
    }
}
