// BackgroundURLSessionManager.swift
// Gestisce download remoti via relay HTTP in background usando URLSession background session.
//
// Quando l'app va in background durante un download P2P remoto (iroh/QUIC):
//   1. Il download iroh viene cancellato (la connessione QUIC morirebbe comunque)
//   2. Questo manager avvia un URLSessionDownloadTask verso il relay HTTP
//   3. nsurlsessiond (daemon di sistema) gestisce il download anche con l'app sospesa
//   4. Al completamento iOS risveglia l'app e il delegate sposta il file nella destinazione
//
// Endpoint relay: GET <relay>/t/<CODICE>/f/<id> (docs/protocollo-remoto.md §7.1). Uno share con
// password vuole prima il cookie di POST <relay>/t/<CODICE>/auth.
//
// NOTA sulla destination: viene passata via task.taskDescription (JSON) per essere
// accessibile sincrono nel metodo delegate nonisolated senza accedere a @MainActor state.
// Apple documenta che il file temporaneo in didFinishDownloadingTo è valido SOLO durante
// l'esecuzione sincrona del metodo — il move deve avvenire prima che il metodo ritorni.

import Foundation

@MainActor
final class BackgroundURLSessionManager: NSObject {

    static let shared = BackgroundURLSessionManager()
    private override init() { super.init() }

    static let sessionIdentifier = "it.mabba.DropLink.bg-download"

    // Chiamato da AppDelegate.handleEventsForBackgroundURLSession
    var backgroundCompletionHandler: (() -> Void)?

    // Callback al ViewModel quando un download finisce/fallisce in background
    var onDownloadCompleted: ((URL, String) -> Void)?   // (fileURL, shareId)
    var onDownloadFailed: ((String, Error?) -> Void)?   // (shareId, error)
    var onProgressUpdate: ((String, Double) -> Void)?   // (shareId, 0.0-1.0)

    // Stato del download attivo
    private(set) var activeShareId: String?

    var isDownloading: Bool { activeShareId != nil }

    // Sessione background — lazy per non crearla se non serve
    private lazy var session: URLSession = {
        let config = URLSessionConfiguration.background(
            withIdentifier: BackgroundURLSessionManager.sessionIdentifier
        )
        config.isDiscretionary = false        // esegui subito, non posticipare
        config.sessionSendsLaunchEvents = true // risveglia l'app al completamento
        return URLSession(configuration: config, delegate: self, delegateQueue: nil)
    }()

    // MARK: - Metadata per delegate (non @MainActor isolated)

    // Struttura serializzata in task.taskDescription per passare dati al delegate nonisolated.
    private struct TaskMeta: Codable {
        let shareId: String
        let filename: String
        let destinationPath: String
    }

    // MARK: - API pubblica

    /// Avvia un download background via relay HTTP. `relay` e `fileId` arrivano da `remote_receive_state`.
    func startDownload(
        relay: String,
        shareId: String,
        fileId: String,
        filename: String,
        destination: URL,
        password: String?
    ) {
        cancelDownload()
        guard let share = URL(string: "\(relay)/t/\(shareId)") else {
            AppLogger.error(.transfer, "URL non valida: \(relay)")
            return
        }
        activeShareId = shareId

        // Il cookie si chiede prima che iOS sospenda l'app.
        BackgroundTaskManager.shared.begin("bg-handoff")
        Task {
            defer { BackgroundTaskManager.shared.end("bg-handoff") }
            do {
                var request = URLRequest(url: share.appendingPathComponent("f/\(fileId)"))
                if let password {
                    request.httpShouldHandleCookies = false
                    request.setValue(try await authCookie(share: share, password: password), forHTTPHeaderField: "Cookie")
                }
                guard activeShareId == shareId else { return } // annullato durante l'autenticazione

                let task = session.downloadTask(with: request)
                // Serializza metadata in taskDescription — accessibile nonisolated nel delegate
                let meta = TaskMeta(shareId: shareId, filename: filename, destinationPath: destination.path)
                task.taskDescription = (try? JSONEncoder().encode(meta)).flatMap { String(data: $0, encoding: .utf8) }
                task.resume()
                AppLogger.info(.transfer, "Avviato: \(shareId)/\(fileId) → \(filename)")
            } catch {
                AppLogger.error(.transfer, "Autenticazione fallita: \(error.localizedDescription)")
                guard activeShareId == shareId else { return }
                clearState()
                onDownloadFailed?(shareId, error)
            }
        }
    }

    /// Cookie `dl=<token>` per uno share con password.
    private func authCookie(share: URL, password: String) async throws -> String {
        var request = URLRequest(url: share.appendingPathComponent("auth"))
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = try JSONEncoder().encode(["password": password])
        let (_, response) = try await URLSession.shared.data(for: request)
        guard let http = response as? HTTPURLResponse, http.statusCode == 204,
              let cookie = http.value(forHTTPHeaderField: "Set-Cookie")?.split(separator: ";").first else {
            throw URLError(.userAuthenticationRequired)
        }
        return String(cookie)
    }

    func cancelDownload() {
        guard activeShareId != nil else { return }
        session.getAllTasks { tasks in tasks.forEach { $0.cancel() } }
        clearState()
        AppLogger.info(.transfer, "Cancellato")
    }

    // MARK: - Privato

    private func clearState() {
        activeShareId = nil
    }
}

// MARK: - URLSessionDownloadDelegate

extension BackgroundURLSessionManager: URLSessionDownloadDelegate {

    // CRITICO: il file temporaneo `location` è valido SOLO durante l'esecuzione sincrona
    // di questo metodo. Il moveItem deve avvenire QUI, prima che il metodo ritorni.
    // Non usare Task { @MainActor in } — il file sarebbe già cancellato dal sistema.
    nonisolated func urlSession(
        _ session: URLSession,
        downloadTask: URLSessionDownloadTask,
        didFinishDownloadingTo location: URL
    ) {
        // Legge metadata dal task (non richiede MainActor isolation)
        guard let desc = downloadTask.taskDescription,
              let data = desc.data(using: .utf8),
              let meta = try? JSONDecoder().decode(TaskMeta.self, from: data) else {
            return
        }

        // Un 401 o un 404 arriva qui con il corpo dell'errore: non è il file.
        let status = (downloadTask.response as? HTTPURLResponse)?.statusCode ?? 0
        guard (200..<300).contains(status) else {
            Task { @MainActor in
                AppLogger.error(.transfer, "Il relay risponde \(status): \(meta.filename)")
                self.clearState()
                self.onDownloadFailed?(meta.shareId, URLError(.badServerResponse))
            }
            return
        }

        let destination = URL(fileURLWithPath: meta.destinationPath)

        // Spostamento SINCRONO — prima che il metodo ritorni e il sistema cancelli location
        do {
            let fm = FileManager.default
            try fm.createDirectory(
                at: destination.deletingLastPathComponent(),
                withIntermediateDirectories: true
            )
            // Copy-then-remove: se il copy riesce il file è al sicuro prima di rimuovere l'originale
            let temp = destination.appendingPathExtension("droplink_tmp")
            if fm.fileExists(atPath: temp.path) { try? fm.removeItem(at: temp) }
            try fm.copyItem(at: location, to: temp)
            // Sostituisce atomicamente la destinazione finale
            _ = try? fm.replaceItemAt(destination, withItemAt: temp)

            Task { @MainActor in
                AppLogger.info(.transfer, "Completato: \(meta.filename)")
                self.clearState()
                self.onDownloadCompleted?(destination, meta.shareId)
            }
        } catch {
            Task { @MainActor in
                AppLogger.error(.transfer, "Errore salvataggio: \(error)")
                self.onDownloadFailed?(meta.shareId, error)
                self.clearState()
            }
        }
    }

    nonisolated func urlSession(
        _ session: URLSession,
        downloadTask: URLSessionDownloadTask,
        didWriteData bytesWritten: Int64,
        totalBytesWritten: Int64,
        totalBytesExpectedToWrite: Int64
    ) {
        guard totalBytesExpectedToWrite > 0 else { return }
        let progress = Double(totalBytesWritten) / Double(totalBytesExpectedToWrite)
        Task { @MainActor in
            self.onProgressUpdate?(self.activeShareId ?? "", progress)
        }
    }

    nonisolated func urlSession(
        _ session: URLSession,
        task: URLSessionTask,
        didCompleteWithError error: Error?
    ) {
        guard let error else { return }
        let nsError = error as NSError
        guard nsError.code != NSURLErrorCancelled else { return }

        let shareId = task.taskDescription
            .flatMap { $0.data(using: .utf8) }
            .flatMap { try? JSONDecoder().decode(TaskMeta.self, from: $0) }
            .map { $0.shareId }

        Task { @MainActor in
            AppLogger.error(.transfer, "Errore: \(error.localizedDescription)")
            if let id = shareId { self.onDownloadFailed?(id, error) }
            self.clearState()
        }
    }

    // MARK: - Background session events

    nonisolated func urlSessionDidFinishEvents(forBackgroundURLSession session: URLSession) {
        Task { @MainActor in
            AppLogger.info(.transfer, "Tutti gli eventi processati — chiamo completionHandler")
            self.backgroundCompletionHandler?()
            self.backgroundCompletionHandler = nil
        }
    }
}

