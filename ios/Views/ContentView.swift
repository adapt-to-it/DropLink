// ContentView.swift (iOS)
import SwiftUI
import UIKit
import PhotosUI
import UniformTypeIdentifiers

struct ContentView: View {
    @StateObject private var vm = ContentViewModel()
    @State private var selectedPhotoItems: [PhotosPickerItem] = []

    @State private var showPasswordText: Bool = false
    @State private var showReceivePasswordText: Bool = false
    @State private var receiveLinkCopied: Bool = false
    @State private var showShareInfoPopover: Bool = false
    @State private var showReceiveInfoPopover: Bool = false
    @State private var shareLinkCopied: Bool = false
    @State private var showDeviceNamePrompt: Bool = false
    @State private var didScheduleNamePrompt: Bool = false
    @State private var showCameraDeniedAlert = false
    @ObservedObject private var discovery = DiscoveryManager.shared

    @Environment(\.accessibilityReduceMotion) var reduceMotion

    var body: some View {
        NavigationStack(path: $vm.navigationPath) {
            homeRoot
                .background(AmbientBackground().ignoresSafeArea())
                .navigationDestination(for: AppScreen.self) { screen in
                    destinationView(for: screen)
                        .background(AmbientBackground().ignoresSafeArea())
                }
        }
        .onAppear {
            vm.onAppear()
            // Delay 1s per dare tempo ad AmbientBackground di mostrarsi senza
            // overlap del sheet sull'animazione di entrata. Idempotente: lo
            // schedula al massimo una volta per sessione (onAppear può fire
            // più volte per scene rehydration).
            if !didScheduleNamePrompt && AppSettings.shared.shouldShowNamePrompt {
                didScheduleNamePrompt = true
                DispatchQueue.main.asyncAfter(deadline: .now() + 1) {
                    if AppSettings.shared.shouldShowNamePrompt {
                        showDeviceNamePrompt = true
                    }
                }
            }
        }
        .onDisappear { vm.onDisappear() }
        .onChange(of: vm.isBrowseHealthFailed) { failed in
            // Con il permesso negato l'avviso è la card al posto di "DropLink vicini".
            if failed && !discovery.isLocalNetworkDenied {
                var notice = InAppNotice.warn(
                    String(localized: "Rete locale non accessibile. Controlla i permessi in Impostazioni."),
                    title: String(localized: "Rete locale")
                )
                notice.action = (String(localized: "Apri Impostazioni"), { PermissionsManager.openSettings() })
                vm.inAppNotice = notice
            } else if vm.inAppNotice?.title == String(localized: "Rete locale") {
                vm.inAppNotice = nil
            }
        }
        .onChange(of: vm.remotePasswordRequired) { required in
            // Presenta lo sheet password a livello root (ContentView sempre
            // montata) perché la ReceiveContainerView viene smontata quando
            // currentScreen passa a .transferring. DispatchQueue.main.async
            // per uscire dall'update cycle SwiftUI (evita cicli AttributeGraph).
            DispatchQueue.main.async {
                if required {
                    DLSheetPresenter.shared.present {
                        PasswordRequiredSheetContent(vm: vm)
                    }
                } else {
                    DLSheetPresenter.shared.dismiss()
                }
            }
        }
        .onChange(of: vm.currentTransferRequest?.requestId) { _ in
            DispatchQueue.main.async {
                if let request = vm.currentTransferRequest {
                    DLSheetPresenter.shared.present(onDismiss: {
                        // Backdrop tap == Rifiuta
                        vm.rejectTransfer(request.requestId)
                        vm.currentTransferRequest = nil
                    }) {
                        TransferRequestView(
                            request: request,
                            onAccept: {
                                vm.acceptTransfer(request.requestId)
                                vm.currentTransferRequest = nil
                            },
                            onReject: {
                                vm.rejectTransfer(request.requestId)
                                vm.currentTransferRequest = nil
                            }
                        )
                    }
                } else {
                    DLSheetPresenter.shared.dismiss()
                }
            }
        }
        // «Preparazione» si toglie quando il foglio d'attesa si chiude, non mentre la pagina entra:
        // tolta dal path durante il push, lasciava una pagina nera con la sola freccia (BUG-44).
        .sheet(isPresented: $vm.isWaitingAcceptance, onDismiss: {
            if vm.currentScreen == .compressing { vm.currentScreen = .home }
        }) {
            WaitingAcceptView(
                peerName: vm.selectedPeer?.displayName ?? String(localized: "Dispositivo"),
                peerPlatform: vm.selectedPeer?.platform.capitalized,
                peerIp: vm.selectedPeer.flatMap { $0.ip.isEmpty ? nil : $0.ip },
                startedAt: vm.waitingAcceptStartedAt,
                onCancel: {
                    vm.cancelAwaitingAcceptance()
                }
            )
            .presentationDetents([.large])
            .presentationDragIndicator(.visible)
        }
        .sheet(isPresented: $showDeviceNamePrompt) {
            DeviceNamePromptSheet(
                initialName: AppSettings.shared.displayName,
                onSave: { name in
                    AppSettings.shared.displayName = name
                    CoreManager.shared.setDisplayName(name)
                    showDeviceNamePrompt = false
                },
                onDismissForever: {
                    AppSettings.shared.dismissNamePromptForever()
                    showDeviceNamePrompt = false
                }
            )
            .presentationDetents([.medium, .large])
            .presentationDragIndicator(.visible)
        }
        .dropLinkFilePicker(
            isPresented: $vm.showFilePicker,
            onStart: { total in
                // Feedback immediato: entra in schermata "Preparazione" mentre
                // la copia dalla sandbox security-scoped gira off-main.
                vm.isCompressing = true
                vm.compressionProgress = 0
                vm.compressionCurrentFile = String(localized: "Preparazione file...")
                vm.compressionProcessed = 0
                vm.compressionTotal = total
                vm.currentScreen = .compressing
            },
            onProgress: { i, total in
                vm.compressionProcessed = i
                vm.compressionTotal = total
                vm.compressionProgress = total > 0 ? Double(i) / Double(total) : 0
                vm.compressionCurrentFile = String(localized: "File \(i)/\(total)")
            },
            onPick: { urls in
                vm.isCompressing = false
                if urls.isEmpty {
                    vm.currentScreen = .home
                } else {
                    vm.handlePickedFiles(urls)
                }
            },
            onInsufficientSpace: { vm.notifyInsufficientSpace() }
        )
        .photosPicker(isPresented: $vm.showPhotoPicker, selection: $selectedPhotoItems, matching: .any(of: [.images, .videos]), preferredItemEncoding: .current, photoLibrary: .shared())
        .alert(String(localized: "Accesso alla camera negato"), isPresented: $showCameraDeniedAlert) {
            Button(String(localized: "Apri Impostazioni")) { PermissionsManager.openSettings() }
            Button(String(localized: "Annulla"), role: .cancel) {}
        } message: {
            Text(String(localized: "Per scattare una foto, consenti l'accesso alla camera nelle Impostazioni."))
        }
        .fullScreenCover(isPresented: $vm.showCameraPicker) {
            CameraPicker(
                onPicked: { url in
                    vm.showCameraPicker = false
                    vm.handlePickedFiles([url])
                },
                onCancel: {
                    vm.showCameraPicker = false
                }
            )
            .ignoresSafeArea()
        }
        .task(id: selectedPhotoItems) {
            guard !selectedPhotoItems.isEmpty else { return }
            let items = selectedPhotoItems
            selectedPhotoItems = []

            let total = items.count
            let tmp = FileManager.default.temporaryDirectory
                .appendingPathComponent("photos_\(Int(Date().timeIntervalSince1970))")
            try? FileManager.default.createDirectory(at: tmp, withIntermediateDirectories: true)

            @MainActor func updateProgress(_ i: Int, _ item: PhotosPickerItem) {
                let ext = item.supportedContentTypes.first?.preferredFilenameExtension ?? "jpg"
                vm.compressionCurrentFile = "\(ext.uppercased()) \(i + 1)/\(total)"
                vm.compressionProcessed = i
                vm.compressionProgress = Double(i) / Double(total)
            }

            @MainActor func abortForSpace() {
                try? FileManager.default.removeItem(at: tmp)
                vm.notifyInsufficientSpace()
            }

            // AirDrop-style: se c'è un peer selezionato, copia tutti prima
            if vm.selectedPeer != nil {
                vm.isCompressing = true
                vm.compressionProgress = 0
                vm.compressionCurrentFile = String(localized: "Preparazione file...")
                vm.compressionProcessed = 0
                vm.compressionTotal = total
                vm.currentScreen = .compressing

                var urls: [URL] = []
                for (i, item) in items.enumerated() {
                    updateProgress(i, item)
                    guard DiskSpace.hasRoom(for: 0) else { urls = []; abortForSpace(); break }
                    if let url = await savePhotoToTemp(item: item, destDir: tmp) {
                        urls.append(url)
                    }
                }
                vm.isCompressing = false
                if !urls.isEmpty {
                    vm.handlePickedFiles(urls)
                } else {
                    vm.currentScreen = .home
                }
                return
            }

            // Nessun peer selezionato: comprimi tutti i file in ZIP e condividi via browser
            vm.isCompressing = true
            vm.compressionProgress = 0
            vm.compressionCurrentFile = String(localized: "Preparazione file...")
            vm.compressionProcessed = 0
            vm.compressionTotal = total
            vm.currentScreen = .compressing

            var urls: [URL] = []
            for (i, item) in items.enumerated() {
                updateProgress(i, item)
                guard DiskSpace.hasRoom(for: 0) else { urls = []; abortForSpace(); break }
                if let url = await savePhotoToTemp(item: item, destDir: tmp) {
                    urls.append(url)
                }
            }
            vm.isCompressing = false
            if !urls.isEmpty {
                vm.handlePickedFiles(urls)
            } else {
                vm.currentScreen = .home
            }
        }
    }

    // MARK: - Home Root

    private var homeRoot: some View {
        VStack(spacing: 0) {
            AppHeader(onInfo: { vm.navigationPath.append(.settings) }, infoIcon: .settings)
                .withInAppNotice($vm.inAppNotice)

            ScrollView(showsIndicators: false) {
                VStack(spacing: DLSpace.stackGap) {
                    heroShareCard
                    passwordToggleRow
                    if discovery.isLocalNetworkDenied {
                        localNetworkDeniedCard
                    } else {
                        nearbyDevicesCard
                    }
                }
                .padding(.horizontal, 16)
                .padding(.top, 4)
                .padding(.bottom, 100)
            }
            .onChange(of: vm.showSourcePicker) { newValue in
                // Source picker ora via DLBottomSheet globale (non più
                // confirmationDialog di sistema). Il binding VM resta come
                // trigger condiviso tra hero card, peer tap, send-again.
                if newValue {
                    vm.showSourcePicker = false
                    presentSourcePicker()
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .safeAreaInset(edge: .bottom) {
            receiveBottomBar
        }
        .toolbar(.hidden, for: .navigationBar)
    }

    // MARK: - Home subviews

    /// Presenta il bottom sheet "Scegli sorgente" con i 3 tile.
    /// Callback interni gestiscono anche il caso "Scatta" (TODO fotocamera).
    /// Simulatore o device senza camera: fallback al photo picker.
    /// Permesso camera negato: alert con il deep link alle Impostazioni.
    private func openCamera() {
        if !CameraPicker.isAvailable {
            vm.showPhotoPicker = true
        } else if PermissionsManager.shared.cameraGranted == false {
            showCameraDeniedAlert = true
        } else {
            vm.showCameraPicker = true
        }
    }

    private func presentSourcePicker() {
        DLSheetPresenter.shared.present {
            SourcePickerSheetContent(
                onFile: { vm.showFilePicker = true },
                onPhoto: { vm.showPhotoPicker = true },
                onCamera: openCamera
            )
        }
    }

    private var heroShareCard: some View {
        // La card condivide senza destinatario: un peer toccato prima e poi lasciato (picker annullato) non vale qui.
        Button(action: { vm.selectedPeer = nil; presentSourcePicker() }) {
            heroShareCardContent
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    private var heroShareCardContent: some View {
        // Porting fedele home.jsx righe 88-176:
        //   outer padding: 24 20 20
        //   outer VStack gap: 16
        //   inner hero block padding: 20 8 14
        //   inner hero block gap: 14
        //   titolo/desc gap interno: 6
        GlassCard(padding: 0) {
            VStack(spacing: 16) {
                // Hero block — icona + titolo + descrizione, centrati
                VStack(spacing: 14) {
                    // Card icona accent glass (home.jsx 121-130)
                    ZStack {
                        RoundedRectangle(cornerRadius: 24, style: .continuous)
                            .fill(
                                LinearGradient(
                                    colors: [DLColor.accent.opacity(0.25), DLColor.accent2.opacity(0.20)],
                                    startPoint: .topLeading,
                                    endPoint: .bottomTrailing
                                )
                            )
                        RoundedRectangle(cornerRadius: 24, style: .continuous)
                            .strokeBorder(
                                LinearGradient(
                                    colors: [Color.white.opacity(0.16), .clear],
                                    startPoint: .top, endPoint: .bottom
                                ),
                                lineWidth: 1
                            )
                        RoundedRectangle(cornerRadius: 24, style: .continuous)
                            .strokeBorder(DLColor.accent.opacity(0.40), lineWidth: 0.5)
                        DLIcon.share.view(size: 32, color: DLColor.accent, stroke: 2.2)
                    }
                    .frame(width: 76, height: 76)
                    .shadow(color: DLColor.accent.opacity(0.45), radius: 24)

                    VStack(spacing: 6) {
                        Text("Condividi qualsiasi cosa")
                            .font(DLFont.display(22, weight: .bold))
                            .foregroundStyle(DLColor.text)
                            .multilineTextAlignment(.center)
                            .lineLimit(1)
                            .minimumScaleFactor(0.9)
                        Text("File, foto, video o una cartella intera — anche offline.")
                            .font(DLFont.mono(13))
                            .foregroundStyle(DLColor.textDim)
                            .multilineTextAlignment(.center)
                            .fixedSize(horizontal: false, vertical: true)
                            .frame(maxWidth: 260)
                    }
                }
                .frame(maxWidth: .infinity)
                .padding(.top, 20)
                .padding(.horizontal, 8)
                .padding(.bottom, 14)

                HStack(spacing: 8) {
                    sourcePickerTile(icon: .folder, label: String(localized: "File")) {
                        vm.showFilePicker = true
                    }
                    sourcePickerTile(icon: .image, label: String(localized: "Foto")) {
                        vm.showPhotoPicker = true
                    }
                    sourcePickerTile(icon: .camera, label: String(localized: "Scatta")) {
                        openCamera()
                    }
                }
            }
            .padding(.top, 24)
            .padding(.horizontal, 20)
            .padding(.bottom, 20)
        }
    }

    private func sourcePickerTile(icon: DLIcon, label: String, action: @escaping () -> Void) -> some View {
        // Porting da home.jsx righe 146-173:
        //   padding 12 8, bg rgba(255,255,255,0.03), border 0.5px rgba(255,255,255,0.06), radius 14
        //   icon size 18 stroke 1.7, label display/500 size 12, gap interno 6
        // Nota stroke: il reference CSS usa 0.5px rgba(255,255,255,0.06). Su iOS Retina 0.5pt
        // è sub-pixel → il bordo può sparire sullo sfondo accent. Alzo a lineWidth 1 + opacity
        // 0.12 per renderlo visibile come nell'HTML.
        Button(action: { vm.selectedPeer = nil; action() }) {
            VStack(spacing: 6) {
                icon.view(size: 18, color: DLColor.text, stroke: 1.7)
                Text(label)
                    .font(DLFont.mono(12, weight: .medium))
                    .foregroundStyle(DLColor.text)
            }
            .frame(maxWidth: .infinity)
            .padding(.vertical, 12)
            .padding(.horizontal, 8)
            .background(
                RoundedRectangle(cornerRadius: DLRadius.lg, style: .continuous)
                    .fill(Color.white.opacity(0.03))
            )
            .overlay(
                RoundedRectangle(cornerRadius: DLRadius.lg, style: .continuous)
                    .strokeBorder(Color.white.opacity(0.12), lineWidth: 1)
            )
        }
        .buttonStyle(.plain)
    }

    private var passwordToggleRow: some View {
        DLPasswordCard(
            isOn: $vm.protectWithPassword,
            password: $vm.sharePassword,
            forceOn: AppSettings.shared.requirePassword
        )
    }

    private var localNetworkDeniedCard: some View {
        VStack(spacing: 10) {
            InlineBanner(
                tone: .warn, icon: .wifi,
                title: String(localized: "Rete locale non consentita"),
                message: String(localized: "Senza questo permesso DropLink non trova i dispositivi vicini.")
            )
            DLPrimaryButton(title: String(localized: "Apri Impostazioni")) {
                PermissionsManager.openSettings()
            }
        }
    }

    private var nearbyDevicesCard: some View {
        GlassCard(padding: 16) {
            VStack(spacing: 12) {
                HStack(spacing: 8) {
                    DLIcon.globe.view(size: 13, color: DLColor.textDim, stroke: 1.8)
                    Text(String(format: String(localized: "DROPLINK VICINI · %@"), String(vm.discoveredDevices.count)))
                        .dlEyebrow()
                    Spacer()
                    Button {
                        HapticManager.impact(.light)
                        DiscoveryManager.shared.userTriggeredRescan()
                    } label: {
                        HStack(spacing: 6) {
                            LiveDot(color: DLColor.accent, size: 5)
                            Text(String(localized: "SCAN"))
                                .font(DLFont.mono(9.5, weight: .bold))
                                .tracking(0.6)
                                .foregroundStyle(DLColor.accent)
                        }
                        .padding(.horizontal, 6)
                        .padding(.vertical, 3)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Scansiona dispositivi vicini")
                }

                if vm.discoveredDevices.isEmpty {
                    VStack(spacing: 6) {
                        Text("Nessun dispositivo")
                            .font(DLFont.display(13, weight: .semibold))
                            .foregroundStyle(DLColor.textDim)
                        // Hint contestuale AP isolation (AP-11/IOS-03): quando il
                        // verdetto è isolated (confidence high/medium) la lista
                        // vuota è probabilmente colpa della rete, non dei peer.
                        if vm.isAPisolated {
                            Text("Questa rete potrebbe bloccare la comunicazione locale tra i dispositivi.")
                                .font(DLFont.display(11.5))
                                .foregroundStyle(DLColor.warn)
                                .multilineTextAlignment(.center)
                        } else {
                            Text("Apri DropLink su un altro dispositivo nella stessa rete.")
                                .font(DLFont.display(11.5))
                                .foregroundStyle(DLColor.textMuted)
                                .multilineTextAlignment(.center)
                        }
                    }
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 18)
                } else {
                    VStack(spacing: 10) {
                        ForEach(vm.discoveredDevices, id: \.id) { peer in
                            nearbyDeviceRow(peer)
                        }
                    }
                }
            }
        }
    }

    private func nearbyDeviceRow(_ peer: DiscoveryManager.DropLinkPeer) -> some View {
        let isTappable = peer.isResolved && !peer.isBusy
        return Button {
            guard isTappable else { return }
            vm.selectedPeer = peer
            vm.showSourcePicker = true
        } label: {
            HStack(spacing: 12) {
                ZStack {
                    RoundedRectangle(cornerRadius: DLRadius.md, style: .continuous)
                        .fill(DLColor.accent.opacity(0.14))
                    RoundedRectangle(cornerRadius: DLRadius.md, style: .continuous)
                        .strokeBorder(DLColor.accent.opacity(0.22), lineWidth: 0.5)
                    iconForPlatform(peer.platform).view(size: 20, color: DLColor.accent, stroke: 1.7)
                }
                .frame(width: 42, height: 42)

                // Nome + status chip inline (reference home.jsx DeviceRow): lo chip
                // sta accanto al nome, non in una colonna separata che ruba spazio.
                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: 8) {
                        Text(peer.displayName.isEmpty ? peer.name : peer.displayName)
                            .font(DLFont.display(14, weight: .semibold))
                            .foregroundStyle(DLColor.text)
                            .lineLimit(1)
                            .truncationMode(.tail)
                        StatusChip(text: peer.isBusy ? "BUSY" : "ONLINE",
                                   color: peer.isBusy ? DLColor.warn : DLColor.ok)
                            .layoutPriority(1)   // chip prima, nome cede se serve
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

    private var receiveBottomBar: some View {
        // Porting home.jsx righe 282-302:
        //   padding '14px 16px', radius 16, bg rgba(255,255,255,0.03)
        //   border 0.5px DASHED rgba(255,255,255,0.14), centered, gap 10
        //   icon 16 stroke 1.8, label display/600 size 14, meta mono 10.5
        //   NESSUN chevron
        Button(action: { vm.enableReceiving() }) {
            HStack(spacing: 10) {
                DLIcon.download.view(size: 16, color: DLColor.text, stroke: 1.8)
                Text("Ricevi file")
                    .font(DLFont.display(14, weight: .semibold))
                    .foregroundStyle(DLColor.text)
                Text("CODICE · QR")
                    .font(DLFont.mono(10.5, weight: .bold))
                    .tracking(0.3)
                    .foregroundStyle(DLColor.textDim)
                    .padding(.leading, 4)
            }
            .frame(maxWidth: .infinity)
            .padding(.horizontal, 16)
            .padding(.vertical, 14)
            .background(
                RoundedRectangle(cornerRadius: 16, style: .continuous)
                    .fill(Color.white.opacity(0.03))
            )
            .overlay(
                RoundedRectangle(cornerRadius: 16, style: .continuous)
                    .strokeBorder(
                        Color.white.opacity(0.14),
                        style: StrokeStyle(lineWidth: 0.8, dash: [4, 3])
                    )
            )
            .padding(.horizontal, 16)
            .padding(.bottom, 8)
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Ricevi file")
    }

    // MARK: - Destination Views

    @ViewBuilder
    private func destinationView(for screen: AppScreen) -> some View {
        switch screen {
        case .shareIntent:
            VStack(spacing: 0) {
                AppHeader(
                    title: String(localized: "Pronti per la condivisione"),
                    onBack: { vm.dismissShareIntent() }
                )
                .withInAppNotice($vm.inAppNotice)
                ShareIntentView(vm: vm)
            }
            .toolbar(.hidden, for: .navigationBar)

        case .sharing:
            VStack(spacing: 0) {
                AppHeader(
                    title: String(localized: "Condividi"),
                    onBack: { vm.resetAppState() },
                    onInfo: {
                        DLSheetPresenter.shared.present { ShareTipsSheetContent() }
                    }
                )
                .withInAppNotice($vm.inAppNotice)
                ShareActiveView(
                    vm: vm,
                    showShareInfoPopover: $showShareInfoPopover,
                    showPasswordText: $showPasswordText,
                    shareLinkCopied: $shareLinkCopied
                )
                .padding(.horizontal, 16)
            }
            .toolbar(.hidden, for: .navigationBar)

        case .receiving:
            VStack(spacing: 0) {
                AppHeader(title: String(localized: "Ricevi"), onBack: { vm.stopReceiving(); vm.resetAppState() })
                    .withInAppNotice($vm.inAppNotice)
                ReceiveContainerView(
                    vm: vm,
                    showReceiveInfoPopover: $showReceiveInfoPopover,
                    showReceivePasswordText: $showReceivePasswordText,
                    receiveLinkCopied: $receiveLinkCopied
                )
                .padding(.horizontal, 16)
            }
            .toolbar(.hidden, for: .navigationBar)

        case .transferring:
            // La sessione finita arriva dal core (transfer_session_state, phase "finished").
            // outcome "failed" -> schermata errore; altri esiti -> riepilogo.
            if let session = vm.transferSession, session.phase == "finished", session.outcome == "failed" {
                VStack(spacing: 0) {
                    AppHeader(title: String(localized: "Errore"), onBack: { vm.dismissTransferProgress() })
                        .withInAppNotice($vm.inAppNotice)
                    TransferFailedView(
                        session: session,
                        onClose: { vm.dismissTransferProgress() }
                    )
                }
                .toolbar(.hidden, for: .navigationBar)
            } else if let session = vm.transferSession, session.phase == "finished" {
                VStack(spacing: 0) {
                    AppHeader(title: String(localized: "Completato"), onBack: { vm.dismissTransferProgress() })
                        .withInAppNotice($vm.inAppNotice)
                    TransferCompletedView(
                        session: session,
                        receivedFiles: vm.receivedFiles + vm.remoteReceivedFiles,
                        onDismiss: { vm.dismissTransferProgress() }
                    )
                    .padding(.horizontal, 16)
                }
                .toolbar(.hidden, for: .navigationBar)
            } else {
                VStack(spacing: 0) {
                    AppHeader(title: String(localized: "Invio"), onBack: { vm.dismissTransferProgress() })
                        .withInAppNotice($vm.inAppNotice)
                    TransferProgressView(
                        session: vm.transferSession,
                        fileURL: vm.selectedFileURL,
                        receivedFiles: vm.receivedFiles + vm.remoteReceivedFiles,
                        onCancel: { vm.cancelActiveTransfers() },
                        onDismiss: { vm.dismissTransferProgress() }
                    )
                    .padding(.horizontal, 16)
                }
                .toolbar(.hidden, for: .navigationBar)
            }

        case .compressing:
            VStack(spacing: 0) {
                AppHeader(title: String(localized: "Preparazione"), onBack: { vm.handleCancellationPress() })
                    .withInAppNotice($vm.inAppNotice)
                CompressionView(
                    isCompressing: $vm.isCompressing,
                    progress: vm.compressionProgress,
                    currentFile: vm.compressionCurrentFile,
                    processed: vm.compressionProcessed,
                    total: vm.compressionTotal,
                    title: String(localized: "Preparando il file"),
                    onCancel: { vm.handleCancellationPress() }
                )
                .padding(.horizontal, 16)
            }
            .toolbar(.hidden, for: .navigationBar)

        case .settings:
            VStack(spacing: 0) {
                AppHeader(
                    title: String(localized: "Impostazioni"),
                    onBack: {
                        if !vm.navigationPath.isEmpty {
                            vm.navigationPath.removeLast()
                        }
                    }
                )
                .withInAppNotice($vm.inAppNotice)
                SettingsView()
            }
            .toolbar(.hidden, for: .navigationBar)

        case .home:
            EmptyView()
        }
    }

}

// MARK: - Photo Picker Helper

/// Transferable che copia il file su disco senza caricarlo in RAM.
/// La directory di destinazione viene settata prima di ogni loadTransferable.
struct FileTransferable: Transferable {
    let url: URL

    nonisolated(unsafe) static var destinationDirectory: URL = FileManager.default.temporaryDirectory
    nonisolated(unsafe) static var fileCounter: Int = 0

    static var transferRepresentation: some TransferRepresentation {
        FileRepresentation(contentType: .data) { file in
            SentTransferredFile(file.url)
        } importing: { received in
            fileCounter += 1
            let src = received.file
            let ext = src.pathExtension.isEmpty ? "bin" : src.pathExtension
            let prefix = ["mov", "mp4", "m4v"].contains(ext.lowercased()) ? "VID" : "IMG"
            let filename = "\(prefix)_\(String(format: "%04d", fileCounter)).\(ext)"
            let dest = destinationDirectory.appendingPathComponent(filename)
            try? FileManager.default.removeItem(at: dest)
            // Sposta il file temporaneo del sistema: nessuna seconda copia.
            try FileManager.default.moveItem(at: src, to: dest)
            return Self(url: dest)
        }
    }
}

/// Salva un PhotosPickerItem su disco senza caricarlo in RAM.
private func savePhotoToTemp(item: PhotosPickerItem, destDir: URL) async -> URL? {
    FileTransferable.destinationDirectory = destDir

    // FileRepresentation copia il file su disco nella closure importing — zero RAM
    if let file = try? await item.loadTransferable(type: FileTransferable.self) {
        let size = (try? FileManager.default.attributesOfItem(atPath: file.url.path)[.size] as? UInt64) ?? 0
        AppLogger.info(.filePicker, "Salvato: \(file.url.lastPathComponent) (\(size) bytes)")
        return file.url
    }

    // Fallback per tipi che non supportano FileRepresentation: carica come Data (solo file piccoli)
    let ext = item.supportedContentTypes.first?.preferredFilenameExtension ?? "jpg"
    let filename = "IMG_\(UUID().uuidString.prefix(8)).\(ext)"
    let dest = destDir.appendingPathComponent(filename)

    if let data = try? await item.loadTransferable(type: Data.self), data.count < 50_000_000 {
        try? FileManager.default.removeItem(at: dest)
        try? data.write(to: dest)
        AppLogger.info(.filePicker, "Salvato (fallback): \(filename) (\(data.count) bytes)")
        return dest
    }

    AppLogger.warning(.filePicker, "Impossibile salvare: \(filename)")
    return nil
}
