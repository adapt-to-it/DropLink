//! Appunti di sistema per gli appunti condivisi: osserva le copie e scrive quelle ricevute.
//! Il contenuto non va mai nei log. L'osservazione gira solo su macOS e Windows.

#![cfg_attr(not(any(target_os = "macos", windows)), allow(dead_code))]

use std::borrow::Cow;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use desktop_backend::clipboard::{self, Clip};

#[cfg(target_os = "macos")]
use objc2_app_kit::NSPasteboard;
#[cfg(windows)]
use windows::core::w;
#[cfg(windows)]
use windows::Win32::System::DataExchange::{GetClipboardSequenceNumber, IsClipboardFormatAvailable, RegisterClipboardFormatW};

/// Oltre questo numero di pixel un'immagine ricevuta non si decodifica: si rifiuta prima di allocare.
const MAX_PIXELS: usize = 50_000_000;
const POLL: Duration = Duration::from_millis(500);
const RETRIES: u32 = 5;
const RETRY_WAIT: Duration = Duration::from_millis(50);

/// Ultimo contatore degli appunti visto. Lo stesso lock copre lettura e scrittura.
static SEEN: Mutex<u64> = Mutex::new(0);

/// Avvia il thread che osserva gli appunti e registra la scrittura di quelli ricevuti.
pub fn start() {
    clipboard::on_receive(write_received);
    #[cfg(any(target_os = "macos", windows))]
    {
        *seen() = change_count();
        std::thread::spawn(observe);
    }
}

fn seen() -> MutexGuard<'static, u64> {
    SEEN.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(any(target_os = "macos", windows))]
fn observe() {
    loop {
        std::thread::sleep(POLL);
        // Il thread non ha un pool di rilascio automatico: su macOS ogni giro ne apre uno.
        #[cfg(target_os = "macos")]
        objc2::rc::autoreleasepool(|_| poll(&mut seen()));
        #[cfg(windows)]
        poll(&mut seen());
    }
}

/// Scrive un clip ricevuto. Sotto lo stesso lock il contatore visto diventa quello attuale: non si rispedisce.
fn write_received(clip: Clip) {
    let mut last = seen();
    let written = match clip {
        Clip::Text(text) => with_retry(|| arboard::Clipboard::new()?.set_text(text.as_str())),
        Clip::Png(bytes) => match decode_png(&bytes) {
            Ok(image) => with_retry(|| arboard::Clipboard::new()?.set_image(image.clone())),
            Err(_) => {
                eprintln!("appunti: PNG ricevuto non valido, ignorato");
                return;
            }
        },
    };
    if let Err(e) = written {
        eprintln!("appunti: scrittura non riuscita: {e}");
    }
    *last = change_count();
}

/// Appunti occupati da un'altra app: riprova fino a `RETRIES` volte, ogni `RETRY_WAIT`.
fn with_retry<T>(mut op: impl FnMut() -> Result<T, arboard::Error>) -> Result<T, arboard::Error> {
    let mut attempt = 0;
    loop {
        match op() {
            Err(arboard::Error::ClipboardOccupied) if attempt < RETRIES => {
                attempt += 1;
                std::thread::sleep(RETRY_WAIT);
            }
            other => return other,
        }
    }
}

/// Un solo controllo per ciclo: se il contatore è cambiato e la condivisione è attiva, legge e invia.
#[cfg(any(target_os = "macos", windows))]
fn poll(last: &mut u64) {
    let now = change_count();
    if now == *last {
        return;
    }
    *last = now;
    if clipboard::state()["enabled"].as_bool() != Some(true) {
        return;
    }
    if let Some(clip) = read_clip() {
        clipboard::send(clip);
    }
}

/// Ordine: contenuto riservato, elenco di file, testo, immagine. None se non c'è nulla da inviare.
#[cfg(any(target_os = "macos", windows))]
fn read_clip() -> Option<Clip> {
    if reserved() {
        return None;
    }
    let read = with_retry(|| {
        let mut board = arboard::Clipboard::new()?;
        match board.get().file_list() {
            Ok(files) if !files.is_empty() => return Ok(None),
            Err(e @ arboard::Error::ClipboardOccupied) => return Err(e),
            _ => {}
        }
        match board.get_text() {
            Ok(text) if !text.is_empty() => return Ok(Some(Clip::Text(text))),
            Err(e @ arboard::Error::ClipboardOccupied) => return Err(e),
            _ => {}
        }
        match board.get_image() {
            Ok(image) => Ok(encode_png(&image).ok().map(Clip::Png)),
            Err(e @ arboard::Error::ClipboardOccupied) => Err(e),
            Err(_) => Ok(None),
        }
    });
    match read {
        // Il marcatore può arrivare dopo il testo, mentre l'altra app sta ancora scrivendo.
        Ok(clip) => clip.filter(|_| !reserved()),
        Err(e) => {
            eprintln!("appunti: lettura non riuscita: {e}");
            None
        }
    }
}

/// Contatore di NSPasteboard: cambia a ogni scrittura negli appunti generali.
#[cfg(target_os = "macos")]
fn change_count() -> u64 {
    NSPasteboard::generalPasteboard().changeCount() as u64
}

/// Contatore della sequenza degli appunti di Windows: cambia a ogni copia.
#[cfg(windows)]
fn change_count() -> u64 {
    unsafe { GetClipboardSequenceNumber() as u64 }
}

#[cfg(not(any(target_os = "macos", windows)))]
fn change_count() -> u64 {
    0
}

/// Contenuto riservato: gli stessi marcatori che usano i gestori di appunti (password, dati transitori).
#[cfg(target_os = "macos")]
fn reserved() -> bool {
    const MARKERS: [&str; 3] = [
        "org.nspasteboard.ConcealedType",
        "org.nspasteboard.TransientType",
        "org.nspasteboard.AutoGeneratedType",
    ];
    match NSPasteboard::generalPasteboard().types() {
        Some(types) => types.iter().any(|t| MARKERS.contains(&t.to_string().as_str())),
        None => false,
    }
}

/// Contenuto riservato: i formati che Windows chiede di non far leggere agli ascoltatori.
/// `CanUploadToCloudClipboard` è un DWORD: vieta solo se vale 0, o se non si riesce a leggerlo.
#[cfg(windows)]
fn reserved() -> bool {
    let present = |name| unsafe {
        let format = RegisterClipboardFormatW(name);
        (format != 0 && IsClipboardFormatAvailable(format).is_ok()).then_some(format)
    };
    present(w!("ExcludeClipboardContentFromMonitorProcessing")).is_some()
        || present(w!("Clipboard Viewer Ignore")).is_some()
        || present(w!("CanUploadToCloudClipboard")).is_some_and(|format| {
            let value: Vec<u8> = clipboard_win::get_clipboard(clipboard_win::formats::RawData(format)).unwrap_or_default();
            value.iter().take(4).all(|b| *b == 0)
        })
}

/// Immagine RGBA di arboard in PNG a 8 bit per canale.
fn encode_png(image: &arboard::ImageData) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, u32::try_from(image.width)?, u32::try_from(image.height)?);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&image.bytes)?;
    writer.finish()?;
    Ok(out)
}

/// PNG in immagine RGBA a 8 bit. Rifiuta oltre `MAX_PIXELS` prima di allocare il buffer.
fn decode_png(bytes: &[u8]) -> Result<arboard::ImageData<'static>, Box<dyn std::error::Error>> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info()?;
    let (width, height) = reader.info().size();
    if width as usize * height as usize > MAX_PIXELS {
        return Err("immagine troppo grande".into());
    }
    let Some(size) = reader.output_buffer_size() else {
        return Err("dimensioni PNG non valide".into());
    };
    let mut buf = vec![0u8; size];
    let frame = reader.next_frame(&mut buf)?;
    buf.truncate(frame.buffer_size());
    let rgba: Vec<u8> = match frame.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => buf.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        png::ColorType::Grayscale => buf.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::GrayscaleAlpha => buf.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        png::ColorType::Indexed => return Err("PNG con tavolozza non normalizzato".into()),
    };
    Ok(arboard::ImageData {
        width: width as usize,
        height: height as usize,
        bytes: Cow::Owned(rgba),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rgba_image(width: usize, height: usize) -> arboard::ImageData<'static> {
        let bytes: Vec<u8> = (0..width * height * 4).map(|i| i as u8).collect();
        arboard::ImageData {
            width,
            height,
            bytes: Cow::Owned(bytes),
        }
    }

    #[test]
    fn png_round_trip() {
        let image = rgba_image(3, 2);
        let png = encode_png(&image).unwrap();
        let back = decode_png(&png).unwrap();
        assert_eq!((back.width, back.height), (3, 2));
        assert_eq!(&back.bytes[..], &image.bytes[..]);
    }

    #[test]
    fn png_invalid_is_rejected() {
        assert!(decode_png(b"non e' un png").is_err());
    }

    #[test]
    fn png_rgb_becomes_rgba() {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, 2, 1);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&[10, 20, 30, 40, 50, 60]).unwrap();
        writer.finish().unwrap();

        let image = decode_png(&out).unwrap();
        assert_eq!((image.width, image.height), (2, 1));
        assert_eq!(&image.bytes[..], &[10u8, 20, 30, 255, 40, 50, 60, 255][..]);
    }
}
