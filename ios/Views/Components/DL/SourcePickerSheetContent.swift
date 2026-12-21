// SourcePickerSheetContent.swift
// Contenuto del bottom sheet "Scegli sorgente" — 3 tile File / Foto / Scatta.
// Usato da: tap sulla hero share card (home), tap su peer in "DROPLINK VICINI",
// send-again dalla TransferCompletedView. Presentato via DLSheetPresenter.
import SwiftUI

struct SourcePickerSheetContent: View {
    let onFile: () -> Void
    let onPhoto: () -> Void
    let onCamera: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            HStack(spacing: 8) {
                DLIcon.share.view(size: 18, color: DLColor.accent, stroke: 1.8)
                Text("Scegli sorgente")
                    .font(DLFont.display(17, weight: .semibold))
                    .foregroundStyle(DLColor.text)
                Spacer()
            }

            HStack(spacing: 10) {
                tile(icon: .folder, label: String(localized: "File")) {
                    DLSheetPresenter.shared.dismiss()
                    onFile()
                }
                tile(icon: .image, label: String(localized: "Foto")) {
                    DLSheetPresenter.shared.dismiss()
                    onPhoto()
                }
                tile(icon: .camera, label: String(localized: "Scatta")) {
                    DLSheetPresenter.shared.dismiss()
                    onCamera()
                }
            }
        }
    }

    private func tile(icon: DLIcon, label: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            VStack(spacing: 10) {
                icon.view(size: 22, color: DLColor.accent, stroke: 1.8)
                Text(label)
                    .font(DLFont.display(13, weight: .semibold))
                    .foregroundStyle(DLColor.text)
            }
            .frame(maxWidth: .infinity)
            .padding(.vertical, 22)
            .background(
                RoundedRectangle(cornerRadius: 16, style: .continuous)
                    .fill(Color.white.opacity(0.04))
            )
            .overlay(
                RoundedRectangle(cornerRadius: 16, style: .continuous)
                    .strokeBorder(Color.white.opacity(0.12), lineWidth: 1)
            )
        }
        .buttonStyle(.plain)
    }
}
