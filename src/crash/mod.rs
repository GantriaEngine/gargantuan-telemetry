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
}

impl Drop for CrashObserver {
    fn drop(&mut self) {
        self.uninstall();
    }
}
