//! Backend comune alle app Tauri desktop: comandi verso il core e avvio del core.

pub mod commands;
pub use droplink_core::clipboard;
mod network_listener;

use std::sync::OnceLock;
use tauri::{Emitter, Manager};

static APP_HANDLE: OnceLock<tauri::AppHandle> = OnceLock::new();

/// Callback C chiamata dal core su thread arbitrario: emette "droplink-event" con il JSON.
unsafe extern "C" fn on_droplink_event(json: *const std::os::raw::c_char) {
    if json.is_null() {
        return;
    }
    if let Some(handle) = APP_HANDLE.get() {
        if let Ok(json_str) = unsafe { std::ffi::CStr::from_ptr(json) }.to_str() {
            let _ = handle.emit("droplink-event", json_str);
        }
    }
}

/// Avvia il core sulla porta data, il ponte degli eventi, il listener di rete,
/// l'aggiornamento del bundle web e discovery + browsing.
pub fn start(app: &tauri::AppHandle, port: u16) -> Result<(), Box<dyn std::error::Error>> {
    // web_ui_path dalla cartella Resources del bundle: il core non embeda la UI del link LAN.
    if let Ok(web_dir) = app.path().resolve("web", tauri::path::BaseDirectory::Resource) {
        if web_dir.is_dir() {
            if let Ok(current) = droplink_core::api::get_config() {
                if let Some(mut obj) = current.as_object().cloned() {
                    if !matches!(obj.get("web_ui_path"), Some(v) if !v.is_null()) {
                        obj.insert(
                            "web_ui_path".to_string(),
                            serde_json::Value::String(web_dir.to_string_lossy().into()),
                        );
                        let _ = droplink_core::api::update_config(&serde_json::Value::Object(obj).to_string());
                    }
                }
            }
        }
    }

    droplink_core::api::start(port)?;

    let _ = APP_HANDLE.set(app.clone());
    droplink_core::event_bus::register_callback(on_droplink_event);

    network_listener::start();

    // Hot-update del bundle web/, bloccante fino a ~35s; applicato al prossimo avvio.
    tauri::async_runtime::spawn_blocking(|| {
        let res = droplink_core::api::web_update_check_and_apply(None);
        if res["ok"] != true {
            tracing::warn!("[WebBundle] update skipped: {}", res);
        }
    });

    let display_name = droplink_core::api::get_display_name();
    let _ = droplink_core::api::start_discovery(&display_name);
    let _ = droplink_core::api::start_browsing();
    Ok(())
}

/// Ferma eventi, mDNS e core all'uscita dell'app.
pub fn stop() {
    droplink_core::event_bus::unregister_callback();
    let _ = droplink_core::api::stop_browsing();
    let _ = droplink_core::api::stop_discovery();
    let _ = droplink_core::api::stop();
}
