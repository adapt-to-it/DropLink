import SwiftUI

/// Pallino "live" animato — effetto radar (dot fisso + onda che si espande).
/// Porting da HTML keyframe `dl-pulse`:
///   0%   { scale(1)   opacity 0.5 }
///   80%  { scale(2.2) opacity 0   }
///   100% { scale(2.2) opacity 0   }  (hold → ritardo prima del loop)
///
/// Uso `TimelineView` invece di `@State + onAppear`: alcuni parent
/// (HStack con `@Published` che cambia → re-mount della subview) perdevano
/// l'`onAppear` originale e l'animazione non ripartiva. TimelineView
/// deriva il frame dal tempo corrente e non dipende da state/lifecycle.
///
/// Rispetta `accessibilityReduceMotion`: niente pulse se disabilitato.
struct LiveDot: View {
    var color: Color = DLColor.accent
    var size: CGFloat = 6
    /// Se true, pulsa con animazione opacity. Default `false` (statico).
    /// Tenere `false` a regime stabile è essenziale per la batteria: anche
    /// una sola animazione `repeatForever` tiene il render server SwiftUI
    /// attivo a 60-120 fps, e con AmbientBackground (gradient fullscreen)
    /// ricomposita l'intera home ad ogni frame (osservato: GPU 59%).
    var pulsing: Bool = false

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var animating = false

    private let duration: Double = 1.8

    var body: some View {
        Circle()
            .fill(color)
            .frame(width: size, height: size)
            .opacity(pulsing && !reduceMotion && animating ? 0.4 : 1.0)
            .task(id: pulsing && !reduceMotion) {
                guard pulsing, !reduceMotion else {
                    animating = false
                    return
                }
                animating = false
                withAnimation(.linear(duration: duration / 2).repeatForever(autoreverses: true)) {
                    animating = true
                }
            }
    }
}
