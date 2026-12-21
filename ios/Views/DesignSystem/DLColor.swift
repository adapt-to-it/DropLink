import SwiftUI

/// Palette DropLink (porting prototipo). OKLCH originale → Display P3.
/// Accent attivo: cyan (oklch 0.82 0.14 210) → secondary (oklch 0.72 0.18 290).
enum DLColor {
    static let accent     = Color(.displayP3, red: 0.42, green: 0.82, blue: 0.93, opacity: 1)
    static let accent2    = Color(.displayP3, red: 0.63, green: 0.54, blue: 0.98, opacity: 1)
    // accent3 = oklch(0.78 0.17 155) dal reference HTML — hue 155 = verde acqua.
    // Intensità matched con accent (cyan): L alto + saturazione piena su P3.
    static let accent3    = Color(.displayP3, red: 0.20, green: 0.95, blue: 0.62, opacity: 1)
    static let violet     = accent2  // alias esplicito: viola = secondary accent

    static let ok         = Color(.displayP3, red: 0.36, green: 0.90, blue: 0.66, opacity: 1)
    static let warn       = Color(.displayP3, red: 1.00, green: 0.78, blue: 0.30, opacity: 1)
    static let danger     = Color(.displayP3, red: 1.00, green: 0.50, blue: 0.50, opacity: 1)

    static let bgTop      = Color(.displayP3, red: 0.04, green: 0.06, blue: 0.11, opacity: 1)
    static let bgBottom   = Color(.displayP3, red: 0.03, green: 0.04, blue: 0.09, opacity: 1)
    static let text       = Color.white
    static let textDim    = Color.white.opacity(0.56)
    static let textMuted  = Color.white.opacity(0.34)

    static let hairline   = Color.white.opacity(0.06)
    static let hairlineHi = Color.white.opacity(0.10)
    static let cardFill   = Color.white.opacity(0.025)

    static let accentGradient = LinearGradient(
        colors: [accent, accent2],
        startPoint: .topLeading,
        endPoint: .bottomTrailing
    )
}
