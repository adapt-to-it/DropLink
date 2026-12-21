// BackgroundTaskManager.swift (iOS)
// Richiede ~30s di grazia da iOS quando l'app va in background durante un trasferimento.
// Per trasferimenti più lunghi, usare BackgroundURLSessionManager (remote via relay HTTP).
//
// Apple non permette di mantenere server HTTP in-process o connessioni QUIC in background.
// Questo safety net copre:
// - LAN send/receive: file piccoli quasi completati
// - Remote send: il peer può fare resume via iroh dopo il risveglio
// - Remote receive: handoff a BackgroundURLSessionManager prima della scadenza

import UIKit

@MainActor
final class BackgroundTaskManager {

    static let shared = BackgroundTaskManager()
    private init() {}

    private var taskId: UIBackgroundTaskIdentifier = .invalid
    private var activeIds: Set<String> = []

    // MARK: - API pubblica

    func begin(_ id: String) {
        guard !activeIds.contains(id) else { return }
        activeIds.insert(id)
        if taskId == .invalid {
            startBackgroundTask()
        }
        AppLogger.info(.bgTask, "begin: \(id) (attivi: \(activeIds.count))")
    }

    func end(_ id: String) {
        guard activeIds.remove(id) != nil else { return }
        if activeIds.isEmpty {
            endBackgroundTask()
        }
        AppLogger.info(.bgTask, "end: \(id) (attivi: \(activeIds.count))")
    }

    func endAll() {
        activeIds.removeAll()
        endBackgroundTask()
        AppLogger.info(.bgTask, "endAll")
    }

    // MARK: - Privato

    private func startBackgroundTask() {
        guard taskId == .invalid else { return }
        // Usa self nell'expiration handler: la classe è @MainActor, quindi sia l'assegnazione
        // di taskId che l'invocazione dell'handler avvengono sul main thread — nessuna race.
        // Pattern raccomandato da Apple DTS (Quinn "The Eskimo!").
        taskId = UIApplication.shared.beginBackgroundTask(withName: "droplink-transfer") { [weak self] in
            self?.endBackgroundTask()
        }
    }

    private func endBackgroundTask() {
        guard taskId != .invalid else { return }
        UIApplication.shared.endBackgroundTask(taskId)
        taskId = .invalid
    }
}
