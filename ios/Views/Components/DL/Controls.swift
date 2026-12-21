import SwiftUI

/// Toggle custom DropLink — track hairline + knob glow accent.
/// Sizes: .sm (36x22), .md (44x26)
struct DLToggle: View {
    @Binding var isOn: Bool
    enum Size { case sm, md
        var w: CGFloat { self == .sm ? 36 : 44 }
        var h: CGFloat { self == .sm ? 22 : 26 }
        var knob: CGFloat { self == .sm ? 17 : 21 }
    }
    var size: Size = .md

    var body: some View {
        Button {
            withAnimation(.spring(response: 0.3, dampingFraction: 0.75)) { isOn.toggle() }
        } label: {
            ZStack(alignment: isOn ? .trailing : .leading) {
                Capsule()
                    .fill(isOn ? AnyShapeStyle(DLColor.accentGradient)
                              : AnyShapeStyle(Color.white.opacity(0.08)))
                    .frame(width: size.w, height: size.h)
                    .overlay(
                        Capsule().strokeBorder(
                            isOn ? DLColor.accent.opacity(0.4) : Color.white.opacity(0.08),
                            lineWidth: 0.5)
                    )
                Circle()
                    .fill(Color.white)
                    .frame(width: size.knob, height: size.knob)
                    .shadow(color: .black.opacity(0.3), radius: 3, y: 1)
                    .padding(.horizontal, (size.h - size.knob) / 2)
            }
        }
        .buttonStyle(.plain)
    }
}

/// Divider hairline (0.5 px semi-trasparente).
struct DLDivider: View {
    var color: Color = Color.white.opacity(0.05)
    var body: some View {
        Rectangle().fill(color).frame(height: 0.5)
    }
}

/// Empty state (icona grande, titolo, descrizione).
struct EmptyState: View {
    let icon: DLIcon
    let title: String
    let description: String

    var body: some View {
        VStack(spacing: 10) {
            ZStack {
                Circle()
                    .fill(Color.white.opacity(0.03))
                    .frame(width: 64, height: 64)
                icon.view(size: 26, color: DLColor.textDim, stroke: 1.7)
            }
            Text(title)
                .font(DLFont.display(15, weight: .semibold))
                .foregroundStyle(DLColor.text)
            Text(description)
                .font(DLFont.display(12.5))
                .foregroundStyle(DLColor.textDim)
                .multilineTextAlignment(.center)
                .frame(maxWidth: 240)
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 16)
    }
}

/// Sheet modale stile DropLink (backdrop + card + dismiss).
struct SheetFrame<Content: View>: View {
    let title: String
    var onDismiss: (() -> Void)? = nil
    @ViewBuilder var content: () -> Content

    var body: some View {
        ZStack(alignment: .bottom) {
            Color.black.opacity(0.55)
                .ignoresSafeArea()
                .onTapGesture { onDismiss?() }

            VStack(alignment: .leading, spacing: 0) {
                HStack {
                    Text(title)
                        .font(DLFont.display(17, weight: .semibold))
                        .foregroundStyle(DLColor.text)
                    Spacer()
                    if let onDismiss {
                        Button(action: onDismiss) {
                            DLIcon.x.view(size: 16, color: DLColor.textDim, stroke: 2)
                                .frame(width: 32, height: 32)
                                .background(Color.white.opacity(0.04))
                                .clipShape(Circle())
                        }.buttonStyle(.plain)
                    }
                }
                .padding(.horizontal, 20)
                .padding(.top, 18)
                .padding(.bottom, 14)

                VStack(alignment: .leading, spacing: 0) { content() }
                    .padding(.horizontal, 20)
                    .padding(.bottom, 24)
            }
            .frame(maxWidth: .infinity)
            .background(
                UnevenRoundedRectangle(
                    topLeadingRadius: 24, bottomLeadingRadius: 0,
                    bottomTrailingRadius: 0, topTrailingRadius: 24,
                    style: .continuous
                )
                .fill(Color(.displayP3, red: 0.04, green: 0.06, blue: 0.11, opacity: 1))
            )
            .overlay(
                UnevenRoundedRectangle(
                    topLeadingRadius: 24, bottomLeadingRadius: 0,
                    bottomTrailingRadius: 0, topTrailingRadius: 24,
                    style: .continuous
                )
                .strokeBorder(Color.white.opacity(0.08), lineWidth: 0.5)
            )
            .shadow(color: .black.opacity(0.5), radius: 40, y: -10)
        }
    }
}

/// Inline banner (warn/info/danger) — usato per AP isolation, errori, avvisi.
struct InlineBanner: View {
    enum Tone { case warn, info, danger
        var color: Color {
            switch self {
            case .warn: return DLColor.warn
            case .info: return DLColor.accent
            case .danger: return DLColor.danger
            }
        }
    }
    let tone: Tone
    let icon: DLIcon
    let title: String
    let message: String

    var body: some View {
        HStack(alignment: .top, spacing: 12) {
            icon.view(size: 20, color: tone.color, stroke: 1.9)
                .padding(.top, 2)
            VStack(alignment: .leading, spacing: 4) {
                Text(title)
                    .font(DLFont.display(14, weight: .semibold))
                    .foregroundStyle(DLColor.text)
                Text(message)
                    .font(DLFont.display(12.5))
                    .foregroundStyle(DLColor.textDim)
                    .lineSpacing(2)
            }
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(
            RoundedRectangle(cornerRadius: DLRadius.lg)
                .fill(tone.color.opacity(0.08))
        )
        .overlay(
            RoundedRectangle(cornerRadius: DLRadius.lg)
                .strokeBorder(tone.color.opacity(0.25), lineWidth: 0.5)
        )
    }
}
