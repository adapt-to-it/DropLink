import SwiftUI

struct SplashView: View {
    @ObservedObject var vm: SplashViewModel

    var body: some View {
        ZStack {
            AmbientBackground()

            VStack(spacing: 28) {
                Spacer().frame(height: 40)

                VStack(spacing: 14) {
                    Image("AppIconImage")
                        .resizable()
                        .interpolation(.high)
                        .aspectRatio(contentMode: .fill)
                        .frame(width: 96, height: 96)
                        .clipShape(RoundedRectangle(cornerRadius: 22, style: .continuous))
                        .overlay(
                            RoundedRectangle(cornerRadius: 22, style: .continuous)
                                .strokeBorder(Color.white.opacity(0.08), lineWidth: 0.5)
                        )
                        .shadow(color: DLColor.accent.opacity(0.55), radius: 20, y: 6)
                        .accessibilityLabel("DropLink")

                    Text("DropLink")
                        .font(DLFont.display(28, weight: .bold))
                        .foregroundStyle(DLColor.text)
                }

                GlassCard(padding: 18) {
                    VStack(spacing: 4) {
                        ForEach(InitStep.allCases) { step in
                            StepRow(step: step, state: vm.state(for: step))
                        }
                    }
                }
                .padding(.horizontal, 20)

                Spacer()
            }
            .blur(radius: vm.permissionPrompt == nil ? 0 : 14)

            // Card modale sopra la sequenza di avvio sfocata.
            if let prompt = vm.permissionPrompt {
                Color.black.opacity(0.35).ignoresSafeArea()
                GlassCard(padding: 22) {
                    VStack(spacing: 14) {
                        Image(systemName: prompt.icon)
                            .font(.system(size: 34))
                            .foregroundStyle(DLColor.accent)
                        Text(prompt.title)
                            .font(DLFont.display(18, weight: .semibold))
                            .foregroundStyle(DLColor.text)
                        Text(prompt.message)
                            .font(DLFont.display(14))
                            .foregroundStyle(DLColor.textDim)
                            .multilineTextAlignment(.center)
                            .fixedSize(horizontal: false, vertical: true)
                        DLPrimaryButton(title: String(localized: "Continua"),
                                        action: vm.continuePermissionPrompt)
                    }
                }
                .padding(.horizontal, 28)
                .transition(.scale(scale: 0.92).combined(with: .opacity))
            }
        }
        .task { await vm.startInitialization() }
    }
}

private struct StepRow: View {
    let step: InitStep
    let state: StepState

    private var stateLabel: String {
        switch state {
        case .pending: return String(localized: "in attesa")
        case .running: return String(localized: "in corso")
        case .done:    return String(localized: "completato")
        case .failed:  return String(localized: "fallito")
        }
    }

    var body: some View {
        HStack(spacing: 12) {
            statusDot
            Image(systemName: step.icon)
                .font(.system(size: 14))
                .foregroundStyle(stepColor)
                .frame(width: 18, height: 18)
            Text(step.label)
                .font(DLFont.display(14.5, weight: .medium))
                .foregroundStyle(state == .pending ? Color.white.opacity(0.34) : DLColor.text)
            Spacer()
        }
        .padding(.horizontal, 6)
        .padding(.vertical, 10)
        .accessibilityElement(children: .combine)
        .accessibilityLabel("\(step.label), \(stateLabel)")
    }

    private var stepColor: Color {
        switch state {
        case .done:    return DLColor.ok
        case .running: return DLColor.accent
        case .failed:  return DLColor.danger
        case .pending: return Color.white.opacity(0.28)
        }
    }

    @ViewBuilder private var statusDot: some View {
        ZStack {
            switch state {
            case .done:
                Circle().fill(DLColor.ok.opacity(0.85)).frame(width: 22, height: 22)
                Image(systemName: "checkmark").font(.system(size: 11, weight: .bold)).foregroundStyle(.black)
            case .running:
                Circle().strokeBorder(DLColor.accent.opacity(0.5), lineWidth: 1).frame(width: 22, height: 22)
                ProgressView().progressViewStyle(.circular).tint(DLColor.accent).scaleEffect(0.55)
            case .failed:
                Circle().fill(DLColor.danger.opacity(0.85)).frame(width: 22, height: 22)
                Image(systemName: "xmark").font(.system(size: 11, weight: .bold)).foregroundStyle(.black)
            case .pending:
                Circle().fill(Color.white.opacity(0.02)).frame(width: 22, height: 22)
            }
        }
    }
}

#Preview {
    SplashView(vm: SplashViewModel()).preferredColorScheme(.dark)
}
