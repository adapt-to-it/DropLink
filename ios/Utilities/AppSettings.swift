//
//  AppSettings.swift
//  DropLinkiOS
//
//  Adapted from macOS AppSettings.swift for iOS.
//  Changes:
//  - UserDefaults uses App Group suite "group.it.mabba.DropLink" so the Share Extension shares settings
//  - displayName defaults to UIDevice.current.name instead of static "DropLink"
//  - syncWithCore removed (no XPC on iOS)
//

import Foundation
import Security
import UIKit

class AppSettings: ObservableObject {

    static let shared = AppSettings()

    private let defaults = UserDefaults(suiteName: "group.it.mabba.DropLink") ?? UserDefaults.standard

    private enum Keys {
        static let serverPort = "serverPort"
        static let displayName = "displayName"
        static let displayNameDismissed = "displayNameDismissed"
        static let discoverable = "discoverable"
        static let autoAccept = "autoAccept"
        static let requirePassword = "requirePassword"
    }

    private enum DefaultValues {
        static let serverPort = 8080
        static var displayName: String { UIDevice.current.name }
        static let discoverable = true
        static let autoAccept = false
        static let requirePassword = false
    }

    /// Porta unica per il server HTTP (invio + ricezione)
    @Published var serverPort: Int {
        didSet {
            defaults.set(serverPort, forKey: Keys.serverPort)
        }
    }

    /// Nome visualizzato per discovery mDNS
    @Published var displayName: String {
        didSet {
            defaults.set(displayName, forKey: Keys.displayName)
        }
    }

    /// True se l'utente ha personalizzato il nome O ha detto "non chiedere piu"
    var shouldShowNamePrompt: Bool {
        defaults.string(forKey: Keys.displayName) == nil && !defaults.bool(forKey: Keys.displayNameDismissed)
    }

    /// L'utente ha detto "non chiedere piu"
    func dismissNamePromptForever() {
        defaults.set(true, forKey: Keys.displayNameDismissed)
    }

    /// Visibile ai dispositivi vicini (toggle UI persistito).
    @Published var discoverable: Bool {
        didSet { defaults.set(discoverable, forKey: Keys.discoverable) }
    }

    /// Accetta automaticamente i trasferimenti di chiunque nella stessa rete.
    @Published var autoAccept: Bool {
        didSet { defaults.set(autoAccept, forKey: Keys.autoAccept) }
    }

    /// Richiede password sempre quando si condivide via link.
    @Published var requirePassword: Bool {
        didSet { defaults.set(requirePassword, forKey: Keys.requirePassword) }
    }

    private init() {
        self.serverPort = defaults.integer(forKey: Keys.serverPort)

        if let name = defaults.string(forKey: Keys.displayName) {
            self.displayName = name
        } else {
            self.displayName = DefaultValues.displayName
        }

        self.discoverable = defaults.object(forKey: Keys.discoverable) as? Bool ?? DefaultValues.discoverable
        self.autoAccept = defaults.object(forKey: Keys.autoAccept) as? Bool ?? DefaultValues.autoAccept
        self.requirePassword = defaults.object(forKey: Keys.requirePassword) as? Bool ?? DefaultValues.requirePassword

        if self.serverPort == 0 {
            self.serverPort = DefaultValues.serverPort
        }
    }

}
