//! Integrazione AppKit: attività di sistema (niente sospensione), angoli arrotondati del pannello
//! e trascinamento di file sull'icona della menu bar.

use std::sync::{Mutex, OnceLock};

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSBitmapImageFileType, NSBitmapImageRep, NSColor, NSDragOperation, NSEvent, NSImage, NSPasteboardTypeFileURL, NSScreen, NSStatusItem, NSWindow, NSWindowDelegate,
    NSAutoresizingMaskOptions, NSToolbar, NSUserInterfaceItemIdentification, NSView, NSWindowStyleMask, NSWindowTitleVisibility, NSWorkspace,
};
use objc2_foundation::{
    NSActivityOptions, NSArray, NSDictionary, NSObject, NSPoint, NSObjectProtocol, NSProcessInfo, NSSet, NSString,
};
use objc2_core_location::{CLAuthorizationStatus, CLLocationManager};
use objc2_core_wlan::CWWiFiClient;
use objc2_user_notifications::{
    UNAuthorizationOptions, UNAuthorizationStatus, UNMutableNotificationContent, UNNotification, UNNotificationAction,
    UNNotificationActionOptions, UNNotificationCategory, UNNotificationCategoryOptions, UNNotificationPresentationOptions,
    UNNotificationRequest, UNNotificationResponse, UNNotificationSettings, UNNotificationSound, UNUserNotificationCenter,
    UNUserNotificationCenterDelegate,
};
use objc2_service_management::{SMAppService, SMAppServiceStatus};
use desktop_backend::commands;
use tauri::{AppHandle, Emitter, WebviewWindow};

/// Apertura al login come LoginItemManager della nativa: lo stato vero è quello di SMAppService.
/// Con `enable` registra o rimuove l'app; restituisce lo stato dopo la modifica.
pub fn login_item(enable: Option<bool>) -> Result<bool, String> {
    // SAFETY: API di sistema senza precondizioni; l'errore torna come NSError.
    unsafe {
        let service = SMAppService::mainAppService();
        let enabled = service.status() == SMAppServiceStatus::Enabled;
        if let Some(on) = enable.filter(|&on| on != enabled) {
            let done = if on { service.registerAndReturnError() } else { service.unregisterAndReturnError() };
            done.map_err(|e| e.localizedDescription().to_string())?;
        }
        Ok(service.status() == SMAppServiceStatus::Enabled)
    }
}

thread_local! {
    // Tenuto vivo sul thread principale: il permesso si chiede una volta, finché l'utente risponde.
    static LOCATION: Retained<CLLocationManager> = unsafe { CLLocationManager::new() };
}

/// Permesso di posizione: None se mai chiesto. Con `request` mostra il dialog di sistema.
pub fn location(request: bool) -> Option<bool> {
    // SAFETY: CLLocationManager sul thread principale (comandi sincroni di Tauri).
    LOCATION.with(|m| unsafe {
        let status = m.authorizationStatus();
        if status == CLAuthorizationStatus::NotDetermined {
            if request {
                m.requestWhenInUseAuthorization();
            }
            return None;
        }
        Some(status == CLAuthorizationStatus::AuthorizedAlways)
    })
}

/// Nome della rete Wi-Fi, come LocationSSIDHelper della nativa: da macOS 14 CoreWLAN lo dà solo
/// con il permesso di posizione, che chiede lo splash.
pub fn wifi_ssid() -> Option<String> {
    location(false)?.then_some(())?;
    // SAFETY: CoreWLAN senza precondizioni.
    unsafe { CWWiFiClient::sharedWiFiClient().interface()?.ssid().map(|s| s.to_string()) }
}

/// Notifiche come PermissionsManager della nativa: None se mai chieste. Con `request` mostra la
/// richiesta di sistema e ne aspetta la risposta. Da chiamare fuori dal thread principale.
pub fn notifications(request: bool) -> Option<bool> {
    let center = UNUserNotificationCenter::currentNotificationCenter();
    let (tx, rx) = std::sync::mpsc::channel();
    if request {
        let tx = tx.clone();
        let done = block2::RcBlock::new(move |granted: objc2::runtime::Bool, _| {
            let _ = tx.send(Some(granted.as_bool()));
        });
        let options = UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound | UNAuthorizationOptions::Badge;
        center.requestAuthorizationWithOptions_completionHandler(options, &done);
    } else {
        let done = block2::RcBlock::new(move |s: std::ptr::NonNull<UNNotificationSettings>| {
            // SAFETY: il centro notifiche passa impostazioni valide per la durata del blocco.
            let status = unsafe { s.as_ref() }.authorizationStatus();
            let _ = tx.send((status != UNAuthorizationStatus::NotDetermined).then_some(status != UNAuthorizationStatus::Denied));
        });
        center.getNotificationSettingsWithCompletionHandler(&done);
    }
    rx.recv().ok().flatten()
}

static NOTIFY_APP: OnceLock<AppHandle> = OnceLock::new();

define_class!(
    // Come l'AppDelegate della nativa: banner anche con l'app davanti; accetta e rifiuta vanno alla
    // pagina (lan.js), "File Ricevuto" apre il file o lo mostra nel Finder.
    #[unsafe(super(NSObject))]
    #[name = "DLNotificationDelegate"]
    struct NotificationDelegate;

    unsafe impl NSObjectProtocol for NotificationDelegate {}

    unsafe impl UNUserNotificationCenterDelegate for NotificationDelegate {
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(&self, _: &UNUserNotificationCenter, _: &UNNotification, done: &block2::DynBlock<dyn Fn(UNNotificationPresentationOptions)>) {
            done.call((UNNotificationPresentationOptions::Banner | UNNotificationPresentationOptions::Sound,));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(&self, _: &UNUserNotificationCenter, response: &UNNotificationResponse, done: &block2::DynBlock<dyn Fn()>) {
            let request = response.notification().request();
            let (id, action) = (request.identifier().to_string(), response.actionIdentifier().to_string());
            if request.content().categoryIdentifier().to_string() == "FILE_RECEIVED" {
                let _ = if action == "reveal" { commands::reveal_in_explorer(id) } else { commands::open_file(id) };
            } else if let (Some(app), "accept" | "reject") = (NOTIFY_APP.get(), action.as_str()) {
                let _ = app.emit_to("panel", "dl-notification", (action, id));
            }
            done.call(());
        }
    }
);

/// Categorie e pulsanti come registerNotificationCategories della nativa; `labels` sono Accetta,
/// Rifiuta, Apri File e Mostra nel Finder già tradotti.
pub fn notifications_setup(app: AppHandle, labels: [String; 4]) {
    let _ = NOTIFY_APP.set(app);
    let action = |id: &str, title: &str, options| {
        UNNotificationAction::actionWithIdentifier_title_options(&NSString::from_str(id), &NSString::from_str(title), options)
    };
    let category = |id: &str, actions: [Retained<UNNotificationAction>; 2]| {
        UNNotificationCategory::categoryWithIdentifier_actions_intentIdentifiers_options(
            &NSString::from_str(id), &NSArray::from_retained_slice(&actions), &NSArray::new(), UNNotificationCategoryOptions::empty())
    };
    let center = UNUserNotificationCenter::currentNotificationCenter();
    center.setNotificationCategories(&NSSet::from_retained_slice(&[
        category("TRANSFER_REQUEST", [action("accept", &labels[0], UNNotificationActionOptions::Foreground), action("reject", &labels[1], UNNotificationActionOptions::Destructive)]),
        category("FILE_RECEIVED", [action("open", &labels[2], UNNotificationActionOptions::Foreground), action("reveal", &labels[3], UNNotificationActionOptions::Foreground)]),
    ]));
    // SAFETY: sottoclasse di NSObject senza ivar. Il centro tiene il delegato debole: resta vivo per sempre.
    let delegate: Retained<NotificationDelegate> = unsafe { msg_send![<NotificationDelegate as objc2::AllocAnyThread>::alloc(), init] };
    center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    std::mem::forget(delegate);
}

/// Notifica di sistema con suono; `category` sceglie i pulsanti. Senza `title` toglie quella già mostrata.
pub fn notify(id: &str, title: Option<&str>, body: &str, category: &str) {
    let center = UNUserNotificationCenter::currentNotificationCenter();
    let id = NSString::from_str(id);
    let Some(title) = title else {
        return center.removeDeliveredNotificationsWithIdentifiers(&NSArray::from_retained_slice(&[id]));
    };
    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(title));
    content.setBody(&NSString::from_str(body));
    content.setCategoryIdentifier(&NSString::from_str(category));
    content.setSound(Some(&UNNotificationSound::defaultSound()));
    center.addNotificationRequest_withCompletionHandler(&UNNotificationRequest::requestWithIdentifier_content_trigger(&id, &content, None), None);
}

/// Token restituito da NSProcessInfo::beginActivity, da passare a endActivity.
struct Activity(Retained<ProtocolObject<dyn NSObjectProtocol>>);

// SAFETY: il token è un oggetto Objective-C thread-safe; è creato e rilasciato sempre dietro il Mutex.
unsafe impl Send for Activity {}

static TRANSFER_ACTIVITY: Mutex<Option<Activity>> = Mutex::new(None);

fn begin(options: NSActivityOptions, reason: &str) -> Activity {
    Activity(NSProcessInfo::processInfo().beginActivityWithOptions_reason(options, &NSString::from_str(reason)))
}

/// Contro App Nap per tutta la vita dell'app: il token non viene mai rilasciato.
pub fn begin_core_activity() {
    std::mem::forget(begin(
        NSActivityOptions::UserInitiatedAllowingIdleSystemSleep,
        "DropLink core in esecuzione",
    ));
}

/// Durante un trasferimento: priorità alta e niente sospensione del sistema. Idempotente.
pub fn begin_transfer_activity() {
    let mut slot = TRANSFER_ACTIVITY.lock().unwrap_or_else(|e| e.into_inner());
    if slot.is_none() {
        *slot = Some(begin(
            NSActivityOptions::UserInitiated | NSActivityOptions::IdleSystemSleepDisabled,
            "Trasferimento DropLink in corso",
        ));
    }
}

pub fn end_transfer_activity() {
    let slot = TRANSFER_ACTIVITY.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(Activity(token)) = slot {
        unsafe { NSProcessInfo::processInfo().endActivity(&token) };
    }
}

/// Angoli arrotondati e finestra senza sfondo opaco. Va chiamata dal thread principale.
pub fn round_corners(window: &WebviewWindow, radius: f64) -> Result<(), String> {
    let _mtm = MainThreadMarker::new().ok_or("round_corners va chiamata dal thread principale")?;
    let ptr = window.ns_window().map_err(|e| e.to_string())?;
    // SAFETY: il puntatore è la NSWindow della finestra tauri, valida finché la finestra esiste.
    let ns_window = unsafe { &*(ptr as *const NSWindow) };
    ns_window.setOpaque(false);
    ns_window.setBackgroundColor(Some(&NSColor::clearColor()));
    ns_window.setHasShadow(true);
    if let Some(view) = ns_window.contentView() {
        view.setWantsLayer(true);
        if let Some(layer) = view.layer() {
            layer.setCornerRadius(radius);
            layer.setMasksToBounds(true);
        }
    }
    Ok(())
}

/// Stile AppKit della finestra, impostato qui e non con tao: tao ricalcola la maschera a ogni
/// set_decorations/set_resizable e toglie FullSizeContentView. Finestra principale come la nativa:
/// barra del titolo trasparente con il contenuto sotto; pannello: senza bordi.
/// WKWebView sposterebbe il contenuto sotto la barra con un margine automatico: senza API pubblica
/// su macOS 15 lo si spegne con i metodi privati, se esistono.
/// Altezza della barra del titolo con la toolbar invisibile.
const TITLEBAR: f64 = 38.0;

pub fn window_style(window: &WebviewWindow, main: bool) -> Result<(), String> {
    let _mtm = MainThreadMarker::new().ok_or("window_style va chiamata dal thread principale")?;
    let ptr = window.ns_window().map_err(|e| e.to_string())?;
    // SAFETY: come in round_corners.
    let ns_window = unsafe { &*(ptr as *const NSWindow) };
    ns_window.setStyleMask(if main {
        NSWindowStyleMask::Titled
            | NSWindowStyleMask::Closable
            | NSWindowStyleMask::Miniaturizable
            | NSWindowStyleMask::Resizable
            | NSWindowStyleMask::FullSizeContentView
    } else {
        NSWindowStyleMask::Borderless
    });
    ns_window.setTitlebarAppearsTransparent(main);
    if main {
        // Come DropLinkWindowController: finestra trasparente, contenuto arrotondato a 24 e ombra
        // ricalcolata sulla forma arrotondata.
        ns_window.setOpaque(false);
        ns_window.setBackgroundColor(Some(&NSColor::clearColor()));
        if let Some(layer) = ns_window.contentView().and_then(|v| v.layer()) {
            layer.setCornerRadius(24.0);
            layer.setMasksToBounds(true);
        }
        ns_window.invalidateShadow();
    }
    // Finestra trascinabile da ogni punto che non è un controllo, come isMovableByWindowBackground
    // della nativa: la WebView non si lascia trascinare e il trascinamento via JavaScript dipende
    // dai tempi dell'IPC, quindi una vista nativa sopra la pagina (DragBar) trascina da sé e lascia
    // passare i clic sui controlli che la pagina le comunica (set_holes).
    if let Some(content) = ns_window.contentView() {
        let id = NSString::from_str("dl-titlebar-drag");
        for v in content.subviews().iter().filter(|v| v.identifier().is_some_and(|i| *i == *id)) {
            v.removeFromSuperview();
        }
        // Solo la principale: i buchi (set_holes) sono i suoi controlli. Le Impostazioni si
        // trascinano dalla barra delle schede (data-tauri-drag-region).
        if main && window.label() == "panel" {
            let b = content.bounds();
            // SAFETY: DragBar è una sottoclasse di NSView senza ivar: initWithFrame: di NSView basta.
            let bar: Retained<DragBar> = unsafe { msg_send![DragBar::alloc(_mtm), initWithFrame: b] };
            bar.setIdentifier(Some(&id));
            bar.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
            content.addSubview(&bar);
            if let Some(page) = bar.page() {
                bar.registerForDraggedTypes(&page.registeredDraggedTypes());
            }
        }
    }
    // Toolbar invisibile come DropLinkWindowController: barra più alta e angoli della finestra più ampi.
    let toolbar = main.then(|| NSToolbar::initWithIdentifier(NSToolbar::alloc(_mtm), &NSString::from_str("InvisibleToolbar")));
    ns_window.setToolbar(toolbar.as_deref());
    ns_window.setTitleVisibility(if main { NSWindowTitleVisibility::Hidden } else { NSWindowTitleVisibility::Visible });
    window
        .with_webview(|wv| {
            // SAFETY: inner() è il WKWebView della finestra; i selettori sono verificati prima dell'invio.
            let view = unsafe { &*(wv.inner() as *const AnyObject) };
            unsafe {
                if msg_send![view, respondsToSelector: objc2::sel!(_setAutomaticallyAdjustsContentInsets:)] {
                    let _: () = msg_send![view, _setAutomaticallyAdjustsContentInsets: false];
                }
                if msg_send![view, respondsToSelector: objc2::sel!(_setTopContentInset:)] {
                    let _: () = msg_send![view, _setTopContentInset: 0.0f64];
                }
            }
        })
        .map_err(|e| e.to_string())
}

/// Posizione, in punti e con l'origine in alto, che centra una finestra di `w` x `h` sul primo
/// schermo il cui nome contiene `name` (Tauri vede gli schermi solo come "Monitor #id").
pub fn screen_center(name: &str, w: f64, h: f64) -> Option<(f64, f64)> {
    let mtm = MainThreadMarker::new()?;
    let screens = NSScreen::screens(mtm);
    let top = screens.firstObject()?.frame();
    let f = screens.iter().find(|s| s.localizedName().to_string().contains(name))?.frame();
    Some((f.origin.x + (f.size.width - w) / 2.0, top.size.height - f.origin.y - (f.size.height + h) / 2.0))
}

/// PNG dell'anteprima: la prima pagina o l'immagine se AppKit sa leggere il file (PDF, immagini),
/// altrimenti l'icona del Finder. Gira nell'app perché un processo figlio (qlmanage) non eredita
/// l'accesso al file scelto dall'utente nella sandbox.
pub fn file_preview(path: &str) -> Option<Vec<u8>> {
    let path = NSString::from_str(path);
    let image = NSImage::initWithContentsOfFile(<NSImage as objc2::AllocAnyThread>::alloc(), &path)
        .unwrap_or_else(|| NSWorkspace::sharedWorkspace().iconForFile(&path));
    let rep = NSBitmapImageRep::imageRepWithData(&*image.TIFFRepresentation()?)?;
    let png = unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) }?;
    Some(png.to_vec())
}

/// Azione eseguita quando un trascinamento entra nell'icona della menu bar.
static ICON_DRAG: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

/// Rettangoli dei controlli della pagina (x, y, larghezza, altezza in punti, origine in alto):
/// lì DragBar lascia il clic alla WebView.
static HOLES: std::sync::Mutex<Vec<[f64; 4]>> = std::sync::Mutex::new(Vec::new());

pub fn set_holes(holes: Vec<[f64; 4]>) {
    *HOLES.lock().unwrap_or_else(|e| e.into_inner()) = holes;
}

define_class!(
    // Sfondo della finestra principale: trascina la finestra e al doppio clic sulla barra la
    // ingrandisce, come la nativa. Sopra i controlli hitTest risponde nil e il clic va alla pagina.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "DLDragBar"]
    struct DragBar;

    impl DragBar {
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let Some(window) = self.window() else { return };
            if event.clickCount() == 2 && self.bounds().size.height - event.locationInWindow().y < TITLEBAR {
                window.performZoom(None);
            } else {
                window.performWindowDragWithEvent(event);
            }
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(hitTest:))]
        fn hit_test(&self, point: NSPoint) -> *mut NSView {
            // SAFETY: superview è la vista che contiene DragBar, letta sul thread principale.
            let p = self.convertPoint_fromView(point, unsafe { self.superview() }.as_deref());
            let (x, y) = (p.x, self.bounds().size.height - p.y);
            let hole = HOLES.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|r| x >= r[0] && x < r[0] + r[2] && y >= r[1] && y < r[1] + r[3]);
            let inside = x >= 0.0 && y >= 0.0 && x < self.bounds().size.width && y < self.bounds().size.height;
            if hole || !inside { std::ptr::null_mut() } else { self as *const Self as *mut NSView }
        }

        // La rotella va alla pagina, che è la vista sotto.
        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, event: &NSEvent) {
            if let Some(page) = self.page() {
                page.scrollWheel(event);
            }
        }

        // I file trascinati da Finder vanno alla pagina: AppKit li consegna alla vista sotto il
        // cursore, che fuori dai controlli è questa. wry ne ricava la posizione e il drop di Tauri.
        #[unsafe(method(draggingEntered:))]
        fn dragging_entered(&self, info: &AnyObject) -> NSDragOperation {
            // SAFETY: la pagina è WryWebView, che implementa NSDraggingDestination.
            self.page().map_or(NSDragOperation::None, |p| unsafe { msg_send![&*p, draggingEntered: info] })
        }

        #[unsafe(method(draggingUpdated:))]
        fn dragging_updated(&self, info: &AnyObject) -> NSDragOperation {
            // SAFETY: come sopra.
            self.page().map_or(NSDragOperation::None, |p| unsafe { msg_send![&*p, draggingUpdated: info] })
        }

        #[unsafe(method(draggingExited:))]
        fn dragging_exited(&self, info: Option<&AnyObject>) {
            // SAFETY: come sopra.
            if let Some(p) = self.page() { unsafe { let _: () = msg_send![&*p, draggingExited: info]; } }
        }

        #[unsafe(method(performDragOperation:))]
        fn perform_drag_operation(&self, info: &AnyObject) -> bool {
            // SAFETY: come sopra.
            self.page().is_some_and(|p| unsafe { msg_send![&*p, performDragOperation: info] })
        }
    }
);

impl DragBar {
    /// La WebView: l'altra vista dentro il contenitore della finestra.
    fn page(&self) -> Option<Retained<NSView>> {
        // SAFETY: superview è la vista che contiene DragBar, letta sul thread principale.
        unsafe { self.superview() }?.subviews().iter().find(|v| !std::ptr::eq(&**v, self.as_ref()))
    }
}

define_class!(
    // Delegato della finestra dell'icona: AppKit le inoltra i messaggi di trascinamento.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "DLIconDragDelegate"]
    struct IconDragDelegate;

    unsafe impl NSObjectProtocol for IconDragDelegate {}
    unsafe impl NSWindowDelegate for IconDragDelegate {}

    impl IconDragDelegate {
        #[unsafe(method(draggingEntered:))]
        fn dragging_entered(&self, _sender: *mut AnyObject) -> NSDragOperation {
            if let Some(f) = ICON_DRAG.get() {
                f();
            }
            NSDragOperation::None
        }
    }
);

/// Come MenuBarController nativo: la finestra dell'icona accetta i file trascinati e, quando un
/// trascinamento entra, chiama `on_enter` (che apre il pannello, dove i file si lasciano).
/// Va chiamata dal thread principale, una volta sola.
pub fn on_icon_drag(item: &NSStatusItem, on_enter: impl Fn() + Send + Sync + 'static) -> Result<(), String> {
    let mtm = MainThreadMarker::new().ok_or("on_icon_drag va chiamata dal thread principale")?;
    let window = item.button(mtm).and_then(|b| b.window()).ok_or("finestra dell'icona assente")?;
    ICON_DRAG.set(Box::new(on_enter)).map_err(|_| "on_icon_drag già chiamata")?;
    let delegate: Retained<IconDragDelegate> = unsafe { msg_send![IconDragDelegate::alloc(mtm), init] };
    // SAFETY: NSPasteboardTypeFileURL è una costante di AppKit sempre valida.
    window.registerForDraggedTypes(&NSArray::from_slice(&[unsafe { NSPasteboardTypeFileURL }]));
    window.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    // La finestra tiene il delegato con un riferimento debole: resta vivo per tutta l'app.
    std::mem::forget(delegate);
    Ok(())
}

/// Prima lingua di `preferredLocalizations`: macOS incrocia le lingue dell'utente con le .lproj
/// del bundle e ricade sulla regione di sviluppo (en), come fa per la nativa.
pub fn lang() -> String {
    objc2_foundation::NSBundle::mainBundle()
        .preferredLocalizations()
        .firstObject()
        .map(|l| l.to_string())
        .unwrap_or_else(|| "en".into())
}

/// Voce standard del menu come nella nativa: tabella MainMenu di SwiftUI. Il framework segue la
/// lingua del bundle principale, quindi la stessa scelta da `lang()`.
fn menu_text(key: &str) -> String {
    let swiftui = objc2_foundation::NSBundle::bundleWithPath(&NSString::from_str("/System/Library/Frameworks/SwiftUI.framework"));
    swiftui.map_or_else(|| key.into(), |b| {
        b.localizedStringForKey_value_table(&NSString::from_str(key), None, Some(&NSString::from_str("MainMenu"))).to_string()
    })
}

/// Nel Dock e nel cambio app solo con una finestra vera aperta, come la nativa (LSUIElement).
pub fn dock(window: &WebviewWindow, on: bool) -> tauri::Result<()> {
    use tauri::{ActivationPolicy, Manager};
    window.app_handle().set_activation_policy(if on { ActivationPolicy::Regular } else { ActivationPolicy::Accessory })
}

/// Icona nella barra dei menu. Trascinare file sull'icona apre il pannello, come nella nativa. Il
/// rect si legge fuori dal thread principale: tray.rect() vi rimanda e aspetta la risposta.
pub fn tray(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let tray = super::build_tray(app)?;
    let handle = app.clone();
    let on_enter = move || {
        let app = handle.clone();
        std::thread::spawn(move || {
            let rect = app.tray_by_id(crate::TRAY_ID).and_then(|t| t.rect().ok().flatten());
            if let Some(rect) = rect {
                crate::show_panel(&app, &rect);
            }
        });
    };
    tray.with_inner_tray_icon(move |t| {
        t.ns_status_item()
            .ok_or_else(|| "icona senza NSStatusItem".to_string())
            .and_then(|item| on_icon_drag(&item, on_enter))
    })??;
    Ok(())
}

/// Menu dell'app come la nativa: voci standard di SwiftUI nella lingua dell'app, «Impostazioni…» (⌘,).
pub fn app_menu(h: &AppHandle) -> tauri::Result<()> {
    use tauri::menu::{AboutMetadata, Menu, MenuItem, PredefinedMenuItem as P, Submenu};
    let t = menu_text;
    let name = h.package_info().name.clone();
    let named = |k: &str| t(k).replace("%@", &name);
    let about = AboutMetadata { name: Some(name.clone()), version: Some(h.package_info().version.to_string()), ..Default::default() };
    let menu = Menu::with_items(h, &[
        &Submenu::with_items(h, &name, true, &[
            &P::about(h, Some(&named("About %@")), Some(about))?, &P::separator(h)?,
            &MenuItem::with_id(h, "settings", t("Settings…"), true, Some("CmdOrCtrl+,"))?, &P::separator(h)?,
            &P::services(h, Some(&t("Services")))?, &P::separator(h)?,
            &P::hide(h, Some(&named("Hide %@")))?, &P::hide_others(h, Some(&t("Hide Others")))?,
            &P::show_all(h, Some(&t("Show All")))?, &P::separator(h)?,
            &P::quit(h, Some(&named("Quit %@")))?,
        ])?,
        &Submenu::with_items(h, t("File"), true, &[&P::close_window(h, Some(&t("Close")))?])?,
        &Submenu::with_items(h, t("Edit"), true, &[
            &P::undo(h, Some(&t("Undo")))?, &P::redo(h, Some(&t("Redo")))?, &P::separator(h)?,
            &P::cut(h, Some(&t("Cut")))?, &P::copy(h, Some(&t("Copy")))?, &P::paste(h, Some(&t("Paste")))?,
            &P::select_all(h, Some(&t("Select All")))?,
        ])?,
        &Submenu::with_items(h, t("View"), true, &[&P::fullscreen(h, Some(&t("Enter Full Screen")))?])?,
        &Submenu::with_items(h, t("Window"), true, &[&P::minimize(h, Some(&t("Minimize")))?, &P::maximize(h, Some(&t("Zoom")))?])?,
        &Submenu::with_items(h, t("Help"), true, &[])?,
    ])?;
    h.set_menu(menu)?;
    h.on_menu_event(|app, event| {
        if event.id() == "settings" {
            tauri::async_runtime::spawn(crate::open_settings(app.clone()));
        }
    });
    Ok(())
}
