// ReceiveContainerView.swift (iOS)
import SwiftUI

struct ReceiveContainerView: View {
    @ObservedObject var vm: ContentViewModel
    @Binding var showReceiveInfoPopover: Bool
    @Binding var showReceivePasswordText: Bool
    @Binding var receiveLinkCopied: Bool

    var body: some View {
        ScrollView {
            VStack(spacing: DLSpace.stackGap) {
                ShareModeCardDL(
                    title: String(localized: "RETE LOCALE"),
                    icon: .wifi,
                    isExpanded: true,
                    isCollapsible: false,
                    trailingChip: AnyView(
                        NetworkSSIDChip(isOnline: vm.isNetworkAvailable)
                    )
                ) {
                    LocalNetworkCard(
                        link: vm.receiveLink,
                        description: String(localized: "Chi è sulla tua stessa rete WiFi può inviarti file tramite il QR code o il link."),
                        layout: .expanded,
                        connectionType: vm.networkConnectionType,
                        showQR: vm.activeTransfers.isEmpty,
                        isCopied: $receiveLinkCopied,
                        isExpanded: .constant(true)
                    )
                }

                ShareModeCardDL(
                    title: String(localized: "REMOTO"),
                    icon: .globe,
                    isExpanded: true,
                    isCollapsible: false,
                    trailingChip: vm.remoteReceiveState.isRemoteDownloading
                        ? AnyView(
                            HStack(spacing: 5) {
                                LiveDot(color: DLColor.accent, size: 5)
                                Text(String(localized: "DOWNLOAD"))
                                    .font(DLFont.mono(10, weight: .semibold))
                                    .tracking(0.5)
                                    .foregroundColor(DLColor.accent)
                            }
                        )
                        : nil
                ) {
                    RemoteReceiveSection(
                        input: $vm.remoteReceiveInput,
                        state: vm.remoteReceiveState,
                        showPasswordText: $showReceivePasswordText,
                        onStartDownload: { vm.startRemoteDownload() },
                        onPasswordChange: { _ in },
                        onPasswordVerify: { vm.handlePasswordVerify(password: $0) },
                        onCancelPassword: { vm.cancelPasswordPrompt() },
                        onRetryFailed: { vm.retryFailedRemoteFiles() },
                        isExpanded: .constant(true)
                    )
                }

                // Password card canonica (DLPasswordCard). Proteggere la
                // ricezione LAN fa settare share_password sul core: chi apre
                // il link/QR dal browser deve inserirla prima di caricare.
                DLPasswordCard(
                    isOn: $vm.protectWithPassword,
                    password: $vm.sharePassword,
                    forceOn: AppSettings.shared.requirePassword
                )
            }
            .padding(.top, 8)
            .padding(.bottom, 32)
        }
        .scrollDismissesKeyboard(.interactively)
        .frame(maxHeight: .infinity, alignment: .top)
        .contentShape(Rectangle())
        .onTapGesture {
            // Dismiss tastiera OTP: resign first responder a livello UIKit.
            UIApplication.shared.sendAction(
                #selector(UIResponder.resignFirstResponder),
                to: nil, from: nil, for: nil
            )
        }
        .infoToolbar(isPresented: $showReceiveInfoPopover) { receiveTipsPopover }
    }

    // MARK: - Tips Popover

    private var receiveTipsPopover: some View {
        
        VStack(alignment: .leading, spacing: 6) {
            tipRow(String(localized: "Usa il QR code o il link nella stessa rete WiFi"))
            tipRow(String(localized: "Inserisci il codice remoto per ricevere da qualsiasi rete"))
            tipRow(String(localized: "I file ricevuti vengono salvati in Documenti"))
            tipRow(String(localized: "Se richiesto, inserisci la password del mittente"))
        }
        .padding(12)
        .frame(width: 260)
        
    }

    private func tipRow(_ text: String) -> some View {
        HStack(alignment: .top, spacing: 6) {
            Text("•")
                .foregroundColor(.secondary)
            Text(text)
                .font(Theme.captionText())
                .foregroundColor(.primary)
        }
    }
}
