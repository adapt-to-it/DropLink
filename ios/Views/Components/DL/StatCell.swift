import SwiftUI

/// Cella statistica compatta: LABEL piccolo mono + VALORE grande mono.
/// Usata nelle strip (VELOCITÀ, RIMANENTE, TEMPO, ecc.).
struct StatCell: View {
    let label: String
    let value: String
    var color: Color = DLColor.text

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(label).dlEyebrow()
            Text(value)
                .font(DLFont.mono(16, weight: .bold))
                .tracking(0.3)
                .foregroundStyle(color)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(
            RoundedRectangle(cornerRadius: DLRadius.md)
                .fill(Color.white.opacity(0.025))
        )
        .overlay(
            RoundedRectangle(cornerRadius: DLRadius.md)
                .strokeBorder(Color.white.opacity(0.05), lineWidth: 0.5)
        )
    }
}

/// Chip compatto (ONLINE, E2E, RICEVE) con pallino opzionale.
struct StatusChip: View {
    let text: String
    var color: Color = DLColor.ok
    var withDot: Bool = true

    var body: some View {
        HStack(spacing: 6) {
            if withDot { LiveDot(color: color, size: 5) }
            Text(text)
                .font(DLFont.mono(9.5, weight: .bold))
                .tracking(0.5)
                .foregroundStyle(color)
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 3)
        .background(
            RoundedRectangle(cornerRadius: 6)
                .fill(color.opacity(0.16))
        )
    }
}
