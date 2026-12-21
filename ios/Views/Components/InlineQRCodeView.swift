import SwiftUI

/// QR code con due modalità:
/// - modalità fissa (`fixedSize`): QR grande fisso, nessuna interazione espandi/comprimi
/// - modalità compatta/espansa (`size` + `isExpanded`): QR piccolo con toggle expand
///
/// Il rendering è sincrono via `QRCodeCanvasView`: il primo frame mostra già
/// il QR finale, niente async, niente placeholder.
struct InlineQRCodeView: View {
    let link: String
    let size: CGFloat          // dimensione compatta (tipicamente 72)
    var isExpanded: Bool = false
    var onTapToClose: (() -> Void)? = nil  // callback al parent per toggle
    var fixedSize: CGFloat? = nil          // se impostato, usa layout fisso senza expand

    @Environment(\.accessibilityReduceMotion) var reduceMotion

    private var expandedSize: CGFloat {
        min(UIScreen.main.bounds.width * 0.55, 240)
    }

    var body: some View {
        Group {
            if let fixed = fixedSize {
                fixedBody(fixed: fixed)
            } else {
                compactBody()
            }
        }
    }

    // MARK: - Fixed mode

    private func fixedBody(fixed: CGFloat) -> some View {
        QRCodeCanvasView(link: link)
            .frame(width: fixed, height: fixed)
            .padding(Theme.spacingMD)
            .background(Color.white)
            .clipShape(RoundedRectangle(cornerRadius: Theme.radiusLG))
            .overlay(
                RoundedRectangle(cornerRadius: Theme.radiusLG)
                    .strokeBorder(Theme.accentCyan.opacity(0.25), lineWidth: 1.5)
            )
            .accessibilityLabel("QR code di condivisione")
    }

    // MARK: - Compact / expanded mode

    private func compactBody() -> some View {
        VStack(spacing: Theme.spacingSM) {
            ZStack {
                QRCodeCanvasView(link: link)
                    .frame(
                        width: isExpanded ? expandedSize : size,
                        height: isExpanded ? expandedSize : size
                    )
                    .padding(isExpanded ? Theme.spacingMD : 4)
                    .background(Color.white)
                    .clipShape(RoundedRectangle(cornerRadius: isExpanded ? Theme.radiusLG : 8))
                    .overlay(expandedBorder())

                if !isExpanded {
                    Image(systemName: "magnifyingglass.circle.fill")
                        .font(.system(size: 16))
                        .foregroundStyle(.white, Theme.accentCyan)
                        .shadow(color: .black.opacity(0.3), radius: 2, x: 0, y: 1)
                        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                        .offset(x: -10, y: -10)
                }
            }
            .animation(reduceMotion ? nil : .spring(response: 0.4, dampingFraction: 0.75), value: isExpanded)
            .onTapGesture {
                if isExpanded {
                    HapticManager.impact(.light)
                    onTapToClose?()
                }
            }
            .accessibilityLabel(isExpanded ? "Riduci QR code" : "Espandi QR code")

            if isExpanded {
                Image(systemName: "chevron.down")
                    .font(.system(size: 16, weight: .medium))
                    .foregroundColor(.white.opacity(0.4))
                    .transition(.opacity)
            }
        }
    }

    @ViewBuilder
    private func expandedBorder() -> some View {
        if isExpanded {
            RoundedRectangle(cornerRadius: Theme.radiusLG)
                .strokeBorder(Theme.accentCyan.opacity(0.3), lineWidth: 1.5)
        }
    }
}
