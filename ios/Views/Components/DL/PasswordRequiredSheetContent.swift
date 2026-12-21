// PasswordRequiredSheetContent.swift
// Bottom sheet "Password richiesta" — presentato al receiver quando il mittente
// ha protetto il trasferimento. Port fedele a onboarding.jsx:220-264
// (PasswordInputSheet). Presentato via DLSheetPresenter.
import SwiftUI

struct PasswordRequiredSheetContent: View {
    @ObservedObject var vm: ContentViewModel

    @State private var password: String = ""
    @State private var passwordVisible: Bool = false

    private var senderName: String? { nil }
    private var errorMessage: String? { vm.remotePasswordError }

    private func onUnlock(_ pw: String) {
        vm.handlePasswordVerify(password: pw)
    }

    private func onCancel() {
        vm.cancelPasswordPrompt()
    }

    private var chipLabel: String {
        let name = (senderName ?? "").uppercased()
        return name.isEmpty ? String(localized: "PROTETTO") : String(format: String(localized: "PROTETTO · %@"), name)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack(spacing: 12) {
                Text("Password richiesta")
                    .font(DLFont.display(17, weight: .semibold))
                    .foregroundStyle(DLColor.text)
                Spacer()
                Button {
                    DLSheetPresenter.shared.dismiss()
                    onCancel()
                } label: {
                    ZStack {
                        RoundedRectangle(cornerRadius: 10, style: .continuous)
                            .fill(Color.white.opacity(0.04))
                        DLIcon.x.view(size: 14, color: DLColor.textDim, stroke: 1.8)
                    }
                    .frame(width: 30, height: 30)
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Chiudi")
            }

            // Chip "PROTETTO · NOME"
            HStack(spacing: 8) {
                DLIcon.lock.view(size: 14, color: DLColor.accent, stroke: 1.8)
                Text(chipLabel)
                    .font(DLFont.mono(10.5, weight: .bold))
                    .tracking(1.4)
                    .foregroundStyle(DLColor.accent)
                    .lineLimit(1)
                    .truncationMode(.tail)
            }

            // Descrizione
            Text("Il mittente ha protetto questo trasferimento. Inserisci la password per procedere.")
                .font(.system(size: 14))
                .foregroundStyle(DLColor.textDim)
                .lineSpacing(3)
                .fixedSize(horizontal: false, vertical: true)

            // Input
            VStack(alignment: .leading, spacing: 8) {
                Text("PASSWORD")
                    .font(DLFont.mono(10, weight: .bold))
                    .tracking(1.2)
                    .foregroundStyle(DLColor.textDim)

                HStack(spacing: 10) {
                    Image(systemName: "key")
                        .font(.system(size: 14, weight: .medium))
                        .foregroundColor(DLColor.textDim)

                    Group {
                        if passwordVisible {
                            TextField("••••••••", text: $password)
                                .textInputAutocapitalization(.never)
                                .autocorrectionDisabled()
                        } else {
                            SecureField("••••••••", text: $password)
                        }
                    }
                    .textFieldStyle(.plain)
                    .font(DLFont.mono(14))
                    .foregroundStyle(DLColor.text)

                    Button {
                        passwordVisible.toggle()
                    } label: {
                        DLIcon.eye.view(
                            size: 16,
                            color: passwordVisible ? DLColor.accent : DLColor.textDim,
                            stroke: 1.8
                        )
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel(passwordVisible ? "Nascondi password" : "Mostra password")
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 12)
                .background(
                    RoundedRectangle(cornerRadius: 12, style: .continuous)
                        .fill(Color.white.opacity(0.04))
                )
                .overlay(
                    RoundedRectangle(cornerRadius: 12, style: .continuous)
                        .strokeBorder(DLColor.accent.opacity(0.25), lineWidth: 0.8)
                )

                if let err = errorMessage, !err.isEmpty {
                    Text(err)
                        .font(DLFont.mono(11))
                        .foregroundColor(DLColor.danger)
                }
            }

            // Azioni
            HStack(spacing: 10) {
                Button(action: {
                    DLSheetPresenter.shared.dismiss()
                    onCancel()
                }) {
                    Text("Annulla")
                        .font(DLFont.display(15, weight: .semibold))
                        .foregroundStyle(DLColor.text)
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 14)
                        .background(
                            RoundedRectangle(cornerRadius: 14, style: .continuous)
                                .fill(Color.white.opacity(0.04))
                        )
                        .overlay(
                            RoundedRectangle(cornerRadius: 14, style: .continuous)
                                .strokeBorder(Color.white.opacity(0.12), lineWidth: 1)
                        )
                }
                .buttonStyle(.plain)

                Button(action: {
                    guard !password.isEmpty else { return }
                    onUnlock(password)
                }) {
                    Text("Sblocca")
                        .font(DLFont.display(15, weight: .semibold))
                        .foregroundStyle(.white)
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 14)
                        .background(
                            RoundedRectangle(cornerRadius: 14, style: .continuous)
                                .fill(password.isEmpty
                                      ? AnyShapeStyle(Color.white.opacity(0.08))
                                      : AnyShapeStyle(DLColor.accentGradient))
                        )
                        .shadow(
                            color: password.isEmpty ? .clear : DLColor.accent.opacity(0.45),
                            radius: 14, y: 6
                        )
                }
                .buttonStyle(.plain)
                .disabled(password.isEmpty)
            }
        }
    }
}
