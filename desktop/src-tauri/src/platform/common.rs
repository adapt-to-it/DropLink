//! Windows e Linux: stessa API di macos.rs, con i plugin di Tauri o a vuoto dove il sistema non ha l'equivalente.

use std::sync::atomic::Ordering;
use std::sync::OnceLock;
use tauri::{AppHandle, WebviewWindow};
use tauri_plugin_autostart::{ManagerExt, MacosLauncher};
use tauri_plugin_notification::NotificationExt;

static NOTIFY_APP: OnceLock<AppHandle> = OnceLock::new();

pub fn login_item(enable: Option<bool>) -> Result<bool, String> {
    let app = NOTIFY_APP.get().ok_or("app non inizializzata")?;
    let manager = app.autolaunch();
    if let Some(on) = enable {
        if on { manager.enable() } else { manager.disable() }.map_err(|e| e.to_string())?;
    }
    manager.is_enabled().map_err(|e| e.to_string())
}

pub fn location(_request: bool) -> Option<bool> {
    Some(true)
}

#[cfg(windows)]
pub fn wifi_ssid() -> Option<String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = std::process::Command::new("netsh")
        .args(["wlan", "show", "interfaces"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8_lossy(&out.stdout).lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        (key.trim() == "SSID").then(|| value.trim().to_string()).filter(|s| !s.is_empty())
    })
}

#[cfg(not(windows))]
pub fn wifi_ssid() -> Option<String> {
    let out = std::process::Command::new("nmcli")
        .args(["-t", "-f", "active,ssid", "dev", "wifi"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8_lossy(&out.stdout).lines().find_map(|line| {
        // nmcli -t escapa i due punti nei nomi con "\:"
        line.strip_prefix("yes:").map(|s| s.replace("\\:", ":")).filter(|s| !s.is_empty())
    })
}

pub fn notifications(_request: bool) -> Option<bool> {
    Some(true)
}

pub fn notifications_setup(app: AppHandle, _labels: [String; 4]) {
    let _ = app.plugin(tauri_plugin_notification::init());
    let _ = app.plugin(tauri_plugin_autostart::init(MacosLauncher::LaunchAgent, None));
    let _ = NOTIFY_APP.set(app);
}

pub fn notify(_id: &str, title: Option<&str>, body: &str, category: &str) {
    let (Some(app), Some(title)) = (NOTIFY_APP.get(), title) else {
        return;
    };
    let _ = app.notification().builder().title(title).body(body).show();
    if category == "TRANSFER_REQUEST" && !crate::MAIN_OPEN.load(Ordering::Relaxed) {
        let _ = crate::open_main(app.clone());
    }
}

pub fn begin_core_activity() {}

pub fn begin_transfer_activity() {}

pub fn end_transfer_activity() {}

pub fn round_corners(_window: &WebviewWindow, _radius: f64) -> Result<(), String> {
    Ok(())
}

pub fn window_style(window: &WebviewWindow, _main: bool) -> Result<(), String> {
    window.set_decorations(false).map_err(|e| e.to_string())?;
    #[cfg(windows)]
    {
        use windows::Win32::{Foundation::HWND, Graphics::Dwm::*};
        window.set_shadow(true).map_err(|e| e.to_string())?;
        // Angoli arrotondati come su macOS: Windows 11 li disegna anche senza bordi di sistema.
        // Windows 10 non ha l'attributo: la chiamata fallisce e la finestra resta squadrata.
        let hwnd = HWND(window.hwnd().map_err(|e| e.to_string())?.0);
        let round = DWMWCP_ROUND;
        // SAFETY: hwnd è la finestra viva di Tauri; il puntatore e la dimensione descrivono `round`.
        let _ = unsafe {
            DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &round as *const _ as _, size_of_val(&round) as u32)
        };
    }
    Ok(())
}

pub fn screen_center(_name: &str, _w: f64, _h: f64) -> Option<(f64, f64)> {
    None
}

pub fn file_preview(_path: &str) -> Option<Vec<u8>> {
    None
}

pub fn set_holes(_holes: Vec<[f64; 4]>) {}

pub fn lang() -> String {
    let locale = sys_locale::get_locale().unwrap_or_default();
    if locale.starts_with("zh") {
        return "zh-Hans".into();
    }
    let code = locale.split(['-', '_']).next().unwrap_or("");
    match code {
        "it" | "en" | "de" | "fr" | "es" | "ru" | "el" | "ar" => code.into(),
        _ => "en".into(),
    }
}

pub fn dock(window: &WebviewWindow, on: bool) -> tauri::Result<()> {
    window.set_skip_taskbar(!on)
}

pub fn app_menu(_app: &AppHandle) -> tauri::Result<()> {
    Ok(())
}
