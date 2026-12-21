// PermissionsManager.swift (iOS)
import Foundation
import UIKit
import AVFoundation
@preconcurrency import UserNotifications
import Network
import dnssd

/// Stato e richiesta dei permessi: rete locale, notifiche, camera.
@MainActor
final class PermissionsManager {
    static let shared = PermissionsManager()

    private static let askedLocalNetworkKey = "didAskLocalNetworkPermission"
    private var probeState: NWBrowser.State?

    private init() {}

    // MARK: - Rete locale

    /// iOS non espone lo stato del permesso: il flag registra se il dialog è già comparso.
    /// Il flag vive nelle UserDefaults dell'app, che iOS cancella insieme al permesso.
    var needsLocalNetworkPrompt: Bool {
        !UserDefaults.standard.bool(forKey: Self.askedLocalNetworkKey)
    }

    func requestLocalNetwork() async {
        UserDefaults.standard.set(true, forKey: Self.askedLocalNetworkKey)
        _ = await probeLocalNetwork()
    }

    /// Avvia un NWBrowser effimero: al primo uso iOS mostra il dialog.
    /// Ritorna false se il sistema nega il browsing (PolicyDenied), true se il browser
    /// resta pronto per 1 s con l'app attiva (dialog chiuso), nil se in 30 s non c'è risposta.
    func probeLocalNetwork() async -> Bool? {
        let params = NWParameters()
        params.includePeerToPeer = true
        let browser = NWBrowser(for: .bonjour(type: "_droplink._udp", domain: nil), using: params)
        probeState = nil
        browser.stateUpdateHandler = { [weak self] state in
            Task { @MainActor in self?.probeState = state }
        }
        browser.start(queue: .main)
        defer { browser.cancel() }

        let denied = NWBrowser.State.waiting(.dns(DNSServiceErrorType(kDNSServiceErr_PolicyDenied)))
        var activeTicks = 0
        for _ in 0..<60 {
            try? await Task.sleep(for: .milliseconds(500))
            switch probeState {
            case denied?, .failed?: return false
            case .ready?:
                activeTicks = UIApplication.shared.applicationState == .active ? activeTicks + 1 : 0
                if activeTicks >= 2 { return true }
            default: break
            }
        }
        return nil
    }

    // MARK: - Notifiche

    func notificationStatus() async -> UNAuthorizationStatus {
        await UNUserNotificationCenter.current().notificationSettings().authorizationStatus
    }

    func requestNotifications() async {
        _ = try? await UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound, .badge])
    }

    // MARK: - Camera

    /// true concesso, false negato o limitato, nil non ancora richiesto.
    var cameraGranted: Bool? {
        switch AVCaptureDevice.authorizationStatus(for: .video) {
        case .notDetermined: return nil
        case .authorized: return true
        default: return false
        }
    }

    // MARK: - Impostazioni di sistema

    /// Apre la pagina di DropLink nelle Impostazioni (o la sua sezione notifiche).
    static func openSettings(notifications: Bool = false) {
        let s = notifications ? UIApplication.openNotificationSettingsURLString : UIApplication.openSettingsURLString
        if let url = URL(string: s) { UIApplication.shared.open(url) }
    }
}
