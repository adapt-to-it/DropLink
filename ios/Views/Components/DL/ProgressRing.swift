import SwiftUI

/// Ring di progresso con accent gradient.
/// - parameter value: percentuale `0...100` (NON 0...1). Valori fuori range vengono clampati.
struct ProgressRing: View {
    var value: Double
    var size: CGFloat = 180
    var stroke: CGFloat = 7

    var body: some View {
        ZStack {
            Circle().stroke(Color.white.opacity(0.06), lineWidth: stroke)
            Circle()
                .trim(from: 0, to: CGFloat(min(max(value, 0), 100) / 100))
                .stroke(DLColor.accentGradient,
                        style: StrokeStyle(lineWidth: stroke, lineCap: .round))
                .rotationEffect(.degrees(-90))
                .shadow(color: DLColor.accent.opacity(0.5), radius: 10)
                .animation(.easeOut(duration: 0.3), value: value)
        }
        .frame(width: size, height: size)
    }
}
