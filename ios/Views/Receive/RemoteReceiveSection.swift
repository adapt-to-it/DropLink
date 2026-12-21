import SwiftUI

// MARK: - Remote Receive Section

struct RemoteReceiveSection: View {
    @Binding var input: String
    let state: RemoteReceiveState
    @Binding var showPasswordText: Bool
    let onStartDownload: () -> Void
    let onPasswordChange: (String) -> Void
    let onPasswordVerify: (String) -> Void
    let onCancelPassword: () -> Void
    let onRetryFailed: () -> Void

    private var canDownload: Bool {
        !input.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    var isExpanded: Binding<Bool> = .constant(true)

    var body: some View {
        VStack(spacing: 10) {
            // Chrome (card esterna + header) delegato a ShareModeCardDL.
            // Qui solo il content.
            Text("Inserisci il codice a 6 cifre che vedi sull'app del mittente")
                .font(Theme.captionText())
                .foregroundColor(.white.opacity(0.55))
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)

            OTPInputView(text: $input, isDisabled: state.isRemoteDownloading)

            // Azioni: stesso stile bottone espanso di LocalNetworkCard
            Button(action: {
                HapticManager.impact(.medium)
                onStartDownload()
            }) {
                HStack(spacing: 6) {
                    if state.isRemoteDownloading {
                        ProgressView()
                            .scaleEffect(0.7)
                            .frame(width: 16, height: 16)
                    } else {
                        Image(systemName: "arrow.down.circle.fill")
                            .font(.system(size: 16, weight: .semibold))
                    }
                    Text("Scarica")
                }
            }
            .buttonStyle(PrimaryButtonStyle())
            .disabled(state.isRemoteDownloading || !canDownload)

            // Password prompt ora gestito tramite DLBottomSheet globale in
            // ReceiveContainerView (PasswordRequiredSheetContent). La vecchia
            // PasswordInputView inline è stata rimossa.

            // Status text
            if !state.remoteReceiveStatus.isEmpty && !state.remotePasswordRequired {
                Text(state.remoteReceiveStatus)
                    .font(Theme.captionText())
                    .foregroundColor(statusColor)
                    .multilineTextAlignment(.center)
            }

            // Failed files + retry
            if !state.remoteFailedFiles.isEmpty && !state.isRemoteDownloading {
                VStack(spacing: 6) {
                    ForEach(state.remoteFailedFiles) { file in
                        remoteFileRow(name: file.name, size: file.size, icon: "xmark.circle.fill", iconColor: Theme.accentRed, nameOpacity: 0.7, sizeOpacity: 0.4)
                    }
                    Button(action: onRetryFailed) {
                        HStack(spacing: 4) {
                            Image(systemName: "arrow.clockwise")
                                .font(.system(size: 12, weight: .semibold))
                            Text("Riprova \(state.remoteFailedFiles.count) file")
                                .font(Theme.captionText())
                                .fontWeight(.semibold)
                        }
                        .foregroundColor(.white)
                    }
                    .buttonStyle(GlassButtonStyle(color: .orange))
                }
            }
        }
    }

    // MARK: - Helpers

    private var statusColor: Color {
        switch state.remoteReceiveStatusTone {
        case .error: return Theme.accentRed
        case .success: return Theme.vibrantGreen
        case .neutral: return .gray
        }
    }

    @ViewBuilder
    private func remoteFileRow(name: String, size: UInt64, icon: String, iconColor: Color, nameOpacity: Double, sizeOpacity: Double) -> some View {
        HStack(spacing: 10) {
            Image(systemName: icon)
                .font(.system(size: 16))
                .foregroundColor(iconColor)
            Text(name)
                .font(Theme.bodySecondary())
                .foregroundColor(.white.opacity(nameOpacity))
                .lineLimit(1)
            Spacer()
            Text(FormatHelpers.fileSize(size))
                .font(Theme.captionText())
                .foregroundColor(.white.opacity(sizeOpacity))
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 6)
        .cardElevated()
    }

    @ViewBuilder
    private func transportBadge(_ transport: String) -> some View {
        HStack(spacing: 6) {
            Image(systemName: transport == "p2p" ? "antenna.radiowaves.left.and.right" : "cloud")
                .font(.system(size: 12))
            Text(transport == "p2p" ? "P2P diretto" : "Via relay")
                .font(Theme.captionText())
                .fontWeight(.semibold)
        }
        .foregroundColor(transport == "p2p" ? Theme.vibrantGreen : .orange)
        .padding(.horizontal, 10)
        .padding(.vertical, 4)
        .background(
            Capsule()
                .fill((transport == "p2p" ? Theme.vibrantGreen : Color.orange).opacity(0.15))
        )
        .accessibilityLabel(transport == "p2p" ? "Connessione peer to peer diretta" : "Connessione via server relay")
    }
}

// MARK: - Previews

#Preview("RemoteReceiveSection") {
    ZStack {
        Theme.backgroundGradientStart.ignoresSafeArea()
        RemoteReceiveSection(
            input: .constant(""),
            state: RemoteReceiveState(
                isRemoteDownloading: false,
                remoteDownloadTotal: 0,
                remoteDownloadCurrent: 0,
                remoteDownloadCurrentFile: "",
                lastRemoteTransport: nil,
                remotePasswordRequired: false,
                remotePasswordError: nil,
                sharePassword: nil,
                remoteReceiveStatus: "",
                remoteReceivedFiles: [],
                remoteFailedFiles: []
            ),
            showPasswordText: .constant(false),
            onStartDownload: {},
            onPasswordChange: { _ in },
            onPasswordVerify: { _ in },
            onCancelPassword: {},
            onRetryFailed: {}
        )
        .padding(20)
    }
}
