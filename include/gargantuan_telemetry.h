#ifndef GARGANTUAN_TELEMETRY_H
#define GARGANTUAN_TELEMETRY_H

#include <stddef.h>
#include <stdint.h>

#if defined(_WIN32)
#define GARGANTUAN_TELEMETRY_CALL __cdecl
#if defined(GARGANTUAN_TELEMETRY_BUILD)
#define GARGANTUAN_TELEMETRY_EXPORT __declspec(dllexport)
#else
#define GARGANTUAN_TELEMETRY_EXPORT
#endif
#else
#define GARGANTUAN_TELEMETRY_CALL
#define GARGANTUAN_TELEMETRY_EXPORT __attribute__((visibility("default")))
#endif

#ifdef __cplusplus
extern "C" {
#endif

#define GARGANTUAN_TELEMETRY_ABI_V1 UINT32_C(1)
#define GARGANTUAN_TELEMETRY_PHASE_HISTORY_CAPACITY UINT32_C(16)
#define GARGANTUAN_TELEMETRY_FRAME_CAPACITY UINT32_C(32)
#define GARGANTUAN_TELEMETRY_HISTOGRAM_BUCKETS UINT32_C(8)

typedef uint32_t TelemetryStatus;
#define TELEMETRY_OK UINT32_C(0)
#define TELEMETRY_DISABLED UINT32_C(1)
#define TELEMETRY_NOT_INITIALIZED UINT32_C(2)
#define TELEMETRY_ALREADY_INITIALIZED UINT32_C(3)
#define TELEMETRY_INVALID_ARGUMENT UINT32_C(4)
#define TELEMETRY_UNSUPPORTED_ABI UINT32_C(5)
#define TELEMETRY_NOT_DUE UINT32_C(6)
#define TELEMETRY_QUEUE_FULL UINT32_C(7)
#define TELEMETRY_STORAGE_UNAVAILABLE UINT32_C(8)
#define TELEMETRY_NETWORK_UNAVAILABLE UINT32_C(9)
#define TELEMETRY_INTERNAL_ERROR UINT32_C(10)
#define TELEMETRY_SHUTTING_DOWN UINT32_C(11)

typedef uint32_t TelemetryComponent;
#define TELEMETRY_COMPONENT_STUDIO UINT32_C(1)
#define TELEMETRY_COMPONENT_ENGINE UINT32_C(2)
#define TELEMETRY_COMPONENT_EDITOR_HOST UINT32_C(3)
#define TELEMETRY_COMPONENT_PACKAGED_GAME UINT32_C(4)

typedef uint32_t TelemetryPhase;
#define TELEMETRY_PHASE_UNKNOWN UINT32_C(0)
#define TELEMETRY_PHASE_STARTUP UINT32_C(1)
#define TELEMETRY_PHASE_RUNTIME_SCHEMA_BOOTSTRAP UINT32_C(2)
#define TELEMETRY_PHASE_EDITOR_HOST_LOOP UINT32_C(3)
#define TELEMETRY_PHASE_PROJECT_OPEN UINT32_C(4)
#define TELEMETRY_PHASE_PLAY_SESSION UINT32_C(5)
#define TELEMETRY_PHASE_ENGINE_LOOP UINT32_C(6)
#define TELEMETRY_PHASE_RENDERING UINT32_C(7)
#define TELEMETRY_PHASE_STUDIO_BOOTSTRAP UINT32_C(8)
#define TELEMETRY_PHASE_STUDIO_UI UINT32_C(9)
#define TELEMETRY_PHASE_STUDIO_IPC UINT32_C(10)
#define TELEMETRY_PHASE_SHUTDOWN UINT32_C(11)

typedef uint32_t TelemetryCrashKind;
#define TELEMETRY_CRASH_CONTROLLED_FATAL UINT32_C(1)
#define TELEMETRY_CRASH_NATIVE_UNHANDLED UINT32_C(2)
#define TELEMETRY_CRASH_MANAGED_UNHANDLED UINT32_C(3)

typedef struct TelemetryUtf8Span {
    const uint8_t* Ptr;
    uint32_t Length;
} TelemetryUtf8Span;

typedef struct TelemetryInitializeV1 {
    uint32_t StructSize;
    uint32_t AbiVersion;
    TelemetryComponent Component;
    uint32_t CrashReportsEnabled;
    uint32_t PerformanceSnapshotsEnabled;
    uint32_t HasParentLaunchId;
    uint8_t LaunchId[16];
    uint8_t ParentLaunchId[16];
    TelemetryUtf8Span ApplicationVersion;
    TelemetryUtf8Span BuildId;
    TelemetryUtf8Span BuildConfiguration;
    TelemetryUtf8Span StorageDirectory;
    TelemetryUtf8Span CollectorEndpoint;
    TelemetryUtf8Span RoutingKey;
    uint32_t AllowInsecureLoopback;
    uint32_t Reserved;
} TelemetryInitializeV1;

typedef struct TelemetryFrameV1 {
    uint8_t ModuleIdentifier[16];
    uint64_t ModuleRelativeOffset;
} TelemetryFrameV1;

typedef struct TelemetryCrashReportV1 {
    uint32_t StructSize;
    uint32_t AbiVersion;
    TelemetryCrashKind CrashKind;
    TelemetryPhase CurrentPhase;
    uint64_t CrashCode;
    uint64_t ProcessUptimeMilliseconds;
    uint32_t FrameCount;
    uint32_t Reserved;
    TelemetryFrameV1 Frames[GARGANTUAN_TELEMETRY_FRAME_CAPACITY];
} TelemetryCrashReportV1;

typedef struct TelemetryPerformanceSnapshotV1 {
    uint32_t StructSize;
    uint32_t AbiVersion;
    uint32_t HasFrameMetrics;
    uint32_t Reserved;
    uint64_t FrameCount;
    uint64_t AverageFrameIntervalMicroseconds;
    uint64_t ApproximateP50Microseconds;
    uint64_t ApproximateP95Microseconds;
    uint64_t MaximumFrameIntervalMicroseconds;
    uint64_t SlowFrameCount;
    uint64_t FrameTimeHistogram[GARGANTUAN_TELEMETRY_HISTOGRAM_BUCKETS];
} TelemetryPerformanceSnapshotV1;

typedef struct TelemetryPerformanceScheduleV1 {
    uint32_t StructSize;
    uint32_t AbiVersion;
    uint64_t NextDueUptimeMilliseconds;
    uint32_t SubmittedCount;
    uint32_t MaximumCount;
} TelemetryPerformanceScheduleV1;

typedef TelemetryStatus (GARGANTUAN_TELEMETRY_CALL *TelemetryInitializeFn)(const TelemetryInitializeV1* Initialize);
typedef TelemetryStatus (GARGANTUAN_TELEMETRY_CALL *TelemetrySetConsentFn)(uint32_t CrashReportsEnabled, uint32_t PerformanceSnapshotsEnabled);
typedef TelemetryStatus (GARGANTUAN_TELEMETRY_CALL *TelemetrySetPhaseFn)(TelemetryPhase Phase);
typedef TelemetryStatus (GARGANTUAN_TELEMETRY_CALL *TelemetryReportCrashFn)(const TelemetryCrashReportV1* Report);
typedef TelemetryStatus (GARGANTUAN_TELEMETRY_CALL *TelemetryGetPerformanceScheduleFn)(TelemetryPerformanceScheduleV1* Schedule);
typedef TelemetryStatus (GARGANTUAN_TELEMETRY_CALL *TelemetrySubmitPerformanceSnapshotFn)(const TelemetryPerformanceSnapshotV1* Snapshot);
typedef TelemetryStatus (GARGANTUAN_TELEMETRY_CALL *TelemetryFlushBestEffortFn)(uint32_t MaximumWaitMilliseconds);
typedef TelemetryStatus (GARGANTUAN_TELEMETRY_CALL *TelemetryShutdownFn)(void);

typedef struct TelemetryApiV1 {
    uint32_t StructSize;
    uint32_t AbiVersion;
    TelemetryInitializeFn Initialize;
    TelemetrySetConsentFn SetConsent;
    TelemetrySetPhaseFn SetPhase;
    TelemetryReportCrashFn ReportCrash;
    TelemetryGetPerformanceScheduleFn GetPerformanceSchedule;
    TelemetrySubmitPerformanceSnapshotFn SubmitPerformanceSnapshot;
    TelemetryFlushBestEffortFn FlushBestEffort;
    TelemetryShutdownFn Shutdown;
} TelemetryApiV1;

GARGANTUAN_TELEMETRY_EXPORT TelemetryStatus GARGANTUAN_TELEMETRY_CALL
GargantuanTelemetry_GetApi(uint32_t RequestedAbi, uint32_t ApiStructSize, TelemetryApiV1* Api);

/* Optional, separate from V1 events and initialization. One in-memory aggregate,
   no transport, no spool. Each field is a closed band (0, 1, or 2). */
#define GARGANTUAN_CALIBRATION_ABI_V1 UINT32_C(1)
typedef struct TelemetryCalibrationSampleV1 {
    uint32_t StructSize;
    uint32_t AbiVersion;
    uint32_t UploadCostBand;
    uint32_t SubmitCostBand;
    uint32_t SyncCostBand;
    uint32_t Reserved;
} TelemetryCalibrationSampleV1;

typedef TelemetryStatus (GARGANTUAN_TELEMETRY_CALL *TelemetryCalibrationConsentFn)(uint32_t Enabled);
typedef TelemetryStatus (GARGANTUAN_TELEMETRY_CALL *TelemetryCalibrationSubmitFn)(const TelemetryCalibrationSampleV1* Sample);
typedef struct TelemetryCalibrationApiV1 {
    uint32_t StructSize;
    uint32_t AbiVersion;
    TelemetryCalibrationConsentFn SetConsent;
    TelemetryCalibrationSubmitFn Submit;
} TelemetryCalibrationApiV1;

GARGANTUAN_TELEMETRY_EXPORT TelemetryStatus GARGANTUAN_TELEMETRY_CALL
GargantuanTelemetry_GetCalibrationApi(uint32_t RequestedAbi, uint32_t ApiStructSize, TelemetryCalibrationApiV1* Api);

#ifdef __cplusplus
}
#endif

#endif
