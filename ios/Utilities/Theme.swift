import SwiftUI

enum Theme {
    // MARK: - Background
    static let backgroundGradientStart = Color(red: 0.1, green: 0.1, blue: 0.18)

    // MARK: - Cards & Surfaces
    static let cardBackground = Color(red: 0.12, green: 0.12, blue: 0.18)

    // MARK: - Surfaces
    static let surface1 = Color(red: 0.071, green: 0.071, blue: 0.110).opacity(0.15)
    static let surface2 = Color(red: 0.102, green: 0.102, blue: 0.149).opacity(0.15)
    static let surface3 = Color(red: 0.133, green: 0.133, blue: 0.180)

    // MARK: - Accent Colors
    static let vibrantGreen = Color(red: 0.2, green: 0.9, blue: 0.5)

    // MARK: - Accent Aliases
    static let accentCyan = Color(red: 0.220, green: 0.820, blue: 0.980)
    static let accentGreen = Color(red: 0.122, green: 0.910, blue: 0.478)
    static let accentRed = Color(red: 1.0, green: 0.267, blue: 0.227)

    // MARK: - Spacing
    static let spacingSM: CGFloat = 8
    static let spacingMD: CGFloat = 16

    // MARK: - Corner Radius
    static let radiusSM: CGFloat = 8
    static let radiusMD: CGFloat = 12
    static let radiusLG: CGFloat = 16
    static let radiusXL: CGFloat = 24

    // MARK: - Typography
    static func bodySecondary() -> Font {
        .system(.subheadline, design: .rounded, weight: .regular)
    }

    static func labelMono() -> Font {
        .system(.footnote, design: .monospaced, weight: .medium)
    }

    static func captionText() -> Font {
        .system(.caption, design: .rounded, weight: .regular)
    }
}
