//! How far an offline render is, and stopping it.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

/// Watches a render from another thread, and says how it may use the
/// computer. None of it changes the result.
#[derive(Debug)]
pub struct Progress {
    done: AtomicU32,
    cancelled: AtomicBool,
    pub(crate) workers: usize,
    pub(crate) setup: fn(),
}

impl Default for Progress {
    fn default() -> Progress {
        Progress::new()
    }
}

impl Progress {
    /// A render that may use the whole computer.
    pub fn new() -> Progress {
        Progress::with_workers(sat_engine::auto_workers(), || {})
    }

    /// A render on `workers` threads besides its own, each of which first
    /// runs `setup` (to give way to the audio, say).
    pub fn with_workers(workers: usize, setup: fn()) -> Progress {
        Progress { done: AtomicU32::new(0), cancelled: AtomicBool::new(false), workers, setup }
    }

    /// How much of the song has been rendered, 0–1 (the tail comes after).
    pub fn done(&self) -> f32 {
        self.done.load(Relaxed) as f32 / 1000.0
    }

    /// Says how far it is, 0–1.
    pub fn set(&self, done: f64) {
        self.done.store((done.clamp(0.0, 1.0) * 1000.0) as u32, Relaxed);
    }

    /// Ends the render soon, with [`crate::CompileError::Cancelled`].
    pub fn cancel(&self) {
        self.cancelled.store(true, Relaxed);
    }

    /// Whether it was cancelled.
    pub fn cancelled(&self) -> bool {
        self.cancelled.load(Relaxed)
    }
}
