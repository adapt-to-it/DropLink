import SwiftUI

// MARK: - No Network View

struct NoNetworkView: View {
    var onRetry: () -> Void = {}

    var body: some View {
        VStack(spacing: 16) {
            Image(systemName: "wifi.slash")
                .font(.system(size: 48, weight: .regular))
                .foregroundStyle(DLColor.textDim)

            VStack(spacing: 6) {
                Text("Nessuna connessione")
                    .font(DLFont.display(20, weight: .semibold))
                    .foregroundStyle(DLColor.text)
                Text("Connettiti a una rete Wi-Fi o cellulare per continuare.")
                    .font(DLFont.display(14))
                    .foregroundStyle(DLColor.textDim)
                    .multilineTextAlignment(.center)
            }

            Button(action: onRetry) {
                Text("Riprova")
                    .font(DLFont.display(14, weight: .semibold))
                    .foregroundStyle(.white)
                    .padding(.horizontal, 18)
                    .padding(.vertical, 10)
                    .background(Capsule().fill(DLColor.accent))
            }
            .buttonStyle(.plain)
        }
        .padding(24)
    }
}
