import SwiftUI

// MARK: - File Info Card
// Port fedele di share.jsx:71-107 (file preview card).
// GlassCard padding 14, icona 48×48 con badge estensione, nome display 15/600,
// meta mono "N file · size", chevron right.

struct FileInfoCard: View {
    let fileName: String
    let fileURL: URL?
    var fileCount: Int? = nil
    var totalBytes: Int64? = nil
    var onTap: (() -> Void)? = nil

    private var fileExtension: String {
        let raw = (fileURL?.pathExtension ?? "").uppercased()
        if !raw.isEmpty { return raw }
        // Fallback: se il nome è "Archivio (N file)" → ZIP
        if fileName.lowercased().contains("archivio") { return "ZIP" }
        return "FILE"
    }

    private var resolvedFileCount: Int? {
        if let c = fileCount { return c }
        // Parse "Archivio (N file)" quando il VM usa quel formato
        if let range = fileName.range(of: #"\((\d+) file"#, options: .regularExpression) {
            let match = fileName[range]
            let digits = match.filter { $0.isNumber }
            return Int(digits)
        }
        return nil
    }

    private var resolvedBytes: Int64? {
        if let b = totalBytes { return b }
        guard let url = fileURL else { return nil }
        return (try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize).flatMap { Int64($0) }
    }

    private var sizeString: String? {
        guard let b = resolvedBytes, b > 0 else { return nil }
        let f = ByteCountFormatter()
        f.countStyle = .file
        f.allowedUnits = [.useKB, .useMB, .useGB]
        return f.string(fromByteCount: b)
    }

    var body: some View {
        Button(action: { onTap?() }) {
            HStack(spacing: 12) {
                // Icona 48×48 con badge estensione
                ZStack(alignment: .bottomTrailing) {
                    ZStack {
                        RoundedRectangle(cornerRadius: 12, style: .continuous)
                            .fill(
                                LinearGradient(
                                    colors: [
                                        Color.white.opacity(0.06),
                                        Color.white.opacity(0.02)
                                    ],
                                    startPoint: .topLeading,
                                    endPoint: .bottomTrailing
                                )
                            )
                        RoundedRectangle(cornerRadius: 12, style: .continuous)
                            .strokeBorder(Color.white.opacity(0.08), lineWidth: 0.5)
                        Image(systemName: "doc")
                            .font(.system(size: 22, weight: .regular))
                            .foregroundColor(DLColor.accent)
                    }
                    .frame(width: 48, height: 48)

                    // Badge estensione (ZIP, PDF, PNG, …)
                    Text(fileExtension)
                        .font(DLFont.mono(8, weight: .bold))
                        .tracking(0.3)
                        .foregroundColor(Color(.displayP3, red: 0.04, green: 0.06, blue: 0.11, opacity: 1))
                        .padding(.horizontal, 5)
                        .padding(.vertical, 1)
                        .background(
                            RoundedRectangle(cornerRadius: 4, style: .continuous)
                                .fill(DLColor.accent)
                        )
                        .offset(x: 4, y: 4)
                }

                // Nome file + meta row
                VStack(alignment: .leading, spacing: 2) {
                    Text(fileName)
                        .font(DLFont.display(15, weight: .semibold))
                        .tracking(-0.2)
                        .foregroundColor(DLColor.text)
                        .lineLimit(1)
                        .truncationMode(.middle)

                    if resolvedFileCount != nil || sizeString != nil {
                        HStack(spacing: 6) {
                            if let count = resolvedFileCount {
                                Text("\(count) file")
                                    .font(DLFont.mono(10))
                                    .tracking(0.2)
                                    .foregroundColor(DLColor.textDim)
                            }
                            if resolvedFileCount != nil && sizeString != nil {
                                Text("·")
                                    .font(DLFont.mono(10))
                                    .foregroundColor(DLColor.textDim.opacity(0.4))
                            }
                            if let size = sizeString {
                                Text(size)
                                    .font(DLFont.mono(10))
                                    .tracking(0.2)
                                    .foregroundColor(DLColor.textDim)
                            }
                        }
                        .lineLimit(1)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .padding(14)
            .frame(maxWidth: .infinity)
        }
        .buttonStyle(.plain)
        .background(
            RoundedRectangle(cornerRadius: 16, style: .continuous)
                .fill(DLColor.cardFill)
        )
        .overlay(
            RoundedRectangle(cornerRadius: 16, style: .continuous)
                .strokeBorder(DLColor.hairline, lineWidth: 0.5)
        )
    }
}
