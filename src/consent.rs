use std::sync::atomic::{AtomicU8, Ordering};

pub const CRASH_REPORTS: u8 = 1;
pub const PERFORMANCE_SNAPSHOTS: u8 = 2;

pub struct ConsentState(AtomicU8);

impl ConsentState {
    pub fn new(crash_reports: bool, performance_snapshots: bool) -> Self {
        Self(AtomicU8::new(bits(crash_reports, performance_snapshots)))
    }

    pub fn set(&self, crash_reports: bool, performance_snapshots: bool) -> u8 {
        self.0
            .swap(bits(crash_reports, performance_snapshots), Ordering::AcqRel)
    }

    pub fn current(&self) -> u8 {
        self.0.load(Ordering::Acquire)
    }

    pub fn allows(&self, category: u8) -> bool {
        self.0.load(Ordering::Acquire) & category != 0
    }

    pub fn any(&self) -> bool {
        self.current() != 0
    }
}

fn bits(crash_reports: bool, performance_snapshots: bool) -> u8 {
    (u8::from(crash_reports) * CRASH_REPORTS)
        | (u8::from(performance_snapshots) * PERFORMANCE_SNAPSHOTS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn categories_are_independent() {
        let consent = ConsentState::new(true, false);
        assert!(consent.allows(CRASH_REPORTS));
        assert!(!consent.allows(PERFORMANCE_SNAPSHOTS));
        consent.set(false, true);
        assert!(!consent.allows(CRASH_REPORTS));
        assert!(consent.allows(PERFORMANCE_SNAPSHOTS));
    }
}
