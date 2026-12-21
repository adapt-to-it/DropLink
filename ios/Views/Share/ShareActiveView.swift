// ShareActiveView.swift (iOS)
import SwiftUI

enum ActiveCard { case local, remote }

struct ShareActiveView: View {
    @ObservedObject var vm: ContentViewModel
    @Binding var showShareInfoPopover: Bool
    @Binding var showPasswordText: Bool
    @Binding var shareLinkCopied: Bool

    @State private var activeCard: ActiveCard = .local
    /// True dopo aver allineato la card espansa allo scenario AP isolation.
    /// Garantisce che l'allineamento automatico avvenga una sola volta e non
    /// sovrascriva i tap manuali dell'utente sulle card.
    @State private var didSetDefaultCard = false

    private var isLocalExpanded: Binding<Bool> {
        Binding(
            get: { activeCard == .local },
            set: { newValue in
                // Nessuna animazione nel setter: SwiftUI può "mangiare" il
                // primo tap quando withAnimation viene chiamato durante
                // l'update cycle del Button. L'animazione è gestita
                // dall'`.animation(...)` sul modifier del parent.
                activeCard = newValue ? .local : .remote
            }
        )
    }

    private var isRemoteExpanded: Binding<Bool> {
        Binding(
            get: { activeCard == .remote },
            set: { newValue in
                activeCard = newValue ? .remote : .local
            }
        )
    }

    var body: some View {
        ScrollView {
            VStack(spacing: 20) {
                // Scenario live dal VM (non congelato nel navigation path):
                // il banner AP isolation appare/scompare con network_snapshot_changed.
                switch vm.shareNetworkScenario {
                case .noNetwork:
                    NoNetworkView()
                        .transition(.opacity)

                case .apIsolated:
                    // In AP isolation il path consigliato è il remoto: la card
                    // REMOTO è espansa di default e RETE LOCALE è collassata. Il
                    // bottone offre lo switch inverso «Usa la rete locale».
                    // Presente solo se il core suggerisce il fallback remoto
                    // (suggest_remote: isolated, confidence high/medium, internet ok).
                    APisolationInfoBanner(onUseLocal: vm.apSuggestRemote ? {
                        activeCard = .local
                    } : nil)
                    connectedShareContent(scenario: .apIsolated)

                case .localOnly:
                    connectedShareContent(scenario: .localOnly)

                case .fullConnectivity:
                    connectedShareContent(scenario: .fullConnectivity)
                }
            }
            .padding(.top, 8)
            .padding(.bottom, 32)
            .animation(.spring(response: 0.35, dampingFraction: 0.7), value: activeCard)
        }
        .scrollDismissesKeyboard(.interactively)
        .frame(maxHeight: .infinity, alignment: .top)
        .animation(.spring(response: 0.4, dampingFraction: 0.8), value: vm.shareNetworkScenario)
        .onAppear { applyAPisolationDefaultIfNeeded(vm.shareNetworkScenario) }
        .onChange(of: vm.shareNetworkScenario) { newValue in
            // Verdetto AP isolation che arriva dopo il mount (replay/cambio
            // rete): porta in primo piano la card consigliata (remoto). Il flag
            // garantisce che i tap manuali successivi non vengano sovrascritti.
            applyAPisolationDefaultIfNeeded(newValue)
        }
        .onChange(of: vm.lastShareIdChangeAt) { newValue in
            guard newValue != nil else { return }
            vm.inAppNotice = .info(
                String(localized: "Il precedente non è più valido."),
                title: String(localized: "Link rigenerato"),
                autoDismiss: 4
            )
        }
    }

    /// Allinea la card espansa allo scenario AP isolation (REMOTO in primo
    /// piano) la prima volta che lo si incontra. Idempotente: dopo il primo
    /// allineamento rispetta le scelte manuali dell'utente.
    private func applyAPisolationDefaultIfNeeded(_ scenario: ShareNetworkScenario) {
        guard !didSetDefaultCard, scenario == .apIsolated else { return }
        didSetDefaultCard = true
        activeCard = .remote
    }

    // MARK: - Connected Share Content

    @ViewBuilder
    private func connectedShareContent(scenario: ShareNetworkScenario) -> some View {
        if let fileName = vm.selectedFile {
            FileInfoCard(
                fileName: fileName,
                fileURL: vm.selectedFileURL
            )
        }

        // Le due card sono collassabili e mutuamente esclusive quando esiste
        // anche il path remoto (fullConnectivity e apIsolated). In localOnly
        // c'è solo la rete locale, sempre espansa e non collassabile.
        let bothCardsAvailable = scenario == .fullConnectivity || scenario == .apIsolated

        ShareModeCardDL(
            title: String(localized: "RETE LOCALE"),
            icon: .wifi,
            isExpanded: bothCardsAvailable ? activeCard == .local : true,
            onTap: {
                if bothCardsAvailable {
                    activeCard = activeCard == .local ? .remote : .local
                }
            },
            trailingChip: AnyView(
                NetworkSSIDChip(isOnline: vm.isNetworkAvailable)
            )
        ) {
            LocalNetworkCard(
                link: vm.shareLink,
                description: String(localized: "Sulla tua stessa rete WiFi · scarica via QR o link"),
                layout: .expanded,
                connectionType: vm.networkConnectionType,
                isCopied: $shareLinkCopied,
                isExpanded: .constant(true)
            )
        }

        // Card remota: presente sia in fullConnectivity sia in apIsolated.
        // In apIsolated è il path consigliato → espansa di default (activeCard
        // inizializzato a .remote da applyAPisolationDefaultIfNeeded).
        if bothCardsAvailable {
            ShareModeCardDL(
                title: String(localized: "REMOTO"),
                icon: .globe,
                isExpanded: activeCard == .remote,
                onTap: {
                    activeCard = activeCard == .remote ? .local : .remote
                },
                trailingChip: AnyView(RemoteStatusChip(state: vm.remoteShareState))
            ) {
                UnifiedRemoteCard(
                    state: vm.remoteShareState,
                    onRetry: { vm.startRemoteSharingWithRetry() },
                    onClearError: { vm.remoteError = nil },
                    onShareCodeCopied: { vm.shareCodeCopied = $0 },
                    isExpanded: .constant(true),
                    reconnectUIState: vm.remoteConnectionState,
                    onManualReconnect: { vm.triggerRemoteReconnect() }
                )
                .onAppear { vm.startButtonAnimation() }
            }
        }

        DLPasswordCard(
            isOn: $vm.protectWithPassword,
            password: $vm.sharePassword,
            forceOn: AppSettings.shared.requirePassword
        )
    }

    // MARK: - Tips Overlay (fullScreenCover con backdrop blur)

}

// MARK: - Share Tips Sheet Content

/// Contenuto del bottom sheet "Come condividere". Passato come slot a DLBottomSheet.
struct ShareTipsSheetContent: View {
    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            HStack(spacing: 8) {
                DLIcon.info.view(size: 18, color: DLColor.accent, stroke: 1.8)
                Text("Come condividere")
                    .font(DLFont.display(17, weight: .semibold))
                    .foregroundStyle(DLColor.text)
                Spacer()
            }

            VStack(alignment: .leading, spacing: 10) {
                tipRow(String(localized: "Usa il QR code o il link locale nella stessa rete WiFi"))
                tipRow(String(localized: "Il codice remoto funziona da qualsiasi rete"))
                tipRow(String(localized: "Il file resta disponibile finché l'app è aperta"))
                tipRow(String(localized: "Puoi proteggere il file con una password"))
            }
        }
    }

    private func tipRow(_ text: String) -> some View {
        HStack(alignment: .top, spacing: 10) {
            Circle()
                .fill(DLColor.accent.opacity(0.85))
                .frame(width: 5, height: 5)
                .padding(.top, 7)
            Text(text)
                .font(.system(size: 14))
                .foregroundStyle(DLColor.textDim)
                .fixedSize(horizontal: false, vertical: true)
        }
    }
}
