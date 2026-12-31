mod abi;
mod calibration;
mod config;
mod consent;
mod crash;
mod event;
mod phase;
mod process_metrics;
mod queue;
mod runtime;
mod schedule;
mod spool;
mod transport;

use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    ptr,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

use abi::{
    TelemetryApiV1, TelemetryCrashReportV1, TelemetryInitializeV1, TelemetryPerformanceScheduleV1,
    TelemetryPerformanceSnapshotV1, TelemetryStatus,
};
use runtime::Runtime;

static RUNTIME: OnceLock<Mutex<Option<Arc<Runtime>>>> = OnceLock::new();
static SHUT_DOWN: AtomicBool = AtomicBool::new(false);

fn runtime_slot() -> &'static Mutex<Option<Arc<Runtime>>> {
    RUNTIME.get_or_init(|| Mutex::new(None))
}

fn current_runtime() -> Option<Arc<Runtime>> {
    runtime_slot()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

fn ffi_guard(operation: impl FnOnce() -> TelemetryStatus) -> TelemetryStatus {
    if let Ok(status) = catch_unwind(AssertUnwindSafe(operation)) {
        status
    } else {
        if let Some(runtime) = current_runtime() {
            runtime.mark_unhealthy();
        }
        abi::INTERNAL_ERROR
    }
}

unsafe extern "C" fn initialize(value: *const TelemetryInitializeV1) -> TelemetryStatus {
    ffi_guard(|| {
        if SHUT_DOWN.load(Ordering::Acquire) {
            return abi::SHUTTING_DOWN;
        }
        let mut slot = runtime_slot()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if slot.is_some() {
            return abi::ALREADY_INITIALIZED;
        }
        // SAFETY: Config::parse applies all representable boundary validation before reading spans.
        let config = match unsafe { config::Config::parse(value) } {
            Ok(config) => config,
            Err(status) => return status,
        };
        match Runtime::new(config) {
            Ok(runtime) => {
                *slot = Some(runtime);
                abi::OK
            }
            Err(status) => status,
        }
    })
}

unsafe extern "C" fn set_consent(crash: u32, performance: u32) -> TelemetryStatus {
    ffi_guard(|| {
        if crash > 1 || performance > 1 {
            return abi::INVALID_ARGUMENT;
        }
        current_runtime().map_or(abi::NOT_INITIALIZED, |runtime| {
            runtime.set_consent(crash == 1, performance == 1)
        })
    })
}

unsafe extern "C" fn set_phase(phase: u32) -> TelemetryStatus {
    ffi_guard(|| current_runtime().map_or(abi::NOT_INITIALIZED, |runtime| runtime.set_phase(phase)))
}

unsafe extern "C" fn report_crash(report: *const TelemetryCrashReportV1) -> TelemetryStatus {
    ffi_guard(|| {
        if report.is_null() {
            return abi::INVALID_ARGUMENT;
        }
        // SAFETY: The C caller promises a readable, aligned structure; null was rejected.
        let report = unsafe { &*report };
        current_runtime().map_or(abi::NOT_INITIALIZED, |runtime| runtime.report_crash(report))
    })
}

unsafe extern "C" fn get_performance_schedule(
    output: *mut TelemetryPerformanceScheduleV1,
) -> TelemetryStatus {
    ffi_guard(|| {
        if output.is_null() {
            return abi::INVALID_ARGUMENT;
        }
        // SAFETY: The C caller promises a readable/writable, aligned structure; null was rejected.
        let output = unsafe { &mut *output };
        current_runtime().map_or(abi::NOT_INITIALIZED, |runtime| {
            runtime.get_performance_schedule(output)
        })
    })
}

unsafe extern "C" fn submit_performance(
    snapshot: *const TelemetryPerformanceSnapshotV1,
) -> TelemetryStatus {
    ffi_guard(|| {
        if snapshot.is_null() {
            return abi::INVALID_ARGUMENT;
        }
        // SAFETY: The C caller promises a readable, aligned structure; null was rejected.
        let snapshot = unsafe { &*snapshot };
        current_runtime().map_or(abi::NOT_INITIALIZED, |runtime| {
            runtime.submit_performance(snapshot)
        })
    })
}

unsafe extern "C" fn flush_best_effort(maximum_wait_milliseconds: u32) -> TelemetryStatus {
    ffi_guard(|| {
        current_runtime().map_or(abi::NOT_INITIALIZED, |runtime| {
            runtime.flush(maximum_wait_milliseconds)
        })
    })
}

unsafe extern "C" fn shutdown() -> TelemetryStatus {
    ffi_guard(|| {
        if SHUT_DOWN.swap(true, Ordering::AcqRel) {
            return abi::OK;
        }
        let runtime = runtime_slot()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        runtime.map_or(abi::OK, |runtime| runtime.shutdown())
    })
}

#[unsafe(no_mangle)]
/// Negotiates the V1 C function table.
///
/// # Safety
///
/// When `api` is non-null it must point to writable, correctly aligned storage of at least
/// `api_struct_size` bytes. The function writes only `sizeof(TelemetryApiV1)` bytes.
pub unsafe extern "C" fn GargantuanTelemetry_GetApi(
    requested_abi: u32,
    api_struct_size: u32,
    api: *mut TelemetryApiV1,
) -> TelemetryStatus {
    ffi_guard(|| {
        if requested_abi != abi::ABI_V1 {
            return abi::UNSUPPORTED_ABI;
        }
        if api.is_null() || api_struct_size < size_of::<TelemetryApiV1>() as u32 {
            return abi::INVALID_ARGUMENT;
        }
        let value = TelemetryApiV1 {
            struct_size: size_of::<TelemetryApiV1>() as u32,
            abi_version: abi::ABI_V1,
            initialize: Some(initialize),
            set_consent: Some(set_consent),
            set_phase: Some(set_phase),
            report_crash: Some(report_crash),
            get_performance_schedule: Some(get_performance_schedule),
            submit_performance_snapshot: Some(submit_performance),
            flush_best_effort: Some(flush_best_effort),
            shutdown: Some(shutdown),
        };
        // SAFETY: The caller provided writable storage at least as large as V1; only V1 bytes are written.
        unsafe { ptr::write(api, value) };
        abi::OK
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_negotiation_rejects_bad_inputs_and_populates_all_functions() {
        let mut api = std::mem::MaybeUninit::<TelemetryApiV1>::uninit();
        // SAFETY: `api` provides writable, aligned storage for every negotiation call.
        assert_eq!(
            unsafe {
                GargantuanTelemetry_GetApi(2, size_of::<TelemetryApiV1>() as u32, api.as_mut_ptr())
            },
            abi::UNSUPPORTED_ABI
        );
        // SAFETY: `api` provides writable, aligned storage for every negotiation call.
        assert_eq!(
            unsafe { GargantuanTelemetry_GetApi(1, 1, api.as_mut_ptr()) },
            abi::INVALID_ARGUMENT
        );
        // SAFETY: The null-pointer case is an intentional boundary rejection test.
        assert_eq!(
            unsafe {
                GargantuanTelemetry_GetApi(1, size_of::<TelemetryApiV1>() as u32, ptr::null_mut())
            },
            abi::INVALID_ARGUMENT
        );
        // SAFETY: `api` provides the V1 prefix; the declared larger size tests compatibility.
        assert_eq!(
            unsafe {
                GargantuanTelemetry_GetApi(
                    1,
                    size_of::<TelemetryApiV1>() as u32 + 64,
                    api.as_mut_ptr(),
                )
            },
            abi::OK
        );
        // SAFETY: The preceding successful call initialized the complete V1 value.
        let api = unsafe { api.assume_init() };
        assert_eq!(api.abi_version, 1);
        assert!(api.initialize.is_some() && api.shutdown.is_some());
    }

    #[test]
    fn panic_is_contained() {
        assert_eq!(ffi_guard(|| panic!("test-only panic")), abi::INTERNAL_ERROR);
    }

    #[test]
    fn rust_abi_layout_is_stable() {
        assert_eq!(size_of::<TelemetryApiV1>(), 8 + usize::BITS as usize);
        assert_eq!(std::mem::offset_of!(TelemetryApiV1, initialize), 8);
        assert_eq!(size_of::<TelemetryCrashReportV1>(), 808);
        assert_eq!(size_of::<TelemetryPerformanceSnapshotV1>(), 128);
        assert_eq!(size_of::<TelemetryPerformanceScheduleV1>(), 24);
        assert_eq!(abi::INTERNAL_ERROR, 10);
    }
}
