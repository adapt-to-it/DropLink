package app.droplink.android.ui.theme

import androidx.compose.ui.graphics.Color

/**
 * DropLink design tokens — versione Android.
 *
 * Accent: #41D686 (verde brand). Densità: comoda. Intensità: intenso. Texture: mesh.
 * Material 3 surface tokens dalla referenza Droplink APP android.
 */
object DLColors {

    // Brand accents
    val Accent = Color(0xFF41D686)
    val AccentSoft = Color(0xFF6FE3A6)
    val AccentDeep = Color(0xFF2BB46A)
    val Accent2 = Color(0xFFB57BFF)        // viola/magenta secondary (oklch derivato)
    val Accent3 = Color(0xFF41D686)        // = ok = brand

    // Status
    val Ok = Color(0xFF41D686)
    val Warn = Color(0xFFFFC83D)
    val Danger = Color(0xFFFF6B6B)
    val Info = Color(0xFF6BC8FF)

    // Surface (dark — primario)
    val Surface = Color(0xFF141218)
    val SurfaceContainer = Color(0xFF211F26)
    val SurfaceContainerHigh = Color(0xFF2B2930)
    val SurfaceContainerHighest = Color(0xFF36343B)

    // On-surface text
    val OnSurface = Color(0xFFE6E1E5)
    val OnSurfaceVariant = Color(0xFFCAC4D0)
    val OnSurfaceMuted = Color(0xBFCAC4D0)         // 0.75 alpha
    val OnSurfaceFaint = Color(0x80CAC4D0)         // 0.50 alpha

    // Outlines
    val Outline = Color(0xFF938F99)
    val OutlineVariant = Color(0xFF49454F)
    val Hairline = Color(0x33FFFFFF)               // 0.20 alpha bianco

    // Backgrounds (mesh + ambient)
    val MeshDot = Color(0x99FFFFFF)                // 0.60 alpha bianco per pattern mesh
    val AmbientGlow = Color(0x6641D686)            // accent glow ambient

    // Glass card
    val GlassFill = Color(0x14FFFFFF)              // ~0.08 alpha bianco
    val GlassStroke = Color(0x29FFFFFF)            // ~0.16 alpha bianco
}
