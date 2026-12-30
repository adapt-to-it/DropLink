use droplink_core::{api, clipboard};
use std::ffi::CStr;
use std::os::raw::c_char;
use std::path::Path;
#[allow(unused_imports)]
use std::path::PathBuf;
use tauri::Manager;

/// Errore verso la UI: solo il codice stabile; il testo tecnico va nel log.
fn code(e: api::ApiError) -> String {
    tracing::warn!("{e}");
    e.code().to_string()
}

extern "C" {
    fn droplink_get_last_snapshot() -> *mut c_char;
    fn droplink_free_string(p: *mut c_char);
    fn droplink_replay_event_snapshot();
}

#[tauri::command]
pub fn get_version() -> String {
    api::version().to_string()
}

#[tauri::command]
pub fn get_status() -> Result<serde_json::Value, String> {
    let status = api::get_status().map_err(code)?;
    serde_json::to_value(status).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn start_core(port: u16) -> Result<(), String> {
    api::start(port).map_err(code)
}

#[tauri::command]
pub fn stop_core() -> Result<(), String> {
    api::stop().map_err(code)
}

#[tauri::command]
pub fn share_file(path: String, password: Option<String>) -> Result<serde_json::Value, String> {
    if let Some(ref pw) = password {
        api::set_share_password(Some(pw.clone())).map_err(code)?;
    }
    let result = api::share_file(Path::new(&path)).map_err(code)?;
    let result_id = result.file_id.clone();
    let mut value = serde_json::to_value(result).map_err(|e| e.to_string())?;
    // Size per il payload della transfer request peer-to-peer (WIN-03): dal core,
    // perché per l'archivio virtuale il file su disco non è l'archivio intero.
    let size = api::list_shared()
        .ok()
        .and_then(|files| files.into_iter().find(|f| f.id == result_id))
        .map(|f| f.size)
        .unwrap_or(0);
    value["size"] = serde_json::json!(size);
    Ok(value)
}

#[tauri::command]
pub fn stop_all_sharing() -> Result<(), String> {
    api::stop_all_sharing().map_err(code)
}

#[tauri::command]
pub fn list_shared_files() -> Result<serde_json::Value, String> {
    let files = api::list_shared().map_err(code)?;
    serde_json::to_value(files).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn enable_receiving(save_path: String, password: Option<String>) -> Result<(), String> {
    if let Some(ref pw) = password {
        api::set_share_password(Some(pw.clone())).map_err(code)?;
    }
    api::enable_receiving(Path::new(&save_path)).map_err(code)
}

#[tauri::command]
pub fn disable_receiving() -> Result<(), String> {
    api::disable_receiving().map_err(code)
}

#[tauri::command]
pub fn get_receiving_status() -> Result<serde_json::Value, String> {
    api::get_receiving_status().map_err(code)
}

#[tauri::command]
pub fn share_files(
    paths: Vec<String>,
    archive_name: String,
    password: Option<String>,
) -> Result<(), String> {
    if let Some(ref pw) = password {
        api::set_share_password(Some(pw.clone())).map_err(code)?;
    }
    let file_paths: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
    api::share_files(&file_paths, &archive_name).map_err(code)
}

#[tauri::command]
pub fn get_compression_status() -> Result<serde_json::Value, String> {
    api::get_compression_status().map_err(code)
}

#[tauri::command]
pub fn cancel_compression() -> Result<(), String> {
    api::cancel_compression().map_err(code)
}

#[tauri::command]
pub fn start_discovery(display_name: String) -> Result<(), String> {
    api::start_discovery(&display_name).map_err(code)
}

#[tauri::command]
pub fn stop_discovery() -> Result<(), String> {
    api::stop_discovery().map_err(code)
}

#[tauri::command]
pub fn start_browsing() -> Result<(), String> {
    api::start_browsing().map_err(code)
}

#[tauri::command]
pub fn stop_browsing() -> Result<(), String> {
    api::stop_browsing().map_err(code)
}

#[tauri::command]
pub fn get_discovered_devices() -> Result<serde_json::Value, String> {
    api::get_discovered_devices().map_err(code)
}

// ─── Transfer Request ────────────────────────────────────────────

#[tauri::command]
pub fn get_pending_requests() -> Result<serde_json::Value, String> {
    let requests = api::get_pending_requests().map_err(code)?;
    serde_json::to_value(&requests).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn accept_transfer(request_id: String, save_dir: String) -> Result<(), String> {
    api::accept_transfer(&request_id, &save_dir).map_err(code)
}

#[tauri::command]
pub fn reject_transfer(request_id: String) -> Result<(), String> {
    api::reject_transfer(&request_id).map_err(code)
}

#[tauri::command]
pub fn peer_send_start(
    peer_ip: String,
    peer_port: u16,
    files_json: String,
    sender_name: String,
    peer_name: String,
) -> Result<(), String> {
    let files: Vec<droplink_core::types::FilePreview> =
        serde_json::from_str(&files_json).map_err(|e| e.to_string())?;
    api::peer_send_start(&peer_ip, peer_port, files, &sender_name, &peer_name);
    Ok(())
}

#[tauri::command]
pub fn peer_send_cancel() {
    api::peer_send_cancel();
}

#[tauri::command]
pub fn pull_download_from_peer(
    sender_ip: String,
    sender_port: u16,
    file_id: String,
    file_name: String,
    file_size: u64,
    save_path: String,
    peer_name: String,
) -> Result<(), String> {
    api::pull_download_from_peer(&sender_ip, sender_port, &file_id, &file_name, file_size, &save_path, &peer_name)
        .map_err(code)
}

// ─── Password Protection ─────────────────────────────────────────

#[tauri::command]
pub fn set_require_password(required: bool) -> Result<(), String> {
    api::set_require_password(required).map_err(code)
}

#[tauri::command]
pub fn set_share_password(password: Option<String>) -> Result<(), String> {
    api::set_share_password(password).map_err(code)
}

// ─── Remote P2P ──────────────────────────────────────────────────

// Le chiamate al relay e l'hash iroh (minuti su file enormi) bloccano: un
// comando sincrono girerebbe sul thread main e congelerebbe la finestra.
async fn off_main<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn stop_remote() -> Result<(), String> {
    off_main(|| api::stop_remote().map_err(code)).await
}

#[tauri::command]
pub fn remote_share_start(relay_url: String) {
    api::remote_share_start(&relay_url);
}

#[tauri::command]
pub fn get_remote_status() -> Result<serde_json::Value, String> {
    api::get_remote_status().map_err(code)
}

#[tauri::command]
pub async fn download_remote(ticket_json: String, save_path: String) -> Result<(), String> {
    off_main(move || api::download_remote(&ticket_json, &save_path).map_err(code)).await
}

#[tauri::command]
pub fn remote_receive_start(relay_url: String, input: String, save_path: String) {
    api::remote_receive_start(&relay_url, &input, &save_path);
}

#[tauri::command]
pub fn remote_receive_password(password: String) {
    api::remote_receive_password(&password);
}

#[tauri::command]
pub fn remote_receive_retry() {
    api::remote_receive_retry();
}

#[tauri::command]
pub fn remote_receive_cancel() {
    api::remote_receive_cancel();
}

#[tauri::command]
pub fn get_last_remote_transport() -> Result<serde_json::Value, String> {
    api::get_last_remote_transport().map_err(code)
}

#[tauri::command]
pub fn remote_reconnect() -> Result<i32, String> {
    api::remote_manual_reconnect().map_err(code)
}

// ─── Unified Transfers ──────────────────────────────────────────

#[tauri::command]
pub fn get_transfers() -> Result<serde_json::Value, String> {
    let transfers = api::get_transfers();
    serde_json::to_value(transfers).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn cancel_transfer(id: String) {
    api::cancel_transfer(&id);
}

#[tauri::command]
pub fn cancel_all_transfers() {
    api::cancel_all_transfers();
}

#[tauri::command]
pub fn pause_lan_downloads() {
    api::pause_lan_downloads();
}

#[tauri::command]
pub fn resume_lan_downloads() {
    api::resume_lan_downloads();
}

#[tauri::command]
pub fn browse_health() -> bool {
    api::browse_health()
}

#[tauri::command]
pub fn get_display_name() -> String {
    api::get_display_name()
}

#[tauri::command]
pub fn set_display_name(name: String) -> Result<(), String> {
    api::set_display_name(&name).map_err(code)
}

#[tauri::command]
pub fn check_ap_isolation() -> Result<serde_json::Value, String> {
    api::check_ap_isolation().map_err(code)
}

#[tauri::command]
pub fn set_discoverable(discoverable: bool) -> Result<(), String> {
    api::set_discoverable(discoverable).map_err(code)
}

#[tauri::command]
pub fn set_accepting_peers(accepting: bool) -> Result<(), String> {
    api::set_accepting_peers(accepting).map_err(code)
}

#[tauri::command]
pub fn is_directory(path: String) -> bool {
    Path::new(&path).is_dir()
}

// ─── File Actions ───────────────────────────────────────────────

#[tauri::command]
pub fn open_file(path: String) -> Result<(), String> {
    open::that(&path).map_err(|e| format!("Cannot open file: {}", e))
}

#[tauri::command]
pub fn reveal_in_explorer(path: String) -> Result<(), String> {
    let p = Path::new(&path);
    let folder = if p.is_file() {
        p.parent().unwrap_or(p)
    } else {
        p
    };

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        if p.is_file() {
            std::process::Command::new("explorer")
                // Con «/» nel percorso, o virgole senza virgolette, explorer apre un'altra cartella.
                .raw_arg(format!("/select,\"{}\"", path.replace('/', "\\")))
                .creation_flags(CREATE_NO_WINDOW)
                .spawn()
                .map_err(|e| format!("Cannot open explorer: {}", e))?;
        } else {
            open::that(folder).map_err(|e| format!("Cannot open folder: {}", e))?;
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        open::that(folder).map_err(|e| format!("Cannot open folder: {}", e))?;
    }

    Ok(())
}

// ─── Settings & Network Info ─────────────────────────────────────

#[tauri::command]
pub fn get_config() -> Result<serde_json::Value, String> {
    api::get_config().map_err(code)
}

#[tauri::command]
pub fn update_config(config_json: String) -> Result<bool, String> {
    api::update_config(&config_json).map_err(code)
}

#[tauri::command]
pub fn get_network_info() -> Result<serde_json::Value, String> {
    api::get_network_info().map_err(code)
}

#[tauri::command]
pub fn register_alias(alias_name: String) -> Result<(), String> {
    api::register_alias(&alias_name).map_err(code)
}

#[tauri::command]
pub fn unregister_alias() -> Result<(), String> {
    api::unregister_alias().map_err(code)
}

// ─── Stato core e finestre ──────────────────────────────────────

#[tauri::command]
pub fn clear_transfers() {
    api::clear_transfers();
}

/// Snapshot dell'orchestrator come JSON, oppure null se non ancora disponibile.
#[tauri::command]
pub fn get_last_snapshot() -> Result<serde_json::Value, String> {
    let raw = unsafe { droplink_get_last_snapshot() };
    if raw.is_null() {
        return Ok(serde_json::Value::Null);
    }
    let text = unsafe { CStr::from_ptr(raw) }.to_string_lossy().into_owned();
    unsafe { droplink_free_string(raw) };
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn replay_events() {
    unsafe { droplink_replay_event_snapshot() };
}

#[tauri::command]
pub fn get_downloads_dir(app: tauri::AppHandle) -> Result<String, String> {
    app.path()
        .download_dir()
        .map(|p| p.to_string_lossy().into_owned())
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn quit_app(app: tauri::AppHandle) {
    app.exit(0);
}

// ─── Appunti condivisi ─────────────────────────────────────────

#[tauri::command]
pub fn clipboard_state() -> serde_json::Value {
    clipboard::state()
}

#[tauri::command]
pub fn clipboard_set_enabled(on: bool) {
    clipboard::set_enabled(on);
}

#[tauri::command]
pub fn clipboard_set_device_enabled(id: String, on: bool) {
    clipboard::set_device_enabled(&id, on);
}

#[tauri::command]
pub fn clipboard_unpair(id: String) {
    clipboard::unpair(&id);
}

#[tauri::command]
pub fn clipboard_pairing_mode(on: bool) {
    clipboard::set_pairing_mode(on);
}

#[tauri::command]
pub fn clipboard_pair_start(ip: String, port: u16) {
    clipboard::pair_start(&ip, port);
}

#[tauri::command]
pub fn clipboard_pair_answer(accept: bool) {
    clipboard::pair_answer(accept);
}
