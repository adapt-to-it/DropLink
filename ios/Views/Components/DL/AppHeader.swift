import SwiftUI

/// Header interno app: back / titolo / info. Coerente con AppHeader dell'HTML.
struct AppHeader: View {
    var title: String? = nil
    var subtitle: String? = nil
    var onBack: (() -> Void)? = nil
    var onInfo: (() -> Void)? = nil
    var infoIcon: DLIcon = .info

    var body: some View {
        HStack(spacing: 12) {
            if let onBack {
                Button(action: onBack) {
                    ZStack {
                        Circle().fill(Color.white.opacity(0.04))
                        Circle().strokeBorder(DLColor.hairline, lineWidth: 0.5)
                        DLIcon.chevronLeft.view(size: 16, color: DLColor.text, stroke: 1.8)
                    }
                    .frame(width: 34, height: 34)
                }
                .buttonStyle(.plain)
            } else {
                // Logo/brand — asset LogoStilizzato (SVG) accanto al wordmark.
                HStack(spacing: 8) {
                    Image("LogoStilizzato")
                        .resizable()
                        .interpolation(.high)
                        .aspectRatio(contentMode: .fit)
                        .frame(width: 28, height: 28)
                        .shadow(color: DLColor.accent.opacity(0.6), radius: 8)

                    Text("DropLink")
                        .font(DLFont.display(17, weight: .bold))
                        .foregroundStyle(DLColor.text)
                }
            }

            Spacer(minLength: 0)

            if let title {
                Text(title)
                    .font(DLFont.display(15, weight: .semibold))
                    .foregroundStyle(DLColor.text)
            } else if let subtitle {
                HStack(spacing: 6) {
                    // Statico (no pulse): a size 4 la pulsazione è invisibile
                    // e contribuiva al CPU usage in home idle.
                    Circle()
                        .fill(DLColor.accent)
                        .frame(width: 4, height: 4)
                    Text(subtitle)
                        .font(DLFont.mono(10, weight: .semibold))
                        .tracking(1.2)
                        .foregroundStyle(DLColor.textDim)
                }
            }

            Spacer(minLength: 0)

            if let onInfo {
                Button(action: onInfo) {
                    ZStack {
                        Circle().fill(Color.white.opacity(0.04))
                        Circle().strokeBorder(DLColor.hairline, lineWidth: 0.5)
                        infoIcon.view(size: 16, color: DLColor.textDim, stroke: 1.8)
                    }
                    .frame(width: 34, height: 34)
                }
                .buttonStyle(.plain)
            } else {
                Color.clear.frame(width: 34, height: 34)
            }
        }
        .padding(.horizontal, 16)
        .padding(.top, 8)
        .padding(.bottom, 12)
    }
}
