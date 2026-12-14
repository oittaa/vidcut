use std::cell::Cell;
use std::marker::PhantomData;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::Duration;

use vidcut_project::threads::Work;

use crate::error::Result;

static CLAIMS: Mutex<usize> = Mutex::new(0);
static FREE: Condvar = Condvar::new();
static BESIDE: AtomicBool = AtomicBool::new(false);

const LOOK: Duration = Duration::from_millis(100);

thread_local! {
    static ASKS: Cell<bool> = const { Cell::new(false) };
    static HOLDS: Cell<bool> = const { Cell::new(false) };
}

fn claims() -> MutexGuard<'static, usize> {
    CLAIMS.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn yields() -> bool {
    Work::current() == Work::Job
}

pub(crate) fn wait() -> Result<()> {
    if !yields() {
        return Ok(());
    }
    let mut n = claims();
    while *n > 0 && !beside() {
        crate::cancel::stop()?;
        n = FREE
            .wait_timeout(n, LOOK)
            .unwrap_or_else(|e| e.into_inner())
            .0;
    }
    Ok(())
}

fn beside() -> bool {
    if !ASKS.get() {
        return false;
    }
    if !HOLDS.get() {
        let won = BESIDE
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok();
        HOLDS.set(won);
    }
    HOLDS.get()
}

pub struct Beside(PhantomData<*const ()>);

impl Beside {
    pub fn ask() -> Self {
        ASKS.set(true);
        Self(PhantomData)
    }
}

impl Drop for Beside {
    fn drop(&mut self) {
        ASKS.set(false);
        if HOLDS.replace(false) {
            let _n = claims();
            BESIDE.store(false, Ordering::Release);
            FREE.notify_all();
        }
    }
}

#[derive(Default)]
pub(crate) struct Claim(bool);

impl Claim {
    pub(crate) fn set(&mut self, on: bool) {
        if on == self.0 {
            return;
        }
        self.0 = on;
        let mut n = claims();
        if on {
            *n += 1;
        } else {
            *n -= 1;
            if *n == 0 {
                FREE.notify_all();
            }
        }
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        self.set(false);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    use super::*;

    #[test]
    fn threads_that_do_not_yield_never_wait() {
        let mut claim = Claim::default();
        claim.set(true);
        assert!(wait().is_ok());
    }

    #[test]
    fn a_cancelled_request_stops_waiting() {
        let mut claim = Claim::default();
        claim.set(true);
        Work::Job.begin();
        let _cancel = crate::cancel::Guard::set(Arc::new(AtomicBool::new(true)));
        assert!(wait().is_err());
    }
}
