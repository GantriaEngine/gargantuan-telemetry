#[cfg(windows)]
mod windows;

use std::{path::Path, sync::atomic::AtomicU32};

pub struct CrashObserver {
    #[cfg(windows)]
    inner: windows::WindowsCrashObserver,
    #[cfg(not(windows))]
    _private: (),
}

impl CrashObserver {
    pub fn install(pending_path: &Path, phase: &AtomicU32) -> Result<Self, ()> {
        #[cfg(windows)]
        {
            windows::WindowsCrashObserver::install(pending_path, phase).map(|inner| Self { inner })
        }
        #[cfg(not(windows))]
        {
            let _ = (pending_path, phase);
            Ok(Self { _private: () })
        }
    }

    pub fn uninstall(&mut self) {
        #[cfg(windows)]
        self.inner.uninstall();
    }

    pub fn set_phase(&self, phase: u32) {
        #[cfg(windows)]
        self.inner.set_phase(phase);
        #[cfg(not(windows))]
        let _ = phase;
    }
}

impl Drop for CrashObserver {
    fn drop(&mut self) {
        self.uninstall();
    }
}

#[cfg(test)]
pub(crate) fn test_observer_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}
