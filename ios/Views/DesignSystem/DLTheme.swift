import SwiftUI

/// Global design tokens DropLink (porting prototipo).
/// Configurazione attiva: accent=cyan, densità=comoda, glass=piatto, sfondo=mesh.
/// Namespace `DL` per non collidere con `Theme` legacy in Utilities/.
enum DLTheme {
    enum Density { case compatta, comoda }
    enum GlassStyle { case piatto, rifinito, intenso }
    enum Texture { case grid, mesh, aurora, dots, scanline, clean }

    static let density: Density = .comoda
    static let glass: GlassStyle = .piatto
    static let texture: Texture = .mesh

    static var densityScale: CGFloat { density == .compatta ? 0.9 : 1.0 }
}
