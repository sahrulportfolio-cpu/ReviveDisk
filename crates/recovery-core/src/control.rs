use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex};

use crate::error::{RecoveryError, Result};

/// Cooperative cancel + zero-CPU pause/resume controller shared across scanning & imaging threads.
#[derive(Default)]
pub struct ScanControl {
    cancel: AtomicBool,
    paused: AtomicBool,
    gate: (Mutex<()>, Condvar),
}

impl ScanControl {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&self) {
        self.cancel.store(false, Ordering::SeqCst);
        self.paused.store(false, Ordering::SeqCst);
        let _lock = self.gate.0.lock().unwrap();
        self.gate.1.notify_all();
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
        self.paused.store(false, Ordering::SeqCst);
        let _lock = self.gate.0.lock().unwrap();
        self.gate.1.notify_all();
    }

    pub fn pause(&self) {
        if !self.cancel.load(Ordering::SeqCst) {
            self.paused.store(true, Ordering::SeqCst);
        }
    }

    pub fn resume(&self) {
        self.paused.store(false, Ordering::SeqCst);
        let _lock = self.gate.0.lock().unwrap();
        self.gate.1.notify_all();
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    /// Blocks with 0% CPU while paused; wakes immediately on resume or cancel.
    /// Returns `Err(RecoveryError::Cancelled)` if cancelled.
    #[inline]
    pub fn check(&self) -> Result<()> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(RecoveryError::Cancelled);
        }
        if self.paused.load(Ordering::Relaxed) {
            let mut guard = self.gate.0.lock().unwrap();
            while self.paused.load(Ordering::SeqCst) && !self.cancel.load(Ordering::SeqCst) {
                guard = self.gate.1.wait(guard).unwrap();
            }
            if self.cancel.load(Ordering::SeqCst) {
                return Err(RecoveryError::Cancelled);
            }
        }
        Ok(())
    }
}
