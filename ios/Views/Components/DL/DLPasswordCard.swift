// DLPasswordCard.swift
// Card "Proteggi con password" canonica — usata in Home e Share.
// GlassCard con toggle DL, lock icon gradient quando attivo, editor password
// espandibile (SecureField/TextField + eye toggle) + strength bar 4-step.
import SwiftUI

struct DLPasswordCard: View {
    @Binding var isOn: Bool
    @Binding var password: String
    /// Quando true, il toggle è disabilitato (sempre on) e la card resta
    /// sempre espansa. Usato dal setting "Password obbligatoria".
    var forceOn: Bool = false

    @State private var passwordVisible: Bool = false

    var body: some View {
        GlassCard(padding: 14) {
            VStack(spacing: 14) {
                HStack(spacing: 12) {
                    ZStack {
                        RoundedRectangle(cornerRadius: 10, style: .continuous)
                            .fill(isOn
                                  ? AnyShapeStyle(DLColor.accentGradient)
                                  : AnyShapeStyle(Color.white.opacity(0.04)))
                        DLIcon.lock.view(
                            size: 16,
                            color: isOn ? .white : DLColor.textDim,
                            stroke: 1.8
                        )
                    }
                    .frame(width: 36, height: 36)
                    .shadow(color: isOn ? DLColor.accent.opacity(0.45) : .clear, radius: 8, y: 3)

                    VStack(alignment: .leading, spacing: 2) {
                        Text("Proteggi con password")
                            .font(DLFont.display(14, weight: .semibold))
                            .foregroundStyle(DLColor.text)
                        Text(isOn
                             ? String(localized: "AES-256-GCM · richiesta al destinatario")
                             : String(localized: "Opzionale · livello extra"))
                            .font(DLFont.mono(11.5))
                            .foregroundStyle(DLColor.textDim)
                            .lineLimit(2)
                            .fixedSize(horizontal: false, vertical: true)
                    }

                    Spacer()

                    DLToggle(isOn: Binding(
                        get: { isOn },
                        set: { newValue in
                            guard !forceOn else { return }
                            withAnimation(.spring(response: 0.38, dampingFraction: 0.78)) {
                                isOn = newValue
                                if !newValue { password = "" }
                            }
                        }
                    ))
                    .disabled(forceOn)
                    .opacity(forceOn ? 0.6 : 1)
                }

                if isOn || forceOn {
                    editor
                        .transition(.asymmetric(
                            insertion: .opacity
                                .combined(with: .move(edge: .top))
                                .combined(with: .scale(scale: 0.97, anchor: .top)),
                            removal: .opacity.combined(with: .move(edge: .top))
                        ))
                }
            }
        }
        .animation(.spring(response: 0.4, dampingFraction: 0.82), value: isOn)
    }

    // MARK: - Editor

    private var editor: some View {
        VStack(spacing: 10) {
            HStack(spacing: 10) {
                Group {
                    if passwordVisible {
                        TextField(String(localized: "Inserisci una password"), text: $password)
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                    } else {
                        SecureField(String(localized: "Inserisci una password"), text: $password)
                    }
                }
                .textFieldStyle(.plain)
                .font(DLFont.mono(14))
                .foregroundStyle(DLColor.text)
                .padding(.vertical, 12)
                .padding(.horizontal, 14)
                .background(
                    Color.white.opacity(0.04),
                    in: RoundedRectangle(cornerRadius: 12, style: .continuous)
                )
                .overlay(
                    RoundedRectangle(cornerRadius: 12, style: .continuous)
                        .strokeBorder(DLColor.accent.opacity(0.25), lineWidth: 0.8)
                )

                Button {
                    passwordVisible.toggle()
                } label: {
                    ZStack {
                        RoundedRectangle(cornerRadius: 12, style: .continuous)
                            .fill(Color.white.opacity(0.04))
                        DLIcon.eye.view(
                            size: 16,
                            color: passwordVisible ? DLColor.accent : DLColor.textDim,
                            stroke: 1.8
                        )
                    }
                    .frame(width: 44, height: 44)
                    .overlay(
                        RoundedRectangle(cornerRadius: 12, style: .continuous)
                            .strokeBorder(Color.white.opacity(0.08), lineWidth: 0.5)
                    )
                }
                .buttonStyle(.plain)
                .accessibilityLabel(passwordVisible ? String(localized: "Nascondi password") : String(localized: "Mostra password"))
            }

            strengthBar(strength: Self.passwordStrength(password))
        }
    }

    private func strengthBar(strength: Int) -> some View {
        HStack(spacing: 6) {
            ForEach(0..<4, id: \.self) { i in
                Capsule()
                    .fill(i < strength
                          ? AnyShapeStyle(DLColor.accentGradient)
                          : AnyShapeStyle(Color.white.opacity(0.06)))
                    .frame(height: 4)
            }
        }
        .animation(.easeInOut(duration: 0.2), value: strength)
    }

    static func passwordStrength(_ pw: String) -> Int {
        guard !pw.isEmpty else { return 0 }
        var score = 0
        if pw.count >= 6 { score += 1 }
        if pw.count >= 10 { score += 1 }
        if pw.range(of: "[A-Z]", options: .regularExpression) != nil
            && pw.range(of: "[a-z]", options: .regularExpression) != nil { score += 1 }
        if pw.range(of: "[0-9]", options: .regularExpression) != nil
            || pw.range(of: "[^A-Za-z0-9]", options: .regularExpression) != nil { score += 1 }
        return min(score, 4)
    }
}
