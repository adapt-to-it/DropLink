import SwiftUI
import UIKit

/// Settings view — toggle persistiti su AppSettings (UserDefaults App Group).
/// I toggle controllano stato UI; il cablaggio verso il core è incrementale.
struct SettingsView: View {
    @ObservedObject private var settings = AppSettings.shared

    @State private var showRenameSheet = false
    @Environment(\.scenePhase) private var scenePhase
    @State private var localNetworkGranted: Bool?
    @State private var notificationsGranted: Bool?
    @State private var cameraGranted: Bool?

    private static let supportEmail = "info@droplnk.app"
    private static let privacyURL = URL(string: "https://droplnk.app/privacy/")!

    private var versionString: String {
        let v = Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "—"
        let b = Bundle.main.infoDictionary?["CFBundleVersion"] as? String ?? "—"
        return String(format: String(localized: "Versione %@ · build %@"), v, b)
    }

    var body: some View {
        ScrollView(showsIndicators: false) {
                VStack(alignment: .leading, spacing: 14) {
                    // Identity
                    GlassCard(padding: 16) {
                        Button {
                            showRenameSheet = true
                            HapticManager.impact(.light)
                        } label: {
                            VStack(alignment: .leading, spacing: 12) {
                                SectionHeaderDL(icon: .device, label: String(localized: "IDENTITÀ"))
                                HStack(spacing: 12) {
                                    ZStack {
                                        RoundedRectangle(cornerRadius: 12).fill(DLColor.accent.opacity(0.18))
                                            .frame(width: 44, height: 44)
                                            .overlay(RoundedRectangle(cornerRadius: 12).stroke(DLColor.accent.opacity(0.4), lineWidth: 0.8))
                                        DLIcon.phone.view(size: 22, color: DLColor.accent)
                                    }
                                    VStack(alignment: .leading, spacing: 3) {
                                        Text(settings.displayName)
                                            .font(DLFont.display(15, weight: .semibold))
                                            .foregroundStyle(DLColor.text)
                                        Text(String(format: String(localized: "iPhone · iOS %@"), UIDevice.current.systemVersion))
                                            .font(DLFont.mono(10.5))
                                            .foregroundStyle(DLColor.textDim)
                                    }
                                    Spacer()
                                    DLIcon.chevronRight.view(size: 16, color: DLColor.textDim)
                                }
                                .contentShape(Rectangle())
                            }
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                    }

                    // Privacy
                    GlassCard(padding: 16) {
                        VStack(alignment: .leading, spacing: 14) {
                            SectionHeaderDL(icon: .shield, label: String(localized: "PRIVACY"))
                            settingRow(icon: .radio, title: String(localized: "Rilevabile"),
                                       subtitle: String(localized: "Visibile ai dispositivi vicini"), bind: $settings.discoverable)
                            DLDivider()
                            settingRow(icon: .check, title: String(localized: "Accetta automaticamente"),
                                       subtitle: String(localized: "Da chiunque nella stessa rete"), bind: $settings.autoAccept)
                            DLDivider()
                            settingRow(icon: .lock, title: String(localized: "Password obbligatoria"),
                                       subtitle: String(localized: "Sempre quando condividi via link"), bind: $settings.requirePassword)
                        }
                    }

                    // Permessi
                    GlassCard(padding: 16) {
                        VStack(alignment: .leading, spacing: 12) {
                            SectionHeaderDL(icon: .check, label: String(localized: "PERMESSI"))
                            linkRow(icon: .wifi,
                                    title: String(localized: "Rete locale"),
                                    subtitle: permissionLabel(localNetworkGranted),
                                    action: { PermissionsManager.openSettings() })
                            DLDivider()
                            linkRow(icon: .bell,
                                    title: String(localized: "Notifiche"),
                                    subtitle: permissionLabel(notificationsGranted),
                                    action: { PermissionsManager.openSettings(notifications: true) })
                            DLDivider()
                            linkRow(icon: .camera,
                                    title: String(localized: "Camera"),
                                    subtitle: permissionLabel(cameraGranted),
                                    action: { PermissionsManager.openSettings() })
                        }
                    }

                    // Appunti condivisi
                    ClipboardCard()

                    // Info & Diagnostica
                    GlassCard(padding: 16) {
                        VStack(alignment: .leading, spacing: 12) {
                            SectionHeaderDL(icon: .info, label: String(localized: "INFO & DIAGNOSTICA"))
                            linkRow(icon: .send,
                                    title: String(localized: "Invia feedback"),
                                    subtitle: String(localized: "Idee, suggerimenti, miglioramenti"),
                                    action: openFeedbackMail)
                            DLDivider()
                            linkRow(icon: .alert,
                                    title: String(localized: "Comunica bug"),
                                    subtitle: String(localized: "Segnala un problema riscontrato"),
                                    action: openBugMail)
                            DLDivider()
                            linkRow(icon: .shield,
                                    title: String(localized: "Privacy policy"),
                                    subtitle: "droplnk.app/privacy",
                                    action: openPrivacyPolicy)
                        }
                    }

                    // Version
                    HStack {
                        Spacer()
                        VStack(spacing: 4) {
                            Text("DropLink")
                                .font(DLFont.display(12, weight: .semibold))
                                .foregroundStyle(DLColor.textDim)
                            Text(versionString)
                                .font(DLFont.mono(10))
                                .foregroundStyle(DLColor.textMuted)
                        }
                        Spacer()
                    }
                    .padding(.top, 8)
                }
                .padding(.horizontal, 16)
                .padding(.bottom, 40)
        }
        .task { await refreshPermissions() }
        .onChange(of: scenePhase) { phase in
            if phase == .active { Task { await refreshPermissions() } }
        }
        .sheet(isPresented: $showRenameSheet) {
            DeviceNamePromptSheet(
                initialName: settings.displayName,
                onSave: { name in
                    settings.displayName = name
                    CoreManager.shared.setDisplayName(name)
                    showRenameSheet = false
                },
                onDismissForever: {
                    showRenameSheet = false
                }
            )
            .presentationDetents([.medium, .large])
            .presentationDragIndicator(.visible)
        }
    }

    @ViewBuilder
    private func settingRow(icon: DLIcon, title: String, subtitle: String, bind: Binding<Bool>) -> some View {
        HStack(spacing: 12) {
            icon.view(size: 18, color: DLColor.accent)
            VStack(alignment: .leading, spacing: 3) {
                Text(title).font(DLFont.display(14, weight: .medium)).foregroundStyle(DLColor.text)
                Text(subtitle).font(DLFont.display(11.5)).foregroundStyle(DLColor.textDim)
            }
            Spacer()
            DLToggle(isOn: bind)
        }
    }

    @ViewBuilder
    private func linkRow(icon: DLIcon, title: String, subtitle: String, action: @escaping () -> Void) -> some View {
        Button(action: {
            HapticManager.impact(.light)
            action()
        }) {
            HStack(spacing: 12) {
                icon.view(size: 18, color: DLColor.accent)
                VStack(alignment: .leading, spacing: 3) {
                    Text(title).font(DLFont.display(14, weight: .medium)).foregroundStyle(DLColor.text)
                    Text(subtitle).font(DLFont.display(11.5)).foregroundStyle(DLColor.textDim)
                }
                Spacer()
                DLIcon.chevronRight.view(size: 16, color: DLColor.textDim)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    // MARK: - Permessi

    private func permissionLabel(_ granted: Bool?) -> String {
        switch granted {
        case true?:  return String(localized: "Consentito")
        case false?: return String(localized: "Negato")
        case nil:    return String(localized: "Non ancora richiesto")
        }
    }

    private func refreshPermissions() async {
        let pm = PermissionsManager.shared
        cameraGranted = pm.cameraGranted
        switch await pm.notificationStatus() {
        case .notDetermined: notificationsGranted = nil
        case .denied:        notificationsGranted = false
        default:             notificationsGranted = true
        }
        if !pm.needsLocalNetworkPrompt { localNetworkGranted = await pm.probeLocalNetwork() }
    }

    // MARK: - Actions

    private func openFeedbackMail() {
        openMail(subject: String(localized: "Feedback DropLink iOS"))
    }

    private func openBugMail() {
        let v = Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "?"
        let b = Bundle.main.infoDictionary?["CFBundleVersion"] as? String ?? "?"
        let device = UIDevice.current.model
        let iosVersion = UIDevice.current.systemVersion
        let subject = String(
            format: String(localized: "Bug DropLink iOS — v%@ (%@) · %@ iOS %@"),
            v, b, device, iosVersion
        )
        openMail(subject: subject)
    }

    private func openMail(subject: String) {
        var components = URLComponents()
        components.scheme = "mailto"
        components.path = Self.supportEmail
        components.queryItems = [URLQueryItem(name: "subject", value: subject)]
        guard let url = components.url else { return }
        UIApplication.shared.open(url)
    }

    private func openPrivacyPolicy() {
        UIApplication.shared.open(Self.privacyURL)
    }
}
