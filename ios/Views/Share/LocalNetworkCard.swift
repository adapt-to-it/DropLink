import SwiftUI

// MARK: - Local Network Card (shared between share & receive)

enum CardLayout {
    case expanded   // Share: QR grande centrato, layout verticale
    case compact    // Receive: QR piccolo affiancato al testo
}

struct LocalNetworkCard: View {
    let link: String?
    let description: String
    var layout: CardLayout = .compact
    var isQRExpanded: Bool = false
    var connectionType: ConnectionType = .wifi
    var showQR: Bool = true
    @Binding var isCopied: Bool
    var onQRTap: (() -> Void)? = nil
    var isExpanded: Binding<Bool> = .constant(true)

    private var networkIcon: String {
        switch connectionType {
        case .ethernet: return "network"
        case .cellular: return "antenna.radiowaves.left.and.right"
        case .wifi, .unknown: return "wifi"
        }
    }

    var body: some View {
        switch layout {
        case .expanded:
            // Share: nessun chrome proprio — la card esterna è ShareModeCardDL.
            // Renderizza solo il content (QR/link/azioni) o placeholder loading.
            Group {
                if let link {
                    expandedContent(link: link)
                } else {
                    HStack(spacing: 8) {
                        ProgressView().scaleEffect(0.8)
                        Text("Preparazione...")
                            .font(Theme.captionText())
                            .fontWeight(.medium)
                            .foregroundColor(.white.opacity(0.55))
                    }
                    .padding(.vertical, 8)
                    .frame(maxWidth: .infinity)
                }
            }

        case .compact:
            // Receive: mantiene header "RETE LOCALE" + chevron + .cardBase()
            VStack(spacing: 10) {
                Button {
                    isExpanded.wrappedValue.toggle()
                } label: {
                    HStack(spacing: 6) {
                        Image(systemName: networkIcon)
                            .font(.system(size: 11))
                            .foregroundColor(.white.opacity(0.55))
                        Text(String(localized: "RETE LOCALE"))
                            .font(Theme.captionText())
                            .fontWeight(.semibold)
                            .foregroundColor(.white.opacity(0.55))
                            .tracking(1.5)
                        Spacer()
                        Image(systemName: "chevron.down")
                            .font(.system(size: 12, weight: .semibold))
                            .foregroundColor(.white.opacity(0.35))
                            .rotationEffect(isExpanded.wrappedValue ? .degrees(0) : .degrees(-90))
                    }
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, Theme.spacingSM)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)

                if isExpanded.wrappedValue {
                    Rectangle()
                        .fill(Color.white.opacity(0.06))
                        .frame(height: 1)

                    if let link {
                        compactContent(link: link)
                    } else {
                        HStack(spacing: 8) {
                            ProgressView().scaleEffect(0.8)
                            Text("Preparazione...")
                                .font(Theme.captionText())
                                .fontWeight(.medium)
                                .foregroundColor(.white.opacity(0.55))
                        }
                        .padding(.vertical, 8)
                    }
                }
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 12)
            .cardBase()
        }
    }

    // MARK: - Expanded (Share)

    @ViewBuilder
    private func expandedContent(link: String) -> some View {
        VStack(spacing: 14) {
            // QR code grande centrato
            if showQR {
                InlineQRCodeView(
                    link: link,
                    size: 72,
                    fixedSize: 160
                )
            }

            // Descrizione centrata (share.jsx:154-159)
            Text(description)
                .font(.system(size: 12.5))
                .foregroundColor(.white.opacity(0.55))
                .lineSpacing(3)
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
                .padding(.horizontal, 8)

            // Riga link (share.jsx:162-183)
            HStack(spacing: 8) {
                Image(systemName: "globe")
                    .font(.system(size: 13))
                    .foregroundColor(.white.opacity(0.45))
                Text(link)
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
            HStack(spacing: 12) {
                Button(action: {
                    copyToClipboard(link, isCopied: $isCopied)
                }) {
                    HStack(spacing: 8) {
                        Image(systemName: isCopied ? "checkmark" : "doc.on.doc")
                            .font(.system(size: 14, weight: .semibold))
                        Text(isCopied ? String(localized: "Copiato!") : String(localized: "Copia link"))
                            .font(DLFont.display(13, weight: .semibold))
                    }
                    .foregroundColor(isCopied ? Theme.accentGreen : .white.opacity(0.85))
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 11)
                    .background(
                        RoundedRectangle(cornerRadius: 12, style: .continuous)
                            .fill(isCopied ? Theme.accentGreen.opacity(0.15) : Color.white.opacity(0.03))
                    )
                    .overlay(
                        RoundedRectangle(cornerRadius: 12, style: .continuous)
                            .strokeBorder(
                                isCopied ? Theme.accentGreen.opacity(0.4) : Color.white.opacity(0.08),
                                lineWidth: 0.5
                            )
                    )
                }
                .buttonStyle(ScaleButtonStyle())
                .animation(.spring(response: 0.25, dampingFraction: 0.7), value: isCopied)

                ShareActionButton(linkText: link)
            }
        }
        .padding(.top, 4)
    }

    // MARK: - Compact (Receive)

    @ViewBuilder
    private func compactContent(link: String) -> some View {
        HStack(alignment: .center, spacing: 12) {
            if showQR {
                InlineQRCodeView(
                    link: link,
                    size: 72,
                    isExpanded: isQRExpanded,
                    onTapToClose: { onQRTap?() }
                )
                .animation(.spring(response: 0.3, dampingFraction: 0.75), value: isQRExpanded)
                .onTapGesture {
                    if !isQRExpanded { onQRTap?() }
                }
            }

            VStack(alignment: .leading, spacing: 6) {
                Text(description)
                    .font(Theme.captionText())
                    .foregroundColor(.white.opacity(0.55))
                    .fixedSize(horizontal: false, vertical: true)

                HStack(spacing: 0) {
                    Button(action: {
                        copyToClipboard(link, isCopied: $isCopied)
                    }) {
                        HStack(spacing: 6) {
                            Image(systemName: "network")
                                .font(.system(size: 10))
                                .foregroundColor(.white.opacity(0.55))
                            Text(link)
                                .font(Theme.labelMono())
                                .foregroundColor(.white.opacity(0.55))
                                .lineLimit(1)
                                .truncationMode(.middle)
                            CopyLinkButton(linkText: link, isCopied: $isCopied)
                        }
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)

                    ShareLinkButton(linkText: link)
                }
            }
        }
    }
}
