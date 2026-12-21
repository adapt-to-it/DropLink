import SwiftUI

/// Bottone primario pieno con gradient accent.
struct DLPrimaryButton: View {
    let title: String
    var icon: DLIcon? = nil
    var action: () -> Void = {}

    var body: some View {
        Button(action: action) {
            HStack(spacing: 8) {
                if let icon {
                    icon.view(size: 14, color: .white, stroke: 2.4)
                }
                Text(title)
                    .font(DLFont.display(13, weight: .semibold))
                    .foregroundStyle(.white)
            }
            .frame(maxWidth: .infinity)
            .padding(.vertical, 13)
            .background(
                RoundedRectangle(cornerRadius: DLRadius.lg)
                    .fill(DLColor.accentGradient)
            )
            .shadow(color: DLColor.accent.opacity(0.55), radius: 14, y: 6)
        }
        .buttonStyle(.plain)
    }
}

struct ScaleButtonStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .scaleEffect(configuration.isPressed ? 0.95 : 1)
            .opacity(configuration.isPressed ? 0.9 : 1)
            .brightness(configuration.isPressed ? -0.05 : 0)
            .animation(.spring(response: 0.2, dampingFraction: 0.7), value: configuration.isPressed)
    }
}

struct PrimaryButtonStyle: ButtonStyle {
    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.system(.callout, design: .rounded, weight: .semibold))
            .foregroundColor(isEnabled ? Theme.accentCyan : Theme.accentCyan.opacity(0.4))
            .frame(maxWidth: .infinity)
            .frame(height: 50)
            .background(
                RoundedRectangle(cornerRadius: Theme.radiusXL)
                    .fill(Theme.accentCyan.opacity(configuration.isPressed ? 0.3 : 0.2))
            )
            .overlay(
                RoundedRectangle(cornerRadius: Theme.radiusXL)
                    .strokeBorder(Theme.accentCyan.opacity(isEnabled ? 0.6 : 0.2), lineWidth: 1.5)
            )
            .scaleEffect(reduceMotion ? 1 : (configuration.isPressed ? 0.97 : 1))
            .opacity(reduceMotion && configuration.isPressed ? 0.75 : 1)
            .animation(.spring(response: 0.25, dampingFraction: 0.8), value: configuration.isPressed)
            .onChange(of: configuration.isPressed) { isPressed in
                if isPressed { HapticManager.impact(.medium) }
            }
    }
}

struct GlassButtonStyle: ButtonStyle {
    var color: Color
    @Environment(\.isEnabled) private var isEnabled

    func makeBody(configuration: Configuration) -> some View {
        let isPressed = configuration.isPressed

        configuration.label
            .padding(.vertical, 16)
            .padding(.horizontal, 30)
            .background(
                RoundedRectangle(cornerRadius: 30)
                    .fill(isEnabled
                        ? color.opacity(isPressed ? 0.25 : 0.3)
                        : Theme.cardBackground.opacity(0.75)
                    )
            )
            .overlay(disabledInsetOverlay)
            .overlay(enabledHighlightOverlay(isPressed: isPressed))
            .overlay(borderOverlay(isPressed: isPressed))
            .shadow(
                color: isEnabled && !isPressed ? color.opacity(0.3) : .clear,
                radius: 8, x: 0, y: 4
            )
            .shadow(
                color: isEnabled && !isPressed ? Color.black.opacity(0.2) : .clear,
                radius: 4, x: 0, y: 2
            )
            .opacity(isEnabled ? 1.0 : 0.5)
            .scaleEffect(isPressed ? 0.97 : 1)
            .animation(.spring(response: 0.2, dampingFraction: 0.7), value: isPressed)
            .animation(.easeInOut(duration: 0.25), value: isEnabled)
    }

    @ViewBuilder
    private var disabledInsetOverlay: some View {
        if !isEnabled {
            RoundedRectangle(cornerRadius: 30)
                .stroke(Color.gray.opacity(0.3), lineWidth: 1)
        }
    }

    @ViewBuilder
    private func enabledHighlightOverlay(isPressed: Bool) -> some View {
        if isEnabled {
            ZStack {
                if isPressed {
                    RoundedRectangle(cornerRadius: 30)
                        .stroke(Color.black.opacity(0.5), lineWidth: 2)
                        .blur(radius: 4)
                        .offset(y: 2)
                        .mask(RoundedRectangle(cornerRadius: 30).fill(.linearGradient(
                            colors: [.black, .black.opacity(0.3), .clear],
                            startPoint: .top,
                            endPoint: .bottom
                        )))
                }
                if !isPressed {
                    RoundedRectangle(cornerRadius: 30)
                        .strokeBorder(
                            LinearGradient(
                                colors: [
                                    Color.white.opacity(0.25),
                                    Color.white.opacity(0.0)
                                ],
                                startPoint: .top,
                                endPoint: .bottom
                            ),
                            lineWidth: 1
                        )
                }
            }
        }
    }

    private func borderOverlay(isPressed: Bool) -> some View {
        RoundedRectangle(cornerRadius: 30)
            .stroke(
                isEnabled
                    ? color.opacity(isPressed ? 0.2 : 0.4)
                    : Color.clear,
                lineWidth: 1
            )
    }
}
