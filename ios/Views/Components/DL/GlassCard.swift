import SwiftUI

/// Card di base DropLink. Porting da GlassCard React:
///   background: rgba(255,255,255,0.035) o color-mix(accent) per tint=.accent
///   border:     0.5px rgba(255,255,255,0.08) o color-mix(accent) per tint=.accent
///   boxShadow:  inset 0 1px 0 rgba(255,255,255,0.03)  (inner top highlight)
///               0 8px 28px -16px rgba(0,0,0,0.6)       (outer ambient)
///   backdropFilter: blur(18px) saturate(140%)          (glass reale)
///   cornerRadius: 20 (DLRadius.card)
///
/// Il "bordo luminoso" si ottiene sovrapponendo DUE stroke: uno hairline sul contorno
/// e una linea brillante nel bordo superiore (inner highlight). In SwiftUI non esiste
/// box-shadow inset → la simuliamo con un RoundedRectangle masked al top.
struct GlassCard<Content: View>: View {
    enum Tint { case neutral, accent, dark }

    var padding: CGFloat = DLSpace.cardPadding
    var style: DLTheme.GlassStyle = DLTheme.glass
    var tint: Tint = .neutral
    var active: Bool = false
    @ViewBuilder var content: () -> Content

    private var shape: RoundedRectangle {
        RoundedRectangle(cornerRadius: DLRadius.card, style: .continuous)
    }

    var body: some View {
        content()
            .padding(padding)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(glassBackground)
            .overlay(innerHighlight)     // bordo luminoso superiore (inset top)
            .overlay(outerStroke)        // hairline perimetrale
            .overlay(activeGlow)         // anello accent quando attiva
            .clipShape(shape)
            .shadow(color: .black.opacity(0.45), radius: 14, y: 8)   // ambient soft
            .shadow(color: activeShadowColor, radius: active ? 22 : 0, y: active ? 10 : 0)
    }

    // MARK: - Glass background (blur + tint)

    @ViewBuilder private var glassBackground: some View {
        ZStack {
            // Material reale → SwiftUI usa UIVisualEffectView sotto (saturate+blur).
            // Il suo rendering dipende da DLTheme.glass ("intenso" attivo).
            switch style {
            case .piatto:
                shape.fill(DLColor.cardFill)       // solo tinta, no blur
            case .rifinito:
                shape.fill(.ultraThinMaterial).opacity(0.85)
            case .intenso:
                shape.fill(.ultraThinMaterial)     // blur+saturate nativo iOS
            }

            // Tinta additiva sopra il material per rendere il "color-mix" del reference.
            shape.fill(tintFill)
        }
    }

    private var tintFill: Color {
        switch tint {
        case .neutral: return Color.white.opacity(0.035)
        case .accent:  return DLColor.accent.opacity(0.10)
        case .dark:    return Color.black.opacity(0.35)
        }
    }

    // MARK: - Bordo luminoso (inner highlight top)

    /// Linea bianca sottile sul bordo SUPERIORE per simulare
    /// `box-shadow: inset 0 1px 0 rgba(255,255,255,0.03)` del reference,
    /// rafforzata per essere visibile: il glass reale su sfondo scuro
    /// richiede un highlight più deciso per "staccare" la card.
    @ViewBuilder private var innerHighlight: some View {
        shape
            .strokeBorder(
                LinearGradient(
                    colors: [
                        Color.white.opacity(0.28),   // bordo alto: brillante
                        Color.white.opacity(0.06),   // metà: hairline
                        Color.white.opacity(0.00),   // basso: invisibile
                    ],
                    startPoint: .top,
                    endPoint: .bottom
                ),
                lineWidth: 1
            )
            .blendMode(.plusLighter)
            .allowsHitTesting(false)
    }

    // MARK: - Hairline perimetrale (outer stroke)

    private var strokeColor: Color {
        switch tint {
        case .neutral: return Color.white.opacity(0.10)
        case .accent:  return DLColor.accent.opacity(0.30)
        case .dark:    return Color.white.opacity(0.06)
        }
    }

    @ViewBuilder private var outerStroke: some View {
        shape.strokeBorder(strokeColor, lineWidth: 0.5)
    }

    // MARK: - Active ring (card selezionata)

    @ViewBuilder private var activeGlow: some View {
        if active {
            shape.strokeBorder(DLColor.accent.opacity(0.6), lineWidth: 1)
        }
    }

    private var activeShadowColor: Color {
        active ? DLColor.accent.opacity(0.35) : .clear
    }
}

// MARK: - cardBase modifier

extension View {
    func cardBase() -> some View {
        self
            .background(
                RoundedRectangle(cornerRadius: Theme.radiusLG)
                    .fill(LinearGradient(
                        colors: [Theme.surface1, Theme.surface2],
                        startPoint: .top, endPoint: .bottom
                    ))
            )
            .overlay(
                RoundedRectangle(cornerRadius: Theme.radiusLG)
                    .strokeBorder(LinearGradient(
                        colors: [Color.white.opacity(0.12), Color.white.opacity(0.04)],
                        startPoint: .top, endPoint: .bottom
                    ), lineWidth: 1)
            )
    }

    func cardElevated() -> some View {
        self
            .background(
                RoundedRectangle(cornerRadius: Theme.radiusMD)
                    .fill(Theme.surface2)
            )
            .overlay(
                RoundedRectangle(cornerRadius: Theme.radiusMD)
                    .strokeBorder(Color.white.opacity(0.08), lineWidth: 1)
            )
    }

    func infoToolbar<Content: View>(
        isPresented: Binding<Bool>,
        @ViewBuilder popoverContent: @escaping () -> Content
    ) -> some View {
        self.toolbar {
            ToolbarItem(placement: .navigationBarTrailing) {
                Button { isPresented.wrappedValue.toggle() } label: {
                    Image(systemName: "info.circle")
                        .font(.system(size: 16))
                        .foregroundColor(.white.opacity(0.7))
                }
                .accessibilityLabel("Informazioni su questa funzione")
                .popover(isPresented: isPresented, arrowEdge: .bottom) {
                    popoverContent()
                }
            }
        }
    }
}
