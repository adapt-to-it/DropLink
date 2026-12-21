// PendingShareRepository.swift — Buffer cross-lifecycle per file della Share Extension.
//
// La Share Extension copia i file in App Group/PendingShares e tenta di
// aprire l'app via URL scheme. Su iPad e in alcune condizioni iPhone l'apertura
// avviene mentre la UI principale non è ancora montata (splash / cold start),
// quindi il check on-demand di ContentViewModel può perdere il segnale.
//
// Questo singleton @MainActor osserva la cartella PendingShares ed espone gli
// URL pendenti via @Published — qualsiasi consumer (ContentView, ShareIntentView)
// può leggerli quando entra in scena. Equivalente iOS di
// `PendingShareIntentRepository` + `SharePublisher.bgScope` di Android (PR #71).
import Foundation
import Combine

@MainActor
final class PendingShareRepository: ObservableObject {
    static let shared = PendingShareRepository()

    private let appGroupID = "group.it.mabba.DropLink"
    private let dirName = "PendingShares"

    /// URL pendenti più recenti raccolti dalla Share Extension. Vuoto quando
    /// il consumer chiama `consume()` dopo averli processati.
    @Published private(set) var pendingURLs: [URL] = []

    /// URL già consumati ma con file ancora vivi su disco (il core sta servendo
    /// lo share da quel path). Escludiamo questi da `refresh()` per evitare di
    /// ri-presentarli all'utente come "nuovi pendenti".
    private var inFlightURLs: Set<URL> = []

    /// True quando la ShareExtension ha appena attivato l'app (URL scheme
    /// `droplink://share-pending` o didBecomeActive con file freschi).
    /// Resettato a false quando il consumer porta l'utente in ShareIntent o
    /// quando una scansione "spazzatura" decide di scartare i file.
    private(set) var triggeredByExtension: Bool = false

    private init() {}

    /// La ShareExtension ha appena segnalato l'apertura: il prossimo `refresh()`
    /// considererà la cartella come "share appena fatto", non come zombi.
    func markExtensionTriggered() {
        triggeredByExtension = true
    }

    /// Marca il trigger SOLO se la cartella contiene file copiati di recente
    /// (entro `freshnessSeconds`). Serve a `applicationDidBecomeActive` che è
    /// chiamato ad ogni foreground: distingue una share appena fatta dal
    /// semplice ritorno dell'app in primo piano.
    func markExtensionTriggeredIfFresh(within freshnessSeconds: TimeInterval = 30) {
        guard let dir = pendingDir,
              let files = try? FileManager.default.contentsOfDirectory(
                at: dir, includingPropertiesForKeys: [.creationDateKey]
              ),
              !files.isEmpty else { return }
        let now = Date()
        let hasFresh = files.contains { url in
            let date = (try? url.resourceValues(forKeys: [.creationDateKey]).creationDate) ?? .distantPast
            return now.timeIntervalSince(date) <= freshnessSeconds
        }
        if hasFresh {
            triggeredByExtension = true
        }
    }

    /// Reset del flag (chiamato dopo che il consumer ha gestito la navigazione
    /// in ShareIntent).
    func clearExtensionTrigger() {
        triggeredByExtension = false
    }

    /// Cartella App Group/PendingShares. nil solo se l'App Group non è configurato.
    var pendingDir: URL? {
        FileManager.default
            .containerURL(forSecurityApplicationGroupIdentifier: appGroupID)?
            .appendingPathComponent(dirName)
    }

    /// Scansiona PendingShares e aggiorna `pendingURLs` se trova file nuovi.
    /// Esclude gli URL in-flight (già consumati ma con file ancora vivi su disco
    /// perché il core li sta servendo). Idempotente.
    func refresh() {
        guard let dir = pendingDir,
              let files = try? FileManager.default.contentsOfDirectory(
                at: dir, includingPropertiesForKeys: [.fileSizeKey, .creationDateKey]
              ) else {
            if !pendingURLs.isEmpty { pendingURLs = [] }
            return
        }
        let filtered = files.filter { !inFlightURLs.contains($0) }
        let sorted = filtered.sorted { a, b in
            let aDate = (try? a.resourceValues(forKeys: [.creationDateKey]).creationDate) ?? .distantPast
            let bDate = (try? b.resourceValues(forKeys: [.creationDateKey]).creationDate) ?? .distantPast
            return aDate < bDate
        }
        if sorted != pendingURLs { pendingURLs = sorted }
    }

    /// Consuma gli URL pendenti: li sposta in `inFlightURLs` (il core ne è ora
    /// responsabile e li sta servendo da quei path). I file fisici restano vivi
    /// fino a `clear()` o `releaseInFlight()`.
    func consume() -> [URL] {
        let urls = pendingURLs
        for u in urls { inFlightURLs.insert(u) }
        pendingURLs = []
        return urls
    }

    /// Rilascia tutti gli URL in-flight (chiamato a fine sessione share) e
    /// cancella i file fisici associati.
    func releaseInFlight() {
        for u in inFlightURLs {
            try? FileManager.default.removeItem(at: u)
        }
        inFlightURLs.removeAll()
    }

    /// Cancella tutti i file in PendingShares (pendenti + in-flight + qualunque
    /// residuo lasciato da una sessione precedente). Chiamato quando l'utente
    /// scarta lo share intent o a fine sessione condivisione.
    func clear() {
        guard let dir = pendingDir,
              let items = try? FileManager.default.contentsOfDirectory(at: dir, includingPropertiesForKeys: nil)
        else {
            pendingURLs = []
            inFlightURLs.removeAll()
            return
        }
        for item in items { try? FileManager.default.removeItem(at: item) }
        pendingURLs = []
        inFlightURLs.removeAll()
    }
}
