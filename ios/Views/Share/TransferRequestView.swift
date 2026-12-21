import SwiftUI

// MARK: - Transfer Request Incoming (modale accept/reject)
// Port fedele a flows.jsx:240-289 (TransferRequestSheet):
//   header: icona laptop 48×48 tinted accent + nome 15/bold + "vuole inviarti N file" mono 10.5
//   card meta: bg rgba(0,0,0,0.25), 3 righe key→value mono (DIMENSIONE/TIPI/E2E TLS 1.3 ✓)
//   bottoni: Rifiuta ghost rossa / Accetta gradient accent

struct TransferRequestView: View {
    let request: TransferRequestInfo
    let onAccept: () -> Void
    let onReject: () -> Void

    @Environment(\.dismiss) private var dismiss

    private var totalBytes: UInt64 {
        request.files.reduce(UInt64(0)) { $0 + $1.size }
    }

    private var typesSummary: String {
        let exts = Set(request.files.compactMap { file -> String? in
            let name = file.name
            guard let dot = name.lastIndex(of: "."), dot < name.index(before: name.endIndex) else {
                return nil
            }
            return String(name[name.index(after: dot)...]).uppercased()
        })
        if exts.isEmpty { return "—" }
        return exts.sorted().joined(separator: ", ")
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            // Header con titolo + close
            HStack(spacing: 12) {
                Text("Richiesta trasferimento")
                    .font(DLFont.display(17, weight: .semibold))
                    .foregroundStyle(DLColor.text)
                Spacer()
                Button {
                    onReject()
                    dismiss()
                } label: {
                    ZStack {
                        RoundedRectangle(cornerRadius: 10, style: .continuous)
                            .fill(Color.white.opacity(0.04))
                        DLIcon.x.view(size: 14, color: DLColor.textDim, stroke: 1.8)
                    }
                    .frame(width: 30, height: 30)
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Chiudi")
            }

            // Peer header
            HStack(spacing: 12) {
                ZStack {
                    RoundedRectangle(cornerRadius: 14, style: .continuous)
                        .fill(DLColor.accent.opacity(0.16))
                    RoundedRectangle(cornerRadius: 14, style: .continuous)
                        .strokeBorder(DLColor.accent.opacity(0.25), lineWidth: 0.5)
                    DLIcon.laptop.view(size: 22, color: DLColor.accent, stroke: 1.8)
                }
                .frame(width: 48, height: 48)

                VStack(alignment: .leading, spacing: 2) {
                    Text(request.senderName)
                        .font(DLFont.display(15, weight: .bold))
                        .foregroundStyle(DLColor.text)
                        .lineLimit(1)
                        .truncationMode(.tail)
                    Text("vuole inviarti \(request.files.count) file")
                        .font(DLFont.mono(10.5))
                        .tracking(0.2)
                        .foregroundStyle(DLColor.textDim)
                }
                Spacer()
            }

            // Card meta
            VStack(spacing: 8) {
                metaRow(key: String(localized: "DIMENSIONE"), value: FormatHelpers.fileSize(totalBytes))
                metaRow(key: String(localized: "TIPI"), value: typesSummary)
                metaRow(
                    key: "E2E",
                    value: "TLS 1.3 ✓",
                    valueColor: DLColor.ok
                )
            }
            .padding(12)
            .frame(maxWidth: .infinity)
            .background(
                RoundedRectangle(cornerRadius: 12, style: .continuous)
                    .fill(Color.black.opacity(0.25))
            )
            .overlay(
                RoundedRectangle(cornerRadius: 12, style: .continuous)
                    .strokeBorder(Color.white.opacity(0.05), lineWidth: 0.5)
            )

            // Azioni
            HStack(spacing: 10) {
                Button(action: {
                    onReject()
                    dismiss()
                }) {
                    Text("Rifiuta")
                        .font(DLFont.display(15, weight: .semibold))
                        .foregroundStyle(DLColor.danger)
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 14)
                        .background(
                            RoundedRectangle(cornerRadius: 14, style: .continuous)
                                .fill(DLColor.danger.opacity(0.10))
                        )
                        .overlay(
                            RoundedRectangle(cornerRadius: 14, style: .continuous)
                                .strokeBorder(DLColor.danger.opacity(0.35), lineWidth: 0.8)
                        )
                }
                .buttonStyle(.plain)

                Button(action: {
                    onAccept()
                    dismiss()
                }) {
                    Text("Accetta")
                        .font(DLFont.display(15, weight: .semibold))
                        .foregroundStyle(.white)
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 14)
                        .background(
                            RoundedRectangle(cornerRadius: 14, style: .continuous)
                                .fill(DLColor.accentGradient)
                        )
                        .shadow(color: DLColor.accent.opacity(0.45), radius: 14, y: 6)
                }
                .buttonStyle(.plain)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    // MARK: - Meta Row

    @ViewBuilder
    private func metaRow(key: String, value: String, valueColor: Color = DLColor.text) -> some View {
        HStack {
            Text(key)
                .font(DLFont.mono(10))
                .tracking(1.0)
                .foregroundStyle(DLColor.textDim)
            Spacer()
            Text(value)
                .font(DLFont.mono(12))
                .foregroundStyle(valueColor)
        }
    }
}
