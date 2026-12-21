//! Tray su Linux via StatusNotifierItem (ksni): la tray di Tauri (AppIndicator) non emette il clic.

use std::sync::OnceLock;

use ksni::blocking::TrayMethods;
use tauri::{image::Image, AppHandle, PhysicalPosition, PhysicalSize, Rect};

/// Handle del servizio ksni: tiene viva la tray per tutta la durata dell'app.
static HANDLE: OnceLock<ksni::blocking::Handle<Tray>> = OnceLock::new();

struct Tray {
    app: AppHandle,
    icon: Vec<ksni::Icon>,
}

impl Tray {
    /// Le callback di ksni girano sul thread D-Bus: le finestre si toccano dal main thread.
    fn on_main(&self, f: impl FnOnce(&AppHandle) + Send + 'static) {
        let app = self.app.clone();
        let _ = self.app.run_on_main_thread(move || f(&app));
    }

    fn item(label: String, f: fn(&AppHandle)) -> ksni::MenuItem<Self> {
        ksni::menu::StandardItem {
            label,
            activate: Box::new(move |tray: &mut Self| tray.on_main(f)),
            ..Default::default()
        }
        .into()
    }
}

impl ksni::Tray for Tray {
    fn id(&self) -> String {
        "droplink".into()
    }

    fn title(&self) -> String {
        "DropLink".into()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        self.icon.clone()
    }

    fn activate(&mut self, x: i32, y: i32) {
        // Il protocollo dà il punto del click, non il rettangolo dell'icona.
        let rect = Rect {
            position: PhysicalPosition::new(x, y).into(),
            size: PhysicalSize::new(0, 0).into(),
        };
        self.on_main(move |app| crate::toggle_panel(app, &rect));
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        vec![
            Self::item(crate::tr(&self.app, "Apri DropLink"), |app| {
                let _ = crate::open_main(app.clone());
            }),
            Self::item(crate::tr(&self.app, "Impostazioni"), |app| {
                tauri::async_runtime::spawn(crate::open_settings(app.clone()));
            }),
            // Non tutte le tray inoltrano il click sinistro: il pannello si apre anche da qui.
            Self::item(crate::tr(&self.app, "Pannello rapido"), |app| {
                let Ok(pos) = app.cursor_position() else {
                    return;
                };
                let rect = Rect {
                    position: PhysicalPosition::new(pos.x as i32, pos.y as i32).into(),
                    size: PhysicalSize::new(0, 0).into(),
                };
                crate::show_panel(app, &rect);
            }),
            Self::item(crate::tr(&self.app, "Esci"), |app| app.exit(0)),
        ]
    }
}

/// Converte l'immagine RGBA in icona ksni ARGB in ordine di rete, come chiede il protocollo.
fn to_icon(image: &Image<'_>) -> ksni::Icon {
    let mut data = image.rgba().to_vec();
    for px in data.chunks_exact_mut(4) {
        px.rotate_right(1);
    }
    ksni::Icon {
        width: image.width() as i32,
        height: image.height() as i32,
        data,
    }
}

/// Registra l'icona. Senza un host StatusNotifier attende che compaia.
pub fn tray(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let icon = to_icon(&crate::icon::render(crate::icon::IconState::Idle)?);
    let tray = Tray {
        app: app.clone(),
        icon: vec![icon],
    };
    match tray.assume_sni_available(true).spawn() {
        Ok(handle) => {
            let _ = HANDLE.set(handle);
        }
        Err(e) => eprintln!("[Tray] StatusNotifierItem non registrato: {e}"),
    }
    Ok(())
}

/// Cambia l'icona della tray; false se non c'è o non si aggiorna.
/// Su Linux il parametro template non ha effetto: ksni non distingue icone template.
pub fn set_tray_icon(_app: &AppHandle, image: Image<'static>, _template: bool) -> bool {
    let Some(handle) = HANDLE.get() else {
        return false;
    };
    let icon = to_icon(&image);
    handle
        .update(|tray| tray.icon = vec![icon])
        .is_some()
}
