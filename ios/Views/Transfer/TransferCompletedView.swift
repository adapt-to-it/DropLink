// TransferCompletedView.swift (iOS)
// Port fedele a states.jsx:150-228 (CompleteScreen).
// Legge solo la sessione finita dal core (`transfer_session_state`).
import SwiftUI

struct TransferCompletedView: View {
    let session: TransferSession
    let receivedFiles: [ReceivedFileInfo]
    let onDismiss: () -> Void

    @State private var previewURL: URL? = nil

    var body: some View {
        let succeeded = session.outcome == "completed"
        let cancelled = session.outcome == "cancelled"
        let partial = session.outcome == "partial"
        let statusColor: Color = succeeded ? DLColor.ok : (cancelled ? DLColor.warn : (partial ? DLColor.warn : DLColor.danger))
        let statusIcon: DLIcon = succeeded || partial ? .check : .x
        let receiving = session.direction == "receiving"

        ScrollView {
            VStack(spacing: 14) {
                heroCard(color: statusColor,
                         icon: statusIcon,
                         title: headline(succeeded: succeeded, cancelled: cancelled, partial: partial),
                         subtitle: summaryLine(succeeded: succeeded, partial: partial))

                statsGrid()

                peerCard(color: succeeded ? DLColor.ok : statusColor)

                // Card "FILE RICEVUTI" solo lato receiver: lato sender
                // l'utente ha già il file in locale, e mostrare i file
                // ricevuti in passato (cumulati in `receivedFiles` da
                // transfer precedenti) sarebbe fuorviante.
                if succeeded, receiving, !receivedFiles.isEmpty {
                    filesListCard
                }

                actionsRow
            }
            .padding(.horizontal, 16)
            .padding(.top, 8)
            .padding(.bottom, 24)
        }
        .onAppear {
            if succeeded { HapticManager.notify(.success) }
            else if cancelled { HapticManager.notify(.warning) }
            else { HapticManager.notify(.error) }
        }
        .fullScreenCover(item: Binding(
            get: { previewURL.map(IdentifiableURL.init) },
            set: { previewURL = $0?.url }
        )) { wrapped in
            QuickLookPreview(url: wrapped.url, onDismiss: { previewURL = nil })
                .ignoresSafeArea()
        }
    }

    // MARK: - Hero Card

    private func heroCard(color: Color, icon: DLIcon, title: String, subtitle: String) -> some View {
        GlassCard(padding: 24) {
            VStack(spacing: 14) {
                SuccessHalo(color: color, icon: icon)
                    .padding(.top, 6)
                VStack(spacing: 6) {
                    Text(title)
                        .font(DLFont.display(26, weight: .bold))
                        .tracking(-0.5)
                        .foregroundStyle(DLColor.text)
                        .multilineTextAlignment(.center)
                    Text(subtitle)
                        .font(DLFont.display(13.5))
                        .foregroundStyle(DLColor.textDim)
                        .multilineTextAlignment(.center)
                        .lineSpacing(2)
                }
            }
            .frame(maxWidth: .infinity)
            .padding(.bottom, 2)
        }
    }

    // MARK: - Stats Grid

    private func statsGrid() -> some View {
        HStack(spacing: 8) {
            StatCell(label: String(localized: "FILE"), value: "\(session.filesDone)")
            StatCell(label: String(localized: "VELOCITÀ"),
                     value: session.avgSpeedBps > 0 ? FormatHelpers.speed(session.avgSpeedBps) : "—")
            StatCell(label: String(localized: "TEMPO"), value: FormatHelpers.eta(UInt64(session.elapsedSecs)))
        }
    }

    // MARK: - Peer Card

    private func peerCard(color: Color) -> some View {
        GlassCard(padding: 14) {
            HStack(spacing: 12) {
                ZStack {
                    RoundedRectangle(cornerRadius: 12, style: .continuous)
                        .fill(color.opacity(0.16))
                    RoundedRectangle(cornerRadius: 12, style: .continuous)
                        .strokeBorder(color.opacity(0.28), lineWidth: 0.5)
                    DLIcon.laptop.view(size: 20, color: color, stroke: 1.8)
                }
                .frame(width: 42, height: 42)

                VStack(alignment: .leading, spacing: 2) {
                    Text(peerCardTitle())
                        .font(DLFont.display(14, weight: .semibold))
                        .foregroundStyle(DLColor.text)
                        .lineLimit(1)
                    Text(deliveredLine())
                        .font(DLFont.mono(10.5))
                        .foregroundStyle(DLColor.textDim)
                }

                Spacer(minLength: 0)

                if session.outcome == "completed" {
                    DLIcon.check.view(size: 18, color: color, stroke: 2.5)
                } else {
                    networkBadge(session.network)
                }
            }
        }
    }

    // MARK: - Files List

    private var filesListCard: some View {
        GlassCard {
            VStack(alignment: .leading, spacing: 8) {
                SectionHeaderDL(icon: .file, label: String(localized: "FILE RICEVUTI"))
                ForEach(receivedFiles) { file in
                    fileRow(file)
                }
            }
        }
    }

    private func fileRow(_ file: ReceivedFileInfo) -> some View {
        HStack(spacing: 10) {
            DLIcon.file.view(size: 14, color: DLColor.textDim, stroke: 1.7)
            VStack(alignment: .leading, spacing: 2) {
                Text(file.name)
                    .font(DLFont.mono(12))
                    .foregroundStyle(DLColor.text)
                    .lineLimit(1)
                    .truncationMode(.middle)
                Text(FormatHelpers.fileSize(file.size))
                    .font(DLFont.mono(10.5))
                    .foregroundStyle(DLColor.textDim)
            }
            Spacer(minLength: 8)

            if let path = file.path {
                let url = URL(fileURLWithPath: path)
                Button(action: {
                    HapticManager.impact(.light)
                    previewURL = url
                }) {
                    HStack(spacing: 4) {
                        DLIcon.externalLink.view(size: 12, color: DLColor.accent, stroke: 1.9)
                        Text("Apri")
                            .font(DLFont.mono(10.5, weight: .semibold))
                            .foregroundStyle(DLColor.accent)
                    }
                    .padding(.horizontal, 10)
                    .padding(.vertical, 6)
                    .background(
                        RoundedRectangle(cornerRadius: 8, style: .continuous)
                            .fill(DLColor.accent.opacity(0.12))
                    )
                    .overlay(
                        RoundedRectangle(cornerRadius: 8, style: .continuous)
                            .strokeBorder(DLColor.accent.opacity(0.30), lineWidth: 0.5)
                    )
                }
                .buttonStyle(.plain)

                Button(action: {
                    HapticManager.impact(.light)
                    presentActivitySheet([url])
                }) {
                    DLIcon.share.view(size: 14, color: DLColor.textDim, stroke: 1.8)
                        .padding(6)
                }
                .buttonStyle(.plain)
            }
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 8)
        .background(
            RoundedRectangle(cornerRadius: 10, style: .continuous)
                .fill(Color.black.opacity(0.25))
        )
        .overlay(
            RoundedRectangle(cornerRadius: 10, style: .continuous)
                .strokeBorder(Color.white.opacity(0.04), lineWidth: 0.5)
        )
    }

    // MARK: - Actions

    private var actionsRow: some View {
        DLPrimaryButton(title: String(localized: "Fatto"), icon: .check, action: onDismiss)
            .padding(.top, 4)
    }

    // MARK: - Labels

    private func headline(succeeded: Bool, cancelled: Bool, partial: Bool) -> String {
        if cancelled { return String(localized: "Trasferimento annullato") }
        if partial { return String(localized: "Trasferimento completato") }
        if !succeeded { return String(localized: "Trasferimento fallito") }
        return String(localized: "Trasferimento completato")
    }

    private func summaryLine(succeeded: Bool, partial: Bool) -> String {
        // Con 0 file consegnati (annullato) i byte sono scartati: niente «consegnati».
        if partial || session.filesDone == 0 {
            return String(format: String(localized: "%lld di %lld file trasferiti"), Int(session.filesDone), Int(session.filesTotal))
        }
        let filesText = String(localized: "\(session.filesDone) file")
        let bytesText = FormatHelpers.fileSize(session.bytes)
        let elapsed = session.elapsedSecs
        if elapsed > 0 {
            return String(format: String(localized: "%@ · %@ consegnati in %@"), filesText, bytesText, FormatHelpers.eta(UInt64(elapsed)))
        }
        return String(format: String(localized: "%@ · %@ consegnati"), filesText, bytesText)
    }

    private func peerCardTitle() -> String {
        switch session.network {
        case "lan":
            return session.peerName.isEmpty ? (session.direction == "receiving" ? String(localized: "Mittente") : String(localized: "Destinatario")) : session.peerName
        case "p2p":
            return "P2P"
        case "relay":
            return "Relay"
        default:
            if !session.peerName.isEmpty { return session.peerName }
            return "Browser"
        }
    }

    private func deliveredLine() -> String {
        let time = DateFormatter.localizedString(from: Date(), dateStyle: .none, timeStyle: .short)
        switch session.outcome {
        case "completed": return String(format: String(localized: "Consegnato · %@"), time)
        case "cancelled": return String(format: String(localized: "Annullato · %@"), time)
        default: return String(format: String(localized: "Errore · %@"), time)
        }
    }

    private func networkBadge(_ network: String) -> some View {
        let (text, color): (String, Color) = {
            switch network {
            case "lan": return ("LAN", DLColor.ok)
            case "p2p": return ("P2P", DLColor.ok)
            case "relay": return ("RELAY", DLColor.warn)
            default: return ("—", DLColor.textDim)
            }
        }()
        return StatusChip(text: text, color: color, withDot: false)
    }
}

// MARK: - Helpers

/// Wrapper Identifiable per usare un `URL` con `.fullScreenCover(item:)`.
private struct IdentifiableURL: Identifiable {
    let url: URL
    var id: String { url.path }
}

// MARK: - Success Halo (ring + inner glow)

private struct SuccessHalo: View {
    let color: Color
    let icon: DLIcon
    @State private var glow = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        ZStack {
            Circle()
                .fill(LinearGradient(
                    colors: [color.opacity(0.30), color.opacity(0.15)],
                    startPoint: .topLeading, endPoint: .bottomTrailing))
            Circle().strokeBorder(color.opacity(0.45), lineWidth: 0.5)
            icon.view(size: 44, color: color, stroke: 3)
        }
        .frame(width: 96, height: 96)
        .shadow(color: color.opacity(glow ? 0.55 : 0.35), radius: glow ? 22 : 14)
        .onAppear {
            guard !reduceMotion else { return }
            withAnimation(.easeInOut(duration: 1.6).repeatForever(autoreverses: true)) {
                glow = true
            }
        }
    }
}
