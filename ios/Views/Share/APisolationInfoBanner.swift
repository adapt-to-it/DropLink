import SwiftUI

// MARK: - AP Isolation Info Banner (inline)

struct APisolationInfoBanner: View {
    /// CTA del banner. In AP isolation il path consigliato è quello remoto
    /// (mostrato già espanso): il bottone offre lo switch inverso «Usa la rete
    /// locale». Presente solo quando il core suggerisce il fallback remoto
    /// (`suggest_remote` da `ap_isolation_changed`).
    var onUseLocal: (() -> Void)? = nil

    var body: some View {
        VStack(spacing: 8) {
            InlineBanner(
                tone: .warn,
                icon: .alert,
                title: String(localized: "AP Isolation rilevato"),
                message: String(localized: "La rete locale potrebbe non funzionare. Per maggiore affidabilità usa il codice remoto.")
            )

            if let onUseLocal {
                Button {
                    HapticManager.impact(.light)
                    onUseLocal()
                } label: {
                    HStack(spacing: 8) {
                        DLIcon.wifi.view(size: 14, color: DLColor.accent, stroke: 2)
                        Text("Usa la rete locale")
                            .font(DLFont.display(13, weight: .semibold))
                            .foregroundStyle(DLColor.accent)
                    }
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 11)
                    .background(
                        RoundedRectangle(cornerRadius: DLRadius.lg)
                            .fill(DLColor.accent.opacity(0.10))
                    )
                    .overlay(
                        RoundedRectangle(cornerRadius: DLRadius.lg)
                            .strokeBorder(DLColor.accent.opacity(0.25), lineWidth: 0.5)
                    )
                }
                .buttonStyle(.plain)
            }
        }
    }
}
