import SwiftUI

// MARK: - Device Name Prompt Sheet (primo avvio)

struct DeviceNamePromptSheet: View {
    static let maxLength = 32

    let initialName: String
    let onSave: (String) -> Void
    let onDismissForever: () -> Void

    @State private var editedName: String = ""

    private var trimmedName: String {
        editedName.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    var body: some View {
        ZStack {
            AmbientBackground()

            VStack(alignment: .leading, spacing: 20) {
                Spacer().frame(height: 12)

                HStack(spacing: 14) {
                    ZStack {
                        RoundedRectangle(cornerRadius: 14, style: .continuous)
                            .fill(DLColor.accent.opacity(0.18))
                            .frame(width: 52, height: 52)
                            .overlay(RoundedRectangle(cornerRadius: 14).stroke(DLColor.accent.opacity(0.45), lineWidth: 1))
                        DLIcon.device.view(size: 26, color: DLColor.accent)
                    }
                    VStack(alignment: .leading, spacing: 3) {
                        Text("Come ti chiami?")
                            .font(DLFont.display(20, weight: .bold))
                            .foregroundStyle(DLColor.text)
                        Text("Questo nome apparirà agli altri dispositivi vicini")
                            .font(DLFont.display(12.5))
                            .foregroundStyle(DLColor.textDim)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }

                VStack(alignment: .leading, spacing: 10) {
                    Text("NOME DISPOSITIVO").dlEyebrow()
                    HStack {
                        DLIcon.device.view(size: 16, color: DLColor.accent)
                        TextField("Es. iPhone di Marco", text: $editedName)
                            .textFieldStyle(.plain)
                            .font(DLFont.display(16, weight: .medium))
                            .foregroundStyle(DLColor.text)
                            .autocorrectionDisabled()
                            .textInputAutocapitalization(.words)
                            .onChange(of: editedName) { newValue in
                                if newValue.count > Self.maxLength {
                                    editedName = String(newValue.prefix(Self.maxLength))
                                }
                            }
                    }
                    .padding(14)
                    .background(Color.white.opacity(0.04), in: RoundedRectangle(cornerRadius: 12))
                    .overlay(RoundedRectangle(cornerRadius: 12).stroke(DLColor.accent.opacity(0.35), lineWidth: 1))

                    Text(String(format: String(localized: "%lld/%lld caratteri"), editedName.count, Self.maxLength))
                        .font(DLFont.mono(10.5))
                        .foregroundStyle(DLColor.textDim)
                }

                Spacer()

                DLPrimaryButton(title: String(localized: "Salva e continua")) {
                    if !trimmedName.isEmpty {
                        onSave(trimmedName)
                    }
                }

                Button(action: onDismissForever) {
                    Text(String(localized: "Non chiedere più"))
                        .font(DLFont.display(12))
                        .foregroundStyle(DLColor.textMuted)
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 8)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
            .padding(20)
        }
        .onAppear { editedName = initialName }
    }
}
