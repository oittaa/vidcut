use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::error::{Error, Result};

#[derive(Debug, Default)]
struct ControlState {
    paused: bool,
    paused_since: Option<Instant>,
    paused_total: Duration,
    rewind_to: Option<i64>,
}

pub struct RenderControl {
    cancel: Arc<AtomicBool>,
    state: Mutex<ControlState>,
    wake: Condvar,
}

impl RenderControl {
    pub fn new(cancel: Arc<AtomicBool>) -> Arc<Self> {
        Arc::new(Self {
            cancel,
            state: Mutex::new(ControlState::default()),
            wake: Condvar::new(),
        })
    }

    pub fn cancel_flag(&self) -> &AtomicBool {
        &self.cancel
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        st.paused = false;
        st.paused_since = None;
        st.rewind_to = None;
        self.wake.notify_all();
    }

    pub fn pause(&self) -> bool {
        if self.cancel.load(Ordering::Relaxed) {
            return false;
        }
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if st.paused {
            return false;
        }
        st.paused = true;
        st.paused_since = Some(Instant::now());
        true
    }

    pub fn resume(&self) -> bool {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if !st.paused {
            return false;
        }
        st.paused = false;
        if let Some(since) = st.paused_since.take() {
            st.paused_total += since.elapsed();
        }
        self.wake.notify_all();
        true
    }

    pub fn is_paused(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .paused
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    pub fn request_rewind(&self, target_frame: i64) {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        st.rewind_to = Some(target_frame.max(0));
        if st.paused {
            st.paused = false;
            if let Some(since) = st.paused_since.take() {
                st.paused_total += since.elapsed();
            }
        }
        self.wake.notify_all();
    }

    pub fn take_rewind(&self) -> Option<i64> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .rewind_to
            .take()
    }

    pub fn active_elapsed(&self, started: Instant) -> Duration {
        let st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let paused = st.paused_total + st.paused_since.map_or(Duration::ZERO, |s| s.elapsed());
        started.elapsed().saturating_sub(paused)
    }

    pub fn wait_if_paused(&self) -> Result<()> {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        while st.paused && !self.cancel.load(Ordering::Relaxed) && st.rewind_to.is_none() {
            st = self.wake.wait(st).unwrap_or_else(PoisonError::into_inner);
        }
        if self.cancel.load(Ordering::Relaxed) {
            return Err(Error::Invalid(super::CANCELLED.into()));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_control_pause_resume_excludes_paused_time_from_active_elapsed() {
        let ctrl = RenderControl::new(Arc::new(AtomicBool::new(false)));
        let started = Instant::now();
        assert!(ctrl.pause());
        assert!(ctrl.is_paused());
        assert!(!ctrl.pause());
        std::thread::sleep(Duration::from_millis(35));
        assert!(ctrl.resume());
        assert!(!ctrl.is_paused());
        assert!(!ctrl.resume());
        let elapsed = ctrl.active_elapsed(started);
        assert!(elapsed < Duration::from_millis(25));
    }

    #[test]
    fn render_control_cancel_wakes_paused_waiter() {
        let ctrl = RenderControl::new(Arc::new(AtomicBool::new(false)));
        assert!(ctrl.pause());
        let c2 = ctrl.clone();
        let h = std::thread::spawn(move || c2.wait_if_paused());
        std::thread::sleep(Duration::from_millis(15));
        ctrl.cancel();
        let res = h.join().unwrap();
        assert!(res.is_err());
        assert!(super::super::is_cancelled(&res.unwrap_err()));
    }

    #[test]
    fn render_control_rewind_unpauses_and_delivers_target() {
        let ctrl = RenderControl::new(Arc::new(AtomicBool::new(false)));
        assert!(ctrl.pause());
        ctrl.request_rewind(42);
        assert!(!ctrl.is_paused());
        ctrl.wait_if_paused().unwrap();
        assert_eq!(ctrl.take_rewind(), Some(42));
        assert_eq!(ctrl.take_rewind(), None);
        ctrl.request_rewind(-5);
        assert_eq!(ctrl.take_rewind(), Some(0));
    }
}
