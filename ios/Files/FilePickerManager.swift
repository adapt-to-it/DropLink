// FilePickerManager.swift
// SwiftUI ViewModifier per la selezione file su iOS via fileImporter.
// La copia dalla sandbox security-scoped avviene off-main per non bloccare la UI.

import UniformTypeIdentifiers
import SwiftUI

// MARK: - SwiftUI ViewModifier per fileImporter

/// Wrapper SwiftUI per la selezione file (alternativa a UIDocumentPickerViewController).
///
/// La copia dei file dalla sandbox security-scoped (iCloud Drive, Files, ecc.)
/// avviene off-main su una queue dedicata: file grandi (video da centinaia
/// di MB) altrimenti bloccherebbero il main thread per diversi secondi,
/// ritardando l'apertura della share view di 5-6s.
/// Durante la copia `onStart(total)` viene invocato subito per permettere
/// alla UI di mostrare uno schermo di preparazione; `onProgress(i, total)`
/// dopo ogni file; `onPick(copies)` al termine.
struct FilePickerModifier: ViewModifier {
    @Binding var isPresented: Bool
    let onStart: (Int) -> Void
    let onProgress: (Int, Int) -> Void
    let onPick: ([URL]) -> Void
    let onInsufficientSpace: () -> Void

    private static let copyQueue = DispatchQueue(
        label: "it.mabba.DropLink.iOS.filePickerCopy",
        qos: .userInitiated
    )

    func body(content: Content) -> some View {
        content.fileImporter(
            isPresented: $isPresented,
            allowedContentTypes: [.item],
            allowsMultipleSelection: true
        ) { result in
            switch result {
            case .success(let urls):
                let total = urls.count
                guard total > 0 else { onPick([]); return }

                // Feedback immediato: UI può passare a stato "Preparazione…"
                onStart(total)

                // Acquisisci lo scope sul main (le URL sono security-scoped
                // e il token va creato dove SwiftUI ha consegnato le URL).
                // Un file già presente in locale resta dov'è: il core lo legge
                // in place finché dura la condivisione. Si copia solo quello
                // non ancora scaricato (es. iCloud).
                var picked: [URL] = []
                var toCopy: [URL] = []
                for url in urls {
                    guard url.startAccessingSecurityScopedResource() else { continue }
                    if FileManager.default.fileExists(atPath: url.path) {
                        ScopedAccess.hold(url)
                        picked.append(url)
                    } else {
                        toCopy.append(url)
                    }
                }

                Self.copyQueue.async {
                    let tmp = FileManager.default.temporaryDirectory
                    var copies = picked
                    var outOfSpace = false
                    for (i, url) in toCopy.enumerated() {
                        defer { url.stopAccessingSecurityScopedResource() }
                        let size = Int64((try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize) ?? 0)
                        guard DiskSpace.hasRoom(for: size) else { outOfSpace = true; continue }

                        let dest = tmp.appendingPathComponent(url.lastPathComponent)
                        do {
                            if FileManager.default.fileExists(atPath: dest.path) {
                                try FileManager.default.removeItem(at: dest)
                            }
                            try FileManager.default.copyItem(at: url, to: dest)
                            copies.append(dest)
                        } catch {
                            try? FileManager.default.removeItem(at: dest)
                            AppLogger.error(.filePicker, "Errore copia \(url.lastPathComponent): \(error)")
                        }
                        let idx = picked.count + i + 1
                        DispatchQueue.main.async { onProgress(idx, total) }
                    }
                    DispatchQueue.main.async {
                        if outOfSpace { onInsufficientSpace() }
                        onPick(copies)
                    }
                }

            case .failure(let error):
                AppLogger.error(.filePicker, "Errore: \(error)")
            }
        }
    }
}

extension View {
    /// Variante con hook di preparazione — UI può mostrare spinner mentre
    /// i file vengono copiati off-main dalla sandbox.
    func dropLinkFilePicker(
        isPresented: Binding<Bool>,
        onStart: @escaping (Int) -> Void = { _ in },
        onProgress: @escaping (Int, Int) -> Void = { _, _ in },
        onPick: @escaping ([URL]) -> Void,
        onInsufficientSpace: @escaping () -> Void = {}
    ) -> some View {
        modifier(FilePickerModifier(
            isPresented: isPresented,
            onStart: onStart,
            onProgress: onProgress,
            onPick: onPick,
            onInsufficientSpace: onInsufficientSpace
        ))
    }
}

// MARK: - Accesso agli originali e spazio libero

/// Accessi security-scoped tenuti aperti finché dura la condivisione:
/// il core legge i file originali senza copiarli. Solo main thread.
enum ScopedAccess {
    private static var held: [URL] = []

    static func hold(_ url: URL) { held.append(url) }

    static func releaseAll() {
        held.forEach { $0.stopAccessingSecurityScopedResource() }
        held.removeAll()
    }
}

enum DiskSpace {
    /// Margine che resta libero dopo una copia: sotto questa soglia iOS
    /// rallenta e le scritture iniziano a fallire.
    static let reserve: Int64 = 500 * 1024 * 1024

    static func hasRoom(for bytes: Int64) -> Bool {
        let values = try? FileManager.default.temporaryDirectory
            .resourceValues(forKeys: [.volumeAvailableCapacityForImportantUsageKey])
        guard let free = values?.volumeAvailableCapacityForImportantUsage else { return true }
        return free >= bytes + reserve
    }
}
