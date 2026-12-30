// Guscio desktop: app di barra dei menu/tray con pannello a discesa dall'icona. Le differenze per sistema stanno in platform/.

// Senza, Windows apre una console accanto all'app. In debug resta, per i log.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod clipboard;
mod icon;
mod platform;

use desktop_backend::commands;
use icon::IconState;
use qrcode::{Color, EcLevel, QrCode};
use serde_json::Value;
use std::collections::HashSet;
use std::fmt::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use tauri::{
    AppHandle, Emitter, Listener, LogicalPosition, LogicalSize, Manager, Rect, RunEvent, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, WindowEvent,
};

const PANEL_WIDTH: f64 = 288.0;
const PANEL_HEIGHT: f64 = 400.0;
/// Distanza logica tra il bordo inferiore dell'icona della tray e il pannello.
const FLYOUT_GAP: f64 = 6.0;
const PANEL_RADIUS: f64 = 12.0;
const TRAY_ID: &str = "main";
/// Bordo inferiore logico del pannello aperto sopra l'icona (tray in basso, come su Windows):
/// panel_fit lo tiene fermo quando cambia l'altezza.
static PANEL_BOTTOM: Mutex<Option<f64>> = Mutex::new(None);
/// Ultimo pannello nascosto per perdita di focus: il clic sulla tray che l'ha causata non lo riapre.
static BLUR_HIDDEN: Mutex<Option<std::time::Instant>> = Mutex::new(None);
/// Finestra principale come DropLinkWindowController: 500 di larghezza fissa, almeno 550 di altezza.
const MAIN_WIDTH: f64 = 500.0;
const MAIN_HEIGHT: f64 = 588.0; // altezza della finestra nativa, barra del titolo compresa
const SETTINGS_HEIGHT: f64 = 620.0;

/// Il pannello e la finestra principale sono la stessa finestra: con la principale aperta l'icona
/// non apre il pannello, come nella nativa. Così lo stato della UI resta uno solo.
static MAIN_OPEN: AtomicBool = AtomicBool::new(false);
/// Ultimo link droplink://receive/, così com'è, non ancora preso dalla UI (anche all'avvio dal link).
static DEEP_LINK: Mutex<Option<String>> = Mutex::new(None);

fn main() {
    let builder = tauri::Builder::default();
    // Un secondo avvio riapre la finestra principale invece di un secondo core sulla stessa porta.
    #[cfg(not(target_os = "macos"))]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, _, _| {
        let _ = open_main(app.clone());
    }));
    builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .setup(|app| {
            // Il gestore della posizione legge lo stato da locationd in differita: lo si crea subito,
            // così quando lo splash chiede ha già la risposta vera e non "non deciso".
            platform::location(false);
            platform::begin_core_activity();
            let labels = ["Accetta", "Rifiuta", "Apri File", "Mostra nel Finder"].map(|k| tr(app.handle(), k));
            platform::notifications_setup(app.handle().clone(), labels);

            let tracker = Mutex::new(TrayTracker {
                shown: Some(IconState::Idle),
                ..TrayTracker::default()
            });
            let tray_app = app.handle().clone();
            // Il payload è una stringa JSON con dentro {type,data}.
            app.handle().listen_any("droplink-event", move |event| {
                let Some(value) = parse_event(event.payload()) else {
                    return;
                };
                match event_type(&value) {
                    Some("service_suspend_requested") => platform::begin_transfer_activity(),
                    Some("service_resume_requested") => platform::end_transfer_activity(),
                    _ => {}
                }
                if let Ok(mut tracker) = tracker.lock() {
                    tracker.apply(&value);
                    tracker.refresh(&tray_app);
                }
            });

            let panel = WebviewWindowBuilder::new(
                app.handle(),
                "panel",
                WebviewUrl::App("index.html".into()),
            )
            .title("DropLink")
            .inner_size(PANEL_WIDTH, PANEL_HEIGHT)
            .decorations(false)
            .resizable(false)
            .visible(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .build()?;
            platform::dock(&panel, false)?;
            platform::round_corners(&panel, PANEL_RADIUS)?;

            let target = panel.clone();
            panel.on_window_event(move |event| match event {
                WindowEvent::Focused(false) if !MAIN_OPEN.load(Ordering::Relaxed) => {
                    let _ = target.hide();
                    *BLUR_HIDDEN.lock().unwrap() = Some(std::time::Instant::now());
                }
                // Un file trascinato sopra la finestra principale la porta in primo piano.
                WindowEvent::DragDrop(tauri::DragDropEvent::Enter { .. }) if MAIN_OPEN.load(Ordering::Relaxed) => {
                    let _ = target.set_focus();
                }
                WindowEvent::CloseRequested { api, .. } => {
                    api.prevent_close();
                    let _ = close_main(&target);
                }
                _ => {}
            });

            platform::tray(app.handle())?;
            platform::app_menu(app.handle())?;

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            panel_fit,
            login_item,
            wifi_ssid,
            lang,
            boot,
            notification_permission,
            notify,
            location_permission,
            set_drag_holes,
            hide_panel,
            open_main,
            take_deep_link,
            open_settings,
            qr_svg,
            file_thumb,
            commands::get_version,
            commands::get_status,
            commands::start_core,
            commands::stop_core,
            commands::share_file,
            commands::stop_all_sharing,
            commands::list_shared_files,
            commands::enable_receiving,
            commands::disable_receiving,
            commands::get_receiving_status,
            commands::share_files,
            commands::get_compression_status,
            commands::cancel_compression,
            commands::start_discovery,
            commands::stop_discovery,
            commands::start_browsing,
            commands::stop_browsing,
            commands::get_discovered_devices,
            commands::get_pending_requests,
            commands::accept_transfer,
            commands::reject_transfer,
            commands::peer_send_start,
            commands::peer_send_cancel,
            commands::pull_download_from_peer,
            commands::set_share_password,
            commands::set_require_password,
            commands::stop_remote,
            commands::remote_share_start,
            commands::get_remote_status,
            commands::download_remote,
            commands::remote_receive_start,
            commands::remote_receive_password,
            commands::remote_receive_retry,
            commands::remote_receive_cancel,
            commands::get_last_remote_transport,
            commands::remote_reconnect,
            commands::get_transfers,
            commands::cancel_transfer,
            commands::cancel_all_transfers,
            commands::pause_lan_downloads,
            commands::resume_lan_downloads,
            commands::browse_health,
            commands::get_display_name,
            commands::set_display_name,
            commands::set_discoverable,
            commands::check_ap_isolation,
            commands::set_accepting_peers,
            commands::is_directory,
            commands::open_file,
            commands::reveal_in_explorer,
            commands::get_config,
            commands::update_config,
            commands::get_network_info,
            commands::register_alias,
            commands::unregister_alias,
            commands::clear_transfers,
            commands::get_last_snapshot,
            commands::replay_events,
            commands::get_downloads_dir,
            commands::quit_app,
            commands::clipboard_state,
            commands::clipboard_set_enabled,
            commands::clipboard_set_device_enabled,
            commands::clipboard_unpair,
            commands::clipboard_pairing_mode,
            commands::clipboard_pair_start,
            commands::clipboard_pair_answer,
        ])
        .build(tauri::generate_context!())
        .expect("error while building DropLink")
        .run(|_app, event| match event {
            RunEvent::Exit => desktop_backend::stop(),
            // droplink://receive/...: il link va alla UI così com'è, lo legge il core.
            #[cfg(target_os = "macos")]
            RunEvent::Opened { urls } => {
                let link = urls.iter().find(|u| u.scheme() == "droplink" && u.host_str() == Some("receive"));
                if let Some(link) = link {
                    *DEEP_LINK.lock().unwrap() = Some(link.to_string());
                    let _ = open_main(_app.clone());
                    let _ = _app.emit("deep-link", ());
                }
            }
            _ => {}
        });
}

/// Stato mostrato dalla tray, ricavato dagli eventi "droplink-event" del core.
#[derive(Default)]
struct TrayTracker {
    /// Richieste di trasferimento ancora senza decisione.
    pending_requests: HashSet<String>,
    /// Trasferimenti attivi in ordine di avvio: (id, direzione, passo del progresso).
    transfers: Vec<(String, String, u8)>,
    /// Ultimo stato applicato alla tray: l'icona si aggiorna solo se cambia.
    shown: Option<IconState>,
}

impl TrayTracker {
    fn apply(&mut self, event: &Value) {
        let data = event.get("data").unwrap_or(&Value::Null);
        match event_type(event) {
            Some("transfer_request") => {
                if let Some(id) = str_field(data, "request_id") {
                    self.pending_requests.insert(id.to_owned());
                }
            }
            Some(
                "transfer_request_accepted"
                | "transfer_request_rejected"
                | "transfer_request_expired",
            ) => {
                if let Some(id) = str_field(data, "request_id") {
                    self.pending_requests.remove(id);
                }
            }
            Some("transfer_started") => {
                let (Some(id), Some(direction)) =
                    (str_field(data, "id"), str_field(data, "direction"))
                else {
                    return;
                };
                self.upsert(id, direction, 0);
            }
            Some("transfer_progress") => {
                let (Some(id), Some(direction)) =
                    (str_field(data, "id"), str_field(data, "direction"))
                else {
                    return;
                };
                let bytes = data.get("bytes_transferred").and_then(Value::as_u64);
                let total = data.get("total_bytes").and_then(Value::as_u64);
                let step = icon::progress_step(bytes.unwrap_or(0), total.unwrap_or(0));
                self.upsert(id, direction, step);
            }
            Some("transfer_completed" | "transfer_failed" | "transfer_cancelled") => {
                if let Some(id) = str_field(data, "id") {
                    self.transfers.retain(|(known, _, _)| known != id);
                }
            }
            _ => {}
        }
    }

    /// Inserisce o aggiorna un trasferimento; un progresso senza start crea la voce.
    fn upsert(&mut self, id: &str, direction: &str, step: u8) {
        match self.transfers.iter_mut().find(|(known, _, _)| known == id) {
            Some(entry) => {
                entry.1 = direction.to_owned();
                entry.2 = step;
            }
            None => self
                .transfers
                .push((id.to_owned(), direction.to_owned(), step)),
        }
    }

    /// Le richieste hanno la precedenza; poi il trasferimento più recente.
    fn current(&self) -> IconState {
        if !self.pending_requests.is_empty() {
            return IconState::Request;
        }
        match self.transfers.last() {
            Some((_, direction, step)) if direction == "receiving" => IconState::Receiving {
                step: *step,
            },
            Some((_, _, step)) => IconState::Sending { step: *step },
            None => IconState::Idle,
        }
    }

    fn refresh(&mut self, app: &AppHandle) {
        let next = self.current();
        if self.shown == Some(next) {
            return;
        }
        let Ok(image) = icon::render(next) else {
            return;
        };
        if platform::set_tray_icon(app, image, next.is_template()) {
            self.shown = Some(next);
        }
    }
}

/// Il payload di "droplink-event" è una stringa JSON che contiene {type,data}.
fn parse_event(payload: &str) -> Option<Value> {
    let json: String = serde_json::from_str(payload).ok()?;
    serde_json::from_str(&json).ok()
}

fn event_type(value: &Value) -> Option<&str> {
    value.get("type")?.as_str()
}

fn str_field<'a>(data: &'a Value, key: &str) -> Option<&'a str> {
    data.get(key)?.as_str()
}

fn panel_window(app: &tauri::AppHandle) -> Result<WebviewWindow, String> {
    app.get_webview_window("panel")
        .ok_or_else(|| "finestra pannello assente".to_string())
}

/// Click sinistro sulla tray: nasconde il pannello se visibile, altrimenti lo mostra sotto l'icona.
fn toggle_panel(app: &tauri::AppHandle, rect: &Rect) {
    if MAIN_OPEN.load(Ordering::Relaxed) {
        return;
    }
    let Ok(panel) = panel_window(app) else {
        return;
    };
    // Su Windows il clic sulla tray toglie il focus prima del clic: il pannello appena nascosto resta chiuso.
    let just_hidden = BLUR_HIDDEN.lock().unwrap().is_some_and(|t| t.elapsed().as_millis() < 300);
    if panel.is_visible().unwrap_or(false) {
        let _ = panel.hide();
    } else if !just_hidden {
        show_panel(app, rect);
    }
}

/// Mostra il pannello sotto l'icona della tray.
fn show_panel(app: &tauri::AppHandle, rect: &Rect) {
    if MAIN_OPEN.load(Ordering::Relaxed) {
        return;
    }
    let Ok(panel) = panel_window(app) else {
        return;
    };
    let _ = position_panel(&panel, rect);
    let _ = panel.show();
    let _ = panel.set_focus();
    let _ = app.emit_to("panel", "panel-shown", ());
}

/// Centra il pannello sotto l'icona della tray, con x limitata al monitor che la contiene.
/// Con l'icona nella metà bassa del monitor (barra di Windows) il pannello si apre sopra.
fn position_panel(panel: &WebviewWindow, rect: &Rect) -> Result<(), String> {
    let scale = panel.scale_factor().map_err(|e| e.to_string())?;
    let rp = rect.position.to_logical::<f64>(scale);
    let rs = rect.size.to_logical::<f64>(scale);
    let cx = rp.x + rs.width / 2.0;

    let monitors = panel.available_monitors().map_err(|e| e.to_string())?;
    let mon = monitors
        .into_iter()
        .find(|m| {
            let m_scale = m.scale_factor();
            let mp = m.position().to_logical::<f64>(m_scale);
            let ms = m.size().to_logical::<f64>(m_scale);
            cx >= mp.x && cx < mp.x + ms.width
        })
        .or_else(|| panel.current_monitor().ok().flatten())
        .ok_or_else(|| "nessun monitor disponibile".to_string())?;

    let mon_scale = mon.scale_factor();
    let mp = mon.position().to_logical::<f64>(mon_scale);
    let ms = mon.size().to_logical::<f64>(mon_scale);
    // Larghezza esterna: su Windows include i bordi invisibili attorno alla finestra.
    let width = panel.outer_size().map_err(|e| e.to_string())?.to_logical::<f64>(scale).width;
    let x = (cx - width / 2.0).max(mp.x).min(mp.x + ms.width - width);
    let below = rp.y + rs.height / 2.0 < mp.y + ms.height / 2.0;
    let bottom = (!below).then_some(rp.y - FLYOUT_GAP);
    *PANEL_BOTTOM.lock().unwrap() = bottom;
    let height = panel.outer_size().map_err(|e| e.to_string())?.to_logical::<f64>(scale).height;
    let y = bottom.map_or(rp.y + rs.height + FLYOUT_GAP, |b| b - height);

    panel
        .set_position(LogicalPosition::new(x, y))
        .map_err(|e| e.to_string())
}

/// Controlli della finestra principale, dove il clic va alla pagina e non trascina la finestra.
#[tauri::command]
fn set_drag_holes(rects: Vec<[f64; 4]>) {
    platform::set_holes(rects);
}

#[tauri::command]
fn login_item(enable: Option<bool>) -> Result<bool, String> {
    platform::login_item(enable)
}

/// Testo nella lingua dell'interfaccia, dai dizionari di ui/i18n (chiavi in italiano, come in i18n.js).
fn tr(app: &tauri::AppHandle, key: &str) -> String {
    app.asset_resolver()
        .get(format!("i18n/{}.json", platform::lang()))
        .and_then(|a| serde_json::from_slice::<serde_json::Value>(&a.bytes).ok())
        .and_then(|d| d.get(key)?.as_str().map(String::from))
        .unwrap_or_else(|| key.into())
}

/// Lingua dell'interfaccia scelta da macOS tra le .lproj del bundle, come per la nativa.
#[tauri::command]
fn lang() -> String {
    platform::lang()
}

/// Sincrono: CLLocationManager vuole il thread principale.
#[tauri::command]
fn wifi_ssid() -> Option<String> {
    platform::wifi_ssid()
}

#[tauri::command]
fn panel_fit(app: tauri::AppHandle, height: f64) -> Result<(), String> {
    if MAIN_OPEN.load(Ordering::Relaxed) {
        return Ok(());
    }
    if !height.is_finite() || height <= 0.0 {
        return Err("altezza del pannello non valida".into());
    }
    let panel = panel_window(&app)?;
    // GTK non ridimensiona una finestra non ridimensionabile: su Linux il pannello resta ridimensionabile.
    #[cfg(target_os = "linux")]
    let _ = panel.set_resizable(true);
    panel.set_size(LogicalSize::new(PANEL_WIDTH, height)).map_err(|e| e.to_string())?;
    match *PANEL_BOTTOM.lock().unwrap() {
        Some(bottom) => {
            let x = panel.outer_position().map_err(|e| e.to_string())?.to_logical::<f64>(panel.scale_factor().map_err(|e| e.to_string())?).x;
            panel.set_position(LogicalPosition::new(x, bottom - height)).map_err(|e| e.to_string())
        }
        None => Ok(()),
    }
}

/// "Apri DropLink": il pannello diventa la finestra principale, con titlebar trasparente e Dock.
#[tauri::command]
fn open_main(app: tauri::AppHandle) -> Result<(), String> {
    let w = panel_window(&app)?;
    MAIN_OPEN.store(true, Ordering::Relaxed);
    let e = |e: tauri::Error| e.to_string();
    platform::dock(&w, true).map_err(e)?;
    w.set_always_on_top(false).map_err(e)?;
    platform::window_style(&w, true)?;
    w.set_theme(Some(tauri::Theme::Dark)).map_err(e)?; // semafori e bordo scuri come la nativa
    w.set_min_size(Some(LogicalSize::new(MAIN_WIDTH, MAIN_HEIGHT))).map_err(e)?;
    w.set_max_size(Some(LogicalSize::new(MAIN_WIDTH, 10_000.0))).map_err(e)?;
    w.set_size(LogicalSize::new(MAIN_WIDTH, MAIN_HEIGHT)).map_err(e)?;
    // Prove: DL_SCREEN (parte del nome dello schermo) sceglie dove aprire la finestra.
    match std::env::var("DL_SCREEN").ok().and_then(|n| platform::screen_center(&n, MAIN_WIDTH, MAIN_HEIGHT)) {
        Some((x, y)) => w.set_position(LogicalPosition::new(x, y)).map_err(e)?,
        None => w.center().map_err(e)?,
    }
    w.show().map_err(e)?;
    w.set_focus().map_err(e)?;
    w.emit("dl-mode", "main").map_err(e)
}

/// La UI prende il codice del deep link quando il core è pronto.
#[tauri::command]
fn take_deep_link() -> Option<String> {
    DEEP_LINK.lock().unwrap().take()
}

/// Finestra Impostazioni, separata come nella nativa: stesso aspetto della principale.
/// Chiusa, viene distrutta; se la principale non è aperta l'app torna solo nella barra dei menu.
#[tauri::command]
async fn open_settings(app: tauri::AppHandle) -> Result<(), String> {
    // async: su Windows un comando sincrono che crea una finestra blocca il thread principale.
    let e = |e: tauri::Error| e.to_string();
    if let Some(w) = app.get_webview_window("settings") {
        w.show().map_err(e)?;
        w.unminimize().map_err(e)?;
        return w.set_focus().map_err(e);
    }
    let w = WebviewWindowBuilder::new(&app, "settings", WebviewUrl::App("settings.html".into()))
        .title(tr(&app, "Impostazioni"))
        .inner_size(MAIN_WIDTH, SETTINGS_HEIGHT)
        .resizable(false)
        .theme(Some(tauri::Theme::Dark))
        .visible(false)
        .build()
        .map_err(e)?;
    // Stile e Dock toccano AppKit, che vuole il thread principale: questo comando è async.
    let (tx, rx) = std::sync::mpsc::channel();
    let styled = w.clone();
    app.run_on_main_thread(move || {
        let _ = tx.send(platform::window_style(&styled, true).and_then(|_| platform::dock(&styled, true).map_err(|e| e.to_string())));
    })
    .map_err(e)?;
    rx.recv().map_err(|e| e.to_string())??;
    let handle = app.clone();
    w.on_window_event(move |event| {
        if matches!(event, WindowEvent::Destroyed) {
            commands::clipboard_pairing_mode(false);
        }
        if matches!(event, WindowEvent::Destroyed) && !MAIN_OPEN.load(Ordering::Relaxed) {
            if let Ok(panel) = panel_window(&handle) {
                let _ = platform::dock(&panel, false);
            }
        }
    });
    // Sopra la principale, se aperta (stessa larghezza): sullo schermo dove si sta lavorando.
    match panel_window(&app).ok().filter(|_| MAIN_OPEN.load(Ordering::Relaxed)).and_then(|m| m.outer_position().ok()) {
        Some(p) => w.set_position(p).map_err(e)?,
        None => w.center().map_err(e)?,
    }
    w.show().map_err(e)?;
    w.set_focus().map_err(e)
}

/// Chiusura della finestra principale: torna pannello nascosto e l'app esce dal Dock.
fn close_main(w: &WebviewWindow) -> tauri::Result<()> {
    MAIN_OPEN.store(false, Ordering::Relaxed);
    w.hide()?;
    w.set_min_size(None::<LogicalSize<f64>>)?;
    w.set_max_size(None::<LogicalSize<f64>>)?;
    platform::window_style(w, false).map_err(|e| tauri::Error::Io(std::io::Error::other(e)))?;
    w.set_always_on_top(true)?;
    w.set_size(LogicalSize::new(PANEL_WIDTH, PANEL_HEIGHT))?;
    w.set_background_color(Some(tauri::window::Color(0, 0, 0, 0)))?;
    platform::round_corners(w, PANEL_RADIUS).map_err(|e| tauri::Error::Io(std::io::Error::other(e)))?;
    platform::dock(w, false)?;
    w.emit("dl-mode", "panel")
}

#[tauri::command]
fn hide_panel(app: tauri::AppHandle) -> Result<(), String> {
    panel_window(&app)?.hide().map_err(|e| e.to_string())
}

/// Anteprima del file in PNG, come FilePreviewView della nativa (vedi platform::file_preview).
#[tauri::command]
fn file_thumb(path: String) -> Result<tauri::ipc::Response, String> {
    platform::file_preview(&path).map(tauri::ipc::Response::new).ok_or_else(|| "nessuna anteprima".into())
}

/// QR del testo come SVG: moduli bianchi su sfondo trasparente, zona silenziosa di 1 modulo.
#[tauri::command]
fn qr_svg(text: String) -> Result<String, String> {
    let code = QrCode::with_error_correction_level(text.as_bytes(), EcLevel::L).map_err(|e| e.to_string())?;
    let width = code.width();
    let mut path = String::new();
    for (i, module) in code.to_colors().iter().enumerate() {
        if matches!(module, Color::Dark) {
            // +1 per la zona silenziosa attorno al codice.
            let x = i % width + 1;
            let y = i / width + 1;
            let _ = write!(path, "M{x},{y}h1v1h-1z");
        }
    }
    let size = width + 2;
    Ok(format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {size} {size}" shape-rendering="crispEdges"><path fill="#000" d="{path}"/></svg>"##
    ))
}

/// Avvia il core dallo splash, dopo la card della rete locale: il primo mDNS fa comparire il dialog
/// di sistema, come su iOS dopo la sua spiegazione. Le chiamate successive non fanno nulla.
#[tauri::command]
fn boot(app: tauri::AppHandle, port: u16) -> Result<(), String> {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, Ordering::SeqCst) {
        return Ok(());
    }
    // La porta scelta nelle Impostazioni: il core non salva la sua config.
    desktop_backend::start(&app, port).map_err(|e| e.to_string())?;
    clipboard::start();
    Ok(())
}

/// Notifiche: None se mai chieste. Con `request` le chiede. Gira fuori dal thread principale:
/// aspetta la risposta del centro notifiche.
#[tauri::command(async)]
fn notification_permission(request: bool) -> Option<bool> {
    platform::notifications(request)
}

/// Posizione (serve al nome Wi-Fi): None se mai chiesta. Con `request` mostra il dialog di sistema.
#[tauri::command]
fn location_permission(request: bool) -> Option<bool> {
    platform::location(request)
}

/// Notifica di sistema (platform::notify): senza `title` toglie quella con lo stesso `id`.
#[tauri::command]
fn notify(id: String, title: Option<String>, body: Option<String>, category: Option<String>) {
    platform::notify(&id, title.as_deref(), body.as_deref().unwrap_or(""), category.as_deref().unwrap_or(""));
}
