// Icona della tray: stessi stati e disegno di MenuBarIconRenderer (Swift).
// Usa solo l'alpha di icons/tray.png, che è già la maschera del logo a 36x36.

use tauri::image::Image;

const CANVAS: u32 = 36;
/// Barra di avanzamento: 12x2 pt nativi, a 2x.
const TRACK_X: u32 = 6;
const TRACK_Y: u32 = 32;
const TRACK_W: u32 = 24;
const TRACK_H: u32 = 4;
/// Traccia al 30% di opacità, come nativo.
const TRACK_ALPHA: u8 = 77;
/// Pallino di richiesta: 6 pt nativi in alto a destra, a 2x.
const DOT_CX: f64 = 30.0;
const DOT_CY: f64 = 6.0;
const DOT_R: f64 = 6.0;
/// Passi del progresso: uno ogni 5%.
pub const PROGRESS_STEPS: u8 = 20;

const BLACK: [u8; 3] = [0, 0, 0];
/// Theme.accent (0.35, 0.82, 0.98).
const ACCENT: [u8; 3] = [0x59, 0xD1, 0xFA];
/// Theme.vibrantGreen (0.2, 0.9, 0.5).
const GREEN: [u8; 3] = [0x33, 0xE6, 0x80];
/// labelColor della barra dei menu scura.
const WHITE: [u8; 3] = [255, 255, 255];
/// Theme.destructive (1.0, 0.26, 0.25).
const DESTRUCTIVE: [u8; 3] = [0xFF, 0x42, 0x40];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconState {
    Idle,
    Sending { step: u8 },
    Receiving { step: u8 },
    Request,
}

impl IconState {
    /// Solo lo stato a riposo è template: negli altri il colore va mantenuto.
    pub fn is_template(self) -> bool {
        self == IconState::Idle
    }
}

/// Passo del progresso (0...PROGRESS_STEPS) da byte trasferiti e totali.
pub fn progress_step(bytes: u64, total: u64) -> u8 {
    if total == 0 {
        return 0;
    }
    let ratio = bytes.min(total) as f64 / total as f64;
    (ratio * PROGRESS_STEPS as f64).floor() as u8
}

/// Disegna l'icona per lo stato dato, come RGBA owned 36x36.
pub fn render(state: IconState) -> tauri::Result<Image<'static>> {
    let base = Image::from_bytes(include_bytes!("../icons/tray.png"))?;
    let mask = base.rgba();
    let mut out = vec![0u8; (CANVAS * CANVAS * 4) as usize];

    let logo_color = match state {
        IconState::Idle if cfg!(target_os = "macos") => BLACK, // template: macOS lo ricolora
        IconState::Idle => WHITE, // barra scura di Windows e dei pannelli Linux
        IconState::Sending { .. } => ACCENT,
        IconState::Receiving { .. } => GREEN,
        IconState::Request => WHITE,
    };
    for (i, px) in mask.chunks_exact(4).enumerate() {
        if px[3] != 0 {
            put(&mut out, i as u32 % CANVAS, i as u32 / CANVAS, logo_color, px[3]);
        }
    }

    match state {
        IconState::Sending { step } => draw_track(&mut out, ACCENT, step),
        IconState::Receiving { step } => draw_track(&mut out, GREEN, step),
        IconState::Idle | IconState::Request => {}
    }

    if state == IconState::Request {
        for y in 0..CANVAS {
            for x in 0..CANVAS {
                let dx = x as f64 + 0.5 - DOT_CX;
                let dy = y as f64 + 0.5 - DOT_CY;
                if dx * dx + dy * dy <= DOT_R * DOT_R {
                    put(&mut out, x, y, DESTRUCTIVE, 255);
                }
            }
        }
    }

    Ok(Image::new_owned(out, CANVAS, CANVAS))
}

fn draw_track(out: &mut [u8], color: [u8; 3], step: u8) {
    let step = u32::from(step.min(PROGRESS_STEPS));
    let filled = TRACK_W * step / u32::from(PROGRESS_STEPS);
    for y in TRACK_Y..TRACK_Y + TRACK_H {
        for x in TRACK_X..TRACK_X + TRACK_W {
            let alpha = if x - TRACK_X < filled { 255 } else { TRACK_ALPHA };
            put(out, x, y, color, alpha);
        }
    }
}

fn put(out: &mut [u8], x: u32, y: u32, color: [u8; 3], alpha: u8) {
    let idx = ((y * CANVAS + x) * 4) as usize;
    out[idx..idx + 4].copy_from_slice(&[color[0], color[1], color[2], alpha]);
}
