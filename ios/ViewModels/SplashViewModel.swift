import Foundation
import SwiftUI
import UIKit

/// Step di inizializzazione dell'app, ordinati per dipendenze.
enum InitStep: Int, CaseIterable, Identifiable {
    case certificate = 0
    case permissions
    case settings
    case server
    case discovery
    case eventCallback
    case browsing
    case keyboardWarmup

    var id: Int { rawValue }

    var label: String {
        switch self {
        case .certificate:  return String(localized: "Certificato di sicurezza")
        case .permissions:  return String(localized: "Permessi")
        case .settings:     return String(localized: "Impostazioni")
        case .server:       return String(localized: "Server avviato")
        case .discovery:    return String(localized: "Annuncio sulla rete")
        case .eventCallback: return String(localized: "Collegamento eventi")
        case .browsing:     return String(localized: "Ricerca dispositivi")
        case .keyboardWarmup: return String(localized: "Preparazione tastiera")
        }
    }

    var icon: String {
        switch self {
        case .certificate:  return "lock.shield"
        case .permissions:  return "checkmark.shield"
        case .settings:     return "gearshape"
        case .server:       return "server.rack"
        case .discovery:    return "antenna.radiowaves.left.and.right"
        case .eventCallback: return "bolt"
        case .browsing:     return "magnifyingglass"
        case .keyboardWarmup: return "keyboard"
        }
    }
}

/// Schermata esplicativa mostrata prima di un dialog di permesso di sistema.
enum PermissionPrompt {
    case localNetwork, notifications

    var icon: String {
        switch self {
        case .localNetwork:  return "wifi"
        case .notifications: return "bell.badge"
        }
    }

    var title: String {
        switch self {
        case .localNetwork:  return String(localized: "Rete locale")
        case .notifications: return String(localized: "Notifiche")
        }
    }

    var message: String {
        switch self {
        case .localNetwork:
            return String(localized: "DropLink usa la rete locale per trovare i dispositivi vicini e trasferire i file direttamente.")
        case .notifications:
            return String(localized: "DropLink ti avvisa quando un dispositivo ti invia un file e quando un trasferimento finisce.")
        }
    }
}

enum StepState: Equatable {
    case pending
    case running
    case done
    case failed
}

@MainActor
final class SplashViewModel: ObservableObject {
    @Published var stepStates: [InitStep: StepState] = {
        var dict = [InitStep: StepState]()
        for step in InitStep.allCases { dict[step] = .pending }
        return dict
    }()
    @Published var allDone = false
    @Published var showMainView = false
    @Published var permissionPrompt: PermissionPrompt?
    private var promptContinuation: CheckedContinuation<Void, Never>?
    private var didShowPrompt = false

    func state(for step: InitStep) -> StepState {
        stepStates[step] ?? .pending
    }

    private func setStep(_ step: InitStep, _ state: StepState) {
        withAnimation(.spring(response: 0.4, dampingFraction: 0.7)) {
            stepStates[step] = state
        }
    }

    func startInitialization() async {
        // Hot-update bundle web (fire-and-forget, applicato al prossimo cold start)
        Task.detached(priority: .background) {
            await WebBundleUpdater.checkAndApply()
        }

        // Livello 0: parallelo (nessuna dipendenza)
        async let cert = initCertificate()
        async let perms = initPermissions()
        async let settings = initSettings()

        let (certOk, _, settingsOk) = await (cert, perms, settings)

        // Livello 1: server (dipende da cert + settings)
        guard certOk && settingsOk else { return }
        await initServer()

        // Livello 2: parallelo (dipende da server)
        async let disc: () = initDiscovery()
        async let events: () = initEventCallback()
        _ = await (disc, events)

        // Livello 3: browsing (dipende da discovery + events)
        await initBrowsing()

        // Livello 4: warmup tastiera (bloccante sul main thread ~1s
        // al cold start, eseguito qui per non freezare gli step precedenti)
        await initKeyboardWarmup()

        // Tutto pronto
        withAnimation(.spring(response: 0.5, dampingFraction: 0.6)) {
            allDone = true
        }
        try? await Task.sleep(for: .seconds(1))
        withAnimation(.easeInOut(duration: 0.4)) {
            showMainView = true
        }
    }

    // MARK: - Step implementations

    private func initCertificate() async -> Bool {
        setStep(.certificate, .running)
        await Task.yield()
        // La data dir deve esistere per il certificato QUIC
        let ok: Bool
        #if os(iOS)
        let dataDir = FileManager.default.containerURL(
            forSecurityApplicationGroupIdentifier: "group.it.mabba.DropLink"
        )
        ok = dataDir != nil
        #else
        ok = true
        #endif
        // Piccola pausa per rendere visibile lo step
        try? await Task.sleep(for: .milliseconds(200))
        setStep(.certificate, ok ? .done : .failed)
        return ok
    }

    /// Ordine: rete locale (serve alla discovery), poi notifiche (opzionali).
    /// Ogni dialog di sistema parte solo se il permesso non è ancora deciso,
    /// dopo una schermata che ne spiega il motivo.
    private func initPermissions() async -> Bool {
        setStep(.permissions, .running)
        await Task.yield()
        let pm = PermissionsManager.shared
        if pm.needsLocalNetworkPrompt {
            await explain(.localNetwork)
            await pm.requestLocalNetwork()
        }
        if await pm.notificationStatus() == .notDetermined {
            await explain(.notifications)
            await pm.requestNotifications()
        }
        setStep(.permissions, .done)
        return true
    }

    private func explain(_ prompt: PermissionPrompt) async {
        // Solo prima della prima card: l'utente vede la sequenza di avvio.
        if !didShowPrompt { try? await Task.sleep(for: .milliseconds(1200)) }
        didShowPrompt = true
        await withCheckedContinuation { cont in
            promptContinuation = cont
            withAnimation(.easeInOut(duration: 0.25)) { permissionPrompt = prompt }
        }
    }

    /// Chiamato dal pulsante "Continua" della schermata esplicativa.
    func continuePermissionPrompt() {
        withAnimation(.easeInOut(duration: 0.25)) { permissionPrompt = nil }
        promptContinuation?.resume()
        promptContinuation = nil
    }

    private func initSettings() async -> Bool {
        setStep(.settings, .running)
        await Task.yield()
        // AppSettings.shared è già inizializzato nel suo init()
        try? await Task.sleep(for: .milliseconds(150))
        setStep(.settings, .done)
        return true
    }

    private func initServer() async {
        setStep(.server, .running)
        await Task.yield()
        let port = AppSettings.shared.serverPort
        let ok = await withCheckedContinuation { (cont: CheckedContinuation<Bool, Never>) in
            CoreManager.shared.startCore(port: UInt16(port)) { ok in
                cont.resume(returning: ok)
            }
        }
        setStep(.server, ok ? .done : .failed)
    }

    private func initDiscovery() async {
        setStep(.discovery, .running)
        await Task.yield()
        // Il server è già avviato → cert_fp disponibile nel TXT record
        let settings = AppSettings.shared
        DiscoveryManager.shared.start(
            deviceName: settings.displayName,
            port: UInt16(settings.serverPort)
        )
        if !settings.discoverable {
            DiscoveryManager.shared.stopAdvertisingOnly()
        }
        try? await Task.sleep(for: .milliseconds(100))
        setStep(.discovery, .done)
    }

    private func initEventCallback() async {
        setStep(.eventCallback, .running)
        await Task.yield()
        // Event callback è già registrato dentro CoreManager.startCore()
        try? await Task.sleep(for: .milliseconds(100))
        setStep(.eventCallback, .done)
    }

    private func initBrowsing() async {
        setStep(.browsing, .running)
        await Task.yield()
        // Il browsing è già avviato dentro DiscoveryManager.start()
        // Aspetta brevemente che il browser sia ready
        try? await Task.sleep(for: .milliseconds(300))
        setStep(.browsing, .done)
    }

    /// Pre-warm della tastiera iOS: al primo `becomeFirstResponder()`
    /// di un UITextField, iOS carica RTIInputSystemClient + keyboard
    /// extensions in modo pigro (~1–1.5s bloccanti sul main thread).
    /// Eseguito qui come ultimo step della splash per non freezare i
    /// passi precedenti; il primo tap reale dell'utente avrà latenza <100ms.
    private func initKeyboardWarmup() async {
        setStep(.keyboardWarmup, .running)
        await Task.yield()
        // Un frame in più perché il runloop dipinga .running prima del blocco
        try? await Task.sleep(for: .milliseconds(50))

        guard let window = UIApplication.shared
            .connectedScenes
            .compactMap({ ($0 as? UIWindowScene)?.keyWindow })
            .first else {
            setStep(.keyboardWarmup, .done)
            return
        }
        let tf = UITextField(frame: CGRect(x: -100, y: -100, width: 1, height: 1))
        tf.isHidden = true
        window.addSubview(tf)
        tf.becomeFirstResponder()
        try? await Task.sleep(for: .milliseconds(50))
        tf.resignFirstResponder()
        tf.removeFromSuperview()

        setStep(.keyboardWarmup, .done)
    }
}
