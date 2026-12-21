import SwiftUI

/// Riga device (destinatario o mittente). Icona + nome + meta + chip stato.
struct DeviceRow: View {
    let icon: DLIcon
    let name: String
    let meta: String
    var status: String? = "ONLINE"
    var statusColor: Color = DLColor.ok
    var iconColor: Color = DLColor.accent

    var body: some View {
        HStack(spacing: 12) {
            ZStack {
                RoundedRectangle(cornerRadius: DLRadius.md, style: .continuous)
                    .fill(iconColor.opacity(0.14))
                RoundedRectangle(cornerRadius: DLRadius.md, style: .continuous)
                    .strokeBorder(iconColor.opacity(0.22), lineWidth: 0.5)
                icon.view(size: 20, color: iconColor, stroke: 1.7)
            }
            .frame(width: 42, height: 42)

            VStack(alignment: .leading, spacing: 2) {
                Text(name)
                    .font(DLFont.display(14, weight: .semibold))
                    .foregroundStyle(DLColor.text)
                Text(meta)
                    .font(DLFont.mono(10.5))
                    .tracking(0.2)
                    .foregroundStyle(DLColor.textDim)
            }
            Spacer(minLength: 0)
            if let status {
                StatusChip(text: status, color: statusColor)
            }
        }
    }
}

