import SwiftUI

struct CompressionView: View {
    @Binding var isCompressing: Bool
    var progress: Double      // 0.0 ... 1.0
    var currentFile: String
    var processed: Int
    var total: Int
    var title: String = String(localized: "Preparando il file")
    var onCancel: () -> Void

    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        VStack(spacing: 32) {
                Spacer().frame(height: 60)
                Text(title)
                    .font(DLFont.display(32, weight: .bold))
                    .foregroundStyle(DLColor.accentGradient)

                GlassCard(padding: 18) {
                    VStack(spacing: 14) {
                        GeometryReader { geo in
                            ZStack(alignment: .leading) {
                                Capsule().fill(Color.black.opacity(0.35))
                                Capsule()
                                    .fill(DLColor.accentGradient)
                                    .frame(width: geo.size.width * CGFloat(max(0, min(1, progress))))
                                    .shadow(color: DLColor.accent.opacity(0.6), radius: 6)
                                    .animation(reduceMotion ? nil : .easeInOut(duration: 0.25), value: progress)
                            }
                        }
                        .frame(height: 8)
                        .accessibilityElement()
                        .accessibilityLabel("Avanzamento compressione")
                        .accessibilityValue("\(Int(progress * 100)) percento")

                        if !currentFile.isEmpty {
                            Text(currentFile)
                                .font(DLFont.mono(12))
                                .foregroundStyle(DLColor.textDim)
                                .lineLimit(1)
                                .truncationMode(.middle)
                        }

                        if total > 0 {
                            Text(String(format: String(localized: "%@ di %@ file"), String(processed), String(total)))
                                .font(DLFont.display(15, weight: .medium))
                                .foregroundStyle(DLColor.text)
                        }

                        Text("\(Int(progress * 100))%")
                            .font(DLFont.mono(16, weight: .bold))
                            .foregroundStyle(DLColor.accent)
                    }
                }
                .padding(.horizontal, 20)

                Spacer()

                Button(action: onCancel) {
                    Text("Annulla")
                        .font(DLFont.display(16, weight: .semibold))
                        .foregroundStyle(DLColor.danger)
                        .padding(.vertical, 12)
                        .padding(.horizontal, 24)
                        .contentShape(Rectangle())
                }
                .accessibilityHint("Interrompe la preparazione del file")
                .padding(.bottom, 24)
        }
        .onChange(of: isCompressing) { newValue in
            if !newValue { HapticManager.notify(.success) }
        }
    }
}
