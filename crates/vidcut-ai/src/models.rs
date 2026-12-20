use std::ffi::{CString, c_int, c_void};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use sha2::{Digest, Sha256};

use vidcut_media::cancel::CANCELLED;
use vidcut_media::error::{Error, Result};
use vidcut_media::ffmpeg::ffi;
use vidcut_project::export::notes::{Progress, Stage};

pub use vidcut_project::catalog::{File, Need, listed, size};

pub trait DownloadWriter {
    fn target(&self) -> &Path;
    fn part(&self) -> &Path;
    fn already_present(&self) -> bool;
    fn open_writer(&self, append: bool) -> std::io::Result<std::fs::File>;
    fn discard_part(&self);
    fn finish(self: Box<Self>) -> std::io::Result<PathBuf>;
}

pub trait UploadGuard {
    fn path(&self) -> &Path;
}

pub trait ModelStore: Send + Sync {
    fn dir(&self) -> PathBuf;
    fn file_path(&self, dir: &Path, name: &str) -> PathBuf;
    fn has_file(&self, dir: &Path, name: &str, bytes: u64) -> bool;
    fn runtime_home(&self, dir: &Path, version: &str) -> PathBuf;
    fn runtime_library(&self, dir: &Path, version: &str, library: &str) -> PathBuf;
    fn has_runtime(&self, dir: &Path, version: &str, library: &str) -> bool;
    fn begin_download(&self, dir: &Path, name: &str) -> std::io::Result<Box<dyn DownloadWriter>>;
    fn unpack_runtime(
        &self,
        dir: &Path,
        archive: &Path,
        version: &str,
        library: &str,
    ) -> std::io::Result<()>;
    fn upload_dir(&self) -> std::io::Result<PathBuf>;
    fn upload_file(&self, dir: &Path, name: &str) -> Box<dyn UploadGuard>;
}

static MODEL_STORE: OnceLock<&'static dyn ModelStore> = OnceLock::new();

pub fn set_store(store: &'static dyn ModelStore) {
    let _ = MODEL_STORE.set(store);
}

pub(crate) fn store() -> Result<&'static dyn ModelStore> {
    MODEL_STORE
        .get()
        .copied()
        .ok_or_else(|| Error::Invalid("model store is not configured".into()))
}

pub fn file_path(dir: &Path, name: &str) -> Result<PathBuf> {
    Ok(store()?.file_path(dir, name))
}

pub fn needs(dir: &Path, f: &File) -> Vec<Need> {
    vidcut_project::catalog::needs(f, present(dir, f))
}

pub fn network() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        vidcut_media::init();
        // SAFETY: FFmpeg's network setup, called once before any network protocol is used.
        unsafe { ffi::avformat_network_init() };
    });
}

pub fn present(dir: &Path, f: &File) -> bool {
    store()
        .expect("model store is not configured")
        .has_file(dir, f.name, f.bytes)
}

pub(crate) fn ready(dir: &Path, f: &File, download: bool) -> Result<()> {
    if present(dir, f) {
        return Ok(());
    }
    if !download {
        return Err(Error::Missing(format!(
            "{} ({}) isn't on this computer yet: pass download (--download) to download it into \
             {}, checked against its SHA-256",
            f.title,
            size(f.bytes),
            dir.display()
        )));
    }
    network();
    fetch(&Fetch::of(f), dir)?;
    Ok(())
}

fn sha256_of(path: &Path) -> Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

pub(crate) fn verify(dir: &Path, files: &[File]) -> Result<()> {
    for f in files {
        let path = file_path(dir, f.name)?;
        let have = sha256_of(&path)?;
        if have != f.sha256 {
            return Err(Error::Invalid(format!(
                "{}: its SHA-256 is {have}, the catalog has {}",
                path.display(),
                f.sha256
            )));
        }
    }
    Ok(())
}

pub struct Inspected {
    pub found: vidcut_project::catalog::Found,
    pub loaded: Option<&'static str>,
}

pub fn inspect(
    model: &'static vidcut_project::catalog::Model,
    dir: &Path,
    download: bool,
    gpu: bool,
) -> Result<Inspected> {
    let found = vidcut_project::catalog::Found::default();
    if let Some((subject, finder)) = crate::subjects::of(model.id) {
        crate::subjects::inspect(dir, (subject, finder), download, gpu)?;
        let loaded = match crate::subjects::uses_gpu(subject, finder, gpu) {
            true => "vidcut",
            false => "tract",
        };
        return Ok(Inspected {
            found,
            loaded: Some(loaded),
        });
    }
    if model.id == vidcut_project::catalog::UNISAL.id {
        crate::salience::inspect(dir, download, gpu)?;
        let loaded = match gpu {
            true => "vidcut, on the GPU",
            false => "vidcut, on the CPU",
        };
        return Ok(Inspected {
            found,
            loaded: Some(loaded),
        });
    }
    if model.id == vidcut_project::catalog::VITTRACK.id {
        crate::vittrack::inspect(dir, download)?;
        return Ok(Inspected {
            found,
            loaded: Some("tract"),
        });
    }
    match model.id {
        "parakeet-ultra" | "qwen3-asr" | "whisper-large-v3" | "silero-vad" | "sortformer"
        | "moss" => {
            let file = model
                .files
                .first()
                .ok_or_else(|| Error::Invalid(format!("{} has no file", model.title)))?;
            Ok(Inspected {
                found: crate::transcribe::inspect(dir, file, download)?,
                loaded: Some("transcribe.cpp"),
            })
        }
        "dpdfnet" => {
            crate::isolate::inspect(dir, download)?;
            Ok(Inspected {
                found,
                loaded: Some("tract"),
            })
        }
        "wespeaker" => {
            crate::voices::inspect(dir, download)?;
            Ok(Inspected {
                found,
                loaded: Some("tract"),
            })
        }
        "nanovsr" => {
            crate::upscale::nanovsr::inspect(dir, download)?;
            Ok(Inspected {
                found,
                loaded: Some("vidcut"),
            })
        }
        "flashvsr" => {
            crate::upscale::flashvsr::inspect(dir, download)?;
            Ok(Inspected {
                found,
                loaded: Some("vidcut, on the GPU"),
            })
        }
        id if crate::interpolate::of(id).is_some() => {
            crate::interpolate::inspect(
                dir,
                crate::interpolate::of(id).expect("listed"),
                download,
            )?;
            Ok(Inspected {
                found,
                loaded: Some("vidcut, on the GPU"),
            })
        }
        _ => Err(Error::Invalid(format!(
            "vidcut has no check for {}",
            model.title
        ))),
    }
}

unsafe extern "C" fn interrupted(opaque: *mut c_void) -> c_int {
    // SAFETY: opaque is the AtomicBool that download() keeps alive while the connection is open.
    let flag = unsafe { &*(opaque as *const AtomicBool) };
    c_int::from(flag.load(Ordering::Relaxed))
}

struct Connection(*mut ffi::AVIOContext);

impl Drop for Connection {
    fn drop(&mut self) {
        // SAFETY: a context avio_open2 made, closed once.
        unsafe { ffi::avio_closep(&mut self.0) };
    }
}

fn ffmpeg_error(context: String, code: c_int) -> Error {
    Error::Ffmpeg {
        context,
        source: vidcut_media::ffmpeg::Error::from(code),
    }
}

fn open(url: &str, stop: &Arc<AtomicBool>) -> Result<Connection> {
    let c_url = CString::new(url).map_err(|e| Error::Invalid(e.to_string()))?;
    let callback = ffi::AVIOInterruptCB {
        callback: Some(interrupted),
        opaque: Arc::as_ptr(stop) as *mut c_void,
    };
    let mut options: *mut ffi::AVDictionary = std::ptr::null_mut();
    let mut ctx: *mut ffi::AVIOContext = std::ptr::null_mut();
    // SAFETY: FFmpeg's documented calls; every pointer outlives them, and the dictionary is freed here.
    let opened = unsafe {
        ffi::av_dict_set(
            &mut options,
            c"rw_timeout".as_ptr(),
            c"30000000".as_ptr(),
            0,
        );
        let r = ffi::avio_open2(
            &mut ctx,
            c_url.as_ptr(),
            ffi::AVIO_FLAG_READ,
            &callback,
            &mut options,
        );
        ffi::av_dict_free(&mut options);
        r
    };
    if opened == ffi::AVERROR_PROTOCOL_NOT_FOUND {
        return Err(Error::Missing(format!(
            "this FFmpeg can't download over HTTPS: download {url} yourself"
        )));
    }
    if opened < 0 {
        return Err(ffmpeg_error(format!("downloading {url}"), opened));
    }
    Ok(Connection(ctx))
}

pub struct Fetch {
    pub(crate) url: String,
    pub(crate) name: String,
    pub(crate) title: String,
    pub(crate) bytes: u64,
    pub(crate) sha256: &'static str,
}

impl Fetch {
    pub fn of(f: &File) -> Self {
        Self {
            url: f.url.to_string(),
            name: f.name.to_string(),
            title: f.title.to_string(),
            bytes: f.bytes,
            sha256: f.sha256,
        }
    }
}

pub fn fetch(f: &Fetch, dir: &Path) -> Result<PathBuf> {
    let dl = store()?.begin_download(dir, &f.name)?;
    if dl.already_present() {
        return Ok(dl.target().to_path_buf());
    }
    vidcut_media::progress::note(vidcut_project::export::notes::Note::Downloading {
        name: format!("{} ({})", f.title, size(f.bytes)),
    });
    let stop = vidcut_media::cancel::current().unwrap_or_default();
    let started = Instant::now();
    let url = f.url.clone();
    let mut hash = Sha256::new();
    let mut have = 0u64;
    if let Ok(mut old) = std::fs::File::open(dl.part())
        && old.metadata().is_ok_and(|m| m.len() < f.bytes)
    {
        let mut buf = vec![0u8; 1 << 20];
        loop {
            let n = old.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hash.update(&buf[..n]);
            have += n as u64;
        }
    }
    let connection = open(&url, &stop)?;
    if have > 0 {
        // SAFETY: an open context; FFmpeg's HTTP protocol asks the server for the rest.
        let at = unsafe { ffi::avio_seek(connection.0, have as i64, libc::SEEK_SET) };
        if at != have as i64 {
            (hash, have) = (Sha256::new(), 0);
            drop(connection);
            return download_from(f, dl, open(&url, &stop)?, hash, have, started);
        }
    }
    download_from(f, dl, connection, hash, have, started)
}

fn download_from(
    f: &Fetch,
    dl: Box<dyn DownloadWriter>,
    connection: Connection,
    mut hash: Sha256,
    mut have: u64,
    started: Instant,
) -> Result<PathBuf> {
    let mut out = dl.open_writer(have > 0)?;
    let mut buf = vec![0u8; 1 << 20];
    loop {
        if vidcut_media::cancel::cancelled() {
            return Err(Error::Invalid(CANCELLED.into()));
        }
        // SAFETY: an open context and a buffer of the length given.
        let n = unsafe { ffi::avio_read(connection.0, buf.as_mut_ptr(), buf.len() as c_int) };
        if n == ffi::AVERROR_EOF {
            break;
        }
        if n < 0 {
            if vidcut_media::cancel::cancelled() {
                return Err(Error::Invalid(CANCELLED.into()));
            }
            return Err(ffmpeg_error(format!("downloading {}", f.url), n));
        }
        let n = n as usize;
        out.write_all(&buf[..n])?;
        hash.update(&buf[..n]);
        have += n as u64;
        if have > f.bytes {
            break;
        }
        vidcut_media::progress::report(
            dl.target(),
            Progress::stage(
                Stage::Downloading,
                have as i64,
                f.bytes as i64,
                started.elapsed(),
            ),
        );
    }
    out.flush()?;
    drop(out);
    let digest: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if have != f.bytes || digest != f.sha256 {
        dl.discard_part();
        return Err(Error::Invalid(format!(
            "{}: downloaded {have} bytes with SHA-256 {digest}, expected {} bytes with {}",
            f.url, f.bytes, f.sha256
        )));
    }
    Ok(dl.finish()?)
}
