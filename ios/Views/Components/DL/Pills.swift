import SwiftUI

/// Pillola stat compatta (label uppercase sopra, valore mono sotto).
/// Usata negli header per file/totale/ultimo, statistiche rapide.
struct StatPill: View {
    let label: String
    let value: String
    var color: Color = DLColor.text

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(label)
                .font(DLFont.mono(9, weight: .bold))
                .tracking(1)
                .foregroundStyle(DLColor.textDim)
            Text(value)
                .font(DLFont.mono(13, weight: .bold))
                .foregroundStyle(color)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 10)
        .padding(.vertical, 8)
        .background(
            RoundedRectangle(cornerRadius: DLRadius.sm)
                .fill(Color.white.opacity(0.03))
        )
        .overlay(
            RoundedRectangle(cornerRadius: DLRadius.sm)
                .strokeBorder(DLColor.hairline, lineWidth: 0.5)
        )
    }
}

/// Cella key/value compatta (meta grid).
/// Usata per IP, PORT, ID, VERSIONE nella settings.
struct MetaKV: View {
    let k: String
    let v: String

    var body: some View {
        VStack(alignment: .leading, spacing: 1) {
            Text(k)
                .font(DLFont.mono(8.5, weight: .bold))
                .tracking(1)
                .foregroundStyle(DLColor.textDim)
            Text(v)
                .font(DLFont.mono(11))
                .foregroundStyle(DLColor.text)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 8)
        .padding(.vertical, 6)
        .background(
            RoundedRectangle(cornerRadius: 8)
                .fill(Color.black.opacity(0.25))
        )
        .overlay(
            RoundedRectangle(cornerRadius: 8)
                .strokeBorder(Color.white.opacity(0.04), lineWidth: 0.5)
        )
    }
}
