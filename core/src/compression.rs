use std::fs::File;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};



/// Livello "fast" usato per file ≥ FAST_DEFLATE_THRESHOLD.
/// Level 3 è il sweet spot: ratio ~= level 6 entro 3-5%, velocità ~2×.
const FAST_DEFLATE_LEVEL: i64 = 3;
const STANDARD_DEFLATE_LEVEL: i64 = 6;
const FAST_DEFLATE_THRESHOLD: u64 = 50 * 1024 * 1024;


const INCOMPRESSIBLE_EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "png", "gif", "webp", "avif", "heic", "heif",
    "mp4", "mov", "mkv", "avi", "webm", "m4v",
    "mp3", "aac", "ogg", "flac", "m4a", "opus", "wma",
    "zip", "gz", "bz2", "xz", "zst", "7z", "rar", "tar.gz", "tgz",
    "dmg", "iso",
    "a", "o", "dylib", "so", "lib", "dll", "exe",
    "app", "framework", "dSYM",
    "ipa", "apk", "aab", "whl", "egg", "gem", "nupkg",
    "jar", "war", "ear",
    "sqlite", "db",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum CompressionState {
    Idle,
    Compressing,
    Completed,
    Cancelled,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompressionStatus {
    pub state: CompressionState,
    pub progress: f64,
    pub current_file: String,
    pub processed: usize,
    pub total: usize,
    pub error_message: Option<String>,
    pub file_path: Option<String>,
}

impl Default for CompressionStatus {
    fn default() -> Self {
        Self {
            state: CompressionState::Idle,
            progress: 0.0,
            current_file: String::new(),
            processed: 0,
            total: 0,
            error_message: None,
            file_path: None,
        }
    }
}

pub(crate) struct ZipEntry {
    pub(crate) disk_path: PathBuf,
    pub(crate) zip_name: String,
    pub(crate) size: u64,
}

fn is_incompressible(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| {
            let lower = ext.to_ascii_lowercase();
            INCOMPRESSIBLE_EXTENSIONS.contains(&lower.as_str())
        })
        .unwrap_or(false)
}

/// Sample-probe su 64KB per decidere se un file è realmente comprimibile.
/// Usato per file con estensione sconosciuta ≥ SAMPLE_PROBE_THRESHOLD: i dati Deflate
/// finiscono nello scratch dell'archivio virtuale, quindi un file incomprimibile
/// compresso occupa disco e cresce. Sotto la soglia lo spreco massimo è di pochi KB.
/// Ritorna true se il sample NON comprime bene (ratio > SAMPLE_RATIO_CUTOFF).
const SAMPLE_PROBE_THRESHOLD: u64 = 1024 * 1024; // applica il probe solo a file >= 1MB
const SAMPLE_SIZE: usize = 64 * 1024;
const SAMPLE_RATIO_CUTOFF: f64 = 0.95; // se il sample comprime a >95% dell'originale → stored

fn sample_is_incompressible(path: &Path) -> bool {
    use std::io::Read;
    let mut file = match File::open(path) {
        Ok(f) => f,
        Err(_) => return false,
    };
    let mut sample = vec![0u8; SAMPLE_SIZE];
    let n = match file.read(&mut sample) {
        Ok(n) if n >= 4096 => n,
        _ => return false, // troppo piccolo per un probe affidabile
    };
    sample.truncate(n);

    // Comprimi con flate2 direttamente (bypass zip writer) con livello fast.
    use flate2::write::DeflateEncoder;
    use flate2::Compression;
    let mut encoder = DeflateEncoder::new(Vec::with_capacity(n), Compression::fast());
    if std::io::Write::write_all(&mut encoder, &sample).is_err() {
        return false;
    }
    let compressed = match encoder.finish() {
        Ok(v) => v,
        Err(_) => return false,
    };
    compressed.len() as f64 / n as f64 > SAMPLE_RATIO_CUTOFF
}

/// Scelta metodo+livello per un entry.
/// - Stored: estensioni già compresse oppure sample-probe sotto ratio.
/// - Deflate level 3: file grandi (≥50MB) → fast ma ratio decente.
/// - Deflate level 6: default.
fn use_stored(entry: &ZipEntry) -> bool {
    is_incompressible(&entry.disk_path)
        || (entry.size >= SAMPLE_PROBE_THRESHOLD && sample_is_incompressible(&entry.disk_path))
}

pub(crate) fn pick_options(entry: &ZipEntry) -> zip::write::SimpleFileOptions {
    if use_stored(entry) {
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored)
    } else if entry.size >= FAST_DEFLATE_THRESHOLD {
        zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .compression_level(Some(FAST_DEFLATE_LEVEL))
    } else {
        zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .compression_level(Some(STANDARD_DEFLATE_LEVEL))
    }
}

/// Una cartella illeggibile è un errore: saltarla darebbe un archivio incompleto senza avviso.
pub(crate) fn expand_paths(file_paths: &[PathBuf]) -> std::io::Result<Vec<ZipEntry>> {
    let mut entries = Vec::with_capacity(256);
    let mut used = std::collections::HashSet::new();
    for path in file_paths {
        let base = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "file".to_string());
        // Omonimi da cartelle diverse: lo zip rifiuta i nomi doppi. Minuscole: Windows non le distingue.
        let (stem, ext) = match base.rfind('.') {
            Some(i) if i > 0 && !path.is_dir() => base.split_at(i),
            _ => (base.as_str(), ""),
        };
        let mut name = base.clone();
        let mut n = 1;
        while !used.insert(name.to_lowercase()) {
            name = format!("{stem} ({n}){ext}");
            n += 1;
        }
        if path.is_dir() {
            collect_dir(path, &name, &mut entries)?;
        } else {
            let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
            entries.push(ZipEntry {
                disk_path: path.clone(),
                zip_name: name,
                size,
            });
        }
    }
    Ok(entries)
}

fn collect_dir(dir: &Path, prefix: &str, entries: &mut Vec<ZipEntry>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        let zip_name = format!("{}/{}", prefix, name);
        if path.is_dir() {
            collect_dir(&path, &zip_name, entries)?;
        } else {
            let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            entries.push(ZipEntry {
                disk_path: path,
                zip_name,
                size,
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serial_test::serial;

    #[cfg(unix)]
    #[test]
    fn cartella_illeggibile_e_errore() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("expand-test-{}", uuid::Uuid::new_v4()));
        let closed = dir.join("chiusa");
        std::fs::create_dir_all(&closed).unwrap();
        std::fs::write(dir.join("a.txt"), "a").unwrap();
        assert_eq!(super::expand_paths(&[dir.clone()]).unwrap().len(), 1);
        std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o000)).unwrap();
        let r = super::expand_paths(&[dir.clone()]);
        std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o755)).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(r.is_err());
    }

    #[test]
    fn omonimi_hanno_nomi_diversi() {
        let dir = std::env::temp_dir().join(format!("expand-test-{}", uuid::Uuid::new_v4()));
        for d in ["a", "b"] {
            std::fs::create_dir_all(dir.join(d).join("Foto")).unwrap();
            std::fs::write(dir.join(d).join("x.txt"), d).unwrap();
            std::fs::write(dir.join(d).join("Foto/y.txt"), d).unwrap();
        }
        let paths = ["a/x.txt", "b/x.txt", "a/Foto", "b/Foto"].map(|p| dir.join(p));
        let names: Vec<_> = super::expand_paths(&paths).unwrap().into_iter().map(|e| e.zip_name).collect();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(names, ["x.txt", "x (1).txt", "Foto/y.txt", "Foto (1)/y.txt"]);
    }

    #[test]
    #[serial]
    fn compression_slot_acquired_and_released() {
        crate::state::release_compression_slot();
        assert!(crate::state::try_acquire_compression_slot());
        assert!(!crate::state::try_acquire_compression_slot());
        crate::state::release_compression_slot();
        assert!(crate::state::try_acquire_compression_slot());
        crate::state::release_compression_slot();
    }

    #[test]
    fn unknown_extension_is_stored_only_when_incompressible() {
        let dir = std::env::temp_dir().join(format!("probe-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let entry = |name: &str, data: &[u8]| {
            let path = dir.join(name);
            std::fs::write(&path, data).unwrap();
            super::ZipEntry { disk_path: path, zip_name: name.into(), size: data.len() as u64 }
        };
        // Dati pseudo-casuali (xorshift): incomprimibili.
        let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
        let random: Vec<u8> = (0..2_000_000)
            .map(|_| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; x as u8 })
            .collect();
        let text = b"riga di testo comprimibile\n".repeat(80_000);
        assert!(super::use_stored(&entry("dati.bin", &random)));
        assert!(!super::use_stored(&entry("testo.bin", &text)));
        std::fs::remove_dir_all(&dir).ok();
    }
}
