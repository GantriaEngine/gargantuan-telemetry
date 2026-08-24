use std::{
    fs::OpenOptions,
    os::windows::io::{FromRawHandle, IntoRawHandle, RawHandle},
    path::Path,
    ptr,
    sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, Ordering},
    time::{Duration, Instant},
};

use windows_sys::Win32::{
    Foundation::HANDLE,
    Storage::FileSystem::{FILE_BEGIN, FlushFileBuffers, SetFilePointerEx, WriteFile},
    System::Diagnostics::Debug::{
        EXCEPTION_CONTINUE_SEARCH, EXCEPTION_POINTERS, LPTOP_LEVEL_EXCEPTION_FILTER,
        SetUnhandledExceptionFilter,
    },
};

const MAGIC: &[u8; 8] = b"GTLCRS1\0";
const HANDLER_RECORD_BYTES: usize = 56;
const CALLBACK_DRAIN_TIMEOUT: Duration = Duration::from_millis(250);

static FILE_HANDLE: AtomicPtr<std::ffi::c_void> = AtomicPtr::new(ptr::null_mut());
static PHASE_VALUE: AtomicU32 = AtomicU32::new(0);
static PREVIOUS: AtomicPtr<std::ffi::c_void> = AtomicPtr::new(ptr::null_mut());
static CALLBACKS_ENABLED: AtomicBool = AtomicBool::new(false);
static ACTIVE_CALLBACKS: AtomicU32 = AtomicU32::new(0);
#[cfg(test)]
static TEST_PAUSE_CALLBACK: AtomicBool = AtomicBool::new(false);
#[cfg(test)]
static TEST_CALLBACK_ENTERED: AtomicBool = AtomicBool::new(false);
#[cfg(test)]
static TEST_RELEASE_CALLBACK: AtomicBool = AtomicBool::new(false);
#[cfg(test)]
static TEST_UNINSTALL_DRAINING: AtomicBool = AtomicBool::new(false);

pub struct WindowsCrashObserver {
    file: Option<usize>,
    installed: bool,
}

impl WindowsCrashObserver {
    pub fn install(path: &Path, phase: &AtomicU32) -> Result<Self, ()> {
        let file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(path)
            .map_err(|_| ())?;
        let raw = file.into_raw_handle();
        FILE_HANDLE.store(raw.cast(), Ordering::Release);
        PHASE_VALUE.store(phase.load(Ordering::Acquire), Ordering::Release);
        CALLBACKS_ENABLED.store(true, Ordering::Release);
        // SAFETY: The callback has the required system ABI and remains in the mapped library.
        let previous = unsafe { SetUnhandledExceptionFilter(Some(telemetry_unhandled_filter)) };
        PREVIOUS.store(filter_to_ptr(previous), Ordering::Release);
        Ok(Self {
            file: Some(raw as usize),
            installed: true,
        })
    }

    pub fn uninstall(&mut self) {
        if !self.installed {
            return;
        }
        CALLBACKS_ENABLED.store(false, Ordering::Release);
        let previous = ptr_to_filter(PREVIOUS.load(Ordering::Acquire));
        // SAFETY: Swapping the process filter is the Windows ownership probe documented in CrashSafety.md.
        let current = unsafe { SetUnhandledExceptionFilter(previous) };
        if filter_to_ptr(current) != filter_to_ptr(Some(telemetry_unhandled_filter)) {
            // A later owner replaced us; put that handler back rather than clobbering it.
            // SAFETY: `current` was returned by Windows as the currently installed filter.
            unsafe { SetUnhandledExceptionFilter(current) };
        }
        FILE_HANDLE.store(ptr::null_mut(), Ordering::Release);
        let deadline = Instant::now() + CALLBACK_DRAIN_TIMEOUT;
        #[cfg(test)]
        TEST_UNINSTALL_DRAINING.store(true, Ordering::Release);
        while ACTIVE_CALLBACKS.load(Ordering::Acquire) != 0 && Instant::now() < deadline {
            std::thread::yield_now();
        }
        if ACTIVE_CALLBACKS.load(Ordering::Acquire) == 0 {
            PHASE_VALUE.store(0, Ordering::Release);
            if let Some(raw) = self.file.take() {
                // SAFETY: Callback admission is closed and every admitted callback has returned.
                unsafe { drop(std::fs::File::from_raw_handle(raw as RawHandle)) };
            }
        } else {
            // A stuck fatal callback must not turn bounded shutdown into a handle UAF.
            // Relinquish this one process-lifetime handle; the OS reclaims it at process exit.
            let _ = self.file.take();
        }
        self.installed = false;
    }

    pub fn set_phase(&self, phase: u32) {
        PHASE_VALUE.store(phase, Ordering::Release);
    }
}

unsafe extern "system" fn telemetry_unhandled_filter(exception: *const EXCEPTION_POINTERS) -> i32 {
    let previous = PREVIOUS.load(Ordering::Acquire);
    if let Some(_admission) = CallbackAdmission::enter() {
        let handle = FILE_HANDLE.load(Ordering::Acquire) as HANDLE;
        #[cfg(test)]
        if TEST_PAUSE_CALLBACK.load(Ordering::Acquire) {
            TEST_CALLBACK_ENTERED.store(true, Ordering::Release);
            while !TEST_RELEASE_CALLBACK.load(Ordering::Acquire) {
                std::thread::yield_now();
            }
        }
        if !handle.is_null() && !exception.is_null() {
            // SAFETY: Windows invokes this callback with a valid EXCEPTION_POINTERS for the duration of the call.
            let pointers = unsafe { &*exception };
            if !pointers.ExceptionRecord.is_null() {
                // SAFETY: ExceptionRecord is part of the callback-owned structure.
                let record = unsafe { &*pointers.ExceptionRecord };
                let phase = PHASE_VALUE.load(Ordering::Relaxed);
                let encoded = encode_handler_record(phase, u64::from(record.ExceptionCode as u32));
                let mut written = 0;
                // SAFETY: Admission prevents uninstall from closing the prepared handle during this call.
                unsafe {
                    SetFilePointerEx(handle, 0, ptr::null_mut(), FILE_BEGIN);
                    WriteFile(
                        handle,
                        encoded.as_ptr(),
                        encoded.len() as u32,
                        &mut written,
                        ptr::null_mut(),
                    );
                    FlushFileBuffers(handle);
                }
            }
        }
    }
    match ptr_to_filter(previous) {
        // SAFETY: Windows returned this callback pointer from SetUnhandledExceptionFilter.
        Some(callback) => unsafe { callback(exception) },
        None => EXCEPTION_CONTINUE_SEARCH,
    }
}

struct CallbackAdmission;

impl CallbackAdmission {
    fn enter() -> Option<Self> {
        if !CALLBACKS_ENABLED.load(Ordering::Acquire) {
            return None;
        }
        ACTIVE_CALLBACKS.fetch_add(1, Ordering::AcqRel);
        if CALLBACKS_ENABLED.load(Ordering::Acquire) {
            Some(Self)
        } else {
            ACTIVE_CALLBACKS.fetch_sub(1, Ordering::AcqRel);
            None
        }
    }
}

impl Drop for CallbackAdmission {
    fn drop(&mut self) {
        ACTIVE_CALLBACKS.fetch_sub(1, Ordering::AcqRel);
    }
}

fn encode_handler_record(phase: u32, crash_code: u64) -> [u8; HANDLER_RECORD_BYTES] {
    let mut output = [0_u8; HANDLER_RECORD_BYTES];
    let mut cursor = 0;
    put_bytes(&mut output, &mut cursor, MAGIC);
    put_bytes(&mut output, &mut cursor, &1_u32.to_le_bytes());
    put_bytes(&mut output, &mut cursor, &0_u64.to_le_bytes());
    put_bytes(&mut output, &mut cursor, &2_u32.to_le_bytes());
    put_bytes(&mut output, &mut cursor, &phase.to_le_bytes());
    put_bytes(&mut output, &mut cursor, &crash_code.to_le_bytes());
    put_bytes(&mut output, &mut cursor, &0_u64.to_le_bytes());
    put_bytes(&mut output, &mut cursor, &0_u32.to_le_bytes());
    put_bytes(&mut output, &mut cursor, &0_u32.to_le_bytes());
    let checksum = checksum(&output[..cursor]);
    put_bytes(&mut output, &mut cursor, &checksum.to_le_bytes());
    output
}

fn put_bytes<const N: usize>(output: &mut [u8; N], cursor: &mut usize, value: &[u8]) {
    let end = *cursor + value.len();
    output[*cursor..end].copy_from_slice(value);
    *cursor = end;
}

fn checksum(bytes: &[u8]) -> u32 {
    let mut value = 0x811c_9dc5_u32;
    for byte in bytes {
        value ^= u32::from(*byte);
        value = value.wrapping_mul(0x0100_0193);
    }
    value
}

fn filter_to_ptr(filter: LPTOP_LEVEL_EXCEPTION_FILTER) -> *mut std::ffi::c_void {
    filter.map_or(ptr::null_mut(), |callback| {
        callback as *const () as *mut std::ffi::c_void
    })
}

fn ptr_to_filter(value: *mut std::ffi::c_void) -> LPTOP_LEVEL_EXCEPTION_FILTER {
    if value.is_null() {
        None
    } else {
        // SAFETY: Values stored here originate only from a Windows exception-filter function pointer.
        Some(unsafe {
            std::mem::transmute::<
                *mut std::ffi::c_void,
                unsafe extern "system" fn(*const EXCEPTION_POINTERS) -> i32,
            >(value)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{process::Command, sync::Arc, thread, time::Duration};
    use windows_sys::Win32::System::Diagnostics::Debug::EXCEPTION_RECORD;

    const RACE_CHILD_ENVIRONMENT: &str = "GARGANTUAN_TELEMETRY_CRASH_RACE_CHILD";
    const RACE_TEST_NAME: &str = "crash::windows::tests::uninstall_waits_for_an_in_flight_callback_before_closing_its_handle";

    #[test]
    fn uninstall_waits_for_an_in_flight_callback_before_closing_its_handle() {
        if std::env::var_os(RACE_CHILD_ENVIRONMENT).is_none() {
            let output = Command::new(std::env::current_exe().unwrap())
                .args([RACE_TEST_NAME, "--exact", "--nocapture", "--test-threads=1"])
                .env(RACE_CHILD_ENVIRONMENT, "1")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "crash-handler race subprocess failed:\n{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }

        let _observer_lock = crate::crash::test_observer_lock();
        let directory = tempfile::tempdir().unwrap();
        for iteration in 0..64_u32 {
            run_race_iteration(directory.path(), iteration);
        }
    }

    fn run_race_iteration(directory: &Path, iteration: u32) {
        let pending = directory.join(format!("pending-{iteration}.bin"));
        let phase = AtomicU32::new(iteration);
        let observer = WindowsCrashObserver::install(&pending, &phase).unwrap();
        observer.set_phase(iteration + 1);

        TEST_CALLBACK_ENTERED.store(false, Ordering::Release);
        TEST_RELEASE_CALLBACK.store(false, Ordering::Release);
        TEST_UNINSTALL_DRAINING.store(false, Ordering::Release);
        TEST_PAUSE_CALLBACK.store(true, Ordering::Release);
        let callback = thread::spawn(|| {
            let mut record = EXCEPTION_RECORD {
                ExceptionCode: 0xe000_0001_u32 as i32,
                ..Default::default()
            };
            let pointers = EXCEPTION_POINTERS {
                ExceptionRecord: ptr::from_mut(&mut record),
                ContextRecord: ptr::null_mut(),
            };
            // SAFETY: This test supplies a valid exception record for the complete callback.
            unsafe { telemetry_unhandled_filter(ptr::from_ref(&pointers)) }
        });
        let deadline = std::time::Instant::now() + Duration::from_secs(1);
        while !TEST_CALLBACK_ENTERED.load(Ordering::Acquire) && std::time::Instant::now() < deadline
        {
            thread::yield_now();
        }
        assert!(TEST_CALLBACK_ENTERED.load(Ordering::Acquire));

        let uninstall_returned = Arc::new(AtomicBool::new(false));
        let thread_returned = Arc::clone(&uninstall_returned);
        let uninstall = thread::spawn(move || {
            let mut observer = observer;
            observer.uninstall();
            thread_returned.store(true, Ordering::Release);
        });
        let uninstall_deadline = std::time::Instant::now() + Duration::from_secs(1);
        while !TEST_UNINSTALL_DRAINING.load(Ordering::Acquire)
            && std::time::Instant::now() < uninstall_deadline
        {
            thread::yield_now();
        }
        assert!(TEST_UNINSTALL_DRAINING.load(Ordering::Acquire));
        let returned_while_callback_paused = uninstall_returned.load(Ordering::Acquire);
        TEST_RELEASE_CALLBACK.store(true, Ordering::Release);
        assert_eq!(callback.join().unwrap(), EXCEPTION_CONTINUE_SEARCH);
        uninstall.join().unwrap();
        TEST_PAUSE_CALLBACK.store(false, Ordering::Release);
        assert!(!returned_while_callback_paused);
        let encoded = std::fs::read(pending).unwrap();
        assert_eq!(encoded.len(), HANDLER_RECORD_BYTES);
        assert_eq!(
            u32::from_le_bytes(encoded[24..28].try_into().unwrap()),
            iteration + 1
        );
    }
}
