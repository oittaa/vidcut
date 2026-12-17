use std::cell::Cell;
use std::sync::Mutex;
use std::thread::{JoinHandle, Scope, ScopedJoinHandle};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Work {
    Job,
    Interactive,
}

thread_local! {
    static WORK: Cell<Work> = const { Cell::new(Work::Interactive) };
}

impl Work {
    pub fn current() -> Self {
        WORK.get()
    }

    pub fn set(self) {
        WORK.set(self);
    }

    pub fn begin(self) {
        self.set();
        if self == Work::Job {
            lowest_priority();
        }
    }
}

pub fn spawn<T: Send + 'static>(
    name: impl Into<String>,
    work: Work,
    f: impl FnOnce() -> T + Send + 'static,
) -> std::io::Result<JoinHandle<T>> {
    let name = name.into();
    debug_assert!(
        name.starts_with("vidcut-"),
        "thread name must start with vidcut-: {name}"
    );
    std::thread::Builder::new().name(name).spawn(move || {
        work.begin();
        f()
    })
}

pub fn scoped<'scope, T: Send + 'scope>(
    scope: &'scope Scope<'scope, '_>,
    name: impl Into<String>,
    work: Work,
    f: impl FnOnce() -> T + Send + 'scope,
) -> std::io::Result<ScopedJoinHandle<'scope, T>> {
    let name = name.into();
    debug_assert!(
        name.starts_with("vidcut-"),
        "thread name must start with vidcut-: {name}"
    );
    std::thread::Builder::new()
        .name(name)
        .spawn_scoped(scope, move || {
            work.begin();
            f()
        })
}

pub fn lowest_priority() {
    #[cfg(target_os = "linux")]
    // SAFETY: plain system calls on this thread's own id.
    unsafe {
        let param = libc::sched_param { sched_priority: 0 };
        libc::sched_setscheduler(libc::gettid(), libc::SCHED_IDLE, &param);
    }
    #[cfg(windows)]
    // SAFETY: sets this thread's own priority.
    unsafe {
        use windows_sys::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_IDLE,
        };
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_IDLE);
    }
    #[cfg(target_os = "macos")]
    // SAFETY: sets this thread's own class.
    unsafe {
        libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_UTILITY, 0);
    }
}

static CLOSING: Mutex<Vec<JoinHandle<()>>> = Mutex::new(Vec::new());

pub fn closing(
    name: impl Into<String>,
    work: Work,
    f: impl FnOnce() + Send + 'static,
) -> std::io::Result<()> {
    leave(spawn(name, work, f)?);
    Ok(())
}

pub fn leave(handle: JoinHandle<()>) {
    let mut closing = CLOSING.lock().unwrap_or_else(|e| e.into_inner());
    closing.retain(|h| !h.is_finished());
    closing.push(handle);
}

pub fn join_closing() {
    loop {
        let handles = std::mem::take(&mut *CLOSING.lock().unwrap_or_else(|e| e.into_inner()));
        if handles.is_empty() {
            return;
        }
        for handle in handles {
            let _ = handle.join();
        }
    }
}

static ENDING: Mutex<&'static str> = Mutex::new("");

pub fn ending(stage: &'static str) {
    *ENDING.lock().unwrap_or_else(|e| e.into_inner()) = stage;
    vidcut_log::debug!("ending: {stage}");
}

fn ending_at() -> &'static str {
    *ENDING.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn end_within(patience: std::time::Duration) {
    let _ = spawn("vidcut-exit-watch", Work::Interactive, move || {
        std::thread::sleep(patience);
        let waiting: Vec<String> = threads_waiting()
            .into_iter()
            .map(|(name, waits_in)| format!("\n  {name:<16} {waits_in}"))
            .collect();
        vidcut_log::error!(
            "still ending {} after {} s; quitting{}",
            ending_at(),
            patience.as_secs(),
            waiting.concat()
        );
        if vidcut_log::enabled!(vidcut_log::Level::DEBUG) {
            std::process::abort();
        }
        #[cfg(unix)]
        // SAFETY: ends the process at once, without the exit handlers a hang may be in.
        unsafe {
            libc::_exit(1)
        }
        #[cfg(not(unix))]
        std::process::exit(1)
    });
}

pub fn exit_now(code: i32) -> ! {
    use std::io::Write;
    crate::temp::remove_left();
    let _ = std::io::stdout().flush();
    let _ = std::io::stderr().flush();
    #[cfg(unix)]
    // SAFETY: ends the process at once; nothing of ours runs after.
    unsafe {
        libc::_exit(code)
    }
    #[cfg(not(unix))]
    std::process::exit(code)
}

fn threads_waiting() -> Vec<(String, String)> {
    let Ok(tasks) = std::fs::read_dir("/proc/self/task") else {
        return Vec::new();
    };
    let mut threads: Vec<(String, String)> = tasks
        .filter_map(|t| {
            let t = t.ok()?.path();
            let read = |f: &str| std::fs::read_to_string(t.join(f)).ok();
            Some((
                read("comm")?.trim().to_string(),
                read("wchan")?.trim().to_string(),
            ))
        })
        .collect();
    threads.sort();
    threads
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ending_stage_is_the_last_one_named() {
        ending("the session");
        ending("the window");
        assert_eq!(ending_at(), "the window");
    }

    #[test]
    fn a_scoped_thread_can_work_as_its_starter_does() {
        let work = spawn("vidcut-test-job", Work::Job, || {
            std::thread::scope(|s| {
                scoped(s, "vidcut-test-part", Work::current(), Work::current)
                    .unwrap()
                    .join()
                    .unwrap()
            })
        })
        .unwrap()
        .join()
        .unwrap();
        assert_eq!(work, Work::Job);
    }
}
