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

#[derive(Default)]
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

    pub fn reset_paused(&self) {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        st.paused_total = Duration::ZERO;
        if st.paused_since.is_some() {
            st.paused_since = Some(Instant::now());
        }
    }

    pub fn active_elapsed(&self, started: Instant) -> Duration {
        self.active_elapsed_at(started, Instant::now())
    }

    pub fn active_elapsed_at(&self, started: Instant, now: Instant) -> Duration {
        let st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let since = st
            .paused_since
            .map_or(Duration::ZERO, |s| now.saturating_duration_since(s));
        let paused = st.paused_total + since;
        now.saturating_duration_since(started)
            .saturating_sub(paused)
    }

    pub fn wait_if_paused(&self) -> Result<()> {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        while st.paused && !self.cancel.load(Ordering::Relaxed) && st.rewind_to.is_none() {
            st = self
                .wake
                .wait_timeout(st, Duration::from_millis(25))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        if self.cancel.load(Ordering::Relaxed) {
            return Err(Error::Invalid(crate::cancel::CANCELLED.into()));
        }
        Ok(())
    }

    pub fn rewound(&self) -> Result<Option<i64>> {
        self.wait_if_paused()?;
        Ok(self.take_rewind())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_control_pause_resume_excludes_paused_time_from_active_elapsed() {
        let ctrl = RenderControl::new(Arc::new(AtomicBool::new(false)));
        let base = Instant::now();
        {
            let mut st = ctrl.state.lock().unwrap_or_else(PoisonError::into_inner);
            st.paused = true;
            st.paused_since = Some(base + Duration::from_secs(2));
        }
        assert_eq!(
            ctrl.active_elapsed_at(base, base + Duration::from_secs(10)),
            Duration::from_secs(2)
        );
        {
            let mut st = ctrl.state.lock().unwrap_or_else(PoisonError::into_inner);
            st.paused = false;
            st.paused_since = None;
            st.paused_total = Duration::from_secs(5);
        }
        assert_eq!(
            ctrl.active_elapsed_at(base, base + Duration::from_secs(12)),
            Duration::from_secs(7)
        );
    }

    #[test]
    fn render_control_cancel_wakes_paused_waiter() {
        let cancel = Arc::new(AtomicBool::new(false));
        let ctrl = RenderControl::new(cancel.clone());
        assert!(ctrl.pause());
        let entered = Arc::new(std::sync::Barrier::new(2));
        let entered_w = entered.clone();
        let c2 = ctrl.clone();
        let h = std::thread::spawn(move || {
            entered_w.wait();
            c2.wait_if_paused()
        });
        entered.wait();
        cancel.store(true, Ordering::Relaxed);
        let res = h.join().unwrap();
        assert!(res.is_err());
        assert!(crate::cancel::is_cancelled(&res.unwrap_err()));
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
