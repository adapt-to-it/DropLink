// core/src/paths.rs
// Override globali per i path di download e dei file temporanei.
//
// Su macOS/Windows il core usa `dirs::download_dir()` (~/Downloads, %USERPROFILE%/Downloads)
// e `std::env::temp_dir()` (`$TMPDIR` / `/tmp`).
// Su iOS/Android non esistono Downloads né `/tmp` accessibili da Rust: la UI
// deve passare path app-scoped via `droplink_set_download_dir()` /
// `droplink_set_temp_dir()` prima del primo upload o compressione.

use arc_swap::ArcSwapOption;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

static OVERRIDE: OnceLock<ArcSwapOption<PathBuf>> = OnceLock::new();
static TEMP_OVERRIDE: OnceLock<ArcSwapOption<PathBuf>> = OnceLock::new();

fn slot() -> &'static ArcSwapOption<PathBuf> {
    OVERRIDE.get_or_init(|| ArcSwapOption::from(None))
}

fn temp_slot() -> &'static ArcSwapOption<PathBuf> {
    TEMP_OVERRIDE.get_or_init(|| ArcSwapOption::from(None))
}

/// Setta l'override del download dir. Passare None per resettare.
pub fn set_download_dir(path: Option<PathBuf>) {
    slot().store(path.map(std::sync::Arc::new));
}

/// Ritorna il download dir effettivo:
/// 1. override esplicito (FFI)
/// 2. dirs::download_dir() (desktop)
/// 3. std::env::temp_dir() (fallback)
pub fn download_dir() -> PathBuf {
    if let Some(p) = slot().load_full() {
        return (*p).clone();
    }
    dirs::download_dir().unwrap_or_else(std::env::temp_dir)
}

/// Setta l'override del temp dir (file temporanei: zip di compressione, ecc.).
/// Su Android `std::env::temp_dir()` punta a `/tmp`, non scrivibile dall'app:
/// la UI deve passare una dir app-scoped via FFI. Su iOS non serve:
/// `$TMPDIR` è già il tmp del container dell'app.
/// Passare None per resettare.
pub fn set_temp_dir(path: Option<PathBuf>) {
    temp_slot().store(path.map(std::sync::Arc::new));
}

/// Sottocartella del temp dir riservata al core. Su iOS/Android il temp dir è
/// una cartella dell'app: la pulizia tocca solo questa sottocartella.
const CORE_TEMP_SUBDIR: &str = "droplink-core";

/// Temp dir di base:
/// 1. override esplicito (FFI) — obbligatorio su Android
/// 2. std::env::temp_dir() (desktop e iOS: `$TMPDIR` / `/tmp` / `%TEMP%`)
fn base_temp_dir() -> PathBuf {
    if let Some(p) = temp_slot().load_full() {
        return (*p).clone();
    }
    std::env::temp_dir()
}

/// Ritorna la cartella dei file temporanei del core (zip di compressione, ecc.):
/// `<temp dir di base>/droplink-core`, creata se manca.
pub fn temp_dir() -> PathBuf {
    let dir = base_temp_dir().join(CORE_TEMP_SUBDIR);
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// Percorso per un file di lavoro accanto a `src`, sullo stesso disco: niente
/// scritture sul disco di sistema quando il file sta altrove. Se la cartella
/// non è scrivibile (sandbox, sola lettura) ripiega su `temp_dir()`.
pub fn beside(src: &Path, file_name: &str) -> PathBuf {
    if let Some(dir) = src.parent() {
        let p = dir.join(file_name);
        if std::fs::OpenOptions::new().write(true).create(true).open(&p).is_ok() {
            // Annotato per `purge_temp_dir`: dopo un crash nessuno lo cancellerebbe.
            use std::io::Write;
            if let Ok(mut list) = std::fs::OpenOptions::new().append(true).create(true).open(beside_list()) {
                let _ = writeln!(list, "{}", p.display());
            }
            return p;
        }
    }
    temp_dir().join(file_name)
}

fn beside_list() -> PathBuf {
    base_temp_dir().join("droplink-beside.list")
}

/// Rimuove i file temporanei lasciati da un'esecuzione precedente (uscita o
/// crash con una condivisione attiva). Va chiamata all'avvio, prima che una
/// condivisione sia attiva.
///
/// Ritorna false senza toccare nulla se un'altra istanza del core usa lo stesso
/// temp dir (es. due avvii dell'app su Windows, dove `%TEMP%` è condiviso).
pub fn purge_temp_dir() -> bool {
    // Il lock resta aperto per tutta la vita del processo: il sistema lo
    // rilascia all'uscita, anche dopo un crash.
    static INSTANCE_LOCK: OnceLock<std::fs::File> = OnceLock::new();
    let base = base_temp_dir();
    let Ok(lock) = std::fs::File::create(base.join("droplink-core.lock")) else {
        return false;
    };
    if lock.try_lock().is_err() {
        return false;
    }
    let _ = INSTANCE_LOCK.set(lock);

    let _ = std::fs::remove_dir_all(base.join(CORE_TEMP_SUBDIR));
    for p in std::fs::read_to_string(beside_list()).unwrap_or_default().lines().map(Path::new) {
        if p.to_string_lossy().ends_with(".droplink.part") {
            let _ = std::fs::remove_file(p);
        }
    }
    let _ = std::fs::remove_file(beside_list());

    // Le versioni precedenti scrivevano direttamente nel temp dir di base:
    // rimuove solo i file con i nomi generati dal core.
    let Ok(entries) = std::fs::read_dir(&base) else {
        return true;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let legacy = name.starts_with("droplink_zip_part_")
            || (name.starts_with("DropLink_") && name.ends_with(".zip"));
        if legacy && entry.file_type().is_ok_and(|t| t.is_file()) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    true
}
