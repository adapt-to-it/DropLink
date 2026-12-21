//
//  WebBundleUpdater.swift
//  DropLinkiOS
//
//  Hot-update degli asset web/ serviti dal core Rust (WIN-04).
//  Manifest/download/hash/unzip/atomic-swap vivono nel core
//  (droplink_web_update_check_and_apply); qui restano solo:
//  1. trigger al cold start (SplashViewModel, fire-and-forget)
//  2. connectivity pre-check (NWPathMonitor one-shot, !isExpensive)
//  3. install_dir: Application Support/droplink — la stessa base dir
//     impostata da AppDelegate in DROPLINK_DATA_DIR, che CONTIENE
//     web-override/. Il nuovo bundle viene servito al PROSSIMO avvio
//     (resolve_web_assets_dir dà priorità a <data>/web-override/).
//
//  Tutta la logica è silenziosa: nessun dialog, nessuna UI. Errori loggati.
//

import Foundation
import Network

enum WebBundleUpdater {

    /// Entry point. Fire-and-forget: chiamare da Task.detached, non bloccante.
    static func checkAndApply() async {
        guard await hasInternet() else {
            AppLogger.info(.network, "WebBundle update skipped: no internet")
            return
        }

        // La FFI è bloccante (fino a ~35s di timeout rete) → queue background.
        let result: String = await withCheckedContinuation { continuation in
            DispatchQueue.global(qos: .utility).async {
                guard let ptr = droplink_web_update_check_and_apply(dataDir().path) else {
                    continuation.resume(returning: #"{"ok":false,"code":"ffi_null","message":"null result"}"#)
                    return
                }
                let json = String(cString: ptr)
                droplink_free_string(ptr)
                continuation.resume(returning: json)
            }
        }

        let obj = (try? JSONSerialization.jsonObject(with: Data(result.utf8))) as? [String: Any]
        if obj?["ok"] as? Bool == true {
            if obj?["updated"] as? Bool == true {
                AppLogger.info(.network, "WebBundle applied — will serve on next launch (\(result))")
            } else {
                AppLogger.info(.network, "WebBundle up-to-date (\(result))")
            }
        } else {
            AppLogger.warning(.network, "WebBundle update failed: \(result)")
        }
    }

    // MARK: - Connectivity

    /// Box atomico per la flag `resumed`: la closure NWPath e il timeout
    /// possono entrare in race su `DispatchQueue` concorrenti. NSLock evita
    /// la diagnostica Swift 6 sulla cattura mutabile concorrente.
    private final class AtomicFlag: @unchecked Sendable {
        private let lock = NSLock()
        private var _value: Bool = false
        func swapTrue() -> Bool {
            lock.lock(); defer { lock.unlock() }
            if _value { return true }
            _value = true
            return false
        }
    }

    private static func hasInternet() async -> Bool {
        await withCheckedContinuation { continuation in
            let monitor = NWPathMonitor()
            let queue = DispatchQueue(label: "it.mabba.DropLinkiOS.WebBundleUpdater.path")
            let resumed = AtomicFlag()
            monitor.pathUpdateHandler = { path in
                if resumed.swapTrue() { return }
                let ok = path.status == .satisfied && !path.isExpensive
                monitor.cancel()
                continuation.resume(returning: ok)
            }
            monitor.start(queue: queue)
            // Safety timeout: se non riceviamo update entro 2s, assumiamo no
            queue.asyncAfter(deadline: .now() + 2) {
                if resumed.swapTrue() { return }
                monitor.cancel()
                continuation.resume(returning: false)
            }
        }
    }

    // MARK: - Helpers

    /// Ritorna la stessa directory impostata da AppDelegate in DROPLINK_DATA_DIR
    /// (Application Support/droplink): è la base dir che contiene web-override/,
    /// passata al core come install_dir.
    private static func dataDir() -> URL {
        let appSupport = FileManager.default
            .urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        return appSupport.appendingPathComponent("droplink")
    }
}
