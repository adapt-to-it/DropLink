import SwiftUI

/// Font scale DropLink. Display = SF Pro, Mono = SF Mono (JetBrainsMono → PR successiva).
enum DLFont {
    static func display(_ size: CGFloat, weight: Font.Weight = .semibold) -> Font {
        .system(size: size, weight: weight, design: .default)
    }

    static func mono(_ size: CGFloat, weight: Font.Weight = .regular) -> Font {
        .system(size: size, weight: weight, design: .monospaced)
    }

    struct EyebrowStyle: ViewModifier {
        var color: Color = DLColor.textDim
        func body(content: Content) -> some View {
            content
                .font(DLFont.mono(10, weight: .bold))
                .tracking(1.6)
                .foregroundStyle(color)
                .textCase(.uppercase)
        }
    }
}

extension View {
    func dlEyebrow(_ color: Color = DLColor.textDim) -> some View {
        modifier(DLFont.EyebrowStyle(color: color))
    }
}
