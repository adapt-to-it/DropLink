// ShareViewController.swift — Share Extension per DropLink iOS
// Copia i file condivisi nell'App Group PendingShares/ per l'app principale.
//
// Hardening (PR ios/fix/share-extension-handling):
//  - Fallback a loadDataRepresentation quando loadFileRepresentation non produce
//    un URL utilizzabile (capita su iPad con provider che non implementano fully
//    NSItemProviderReading via file URL — es. Foto in Split View).
//  - Probe più ampio di typeIdentifiers compresi public.* generici e
//    public.composite-content.
//  - Apertura host app robusta: ritardiamo completeRequest fino a 800ms per
//    dare a UIKit il tempo di propagare l'URL scheme (era 300ms, troppo poco
//    su iPad cold-start).
import UIKit
import UniformTypeIdentifiers

class ShareViewController: UIViewController {

    private let appGroupID = "group.it.mabba.DropLink"
    private var label: UILabel!

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = UIColor.systemBackground

        let stack = UIStackView()
        stack.axis = .vertical
        stack.spacing = 12
        stack.alignment = .center
        stack.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(stack)
        NSLayoutConstraint.activate([
            stack.centerXAnchor.constraint(equalTo: view.centerXAnchor),
            stack.centerYAnchor.constraint(equalTo: view.centerYAnchor),
        ])

        let indicator = UIActivityIndicatorView(style: .large)
        indicator.startAnimating()
        stack.addArrangedSubview(indicator)

        label = UILabel()
        label.text = String(localized: "Preparazione...")
        label.font = .systemFont(ofSize: 15, weight: .medium)
        label.textColor = .secondaryLabel
        stack.addArrangedSubview(label)

        // Piccolo ritardo per permettere alla UI di renderizzare
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) { [weak self] in
            self?.processItems()
        }
    }

    private func processItems() {
        guard let extensionItems = extensionContext?.inputItems as? [NSExtensionItem],
              !extensionItems.isEmpty else {
            AppLogger.info(.shareExt, "Nessun input item")
            showError(String(localized: "Nessun file ricevuto"))
            return
        }

        // Probe ampio di tipi accettati. L'ordine conta: tipi più specifici prima
        // (fileURL → image/movie → data generico). Su iPad alcuni share sheet
        // espongono solo public.data o public.composite-content.
        let acceptedTypes: [String] = [
            UTType.fileURL.identifier,
            UTType.image.identifier,
            UTType.movie.identifier,
            UTType.audio.identifier,
            UTType.pdf.identifier,
            UTType.text.identifier,
            UTType.url.identifier,
            UTType.data.identifier,
            "public.composite-content",
            "public.content",
            "public.item",
        ]

        var providers: [(NSItemProvider, String)] = []
        for item in extensionItems {
            for provider in item.attachments ?? [] {
                if let match = acceptedTypes.first(where: { provider.hasItemConformingToTypeIdentifier($0) }) {
                    providers.append((provider, match))
                } else {
                    AppLogger.warning(.shareExt, "Tipo non supportato: \(provider.registeredTypeIdentifiers.joined(separator: ", "))")
                }
            }
        }

        if providers.isEmpty {
            AppLogger.info(.shareExt, "Nessun provider compatibile trovato")
            showError(String(localized: "Tipo di file non supportato"))
            return
        }

        AppLogger.info(.shareExt, "Trovati \(providers.count) provider da processare")
        label.text = String(localized: "Copia file \(0)/\(providers.count)...")

        let total = providers.count
        var completed = 0
        var copiedCount = 0
        let lock = NSLock()

        let bumpProgress: (Bool) -> Void = { [weak self] copied in
            lock.lock()
            completed += 1
            if copied { copiedCount += 1 }
            let done = completed
            let copiedSnap = copiedCount
            lock.unlock()
            DispatchQueue.main.async {
                self?.label.text = String(localized: "Copia file \(done)/\(total)...")
                if done == total {
                    AppLogger.info(.shareExt, "Completato: \(copiedSnap)/\(total) file copiati")
                    self?.finishWithCount(copiedSnap)
                }
            }
        }

        for (provider, typeId) in providers {
            loadAndCopy(provider: provider, typeId: typeId, completion: bumpProgress)
        }
    }

    /// Tenta loadFileRepresentation; se fallisce o ritorna nil, fallback a
    /// loadDataRepresentation e scrive su disco. Necessario per iPad/Files
    /// provider che non sempre espongono un file URL.
    private func loadAndCopy(provider: NSItemProvider, typeId: String, completion: @escaping (Bool) -> Void) {
        provider.loadFileRepresentation(forTypeIdentifier: typeId) { [weak self] url, error in
            if let url, error == nil {
                AppLogger.info(.shareExt, "Ricevuto: \(url.lastPathComponent) (tipo: \(typeId))")
                let ok = self?.copyToPendingShares(url: url) ?? false
                completion(ok)
                return
            }
            if let error {
                AppLogger.warning(.shareExt, "loadFileRepresentation fallita (\(typeId)): \(error.localizedDescription) — tento fallback dataRepresentation")
            } else {
                AppLogger.warning(.shareExt, "loadFileRepresentation: URL nil (\(typeId)) — tento fallback dataRepresentation")
            }
            self?.fallbackLoadData(provider: provider, typeId: typeId, completion: completion)
        }
    }

    private func fallbackLoadData(provider: NSItemProvider, typeId: String, completion: @escaping (Bool) -> Void) {
        provider.loadDataRepresentation(forTypeIdentifier: typeId) { [weak self] data, error in
            guard let self else { completion(false); return }
            guard let data, error == nil else {
                AppLogger.error(.shareExt, "Fallback dataRepresentation fallito (\(typeId)): \(error?.localizedDescription ?? "nil data")")
                completion(false)
                return
            }
            // Suggerisci un'estensione plausibile dal typeId (es. public.jpeg → jpg).
            let ext: String = {
                if let ut = UTType(typeId), let pe = ut.preferredFilenameExtension { return pe }
                if typeId == "public.composite-content" { return "bin" }
                return "bin"
            }()
            let suggested = provider.suggestedName ?? "shared"
            let name: String = {
                if (suggested as NSString).pathExtension.isEmpty {
                    return "\(suggested).\(ext)"
                }
                return suggested
            }()
            let tmp = FileManager.default.temporaryDirectory
                .appendingPathComponent("\(Int(Date().timeIntervalSince1970 * 1000))_\(name)")
            do {
                try data.write(to: tmp, options: .atomic)
                AppLogger.info(.shareExt, "Fallback OK: \(tmp.lastPathComponent) (\(data.count) bytes)")
                completion(self.copyToPendingShares(url: tmp))
            } catch {
                AppLogger.error(.shareExt, "Fallback write fallito: \(error.localizedDescription)")
                completion(false)
            }
        }
    }

    /// Vero finché la pulizia "cartella → vuota" di questa invocazione è già
    /// stata effettuata. La extension istanzia un nuovo ShareViewController per
    /// ogni share, quindi il flag dura solo per la finestra di copia corrente.
    private var pendingDirCleared = false

    private func copyToPendingShares(url: URL) -> Bool {
        guard let containerURL = FileManager.default
            .containerURL(forSecurityApplicationGroupIdentifier: appGroupID) else {
            AppLogger.error(.shareExt, "App Group '\(appGroupID)' non trovato!")
            return false
        }

        let pendingDir = containerURL.appendingPathComponent("PendingShares")

        do {
            try FileManager.default.createDirectory(at: pendingDir, withIntermediateDirectories: true)

            // Una nuova share sostituisce qualsiasi residuo precedente: se l'app
            // host non ha consumato/pulito (crash, kill, share precedente abortita),
            // la coda non si gonfia. Idempotente: prima copia dell'invocazione
            // corrente svuota, le successive aggiungono.
            if !pendingDirCleared {
                if let existing = try? FileManager.default.contentsOfDirectory(at: pendingDir, includingPropertiesForKeys: nil) {
                    for item in existing { try? FileManager.default.removeItem(at: item) }
                }
                pendingDirCleared = true
            }

            let timestamp = Int(Date().timeIntervalSince1970 * 1000)
            let name = "\(timestamp)_\(url.lastPathComponent)"
            let dest = pendingDir.appendingPathComponent(name)

            try FileManager.default.copyItem(at: url, to: dest)
            AppLogger.info(.shareExt, "OK: \(name)")
            return true
        } catch {
            AppLogger.error(.shareExt, "Errore copia '\(url.lastPathComponent)': \(error.localizedDescription)")
            return false
        }
    }

    private func finishWithCount(_ count: Int) {
        if count > 0 {
            label.text = String(localized: "\(count) file pronti!")
            // Apri DropLink via URL scheme per processare i file
            openContainingApp()
            // Ritardiamo completeRequest a 800ms (era 300): su iPad cold-start
            // l'apertura via open(url:) può richiedere ~500ms — chiudere prima
            // fa perdere l'URL al sistema.
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.8) { [weak self] in
                self?.extensionContext?.completeRequest(returningItems: nil)
            }
        } else {
            showError(String(localized: "Impossibile copiare i file"))
        }
    }

    private func openContainingApp() {
        guard let url = URL(string: "droplink://share-pending") else { return }
        // Le share extension non possono usare UIApplication.shared.open() direttamente.
        // 1) Responder chain: cerca UIApplication risalendo (path documentato).
        var responder: UIResponder? = self as UIResponder
        while responder != nil {
            if let application = responder as? UIApplication {
                application.open(url, options: [:], completionHandler: nil)
                return
            }
            responder = responder?.next
        }
        // 2) Fallback selector openURL: su iOS 16+ è ancora disponibile in alcune
        //    versioni dell'extension host. Tentativo best-effort.
        let selector = sel_registerName("openURL:")
        var current: UIResponder? = self
        while let r = current {
            if r.responds(to: selector) {
                r.perform(selector, with: url)
                return
            }
            current = r.next
        }
        // 3) Ultimo fallback: l'app sarà aperta manualmente dall'utente. I file
        //    sono già in PendingShares — applicationDidBecomeActive li intercetta.
        AppLogger.warning(.shareExt, "openContainingApp: impossibile invocare apertura URL — l'app processerà i file al prossimo foreground")
    }

    private func showError(_ message: String) {
        label.text = message
        DispatchQueue.main.asyncAfter(deadline: .now() + 2.0) { [weak self] in
            self?.extensionContext?.cancelRequest(withError: NSError(
                domain: "it.mabba.DropLink.ShareExtension",
                code: 1,
                userInfo: [NSLocalizedDescriptionKey: message]
            ))
        }
    }
}
