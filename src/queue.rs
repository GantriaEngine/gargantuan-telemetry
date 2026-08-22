use std::{collections::VecDeque, sync::Mutex};

pub const MAXIMUM_QUEUED_EVENTS: usize = 64;
pub const MAXIMUM_QUEUED_BYTES: usize = 512 * 1024;
pub const MAXIMUM_BATCH_EVENTS: usize = 16;

#[derive(Clone)]
pub struct QueuedEvent {
    pub category: u8,
    pub encoded: Vec<u8>,
    pub crash_record_id: Option<String>,
    pub attempts: u8,
}

#[derive(Default)]
struct QueueInner {
    events: VecDeque<QueuedEvent>,
    bytes: usize,
}

pub struct EventQueue(Mutex<QueueInner>);

impl EventQueue {
    pub fn new() -> Self {
        Self(Mutex::new(QueueInner::default()))
    }

    pub fn try_push(&self, event: QueuedEvent) -> Result<(), ()> {
        let mut inner = self.0.try_lock().map_err(|_| ())?;
        if inner.events.len() == MAXIMUM_QUEUED_EVENTS
            || inner.bytes.saturating_add(event.encoded.len()) > MAXIMUM_QUEUED_BYTES
        {
            return Err(());
        }
        inner.bytes += event.encoded.len();
        inner.events.push_back(event);
        Ok(())
    }

    pub fn take_batch(&self) -> Vec<QueuedEvent> {
        let mut inner = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut batch = Vec::with_capacity(MAXIMUM_BATCH_EVENTS);
        while batch.len() < MAXIMUM_BATCH_EVENTS {
            let Some(event) = inner.events.pop_front() else {
                break;
            };
            inner.bytes -= event.encoded.len();
            batch.push(event);
        }
        batch
    }

    pub fn requeue_front(&self, mut events: Vec<QueuedEvent>) {
        let mut inner = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        while let Some(event) = events.pop() {
            if inner.events.len() == MAXIMUM_QUEUED_EVENTS
                || inner.bytes.saturating_add(event.encoded.len()) > MAXIMUM_QUEUED_BYTES
            {
                continue;
            }
            inner.bytes += event.encoded.len();
            inner.events.push_front(event);
        }
    }

    pub fn purge(&self, category: u8) {
        let mut inner = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        inner.events.retain(|event| event.category != category);
        inner.bytes = inner.events.iter().map(|event| event.encoded.len()).sum();
    }

    pub fn is_empty(&self) -> bool {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .events
            .is_empty()
    }

    #[cfg(test)]
    pub fn counts(&self) -> (usize, usize) {
        let inner = self.0.lock().unwrap();
        (inner.events.len(), inner.bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::Arc,
        thread,
        time::{Duration, Instant},
    };

    fn event(size: usize, category: u8) -> QueuedEvent {
        QueuedEvent {
            category,
            encoded: vec![0; size],
            crash_record_id: None,
            attempts: 0,
        }
    }

    #[test]
    fn count_and_byte_bounds_are_exact() {
        let queue = EventQueue::new();
        for _ in 0..MAXIMUM_QUEUED_EVENTS {
            queue.try_push(event(1, 1)).unwrap();
        }
        assert!(queue.try_push(event(1, 1)).is_err());
        let queue = EventQueue::new();
        queue.try_push(event(MAXIMUM_QUEUED_BYTES, 1)).unwrap();
        assert!(queue.try_push(event(1, 1)).is_err());
    }

    #[test]
    fn purge_preserves_other_category_and_byte_accounting() {
        let queue = EventQueue::new();
        queue.try_push(event(10, 1)).unwrap();
        queue.try_push(event(20, 2)).unwrap();
        queue.purge(1);
        assert_eq!(queue.counts(), (1, 20));
    }

    #[test]
    fn contended_producer_drops_immediately() {
        let queue = EventQueue::new();
        let _guard = queue.0.lock().unwrap();
        let start = Instant::now();
        assert!(queue.try_push(event(1, 1)).is_err());
        assert!(start.elapsed() < Duration::from_millis(10));
    }

    #[test]
    fn concurrent_pressure_never_exceeds_bounds() {
        let queue = Arc::new(EventQueue::new());
        let handles: Vec<_> = (0..8)
            .map(|_| {
                let queue = Arc::clone(&queue);
                thread::spawn(move || {
                    for _ in 0..32 {
                        let _ = queue.try_push(event(1024, 2));
                    }
                })
            })
            .collect();
        for handle in handles {
            handle.join().unwrap();
        }
        let (count, bytes) = queue.counts();
        assert!(count <= MAXIMUM_QUEUED_EVENTS);
        assert!(bytes <= MAXIMUM_QUEUED_BYTES);
    }
}
