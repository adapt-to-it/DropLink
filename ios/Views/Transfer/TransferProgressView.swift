// TransferProgressView.swift (iOS)
// Port fedele a states.jsx:25-135 (TransferScreen).
// Legge solo `transferSession` dal core: nessuna somma o velocità calcolata qui.
import SwiftUI

struct TransferProgressView: View {
    let session: TransferSession?
    let fileURL: URL?
    let receivedFiles: [ReceivedFileInfo]
    let onCancel: () -> Void
    let onDismiss: () -> Void

    private var isReceiving: Bool {
        session?.direction == "receiving"
    }

    var body: some View {
        VStack(spacing: 12) {
            activeView
        }
        .frame(maxHeight: .infinity, alignment: .top)
    }

    // MARK: - Active Transfer View

    private var activeView: some View {
        ScrollView {
            VStack(spacing: 14) {
                mainProgressCard
                if let s = session {
                    peerCard(s)
                    fileCard(s)
                }
                cancelButton
            }
            .padding(.horizontal, 16)
            .padding(.top, 8)
            .padding(.bottom, 24)
        }
    }

    // MARK: - Main Card (header + ring + stats)

    private var mainProgressCard: some View {
        GlassCard(padding: 22) {
            VStack(spacing: 14) {
                cardHeader

                ringBlock(session)
                if let s = session {
                    statsGrid(s)
                }
            }
        }
    }

    private var cardHeader: some View {
        HStack(spacing: 10) {
            LiveDot(color: DLColor.accent, size: 6)
            Text(isReceiving ? String(localized: "RICEZIONE IN CORSO") : String(localized: "INVIO IN CORSO"))
                .font(DLFont.mono(10.5, weight: .bold))
                .tracking(1.6)
                .foregroundStyle(DLColor.text)

            Spacer()
        }
    }

    private func ringBlock(_ s: TransferSession?) -> some View {
        let pct = percentage(s)
        let bytesLabel = bytesLine(s)
        let unknown = s.map { $0.totalBytes == 0 } ?? true

        return ZStack {
            ProgressRing(value: pct, size: 180, stroke: 7)
            VStack(spacing: 2) {
                HStack(alignment: .firstTextBaseline, spacing: 0) {
                    AnimatedNumber(value: pct,
                                   font: DLFont.mono(46, weight: .bold),
                                   color: DLColor.text)
                    Text(unknown ? "" : "%")
                        .font(DLFont.mono(22, weight: .bold))
                        .foregroundStyle(DLColor.textDim)
                }
                Text(bytesLabel)
                    .font(DLFont.mono(11))
                    .tracking(0.8)
                    .foregroundStyle(DLColor.textDim)
            }
        }
        .padding(.vertical, 4)
    }

    private func statsGrid(_ s: TransferSession) -> some View {
        HStack(spacing: 8) {
            StatCell(label: String(localized: "VELOCITÀ"),
                     value: s.speedBps > 0 ? FormatHelpers.speed(s.speedBps) : "—")
            // eta_secs = 0 significa sconosciuto
            StatCell(label: String(localized: "RIMANENTE"),
                     value: s.etaSecs > 0 ? FormatHelpers.eta(s.etaSecs) : "—")
        }
    }

    // MARK: - Peer Card

    private func peerCard(_ s: TransferSession) -> some View {
        GlassCard(padding: 14) {
            HStack(spacing: 12) {
                ZStack {
                    RoundedRectangle(cornerRadius: 12, style: .continuous)
                        .fill(DLColor.accent.opacity(0.14))
                    RoundedRectangle(cornerRadius: 12, style: .continuous)
                        .strokeBorder(DLColor.accent.opacity(0.22), lineWidth: 0.5)
                    DLIcon.laptop.view(size: 20, color: DLColor.accent, stroke: 1.7)
                }
                .frame(width: 42, height: 42)

                VStack(alignment: .leading, spacing: 2) {
                    Text(s.peerName.isEmpty ? (isReceiving ? String(localized: "Mittente") : String(localized: "Destinatario")) : s.peerName)
                        .font(DLFont.display(14, weight: .semibold))
                        .foregroundStyle(DLColor.text)
                        .lineLimit(1)
                    Text(networkSubtitle(s))
                        .font(DLFont.mono(10.5))
                        .tracking(0.2)
                        .foregroundStyle(DLColor.textDim)
                }

                Spacer(minLength: 0)

                directionBadge
            }
        }
    }

    private var directionBadge: some View {
        let text = isReceiving ? String(localized: "INVIA") : String(localized: "RICEVE")
        return Text(text)
            .font(DLFont.mono(9.5, weight: .bold))
            .tracking(0.5)
            .foregroundStyle(DLColor.ok)
            .padding(.horizontal, 8)
            .padding(.vertical, 3)
            .background(
                RoundedRectangle(cornerRadius: 6, style: .continuous)
                    .fill(DLColor.ok.opacity(0.16))
            )
    }

    // MARK: - File Card

    private func fileCard(_ s: TransferSession) -> some View {
        GlassCard(padding: 14) {
            HStack(spacing: 10) {
                DLIcon.file.view(size: 16, color: DLColor.textDim, stroke: 1.7)

                VStack(alignment: .leading, spacing: 2) {
                    Text(s.filename)
                        .font(DLFont.mono(12))
                        .foregroundStyle(DLColor.text)
                        .lineLimit(1)
                        .truncationMode(.middle)

                    if s.filesTotal > 1 {
                        Text("\(s.filesDone)/\(s.filesTotal) FILE")
                            .font(DLFont.mono(10))
                            .tracking(0.3)
                            .foregroundStyle(DLColor.textDim)
                    }
                }

                Spacer(minLength: 0)

                Text(FormatHelpers.fileSize(s.totalBytes))
                    .font(DLFont.mono(10))
                    .tracking(0.5)
                    .foregroundStyle(DLColor.textDim)
            }
        }
    }

    // MARK: - Cancel Button

    private var cancelButton: some View {
        Button(action: {
            HapticManager.impact(.heavy)
            onCancel()
        }) {
            HStack(spacing: 8) {
                DLIcon.x.view(size: 14, color: DLColor.danger, stroke: 2)
                Text("Annulla trasferimento")
                    .font(DLFont.display(14, weight: .semibold))
                    .foregroundStyle(DLColor.danger)
            }
            .frame(maxWidth: .infinity)
            .padding(.vertical, 14)
            .background(
                RoundedRectangle(cornerRadius: 14, style: .continuous)
                    .fill(DLColor.danger.opacity(0.08))
            )
            .overlay(
                RoundedRectangle(cornerRadius: 14, style: .continuous)
                    .strokeBorder(DLColor.danger.opacity(0.2), lineWidth: 0.5)
            )
        }
        .buttonStyle(.plain)
        .padding(.top, 2)
    }

    // MARK: - Helpers

    private func percentage(_ s: TransferSession?) -> Double {
        guard let s, s.totalBytes > 0 else { return 0 }
        return min(max(Double(s.bytes) / Double(s.totalBytes) * 100.0, 0), 100)
    }

    private func bytesLine(_ s: TransferSession?) -> String {
        guard let s else { return "—" }
        if s.totalBytes == 0 { return FormatHelpers.fileSize(s.bytes) }
        return "\(FormatHelpers.fileSize(s.bytes)) / \(FormatHelpers.fileSize(s.totalBytes))"
    }

    private func networkSubtitle(_ s: TransferSession) -> String {
        switch s.network {
        case "lan": return String(localized: "Rete locale")
        case "p2p": return String(localized: "P2P diretto")
        case "relay": return String(localized: "Via relay")
        default: return isReceiving ? String(localized: "In ricezione") : String(localized: "In invio")
        }
    }
}
