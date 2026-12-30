//! Archivio zip virtuale: lo zip non esiste mai intero su disco.
//!
//! `build` scrive l'archivio una volta con `zip::ZipWriter::new_stream` su un sink
//! che registra una mappa di segmenti. I byte dei file Stored restano riferimenti
//! ai file originali; intestazioni, dati compressi e central directory vanno nel
//! file `scratch`. La lettura ripercorre la mappa da qualsiasi offset.

use crate::compression::{expand_paths, pick_options, CompressionState, CompressionStatus};
use futures::{StreamExt, TryStreamExt};
use std::cell::RefCell;
use std::fs::File;
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;
use tokio_util::io::{ReaderStream, StreamReader};

/// Dimensione del blocco con cui si legge ogni file sorgente.
const CHUNK_SIZE: usize = 1024 * 1024;

/// Tratto contiguo dell'archivio: `len` byte letti da `path` a partire da `offset`.
#[derive(Debug, Clone)]
struct Segment {
    /// Offset logico del segmento nell'archivio.
    start: u64,
    path: PathBuf,
    offset: u64,
    len: u64,
    /// Dimensione e mtime del file sorgente al build; `None` per `scratch`.
    stamp: Option<(u64, Option<SystemTime>)>,
}

#[derive(Debug)]
pub struct VirtualZip {
    segments: Vec<Segment>,
    size: u64,
    scratch: PathBuf,
    /// Percorsi passati a `build`, nell'ordine ricevuto.
    sources: Vec<PathBuf>,
}

/// Sorgente attiva durante la copia di un file Stored: i byte non vanno in `scratch`.
struct SourceMode {
    path: PathBuf,
    stamp: (u64, Option<SystemTime>),
    offset: u64,
}

/// Stato condiviso tra `build` e il sink passato a `ZipWriter`.
struct Recorder {
    scratch_path: PathBuf,
    scratch: BufWriter<File>,
    scratch_len: u64,
    /// Byte totali ricevuti dal sink: offset logico corrente.
    total: u64,
    segments: Vec<Segment>,
    /// `Some` solo mentre si scrivono i dati di un file Stored.
    source: Option<SourceMode>,
}

impl Recorder {
    fn write_bytes(&mut self, buf: &[u8]) -> io::Result<()> {
        let n = buf.len() as u64;
        if n == 0 {
            return Ok(());
        }
        match self.source.as_mut() {
            Some(src) => {
                push_segment(
                    &mut self.segments,
                    self.total,
                    &src.path,
                    src.offset,
                    n,
                    Some(src.stamp),
                );
                src.offset += n;
            }
            None => {
                self.scratch.write_all(buf)?;
                push_segment(
                    &mut self.segments,
                    self.total,
                    &self.scratch_path,
                    self.scratch_len,
                    n,
                    None,
                );
                self.scratch_len += n;
            }
        }
        self.total += n;
        Ok(())
    }
}

/// Aggiunge un segmento, fondendolo con l'ultimo se contiguo sullo stesso file.
fn push_segment(
    segments: &mut Vec<Segment>,
    start: u64,
    path: &Path,
    offset: u64,
    len: u64,
    stamp: Option<(u64, Option<SystemTime>)>,
) {
    if let Some(last) = segments.last_mut() {
        if last.path.as_path() == path && last.offset + last.len == offset && last.stamp == stamp {
            last.len += len;
            return;
        }
    }
    segments.push(Segment {
        start,
        path: path.to_path_buf(),
        offset,
        len,
        stamp,
    });
}

/// Sink di `ZipWriter`: ogni scrittura finisce nel `Recorder` condiviso.
struct Sink(Rc<RefCell<Recorder>>);

impl Write for Sink {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.borrow_mut().write_bytes(buf)?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// `pick_options` non espone il metodo di compressione. Impostare Stored su
/// opzioni già Stored non le cambia; su opzioni Deflated le cambia sempre.
fn is_stored(options: zip::write::SimpleFileOptions) -> bool {
    options.compression_method(zip::CompressionMethod::Stored) == options
}

/// Controlla che il file sorgente non sia cambiato dal build.
fn check_stamp(
    metadata: &std::fs::Metadata,
    stamp: &(u64, Option<SystemTime>),
) -> io::Result<()> {
    if metadata.len() != stamp.0 || metadata.modified().ok() != stamp.1 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "source changed"));
    }
    Ok(())
}

/// Apre un segmento in modo sincrono, posizionato sull'offset del segmento.
fn open_segment(seg: &Segment) -> io::Result<Box<dyn Read + Send>> {
    if let Some(stamp) = &seg.stamp {
        check_stamp(&std::fs::metadata(&seg.path)?, stamp)?;
    }
    let mut file = File::open(&seg.path)?;
    file.seek(SeekFrom::Start(seg.offset))?;
    Ok(Box::new(file.take(seg.len)))
}

/// Apre un segmento in modo asincrono, posizionato sull'offset del segmento.
async fn open_segment_async(seg: &Segment) -> io::Result<impl tokio::io::AsyncRead + Send + Unpin> {
    use tokio::io::{AsyncReadExt, AsyncSeekExt};
    if let Some(stamp) = &seg.stamp {
        check_stamp(&tokio::fs::metadata(&seg.path).await?, stamp)?;
    }
    let mut file = tokio::fs::File::open(&seg.path).await?;
    file.seek(SeekFrom::Start(seg.offset)).await?;
    Ok(file.take(seg.len))
}

/// Lettore sincrono che apre i segmenti uno alla volta, solo quando servono.
struct SegmentReader {
    segments: std::vec::IntoIter<Segment>,
    current: Option<Box<dyn Read + Send>>,
}

impl Read for SegmentReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            if let Some(reader) = self.current.as_mut() {
                let n = reader.read(buf)?;
                if n > 0 {
                    return Ok(n);
                }
            }
            self.current = None;
            match self.segments.next() {
                Some(seg) => self.current = Some(open_segment(&seg)?),
                None => return Ok(0),
            }
        }
    }
}

impl VirtualZip {
    /// Legge ogni file una volta. Chiama `progress` come `Compressor::compress`.
    /// Errore con messaggio contenente "cancellata" se `cancelled` diventa true.
    pub fn build<F>(
        paths: &[PathBuf],
        scratch: &Path,
        cancelled: &AtomicBool,
        progress: F,
    ) -> anyhow::Result<Self>
    where
        F: FnMut(CompressionStatus),
    {
        let mut progress = progress;
        let result = build_inner(paths, scratch, cancelled, &mut progress);
        if result.is_err() {
            let _ = std::fs::remove_file(scratch);
        }
        result
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    pub fn scratch_path(&self) -> &Path {
        &self.scratch
    }

    pub fn sources(&self) -> &[PathBuf] {
        &self.sources
    }

    /// Segmenti da `offset` in poi, il primo già accorciato all'offset richiesto.
    /// Richiede `offset < size`.
    fn tail(&self, offset: u64) -> Vec<Segment> {
        let idx = self.segments.partition_point(|s| s.start + s.len <= offset);
        let mut tail = self.segments[idx..].to_vec();
        if let Some(first) = tail.first_mut() {
            let skip = offset - first.start;
            first.offset += skip;
            first.len -= skip;
        }
        tail
    }

    /// Lettore sincrono dall'offset logico `offset` fino alla fine.
    pub fn reader_at(&self, offset: u64) -> std::io::Result<Box<dyn std::io::Read + Send>> {
        if offset > self.size {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "offset oltre la fine dell'archivio",
            ));
        }
        if offset == self.size {
            return Ok(Box::new(io::empty()));
        }
        Ok(Box::new(SegmentReader {
            segments: self.tail(offset).into_iter(),
            current: None,
        }))
    }

    /// Lettore asincrono dall'offset logico `offset` fino alla fine.
    pub fn async_reader_at(
        &self,
        offset: u64,
    ) -> std::io::Result<Box<dyn tokio::io::AsyncRead + Send + Unpin>> {
        if offset > self.size {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "offset oltre la fine dell'archivio",
            ));
        }
        if offset == self.size {
            return Ok(Box::new(tokio::io::empty()));
        }
        let chunks = futures::stream::iter(self.tail(offset))
            .then(|seg| async move { open_segment_async(&seg).await.map(ReaderStream::new) })
            .try_flatten();
        Ok(Box::new(StreamReader::new(Box::pin(chunks))))
    }
}

fn build_inner<F>(
    paths: &[PathBuf],
    scratch: &Path,
    cancelled: &AtomicBool,
    progress: &mut F,
) -> anyhow::Result<VirtualZip>
where
    F: FnMut(CompressionStatus),
{
    if cancelled.load(Ordering::SeqCst) {
        anyhow::bail!("compressione cancellata");
    }

    let entries = expand_paths(paths)?;
    let plans: Vec<zip::write::SimpleFileOptions> = entries.iter().map(pick_options).collect();
    let total_files = entries.len();
    let total_bytes: u64 = entries.iter().map(|e| e.size).sum();
    let needed: u64 = entries
        .iter()
        .zip(&plans)
        .filter(|(_, options)| !is_stored(**options))
        .map(|(e, _)| e.size)
        .sum();

    let parent = scratch
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    crate::disk::check_space(parent, needed).map_err(|msg| anyhow::anyhow!(msg))?;

    let scratch_file = File::create(scratch)?;
    let recorder = Rc::new(RefCell::new(Recorder {
        scratch_path: scratch.to_path_buf(),
        scratch: BufWriter::with_capacity(CHUNK_SIZE, scratch_file),
        scratch_len: 0,
        total: 0,
        segments: Vec::new(),
        source: None,
    }));
    let mut writer = zip::ZipWriter::new_stream(Sink(Rc::clone(&recorder)));

    let mut done_bytes: u64 = 0;
    let mut buf = vec![0u8; CHUNK_SIZE];
    for (i, (entry, options)) in entries.iter().zip(plans).enumerate() {
        if cancelled.load(Ordering::SeqCst) {
            anyhow::bail!("compressione cancellata");
        }

        let stored = is_stored(options);
        let options = options.large_file(entry.size >= u32::MAX as u64);
        writer.start_file(entry.zip_name.as_str(), options)?;

        if stored {
            // Stamp prima di aprire il file: una modifica durante la lettura viene rilevata.
            let md = std::fs::metadata(&entry.disk_path)?;
            let stamp = (md.len(), md.modified().ok());
            recorder.borrow_mut().source = Some(SourceMode {
                path: entry.disk_path.clone(),
                stamp,
                offset: 0,
            });
        }

        let mut file = File::open(&entry.disk_path)?;
        loop {
            if cancelled.load(Ordering::SeqCst) {
                anyhow::bail!("compressione cancellata");
            }
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            writer.write_all(&buf[..n])?;
            done_bytes += n as u64;
        }

        // Il data descriptor di un file Stored viene scritto da `start_file` o `finish`,
        // quindi la sorgente va chiusa prima del passo successivo.
        recorder.borrow_mut().source = None;

        progress(CompressionStatus {
            state: CompressionState::Compressing,
            progress: if total_bytes == 0 {
                1.0
            } else {
                (done_bytes as f64 / total_bytes as f64).min(1.0)
            },
            current_file: entry.zip_name.clone(),
            processed: i + 1,
            total: total_files,
            ..Default::default()
        });
    }

    let _sink = writer.finish()?;

    let mut rec = recorder.borrow_mut();
    rec.scratch.flush()?;
    let segments = std::mem::take(&mut rec.segments);
    let size = rec.total;
    drop(rec);

    progress(CompressionStatus {
        state: CompressionState::Completed,
        progress: 1.0,
        current_file: String::new(),
        processed: total_files,
        total: total_files,
        error_message: None,
        file_path: None,
    });

    Ok(VirtualZip {
        segments,
        size,
        scratch: scratch.to_path_buf(),
        sources: paths.to_vec(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::RngCore;
    use std::collections::HashMap;
    use std::fs::OpenOptions;
    use std::io::Cursor;

    /// Directory temporanea univoca, rimossa al drop.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("vzip-test-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&path).unwrap();
            TempDir(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    struct Fixture {
        _dir: TempDir,
        paths: Vec<PathBuf>,
        scratch: PathBuf,
        /// Contenuto atteso per nome di file (senza cartelle).
        expected: HashMap<String, Vec<u8>>,
    }

    fn random_bytes(n: usize) -> Vec<u8> {
        let mut v = vec![0u8; n];
        rand::rng().fill_bytes(&mut v);
        v
    }

    fn fixture() -> Fixture {
        let dir = TempDir::new();
        let root = dir.0.clone();
        let pkg = root.join("pkg");
        std::fs::create_dir_all(pkg.join("sub")).unwrap();

        let jpg = random_bytes(3 * 1024 * 1024);
        let txt = b"lorem ipsum dolor sit amet ".repeat(80_000);
        let bin = random_bytes(1536 * 1024);
        let small = b"piccolo\n".to_vec();

        std::fs::write(pkg.join("photo.jpg"), &jpg).unwrap();
        std::fs::write(pkg.join("notes.txt"), &txt).unwrap();
        std::fs::write(pkg.join("sub").join("file.bin"), &bin).unwrap();
        std::fs::write(root.join("small.txt"), &small).unwrap();

        let mut expected = HashMap::new();
        expected.insert("photo.jpg".to_string(), jpg);
        expected.insert("notes.txt".to_string(), txt);
        expected.insert("file.bin".to_string(), bin);
        expected.insert("small.txt".to_string(), small);

        Fixture {
            paths: vec![pkg, root.join("small.txt")],
            scratch: root.join("archive.zip.part"),
            expected,
            _dir: dir,
        }
    }

    fn build_fixture(fx: &Fixture) -> VirtualZip {
        VirtualZip::build(&fx.paths, &fx.scratch, &AtomicBool::new(false), |_| {}).unwrap()
    }

    fn read_all(vz: &VirtualZip) -> Vec<u8> {
        let mut all = Vec::new();
        vz.reader_at(0).unwrap().read_to_end(&mut all).unwrap();
        all
    }

    #[test]
    fn archive_matches_sources() {
        let fx = fixture();
        let vz = build_fixture(&fx);
        let all = read_all(&vz);
        assert_eq!(all.len() as u64, vz.size());

        let mut archive = zip::ZipArchive::new(Cursor::new(all.as_slice())).unwrap();
        let mut methods = HashMap::new();
        for i in 0..archive.len() {
            let mut f = archive.by_index(i).unwrap();
            if f.is_dir() {
                continue;
            }
            let full_name = f.name().unwrap().into_owned();
            let name = Path::new(&full_name)
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned();
            let mut content = Vec::new();
            f.read_to_end(&mut content).unwrap();
            assert_eq!(content, fx.expected[&name], "entry {name}");
            methods.insert(name, f.compression());
        }

        assert_eq!(methods.len(), 4);
        assert_eq!(methods["notes.txt"], zip::CompressionMethod::Deflated);
        assert_eq!(methods["photo.jpg"], zip::CompressionMethod::Stored);
    }

    #[test]
    fn reader_at_matches_suffix() {
        let fx = fixture();
        let vz = build_fixture(&fx);
        let full = read_all(&vz);
        let size = vz.size();

        for k in [0, 1, size / 2, size - 1, size] {
            let mut got = Vec::new();
            vz.reader_at(k).unwrap().read_to_end(&mut got).unwrap();
            assert_eq!(got.as_slice(), &full[k as usize..], "offset {k}");
        }
        assert!(vz.reader_at(size + 1).is_err());
    }

    #[tokio::test]
    async fn async_reader_at_matches_suffix() {
        use tokio::io::AsyncReadExt;

        let fx = fixture();
        let vz = build_fixture(&fx);
        let full = read_all(&vz);
        let size = vz.size();

        for k in [0, 1, size / 2, size - 1, size] {
            let mut got = Vec::new();
            let mut reader = vz.async_reader_at(k).unwrap();
            reader.read_to_end(&mut got).await.unwrap();
            assert_eq!(got.as_slice(), &full[k as usize..], "offset {k}");
        }
    }

    #[test]
    fn scratch_is_much_smaller_than_archive() {
        let fx = fixture();
        let vz = build_fixture(&fx);
        // Il .bin casuale (estensione ignota, sotto soglia di probe) viene deflate-ato
        // in scratch, quindi il limite è metà archivio e non 1/10.
        let scratch_len = std::fs::metadata(vz.scratch_path()).unwrap().len();
        assert!(scratch_len < vz.size() / 2, "scratch {scratch_len} size {}", vz.size());
    }

    #[test]
    fn source_change_after_build_is_detected() {
        let fx = fixture();
        let vz = build_fixture(&fx);

        let mut f = OpenOptions::new()
            .append(true)
            .open(fx.paths[0].join("photo.jpg"))
            .unwrap();
        f.write_all(b"x").unwrap();
        drop(f);

        let mut out = Vec::new();
        assert!(vz.reader_at(0).unwrap().read_to_end(&mut out).is_err());
    }

    #[test]
    fn cancelled_build_fails_and_removes_scratch() {
        let fx = fixture();
        let cancelled = AtomicBool::new(true);
        let err = VirtualZip::build(&fx.paths, &fx.scratch, &cancelled, |_| {}).unwrap_err();
        assert!(err.to_string().contains("cancellata"));
        assert!(!fx.scratch.exists());
    }
}
