// ShareIntentView.swift — Schermata-ponte mostrata quando l'app è aperta dalla
// Share Extension. Equivalente iOS di ShareIntentScreen (Android, PR #71).
//
// Riassunto file presenti in PendingShares + due percorsi:
//  1) "Condividi direttamente" → entra nel flow share standard (ShareActive)
//  2) Tap su un peer nella lista → invio diretto AirDrop-style
//
// Il back/dismiss scarta gli URI pendenti (cleanPendingShares) per evitare di
// rimanere in loop di rilevazione.
import SwiftUI
import UniformTypeIdentifiers

struct ShareIntentView: View {
    @ObservedObject var vm: ContentViewModel
    @ObservedObject private var repo = PendingShareRepository.shared

    var body: some View {
        ScrollView {
            VStack(spacing: 16) {
                fileSummaryCard
                directShareCard
                peersSection
                Spacer(minLength: 24)
            }
            .padding(.horizontal, 16)
            .padding(.top, 8)
        }
        .onAppear {
            // Refresh idempotente: copre il caso cold-start in cui ShareIntent
            // viene presentata prima che AppDelegate posti la notifica.
            repo.refresh()
            if repo.pendingURLs.isEmpty {
                // Nessun file: rientra in home (può capitare se l'utente fa back
                // dopo aver già inviato e i file sono stati consumati).
                vm.dismissShareIntent()
                return
            }
            // Forza rescan peer: NWBrowser, dopo lo splash, può non riemettere
            // .added per peer che si avviano dopo. Senza questo l'utente vede
            // la lista vuota anche quando i peer ci sono.
            vm.rescanPeersForShareIntent()
        }
    }

    // MARK: - File summary

    private var fileSummaryCard: some View {
        let urls = repo.pendingURLs
        let totalBytes = urls.reduce(into: Int64(0)) { acc, url in
            acc += (try? FileManager.default.attributesOfItem(atPath: url.path)[.size] as? Int64) ?? 0
        }
        let firstName = urls.first?.lastPathComponent ?? ""
        let title: String = urls.count == 1
            ? firstName
            : String(localized: "\(urls.count) file pronti per la condivisione")
        return FileInfoCard(
            fileName: title,
            fileURL: urls.first,
            fileCount: urls.count > 1 ? urls.count : nil,
            totalBytes: totalBytes > 0 ? totalBytes : nil
        )
    }

    // MARK: - Direct share card ("Condividi direttamente")

    private var directShareCard: some View {
        Button(action: { vm.startShareFromPending() }) {
            HStack(spacing: 12) {
                ZStack {
                    RoundedRectangle(cornerRadius: DLRadius.md, style: .continuous)
                        .fill(DLColor.accent.opacity(0.14))
                    DLIcon.send.view(size: 20, color: DLColor.accent, stroke: 1.7)
                }
                .frame(width: 42, height: 42)

                VStack(alignment: .leading, spacing: 2) {
                    Text("Condividi direttamente")
                        .font(DLFont.display(14, weight: .semibold))
                        .foregroundStyle(DLColor.text)
                    Text("Crea link · QR · password")
                        .font(DLFont.mono(10.5))
                        .tracking(0.2)
                        .foregroundStyle(DLColor.textDim)
                }
                .frame(maxWidth: .infinity, alignment: .leading)

                DLIcon.chevronRight.view(size: 16, color: DLColor.textDim, stroke: 1.8)
            }
            .padding(14)
            .background(
                RoundedRectangle(cornerRadius: 16, style: .continuous)
                    .fill(Color.white.opacity(0.04))
            )
            .overlay(
                RoundedRectangle(cornerRadius: 16, style: .continuous)
                    .strokeBorder(Color.white.opacity(0.10), lineWidth: 0.5)
            )
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    // MARK: - Peers list ("Invia a un dispositivo vicino")

    private var peersSection: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("Invia a un dispositivo vicino")
                .font(DLFont.display(12, weight: .semibold))
                .tracking(0.6)
                .foregroundStyle(DLColor.textDim)
                .padding(.leading, 4)

            if vm.discoveredDevices.isEmpty {
                emptyPeersPlaceholder
            } else {
                VStack(spacing: 10) {
                    ForEach(vm.discoveredDevices, id: \.id) { peer in
                        peerRow(peer)
                    }
                }
            }
        }
    }

    private var emptyPeersPlaceholder: some View {
        HStack(spacing: 10) {
            DLIcon.search.view(size: 16, color: DLColor.textDim, stroke: 1.7)
            Text("Nessun dispositivo trovato — la ricerca continua")
                .font(DLFont.display(12))
                .foregroundStyle(DLColor.textDim)
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 18)
    }

    private func peerRow(_ peer: DiscoveryManager.DropLinkPeer) -> some View {
        let isTappable = peer.isResolved && !peer.isBusy
        return Button {
            guard isTappable else { return }
            HapticManager.impact(.medium)
            vm.sendPendingTo(peer: peer)
        } label: {
            HStack(spacing: 12) {
                ZStack {
                    RoundedRectangle(cornerRadius: DLRadius.md, style: .continuous)
                        .fill(DLColor.accent.opacity(0.14))
                    iconForPlatform(peer.platform).view(size: 20, color: DLColor.accent, stroke: 1.7)
                }
                .frame(width: 42, height: 42)

                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: 8) {
                        Text(peer.displayName.isEmpty ? peer.name : peer.displayName)
                            .font(DLFont.display(14, weight: .semibold))
                            .foregroundStyle(DLColor.text)
                            .lineLimit(1)
                            .truncationMode(.tail)
                        StatusChip(
                            text: peer.isBusy ? "BUSY" : "ONLINE",
                            color: peer.isBusy ? DLColor.warn : DLColor.ok
                        )
                        .layoutPriority(1)
                    }
                    Text(peerMeta(peer))
                        .font(DLFont.mono(10.5))
                        .tracking(0.2)
                        .foregroundStyle(DLColor.textDim)
                        .lineLimit(1)
                }
                .frame(maxWidth: .infinity, alignment: .leading)

                ZStack {
                    RoundedRectangle(cornerRadius: 12, style: .continuous)
                        .fill(DLColor.accentGradient)
                    DLIcon.send.view(size: 16, color: .white, stroke: 2)
                }
                .frame(width: 38, height: 38)
                .shadow(color: DLColor.accent.opacity(0.5), radius: 8, y: 3)
                .opacity(isTappable ? 1 : 0.4)
            }
            .padding(14)
            .background(
                RoundedRectangle(cornerRadius: 16, style: .continuous)
                    .fill(Color.white.opacity(0.04))
            )
            .overlay(
                RoundedRectangle(cornerRadius: 16, style: .continuous)
                    .strokeBorder(Color.white.opacity(0.10), lineWidth: 0.5)
            )
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(!isTappable)
        .opacity(isTappable ? 1 : 0.6)
    }

    private func peerMeta(_ peer: DiscoveryManager.DropLinkPeer) -> String {
        let plat = peer.platform.isEmpty ? "—" : peer.platform
        let where_ = peer.ip.isEmpty ? String(localized: "in attesa") : peer.ip
        return "\(plat) · \(where_)"
    }

    private func iconForPlatform(_ p: String) -> DLIcon {
        switch p.lowercased() {
        case "macos", "mac":   return .laptop
        case "windows":        return .desktop
        case "ipad":           return .tablet
        case "ios", "iphone":  return .phone
        case "android":        return .phone
        default:               return .phone
        }
    }
}
