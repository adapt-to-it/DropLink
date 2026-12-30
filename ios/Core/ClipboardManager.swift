// ClipboardManager.swift
// Appunti condivisi: stato e comandi verso `clipboard::command` del core Rust.
// Il contenuto degli appunti non viene mai scritto nei log.

import Combine
import Foundation
import UIKit
import UniformTypeIdentifiers

/// Stato degli appunti restituito dal core (`clipboard::state`).
struct ClipboardState: Decodable {
    struct Pairing: Decodable {
        let code: String
        let name: String
    }

    struct Device: Decodable, Identifiable {
        let id: String
        let name: String
        let enabled: Bool
    }

    struct Nearby: Decodable, Identifiable {
        let ip: String
        let port: Int
        let name: String

        var id: String { "\(ip):\(port)" }
    }

    let enabled: Bool
    let pairing: Pairing?
    let devices: [Device]
    let nearby: [Nearby]
}

/// Abbinamento in corso, dagli eventi `clipboard_pair_state`.
struct ClipboardPair: Equatable {
    enum Phase: Equatable {
        case code
        case error
    }

    let phase: Phase
    let name: String
    let code: String
    /// Testo già localizzato, valido solo con `phase == .error`.
    let error: String
    /// Vero dopo la conferma: in attesa dell'altro dispositivo.
    var confirmed = false
}

@MainActor
final class ClipboardManager: ObservableObject {
    static let shared = ClipboardManager()

    @Published private(set) var state: ClipboardState?
    @Published private(set) var pair: ClipboardPair?

    private var started = false

    private init() {}

    // MARK: - Comandi

    /// Avvia l'ascolto dei file ricevuti (cartella svuotata prima) e fa il primo pull.
    /// Una sola volta.
    func start() {
        guard !started else { return }
        started = true
        let folder = clipboardFolderURL()
        try? FileManager.default.removeItem(at: folder)
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        run(["cmd": "listen", "dir": folder.path])
        NotificationCenter.default.addObserver(forName: UIApplication.willResignActiveNotification, object: nil, queue: .main) { _ in
            MainActor.assumeIsolated {
                self.settling?.cancel()
                self.away = true
                self.markSeen()
            }
        }
        pull()
    }

    private static let seenKey = "clipboardSeenChangeCount"
    /// Vero da quando si lascia l'app a 3 secondi dopo il ritorno: gli invii fermi
    /// durante la sospensione arrivano alla riapertura.
    private var away = true
    private var settling: Task<Void, Never>?

    private func markSeen() {
        UserDefaults.standard.set(UIPasteboard.general.changeCount, forKey: Self.seenKey)
    }

    /// L'utente ha copiato qualcosa da quando ha lasciato l'app: resta la sua copia,
    /// probabilmente ha aperto DropLink per inviarla.
    private var hasOwnCopy: Bool {
        let seen = UserDefaults.standard.object(forKey: Self.seenKey) as? Int
        return seen != nil && seen != UIPasteboard.general.changeCount
    }

    /// Pull degli appunti in attesa, al ritorno nell'app. Solo dopo `start()`.
    func pull() {
        guard started else { return }
        settling?.cancel()
        settling = Task {
            try? await Task.sleep(nanoseconds: 3_000_000_000)
            if !Task.isCancelled { away = false }
        }
        guard !hasOwnCopy else { return }
        run(["cmd": "pull"])
    }

    /// Ricarica lo stato.
    func refresh() {
        run(["cmd": "state"])
    }

    func setEnabled(_ on: Bool) {
        run(["cmd": "enable", "on": on])
    }

    func setDevice(id: String, on: Bool) {
        run(["cmd": "device", "id": id, "on": on])
    }

    func unpair(id: String) {
        run(["cmd": "unpair", "id": id])
    }

    func setPairing(_ on: Bool) {
        run(["cmd": "pairing", "on": on])
    }

    func pair(nearby: ClipboardState.Nearby) {
        run(["cmd": "pair", "ip": nearby.ip, "port": nearby.port])
    }

    /// Conferma (`true`) o annulla (`false`) il codice mostrato.
    func answer(_ yes: Bool) {
        if yes { pair?.confirmed = true }
        run(["cmd": "answer", "on": yes])
    }

    /// Dopo un errore: azzera l'abbinamento e riattiva la modalità abbinamento.
    func retryPairing() {
        pair = nil
        setPairing(true)
    }

    /// Invia il primo elemento del paste: immagine come PNG, altrimenti testo o link.
    /// Niente da inviare: nessun comando.
    func send(_ providers: [NSItemProvider]) {
        guard let first = providers.first else { return }
        if first.hasItemConformingToTypeIdentifier(UTType.image.identifier) {
            _ = first.loadDataRepresentation(forTypeIdentifier: UTType.image.identifier) { data, _ in
                guard let data, let png = UIImage(data: data)?.pngData(),
                      let path = writePendingPNG(png) else { return }
                Task { @MainActor [weak self] in self?.run(["cmd": "send", "path": path]) }
            }
        } else if first.hasItemConformingToTypeIdentifier(UTType.plainText.identifier) {
            _ = first.loadObject(ofClass: String.self) { text, _ in
                guard let text, !text.isEmpty else { return }
                Task { @MainActor [weak self] in self?.run(["cmd": "send", "text": text]) }
            }
        } else if first.hasItemConformingToTypeIdentifier(UTType.url.identifier) {
            _ = first.loadObject(ofClass: URL.self) { url, _ in
                guard let text = url?.absoluteString else { return }
                Task { @MainActor [weak self] in self?.run(["cmd": "send", "text": text]) }
            }
        }
    }

    // MARK: - Eventi

    /// Gestisce gli eventi `clipboard_*` del core. Ritorna l'avviso da mostrare, se c'è.
    func handle(type: String, data: [String: Any]) -> InAppNotice? {
        let title = String(localized: "Appunti condivisi")
        switch type {
        case "clipboard_received":
            guard let path = data["path"] as? String else { return nil }
            let url = URL(fileURLWithPath: path)
            let bytes = try? Data(contentsOf: url)
            try? FileManager.default.removeItem(at: url)
            guard let bytes, !(away && hasOwnCopy) else { return nil }
            if data["kind"] as? String == "png" {
                UIPasteboard.general.setData(bytes, forPasteboardType: UTType.png.identifier)
            } else {
                guard let text = String(data: bytes, encoding: .utf8) else { return nil }
                UIPasteboard.general.string = text
            }
            markSeen()
            return .info(String(localized: "Copiato negli appunti"), title: title)

        case "clipboard_sent":
            if data["ok"] as? Bool == true {
                return .info(String(localized: "Appunti inviati"), title: title)
            }
            return .warn(String(localized: "Appunti non inviati"), title: title)

        case "clipboard_pair_state":
            switch data["phase"] as? String {
            case "code":
                pair = ClipboardPair(
                    phase: .code,
                    name: data["peer_name"] as? String ?? "",
                    code: data["code"] as? String ?? "",
                    error: ""
                )
            case "error":
                pair = ClipboardPair(
                    phase: .error,
                    name: "",
                    code: "",
                    error: errorText(data["error"] as? String ?? "")
                )
            case "done":
                pair = nil
                refresh()
            default:
                break
            }
            return nil

        default:
            return nil
        }
    }

    // MARK: - Privati

    private func run(_ request: [String: Any]) {
        CoreManager.shared.clipboard(request) { [weak self] dict in
            self?.apply(dict)
        }
    }

    private func apply(_ dict: [String: Any]) {
        guard let data = try? JSONSerialization.data(withJSONObject: dict),
              let decoded = try? JSONDecoder().decode(ClipboardState.self, from: data) else { return }
        state = decoded
    }

    private func errorText(_ code: String) -> String {
        switch code {
        case "not_ready":   return String(localized: "Sull'altro dispositivo apri Impostazioni → Appunti oppure premi Riprova")
        case "busy":        return String(localized: "L'altro dispositivo sta già abbinando un altro computer")
        case "rejected":    return String(localized: "L'altro dispositivo ha rifiutato l'abbinamento")
        case "cancelled":   return String(localized: "Annullato")
        case "timeout":     return String(localized: "Tempo scaduto: abbinamento non confermato")
        case "unreachable": return String(localized: "L'altro dispositivo non è raggiungibile")
        case "unsupported": return String(localized: "L'altro dispositivo usa una versione vecchia di DropLink che non supporta gli appunti condivisi")
        default:            return String(localized: "Operazione non riuscita")
        }
    }
}

/// Cartella condivisa con il core per i file di appunti (ricevuti e da inviare).
private func clipboardFolderURL() -> URL {
    FileManager.default.temporaryDirectory.appendingPathComponent("clipboard", isDirectory: true)
}

/// Scrive il PNG da inviare nella cartella degli appunti e ritorna il percorso.
private func writePendingPNG(_ png: Data) -> String? {
    let folder = clipboardFolderURL()
    try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    let url = folder.appendingPathComponent("\(UUID().uuidString).png")
    guard (try? png.write(to: url, options: .atomic)) != nil else { return nil }
    return url.path
}
