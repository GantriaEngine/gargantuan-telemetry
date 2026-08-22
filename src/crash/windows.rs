use std::{
    fs::OpenOptions,
    os::windows::io::{IntoRawHandle, RawHandle},
    path::Path,
    ptr,
    sync::atomic::{AtomicPtr, AtomicU32, Ordering},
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

static FILE_HANDLE: AtomicPtr<std::ffi::c_void> = AtomicPtr::new(ptr::null_mut());
static PHASE_POINTER: AtomicPtr<AtomicU32> = AtomicPtr::new(ptr::null_mut());
static PREVIOUS: AtomicPtr<std::ffi::c_void> = AtomicPtr::new(ptr::null_mut());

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
        PHASE_POINTER.store(ptr::from_ref(phase).cast_mut(), Ordering::Release);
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
        let previous = ptr_to_filter(PREVIOUS.load(Ordering::Acquire));
        // SAFETY: Swapping the process filter is the Windows ownership probe documented in CrashSafety.md.
        let current = unsafe { SetUnhandledExceptionFilter(previous) };
        if filter_to_ptr(current) != filter_to_ptr(Some(telemetry_unhandled_filter)) {
            // A later owner replaced us; put that handler back rather than clobbering it.
            // SAFETY: `current` was returned by Windows as the currently installed filter.
            unsafe { SetUnhandledExceptionFilter(current) };
        }
        FILE_HANDLE.store(ptr::null_mut(), Ordering::Release);
        PHASE_POINTER.store(ptr::null_mut(), Ordering::Release);
        if let Some(raw) = self.file.take() {
            // SAFETY: This observer uniquely owns the raw handle taken from File.
            unsafe { drop(std::fs::File::from_raw_handle(raw as RawHandle)) };
        }
        self.installed = false;
    }
}

unsafe extern "system" fn telemetry_unhandled_filter(exception: *const EXCEPTION_POINTERS) -> i32 {
    let handle = FILE_HANDLE.load(Ordering::Acquire) as HANDLE;
    if !handle.is_null() && !exception.is_null() {
        // SAFETY: Windows invokes this callback with a valid EXCEPTION_POINTERS for the duration of the call.
        let pointers = unsafe { &*exception };
        if !pointers.ExceptionRecord.is_null() {
            // SAFETY: ExceptionRecord is part of the callback-owned structure.
            let record = unsafe { &*pointers.ExceptionRecord };
            let phase_pointer = PHASE_POINTER.load(Ordering::Acquire);
            let phase = if phase_pointer.is_null() {
                0
            } else {
                // SAFETY: The pointer targets a process-lifetime AtomicU32.
                unsafe { &*phase_pointer }.load(Ordering::Relaxed)
            };
            let encoded = encode_handler_record(phase, u64::from(record.ExceptionCode as u32));
            let mut written = 0;
            // SAFETY: The handle was prepared before installation; encoded is readable for this call.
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
    let previous = ptr_to_filter(PREVIOUS.load(Ordering::Acquire));
    match previous {
        // SAFETY: Windows returned this callback pointer from SetUnhandledExceptionFilter.
        Some(callback) => unsafe { callback(exception) },
        None => EXCEPTION_CONTINUE_SEARCH,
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

use std::os::windows::io::FromRawHandle;
