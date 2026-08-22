use std::ffi::c_void;

pub const ABI_V1: u32 = 1;
pub const PHASE_HISTORY_CAPACITY: usize = 16;
pub const FRAME_CAPACITY: usize = 32;
pub const HISTOGRAM_BUCKETS: usize = 8;

pub type TelemetryStatus = u32;
pub const OK: TelemetryStatus = 0;
pub const DISABLED: TelemetryStatus = 1;
pub const NOT_INITIALIZED: TelemetryStatus = 2;
pub const ALREADY_INITIALIZED: TelemetryStatus = 3;
pub const INVALID_ARGUMENT: TelemetryStatus = 4;
pub const UNSUPPORTED_ABI: TelemetryStatus = 5;
pub const NOT_DUE: TelemetryStatus = 6;
pub const QUEUE_FULL: TelemetryStatus = 7;
pub const STORAGE_UNAVAILABLE: TelemetryStatus = 8;
#[allow(dead_code)]
pub const NETWORK_UNAVAILABLE: TelemetryStatus = 9;
pub const INTERNAL_ERROR: TelemetryStatus = 10;
pub const SHUTTING_DOWN: TelemetryStatus = 11;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TelemetryUtf8Span {
    pub ptr: *const u8,
    pub length: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TelemetryInitializeV1 {
    pub struct_size: u32,
    pub abi_version: u32,
    pub component: u32,
    pub crash_reports_enabled: u32,
    pub performance_snapshots_enabled: u32,
    pub has_parent_launch_id: u32,
    pub launch_id: [u8; 16],
    pub parent_launch_id: [u8; 16],
    pub application_version: TelemetryUtf8Span,
    pub build_id: TelemetryUtf8Span,
    pub build_configuration: TelemetryUtf8Span,
    pub storage_directory: TelemetryUtf8Span,
    pub collector_endpoint: TelemetryUtf8Span,
    pub routing_key: TelemetryUtf8Span,
    pub allow_insecure_loopback: u32,
    pub reserved: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct TelemetryFrameV1 {
    pub module_identifier: [u8; 16],
    pub module_relative_offset: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TelemetryCrashReportV1 {
    pub struct_size: u32,
    pub abi_version: u32,
    pub crash_kind: u32,
    pub current_phase: u32,
    pub crash_code: u64,
    pub process_uptime_milliseconds: u64,
    pub frame_count: u32,
    pub reserved: u32,
    pub frames: [TelemetryFrameV1; FRAME_CAPACITY],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TelemetryPerformanceSnapshotV1 {
    pub struct_size: u32,
    pub abi_version: u32,
    pub has_frame_metrics: u32,
    pub reserved: u32,
    pub frame_count: u64,
    pub average_frame_interval_microseconds: u64,
    pub approximate_p50_microseconds: u64,
    pub approximate_p95_microseconds: u64,
    pub maximum_frame_interval_microseconds: u64,
    pub slow_frame_count: u64,
    pub frame_time_histogram: [u64; HISTOGRAM_BUCKETS],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TelemetryPerformanceScheduleV1 {
    pub struct_size: u32,
    pub abi_version: u32,
    pub next_due_uptime_milliseconds: u64,
    pub submitted_count: u32,
    pub maximum_count: u32,
}

pub type InitializeFn = unsafe extern "C" fn(*const TelemetryInitializeV1) -> TelemetryStatus;
pub type SetConsentFn = unsafe extern "C" fn(u32, u32) -> TelemetryStatus;
pub type SetPhaseFn = unsafe extern "C" fn(u32) -> TelemetryStatus;
pub type ReportCrashFn = unsafe extern "C" fn(*const TelemetryCrashReportV1) -> TelemetryStatus;
pub type GetPerformanceScheduleFn =
    unsafe extern "C" fn(*mut TelemetryPerformanceScheduleV1) -> TelemetryStatus;
pub type SubmitPerformanceSnapshotFn =
    unsafe extern "C" fn(*const TelemetryPerformanceSnapshotV1) -> TelemetryStatus;
pub type FlushBestEffortFn = unsafe extern "C" fn(u32) -> TelemetryStatus;
pub type ShutdownFn = unsafe extern "C" fn() -> TelemetryStatus;

#[repr(C)]
pub struct TelemetryApiV1 {
    pub struct_size: u32,
    pub abi_version: u32,
    pub initialize: Option<InitializeFn>,
    pub set_consent: Option<SetConsentFn>,
    pub set_phase: Option<SetPhaseFn>,
    pub report_crash: Option<ReportCrashFn>,
    pub get_performance_schedule: Option<GetPerformanceScheduleFn>,
    pub submit_performance_snapshot: Option<SubmitPerformanceSnapshotFn>,
    pub flush_best_effort: Option<FlushBestEffortFn>,
    pub shutdown: Option<ShutdownFn>,
}

const _: () = assert!(size_of::<*const c_void>() == size_of::<Option<InitializeFn>>());

pub fn valid_phase(value: u32) -> bool {
    value <= 11
}

pub fn valid_component(value: u32) -> bool {
    (1..=4).contains(&value)
}

pub fn valid_crash_kind(value: u32) -> bool {
    (1..=3).contains(&value)
}
