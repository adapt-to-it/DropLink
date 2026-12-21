import SwiftUI

@main
struct DropLinkiOSApp: App {
    @UIApplicationDelegateAdaptor(AppDelegate.self) var appDelegate
    @StateObject private var splashVM = SplashViewModel()

    var body: some Scene {
        WindowGroup {
            ZStack {
                // ContentView sotto — creata solo quando la splash ha finito.
                if splashVM.showMainView {
                    ContentView()
                }

                // Splash sopra come overlay opaco — copre tutto fino a dissolvenza.
                SplashView(vm: splashVM)
                    .opacity(splashVM.showMainView ? 0 : 1)
                    .allowsHitTesting(!splashVM.showMainView)

                // Host globale per DLBottomSheet — una sola istanza per l'intera app.
                DLBottomSheetHost()
            }
            .animation(.easeInOut(duration: 0.4), value: splashVM.showMainView)
            .preferredColorScheme(.dark)
            .onOpenURL { url in
                    guard url.scheme == "droplink" else { return }
                    switch url.host {
                    case "share-pending":
                        // File condivisi dalla Share Extension. Marchiamo il
                        // trigger (così il VM sa che è una share intenzionale,
                        // non spazzatura lasciata da una sessione precedente)
                        // e aggiorniamo subito il repository. Se ContentViewModel
                        // è già montato il listener gestirà la nav; altrimenti
                        // onAppear del VM rileverà il flag al primo render.
                        PendingShareRepository.shared.markExtensionTriggered()
                        PendingShareRepository.shared.refresh()
                        NotificationCenter.default.post(name: .dropLinkCheckPendingShares, object: nil)
                    case "receive":
                        // Link dalla pagina web, così com'è: lo legge il core.
                        NotificationCenter.default.post(
                            name: .dropLinkDeepLinkReceive,
                            object: nil,
                            userInfo: ["link": url.absoluteString]
                        )
                    default:
                        break
                    }
                }
        }
    }
}
