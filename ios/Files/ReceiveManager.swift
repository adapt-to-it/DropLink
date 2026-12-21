// ReceiveManager.swift
// Gestisce la ricezione file su iOS.
// I file ricevuti vengono salvati in Documents/ (visibile in Files.app).

import Foundation

@MainActor
final class ReceiveManager: ObservableObject {

    /// Cartella dove i file ricevuti vengono salvati (visibile in Files.app).
    static var documentsURL: URL {
        FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0]
    }

    /// Abilita la ricezione passando il path Documents/ al core Rust.
    func enableReceiving(completion: @escaping (Bool) -> Void) {
        let savePath = Self.documentsURL.path
        CoreManager.shared.enableReceiving(savePath: savePath) { ok in
            if ok {
                AppLogger.info(.receive, "Receiving enabled, savePath: \(savePath)")
                // Previeni sleep durante ricezione
                CoreManager.shared.disableIdleTimer()
            }
            completion(ok)
        }
    }

    /// Disabilita la ricezione.
    func disableReceiving(completion: @escaping () -> Void) {
        CoreManager.shared.disableReceiving {
            CoreManager.shared.enableIdleTimer()
            completion()
        }
    }
}
