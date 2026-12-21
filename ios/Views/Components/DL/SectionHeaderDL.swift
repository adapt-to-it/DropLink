import SwiftUI

/// Header "eyebrow" standard per le card: icona piccola + label mono uppercase.
struct SectionHeaderDL: View {
    let icon: DLIcon
    let label: String
    var color: Color = DLColor.textDim

    var body: some View {
        HStack(spacing: 8) {
            icon.view(size: 12, color: color, stroke: 1.8)
            Text(label)
                .dlEyebrow(color)
        }
    }
}

/// Piccola pillola di stato (KEY · VALUE) usata nelle dettaglio card.
struct MetaRow: View {
    let key: String
    let value: String

    var body: some View {
        HStack(spacing: 10) {
            Text(key)
                .dlEyebrow()
                .frame(minWidth: 58, alignment: .leading)
            Text(value)
                .font(DLFont.mono(12))
                .foregroundStyle(DLColor.text)
                .tracking(0.2)
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 8)
        .background(
            RoundedRectangle(cornerRadius: DLRadius.sm)
                .fill(Color.black.opacity(0.25))
        )
        .overlay(
            RoundedRectangle(cornerRadius: DLRadius.sm)
                .strokeBorder(Color.white.opacity(0.04), lineWidth: 0.5)
        )
    }
}
