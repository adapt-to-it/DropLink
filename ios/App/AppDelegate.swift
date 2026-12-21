// AppDelegate.swift
import UIKit
import UserNotifications

class AppDelegate: NSObject, UIApplicationDelegate, UNUserNotificationCenterDelegate {

    func application(
        _ application: UIApplication,
        didFinishLaunchingWithOptions launchOptions: [UIApplication.LaunchOptionsKey: Any]? = nil
    ) -> Bool {
        // Setup delegate notifiche e categorie
        let center = UNUserNotificationCenter.current()
        center.delegate = self
        registerTransferRequestCategory()

        // 1. Imposta DROPLINK_DATA_DIR prima di startCore.
        //    Il core Rust legge questa env var in droplink_data_dir() (remote.rs).
        //    $HOME/.droplink non è accessibile nel sandbox iOS — va puntato a Library/Application Support.
        let appSupport = FileManager.default
            .urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("droplink")
        try? FileManager.default.createDirectory(at: appSupport, withIntermediateDirectories: true)
        setenv("DROPLINK_DATA_DIR", appSupport.path, 1)

        // 2. Navbar — titolo e tint bianchi su sfondo trasparente
        let navAppearance = UINavigationBarAppearance()
        navAppearance.configureWithTransparentBackground()
        navAppearance.titleTextAttributes = [.foregroundColor: UIColor.white]
        navAppearance.largeTitleTextAttributes = [.foregroundColor: UIColor.white]
        UINavigationBar.appearance().standardAppearance = navAppearance
        UINavigationBar.appearance().scrollEdgeAppearance = navAppearance
        UINavigationBar.appearance().compactAppearance = navAppearance
        UINavigationBar.appearance().tintColor = .white

        // 3. Startup logic (permessi, core, discovery, keyboard warmup) è in SplashViewModel

        return true
    }

    // MARK: - Background URLSession

    /// iOS risveglia l'app quando un download background (via nsurlsessiond) è completato.
    /// Dobbiamo ricreare la sessione con lo stesso identifier e processare gli eventi pendenti.
    func application(
        _ application: UIApplication,
        handleEventsForBackgroundURLSession identifier: String,
        completionHandler: @escaping () -> Void
    ) {
        guard identifier == BackgroundURLSessionManager.sessionIdentifier else {
            completionHandler()
            return
        }
        // Questo metodo UIKit è già chiamato sul main thread — nessun Task wrapper necessario.
        // Salviamo il completionHandler che verrà chiamato da urlSessionDidFinishEvents
        // dopo che tutti gli eventi della sessione sono stati processati dal delegate.
        // Accedere a .shared crea la sessione lazy con lo stesso identifier,
        // permettendo a URLSession di consegnare gli eventi pendenti al delegate.
        MainActor.assumeIsolated {
            BackgroundURLSessionManager.shared.backgroundCompletionHandler = completionHandler
        }
    }

    // MARK: - Lifecycle

    func applicationWillTerminate(_ application: UIApplication) {
        CoreManager.shared.stopCore { }
    }

    func applicationDidBecomeActive(_ application: UIApplication) {
        // Controlla PendingShares quando l'app torna in foreground (dalla Share Extension).
        // Marchiamo trigger SOLO se la cartella contiene file recenti — altrimenti
        // ogni ritorno foreground mostrerebbe ShareIntent su zombi di sessioni passate.
        PendingShareRepository.shared.markExtensionTriggeredIfFresh()
        NotificationCenter.default.post(name: .dropLinkCheckPendingShares, object: nil)
    }
    // MARK: - Notification Categories

    private func registerTransferRequestCategory() {
        let acceptAction = UNNotificationAction(
            identifier: "ACCEPT_TRANSFER",
            title: String(localized: "Accetta"),
            options: .foreground
        )
        let rejectAction = UNNotificationAction(
            identifier: "REJECT_TRANSFER",
            title: String(localized: "Rifiuta"),
            options: [.destructive]
        )
        let category = UNNotificationCategory(
            identifier: "TRANSFER_REQUEST",
            actions: [acceptAction, rejectAction],
            intentIdentifiers: [],
            options: []
        )
        UNUserNotificationCenter.current().setNotificationCategories([category])
    }

    // MARK: - UNUserNotificationCenterDelegate

    func userNotificationCenter(
        _ center: UNUserNotificationCenter,
        willPresent notification: UNNotification,
        withCompletionHandler completionHandler: @escaping (UNNotificationPresentationOptions) -> Void
    ) {
        // Mostra la notifica anche quando l'app è in foreground
        completionHandler([.banner, .sound])
    }

    func userNotificationCenter(
        _ center: UNUserNotificationCenter,
        didReceive response: UNNotificationResponse,
        withCompletionHandler completionHandler: @escaping () -> Void
    ) {
        let userInfo = response.notification.request.content.userInfo
        guard let requestId = userInfo["request_id"] as? String else {
            completionHandler()
            return
        }

        switch response.actionIdentifier {
        case "ACCEPT_TRANSFER":
            // Instrada al ViewModel: stesso path dell'accept in-app
            // (pull download + pulizia sheet/pending list). Il VM fa
            // fallback FFI push-legacy se non ha la request.
            NotificationCenter.default.post(
                name: .dropLinkAcceptTransferRequest, object: nil,
                userInfo: ["request_id": requestId]
            )
        case "REJECT_TRANSFER":
            CoreManager.shared.rejectTransfer(requestId: requestId)
        default:
            break
        }
        completionHandler()
    }
}

// MARK: - Notification Names

extension Notification.Name {
    static let dropLinkCheckPendingShares = Notification.Name("dropLinkCheckPendingShares")
    static let dropLinkDeepLinkReceive = Notification.Name("dropLinkDeepLinkReceive")
    static let dropLinkAcceptTransferRequest = Notification.Name("dropLinkAcceptTransferRequest")
}
