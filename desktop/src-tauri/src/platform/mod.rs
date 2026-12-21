//! Differenze per sistema: ogni sistema espone la stessa API a main.rs.
//! macOS ha la sua (macos.rs); Windows e Linux condividono common.rs e differiscono solo nella tray.

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::*;

#[cfg(not(target_os = "macos"))]
mod common;
#[cfg(not(target_os = "macos"))]
pub use common::*;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::tray;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::{set_tray_icon, tray};

#[cfg(not(target_os = "linux"))]
use tauri::{image::Image, tray::TrayIcon, AppHandle};

/// Icona della tray di Tauri (macOS e Windows): il clic sinistro apre o chiude il pannello.
#[cfg(not(target_os = "linux"))]
fn build_tray(app: &AppHandle) -> tauri::Result<TrayIcon> {
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
    TrayIconBuilder::with_id(crate::TRAY_ID)
        .icon(crate::icon::render(crate::icon::IconState::Idle)?)
        .icon_as_template(true)
        .tooltip("DropLink")
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, rect, .. } = event {
                crate::toggle_panel(tray.app_handle(), &rect);
            }
        })
        .build(app)
}

/// Cambia l'icona della tray; false se non c'è o non si aggiorna.
#[cfg(not(target_os = "linux"))]
pub fn set_tray_icon(app: &AppHandle, image: Image<'static>, template: bool) -> bool {
    let Some(tray) = app.tray_by_id(crate::TRAY_ID) else {
        return false;
    };
    let ok = tray.set_icon(Some(image)).is_ok();
    if ok {
        let _ = tray.set_icon_as_template(template);
    }
    ok
}
