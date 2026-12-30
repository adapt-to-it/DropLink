// ContentViewModel.swift (iOS)
import SwiftUI
import Network
import Combine
import Darwin
import UserNotifications
import UniformTypeIdentifiers

// MARK: - Transfer types

enum TransferDirection {
    case sending
    case receiving
}

enum TransferState {
    case active
    case completed
    case cancelled
    case failed
}

enum TransferNetwork {
    case lan
    case p2p
    case relay
    case unknown

    /// Mapping dal campo `network` degli eventi core ("lan"|"p2p"|"relay"|"unknown").
    init(coreValue: String?) {
        switch coreValue {
        case "lan":   self = .lan
        case "p2p":   self = .p2p
        case "relay": self = .relay
        default:      self = .unknown
        }
    }
}

/// Informazioni unificate su un trasferimento in corso.
struct UnifiedTransferInfo: Identifiable {
    let id: String
    var name: String
    var bytesTransferred: Int64
    var totalBytes: Int64?
    let isUpload: Bool

    // Campi estesi per TransferProgressView
    var state: TransferState = .active
    var direction: TransferDirection { isUpload ? .sending : .receiving }
    var network: TransferNetwork = .unknown
    var speedBps: UInt64 = 0
    var etaSecs: UInt64? = nil
    var elapsedSecs: Double = 0

    // Alias / computed
    var filename: String { name }
    var progress: Double {
        guard let total = totalBytes, total > 0 else { return 0 }
        return Double(bytesTransferred) / Double(total)
    }
    var bytesTransferredU: UInt64 { UInt64(max(0, bytesTransferred)) }
    var totalBytesU: UInt64 { UInt64(max(0, totalBytes ?? 0)) }
    var peerName: String? = nil
    var error: String? = nil
    var reason: String? = nil
}

/// Stato della sessione di trasferimento, dall'evento `transfer_session_state` del core.
struct TransferSession: Decodable, Equatable {
    /// `active` | `finished`.
    let phase: String
    /// `sending` | `receiving`.
    let direction: String
    let peerName: String
    /// `lan` | `p2p` | `relay` | `unknown`.
    let network: String
    /// File in corso (con `finished`, l'ultimo).
    let filename: String
    let filesDone: UInt64
    let filesTotal: UInt64
    let bytes: UInt64
    let totalBytes: UInt64
    /// Somma delle velocità dei trasferimenti attivi; 0 con `finished`.
    let speedBps: UInt64
    /// 0 se ignoto o con `finished`.
    let etaSecs: UInt64
    let elapsedSecs: Double
    let avgSpeedBps: UInt64
    /// Con `finished`: `completed` | `partial` | `cancelled` | `failed`; altrimenti nil.
    let outcome: String?
    /// Con `finished` e outcome diverso da `completed`: motivo del primo file non riuscito.
    let reason: String?
    /// Messaggio d'errore dello stesso file, da mostrare.
    let error: String?
    let completed: UInt64
    let failed: UInt64
    let cancelled: UInt64

    enum CodingKeys: String, CodingKey {
        case phase, direction, network, filename, bytes, outcome, reason, error, completed, failed, cancelled
        case peerName = "peer_name"
        case filesDone = "files_done"
        case filesTotal = "files_total"
        case totalBytes = "total_bytes"
        case speedBps = "speed_bps"
        case etaSecs = "eta_secs"
        case elapsedSecs = "elapsed_secs"
        case avgSpeedBps = "avg_speed_bps"
    }
}

// MARK: - Supporting types for ported views

enum ConnectionType: String, Equatable {
    case wifi, ethernet, cellular, unknown
}

struct ReceivedFileInfo: Identifiable {
    let id = UUID()
    let name: String
    let size: UInt64
    let elapsedSecs: UInt64
    let path: String?
}

/// Richiesta di trasferimento in arrivo da un peer.
struct TransferRequestInfo: Identifiable, Codable {
    var id: String { requestId }
    let requestId: String
    let senderName: String
    let senderIp: String
    let senderPort: UInt16
    let files: [TransferFilePreview]
    let passwordProtected: Bool
    let bundleZipName: String?
    let bundleZipSize: UInt64?

    enum CodingKeys: String, CodingKey {
        case requestId = "request_id"
        case senderName = "sender_name"
        case senderIp = "sender_ip"
        case senderPort = "sender_port"
        case files
        case passwordProtected = "password_protected"
        case bundleZipName = "bundle_zip_name"
        case bundleZipSize = "bundle_zip_size"
    }
}

struct TransferFilePreview: Codable {
    let name: String
    let size: UInt64
    let mime: String
    let fileId: String?

    enum CodingKeys: String, CodingKey {
        case name, size, mime
        case fileId = "file_id"
    }
}

struct ActiveTransferInfo: Identifiable {
    let id: String
    let name: String
    let bytesReceived: UInt64
    let totalBytes: UInt64?
    var progress: Double? {
        guard let total = totalBytes, total > 0 else { return nil }
        return min(Double(bytesReceived) / Double(total), 1.0)
    }
}

/// File remoto fallito: il retry è gestito dal core (remote_receive_retry).
struct FailedRemoteFile: Identifiable {
    let id = UUID()
    let name: String
    let size: UInt64
}

/// Stato dati per RemoteReceiveSection.
/// Esito associato al testo di stato della ricezione remota. Decide il colore
/// in UI senza dipendere dal testo, che cambia con la lingua.
enum RemoteReceiveStatusTone {
    case neutral
    case error
    case success
}

struct RemoteReceiveState {
    let isRemoteDownloading: Bool
    let remoteDownloadTotal: Int
    let remoteDownloadCurrent: Int
    let remoteDownloadCurrentFile: String
    let lastRemoteTransport: String?
    let remotePasswordRequired: Bool
    let remotePasswordError: String?
    let sharePassword: String?
    let remoteReceiveStatus: String
    var remoteReceiveStatusTone: RemoteReceiveStatusTone = .neutral
    let remoteReceivedFiles: [ReceivedFileInfo]
    let remoteFailedFiles: [FailedRemoteFile]
}

/// Stato dati per UnifiedRemoteCard.
struct RemoteShareState {
    let isRemoteConnecting: Bool
    let isRemoteConnected: Bool
    let isReRegistering: Bool
    let remoteIsUploading: Bool
    let remoteWsConnected: Bool
    let remoteShareUrl: String?
    let remoteError: String?
    let remoteDownloadCount: Int
    let remoteLastDownloadAgo: UInt64?
    let shareCodeCopied: Bool
    let shareId: String?
}

/// Schermata corrente dell'app — guida la navigazione in ContentView.
enum AppScreen: Hashable {
    case home
    case shareIntent
    case sharing
    case receiving
    case transferring
    case compressing
    case settings
}

/// Scenario di rete durante la condivisione.
enum ShareNetworkScenario: Hashable {
    case fullConnectivity
    case localOnly
    case apIsolated
    case noNetwork
}

@MainActor
final class ContentViewModel: ObservableObject {

    // MARK: - Dependencies
    let coreManager = CoreManager.shared
    let discoveryManager = DiscoveryManager.shared
    let receiveManager = ReceiveManager()
    let appSettings = AppSettings.shared

    // MARK: - Navigation
    @Published var navigationPath: [AppScreen] = []

    /// Schermata corrente — derivata dal path (ultima voce, o .home se vuoto).
    var currentScreen: AppScreen {
        get { navigationPath.last ?? .home }
        set {
            let newPath: [AppScreen] = newValue == .home ? [] : [newValue]
            guard navigationPath != newPath else { return }
            navigationPath = newPath
            // Quando siamo sulla home accettiamo nuove connessioni dai peer;
            // sulle altre schermate blocchiamo /health → il peer sparisce dalle
            // liste altrui dopo ~30s (3 heartbeat falliti × 10s).
            let accepting: Bool
            switch newValue {
            case .home, .shareIntent, .sharing, .transferring, .compressing: accepting = true
            default: accepting = false
            }
            coreManager.setAcceptingPeers(accepting)
        }
    }

    // MARK: - Share state
    @Published var shareLink: String? = nil
    @Published var selectedFileURL: URL? = nil
    @Published var selectedFile: String? = nil
    /// Toggle "Proteggi con password" — canonico. didSet invia al core
    /// via setPasswordEnabled (enabled → setSharePassword(sharePassword),
    /// disabled → setSharePassword(""), clear state).
    @Published var protectWithPassword: Bool = false {
        didSet {
            guard oldValue != protectWithPassword else { return }
            setPasswordEnabled(protectWithPassword)
        }
    }
    @Published var isCompressing: Bool = false

    // MARK: - Password
    private var isPasswordEnabled: Bool = false
    /// didSet su sharePassword: se password abilitata, propaga al core.
    /// Senza questo, l'edit nell'input DLPasswordCard non raggiunge mai
    /// share_password lato server.
    @Published var sharePassword: String = "" {
        didSet {
            guard oldValue != sharePassword else { return }
            if isPasswordEnabled {
                coreManager.setSharePassword(sharePassword)
            }
        }
    }

    // MARK: - Compression
    @Published var compressionProgress: Double = 0
    @Published var compressionCurrentFile: String = ""
    @Published var compressionProcessed: Int = 0
    @Published var compressionTotal: Int = 0

    // MARK: - Receive state
    @Published var isReceivingMode: Bool = false
    @Published var receiveLink: String? = nil
    @Published var receivedCount: Int = 0
    var activeTransfers: [ActiveTransferInfo] {
        unifiedTransfers
            .filter { $0.state == .active && !$0.isUpload && $0.network == .lan }
            .map { ActiveTransferInfo(id: $0.id, name: $0.name,
                   bytesReceived: UInt64($0.bytesTransferred),
                   totalBytes: $0.totalBytes.map { UInt64($0) }) }
    }

    // MARK: - Transfers
    @Published var unifiedTransfers: [UnifiedTransferInfo] = []
    @Published var transferCompleted: Bool = false
    /// Sessione corrente dal core (`transfer_session_state`); con `phase == "finished"` è il riepilogo.
    @Published var transferSession: TransferSession? = nil
    /// Notifica in-app inline (sostituisce gli alert/popup di sistema per
    /// messaggi non critici). Settata dal VM, mostrata da `InAppNoticeArea`
    /// posizionata in cima al VStack di ogni view.
    @Published var inAppNotice: InAppNotice? = nil

    /// Ultimo stato `locked` ricevuto da share_password_state, per notificare solo la transizione a true.
    private var sharePasswordLocked = false

    // MARK: - Discovery (da DiscoveryManager)
    @Published var discoveredDevices: [DiscoveryManager.DropLinkPeer] = []

    // MARK: - Transfer Request (AirDrop-style)
    @Published var selectedPeer: DiscoveryManager.DropLinkPeer? = nil
    @Published var isWaitingAcceptance: Bool = false {
        didSet {
            if isWaitingAcceptance && !oldValue {
                waitingAcceptStartedAt = Date()
            } else if !isWaitingAcceptance {
                waitingAcceptStartedAt = nil
            }
        }
    }
    /// Istante in cui è iniziata l'attesa di accettazione (per timer UI).
    @Published var waitingAcceptStartedAt: Date? = nil
    @Published var pendingTransferRequests: [TransferRequestInfo] = []
    @Published var currentTransferRequest: TransferRequestInfo? = nil

    /// Stadio del flusso "send transfer request" — la sheet UI legge questo
    /// invece del solo `isWaitingAcceptance` per distinguere tra
    /// registrazione file e attesa di accept/reject dal peer.
    enum SendRequestStage: Equatable {
        case idle
        case preparing(index: Int, total: Int)
        case awaitingAcceptance
    }
    private var sendRequestStage: SendRequestStage = .idle

    /// Request ID attualmente in volo, usato per matchare gli event push
    /// `transfer_started` / `transfer_rejected` / `transfer_failed`.
    fileprivate var pendingRequestId: String? = nil

    /// Nome del peer LAN verso cui stiamo inviando, usato come fallback
    /// quando il core emette `transfer_started` con `peer_name` vuoto.
    fileprivate var pendingTargetPeerName: String? = nil

    private var peerFileURLs: [URL] = []
    private var pendingPeerSendAfterCompression: ((URL, UInt64) -> Void)? = nil
    private var peerTempZipURL: URL? = nil

    // MARK: - Remote P2P
    @Published var isRemoteConnected: Bool = false
    @Published var shareCode: String? = nil
    @Published var shareUrl: String? = nil   // link da mostrare e copiare, così come lo dà il core
    @Published var remoteError: String? = nil
    @Published var shareCodeCopied: Bool = false

    // MARK: - Remote Receive
    /// Testo del campo, così com'è: codice o link li legge il core.
    @Published var remoteReceiveInput: String = ""
    @Published var isRemoteDownloading: Bool = false
    @Published var remoteDownloadTotal: Int = 0
    @Published var remoteDownloadCurrent: Int = 0
    @Published var remoteDownloadCurrentFile: String = ""
    @Published var lastRemoteTransport: String? = nil
    @Published var remotePasswordRequired: Bool = false
    @Published var remotePasswordError: String? = nil
    /// Ogni assegnazione riporta il tono a `.neutral`: chi vuole un esito
    /// imposta `remoteReceiveStatusTone` subito dopo il testo.
    @Published var remoteReceiveStatus: String = "" {
        didSet { remoteReceiveStatusTone = .neutral }
    }
    @Published var remoteReceiveStatusTone: RemoteReceiveStatusTone = .neutral
    @Published var remoteReceivedFiles: [ReceivedFileInfo] = []
    @Published var remoteFailedFiles: [FailedRemoteFile] = []
    private var remotePasswordShareId: String? = nil
    /// Sorgente del download remoto corrente, per l'handoff in background: relay, codice, file e password.
    private var lastRemoteRelay: String? = nil
    private var lastRemoteShareId: String? = nil
    private var lastRemoteFiles: [(id: String, name: String, size: Int64)] = []
    private var lastRemotePassword: String? = nil
    private var remoteDownloadTransferId: String? = nil

    // MARK: - Network
    @Published var isNetworkAvailable: Bool = true
    @Published var isInternetAvailable: Bool = true
    /// C-01: ultimo IP locale propagato al core. Serve a rilevare un cambio rete
    /// (DHCP renew, switch Wi-Fi→hotspot) per forzare il re-advertise mDNS.
    private var lastKnownIp: String? = nil
    /// Health del browse mDNS, debounced di `browseHealthDebounceSeconds` per
    /// assorbire transienti di lifecycle (lock/unlock device, cambio rete,
    /// app→background→foreground): a quei momenti `isBrowsing` cade per <1s
    /// prima che `discoveryManager.refresh()` ricrei l'NWBrowser. Senza debounce
    /// SwiftUI vedeva il flip e mostrava una notifica "Rete locale non
    /// accessibile" fittizia. Il banner reale resta utile solo se il browser
    /// è morto in modo persistente.
    @Published private(set) var isBrowseHealthFailed: Bool = false
    private static let browseHealthDebounceSeconds: TimeInterval = 5

    // MARK: - Network info (IOS-10)
    /// Tipo di connessione reale da NWPathMonitor (aggiornato in
    /// setupNetworkMonitor). SSID/nome rete NON sono esposti: su iOS
    /// richiederebbero l'entitlement Access Wi-Fi Information + permesso
    /// location (NEHotspotNetwork) — la UI fa fallback su ONLINE/OFFLINE.
    @Published private(set) var networkConnectionType: ConnectionType = .wifi

    /// Verdetto AP isolation, pilotato SOLO da `ap_isolation_changed` (canale
    /// unico, confidence-gated: true solo per high/medium — un verdetto low
    /// non mostra il banner). Il core fa replay dell'ultimo verdetto a ogni
    /// register_callback, quindi il boot è coperto. @Published: senza
    /// objectWillChange ShareActiveView non rivaluterebbe shareNetworkScenario.
    @Published private(set) var isAPisolated: Bool = false
    /// `suggest_remote` dal core (isolated && confidence != low && internet ok):
    /// pilota la CTA «Usa condivisione remota» sul banner della share screen.
    @Published private(set) var apSuggestRemote: Bool = false

    // MARK: - Share scenario (derivato dallo stato rete)
    var shareNetworkScenario: ShareNetworkScenario {
        if !isNetworkAvailable { return .noNetwork }
        if isAPisolated {
            return isInternetAvailable ? .apIsolated : .noNetwork
        }
        return isInternetAvailable ? .fullConnectivity : .localOnly
    }

    // MARK: - Received files
    @Published var receivedFiles: [ReceivedFileInfo] = []

    // MARK: - Remote share/receive state (computed snapshots for views)
    var remoteShareState: RemoteShareState {
        RemoteShareState(
            isRemoteConnecting: !isRemoteConnected && shareCode == nil,
            isRemoteConnected: isRemoteConnected,
            isReRegistering: false,
            remoteIsUploading: remoteIsUploading,
            remoteWsConnected: remoteWsConnected,
            remoteShareUrl: shareUrl,
            remoteError: remoteError,
            remoteDownloadCount: remoteDownloadCount,
            remoteLastDownloadAgo: remoteLastDownloadAgo,
            shareCodeCopied: shareCodeCopied,
            shareId: shareCode
        )
    }

    var remoteReceiveState: RemoteReceiveState {
        RemoteReceiveState(
            isRemoteDownloading: isRemoteDownloading,
            remoteDownloadTotal: remoteDownloadTotal,
            remoteDownloadCurrent: remoteDownloadCurrent,
            remoteDownloadCurrentFile: remoteDownloadCurrentFile,
            lastRemoteTransport: lastRemoteTransport,
            remotePasswordRequired: remotePasswordRequired,
            remotePasswordError: remotePasswordError,
            sharePassword: nil,
            remoteReceiveStatus: remoteReceiveStatus,
            remoteReceiveStatusTone: remoteReceiveStatusTone,
            remoteReceivedFiles: remoteReceivedFiles,
            remoteFailedFiles: remoteFailedFiles
        )
    }

    // MARK: - Remote P2P metrics (aggiornati da pollRemote)
    @Published var remoteDownloadCount: Int = 0
    @Published var remoteLastDownloadAgo: UInt64? = nil
    @Published var remoteIsUploading: Bool = false
    @Published var remoteWsConnected: Bool = false

    // Re-registrazione relay con backoff esponenziale (come macOS)

    // Remote reconnect (WS control channel lifecycle) — popolato da `remote_share_state`.
    @Published var remoteConnectionState: CoreManager.RemoteConnectionUIState = .active
    /// Timestamp dell'ultimo link rigenerato (`remote_share_state` active con renewed) — le view usano
    /// `.onChange` su questo valore per triggerare il toast "Link rigenerato".
    @Published var lastShareIdChangeAt: Date? = nil

    /// Innesca un reconnect manuale del canale WS. No-op lato core se lo
    /// stato corrente non e `Lost`.
    func triggerRemoteReconnect() {
        _ = coreManager.remoteReconnect()
    }

    // MARK: - UI State
    @Published var showFilePicker: Bool = false
    @Published var showPhotoPicker: Bool = false
    @Published var showCameraPicker: Bool = false
    @Published var showSourcePicker: Bool = false

    private var hasActiveRemoteDownload: Bool {
        unifiedTransfers.contains { !$0.isUpload && $0.state == .active && $0.network != .lan }
    }

    // MARK: - Timers
    private var remotePollTimer: Timer?

    private var networkMonitor = NWPathMonitor()
    /// Firma "status|connectionType|interfaceName" dell'ultimo NWPath
    /// processato. Usata per filtrare i callback di NWPathMonitor e
    /// triggerare il refresh di discovery solo su cambi reali.
    private var lastNetworkSignature: String = ""
    /// Debounce 2s del trigger OP-A da NWPathMonitor: i path change spesso
    /// arrivano in raffica (status flap → interface re-bind), un singolo
    /// refresh dopo l'ultimo evento è sufficiente.
    private var pathDebounceTask: DispatchWorkItem?
    private var cancellables = Set<AnyCancellable>()
    private var notificationTokens: [NSObjectProtocol] = []

    // MARK: - Init

    init() {
        setupNetworkMonitor()
        setupBrowseHealthDebounce()

        // I peer ora arrivano via event bus (peer_added/peer_removed) dal PeerManager.
        // NWBrowser peers locali non sono più usati per la UI.

        // Setting "Password obbligatoria": forza protectWithPassword on
        // appena l'utente lo attiva, e all'init se già attivo.
        coreManager.setRequirePassword(appSettings.requirePassword)
        if appSettings.requirePassword {
            protectWithPassword = true
        }
        appSettings.$requirePassword
            .dropFirst()
            .receive(on: DispatchQueue.main)
            .sink { [weak self] required in
                guard let self else { return }
                self.coreManager.setRequirePassword(required)
                if required && !self.protectWithPassword {
                    self.protectWithPassword = true
                }
            }
            .store(in: &cancellables)

        // Toggle "Rilevabile": pubblica/de-pubblica advertising Bonjour.
        // dropFirst per evitare di applicare il valore iniziale prima
        // che `start(deviceName:port:)` sia stato chiamato.
        appSettings.$discoverable
            .dropFirst()
            .receive(on: DispatchQueue.main)
            .sink { [weak self] enabled in
                guard let self else { return }
                if enabled {
                    self.discoveryManager.startAdvertisingOnly()
                } else {
                    self.discoveryManager.stopAdvertisingOnly()
                }
            }
            .store(in: &cancellables)

        notificationTokens = [
            NotificationCenter.default.addObserver(
                forName: .dropLinkCheckPendingShares, object: nil, queue: .main
            ) { [weak self] _ in Task { @MainActor [weak self] in self?.checkPendingShares() } },

            NotificationCenter.default.addObserver(
                forName: UIApplication.willResignActiveNotification, object: nil, queue: .main
            ) { [weak self] _ in Task { @MainActor [weak self] in self?.handleWillResignActive() } },

            NotificationCenter.default.addObserver(
                forName: UIApplication.didBecomeActiveNotification, object: nil, queue: .main
            ) { [weak self] _ in Task { @MainActor [weak self] in self?.handleDidBecomeActive() } },

            // Event Bus: ricevi eventi push dal core Rust (zero polling)
            NotificationCenter.default.addObserver(
                forName: .dropLinkEvent, object: nil, queue: .main
            ) { [weak self] notification in
                guard let json = notification.userInfo?["json"] as? String else { return }
                Task { @MainActor [weak self] in self?.handleCoreEvent(json) }
            },

            // Deep link: droplink://receive/... dalla web UI
            NotificationCenter.default.addObserver(
                forName: .dropLinkDeepLinkReceive, object: nil, queue: .main
            ) { [weak self] notification in
                guard let link = notification.userInfo?["link"] as? String else { return }
                Task { @MainActor [weak self] in self?.handleDeepLinkReceive(link: link) }
            },

            // Accept dal bottone della notifica di sistema (AppDelegate)
            NotificationCenter.default.addObserver(
                forName: .dropLinkAcceptTransferRequest, object: nil, queue: .main
            ) { [weak self] notification in
                guard let requestId = notification.userInfo?["request_id"] as? String else { return }
                Task { @MainActor [weak self] in self?.acceptTransferFromNotification(requestId) }
            },
        ]

        // Configura callback BackgroundURLSessionManager
        setupBackgroundDownloadCallbacks()

        // Replay: il core re-emette PeerAdded per ogni peer noto, evitando
        // race tra splash (discovery attiva) e ContentView (UI non ancora collegata).
        coreManager.replayEventSnapshot()
        ClipboardManager.shared.start()
    }

    // MARK: - Lifecycle

    func onAppear() {
        // Discovery è ora avviata da SplashViewModel durante l'inizializzazione coordinata.
        // Non serve più avviarla qui — i peer saranno già visibili quando ContentView appare.

        // Cold-start fallback: la Share Extension può aver postato file in
        // PendingShares prima che ContentView fosse montata (es. cold launch
        // via URL scheme durante splash). Il listener dropLinkCheckPendingShares
        // del init è registrato solo ora, quindi facciamo un check esplicito.
        checkPendingShares()
    }

    func onDisappear() {
        stopDiscovery()
    }

    // MARK: - File Handling

    // MARK: - Password Management

    func setPasswordEnabled(_ enabled: Bool) {
        isPasswordEnabled = enabled
        if enabled && !sharePassword.isEmpty {
            coreManager.setSharePassword(sharePassword)
        } else if !enabled {
            coreManager.setSharePassword("")
            sharePassword = ""
        }
    }

    func updateSharePassword(_ password: String) {
        sharePassword = password
        if isPasswordEnabled {
            coreManager.setSharePassword(password)
        }
    }

    func notifyInsufficientSpace() {
        inAppNotice = .warn(
            String(localized: "Spazio libero insufficiente per preparare i file. Libera spazio e riprova."),
            title: String(localized: "Spazio esaurito")
        )
    }

    func handlePickedFiles(_ urls: [URL]) {
        guard !urls.isEmpty else { return }

        HapticManager.impact(.medium)

        // AirDrop-style: se c'è un peer selezionato, invia transfer request
        if let peer = selectedPeer {
            if urls.count == 1 {
                // File singolo: registra direttamente e invia
                peerFileURLs = urls
                let url = urls[0]
                let name = url.lastPathComponent
                let size = (try? FileManager.default.attributesOfItem(atPath: url.path)[.size] as? UInt64) ?? 0
                let mime = UTType(filenameExtension: url.pathExtension)?.preferredMIMEType ?? "application/octet-stream"
                sendTransferRequest(to: peer, files: [(name: name, size: size, mime: mime)])
            } else {
                // File multipli: comprime prima in ZIP, poi invia il singolo ZIP
                isCompressing = true
                currentScreen = .compressing
                coreManager.disableIdleTimer()
                BackgroundTaskManager.shared.begin("compression")

                let archiveName = "DropLink_\(Int(Date().timeIntervalSince1970))"
                let filePaths = urls.map(\.path)

                // L'archivio è virtuale: la dimensione arriva dal core, il
                // file a `zipURL` contiene solo intestazioni e dati compressi.
                pendingPeerSendAfterCompression = { [weak self] zipURL, size in
                    guard let self else { return }
                    self.peerTempZipURL = zipURL
                    self.peerFileURLs = [zipURL]
                    let name = zipURL.lastPathComponent
                    self.sendTransferRequest(to: peer, files: [(name: name, size: size, mime: "application/zip")])
                }

                coreManager.shareFiles(filePaths: filePaths, archiveName: archiveName) { _ in }
            }
            return
        }

        if urls.count == 1 {
            shareFile(url: urls[0])
        } else {
            shareFiles(urls: urls)
        }
    }

    private func shareFile(url: URL) {
        selectedFileURL = url
        selectedFile = url.lastPathComponent
        coreManager.disableIdleTimer()
        BackgroundTaskManager.shared.begin("sharing")

        coreManager.shareFile(filePath: url.path) { [weak self] json in
            guard let self else { return }
            if let result = self.parseShareResult(json) {
                self.shareLink = Self.baseURL(from: result.url)
                self.currentScreen = .sharing
                self.syncDiscoveryStatus()
                self.startRemoteSharingIfNeeded()
            } else {
                BackgroundTaskManager.shared.end("sharing")
            }
        }
    }

    private func shareFiles(urls: [URL]) {
        isCompressing = true
        currentScreen = .compressing
        coreManager.disableIdleTimer()
        BackgroundTaskManager.shared.begin("compression")

        let archiveName = "DropLink-\(Date().formatted(.dateTime.month().day().hour().minute()))"
        let filePaths = urls.map(\.path)
        coreManager.shareFiles(filePaths: filePaths, archiveName: archiveName) { [weak self] json in
            guard let self else { return }
            // shareFiles ritorna {"status":"compressing"} immediatamente —
            // progresso e completamento arrivano via event bus
            // (compression_progress / compression_completed / compression_failed).
            if !json.contains("compressing") {
                // Errore immediato
                self.isCompressing = false
                self.currentScreen = .home
                BackgroundTaskManager.shared.end("compression")
            }
        }
    }

    func stopSharing() {
        ScopedAccess.releaseAll()
        stopRemotePollTimer()
        isRemoteConnected = false
        shareCode = nil; shareUrl = nil
        // Ripristina la web UI normale (rimuovi modalità ZIP-only)
        coreManager.setZipOnlyWeb(false)
        coreManager.stopRemote { }
        coreManager.stopAllSharing { [weak self] in
            guard let self else { return }
            self.shareLink = nil
            self.selectedFileURL = nil
            self.selectedFile = nil
            self.syncDiscoveryStatus()
            self.coreManager.enableIdleTimer()
            // Nota: NON cancelliamo PendingShares qui. La ShareExtension pulisce
            // la cartella all'inizio di ogni nuova share (idempotente), quindi
            // una sessione interrotta che lascia file su disco viene ripulita
            // automaticamente dal prossimo share-out. Pulire qui creerebbe race
            // condition con la ShareExtension che ha già copiato i nuovi file.
            // Pulizia esplicita resta in dismissShareIntent (back senza invio).
            BackgroundTaskManager.shared.end("sharing")
        }
    }

    // MARK: - Transfer actions

    func cancelActiveTransfers() {
        // Cancella TUTTI i trasferimenti attivi via FFI. NON facciamo dismiss
        // qui: aspettiamo l'evento `transfer_failed` emesso dal core con
        // `reason` = "cancelled_by_*". Il branch in handleCoreEvent setterà lo
        // stato a `.cancelled` e mostrerà la TransferCompletedView.
        let activeIds = unifiedTransfers.filter { $0.state == .active }.map { $0.id }
        AppLogger.info(.transfer, "[Cancel] UI click Annulla: cancelActiveTransfers() active_ids=\(activeIds)")

        // Edge case: user ha premuto Annulla durante isWaitingAcceptance
        // (request inviata, accept non ancora arrivato). Non c'è un transfer
        // attivo da cancellare, ma la UI resta bloccata sullo sheet. Resolve
        // immediato + ritorno a home.
        if isWaitingAcceptance && activeIds.isEmpty {
            AppLogger.info(.transfer, "[Cancel] cancel durante awaitingAcceptance — resolve + dismiss")
            coreManager.peerSendCancel()
            resolvePendingSendRequest(cleanupTempZip: true)
            dismissTransferProgress()
            return
        }

        AppLogger.info(.transfer, "[Cancel] UI → FFI droplink_cancel_all_transfers()")
        coreManager.cancelAllTransfers()
        // Cancella anche eventuale download URLSession in corso dopo handoff
        // da iroh a background (altrimenti nsurlsessiond continua a scaricare
        // anche se il flag cancelled del core è stato settato).
        BackgroundURLSessionManager.shared.cancelDownload()

        let hadRemoteDownload = isRemoteDownloading
        isRemoteDownloading = false
        BackgroundTaskManager.shared.end("remote-download")
        if hadRemoteDownload {
            // Per il remote download non c'è un evento del core: dismiss diretto.
            dismissTransferProgress()
        }
    }

    func dismissTransferProgress() {
        remoteDownloadTransferId = nil
        resetAppState()
    }

    /// Utente chiude lo sheet "In attesa di conferma". Annulla la request lato
    /// core, pulisce lo stato send pending e torna a home.
    func cancelAwaitingAcceptance() {
        AppLogger.info(.transfer, "[Cancel] user dismiss waiting-acceptance sheet — cleanup")
        coreManager.peerSendCancel()
        resolvePendingSendRequest(cleanupTempZip: true)
        dismissTransferProgress()
    }

    func handleCancellationPress() {
        if isCompressing || currentScreen == .compressing {
            isCompressing = false
            if isWaitingAcceptance { cancelAwaitingAcceptance() } else { currentScreen = .home }
        } else {
            cancelActiveTransfers()
        }
    }

    // MARK: - Receiving

    func toggleReceiving() {
        if isReceivingMode {
            stopReceiving()
        } else {
            enableReceiving()
        }
    }

    func enableReceiving() {
        receiveManager.enableReceiving { [weak self] ok in
            guard let self else { return }
            if ok {
                self.isReceivingMode = true
                self.currentScreen = .receiving
                self.syncDiscoveryStatus()
                BackgroundTaskManager.shared.begin("receiving")
                // Ottieni IP reale dalla rete e aggiorna il core
                self.updateLocalIpAndBuildLinks()
            }
        }
    }

    private func updateLocalIpAndBuildLinks() {
        let port = appSettings.serverPort
        coreManager.getNetworkInfo { [weak self] infoJson in
            guard let self else { return }
            if let data = infoJson.data(using: .utf8),
               let dict = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
               let ip = dict["local_ip"] as? String, !ip.isEmpty, ip != "127.0.0.1" {
                // Aggiorna il core con l'IP reale
                self.coreManager.setLocalIp(ip)
                if self.isReceivingMode {
                    self.receiveLink = "http://\(ip):\(port)"
                }
                if self.shareLink != nil {
                    self.refreshShareLink()
                }
            }
        }
    }

    private func refreshShareLink() {
        coreManager.listShared { [weak self] json in
            guard let self else { return }
            if let data = json.data(using: .utf8),
               let files = try? JSONSerialization.jsonObject(with: data) as? [[String: Any]],
               let first = files.first,
               let url = first["url"] as? String {
                self.shareLink = Self.baseURL(from: url)
            }
        }
    }

    func stopReceiving() {
        BackgroundTaskManager.shared.end("receiving")
        receiveManager.disableReceiving { [weak self] in
            guard let self else { return }
            self.isReceivingMode = false
            self.receiveLink = nil
            self.syncDiscoveryStatus()
            self.coreManager.enableIdleTimer()
        }
    }

    // MARK: - App state

    func resetAppState() {
        stopRemotePollTimer()
        BackgroundTaskManager.shared.endAll()
        coreManager.clearTransfers()
        stopSharing()
        if isReceivingMode {
            stopReceiving()
        } else {
            // Difensivo: garantisce che la pagina web non resti in modalità upload al prossimo share.
            coreManager.disableReceiving { }
        }
        shareLink = nil
        selectedFileURL = nil
        selectedFile = nil
        isCompressing = false
        transferCompleted = false
        unifiedTransfers = []
        transferSession = nil
        isRemoteConnected = false
        shareCode = nil; shareUrl = nil
        remoteError = nil

        // Remote receive state — deve essere pulito per evitare self-loop dove
        // un download residuo (es. aperto da browser via schema link e poi
        // abbandonato) lascia isRemoteDownloading=true. Al successivo share,
        // handleWillResignActive troverebbe un transfer "receiving" stale e
        // avvierebbe un handoff URLSession verso lo shareId della vecchia
        // sessione (lastRemoteShareId, azzerato qui sotto).
        isRemoteDownloading = false
        remoteDownloadTransferId = nil
        remoteDownloadTotal = 0
        remoteDownloadCurrent = 0
        remoteDownloadCurrentFile = ""
        remoteReceiveInput = ""
        remoteReceivedFiles = []
        remoteFailedFiles = []
        // Pulisci anche `receivedFiles` (LAN/HTTP): si accumulava
        // attraverso transfer multipli, e dopo "Fatto" (o back) la
        // TransferCompletedView del prossimo receive avrebbe mostrato
        // anche i file delle sessioni precedenti.
        receivedFiles = []
        remoteReceiveStatus = ""
        remotePasswordRequired = false
        remotePasswordError = nil
        remotePasswordShareId = nil
        lastRemoteShareId = nil
        lastRemoteFiles = []
        lastRemotePassword = nil
        lastRemoteTransport = nil
        BackgroundURLSessionManager.shared.cancelDownload()

        currentScreen = .home
        // Safety-net: chiudi LiveActivity orfane
        LiveActivityManager.shared.cancel()
    }

    // MARK: - Remote P2P

    func startRemoteSharingIfNeeded() {
        guard !isRemoteConnected else { return }
        coreManager.remoteShareStart()
    }

    private func startRemotePollTimer() {
        guard remotePollTimer == nil else { return }
        let t = Timer(timeInterval: 1.5, repeats: true) { [weak self] _ in
            Task { @MainActor [weak self] in self?.pollRemote() }
        }
        RunLoop.main.add(t, forMode: .default)
        remotePollTimer = t
    }

    private func stopRemotePollTimer() {
        remotePollTimer?.invalidate()
        remotePollTimer = nil
        BackgroundTaskManager.shared.end("remote")
    }

    private func pollRemote() {
        guard isRemoteConnected || shareCode != nil else { return }
        coreManager.getRemoteStatus { [weak self] json in
            guard let self else { return }
            guard let data = json.data(using: .utf8),
                  let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { return }

            if let wsConnected = obj["ws_connected"] as? Bool {
                self.remoteWsConnected = wsConnected
            }
            if let count = obj["download_count"] as? Int {
                self.remoteDownloadCount = count
            }
            self.remoteLastDownloadAgo = obj["last_download_secs_ago"] as? UInt64
            if let serving = obj["is_serving_blob"] as? Bool {
                self.remoteIsUploading = serving
            }
        }
    }

    func startRemoteSharingWithRetry() {
        isRemoteConnected = false
        shareCode = nil; shareUrl = nil
        remoteError = nil
        startRemoteSharingIfNeeded()
    }

    func startButtonAnimation() {
        // no-op su iOS (macOS aveva animazione nel remote button)
    }

    // MARK: - Background / Foreground handoff

    private func handleWillResignActive() {
        // BUG-12: metti in pausa il loop di heartbeat PeerManager subito.
        // Gli heartbeat eseguiti con QUIC sospeso fallirebbero e il core
        // rimuoverebbe peer perfettamente validi; al ritorno li riscopriamo
        // via mDNS ma con un gap UX evitabile.
        coreManager.pauseHeartbeat()

        // Se c'è un download remoto attivo via iroh, fai handoff a URLSession background.
        // La connessione QUIC morirebbe comunque alla sospensione del processo.
        guard let remoteTransfer = unifiedTransfers.first(where: { !$0.isUpload && $0.state == .active && $0.network != .lan }),
              let relay = lastRemoteRelay, let shareId = lastRemoteShareId,
              let savePath = buildSavePath(for: remoteTransfer.name) else { return }
        let filename = remoteTransfer.name
        // Il trasferimento del core non porta l'id del file e il suo nome può cambiare («foto (1).jpg»):
        // decide la dimensione, il nome serve solo fra file uguali. Senza un id certo niente handoff.
        let sameSize = lastRemoteFiles.filter { $0.size == remoteTransfer.totalBytes }
        guard let file = sameSize.count == 1 ? sameSize[0] : sameSize.first(where: { $0.name == filename }) else { return }

        AppLogger.info(.bgTask, "App in background — handoff download iroh → URLSession: \(filename) (id \(file.id))")

        // Cancella il download iroh (verrà interrotto comunque alla sospensione)
        coreManager.cancelTransfer(id: remoteTransfer.id)

        // Avvia URLSession background download via relay HTTP
        BackgroundURLSessionManager.shared.startDownload(
            relay: relay,
            shareId: shareId,
            fileId: file.id,
            filename: filename,
            destination: savePath,
            password: lastRemotePassword
        )
    }

    private func handleDidBecomeActive() {
        // BUG-12: riprendi il loop di heartbeat ora che il socket QUIC è di
        // nuovo utilizzabile. Idempotente: safe se chiamato due volte.
        coreManager.resumeHeartbeat()

        // OP-A trigger: la rete e/o lo scheduler iOS possono aver tagliato
        // i nostri annunci/query mentre eravamo in background.
        coreManager.replayEventSnapshot()
        discoveryManager.refresh()
        ClipboardManager.shared.pull()

        // Controlla se c'è un download background in corso o appena completato.
        // I callback di completamento arrivano tramite setupBackgroundDownloadCallbacks().
        if BackgroundURLSessionManager.shared.isDownloading {
            AppLogger.info(.bgTask, "App tornata in foreground, download background in corso")
        }
        // Riconciliazione one-shot: recupera stato dal core Rust per eventi persi in background
        Task {
            await reconcileAfterBackground()
        }
    }

    @MainActor
    private func reconcileAfterBackground() async {
        // Recupera stato trasferimenti
        let json = await withCheckedContinuation { cont in
            coreManager.getTransfers { cont.resume(returning: $0) }
        }
        if let data = json.data(using: .utf8),
           let arr = try? JSONSerialization.jsonObject(with: data) as? [[String: Any]] {
            let transfers: [UnifiedTransferInfo] = arr.compactMap { dict -> UnifiedTransferInfo? in
                guard let id = dict["id"] as? String,
                      let name = (dict["filename"] as? String) ?? (dict["name"] as? String) else { return nil }
                let bytesTransferred = (dict["bytes_transferred"] as? Int64)
                    ?? Int64(dict["bytes_transferred"] as? Int ?? 0)
                let totalBytes: Int64? = (dict["total_bytes"] as? Int64)
                    ?? dict["total_bytes"].flatMap { $0 as? Int }.map { Int64($0) }
                let dirStr = dict["direction"] as? String ?? "upload"
                let isUpload = dirStr == "upload" || dirStr == "sending"
                let network = TransferNetwork(coreValue: dict["network"] as? String)
                var info = UnifiedTransferInfo(
                    id: id, name: name,
                    bytesTransferred: bytesTransferred,
                    totalBytes: totalBytes,
                    isUpload: isUpload
                )
                info.network = network
                info.peerName = dict["peer_name"] as? String
                let stateStr = dict["state"] as? String ?? "active"
                switch stateStr {
                case "completed": info.state = .completed
                case "cancelled": info.state = .cancelled
                case "failed":    info.state = .failed
                default:          info.state = .active
                }
                return info
            }

            if isRemoteDownloading, let remoteId = remoteDownloadTransferId,
               let synthetic = unifiedTransfers.first(where: { $0.id == remoteId }) {
                unifiedTransfers = transfers + [synthetic]
            } else {
                unifiedTransfers = transfers
            }

            // Sincronizza BackgroundTaskManager e LiveActivity
            let hasActive = unifiedTransfers.contains { $0.state == .active }
            if hasActive {
                BackgroundTaskManager.shared.begin("transfer")
            } else {
                BackgroundTaskManager.shared.end("transfer")
                LiveActivityManager.shared.cancel()
            }
        }

        // Riconcilia receivedCount se in modalità ricezione
        if isReceivingMode {
            let rxJson = await withCheckedContinuation { cont in
                coreManager.getReceivingStatus { cont.resume(returning: $0) }
            }
            if let data = rxJson.data(using: .utf8),
               let dict = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
               let count = dict["received_count"] as? Int {
                receivedCount = count
            }
        }
    }

    private func setupBackgroundDownloadCallbacks() {
        BackgroundURLSessionManager.shared.onDownloadCompleted = { [weak self] fileURL, shareId in
            guard let self else { return }
            AppLogger.info(.bgTask, "Download background completato: \(fileURL.lastPathComponent)")
            // Mostra completamento nella UI
            let info = UnifiedTransferInfo(
                id: "bg-\(shareId)",
                name: fileURL.lastPathComponent,
                bytesTransferred: (try? fileURL.resourceValues(forKeys: [.fileSizeKey]).fileSize).flatMap { Int64($0) } ?? 0,
                totalBytes: nil,
                isUpload: false
            )
            var completed = info
            completed.state = .completed
            completed.network = .p2p
            self.transferCompleted = true
            if self.currentScreen != .transferring {
                self.currentScreen = .transferring
            }
            LiveActivityManager.shared.end(transfer: completed)
            BackgroundTaskManager.shared.end("transfer")
        }

        BackgroundURLSessionManager.shared.onDownloadFailed = { _, error in
            AppLogger.error(.bgTask, "Download background fallito: \(error?.localizedDescription ?? "unknown")")
            BackgroundTaskManager.shared.end("transfer")
        }

        BackgroundURLSessionManager.shared.onProgressUpdate = { [weak self] _, _ in
            // Il progresso del background download è gestito dalla Live Activity
            // tramite gli eventi push del core Rust quando l'app è in foreground.
            _ = self
        }
    }

    private func buildSavePath(for filename: String) -> URL? {
        guard let base = FileManager.default.urls(for: .downloadsDirectory, in: .userDomainMask).first
                      ?? FileManager.default.urls(for: .documentDirectory, in: .userDomainMask).first
        else { return nil }
        return base.appendingPathComponent(filename)
    }

    // MARK: - Remote Receive

    func startRemoteDownload() {
        isRemoteDownloading = true
        remoteReceiveStatus = String(localized: "Risoluzione codice...")
        remoteReceivedFiles = []
        remoteFailedFiles = []
        lastRemotePassword = nil
        BackgroundTaskManager.shared.begin("remote-download")
        let savePath = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask).first?.path ?? NSTemporaryDirectory()
        coreManager.remoteReceiveStart(input: remoteReceiveInput, savePath: savePath)
    }

    /// Mappa l'evento `remote_receive_state` del core sugli @Published di ricezione.
    private func handleRemoteReceiveState(_ eventData: [String: Any]) {
        let phase = eventData["phase"] as? String ?? "off"
        let errorCode = eventData["error"] as? String
        switch phase {
        case "resolving":
            isRemoteDownloading = true
            remoteReceiveStatus = String(localized: "Risoluzione codice...")

        case "password":
            // Sheet password sulla schermata Ricevi: il task "remote-download" resta aperto.
            isRemoteDownloading = false
            remotePasswordShareId = eventData["share_id"] as? String
            remotePasswordRequired = true
            remotePasswordError = errorCode == "wrong_password" ? remoteReceiveErrorText(errorCode) : nil
            remoteReceiveStatus = String(localized: "Password richiesta")

        case "downloading":
            let files = eventData["files"] as? [[String: Any]] ?? []
            let shareId = eventData["share_id"] as? String
            if let shareId {
                lastRemoteRelay = eventData["relay"] as? String
                lastRemoteShareId = shareId
                lastRemoteFiles = files.compactMap { file in
                    guard let id = file["id"] as? String else { return nil }
                    return (id, file["name"] as? String ?? "", (file["size"] as? NSNumber)?.int64Value ?? 0)
                }
            }
            remotePasswordRequired = false
            remotePasswordShareId = nil
            remotePasswordError = nil
            isRemoteDownloading = true
            remoteDownloadTotal = eventData["total"] as? Int ?? files.count
            remoteDownloadCurrent = (eventData["received"] as? [Any] ?? []).count + (eventData["failed"] as? [Any] ?? []).count
            remoteReceiveStatus = String(localized: "Download in corso...")
            currentScreen = .transferring

        case "done":
            let received = (eventData["received"] as? [[String: Any]] ?? []).map { info in
                ReceivedFileInfo(
                    name: info["name"] as? String ?? "",
                    size: (info["size"] as? UInt64) ?? UInt64(info["size"] as? Int ?? 0),
                    elapsedSecs: 0,
                    path: info["path"] as? String
                )
            }
            let failed = (eventData["failed"] as? [[String: Any]] ?? []).map { info in
                FailedRemoteFile(
                    name: (info["name"] as? String) ?? (info["filename"] as? String) ?? "",
                    size: (info["size"] as? UInt64) ?? UInt64(info["size"] as? Int ?? 0)
                )
            }
            remoteReceivedFiles = received
            remoteFailedFiles = failed
            remoteDownloadCurrent = remoteDownloadTotal
            remoteDownloadCurrentFile = ""
            isRemoteDownloading = false
            BackgroundTaskManager.shared.end("remote-download")

            transferCompleted = true
            remoteReceiveStatus = failed.isEmpty
                ? String(localized: "\(received.count) file scaricati")
                : String(format: String(localized: "%lld scaricati, %lld falliti"), received.count, failed.count)
            remoteReceiveStatusTone = .success
            coreManager.getLastRemoteTransport { [weak self] json in
                guard let self else { return }
                if let data = json.data(using: .utf8),
                   let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                   let transport = obj["transport"] as? String {
                    self.lastRemoteTransport = transport
                }
            }

        case "error":
            remoteReceiveStatus = remoteReceiveErrorText(errorCode)
            remoteReceiveStatusTone = .error
            isRemoteDownloading = false
            remotePasswordRequired = false
            remotePasswordShareId = nil
            BackgroundTaskManager.shared.end("remote-download")

        default:
            // off: reset dello stato di ricezione.
            isRemoteDownloading = false
            remotePasswordRequired = false
            remotePasswordShareId = nil
            remotePasswordError = nil
            BackgroundTaskManager.shared.end("remote-download")
        }
    }

    /// Testo utente per i codici di errore del core (remote_receive_state).
    private func remoteReceiveErrorText(_ code: String?) -> String {
        errorText(code)
    }

    func handlePasswordVerify(password: String) {
        guard remotePasswordShareId != nil else { return }
        remotePasswordError = nil
        lastRemotePassword = password
        coreManager.remoteReceivePassword(password: password)
    }

    func cancelPasswordPrompt() {
        remotePasswordRequired = false
        remotePasswordShareId = nil
        remotePasswordError = nil
        remoteReceiveStatus = ""
        isRemoteDownloading = false
        coreManager.remoteReceiveCancel()
        BackgroundTaskManager.shared.end("remote-download")
    }

    func retryFailedRemoteFiles() {
        guard !remoteFailedFiles.isEmpty else { return }
        remoteFailedFiles = []
        isRemoteDownloading = true
        remoteDownloadCurrent = 0
        BackgroundTaskManager.shared.begin("remote-download")
        coreManager.remoteReceiveRetry()
    }

    // MARK: - Discovery

    func startDiscovery() {
        discoveryManager.start(deviceName: appSettings.displayName, port: UInt16(appSettings.serverPort))
        if !appSettings.discoverable {
            discoveryManager.stopAdvertisingOnly()
        }
    }

    /// Aggiorna lo status mDNS: "busy" se trasferimenti attivi, altrimenti "available".
    func syncDiscoveryStatus() {
        let isBusy = !unifiedTransfers.filter({ $0.state == .active }).isEmpty
        discoveryManager.updateStatus(isBusy ? "busy" : "available")
    }

    func stopDiscovery() {
        discoveryManager.stop()
    }

    // MARK: - Transfer Request (AirDrop-style)


    func sendTransferRequest(to peer: DiscoveryManager.DropLinkPeer, files: [(name: String, size: UInt64, mime: String)]) {
        guard peer.isResolved else {
            AppLogger.warning(.transfer, "sendTransferRequest: peer not resolved — skipping")
            return
        }

        let existingIds = unifiedTransfers.map { "\($0.id)(\($0.state))" }.joined(separator: ", ")
        AppLogger.info(.transfer, "sendTransferRequest: peer=\(peer.displayName) (\(peer.ip):\(peer.port)) files=\(files.map(\.name)) existing=[\(existingIds)] transferCompleted=\(transferCompleted) isWaitingAcceptance=\(isWaitingAcceptance)")

        isWaitingAcceptance = true
        selectedPeer = peer
        sendRequestStage = .preparing(index: 0, total: files.count)
        let urls = peerFileURLs
        let senderName = appSettings.displayName

        // Costruisci i preview (URL + dict) da consegnare al CoreManager.
        var previews: [CoreManager.TransferSendPreview] = []
        for (i, file) in files.enumerated() {
            let dict: [String: Any] = ["name": file.name, "size": file.size, "mime": file.mime]
            let url = i < urls.count ? urls[i] : URL(fileURLWithPath: "")
            previews.append(CoreManager.TransferSendPreview(url: url, dict: dict))
        }

        coreManager.prepareAndSendTransferRequest(
            previews: previews,
            peerIp: peer.ip,
            peerPort: peer.port,
            senderName: senderName,
            peerName: peer.displayName,
            onStage: { [weak self] index, total in
                self?.sendRequestStage = .preparing(index: index, total: total)
            },
            completion: { [weak self] result in
                guard let self else { return }
                switch result {
                case .success:
                    AppLogger.info(.transfer, "sendTransferRequest: peer_send_start inviato — esito da peer_send_state")
                    self.pendingTargetPeerName = peer.displayName
                case .failure(let err):
                    AppLogger.warning(.transfer, "sendTransferRequest failed: \(err.localizedDescription)")
                    self.isWaitingAcceptance = false
                    self.selectedPeer = nil
                    self.sendRequestStage = .idle
                    self.pendingRequestId = nil
                }
            }
        )
    }

    /// Resetta lo stato "send request" dopo aver ricevuto un event bus
    /// `transfer_request_accepted` / `_rejected` / `_expired` /
    /// `transfer_failed` per il `pendingRequestId` corrente.
    /// `cleanupTempZip = true` rimuove la ZIP temporanea creata per il peer
    /// (flusso reject/expired) — su accept la ZIP la rimuoviamo invece su
    /// `transfer_completed` perché il pull potrebbe ancora leggerla.
    private func resolvePendingSendRequest(cleanupTempZip: Bool) {
        isWaitingAcceptance = false
        selectedPeer = nil
        peerFileURLs = []
        sendRequestStage = .idle
        pendingRequestId = nil
        // `pendingTargetPeerName` resta disponibile fino a transfer_started
        // (che arriva dopo accept su flow pull_capable). Pulito su reject.
        if cleanupTempZip {
            pendingTargetPeerName = nil
            if let zipURL = peerTempZipURL {
                try? FileManager.default.removeItem(at: zipURL)
                peerTempZipURL = nil
            }
        }
    }

    /// Accetta una richiesta di trasferimento in arrivo.
    /// Ottimistico: la request viene rimossa subito dalla lista UI.
    /// Se il core la rifiuta (scaduta o già decisa) non torna in lista.
    func acceptTransfer(_ requestId: String) {
        guard pendingTransferRequests.contains(where: { $0.requestId == requestId }) else {
            AppLogger.warning(.transfer, "acceptTransfer: request \(requestId) not in pending list")
            return
        }

        pendingTransferRequests.removeAll { $0.requestId == requestId }
        currentTransferRequest = nil

        // Il core scarica i file con file_id nella cartella di ricezione.
        coreManager.acceptTransfer(
            requestId: requestId,
            saveDir: ReceiveManager.documentsURL.path
        ) { accepted in
            if !accepted {
                AppLogger.warning(.transfer, "acceptTransfer: request \(requestId) scaduta o già decisa, download non avviato")
            }
        }

        // Rimuovi la notifica sistema se presente
        UNUserNotificationCenter.current().removeDeliveredNotifications(withIdentifiers: ["transfer-request-\(requestId)"])
    }

    /// Accept arrivato dal bottone della notifica di sistema: passa dal
    /// path standard `acceptTransfer(_:)` (pull download + pulizia
    /// sheet/pending list). Fallback FFI push-legacy solo se il VM non ha
    /// la request (cold start da notifica).
    private func acceptTransferFromNotification(_ requestId: String) {
        if pendingTransferRequests.contains(where: { $0.requestId == requestId }) {
            acceptTransfer(requestId)
        } else {
            coreManager.acceptTransfer(
                requestId: requestId,
                saveDir: ReceiveManager.documentsURL.path
            ) { _ in }
        }
    }

    /// Rifiuta una richiesta di trasferimento in arrivo.
    func rejectTransfer(_ requestId: String) {
        pendingTransferRequests.removeAll { $0.requestId == requestId }
        currentTransferRequest = nil
        coreManager.rejectTransfer(requestId: requestId)
        UNUserNotificationCenter.current().removeDeliveredNotifications(withIdentifiers: ["transfer-request-\(requestId)"])
    }

    /// Invia notifica sistema per transfer request con bottoni Accept/Reject.
    private func sendTransferRequestNotification(requestId: String, senderName: String, fileNames: [String]) {
        let content = UNMutableNotificationContent()
        content.title = String(localized: "\(senderName) vuole inviarti dei file")
        content.body = fileNames.joined(separator: ", ")
        content.categoryIdentifier = "TRANSFER_REQUEST"
        content.userInfo = ["request_id": requestId]
        content.sound = .default

        let request = UNNotificationRequest(
            identifier: "transfer-request-\(requestId)",
            content: content,
            trigger: nil // immediate
        )
        UNUserNotificationCenter.current().add(request)
    }

    // MARK: - Pending Shares (Share Extension)

    /// Aggiorna il repository e, se ci sono file pendenti, naviga a ShareIntent.
    /// Se è già attiva una sessione (sharing/transferring/compressing), la
    /// resetta: la nuova share sostituisce quella in corso. Equivalente Android:
    /// ACTION_SEND su app in foreground interrompe l'invio precedente.
    private func checkPendingShares() {
        // Se la ShareExtension non ha segnalato un trigger fresco, qualunque
        // file in PendingShares è spazzatura (sessione abortita, crash, ecc.).
        // La puliamo e usciamo: l'utente non deve vedere una ShareIntent fantasma.
        if !PendingShareRepository.shared.triggeredByExtension {
            if let dir = PendingShareRepository.shared.pendingDir,
               let items = try? FileManager.default.contentsOfDirectory(at: dir, includingPropertiesForKeys: nil),
               !items.isEmpty {
                AppLogger.info(.app, "PendingShares contiene \(items.count) file zombie (no trigger) — pulizia")
                PendingShareRepository.shared.clear()
            }
            return
        }

        PendingShareRepository.shared.refresh()
        let newURLs = PendingShareRepository.shared.pendingURLs
        guard !newURLs.isEmpty else {
            PendingShareRepository.shared.clearExtensionTrigger()
            return
        }

        let needsReset = shareLink != nil
            || isAnySharingScreen(currentScreen)
            || currentScreen == .transferring
            || currentScreen == .compressing

        if needsReset {
            AppLogger.info(.app, "Nuova share durante sessione attiva (\(currentScreen)) — resetto stato")
            // resetAppState → stopSharing drena `shared_files` nel core (i
            // file fisici registrati come share singolo da PendingShares/
            // diventano fantasma per il core, ma a quel punto la nuova
            // ShareExtension li ha già sostituiti) e ripristina lo stato UI.
            // I file fisici in PendingShares/ (i nuovi) sopravvivono perché
            // stopSharing non pulisce più la cartella.
            resetAppState()
            // Ri-scopri i nuovi URL nel repository (refresh dopo reset).
            PendingShareRepository.shared.refresh()
            guard !PendingShareRepository.shared.pendingURLs.isEmpty else {
                AppLogger.warning(.app, "checkPendingShares: nessun file nuovo dopo reset")
                return
            }
        }

        // Da home o shareIntent: naviga (o resta) su ShareIntent.
        if currentScreen != .shareIntent {
            currentScreen = .shareIntent
        }
        // Trigger consumato: reset così il prossimo didBecomeActive non ritrigger
        // a meno che la ShareExtension non lo rimarchi.
        PendingShareRepository.shared.clearExtensionTrigger()
    }

    private func isAnySharingScreen(_ screen: AppScreen) -> Bool {
        if case .sharing = screen { return true }
        return false
    }

    /// Avvia il flow share regolare con i file pendenti (card "Condividi direttamente").
    /// Equivalente Android: tap su card → ShareScreen con file già selezionati.
    func startShareFromPending() {
        let urls = PendingShareRepository.shared.consume()
        guard !urls.isEmpty else {
            currentScreen = .home
            return
        }
        // Reset selectedPeer per evitare il path AirDrop-style: vogliamo aprire ShareActive.
        selectedPeer = nil
        handlePickedFiles(urls)
    }

    /// Invio diretto al peer dei file pendenti (tap su peer in ShareIntentView).
    /// Equivalente Android: lista peer in ShareIntentScreen.
    func sendPendingTo(peer: DiscoveryManager.DropLinkPeer) {
        let urls = PendingShareRepository.shared.consume()
        guard !urls.isEmpty else {
            currentScreen = .home
            return
        }
        selectedPeer = peer
        handlePickedFiles(urls)
    }

    /// Abbandona la ShareIntent: scarta gli URI pendenti e torna a home.
    /// Equivalente Android: BackHandler + back da ShareIntentScreen.
    func dismissShareIntent() {
        PendingShareRepository.shared.clear()
        currentScreen = .home
    }

    /// Forza una scoperta peer all'apertura di ShareIntent. NWBrowser dopo il
    /// primo round di scoperta non riemette eventi `.added` finché qualcosa
    /// non cambia nel TXT — se l'utente entra in ShareIntent prima che un
    /// peer sia online, resterà fantasma. Un cancelBrowser+startBrowser
    /// rigenera tutti gli eventi `.added` immediatamente + ricarica lo
    /// snapshot dal core (peer già confermati).
    func rescanPeersForShareIntent() {
        AppLogger.info(.discovery, "Rescan peer per ShareIntent")
        coreManager.replayEventSnapshot()
        discoveryManager.refresh()
    }

    private func cleanPendingShares() {
        PendingShareRepository.shared.clear()
    }

    // MARK: - Deep Link Receive

    private func handleDeepLinkReceive(link: String) {
        AppLogger.info(.app, "Receive da deep link")

        // Reset stato se necessario
        if shareLink != nil || currentScreen != .home {
            resetAppState()
        }

        // Il link si vede nel campo: il download parte da Scarica
        remoteReceiveInput = link

        // Abilita ricezione e vai alla schermata receive
        enableReceiving()
    }

    // MARK: - Event Bus Handler (push dal core Rust)

    // La Live Activity la chiude transfer_session_state finished, con l'esito della sessione.
    private func finalizeTransferIfAllDone(_ info: UnifiedTransferInfo) {
        if unifiedTransfers.allSatisfy({ $0.state != .active }) {
            BackgroundTaskManager.shared.end("transfer")
            coreManager.resumeLanDownloads()
        }
    }

    private func handleCoreEvent(_ json: String) {
        guard let data = json.data(using: .utf8),
              let dict = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let eventType = dict["type"] as? String else { return }
        // Eventi unit (senza campi) non hanno chiave `data` — serde emette
        // solo `{"type": "..."}`. Fallback a dict vuoto per permettere ai
        // case remote_share_state (fase senza campi) di processare.
        let eventData = (dict["data"] as? [String: Any]) ?? [:]

        switch eventType {

        // ── Appunti condivisi ───────────────────────────
        case "clipboard_received", "clipboard_sent", "clipboard_pair_state":
            if let notice = ClipboardManager.shared.handle(type: eventType, data: eventData) {
                inAppNotice = notice
            }

        // ── Transfer Request (incoming) ─────────────────
        case "transfer_request":
            guard let requestId = eventData["request_id"] as? String,
                  let senderName = eventData["sender_name"] as? String,
                  let filesArr = eventData["files"] as? [[String: Any]] else { return }
            let senderIp = eventData["sender_ip"] as? String ?? ""
            let senderPort = (eventData["sender_port"] as? UInt16) ?? UInt16(eventData["sender_port"] as? Int ?? 0)
            let bundleZipName = eventData["bundle_zip_name"] as? String
            let bundleZipSize = eventData["bundle_zip_size"].flatMap { v -> UInt64? in
                if let u = v as? UInt64 { return u }
                if let i = v as? Int { return UInt64(i) }
                return nil
            }
            let files = filesArr.map { f in
                TransferFilePreview(
                    name: f["name"] as? String ?? "",
                    size: (f["size"] as? UInt64) ?? UInt64(f["size"] as? Int ?? 0),
                    mime: f["mime"] as? String ?? "",
                    fileId: f["file_id"] as? String
                )
            }
            let request = TransferRequestInfo(
                requestId: requestId, senderName: senderName,
                senderIp: senderIp, senderPort: senderPort, files: files, passwordProtected: false,
                bundleZipName: bundleZipName, bundleZipSize: bundleZipSize
            )
            if !pendingTransferRequests.contains(where: { $0.requestId == requestId }) {
                pendingTransferRequests.append(request)
            }
            if appSettings.autoAccept {
                // Settings: accetta automaticamente. Niente sheet, niente notifica.
                AppLogger.info(.transfer, "auto-accept: requestId=\(requestId) sender=\(senderName)")
                acceptTransfer(requestId)
            } else {
                // Mostra sheet in-app
                currentTransferRequest = request
                // Invia notifica sistema con Accept/Reject
                sendTransferRequestNotification(requestId: requestId, senderName: senderName, fileNames: files.map(\.name))
            }

        // ── Transfer Lifecycle ──────────────────────────
        case "transfer_request_expired":
            // Richiesta in arrivo scaduta: tolta dalla lista e sheet chiuso se mostrata.
            if let rid = eventData["request_id"] as? String {
                pendingTransferRequests.removeAll { $0.requestId == rid }
                if currentTransferRequest?.requestId == rid {
                    currentTransferRequest = nil
                }
            }

        case "peer_send_state":
            // Esito dell'invio peer-to-peer: stato di attesa e fasi finali dal core.
            let phase = eventData["phase"] as? String ?? ""
            let rid = eventData["request_id"] as? String
            AppLogger.info(.transfer, "peer_send_state: phase=\(phase) request=\(rid ?? "-")")
            switch phase {
            case "sending":
                sendRequestStage = .awaitingAcceptance
            case "waiting":
                sendRequestStage = .awaitingAcceptance
                pendingRequestId = rid
            case "accepted":
                resolvePendingSendRequest(cleanupTempZip: false)
            case "rejected":
                resolvePendingSendRequest(cleanupTempZip: true)
                inAppNotice = .warn(String(localized: "Rifiutato"))
            case "expired":
                resolvePendingSendRequest(cleanupTempZip: true)
                inAppNotice = .warn(String(localized: "Nessuna risposta"))
            case "failed":
                resolvePendingSendRequest(cleanupTempZip: true)
                let code = eventData["error"] as? String
                inAppNotice = .warn(code == "not_connected" ? errorText(code) : String(localized: "Invio non riuscito"))
            case "off":
                resolvePendingSendRequest(cleanupTempZip: true)
            default:
                break
            }

        case "transfer_started":
            guard let id = eventData["id"] as? String,
                  let filename = eventData["filename"] as? String else { return }
            let totalBytes = (eventData["total_bytes"] as? Int64) ?? Int64(eventData["total_bytes"] as? Int ?? 0)
            let direction = eventData["direction"] as? String ?? "receiving"
            let isUpload = direction == "sending" || direction == "upload"
            let netStr = eventData["network"] as? String ?? "lan"
            var peerName = eventData["peer_name"] as? String
            if (peerName == nil || peerName?.isEmpty == true) && isUpload {
                peerName = pendingTargetPeerName
            }
            if isUpload { pendingTargetPeerName = nil }

            let existingIds = unifiedTransfers.map { "\($0.id)(\($0.state))" }.joined(separator: ", ")
            AppLogger.info(.transfer, "transfer_started: id=\(id) file=\(filename) size=\(totalBytes) direction=\(direction) network=\(netStr) peer=\(peerName ?? "nil") existing=[\(existingIds)] transferCompleted=\(transferCompleted) screen=\(currentScreen)")

            var info = UnifiedTransferInfo(
                id: id, name: filename,
                bytesTransferred: 0, totalBytes: totalBytes, isUpload: isUpload
            )
            info.state = .active
            info.network = TransferNetwork(coreValue: netStr)
            info.peerName = peerName

            // Un nuovo download dello stesso link apre un nuovo riepilogo e non si
            // somma al precedente. I file diversi di una condivisione remota
            // arrivano uno dopo l'altro e restano nello stesso riepilogo.
            if isUpload && !unifiedTransfers.contains(where: { $0.state == .active })
                && unifiedTransfers.contains(where: { $0.isUpload && $0.name == filename }) {
                unifiedTransfers.removeAll { $0.isUpload && $0.state != .active }
            }

            // Aggiungi o aggiorna
            if let idx = unifiedTransfers.firstIndex(where: { $0.id == id }) {
                unifiedTransfers[idx] = info
            } else {
                unifiedTransfers.append(info)
            }
            transferCompleted = false
            if currentScreen != .transferring {
                currentScreen = .transferring
            }
            BackgroundTaskManager.shared.begin("transfer")
            if info.isUpload && info.network != .lan {
                coreManager.pauseLanDownloads()
            }

        case "transfer_session_state":
            guard let sessionData = try? JSONSerialization.data(withJSONObject: eventData),
                  let session = try? JSONDecoder().decode(TransferSession.self, from: sessionData) else { return }
            transferSession = session
            LiveActivityManager.shared.update(session: session)

        case "transfer_progress":
            guard let id = eventData["id"] as? String else { return }
            let bytes = (eventData["bytes_transferred"] as? Int64) ?? Int64(eventData["bytes_transferred"] as? Int ?? 0)
            let total = (eventData["total_bytes"] as? Int64) ?? Int64(eventData["total_bytes"] as? Int ?? 0)
            let speed = (eventData["speed_bps"] as? UInt64) ?? UInt64(eventData["speed_bps"] as? Int ?? 0)
            let eta = (eventData["eta_secs"] as? UInt64) ?? UInt64(eventData["eta_secs"] as? Int ?? 0)
            let elapsed = eventData["elapsed_secs"] as? Double ?? 0

            // transfer_progress per file, 1 Hz dal core. Log ogni ~2s (ogni 10 eventi)
            if Int(elapsed * 5) % 10 == 0 {
                let speedMBps = Double(speed) / (1024.0 * 1024.0)
                AppLogger.debug(.perfDiag, "transfer_progress: id=\(id) bytes=\(bytes)/\(total) speed=\(String(format: "%.1f", speedMBps))MBps elapsed=\(String(format: "%.1f", elapsed))s eta=\(eta)s")
            }

            if let idx = unifiedTransfers.firstIndex(where: { $0.id == id }) {
                // FFI-07: filename/peer_name/network arrivano direttamente
                // dall'evento (stringa vuota se ignoti, es. peer_name sui
                // transfer remoti) — fallback allo stato esistente se vuoti.
                var updated = unifiedTransfers[idx]
                if let filename = eventData["filename"] as? String, !filename.isEmpty {
                    updated.name = filename
                }
                if let peer = eventData["peer_name"] as? String, !peer.isEmpty {
                    updated.peerName = peer
                }
                if let netStr = eventData["network"] as? String, !netStr.isEmpty {
                    // il transport remoto può cambiare durante il transfer (p2p ↔ relay)
                    updated.network = TransferNetwork(coreValue: netStr)
                }
                updated.bytesTransferred = bytes
                updated.totalBytes = total
                updated.state = .active
                updated.speedBps = speed
                updated.etaSecs = eta > 0 ? eta : nil
                updated.elapsedSecs = elapsed
                unifiedTransfers[idx] = updated
            }

        case "transfer_completed":
            guard let id = eventData["id"] as? String else { return }
            AppLogger.info(.transfer, "transfer_completed: id=\(id) eventData=\(eventData)")
            if let idx = unifiedTransfers.firstIndex(where: { $0.id == id }) {
                var completed = unifiedTransfers[idx]
                // FFI-07: filename/peer_name dall'evento, fallback allo stato se vuoti.
                if let filename = eventData["filename"] as? String, !filename.isEmpty {
                    completed.name = filename
                }
                if let peer = eventData["peer_name"] as? String, !peer.isEmpty {
                    completed.peerName = peer
                }
                completed.bytesTransferred = (eventData["bytes_transferred"] as? Int64) ?? completed.bytesTransferred
                completed.totalBytes = completed.totalBytes ?? completed.bytesTransferred
                completed.state = .completed
                let elapsedC = completed.elapsedSecs
                let totalB = completed.totalBytes ?? 0
                let avgMBps = elapsedC > 0 ? Double(totalB) / elapsedC / (1024.0 * 1024.0) : 0.0
                AppLogger.info(.transfer, "transfer_completed: id=\(id) file=\(completed.name) bytes=\(totalB) elapsed=\(String(format: "%.2f", elapsedC))s avg_MBps=\(String(format: "%.1f", avgMBps)) network=\(completed.network) isUpload=\(completed.isUpload)")
                let wasUpload = completed.isUpload
                unifiedTransfers[idx] = completed
                // Peer-send ZIP temporanea: cleanup quando il sending peer transfer completa.
                if wasUpload, let zipURL = peerTempZipURL {
                    try? FileManager.default.removeItem(at: zipURL)
                    peerTempZipURL = nil
                }
                transferCompleted = true
                finalizeTransferIfAllDone(completed)
            }

        case "transfer_failed":
            guard let id = eventData["id"] as? String else { return }
            let error = eventData["error"] as? String ?? "Unknown error"
            let existingIds = unifiedTransfers.map { "\($0.id)(\($0.state))" }.joined(separator: ", ")
            AppLogger.warning(.transfer, "transfer_failed: id=\(id) error='\(error)' existing=[\(existingIds)] transferCompleted=\(transferCompleted) screen=\(currentScreen)")
            let reason = eventData["reason"] as? String ?? "error"
            let isCancelled = reason.hasPrefix("cancelled")
            if let idx = unifiedTransfers.firstIndex(where: { $0.id == id }) {
                var failed = unifiedTransfers[idx]
                // FFI-07: filename/peer_name dall'evento, fallback allo stato se vuoti.
                if let filename = eventData["filename"] as? String, !filename.isEmpty {
                    failed.name = filename
                }
                if let peer = eventData["peer_name"] as? String, !peer.isEmpty {
                    failed.peerName = peer
                }
                failed.state = isCancelled ? .cancelled : .failed
                failed.error = error
                failed.reason = reason
                unifiedTransfers[idx] = failed
                transferCompleted = true
                finalizeTransferIfAllDone(failed)
            } else {
                AppLogger.error(.transfer, "transfer_failed: id=\(id) NOT FOUND in unifiedTransfers — event lost! error='\(error)'")
            }

        // ── Peer Lifecycle ──────────────────────────────
        case "peer_added":
            guard let id = eventData["id"] as? String else { return }
            ClipboardManager.shared.refresh()
            let displayName = (eventData["display_name"] as? String) ?? (eventData["name"] as? String) ?? ""
            let ip = eventData["ip"] as? String ?? ""
            let port = (eventData["port"] as? Int).map { UInt16($0) } ?? 8080
            let platform = eventData["os"] as? String ?? "unknown"
            let version = eventData["version"] as? String ?? ""
            let status = eventData["status"] as? String ?? "available"

            let peer = DiscoveryManager.DropLinkPeer(
                name: id,
                displayName: displayName,
                endpoint: NWEndpoint.hostPort(host: NWEndpoint.Host(ip), port: NWEndpoint.Port(rawValue: port)!),
                version: version,
                platform: platform,
                port: port,
                status: status,
                ip: ip,
                certFp: ""
            )
            discoveredDevices.removeAll { $0.name == id || ($0.ip == ip && $0.port == port) }
            discoveredDevices.append(peer)

        case "peer_removed":
            guard let id = eventData["id"] as? String else { return }
            ClipboardManager.shared.refresh()
            discoveredDevices.removeAll { $0.name == id }
            // Invalida la cache locale di DiscoveryManager: senza questo,
            // se NWBrowser lo vede ancora annunciato non lo ri-notificheremmo
            // al core (skip per `notifiedPeers` cache).
            discoveryManager.notifyCoreRemovedPeer(id: id)
            // Niente refresh qui: il PING (OP-C, core Rust) ha già deciso che
            // il peer è offline. Se ricomparirà, NWBrowser emette .added e
            // il flow standard re-notifica il core. Un kick aggiuntivo
            // genererebbe traffico mDNS inutile.

        case "peer_updated":
            guard let id = eventData["id"] as? String else { return }
            ClipboardManager.shared.refresh()
            if let idx = discoveredDevices.firstIndex(where: { $0.name == id }) {
                let old = discoveredDevices[idx]
                let newStatus = eventData["status"] as? String ?? old.status
                let newName = (eventData["display_name"] as? String) ?? old.displayName
                let updated = DiscoveryManager.DropLinkPeer(
                    name: id, displayName: newName, endpoint: old.endpoint,
                    version: old.version, platform: old.platform, port: old.port,
                    status: newStatus, ip: old.ip, certFp: old.certFp
                )
                discoveredDevices[idx] = updated
            }

        // ── Compression ─────────────────────────────────
        case "compression_progress":
            compressionProgress = eventData["progress"] as? Double ?? 0
            compressionCurrentFile = eventData["current_file"] as? String ?? ""
            compressionProcessed = (eventData["processed"] as? Int) ?? 0
            compressionTotal = (eventData["total"] as? Int) ?? 0

        case "compression_completed":
            isCompressing = false
            BackgroundTaskManager.shared.end("compression")
            if let callback = pendingPeerSendAfterCompression {
                pendingPeerSendAfterCompression = nil
                if let zipPath = eventData["file_path"] as? String, !zipPath.isEmpty {
                    let size = (eventData["size"] as? NSNumber)?.uint64Value ?? 0
                    callback(URL(fileURLWithPath: zipPath), size)
                } else {
                    isWaitingAcceptance = false
                    selectedPeer = nil
                    peerFileURLs = []
                }
                return
            }
            // Browser-share (ex poll IOS-05): l'evento è l'unico canale di
            // completamento — pubblica il link e naviga a .sharing.
            HapticManager.notify(.success)
            BackgroundTaskManager.shared.begin("sharing")
            if let url = eventData["url"] as? String, !url.isEmpty {
                shareLink = Self.baseURL(from: url)
                selectedFile = "Archivio (\(compressionTotal) file)"
                // Se un transfer è già partito durante la compression (es.
                // remote-send che spinge i byte in parallelo) siamo già su
                // .transferring: non tornare indietro a .sharing.
                if currentScreen != .transferring {
                    currentScreen = .sharing
                }
                startRemoteSharingIfNeeded()
            }

        case "compression_failed":
            // Copre sia Error sia Cancelled (il core emette error="cancelled").
            isCompressing = false
            BackgroundTaskManager.shared.end("compression")
            if pendingPeerSendAfterCompression != nil {
                pendingPeerSendAfterCompression = nil
                isWaitingAcceptance = false
                selectedPeer = nil
                peerFileURLs = []
            }
            if currentScreen == .compressing { currentScreen = .home }

        // ── File Received ───────────────────────────────
        // Emesso dal core (record_received_file) per ricezioni LAN peer + upload browser HTTP.
        // Popola receivedFiles con il path salvato, così TransferCompletedView può mostrare
        // i bottoni "Apri" / "Condividi" anche fuori dal flusso remote iroh.
        case "file_received":
            receivedCount += 1
            guard let name = eventData["filename"] as? String,
                  let path = eventData["path"] as? String else { return }
            let size = (eventData["size"] as? UInt64) ?? UInt64(eventData["size"] as? Int ?? 0)
            let info = ReceivedFileInfo(name: name, size: size, elapsedSecs: 0, path: path)
            if !receivedFiles.contains(where: { $0.path == path }) {
                receivedFiles.append(info)
            }

        // ── Service Lifecycle (shutdown services during transfer) ─────
        case "service_suspend_requested":
            // Core ha sospeso i servizi collaterali durante un transfer.
            // Inoltra a DiscoveryManager per spegnere NetService + NWBrowser.
            // Wrap in Task @MainActor perché DiscoveryManager è @MainActor
            // e il callback eventi arriva da thread arbitrario.
            Task { @MainActor in
                DiscoveryManager.shared.suspendForTransfer()
            }

        case "service_resume_requested":
            // Core ha completato il transfer: riaccendi Bonjour.
            Task { @MainActor in
                DiscoveryManager.shared.resume()
            }

        // ── Network Snapshot Changed (live push) ────────
        // Emesso dal core ogni volta che IP/SSID/AP-isolation cambia.
        // Qui solo il reset UI quando il cambio rete invalida lo share/receive:
        // il verdetto AP isolation arriva dal canale dedicato `ap_isolation_changed`
        // (un canale solo per il banner, niente flicker da doppia derivazione).
        case "network_snapshot_changed":
            let requiresReset = eventData["requires_ui_reset"] as? Bool ?? false
            if requiresReset {
                if isReceivingMode  { stopReceiving() }
                if shareLink != nil { resetAppState() }
            }

        // ── AP Isolation (step 8 AP v2: canale unico per il banner) ────
        // Emesso dal core SOLO al cambio di (status, confidence), con replay
        // dell'ultimo verdetto a ogni register_callback. Confidence gating:
        // warning forte solo per high/medium.
        case "ap_isolation_changed":
            let status = eventData["status"] as? String ?? "unknown"
            let confidence = eventData["confidence"] as? String ?? "low"
            isAPisolated = (status == "isolated" && confidence != "low")
            apSuggestRemote = eventData["suggest_remote"] as? Bool ?? false

        // ── Ricezione da link remoto (il core decide la fase) ──
        case "remote_receive_state":
            handleRemoteReceiveState(eventData)

        // ── Link remoto della condivisione (il core decide la fase) ──
        case "remote_share_state":
            let phase = eventData["phase"] as? String ?? "off"
            let attempt = (eventData["attempt"] as? Int) ?? 0
            let maxAttempts = (eventData["max_attempts"] as? Int) ?? 0
            switch phase {
            case "reconnecting":
                // Il link è caduto e il core lo ricollega: isRemoteConnected e link restano.
                remoteConnectionState = .reconnecting(attempt: attempt, max: maxAttempts)

            case "lost":
                remoteConnectionState = .lost

            case "active":
                shareCode = eventData["code"] as? String
                shareUrl = eventData["url"] as? String
                isRemoteConnected = true
                remoteWsConnected = true
                remoteError = nil
                remoteConnectionState = .active
                if (eventData["renewed"] as? Bool) == true {
                    lastShareIdChangeAt = Date()
                }
                BackgroundTaskManager.shared.begin("remote")
                startRemotePollTimer()
            case "off", "error":
                isRemoteConnected = false
                remoteWsConnected = false
                shareCode = nil
                shareUrl = nil
                remoteError = phase == "error" ? errorText(eventData["error"] as? String) : nil
                stopRemotePollTimer()
            default:
                break
            }

        // ── Password obbligatoria: stato di blocco ───────
        case "share_password_state":
            let locked = (eventData["locked"] as? Bool) ?? false
            if locked && !sharePasswordLocked {
                inAppNotice = .warn(
                    String(localized: "Password obbligatoria: imposta una password per condividere o ricevere in rete locale."),
                    title: String(localized: "Password obbligatoria")
                )
            }
            sharePasswordLocked = locked

        default:
            break
        }
    }


    // MARK: - Browse health debounce

    /// Combina `discoveryManager.isBrowsing`, `isNetworkAvailable` e
    /// `discoveryManager.isSuspendedForTransfer` in `isBrowseHealthFailed`
    /// con debounce: il flag passa a `true` solo se le tre condizioni
    /// permangono per `browseHealthDebounceSeconds` consecutivi. Le
    /// transizioni a `false` sono propagate immediatamente per non lasciare
    /// la UI in stato di errore quando il browser è già tornato sano.
    private func setupBrowseHealthDebounce() {
        let raw = Publishers.CombineLatest3(
            discoveryManager.$isBrowsing,
            $isNetworkAvailable,
            discoveryManager.$isSuspendedForTransfer
        )
        .map { browsing, network, suspended in
            !browsing && network && !suspended
        }
        .removeDuplicates()

        raw
            .debounce(for: .seconds(Self.browseHealthDebounceSeconds), scheduler: DispatchQueue.main)
            .merge(with: raw.filter { !$0 })
            .removeDuplicates()
            .receive(on: DispatchQueue.main)
            .sink { [weak self] failed in
                self?.isBrowseHealthFailed = failed
            }
            .store(in: &cancellables)
    }

    // MARK: - Network Monitor

    private func setupNetworkMonitor() {
        networkMonitor.pathUpdateHandler = { [weak self] path in
            DispatchQueue.main.async {
                guard let self else { return }
                self.isNetworkAvailable = path.status == .satisfied
                // Internet ≈ rete con default gateway. Senza gateway (rete
                // link-local/ad-hoc) lo scenario è .localOnly. Heuristica
                // NWPath: `internet_reachable` del core non è usabile su iOS
                // (gateway sysctl bloccato dalla sandbox → sempre "no").
                self.isInternetAvailable = path.status == .satisfied && !path.gateways.isEmpty

                // Estrai IP locale da NWPath e aggiorna il core Rust
                if path.status == .satisfied {
                    self.refreshLocalIpFromPath(path)
                }

                // Costruisce il NetworkHint JSON e lo inoltra al core.
                // NO SSID/BSSID — sandbox iOS non consente l'accesso senza entitlement NEHotspotNetwork.
                let status = path.status == .satisfied ? "satisfied" : "unsatisfied"
                let connType: ConnectionType
                if path.usesInterfaceType(.wifi) {
                    connType = .wifi
                } else if path.usesInterfaceType(.wiredEthernet) {
                    connType = .ethernet
                } else if path.usesInterfaceType(.cellular) {
                    connType = .cellular
                } else {
                    connType = .unknown
                }
                // IOS-10: il tipo connessione è l'unico dato di rete reale
                // esponibile alla UI senza nuovi permessi.
                if self.networkConnectionType != connType {
                    self.networkConnectionType = connType
                }
                let connectionType = connType == .unknown ? "other" : connType.rawValue
                let interfaceTypes: [String] = path.availableInterfaces.map { iface in
                    switch iface.type {
                    case .wifi: return "wifi"
                    case .wiredEthernet: return "ethernet"
                    case .cellular: return "cellular"
                    case .loopback: return "loopback"
                    default: return "other"
                    }
                }
                let firstIface = path.availableInterfaces.first
                var hintDict: [String: Any] = [
                    "source": "nwpath",
                    "status": status,
                    "connection_type": connectionType,
                    "interface_types": interfaceTypes,
                    "interface_name": firstIface?.name ?? ""
                ]
                // Includi l'IP locale se già noto
                if let ip = self.lastKnownIp, !ip.isEmpty {
                    hintDict["local_ip"] = ip
                }
                if let hintData = try? JSONSerialization.data(withJSONObject: hintDict),
                   let hintJson = String(data: hintData, encoding: .utf8) {
                    self.coreManager.notifyNetworkHint(hintJson)
                    // L'aggiornamento di isAPisolated arriva via case
                    // "ap_isolation_changed" sull'event-bus (vedi sopra).
                }

                // OP-A trigger su cambio rilevante (status / interfaccia
                // primaria), debounced 2s per assorbire transitori: il
                // monitor emette anche aggiornamenti spuri (metric refresh)
                // che non giustificano un teardown del browser.
                let signature = "\(status)|\(connectionType)|\(firstIface?.name ?? "")"
                if signature != self.lastNetworkSignature {
                    self.lastNetworkSignature = signature
                    if path.status == .satisfied {
                        self.schedulePathRefresh(reason: "nwpath:\(connectionType)")
                    }
                }
            }
        }
        networkMonitor.start(queue: .global(qos: .utility))
    }

    /// Coalesca path change ravvicinati: emette un singolo OP-A refresh
    /// + replay snapshot 2s dopo l'ultimo evento.
    private func schedulePathRefresh(reason: String) {
        pathDebounceTask?.cancel()
        let task = DispatchWorkItem { [weak self] in
            guard let self else { return }
            AppLogger.info(.discovery, "OP-A trigger from NWPathMonitor (\(reason))")
            self.coreManager.replayEventSnapshot()
            self.discoveryManager.refresh()
        }
        pathDebounceTask = task
        DispatchQueue.main.asyncAfter(deadline: .now() + 2.0, execute: task)
    }

    private func refreshLocalIpFromPath(_ path: NWPath) {
        // C-06: priorità interfacce.
        //   - Wi-Fi sempre preferito rispetto a Ethernet. Se `path.usesInterfaceType(.wifi)`
        //     è true (Wi-Fi attivamente in uso) l'ordine è banalmente Wi-Fi-first; in caso
        //     contrario prendiamo comunque Wi-Fi se presente (es. path usa .other/.cellular
        //     ma la LAN Wi-Fi è disponibile per DropLink).
        //   - Ethernet come fallback (iPad Pro + dock USB-C).
        // Questa ordinazione evita che un vecchio IP ethernet cablato oscuri il Wi-Fi
        // attuale quando l'utente passa da rete a rete.
        let wifiInterfaces = path.availableInterfaces.filter { $0.type == .wifi }
        let ethernetInterfaces = path.availableInterfaces.filter { $0.type == .wiredEthernet }
        let orderedInterfaces: [NWInterface] = wifiInterfaces + ethernetInterfaces

        var foundIp: String? = nil
        for iface in orderedInterfaces {
            var ifAddr: UnsafeMutablePointer<ifaddrs>? = nil
            if getifaddrs(&ifAddr) == 0, let firstAddr = ifAddr {
                var ptr: UnsafeMutablePointer<ifaddrs>? = firstAddr
                while let current = ptr {
                    let name = String(cString: current.pointee.ifa_name)
                    if name == iface.name,
                       let sa = current.pointee.ifa_addr,
                       sa.pointee.sa_family == UInt8(AF_INET) {
                        sa.withMemoryRebound(to: sockaddr_in.self, capacity: 1) { sin in
                            var addrBuf = [CChar](repeating: 0, count: Int(INET_ADDRSTRLEN))
                            if inet_ntop(AF_INET, &sin.pointee.sin_addr, &addrBuf, socklen_t(INET_ADDRSTRLEN)) != nil {
                                foundIp = String(cString: addrBuf)
                            }
                        }
                    }
                    ptr = current.pointee.ifa_next
                }
                freeifaddrs(firstAddr)
            }
            if foundIp != nil { break }
        }
        if let ip = foundIp, !ip.isEmpty, ip != "127.0.0.1" {
            // C-01: se l'IP è cambiato (non al boot), ri-annuncia mDNS.
            let previousIp = lastKnownIp
            if previousIp != ip {
                lastKnownIp = ip
                coreManager.setLocalIp(ip)
                // Propaga l'IP al TXT record (chiave `ip`): bypass hostname
                // `<UUID>.local` per i client Android.
                discoveryManager.setLocalIp(ip)

                if let previous = previousIp, !previous.isEmpty {
                    AppLogger.info(.discovery, "Local IP changed: \(previous) → \(ip) — re-advertising mDNS")
                    // Ri-pubblica il NetService per far ricomparire questo device
                    // con il nuovo IP sugli altri peer; il core heartbeat pulirà
                    // le voci stantie.
                    discoveryManager.refreshAdvertising()
                    // TODO(TASK-H): valutare se esporre un FFI `droplink_clear_peers`
                    // per svuotare il PeerManager su cambio IP. Per ora ci affidiamo
                    // al ciclo di heartbeat che rimuove peer irraggiungibili.
                }
            }

            let port = appSettings.serverPort
            if isReceivingMode {
                receiveLink = "http://\(ip):\(port)"
            }
            if shareLink != nil {
                refreshShareLink()
            }
        }
    }

    // MARK: - Helpers

    private struct ShareResult: Decodable {
        let url: String
        let fileId: String?
    }

    private static func baseURL(from fullURL: String) -> String {
        guard let u = URL(string: fullURL), let host = u.host else { return fullURL }
        let port = u.port.map { ":\($0)" } ?? ""
        return "\(u.scheme ?? "http")://\(host)\(port)"
    }

    private func parseShareResult(_ json: String) -> ShareResult? {
        guard let data = json.data(using: .utf8),
              let result = try? JSONDecoder().decode(ShareResult.self, from: data) else {
            return nil
        }
        return result
    }

    deinit {
        notificationTokens.forEach { NotificationCenter.default.removeObserver($0) }
        remotePollTimer?.invalidate()
        networkMonitor.cancel()
        pathDebounceTask?.cancel()
    }
}
