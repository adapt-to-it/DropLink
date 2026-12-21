import SwiftUI

struct AmbientBackground: View {
    var texture: DLTheme.Texture = DLTheme.texture

    var body: some View {
        ZStack {
            baseGradient

            // Tutte le varianti compilate; DLTheme.texture sceglie a boot — non rimuovere casi inutilizzati.
            switch texture {
            case .grid:     GridTexture()
            case .mesh:     MeshTexture()
            case .aurora:   AuroraTexture()
            case .dots:     DotsTexture()
            case .scanline: ScanlineTexture()
            case .clean:    EmptyView()
            }
        }
        .ignoresSafeArea()
    }

    private var baseGradient: some View {
        ZStack {
            // Base scura SOTTO — riempie il rect altrimenti i radial galleggiano sul transparent.
            LinearGradient(colors: [DLColor.bgTop, DLColor.bgBottom],
                           startPoint: .top, endPoint: .bottom)
            // Aloni accent localizzati (come primitives.jsx Ambient) — opacity
            // basse + endRadius corti per lasciare il resto quasi nero come HTML.
            RadialGradient(colors: [DLColor.accent.opacity(0.56), .clear],
                           center: .init(x: 0.2, y: 0.0), startRadius: 0, endRadius: 360)
            RadialGradient(colors: [DLColor.accent2.opacity(0.44), .clear],
                           center: .init(x: 1.0, y: 0.3), startRadius: 0, endRadius: 340)
            RadialGradient(colors: [DLColor.accent3.opacity(0.44), .clear],
                           center: .init(x: 0.8, y: 1.0), startRadius: 0, endRadius: 320)
        }
    }
}

struct GridTexture: View {
    var spacing: CGFloat = 28
    var body: some View {
        Canvas { ctx, size in
            let color = Color.white.opacity(0.6)
            var path = Path()
            var x: CGFloat = 0
            while x <= size.width {
                path.move(to: CGPoint(x: x, y: 0))
                path.addLine(to: CGPoint(x: x, y: size.height))
                x += spacing
            }
            var y: CGFloat = 0
            while y <= size.height {
                path.move(to: CGPoint(x: 0, y: y))
                path.addLine(to: CGPoint(x: size.width, y: y))
                y += spacing
            }
            ctx.stroke(path, with: .color(color), lineWidth: 0.5)
        }
        .opacity(0.10)
        .mask(RadialGradient(colors: [.black, .clear], center: .center, startRadius: 0, endRadius: 520))
    }
}

struct MeshTexture: View {
    var body: some View {
        // RIMOSSO `.blur(radius: 20)` su layer fullscreen: era il principale
        // contributore a GPU 37% in home idle (Gaussian convolution offscreen
        // pass ricomposto ad ogni redraw del root). I radial gradient hanno
        // già un falloff morbido senza bisogno del blur extra. endRadius
        // leggermente aumentati per compensare la perdita visiva del blur.
        ZStack {
            RadialGradient(colors: [DLColor.accent.opacity(0.16), .clear],
                           center: .init(x: 0.1, y: 0.1), startRadius: 0, endRadius: 380)
            RadialGradient(colors: [DLColor.accent2.opacity(0.16), .clear],
                           center: .init(x: 0.95, y: 0.5), startRadius: 0, endRadius: 420)
            RadialGradient(colors: [DLColor.accent3.opacity(0.12), .clear],
                           center: .init(x: 0.5, y: 1.05), startRadius: 0, endRadius: 400)
        }
    }
}

struct AuroraTexture: View {
    var body: some View {
        ZStack {
            AngularGradient(gradient: Gradient(colors: [
                .clear, DLColor.accent.opacity(0.35), DLColor.accent2.opacity(0.30), .clear
            ]), center: .init(x: 0.5, y: 0.2))
            .blur(radius: 48).opacity(0.9)

            AngularGradient(gradient: Gradient(colors: [
                .clear, DLColor.accent3.opacity(0.22), DLColor.accent.opacity(0.22), .clear
            ]), center: .init(x: 0.5, y: 0.9))
            .blur(radius: 60).opacity(0.7)
        }
    }
}

struct DotsTexture: View {
    var body: some View {
        Canvas { ctx, size in
            let step: CGFloat = 16
            var y: CGFloat = 0
            while y <= size.height {
                var x: CGFloat = 0
                while x <= size.width {
                    let r = CGRect(x: x, y: y, width: 1.6, height: 1.6)
                    ctx.fill(Path(ellipseIn: r), with: .color(.white.opacity(0.7)))
                    x += step
                }
                y += step
            }
        }
        .opacity(0.15)
        .mask(RadialGradient(colors: [.black, .clear], center: .center, startRadius: 0, endRadius: 520))
    }
}

struct ScanlineTexture: View {
    var body: some View {
        GeometryReader { geo in
            Canvas { ctx, size in
                var y: CGFloat = 0
                while y < size.height {
                    let rect = CGRect(x: 0, y: y, width: size.width, height: 0.5)
                    ctx.fill(Path(rect), with: .color(.white))
                    y += 2.5
                }
            }
            .frame(width: geo.size.width, height: geo.size.height)
        }
        .opacity(0.04)
    }
}

/// PRNG deterministico (xorshift64*) — stessa pattern di grain a ogni render.
/// Senza seed fisso ogni body refresh del parent ridisegna grain → flicker + CPU sprecata.
private struct SeededRNG: RandomNumberGenerator {
    var state: UInt64
    mutating func next() -> UInt64 {
        state ^= state << 13
        state ^= state >> 7
        state ^= state << 17
        return state &* 0x2545_F491_4F6C_DD1D
    }
}

