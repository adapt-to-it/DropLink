import SwiftUI

// MARK: - OTP Input View (iOS)
// Sei caselle disegnate sotto un solo campo trasparente: il testo resta così com'è e lo legge il core.
// Un testo più lungo di un codice è un link, e il campo si vede al posto delle caselle.

struct OTPInputView: View {
    @Binding var text: String
    let isDisabled: Bool

    @FocusState private var focused: Bool
    private static let length = 6

    var body: some View {
        let isLink = text.count > Self.length
        ZStack {
            HStack(spacing: 8) {
                ForEach(0..<Self.length, id: \.self) { box($0) }
            }
            .opacity(isLink ? 0 : 1)
            .accessibilityHidden(true)

            TextField("", text: $text)
                .focused($focused)
                .font(.system(size: 15, design: .monospaced))
                .foregroundColor(isLink ? .white : .clear)
                .tint(isLink ? Theme.accentCyan : .clear)
                .keyboardType(.asciiCapable)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .disabled(isDisabled)
                .padding(.horizontal, 12)
                .frame(height: 52)
                .contentShape(Rectangle())
                .onTapGesture { focused = true }
                .accessibilityLabel(Text("Codice condivisione"))
        }
    }

    private func box(_ index: Int) -> some View {
        let chars = Array(text.uppercased())
        let char = index < chars.count ? String(chars[index]) : ""
        let active = focused && index == min(chars.count, Self.length - 1)
        return Text(char)
            .font(.system(size: 24, weight: .bold, design: .monospaced))
            .foregroundColor(.white)
            .frame(width: 44, height: 52)
            .background(
                RoundedRectangle(cornerRadius: Theme.radiusMD)
                    .fill(active ? Theme.surface3 : (char.isEmpty ? Theme.surface2 : Theme.accentCyan.opacity(0.15)))
            )
            .overlay(
                RoundedRectangle(cornerRadius: Theme.radiusMD)
                    .strokeBorder(
                        chars.count == Self.length ? Theme.accentGreen : (active ? Theme.accentCyan : Color.white.opacity(0.08)),
                        lineWidth: active ? 1.5 : 1
                    )
            )
    }
}

#Preview("OTPInputView") {
    ZStack {
        Theme.backgroundGradientStart.ignoresSafeArea()
        OTPInputView(text: .constant("ABC"), isDisabled: false)
    }
}
