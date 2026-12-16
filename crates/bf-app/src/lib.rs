//! Service layer between the UI and the core crates.
//!
//! Owns the tokio runtime. The UI sends commands and receives events; this
//! crate never depends on egui (it wakes the UI through a repaint callback).

use std::sync::Arc;

/// Wakes the UI when new events are ready.
pub type RepaintFn = Arc<dyn Fn() + Send + Sync>;

/// Background runtime for network, database, and disk work.
pub struct Backend {
    runtime: tokio::runtime::Runtime,
    repaint: RepaintFn,
}

impl Backend {
    /// Starts a small multi-thread runtime (two workers: the app is mostly idle).
    pub fn start(repaint: RepaintFn) -> std::io::Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("bf-worker")
            .enable_all()
            .build()?;
        Ok(Self { runtime, repaint })
    }

    /// Handle for spawning background jobs.
    pub fn handle(&self) -> &tokio::runtime::Handle {
        self.runtime.handle()
    }

    /// Asks the UI to redraw.
    pub fn request_repaint(&self) {
        (self.repaint)();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn backend_runs_jobs_and_wakes_ui() {
        let woken = Arc::new(AtomicUsize::new(0));
        let w = woken.clone();
        let backend = Backend::start(Arc::new(move || {
            w.fetch_add(1, Ordering::SeqCst);
        }))
        .unwrap();
        let answer = backend.handle().block_on(async { 40 + 2 });
        backend.request_repaint();
        assert_eq!(answer, 42);
        assert_eq!(woken.load(Ordering::SeqCst), 1);
    }
}
