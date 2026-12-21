import SwiftUI
import UIKit

// MARK: - Share Sheet Helper

/// Presenta UIActivityViewController costruendolo in background per evitare il hang
/// sul main thread causato dall'enumerazione sincrona delle app disponibili (~500ms).
/// Accetta qualsiasi array di `activityItems` (String, URL, ecc.).
func presentActivitySheet(_ items: [Any], onPresented: (() -> Void)? = nil) {
    DispatchQueue.global(qos: .userInitiated).async {
        let vc = UIActivityViewController(activityItems: items, applicationActivities: nil)
        DispatchQueue.main.async {
            guard let scene = UIApplication.shared.connectedScenes
                .compactMap({ $0 as? UIWindowScene })
                .first(where: { $0.activationState == .foregroundActive }),
                  let root = scene.windows.first(where: { $0.isKeyWindow })?.rootViewController
            else {
                onPresented?()
                return
            }
            var presenter = root
            while let presented = presenter.presentedViewController {
                presenter = presented
            }
            // iPad richiede sourceView per il popover
            if let pop = vc.popoverPresentationController {
                pop.sourceView = presenter.view
                pop.sourceRect = CGRect(x: presenter.view.bounds.midX, y: presenter.view.bounds.midY, width: 0, height: 0)
                pop.permittedArrowDirections = []
            }
            presenter.present(vc, animated: true) {
                onPresented?()
            }
        }
    }
}

// Convenienza per testo
func presentShareSheet(_ text: String) { presentActivitySheet([text]) }

// Convenienza per file
func presentFileShareSheet(_ fileURL: URL) { presentActivitySheet([fileURL]) }

// MARK: - Share Link Button

struct ShareLinkButton: View {
    let linkText: String
    @State private var isPresenting = false

    var body: some View {
        Button(action: {
            guard !isPresenting else { return }
            HapticManager.impact(.light)
            isPresenting = true
            presentActivitySheet([linkText]) {
                isPresenting = false
            }
        }) {
            Group {
                if isPresenting {
                    ProgressView()
                        .scaleEffect(0.6)
                        .tint(Theme.accentCyan)
                        .frame(width: 14, height: 14)
                } else {
                    Image(systemName: "square.and.arrow.up")
                        .font(.system(size: 14, weight: .semibold))
                        .foregroundColor(Theme.accentCyan)
                }
            }
            .frame(width: 44, height: 44)
            .background(
                Circle()
                    .fill(Theme.accentCyan.opacity(isPresenting ? 0.25 : 0.15))
                    .frame(width: 28, height: 28)
            )
            .contentShape(Rectangle())
            .animation(.easeInOut(duration: 0.15), value: isPresenting)
        }
        .buttonStyle(ScaleButtonStyle())
        .accessibilityLabel("Condividi link")
    }
}

// MARK: - Share Action Button (inline pill con icona + "Condividi")

/// Pill piena-larghezza con icona + label "Condividi". Usata nelle action row
/// di LocalNetworkCard/UnifiedRemoteCard. Replica il pattern del reference
/// `share.jsx` (grid 1fr 1fr + gradient accent bg).
struct ShareActionButton: View {
    let linkText: String
    @State private var isPresenting = false

    var body: some View {
        Button(action: {
            guard !isPresenting else { return }
            HapticManager.impact(.light)
            isPresenting = true
            presentActivitySheet([linkText]) {
                isPresenting = false
            }
        }) {
            HStack(spacing: 8) {
                if isPresenting {
                    ProgressView()
                        .scaleEffect(0.6)
                        .tint(Theme.accentCyan)
                } else {
                    Image(systemName: "square.and.arrow.up")
                        .font(.system(size: 14, weight: .semibold))
                        .foregroundColor(Theme.accentCyan)
                }
                Text("Condividi")
                    .font(DLFont.display(13, weight: .semibold))
                    .foregroundColor(Theme.accentCyan)
            }
            .frame(maxWidth: .infinity)
            .padding(.vertical, 11)
            .background(
                RoundedRectangle(cornerRadius: 12, style: .continuous)
                    .fill(
                        LinearGradient(
                            colors: [
                                Theme.accentCyan.opacity(0.22),
                                Theme.accentCyan.opacity(0.14)
                            ],
                            startPoint: .topLeading,
                            endPoint: .bottomTrailing
                        )
                    )
            )
            .overlay(
                RoundedRectangle(cornerRadius: 12, style: .continuous)
                    .strokeBorder(Theme.accentCyan.opacity(0.35), lineWidth: 0.5)
            )
            .shadow(color: Theme.accentCyan.opacity(0.35), radius: 10, y: 4)
            .contentShape(Rectangle())
        }
        .buttonStyle(ScaleButtonStyle())
        .accessibilityLabel("Condividi link")
    }
}

// MARK: - Copy Link Button (inline, no background)

struct CopyLinkButton: View {
    let linkText: String
    @Binding var isCopied: Bool

    init(linkText: String, isCopied: Binding<Bool>? = nil) {
        self.linkText = linkText
        self._isCopied = isCopied ?? .constant(false)
    }

    var body: some View {
        Image(systemName: isCopied ? "checkmark" : "doc.on.doc")
            .font(.system(size: 14, weight: .semibold))
            .foregroundColor(isCopied ? Theme.accentGreen : Theme.accentCyan)
            .frame(width: 44, height: 44)
            .background(
                Circle()
                    .fill(Theme.accentCyan.opacity(isCopied ? 0 : 0.15))
                    .frame(width: 28, height: 28)
            )
            .contentShape(Rectangle())
            .accessibilityLabel(isCopied ? "Link copiato" : "Copia link di condivisione")
    }
}

/// Copia testo nella clipboard con feedback visivo e tattile
func copyToClipboard(_ text: String, isCopied: Binding<Bool>) {
    UIPasteboard.general.string = text
    HapticManager.impact(.medium)
    withAnimation(.spring(response: 0.3, dampingFraction: 0.7)) {
        isCopied.wrappedValue = true
    }
    DispatchQueue.main.asyncAfter(deadline: .now() + 1.5) {
        withAnimation(.easeOut(duration: 0.4)) {
            isCopied.wrappedValue = false
        }
    }
}
