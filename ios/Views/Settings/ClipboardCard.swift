import SwiftUI
import UniformTypeIdentifiers

/// Card «Appunti condivisi» nelle Impostazioni: abbinamento, dispositivi e invio.
/// La modalità abbinamento è attiva solo mentre la card è visibile, accesa e l'app è in primo piano.
struct ClipboardCard: View {
    @ObservedObject private var clipboard = ClipboardManager.shared
    @Environment(\.scenePhase) private var scenePhase

    private var enabled: Bool { clipboard.state?.enabled ?? false }
    private var pairingWanted: Bool { enabled && scenePhase == .active }

    var body: some View {
        GlassCard(padding: 16) {
            VStack(alignment: .leading, spacing: 14) {
                SectionHeaderDL(icon: .copy, label: String(localized: "APPUNTI CONDIVISI"))
                HStack(spacing: 12) {
                    DLIcon.copy.view(size: 18, color: DLColor.accent)
                    VStack(alignment: .leading, spacing: 3) {
                        Text(String(localized: "Appunti condivisi"))
                            .font(DLFont.display(14, weight: .medium))
                            .foregroundStyle(DLColor.text)
                        Text(String(localized: "Ciò che copi sugli altri dispositivi arriva quando apri DropLink"))
                            .font(DLFont.display(11.5))
                            .foregroundStyle(DLColor.textDim)
                    }
                    Spacer()
                    DLToggle(isOn: Binding(
                        get: { enabled },
                        set: { clipboard.setEnabled($0) }
                    ))
                }

                if enabled {
                    DLDivider()
                    sendRow
                    DLDivider()
                    devicesSection
                    DLDivider()
                    nearbySection
                    if let pair = clipboard.pair {
                        DLDivider()
                        pairSection(pair)
                    }
                }
            }
        }
        .onAppear {
            if pairingWanted { clipboard.setPairing(true) }
        }
        .onChange(of: pairingWanted) { clipboard.setPairing($0) }
        .onDisappear { clipboard.setPairing(false) }
    }

    // MARK: - Invio

    private var sendRow: some View {
        HStack(spacing: 12) {
            DLIcon.send.view(size: 18, color: DLColor.accent)
            Text(String(localized: "Invia appunti"))
                .font(DLFont.display(14, weight: .medium))
                .foregroundStyle(DLColor.text)
            Spacer()
            // Unico modo di leggere gli appunti: il pulsante di sistema non mostra avvisi.
            PasteButton(supportedContentTypes: [.image, .plainText, .url]) { providers in
                clipboard.send(providers)
            }
        }
    }

    // MARK: - Dispositivi abbinati

    private var devicesSection: some View {
        VStack(alignment: .leading, spacing: 10) {
            sectionLabel(String(localized: "DISPOSITIVI ABBINATI"))
            let devices = clipboard.state?.devices ?? []
            if devices.isEmpty {
                Text(String(localized: "Nessun dispositivo abbinato"))
                    .font(DLFont.display(11.5))
                    .foregroundStyle(DLColor.textDim)
            } else {
                ForEach(devices) { device in
                    HStack(spacing: 12) {
                        Text(device.name)
                            .font(DLFont.display(14, weight: .medium))
                            .foregroundStyle(DLColor.text)
                            .lineLimit(1)
                        Spacer()
                        DLToggle(isOn: Binding(
                            get: { device.enabled },
                            set: { clipboard.setDevice(id: device.id, on: $0) }
                        ))
                        Button(String(localized: "Rimuovi")) {
                            HapticManager.impact(.light)
                            clipboard.unpair(id: device.id)
                        }
                        .font(DLFont.display(12, weight: .semibold))
                        .foregroundStyle(DLColor.danger)
                        .buttonStyle(.plain)
                    }
                }
            }
        }
    }

    // MARK: - Vicini

    private var nearbySection: some View {
        VStack(alignment: .leading, spacing: 10) {
            sectionLabel(String(localized: "VICINI"))
            ForEach(clipboard.state?.nearby ?? []) { nearby in
                HStack(spacing: 12) {
                    Text(nearby.name)
                        .font(DLFont.display(14, weight: .medium))
                        .foregroundStyle(DLColor.text)
                        .lineLimit(1)
                    Spacer()
                    Button(String(localized: "Abbina")) {
                        HapticManager.impact(.light)
                        clipboard.pair(nearby: nearby)
                    }
                    .font(DLFont.display(12, weight: .semibold))
                    .foregroundStyle(DLColor.accent)
                    .buttonStyle(.plain)
                }
            }
            Text(String(localized: "Apri Impostazioni → Appunti sull'altro dispositivo"))
                .font(DLFont.display(11.5))
                .foregroundStyle(DLColor.textDim)
        }
    }

    // MARK: - Abbinamento

    @ViewBuilder
    private func pairSection(_ pair: ClipboardPair) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            sectionLabel(String(localized: "ABBINAMENTO"))
            switch pair.phase {
            case .code:
                Text(pair.name)
                    .font(DLFont.display(14, weight: .semibold))
                    .foregroundStyle(DLColor.text)
                Text(grouped(pair.code))
                    .font(DLFont.mono(28))
                    .foregroundStyle(DLColor.text)
                Text(String(localized: "Conferma solo se il codice è uguale sui due dispositivi"))
                    .font(DLFont.display(11.5))
                    .foregroundStyle(DLColor.textDim)
                if pair.confirmed {
                    Text(String(localized: "In attesa dell'altro dispositivo…"))
                        .font(DLFont.display(12, weight: .medium))
                        .foregroundStyle(DLColor.textDim)
                } else {
                    HStack(spacing: 12) {
                        Button(String(localized: "Annulla")) {
                            HapticManager.impact(.light)
                            clipboard.answer(false)
                        }
                        .font(DLFont.display(13, weight: .semibold))
                        .foregroundStyle(DLColor.textDim)
                        .buttonStyle(.plain)
                        Spacer()
                        DLPrimaryButton(title: String(localized: "Conferma"), icon: .check) {
                            HapticManager.impact(.light)
                            clipboard.answer(true)
                        }
                    }
                }
            case .error:
                Text(pair.error)
                    .font(DLFont.display(12.5))
                    .foregroundStyle(DLColor.danger)
                DLPrimaryButton(title: String(localized: "Riprova"), icon: .bolt) {
                    HapticManager.impact(.light)
                    clipboard.retryPairing()
                }
            }
        }
    }

    // MARK: - Helper

    private func sectionLabel(_ text: String) -> some View {
        Text(text)
            .font(DLFont.mono(10.5))
            .foregroundStyle(DLColor.textDim)
    }

    /// Codice a sei cifre diviso 3+3, es. "482 915".
    private func grouped(_ code: String) -> String {
        guard code.count == 6 else { return code }
        return "\(code.prefix(3)) \(code.suffix(3))"
    }
}
