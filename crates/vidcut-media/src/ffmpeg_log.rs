use std::cell::{Cell, RefCell};
use std::ffi::{CStr, c_char, c_int, c_void};

use ffmpeg_next::ffi;
use vidcut_log::{Level, Lines};

#[cfg(all(target_arch = "x86_64", not(windows)))]
type Args = *mut ffi::__va_list_tag;
#[cfg(not(all(target_arch = "x86_64", not(windows))))]
type Args = ffi::va_list;

const TARGET: &str = "ffmpeg";
const LINE_BYTES: usize = 1024;

thread_local! {
    static PREFIX: Cell<c_int> = const { Cell::new(1) };
    static LINE: RefCell<Lines> = const { RefCell::new(Lines::new()) };
}

pub(crate) fn start() {
    let most = [
        Level::TRACE,
        Level::DEBUG,
        Level::INFO,
        Level::WARN,
        Level::ERROR,
    ]
    .into_iter()
    .find(|l| vidcut_log::wanted!(*l, target: TARGET));
    let level = match most {
        Some(Level::TRACE) => ffi::AV_LOG_TRACE,
        Some(Level::DEBUG) => ffi::AV_LOG_DEBUG,
        Some(Level::INFO) => ffi::AV_LOG_INFO,
        Some(Level::WARN) => ffi::AV_LOG_WARNING,
        Some(_) => ffi::AV_LOG_ERROR,
        None => ffi::AV_LOG_QUIET,
    };
    // SAFETY: sets FFmpeg's level and callback, which FFmpeg reads on each message.
    unsafe {
        ffi::av_log_set_level(level);
        ffi::av_log_set_callback(Some(said));
    }
}

fn level_of(level: c_int) -> Option<Level> {
    Some(match level {
        ..0 => return None,
        0..=16 => Level::ERROR,
        17..=24 => Level::WARN,
        25..=32 => Level::INFO,
        33..=48 => Level::DEBUG,
        _ => Level::TRACE,
    })
}

unsafe extern "C" fn said(from: *mut c_void, level: c_int, format: *const c_char, args: Args) {
    let level = if level >= 0 { level & 0xff } else { level };
    let Some(at) = level_of(level) else {
        return;
    };
    if !vidcut_log::wanted!(at, target: TARGET) {
        return;
    }
    let mut text = [0 as c_char; LINE_BYTES];
    let Ok(mut prefix) = PREFIX.try_with(Cell::get) else {
        return;
    };
    // SAFETY: FFmpeg gives the format and arguments of this call; the text has the size given.
    let wanted = unsafe {
        ffi::av_log_format_line2(
            from,
            level,
            format,
            args,
            text.as_mut_ptr(),
            LINE_BYTES as c_int,
            &mut prefix,
        )
    };
    let _ = PREFIX.try_with(|p| p.set(prefix));
    // SAFETY: av_log_format_line2 ends the text with a NUL inside its size.
    let piece = unsafe { CStr::from_ptr(text.as_ptr()) }.to_string_lossy();
    let cut = wanted >= LINE_BYTES as c_int;
    let done = LINE.try_with(|l| {
        let mut l = l.try_borrow_mut().ok()?;
        match l.add(at, &piece) {
            None if cut => l.add(at, "\n"),
            done => done,
        }
    });
    if let Ok(Some((level, line))) = done {
        vidcut_log::at!(level, target: TARGET, "{line}");
    }
}
