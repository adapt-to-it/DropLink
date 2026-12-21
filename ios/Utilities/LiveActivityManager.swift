// LiveActivityManager.swift
// Gestisce il ciclo di vita della Live Activity per i trasferimenti DropLink.
//
// Live Activities richiedono iOS 16.1+ e ActivityKit.
// Su iOS < 16.1 questa classe è un no-op (guard #available).
//
// Flusso tipico:
//   update(session:) — ad ogni transfer_session_state: active avvia (se manca) e aggiorna,
//                      finished chiude con l'esito. Una activity per sessione.
//   end(transfer:)    — solo per il download in background di URLSession, fuori dal core.
//
// Apple permette aggiornamenti frequenti (no budget fisso per in-process updates).
// La Live Activity scade automaticamente dopo 8 ore se non terminata esplicitamente.
//
// NOTA: ActivityKit NON è disponibile nel simulatore prima di Xcode 14.1.
// Su simulatore il manager opera come no-op senza crash.

import ActivityKit
import Foundation

@MainActor
final class LiveActivityManager {

    static let shared = LiveActivityManager()
    private init() {}

    // Activity e ultimo stato inviato — stored come Any? per evitare @available su stored property.
    private var _currentActivity: Any?
    private var _lastSentState: Any?
    /// IOS-11: timestamp dell'ultimo update inviato, per throttling (~1/s).
    private var lastUpdateAt: Date = .distantPast

    @available(iOS 16.2, *)
    private var currentActivity: Activity<TransferActivityAttributes>? {
        get { _currentActivity as? Activity<TransferActivityAttributes> }
        set { _currentActivity = newValue }
    }

    @available(iOS 16.2, *)
    private var lastSentState: TransferActivityAttributes.ContentState? {
        get { _lastSentState as? TransferActivityAttributes.ContentState }
        set { _lastSentState = newValue }
    }

    /// true se esiste una Live Activity attiva.
    var isActive: Bool {
        _currentActivity != nil
    }

    // MARK: - API pubblica

    /// Una sola activity per sessione, comandata da `transfer_session_state` (BUG-42):
    /// `active` la avvia se manca e la aggiorna, `finished` la chiude con l'esito.
    /// I tick di solo progresso sono throttled a ~1/s, i cambi di stato passano sempre (IOS-11).
    func update(session: TransferSession) {
        guard #available(iOS 16.2, *) else { return }
        guard session.phase == "active" else { return end(session: session) }
        let state = contentState(from: session)
        guard let activity = currentActivity else { return start(session: session, state: state) }
        guard state != lastSentState else { return }
        if state.statusText == lastSentState?.statusText,
           Date().timeIntervalSince(lastUpdateAt) < 1.0 { return }
        lastSentState = state
        lastUpdateAt = Date()
        Task {
            await activity.update(Self.content(state))
        }
    }

    @available(iOS 16.2, *)
    private func start(session: TransferSession, state: TransferActivityAttributes.ContentState) {
        guard ActivityAuthorizationInfo().areActivitiesEnabled else { return }
        let attributes = TransferActivityAttributes(
            filename: session.filename,
            isUpload: session.direction == "sending",
            peerName: session.peerName
        )
        do {
            let activity = try Activity.request(attributes: attributes, content: Self.content(state), pushType: nil)
            currentActivity = activity
            lastSentState = state
            lastUpdateAt = Date()
            AppLogger.info(.liveActivity, "Avviata id=\(activity.id) file=\(session.filename)")
        } catch {
            AppLogger.error(.liveActivity, "Errore avvio: \(error)")
        }
    }

    @available(iOS 16.2, *)
    private func end(session: TransferSession) {
        guard let activity = currentActivity else { return }
        var finalState = contentState(from: session)
        switch session.outcome {
        case "completed": finalState.statusText = String(localized: "Completato"); finalState.progress = 1
        case "cancelled": finalState.statusText = String(localized: "Annullato")
        default:          finalState.statusText = String(localized: "Errore")
        }
        Task {
            await activity.end(.init(state: finalState, staleDate: nil), dismissalPolicy: .after(Date().addingTimeInterval(4)))
        }
        currentActivity = nil
        lastSentState = nil
        AppLogger.info(.liveActivity, "Terminata: \(session.outcome ?? "-")")
    }

    /// Senza aggiornamenti per 10 s (app sospesa a schermo bloccato, o trasferimento fermo)
    /// il sistema segna i dati come vecchi: il widget toglie velocità ed ETA (`isStale`).
    @available(iOS 16.2, *)
    private static func content(_ state: TransferActivityAttributes.ContentState) -> ActivityContent<TransferActivityAttributes.ContentState> {
        .init(state: state, staleDate: Date().addingTimeInterval(10))
    }

    /// Termina la Live Activity corrente mostrando lo stato finale.
    func end(transfer: UnifiedTransferInfo) {
        guard #available(iOS 16.2, *) else { return }
        guard let activity = currentActivity else { return }

        var finalState = contentState(from: transfer)
        finalState.statusText = transfer.state == .completed ? String(localized: "Completato") : String(localized: "Errore")
        finalState.progress = transfer.state == .completed ? 1.0 : finalState.progress

        Task {
            // .after: mantieni la notifica per 4s poi rimuovila automaticamente
            await activity.end(
                using: finalState,
                dismissalPolicy: .after(Date().addingTimeInterval(4))
            )
            AppLogger.info(.liveActivity, "Terminata: \(transfer.name)")
        }
        currentActivity = nil
    }

    /// Termina la Live Activity senza mostrare stato finale (es. annullamento).
    func cancel() {
        guard #available(iOS 16.2, *) else { return }
        endCurrentActivity()
    }

    // MARK: - Privato

    @available(iOS 16.2, *)
    private func endCurrentActivity() {
        guard let activity = currentActivity else { return }
        Task {
            await activity.end(dismissalPolicy: .immediate)
        }
        currentActivity = nil
        lastSentState = nil
    }

    @available(iOS 16.2, *)
    private func contentState(from transfer: UnifiedTransferInfo) -> TransferActivityAttributes.ContentState {
        .init(
            progress: transfer.progress,
            speedBps: transfer.speedBps,
            etaSecs: transfer.etaSecs,
            bytesTransferred: transfer.bytesTransferredU,
            totalBytes: transfer.totalBytes.map { UInt64(max(0, $0)) },
            statusText: statusText(for: transfer)
        )
    }

    @available(iOS 16.2, *)
    private func contentState(from session: TransferSession) -> TransferActivityAttributes.ContentState {
        .init(
            progress: session.totalBytes > 0 ? Double(session.bytes) / Double(session.totalBytes) : 0,
            speedBps: session.speedBps,
            // eta_secs = 0 significa sconosciuto
            etaSecs: session.etaSecs > 0 ? session.etaSecs : nil,
            bytesTransferred: session.bytes,
            totalBytes: session.totalBytes,
            statusText: statusText(for: session)
        )
    }

    private func statusText(for session: TransferSession) -> String {
        let base = session.direction == "receiving" ? String(localized: "Ricezione in corso") : String(localized: "Invio in corso")
        if session.filesTotal > 1 {
            return "\(base) · \(session.filesDone)/\(session.filesTotal)"
        }
        return base
    }

    private func statusText(for transfer: UnifiedTransferInfo) -> String {
        switch transfer.state {
        case .active:    return transfer.isUpload ? String(localized: "Invio in corso") : String(localized: "Ricezione in corso")
        case .completed: return String(localized: "Completato")
        case .cancelled: return String(localized: "Annullato")
        case .failed:    return String(localized: "Errore")
        }
    }
}
