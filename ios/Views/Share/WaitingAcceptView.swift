import SwiftUI

/// Mostrato durante l'attesa di accettazione transfer request da un peer.
/// Usato dal sheet `vm.isWaitingAcceptance` in ContentView.
///
/// Timer "elapsed" visibile lato UI; il cancel automatico/timeout reale è
/// delegato al core (heartbeat che pulisce peer irraggiungibili).
struct WaitingAcceptView: View {
    var peerName: String
    var peerPlatform: String?
    var peerIp: String?
    var startedAt: Date?
    var onCancel: () -> Void

    @State private var pulse = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        ZStack {
            AmbientBackground()

            VStack(spacing: 28) {
                Spacer().frame(height: 60)
                Text("In attesa di accettazione…")
                    .font(DLFont.display(22, weight: .bold))
                    .foregroundStyle(DLColor.text)

                ZStack {
                    Circle().strokeBorder(DLColor.accent.opacity(0.15), lineWidth: 1).frame(width: 220, height: 220)
                    Circle().strokeBorder(DLColor.accent.opacity(0.3), lineWidth: 1)
                        .frame(width: 170, height: 170)
                        .scaleEffect(pulse ? 1.1 : 1)
                    Circle().strokeBorder(DLColor.accent.opacity(0.5), lineWidth: 1)
                        .frame(width: 120, height: 120)
                        .scaleEffect(pulse ? 1.15 : 1)
                    Circle().fill(DLColor.accent.opacity(0.18))
                        .frame(width: 80, height: 80)
                        .overlay(Circle().stroke(DLColor.accent, lineWidth: 1))
                    DLIcon.laptop.view(size: 38, color: DLColor.accent)
                }
                .animation(reduceMotion ? nil : .easeInOut(duration: 1.4).repeatForever(autoreverses: true),
                           value: pulse)
                .onAppear { if !reduceMotion { pulse = true } }

                GlassCard {
                    VStack(spacing: 6) {
                        Text(peerName)
                            .font(DLFont.display(16, weight: .semibold))
                            .foregroundStyle(DLColor.text)
                        HStack(spacing: 8) {
                            if let ip = peerIp {
                                Text(ip).font(DLFont.mono(11))
                            }
                            if let platform = peerPlatform {
                                Text("·").font(.system(size: 9))
                                Text(platform).font(DLFont.mono(11))
                            }
                        }
                        .foregroundStyle(DLColor.textDim)
                    }
                }
                .padding(.horizontal, 20)

                TimelineView(.periodic(from: .now, by: 1)) { context in
                    let elapsed: TimeInterval = {
                        guard let started = startedAt else { return 0 }
                        return max(0, context.date.timeIntervalSince(started))
                    }()
                    VStack(spacing: 4) {
                        Text(formatElapsed(elapsed))
                            .font(DLFont.mono(13, weight: .semibold))
                            .foregroundStyle(DLColor.textDim)
                            .monospacedDigit()
                    }
                }

                Spacer()

                Button("Annulla", action: onCancel)
                    .font(DLFont.display(16, weight: .semibold))
                    .foregroundStyle(DLColor.danger)
                    .padding(.bottom, 24)
            }
        }
    }

    private func formatElapsed(_ secs: TimeInterval) -> String {
        let total = Int(secs)
        let m = total / 60
        let s = total % 60
        return String(format: "%02d:%02d", m, s)
    }
}
