//! Independent aggregate-only capability. No V1 runtime, identity, clock, storage or transport.
use crate::abi::{DISABLED, INVALID_ARGUMENT, NOT_DUE, OK, TelemetryStatus, UNSUPPORTED_ABI};
use std::sync::atomic::{AtomicU32, Ordering};

const VERSION: u32 = 1;
const CLOSED: u32 = 0;
const EMPTY: u32 = u32::MAX;
const REVOKED: u32 = u32::MAX - 1;

#[repr(C)]
pub struct CalibrationSampleV1 {
    struct_size: u32,
    abi_version: u32,
    upload_cost_band: u32,
    submit_cost_band: u32,
    sync_cost_band: u32,
    reserved: u32,
}

#[repr(C)]
pub struct CalibrationApiV1 {
    struct_size: u32,
    abi_version: u32,
    set_consent: unsafe extern "C" fn(u32) -> TelemetryStatus,
    submit: unsafe extern "C" fn(*const CalibrationSampleV1) -> TelemetryStatus,
}

// Consent and the only retained payload are the same word. A delayed submit
// cannot restore revoked bytes. Revocation is final for this mapped session.
struct Inbox(AtomicU32);

static INBOX: Inbox = Inbox::new();

impl Inbox {
    const fn new() -> Self {
        Self(AtomicU32::new(CLOSED))
    }

    fn set_consent(&self, enabled: u32) -> TelemetryStatus {
        match enabled {
            0 => {
                self.0.store(REVOKED, Ordering::Release);
                OK
            }
            1 => match self
                .0
                .compare_exchange(CLOSED, EMPTY, Ordering::AcqRel, Ordering::Acquire)
            {
                Err(REVOKED) => DISABLED,
                _ => OK,
            },
            _ => INVALID_ARGUMENT,
        }
    }

    fn offer(&self, sample: &CalibrationSampleV1) -> TelemetryStatus {
        if sample.struct_size != size_of::<CalibrationSampleV1>() as u32
            || sample.abi_version != VERSION
            || sample.reserved != 0
            || sample.upload_cost_band > 2
            || sample.submit_cost_band > 2
            || sample.sync_cost_band > 2
        {
            return INVALID_ARGUMENT;
        }
        // Exactly four canonical bytes. Never serialize the native structure.
        let payload = u32::from_le_bytes([
            VERSION as u8,
            sample.upload_cost_band as u8,
            sample.submit_cost_band as u8,
            sample.sync_cost_band as u8,
        ]);
        match self
            .0
            .compare_exchange(EMPTY, payload, Ordering::AcqRel, Ordering::Acquire)
        {
            Ok(_) => OK,
            Err(CLOSED | REVOKED) => DISABLED,
            Err(_) => NOT_DUE,
        }
    }

    #[cfg(any(test, feature = "calibration-test-sink"))]
    fn bytes(&self) -> Option<[u8; 4]> {
        match self.0.load(Ordering::Acquire) {
            CLOSED | EMPTY | REVOKED => None,
            word => Some(word.to_le_bytes()),
        }
    }
}

unsafe extern "C" fn set_consent(enabled: u32) -> TelemetryStatus {
    INBOX.set_consent(enabled)
}

unsafe extern "C" fn submit(sample: *const CalibrationSampleV1) -> TelemetryStatus {
    if matches!(INBOX.0.load(Ordering::Acquire), CLOSED | REVOKED) {
        return DISABLED;
    }
    if sample.is_null() || !sample.is_aligned() {
        return INVALID_ARGUMENT;
    }
    // SAFETY: The API requires the caller to provide a readable size word.
    // Only inspect the other fields when it describes the complete structure.
    if unsafe { sample.cast::<u32>().read() } != size_of::<CalibrationSampleV1>() as u32 {
        return INVALID_ARGUMENT;
    }
    // SAFETY: The exact size and alignment were checked and the caller owns
    // the complete borrowed input for this call.
    INBOX.offer(unsafe { &*sample })
}

/// Negotiate only the in-memory calibration table. No singleton or worker startup.
///
/// # Safety
/// A non-null output must be writable and aligned for the declared capacity.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn GargantuanTelemetry_GetCalibrationApi(
    requested: u32,
    capacity: u32,
    api: *mut CalibrationApiV1,
) -> TelemetryStatus {
    if requested != VERSION {
        return UNSUPPORTED_ABI;
    }
    let struct_size = size_of::<CalibrationApiV1>() as u32;
    if api.is_null() || !api.is_aligned() || capacity < struct_size {
        return INVALID_ARGUMENT;
    }
    // SAFETY: The checked prefix fits and no trailing caller bytes are changed.
    unsafe {
        api.write(CalibrationApiV1 {
            struct_size,
            abi_version: VERSION,
            set_consent,
            submit,
        });
    }
    OK
}

/// Qualification-only memory sink. Absent from ordinary builds.
///
/// # Safety
/// A non-null output must point to four writable bytes.
#[cfg(feature = "calibration-test-sink")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn GargantuanTelemetry_TestReadCalibration(
    output: *mut u8,
    capacity: u32,
) -> TelemetryStatus {
    if capacity != 4 || output.is_null() {
        return INVALID_ARGUMENT;
    }
    let Some(bytes) = INBOX.bytes() else {
        return DISABLED;
    };
    // SAFETY: The caller promises four writable bytes. No input is retained.
    unsafe { output.cast::<[u8; 4]>().write(bytes) };
    OK
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(upload: u32, submit: u32, sync: u32) -> CalibrationSampleV1 {
        CalibrationSampleV1 {
            struct_size: size_of::<CalibrationSampleV1>() as u32,
            abi_version: VERSION,
            upload_cost_band: upload,
            submit_cost_band: submit,
            sync_cost_band: sync,
            reserved: 0,
        }
    }

    #[test]
    fn exact_wire_allowlist_and_single_record_budget() {
        assert_eq!(size_of::<CalibrationSampleV1>(), 24);
        assert_eq!(size_of::<CalibrationApiV1>(), 8 + 2 * size_of::<usize>());
        for upload in 0..3 {
            for submit in 0..3 {
                for sync in 0..3 {
                    let inbox = Inbox::new();
                    let value = sample(upload, submit, sync);
                    assert_eq!(inbox.offer(&value), DISABLED);
                    assert_eq!(inbox.set_consent(2), INVALID_ARGUMENT);
                    assert_eq!(inbox.bytes(), None);
                    assert_eq!(inbox.set_consent(1), OK);
                    assert_eq!(inbox.offer(&value), OK);
                    assert_eq!(inbox.set_consent(1), OK);
                    assert_eq!(inbox.offer(&sample(2, 2, 2)), NOT_DUE);
                    assert_eq!(
                        inbox.bytes(),
                        Some([1, upload as u8, submit as u8, sync as u8])
                    );
                    assert_eq!(inbox.set_consent(0), OK);
                    assert_eq!(inbox.0.load(Ordering::Acquire), REVOKED);
                    assert_eq!(inbox.bytes(), None);
                    assert_eq!(inbox.set_consent(1), DISABLED);
                    assert_eq!(inbox.offer(&value), DISABLED);
                }
            }
        }
    }

    #[test]
    fn rejects_unknown_fields_without_consuming_the_slot() {
        let inbox = Inbox::new();
        assert_eq!(inbox.set_consent(1), OK);
        for bad in [3, 256, u32::MAX] {
            for value in [
                sample(bad, 1, 1),
                sample(1, bad, 1),
                sample(1, 1, bad),
                CalibrationSampleV1 {
                    struct_size: bad,
                    ..sample(0, 1, 2)
                },
                CalibrationSampleV1 {
                    abi_version: bad,
                    ..sample(0, 1, 2)
                },
                CalibrationSampleV1 {
                    reserved: bad,
                    ..sample(0, 1, 2)
                },
            ] {
                assert_eq!(inbox.offer(&value), INVALID_ARGUMENT);
                assert_eq!(inbox.bytes(), None);
            }
        }
        assert_eq!(inbox.offer(&sample(0, 1, 2)), OK);
    }

    #[test]
    fn revocation_cannot_be_undone_by_a_racing_writer() {
        for _ in 0..32 {
            let inbox = Inbox::new();
            inbox.set_consent(1);
            std::thread::scope(|scope| {
                let submit = scope.spawn(|| inbox.offer(&sample(0, 1, 2)));
                assert_eq!(inbox.set_consent(0), OK);
                assert!(matches!(submit.join().unwrap(), OK | DISABLED));
            });
            assert_eq!(inbox.bytes(), None);
            assert_eq!(inbox.set_consent(0), OK);
            assert_eq!(inbox.offer(&sample(0, 1, 2)), DISABLED);
        }
    }
}
