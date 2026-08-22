mod https;
pub mod memory;

use std::time::Duration;

pub use https::HttpsSink;

pub const MAXIMUM_BATCH_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SinkResult {
    Accepted,
    Rejected,
    RetryAfter(Duration),
    Unavailable,
}

pub trait EventSink: Send {
    fn send(&mut self, events: &[Vec<u8>]) -> SinkResult;
}

pub struct UnavailableSink;

impl EventSink for UnavailableSink {
    fn send(&mut self, _events: &[Vec<u8>]) -> SinkResult {
        SinkResult::Unavailable
    }
}

pub fn encode_batch(events: &[Vec<u8>]) -> Result<Vec<u8>, ()> {
    let mut output = Vec::with_capacity(events.iter().map(Vec::len).sum::<usize>() + 32);
    output.extend_from_slice(b"{\"events\":[");
    for (index, event) in events.iter().enumerate() {
        if index != 0 {
            output.push(b',');
        }
        output.extend_from_slice(event);
        if output.len() > MAXIMUM_BATCH_BYTES {
            return Err(());
        }
    }
    output.extend_from_slice(b"]}");
    (output.len() <= MAXIMUM_BATCH_BYTES)
        .then_some(output)
        .ok_or(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batch_limit_is_hard() {
        assert!(encode_batch(&[vec![b' '; MAXIMUM_BATCH_BYTES]]).is_err());
        assert!(encode_batch(&[b"{}".to_vec()]).is_ok());
    }
}
