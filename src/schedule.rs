use rand::Rng;

pub const MINIMUM_FIRST_MILLISECONDS: u64 = 10 * 60 * 1000;
pub const MAXIMUM_FIRST_MILLISECONDS: u64 = 15 * 60 * 1000;
pub const MINIMUM_LATER_MILLISECONDS: u64 = 30 * 60 * 1000;
pub const MAXIMUM_LATER_MILLISECONDS: u64 = 45 * 60 * 1000;
pub const MAXIMUM_SNAPSHOTS: u32 = 3;

pub struct PerformanceSchedule {
    next_due_milliseconds: u64,
    submitted: u32,
}

impl PerformanceSchedule {
    pub fn random() -> Self {
        Self::with_first(
            rand::rng().random_range(MINIMUM_FIRST_MILLISECONDS..=MAXIMUM_FIRST_MILLISECONDS),
        )
    }

    pub fn with_first(first: u64) -> Self {
        Self {
            next_due_milliseconds: first,
            submitted: 0,
        }
    }

    pub fn next_due(&self) -> u64 {
        self.next_due_milliseconds
    }

    pub fn submitted(&self) -> u32 {
        self.submitted
    }

    pub fn is_due(&self, uptime_milliseconds: u64) -> bool {
        self.submitted < MAXIMUM_SNAPSHOTS && uptime_milliseconds >= self.next_due_milliseconds
    }

    pub fn record(&mut self, uptime_milliseconds: u64) {
        self.record_with_delay(
            uptime_milliseconds,
            rand::rng().random_range(MINIMUM_LATER_MILLISECONDS..=MAXIMUM_LATER_MILLISECONDS),
        );
    }

    pub fn record_with_delay(&mut self, uptime_milliseconds: u64, delay: u64) {
        self.submitted = (self.submitted + 1).min(MAXIMUM_SNAPSHOTS);
        self.next_due_milliseconds = if self.submitted == MAXIMUM_SNAPSHOTS {
            u64::MAX
        } else {
            uptime_milliseconds.saturating_add(delay)
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_first_window_later_window_and_cap() {
        let mut schedule = PerformanceSchedule::with_first(MINIMUM_FIRST_MILLISECONDS);
        assert!(!schedule.is_due(MINIMUM_FIRST_MILLISECONDS - 1));
        assert!(schedule.is_due(MINIMUM_FIRST_MILLISECONDS));
        for count in 1..=3 {
            let now = schedule.next_due();
            schedule.record_with_delay(now, MINIMUM_LATER_MILLISECONDS);
            assert_eq!(schedule.submitted(), count);
        }
        assert!(!schedule.is_due(u64::MAX));
        assert_eq!(schedule.next_due(), u64::MAX);
    }
}
