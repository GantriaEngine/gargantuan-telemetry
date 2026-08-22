#![allow(dead_code)]

use std::sync::{Arc, Mutex};

use super::{EventSink, SinkResult};

#[derive(Clone, Default)]
pub struct MemorySink {
    batches: Arc<Mutex<Vec<Vec<Vec<u8>>>>>,
    result: Arc<Mutex<Option<SinkResult>>>,
}

impl MemorySink {
    pub fn batches(&self) -> Vec<Vec<Vec<u8>>> {
        self.batches.lock().unwrap().clone()
    }

    pub fn set_result(&self, result: SinkResult) {
        *self.result.lock().unwrap() = Some(result);
    }
}

impl EventSink for MemorySink {
    fn send(&mut self, events: &[Vec<u8>]) -> SinkResult {
        self.batches.lock().unwrap().push(events.to_vec());
        self.result.lock().unwrap().unwrap_or(SinkResult::Accepted)
    }
}
