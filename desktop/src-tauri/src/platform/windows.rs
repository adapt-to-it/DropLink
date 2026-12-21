//! Tray su Windows: icona di Tauri, fissaggio nella barra e trascinamento di file sull'icona.

use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::atomic::Ordering;
use std::time::Duration;

use tauri::tray::TrayIcon;
use tauri::{AppHandle, PhysicalPosition, Rect};
use tauri_plugin_dialog::DialogExt;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const POLL: Duration = Duration::from_millis(100);
/// Sosta sopra l'icona prima di aprire il flyout, come il menu bar del mac.
const HOVER_TICKS: u32 = 3;

pub fn tray(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let t = super::build_tray(app)?;
    pin_icon(app.clone());
    watch_drag(app.clone(), t);
    Ok(())
}

/// Windows 11 salva la scelta in HKCU\Control Panel\NotifyIconSettings\<id>\IsPromoted.
/// Windows 10 non ha una chiave scrivibile e la pagina di sistema non sposta l'icona:
/// un messaggio spiega di trascinarla dall'overflow alla barra. Non una notifica: possono essere spente.
fn pin_icon(app: AppHandle) {
    let Some(exe) = std::env::current_exe()
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().replace('\'', "''")))
    else {
        return;
    };
    std::thread::spawn(move || {
        let script = format!(
            "$n = 0; Get-ChildItem 'HKCU:\\Control Panel\\NotifyIconSettings' -ErrorAction SilentlyContinue | \
             ForEach-Object {{ $p = (Get-ItemProperty $_.PSPath).ExecutablePath; \
             if ($p -and (Split-Path $p -Leaf) -eq '{exe}') {{ Set-ItemProperty $_.PSPath IsPromoted 1; $n++ }} }}; \
             exit [int]($n -eq 0)"
        );
        let pinned = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .is_ok_and(|s| s.success());
        if !pinned {
            app.dialog()
                .message(crate::tr(&app, "Trascina l'icona di DropLink dalla freccia ^ alla barra delle applicazioni per tenerla sempre visibile."))
                .title("DropLink")
                .show(|_| {});
        }
    });
}

fn contains(rect: &Rect, p: PhysicalPosition<f64>) -> bool {
    let pos = rect.position.to_physical::<f64>(1.0);
    let size = rect.size.to_physical::<f64>(1.0);
    p.x >= pos.x && p.x < pos.x + size.width && p.y >= pos.y && p.y < pos.y + size.height
}

fn inside_panel(app: &AppHandle, p: PhysicalPosition<f64>) -> bool {
    let Ok(panel) = crate::panel_window(app) else {
        return false;
    };
    match (panel.outer_position(), panel.outer_size()) {
        (Ok(pos), Ok(size)) => {
            let (x, y) = (pos.x as f64, pos.y as f64);
            p.x >= x && p.x < x + size.width as f64 && p.y >= y && p.y < y + size.height as f64
        }
        _ => false,
    }
}

/// Le icone dell'area di notifica non ricevono il drop. Un thread osserva tasto sinistro e
/// puntatore: un trascinamento iniziato fuori dall'icona che vi sosta apre il flyout, dove
/// il webview riceve il drop. Rilasciato fuori dal pannello, il flyout si richiude.
fn watch_drag(app: AppHandle, tray: TrayIcon) {
    std::thread::spawn(move || {
        let (mut was_down, mut from_outside, mut opened, mut ticks) = (false, false, false, 0);
        loop {
            std::thread::sleep(POLL);
            let down = unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) } < 0;
            let (Ok(cursor), Ok(Some(rect))) = (app.cursor_position(), tray.rect()) else {
                continue;
            };
            if !down {
                if opened && !inside_panel(&app, cursor) {
                    if let Ok(panel) = crate::panel_window(&app) {
                        let _ = panel.hide();
                    }
                }
                (was_down, opened, ticks) = (false, false, 0);
                continue;
            }
            if !was_down {
                // Una pressione sull'icona stessa è un clic, non un trascinamento.
                (was_down, from_outside) = (true, !contains(&rect, cursor));
            }
            if opened || !from_outside || crate::MAIN_OPEN.load(Ordering::Relaxed) {
                continue;
            }
            ticks = if contains(&rect, cursor) { ticks + 1 } else { 0 };
            if ticks >= HOVER_TICKS {
                opened = true;
                let handle = app.clone();
                let _ = app.run_on_main_thread(move || crate::show_panel(&handle, &rect));
            }
        }
    });
}
