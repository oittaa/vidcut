use std::fs::{self, File, OpenOptions};
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

mod commands;

pub use commands::{Command, Kept, Piece, commands_after, format_pieces, keep};
pub use tracing::{Level, debug, enabled, error, info, trace, warn};
use tracing_subscriber::Layer;
use tracing_subscriber::filter::{FilterExt, Targets, filter_fn};
use tracing_subscriber::fmt::{self, MakeWriter};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

pub(crate) const LOG_BYTES: u64 = 64 << 20;
pub(crate) const LOG_FILES: usize = 100;
pub(crate) const LINE_MOST: usize = 4096;
const PART_BYTES: u64 = LOG_BYTES / 8;
pub(crate) const SETTING: &str = "VIDCUT_LOG";

pub fn init(folder: PathBuf) {
    let set = std::env::var(SETTING).ok().filter(|s| !s.trim().is_empty());
    let asked = set.as_deref().map(str::parse::<Targets>);
    let chosen = match &asked {
        Some(Ok(targets)) if targets.default_level().is_some() => targets.clone(),
        Some(Ok(targets)) => targets.clone().with_default(Level::INFO),
        _ => Targets::new().with_default(Level::INFO),
    };
    let ours = filter_fn(|m| *m.level() <= Level::WARN && m.target().starts_with("vidcut"));
    let shown = chosen.clone().and(ours);
    let _ = FILES.set(Mutex::new(Files::new(folder)));
    let to_file = fmt::layer().with_writer(ToFiles).with_filter(chosen);
    let terminal = std::io::stderr()
        .is_terminal()
        .then(|| fmt::layer().with_writer(io::stderr).with_filter(shown));
    if tracing_subscriber::registry()
        .with(to_file)
        .with(terminal)
        .try_init()
        .is_err()
    {
        return;
    }
    if let Some(Err(e)) = asked {
        warn!("{SETTING}={}: {e}", set.unwrap_or_default());
    }
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let trace = std::backtrace::Backtrace::force_capture();
        error!(target: "panic", "{info}\n{trace}");
        before(info);
    }));
}

pub fn new_file() {
    if let Some(files) = FILES.get() {
        let mut files = lock(files);
        (files.open, files.failed) = (None, false);
    }
}

#[derive(Default)]
pub struct Lines {
    level: Option<Level>,
    last: Option<Level>,
    text: String,
}

impl Lines {
    pub const fn new() -> Self {
        Self {
            level: None,
            last: None,
            text: String::new(),
        }
    }

    pub fn level(&self) -> Option<Level> {
        self.level.or(self.last)
    }

    pub fn add(&mut self, level: Level, piece: &str) -> Option<(Level, String)> {
        let first = *self.level.get_or_insert(level);
        self.text.push_str(piece);
        if !self.text.ends_with('\n') && self.text.len() < LINE_MOST {
            return None;
        }
        (self.level, self.last) = (None, Some(first));
        let line = self.text.trim_end().to_owned();
        self.text.clear();
        Some((first, line))
    }
}

#[macro_export]
macro_rules! at {
    ($level:expr, target: $target:expr, $($arg:tt)+) => {
        match $level {
            $crate::Level::ERROR => $crate::error!(target: $target, $($arg)+),
            $crate::Level::WARN => $crate::warn!(target: $target, $($arg)+),
            $crate::Level::INFO => $crate::info!(target: $target, $($arg)+),
            $crate::Level::DEBUG => $crate::debug!(target: $target, $($arg)+),
            _ => $crate::trace!(target: $target, $($arg)+),
        }
    };
}

#[macro_export]
macro_rules! wanted {
    ($level:expr, target: $target:expr) => {
        match $level {
            $crate::Level::ERROR => $crate::enabled!(target: $target, $crate::Level::ERROR),
            $crate::Level::WARN => $crate::enabled!(target: $target, $crate::Level::WARN),
            $crate::Level::INFO => $crate::enabled!(target: $target, $crate::Level::INFO),
            $crate::Level::DEBUG => $crate::enabled!(target: $target, $crate::Level::DEBUG),
            _ => $crate::enabled!(target: $target, $crate::Level::TRACE),
        }
    };
}

static FILES: OnceLock<Mutex<Files>> = OnceLock::new();

#[cfg(windows)]
const SHARE_ALL: u32 = 1 | 2 | 4;

fn lock(files: &Mutex<Files>) -> std::sync::MutexGuard<'_, Files> {
    files.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Files {
    folder: PathBuf,
    stem: String,
    part: u32,
    open: Option<File>,
    failed: bool,
    written: u64,
}

impl Files {
    fn new(folder: PathBuf) -> Self {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        Self {
            folder,
            stem: format!("vidcut-{}-{}", stamp(secs), std::process::id()),
            part: 0,
            open: None,
            failed: false,
            written: 0,
        }
    }

    fn write(&mut self, line: &[u8]) {
        if self.written >= PART_BYTES {
            self.open = None;
        }
        if self.failed {
            return;
        }
        if self.open.is_none() && self.start().is_err() {
            self.failed = true;
            return;
        }
        if let Some(file) = &mut self.open
            && file.write_all(line).is_ok()
        {
            self.written += line.len() as u64;
        }
    }

    fn start(&mut self) -> io::Result<()> {
        fs::create_dir_all(&self.folder)?;
        self.part += 1;
        let name = match self.part {
            1 => format!("{}.log", self.stem),
            n => format!("{}-{n}.log", self.stem),
        };
        let mut open = OpenOptions::new();
        open.write(true).create(true).truncate(true);
        #[cfg(windows)]
        std::os::windows::fs::OpenOptionsExt::share_mode(&mut open, SHARE_ALL);
        let file = open.open(self.folder.join(&name))?;
        self.open = Some(file);
        self.written = 0;
        trim(&self.folder, &name);
        Ok(())
    }
}

fn trim(folder: &Path, keep: &str) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    let mut files: Vec<(SystemTime, u64, PathBuf)> = entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "log"))
        .filter(|e| e.file_name() != keep)
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            Some((meta.modified().ok()?, meta.len(), e.path()))
        })
        .collect();
    files.sort();
    let mut total: u64 = files.iter().map(|f| f.1).sum::<u64>() + PART_BYTES;
    let mut count = files.len() + 1;
    for (_, size, path) in files {
        if total <= LOG_BYTES && count <= LOG_FILES {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            total -= size;
            count -= 1;
        }
    }
}

fn stamp(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rest = secs % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}{month:02}{day:02}-{:02}{:02}{:02}",
        rest / 3_600,
        rest % 3_600 / 60,
        rest % 60
    )
}

struct ToFiles;

impl<'a> MakeWriter<'a> for ToFiles {
    type Writer = Line;

    fn make_writer(&'a self) -> Line {
        Line
    }
}

struct Line;

impl Write for Line {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if let Some(files) = FILES.get() {
            lock(files).write(buf);
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
