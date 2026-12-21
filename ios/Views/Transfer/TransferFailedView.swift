import SwiftUI

struct TransferFailedView: View {
    let session: TransferSession
    var onClose: () -> Void

    var body: some View {
        VStack(spacing: DLSpace.stackGap) {
                GlassCard(padding: 24) {
                    VStack(spacing: 14) {
                        ZStack {
                            Circle().fill(LinearGradient(
                                colors: [DLColor.danger.opacity(0.22), DLColor.danger.opacity(0.10)],
                                startPoint: .topLeading, endPoint: .bottomTrailing))
                            Circle().strokeBorder(DLColor.danger.opacity(0.4), lineWidth: 0.5)
                            DLIcon.x.view(size: 44, color: DLColor.danger)
                        }
                        .frame(width: 96, height: 96)
                        .shadow(color: DLColor.danger.opacity(0.4), radius: 16)

                        VStack(spacing: 6) {
                            Text("Trasferimento fallito")
                                .font(DLFont.display(26, weight: .bold))
                                .multilineTextAlignment(.center)
                                .foregroundStyle(DLColor.text)
                            Text(errorText(session.reason))
                                .font(DLFont.display(13.5))
                                .multilineTextAlignment(.center)
                                .foregroundStyle(DLColor.textDim)
                                .frame(maxWidth: 280)
                        }
                    }
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 6)
                }

                GlassCard {
                    VStack(alignment: .leading, spacing: 10) {
                        SectionHeaderDL(icon: .info, label: String(localized: "DETTAGLI ERRORE"))
                        VStack(spacing: 8) {
                            if session.totalBytes > 0 {
                                let pct = Int(Double(session.bytes) / Double(session.totalBytes) * 100)
                                MetaRow(key: String(localized: "AL"), value: "\(pct)% · \(FormatHelpers.fileSize(session.bytes)) / \(FormatHelpers.fileSize(session.totalBytes))")
                            }
                            if !session.peerName.isEmpty {
                                MetaRow(key: String(localized: "DEVICE"), value: session.peerName)
                            }
                        }
                    }
                }

                Spacer(minLength: 0)

                DLPrimaryButton(title: String(localized: "Fatto"), icon: .check, action: onClose)
                    .padding(.bottom, 8)
        }
        .padding(.horizontal, 16)
        .padding(.top, 24)
    }
}
