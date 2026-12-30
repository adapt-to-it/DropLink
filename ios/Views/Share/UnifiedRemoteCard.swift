import SwiftUI

// MARK: - Code Box Label (share.jsx:3-20)

/// Testo codice grande centrato con glow accent. Replica CodeBox del reference:
/// mono 36/700, letterSpacing 3, color accent, textShadow accent@50% blur 24.
struct CodeBoxLabel: View {
    let code: String?

    var body: some View {
        HStack {
            Spacer()
            Text(code ?? "------")
                .font(.system(size: 42, weight: .bold, design: .monospaced))
                .tracking(4)
                .foregroundColor(DLColor.accent)
                .shadow(color: DLColor.accent.opacity(0.5), radius: 14)
                .padding(.horizontal, 6)
                .padding(.vertical, 4)
            Spacer()
        }
        .padding(.top, 16)
        .padding(.bottom, 8)
    }
}

// MARK: - Network Status Chip
// NOTE(ios-sandbox): SSID reale non disponibile senza
// `com.apple.developer.networking.HotspotHelper` (entitlement Apple su
// approvazione esplicita) o `NEHotspotNetwork` (richiede anche permesso
// location). Mostra solo ONLINE/OFFLINE — stesso pattern del top strip home.

struct NetworkSSIDChip: View {
    let isOnline: Bool

    var body: some View {
        HStack(spacing: 6) {
            LiveDot(color: DLColor.accent, size: 5)
            Text(isOnline ? "ONLINE" : "OFFLINE")
                .font(DLFont.mono(10, weight: .semibold))
                .tracking(0.6)
                .foregroundStyle(DLColor.textDim)
        }
    }
}

// MARK: - Remote Status Chip (trailing dell'header ShareModeCardDL)

struct RemoteStatusChip: View {
    let state: RemoteShareState

    private var info: (color: Color, label: String, pulse: Bool) {
        if state.isReRegistering {
            return (.yellow, String(localized: "RICONNESSIONE"), true)
        } else if state.remoteIsUploading {
            return (DLColor.ok, String(localized: "INVIO"), true)
        } else if state.remoteWsConnected {
            return (DLColor.ok, String(localized: "CONNESSO"), true)
        } else if state.isRemoteConnecting {
            return (.white.opacity(0.4), String(localized: "CONNESSIONE"), true)
        } else {
            return (DLColor.danger, String(localized: "DISCONNESSO"), false)
        }
    }

    var body: some View {
        HStack(spacing: 5) {
            LiveDot(color: info.color, size: 5)
                .opacity(info.pulse ? 1 : 0.7)
            Text(info.label)
                .font(DLFont.mono(10, weight: .semibold))
                .tracking(0.5)
                .foregroundColor(info.color)
        }
        .animation(.easeInOut(duration: 0.3), value: state.remoteWsConnected)
        .animation(.easeInOut(duration: 0.3), value: state.remoteIsUploading)
        .animation(.easeInOut(duration: 0.3), value: state.isReRegistering)
    }
}

// MARK: - Unified Remote Card

struct UnifiedRemoteCard: View {
    let state: RemoteShareState
    let onRetry: () -> Void
    let onClearError: () -> Void
    let onShareCodeCopied: (Bool) -> Void
    var isExpanded: Binding<Bool> = .constant(true)
    /// Stato del canale di controllo WS (reconnect lifecycle). Default
    /// `.active` per retrocompatibilita con chiamanti che non passano il
    /// parametro — in quel caso l'overlay non viene mostrato.
    var reconnectUIState: CoreManager.RemoteConnectionUIState = .active
    /// Azione invocata dal bottone "Riconnetti" nello stato `.lost`.
    var onManualReconnect: () -> Void = {}

    @State private var linkCopied = false

    /// Rimuove lo schema http(s):// per la visualizzazione. URL originale
    /// invariato in copia/condivisione.
    private func displayUrl(_ url: String) -> String {
        // Come lo schema, la chiave dopo # si copia ma non si mostra.
        let url = url.prefix { $0 != "#" }
        if let r = url.range(of: "://") { return String(url[r.upperBound...]) }
        return String(url)
    }

    /// Formatta share code con trattino centrale: ABCDEF → ABC-DEF.
    private func formatCode(_ code: String) -> String {
        guard code.count == 6 else { return code }
        let mid = code.index(code.startIndex, offsetBy: 3)
        return code[..<mid] + "-" + code[mid...]
    }

    /// Testo e colore dello stato connessione remota
    private var remoteStatusInfo: (color: Color, label: String) {
        if state.isReRegistering {
            return (.yellow, "Riconnessione...")
        } else if state.remoteIsUploading {
            return (Theme.vibrantGreen, "Invio in corso")
        } else if state.remoteWsConnected {
            return (.green, "Connesso")
        } else if state.isRemoteConnecting {
            return (.white.opacity(0.4), "Connessione...")
        } else {
            return (.red, "Disconnesso")
        }
    }

    var body: some View {
        VStack(spacing: 10) {
            // Chrome (card esterna + header "REMOTO" + chevron) delegato a
            // ShareModeCardDL. Qui solo il content.
            Group {
              if state.isRemoteConnecting || (state.isRemoteConnected && state.remoteShareUrl == nil) {
                // Connecting: mostra già i 6 box con lettere animate, così
                // l'utente ha feedback immediato dal tap "REMOTO".
                VStack(spacing: 8) {
                    CodeBoxLabel(code: nil)
                    Text("Generazione codice…")
                        .font(Theme.captionText())
                        .foregroundColor(.white.opacity(0.55))
                }
                .padding(.vertical, 8)
              } else if let errorMsg = state.remoteError, !state.isRemoteConnecting, !state.isRemoteConnected {
                // Error
                VStack(spacing: 8) {
                    Text(errorMsg)
                        .font(Theme.captionText())
                        .foregroundColor(.orange)
                        .multilineTextAlignment(.center)
                        .lineLimit(2)
                    Button(action: {
                        onClearError()
                        onRetry()
                    }) {
                        HStack(spacing: 4) {
                            Image(systemName: "arrow.clockwise")
                                .font(.system(size: 12, weight: .semibold))
                            Text("Riprova")
                                .font(Theme.captionText())
                                .fontWeight(.semibold)
                        }
                        .foregroundColor(.white)
                        .padding(.horizontal, 14)
                        .padding(.vertical, 6)
                        .background(Theme.vibrantGreen)
                        .clipShape(Capsule())
                    }
                    .buttonStyle(.plain)
                }
            } else if let shareId = state.shareId {
                VStack(spacing: 10) {
                    // Code row — tap copia il codice
                    Button(action: {
                        UIPasteboard.general.string = shareId
                        HapticManager.impact(.medium)
                        withAnimation(.spring(response: 0.3, dampingFraction: 0.6)) {
                            onShareCodeCopied(true)
                        }
                        DispatchQueue.main.asyncAfter(deadline: .now() + 1.5) {
                            withAnimation(.easeOut(duration: 0.2)) {
                                onShareCodeCopied(false)
                            }
                        }
                    }) {
                        if state.shareCodeCopied {
                            HStack(spacing: 6) {
                                Image(systemName: "checkmark")
                                    .font(.system(size: 14, weight: .semibold))
                                    .foregroundColor(Theme.vibrantGreen)
                                Text("Codice copiato!")
                                    .font(Theme.bodySecondary())
                                    .fontWeight(.semibold)
                                    .foregroundColor(Theme.vibrantGreen)
                            }
                            .frame(height: 36)
                            .transition(.asymmetric(
                                insertion: .opacity.combined(with: .move(edge: .bottom)),
                                removal: .opacity.combined(with: .move(edge: .top))
                            ))
                        } else {
                            CodeBoxLabel(code: formatCode(shareId))
                                .transition(.asymmetric(
                                    insertion: .opacity.combined(with: .move(edge: .bottom)),
                                    removal: .opacity.combined(with: .move(edge: .top))
                                ))
                        }
                    }
                    .buttonStyle(.plain)
                    .contentShape(Rectangle())

                    // URL row (share.jsx:262-284) — schema nascosto nella UI,
                    // l'URL completo resta quello copiato/condiviso.
                    HStack(spacing: 8) {
                        Image(systemName: "globe")
                            .font(.system(size: 13))
                            .foregroundColor(.white.opacity(0.45))
                        Text(displayUrl(state.remoteShareUrl ?? ""))
                            .font(DLFont.mono(12.5))
                            .tracking(0.1)
                            .foregroundColor(DLColor.text)
                            .lineLimit(1)
                            .truncationMode(.middle)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .padding(.horizontal, 12)
                    .padding(.top, 6)
                    .padding(.bottom, 10)
                    .background(
                        RoundedRectangle(cornerRadius: 10, style: .continuous)
                            .fill(Color.black.opacity(0.3))
                    )
                    .overlay(
                        RoundedRectangle(cornerRadius: 10, style: .continuous)
                            .strokeBorder(Color.white.opacity(0.06), lineWidth: 0.5)
                    )

                    // Azioni: Copia + Condividi
                    if let url = state.remoteShareUrl {
                        HStack(spacing: 12) {
                            Button(action: {
                                copyToClipboard(url, isCopied: $linkCopied)
                            }) {
                                HStack(spacing: 8) {
                                    Image(systemName: linkCopied ? "checkmark" : "doc.on.doc")
                                        .font(.system(size: 14, weight: .semibold))
                                    Text(linkCopied ? "Copiato!" : "Copia link")
                                        .font(DLFont.display(13, weight: .semibold))
                                }
                                .foregroundColor(linkCopied ? Theme.accentGreen : .white.opacity(0.85))
                                .frame(maxWidth: .infinity)
                                .padding(.vertical, 11)
                                .background(
                                    RoundedRectangle(cornerRadius: 12, style: .continuous)
                                        .fill(linkCopied ? Theme.accentGreen.opacity(0.15) : Color.white.opacity(0.03))
                                )
                                .overlay(
                                    RoundedRectangle(cornerRadius: 12, style: .continuous)
                                        .strokeBorder(
                                            linkCopied ? Theme.accentGreen.opacity(0.4) : Color.white.opacity(0.08),
                                            lineWidth: 0.5
                                        )
                                )
                            }
                            .buttonStyle(ScaleButtonStyle())
                            .animation(.spring(response: 0.25, dampingFraction: 0.7), value: linkCopied)

                            ShareActionButton(linkText: url)
                        }
                    }

                    // Subtitle (share.jsx:311-317)
                    Text("Codice o link — funziona da qualsiasi rete")
                        .font(.system(size: 11.5))
                        .foregroundColor(DLColor.textDim)
                        .tracking(0.1)
                        .multilineTextAlignment(.center)
                        .frame(maxWidth: .infinity)
                        .padding(.top, 2)
                }
              } // end if shareId
            } // end Group

            // Overlay lifecycle WS di controllo: banner giallo durante i
            // retry automatici, banner arancione con bottone "Riconnetti"
            // quando i retry sono esauriti (stato `.lost`).
            reconnectOverlay
        }
    }

    @ViewBuilder
    private var reconnectOverlay: some View {
        switch reconnectUIState {
        case .active:
            EmptyView()

        case .reconnecting(let attempt, let max):
            HStack(spacing: 8) {
                ProgressView().scaleEffect(0.6)
                if attempt == 0 {
                    Text("Connessione remota persa — riconnessione…")
                        .font(Theme.captionText())
                        .foregroundColor(.yellow.opacity(0.9))
                } else {
                    Text(String(format: String(localized: "Riconnessione… %@/%@"), String(attempt), String(max)))
                        .font(Theme.captionText())
                        .foregroundColor(.yellow.opacity(0.9))
                }
                Spacer()
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 6)
            .background(Color.yellow.opacity(0.12), in: RoundedRectangle(cornerRadius: Theme.radiusSM))
            .transition(.opacity)

        case .lost:
            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 6) {
                    Image(systemName: "exclamationmark.triangle.fill")
                        .font(.system(size: 11))
                        .foregroundColor(.orange)
                    Text("Connessione remota persa")
                        .font(Theme.bodySecondary())
                        .fontWeight(.semibold)
                        .foregroundColor(.orange)
                    Spacer()
                }
                Text("Il link potrebbe non funzionare finché non riconnetti.")
                    .font(Theme.captionText())
                    .foregroundColor(.white.opacity(0.55))
                    .fixedSize(horizontal: false, vertical: true)
                Button(action: onManualReconnect) {
                    HStack(spacing: 4) {
                        Image(systemName: "arrow.clockwise")
                            .font(.system(size: 11, weight: .semibold))
                        Text("Riconnetti")
                            .font(Theme.captionText())
                            .fontWeight(.semibold)
                    }
                    .foregroundColor(.white)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 5)
                    .background(Theme.vibrantGreen)
                    .clipShape(Capsule())
                }
                .buttonStyle(.plain)
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 8)
            .background(Color.orange.opacity(0.12), in: RoundedRectangle(cornerRadius: Theme.radiusSM))
            .transition(.opacity)
        }
    }
}

// MARK: - Previews

#Preview("UnifiedRemoteCard - Connected") {
    ZStack {
        Theme.backgroundGradientStart.ignoresSafeArea()
        UnifiedRemoteCard(
            state: RemoteShareState(
                isRemoteConnecting: false,
                isRemoteConnected: true,
                isReRegistering: false,
                remoteIsUploading: false,
                remoteWsConnected: true,
                remoteShareUrl: "https://relay.example.com/t/ABCD1234",
                remoteError: nil,
                remoteDownloadCount: 3,
                remoteLastDownloadAgo: 15,
                shareCodeCopied: false,
                shareId: "ABCD1234"
            ),
            onRetry: {},
            onClearError: {},
            onShareCodeCopied: { _ in }
        )
    }
}
