use std::sync::Mutex;

use crate::abi::PHASE_HISTORY_CAPACITY;

#[derive(Clone, Copy, serde::Serialize)]
pub struct PhaseEntry {
    pub phase: u32,
    pub uptime_milliseconds: u64,
}

struct PhaseRingInner {
    entries: [PhaseEntry; PHASE_HISTORY_CAPACITY],
    next: usize,
    count: usize,
}

pub struct PhaseRing(Mutex<PhaseRingInner>);

impl PhaseRing {
    pub fn new() -> Self {
        Self(Mutex::new(PhaseRingInner {
            entries: [PhaseEntry {
                phase: 0,
                uptime_milliseconds: 0,
            }; PHASE_HISTORY_CAPACITY],
            next: 0,
            count: 0,
        }))
    }

    pub fn set(&self, phase: u32, uptime_milliseconds: u64) {
        let mut inner = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let next = inner.next;
        inner.entries[next] = PhaseEntry {
            phase,
            uptime_milliseconds,
        };
        inner.next = (next + 1) % PHASE_HISTORY_CAPACITY;
        inner.count = (inner.count + 1).min(PHASE_HISTORY_CAPACITY);
    }

    pub fn snapshot(&self) -> Vec<PhaseEntry> {
        let inner = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let start = (inner.next + PHASE_HISTORY_CAPACITY - inner.count) % PHASE_HISTORY_CAPACITY;
        (0..inner.count)
            .map(|offset| inner.entries[(start + offset) % PHASE_HISTORY_CAPACITY])
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::Arc, thread};

    #[test]
    fn ring_is_fixed_and_ordered() {
        let ring = PhaseRing::new();
        for phase in 0..20 {
            ring.set(phase, u64::from(phase));
        }
        let snapshot = ring.snapshot();
        assert_eq!(snapshot.len(), PHASE_HISTORY_CAPACITY);
        assert_eq!(snapshot[0].phase, 4);
        assert_eq!(snapshot[15].phase, 19);
    }

    #[test]
    fn concurrent_updates_remain_bounded() {
        let ring = Arc::new(PhaseRing::new());
        let handles: Vec<_> = (0..8)
            .map(|worker| {
                let ring = Arc::clone(&ring);
                thread::spawn(move || {
                    for offset in 0..100 {
                        ring.set(worker, offset);
                    }
                })
            })
            .collect();
        for handle in handles {
            handle.join().unwrap();
        }
        assert_eq!(ring.snapshot().len(), PHASE_HISTORY_CAPACITY);
    }
}
