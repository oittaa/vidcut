use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use crate::gpus::Gpu;

pub(crate) const GB: usize = 1 << 30;

pub(crate) trait Keeper: Sync {
    fn taken(&self) -> (usize, bool);
    fn shrink(&self);
}

static KEEPER: OnceLock<fn() -> &'static dyn Keeper> = OnceLock::new();

static BOOK: Mutex<Book> = Mutex::new(Book {
    loans: Vec::new(),
    next: 0,
    memory: 0,
});

struct Book {
    loans: Vec<Loan>,
    next: u64,
    memory: usize,
}

struct Loan {
    id: u64,
    need: usize,
    cap: usize,
}

fn book() -> MutexGuard<'static, Book> {
    BOOK.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn kept_by(keeper: fn() -> &'static dyn Keeper) {
    let _ = KEEPER.set(keeper);
}

fn shrink() {
    if let Some(keeper) = KEEPER.get() {
        keeper().shrink();
    }
}

pub(crate) struct Lent(u64);

impl Drop for Lent {
    fn drop(&mut self) {
        book().loans.retain(|l| l.id != self.0);
        shrink();
    }
}

pub(crate) struct LentMemory(usize);

impl Drop for LentMemory {
    fn drop(&mut self) {
        book().memory -= self.0;
        shrink();
    }
}

pub fn video_cap() -> Option<usize> {
    book().loans.iter().map(|l| l.cap).min()
}

pub(crate) fn memory_lent() -> usize {
    book().memory
}

pub fn system_memory() -> Option<usize> {
    #[cfg(unix)]
    {
        // SAFETY: sysconf reads system constants.
        let (pages, size) = unsafe {
            (
                libc::sysconf(libc::_SC_PHYS_PAGES),
                libc::sysconf(libc::_SC_PAGESIZE),
            )
        };
        (pages > 0 && size > 0).then(|| (pages as usize).saturating_mul(size as usize))
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        // SAFETY: fills the struct it is given, its length set first.
        let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
        status.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
        (unsafe { GlobalMemoryStatusEx(&mut status) } != 0)
            .then(|| usize::try_from(status.ullTotalPhys).unwrap_or(usize::MAX))
    }
    #[cfg(not(any(unix, windows)))]
    {
        None
    }
}

fn cache_on(gpu: &Gpu) -> bool {
    crate::gpus::in_use().is_some_and(|g| g.id == gpu.id)
}

pub(crate) fn room_on(gpu: &Gpu) -> Option<u64> {
    let (kept, viewer) = KEEPER.get().map_or((0, false), |k| k().taken());
    let room = match crate::gpus::spare(gpu) {
        Some(spare) => {
            let kept = if cache_on(gpu) { kept } else { 0 };
            (spare as usize + kept).saturating_sub(if viewer { GB } else { 0 })
        }
        None => {
            let lent: usize = book().loans.iter().map(|l| l.need).sum();
            ((gpu.memory_mb? as usize) << 20).saturating_sub(GB + lent)
        }
    };
    Some(room as u64)
}

pub(crate) fn lend_on(gpu: &Gpu, need: u64, room: u64) -> Option<Lent> {
    if !cache_on(gpu) {
        return None;
    }
    let left = room.saturating_sub(need);
    vidcut_project::debug!(
        "ai",
        "{} MB of the GPU lent for AI work, {} MB left for the kept pictures",
        need >> 20,
        left >> 20
    );
    let id = {
        let mut book = book();
        book.next += 1;
        let (id, need, cap) = (book.next, need as usize, left as usize);
        book.loans.push(Loan { id, need, cap });
        id
    };
    shrink();
    Some(Lent(id))
}

pub(crate) fn lend_memory(bytes: u64) -> LentMemory {
    vidcut_project::debug!("ai", "{} MB of main memory lent for AI work", bytes >> 20);
    book().memory += bytes as usize;
    shrink();
    LentMemory(bytes as usize)
}
