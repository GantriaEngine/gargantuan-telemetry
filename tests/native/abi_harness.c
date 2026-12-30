#include "gargantuan_telemetry.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#if defined(_WIN32)
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
typedef HMODULE LibraryHandle;
static LibraryHandle OpenLibrary(const char* Path) { return LoadLibraryA(Path); }
static void* FindSymbol(LibraryHandle Library, const char* Name) {
    return (void*)(uintptr_t)GetProcAddress(Library, Name);
}
static void CloseLibrary(LibraryHandle Library) { FreeLibrary(Library); }
#else
#include <dlfcn.h>
typedef void* LibraryHandle;
static LibraryHandle OpenLibrary(const char* Path) { return dlopen(Path, RTLD_NOW | RTLD_LOCAL); }
static void* FindSymbol(LibraryHandle Library, const char* Name) { return dlsym(Library, Name); }
static void CloseLibrary(LibraryHandle Library) { dlclose(Library); }
#endif

typedef TelemetryStatus (GARGANTUAN_TELEMETRY_CALL *GetApiFn)(uint32_t, uint32_t, TelemetryApiV1*);

#if defined(_WIN32)
__declspec(noreturn) static void ExitFromPreviousFilter(void) {
    ExitProcess(77);
}

static LONG WINAPI PreviousUnhandledFilter(EXCEPTION_POINTERS* Exception) {
    (void)Exception;
    ExitFromPreviousFilter();
}
#endif

#define CHECK(Condition, Text) do { if (!(Condition)) { fprintf(stderr, "ABI harness failed: %s\n", Text); return 1; } } while (0)

static TelemetryUtf8Span Span(const uint8_t* Bytes, size_t Length) {
    TelemetryUtf8Span Value;
    Value.Ptr = Bytes;
    Value.Length = (uint32_t)Length;
    return Value;
}

static TelemetryInitializeV1 BaseInitialize(const char* Storage) {
    static const uint8_t Version[] = "1.0.0";
    static const uint8_t Build[] = "abi-harness";
    static const uint8_t Configuration[] = "test";
    TelemetryInitializeV1 Value;
    memset(&Value, 0, sizeof(Value));
    Value.StructSize = (uint32_t)sizeof(Value);
    Value.AbiVersion = GARGANTUAN_TELEMETRY_ABI_V1;
    Value.Component = TELEMETRY_COMPONENT_ENGINE;
    memset(Value.LaunchId, 7, sizeof(Value.LaunchId));
    Value.ApplicationVersion = Span(Version, sizeof(Version) - 1);
    Value.BuildId = Span(Build, sizeof(Build) - 1);
    Value.BuildConfiguration = Span(Configuration, sizeof(Configuration) - 1);
    Value.StorageDirectory = Span((const uint8_t*)Storage, strlen(Storage));
    Value.CollectorEndpoint = Span(NULL, 0);
    Value.RoutingKey = Span(NULL, 0);
    return Value;
}

int main(int ArgumentCount, char** Arguments) {
    LibraryHandle Library;
    GetApiFn GetApi;
    TelemetryStatus (GARGANTUAN_TELEMETRY_CALL *GetCalibration)(uint32_t, uint32_t, TelemetryCalibrationApiV1*);
    struct {
        TelemetryCalibrationApiV1 Table;
        uint32_t Tail;
    } Calibration;
    TelemetryCalibrationSampleV1 Aggregate = {24, 1, 2, 1, 0, 0};
    uint32_t ShortInput = 4;
    TelemetryApiV1 Api;
    TelemetryInitializeV1 Initialize;
    TelemetryCrashReportV1 Crash;
    TelemetryPerformanceScheduleV1 Schedule;
    TelemetryPerformanceSnapshotV1 Performance;
    uint8_t InvalidUtf8[] = {0xff};
    unsigned char Larger[sizeof(TelemetryApiV1) + 64];
    void* Symbol;

    CHECK(ArgumentCount == 3 || ArgumentCount == 4,
          "usage: harness <library> <absolute-storage-directory> [--crash-probe]");
    CHECK(sizeof(TelemetryStatus) == 4, "status width");
    CHECK(offsetof(TelemetryApiV1, Initialize) == 8, "API function offset");
    CHECK(sizeof(TelemetryApiV1) == 8 + 8 * sizeof(void*), "API table size");
    CHECK(sizeof(TelemetryCrashReportV1) == 808, "crash structure size");
    CHECK(sizeof(TelemetryPerformanceSnapshotV1) == 128, "performance structure size");
    CHECK(sizeof(TelemetryPerformanceScheduleV1) == 24, "schedule structure size");
    CHECK(TELEMETRY_INTERNAL_ERROR == 10 && TELEMETRY_PHASE_SHUTDOWN == 11, "numeric constants");

    Library = OpenLibrary(Arguments[1]);
    CHECK(Library != NULL, "dynamic library load");
    CHECK(sizeof(Aggregate) == 24 && offsetof(TelemetryCalibrationSampleV1, Reserved) == 20,
          "calibration input layout");
    CHECK(sizeof(Calibration.Table) == 8 + 2 * sizeof(void*) &&
          offsetof(TelemetryCalibrationApiV1, Submit) == 8 + sizeof(void*), "calibration table layout");
    Symbol = FindSymbol(Library, "GargantuanTelemetry_GetCalibrationApi");
    CHECK(Symbol != NULL && sizeof(Symbol) == sizeof(GetCalibration), "independent calibration export");
    memcpy(&GetCalibration, &Symbol, sizeof(GetCalibration));
    memset(&Calibration, 0, sizeof(Calibration));
    Calibration.Tail = 0xbaddecaf;
    CHECK(GetCalibration(2, (uint32_t)sizeof(Calibration), &Calibration.Table) == TELEMETRY_UNSUPPORTED_ABI,
          "wrong calibration ABI");
    CHECK(GetCalibration(1, 1, &Calibration.Table) == TELEMETRY_INVALID_ARGUMENT, "short calibration API table");
    CHECK(GetCalibration(1, (uint32_t)sizeof(Calibration), NULL) == TELEMETRY_INVALID_ARGUMENT, "null calibration table");
    CHECK(GetCalibration(1, (uint32_t)sizeof(Calibration), &Calibration.Table) == TELEMETRY_OK,
          "calibration API without V1");
    CHECK(Calibration.Tail == 0xbaddecaf && Calibration.Table.StructSize == sizeof(Calibration.Table) &&
          Calibration.Table.AbiVersion == 1 && Calibration.Table.SetConsent && Calibration.Table.Submit,
          "calibration API prefix only");
    CHECK(Calibration.Table.Submit(&Aggregate) == TELEMETRY_DISABLED, "no default calibration consent");
    Symbol = FindSymbol(Library, "GargantuanTelemetry_GetApi");
    CHECK(Symbol != NULL && sizeof(Symbol) == sizeof(GetApi), "exact discovery export");
    memcpy(&GetApi, &Symbol, sizeof(GetApi));
    memset(&Api, 0, sizeof(Api));
    CHECK(GetApi(2, (uint32_t)sizeof(Api), &Api) == TELEMETRY_UNSUPPORTED_ABI, "unsupported ABI");
    CHECK(GetApi(1, 1, &Api) == TELEMETRY_INVALID_ARGUMENT, "short API table");
    CHECK(GetApi(1, (uint32_t)sizeof(Api), NULL) == TELEMETRY_INVALID_ARGUMENT, "null API table");
    memset(Larger, 0xa5, sizeof(Larger));
    CHECK(GetApi(1, (uint32_t)sizeof(Larger), (TelemetryApiV1*)Larger) == TELEMETRY_OK, "larger compatible table");
    memcpy(&Api, Larger, sizeof(Api));
    CHECK(Api.StructSize == sizeof(Api) && Api.AbiVersion == 1, "returned API header");
    CHECK(Api.Initialize && Api.SetConsent && Api.SetPhase && Api.ReportCrash && Api.GetPerformanceSchedule &&
          Api.SubmitPerformanceSnapshot && Api.FlushBestEffort && Api.Shutdown, "required function pointers");

#if defined(_WIN32)
    if (ArgumentCount == 4 && strcmp(Arguments[3], "--crash-probe") == 0) {
        SetUnhandledExceptionFilter(PreviousUnhandledFilter);
        Initialize = BaseInitialize(Arguments[2]);
        Initialize.CrashReportsEnabled = 1;
        CHECK(Api.Initialize(&Initialize) == TELEMETRY_OK, "crash-probe initialization");
        CHECK(Api.SetPhase(TELEMETRY_PHASE_ENGINE_LOOP) == TELEMETRY_OK, "crash-probe phase");
        RaiseException(0xe0000001u, EXCEPTION_NONCONTINUABLE, 0, NULL);
        return 2;
    }
#else
    CHECK(ArgumentCount == 3, "automatic crash probe is Windows-only");
#endif

    CHECK(Api.Initialize(NULL) == TELEMETRY_INVALID_ARGUMENT, "null initialize");
    Initialize = BaseInitialize(Arguments[2]);
    Initialize.ApplicationVersion = Span(NULL, 1);
    CHECK(Api.Initialize(&Initialize) == TELEMETRY_INVALID_ARGUMENT, "invalid null/length pair");
    Initialize = BaseInitialize(Arguments[2]);
    Initialize.ApplicationVersion = Span(InvalidUtf8, 1);
    Initialize.ApplicationVersion.Length = UINT32_MAX;
    CHECK(Api.Initialize(&Initialize) == TELEMETRY_INVALID_ARGUMENT, "oversized span rejected before read");
    Initialize = BaseInitialize(Arguments[2]);
    Initialize.ApplicationVersion = Span(InvalidUtf8, sizeof(InvalidUtf8));
    CHECK(Api.Initialize(&Initialize) == TELEMETRY_INVALID_ARGUMENT, "invalid UTF-8");
    Initialize = BaseInitialize(Arguments[2]);
    CHECK(Api.Initialize(&Initialize) == TELEMETRY_OK, "disabled initialization");
    CHECK(Api.Initialize(&Initialize) == TELEMETRY_ALREADY_INITIALIZED, "duplicate initialization");
    CHECK(Api.SetPhase(99) == TELEMETRY_INVALID_ARGUMENT, "invalid phase");
    CHECK(Api.SetPhase(TELEMETRY_PHASE_STARTUP) == TELEMETRY_OK, "phase update");
    CHECK(Api.ReportCrash(NULL) == TELEMETRY_INVALID_ARGUMENT, "null crash");

    memset(&Crash, 0, sizeof(Crash));
    Crash.StructSize = (uint32_t)sizeof(Crash);
    Crash.AbiVersion = 1;
    Crash.CrashKind = TELEMETRY_CRASH_CONTROLLED_FATAL;
    Crash.CurrentPhase = TELEMETRY_PHASE_STARTUP;
    Crash.CrashCode = 42;
    CHECK(Api.ReportCrash(&Crash) == TELEMETRY_DISABLED, "crash consent denied");
#if defined(_WIN32)
    SetUnhandledExceptionFilter(PreviousUnhandledFilter);
#endif
    CHECK(Api.SetConsent(1, 0) == TELEMETRY_OK, "enable crash consent");
    CHECK(Api.ReportCrash(&Crash) == TELEMETRY_OK, "controlled crash submission");
    CHECK(Api.SetConsent(0, 1) == TELEMETRY_OK, "independent consent transition");
#if defined(_WIN32)
    {
        LPTOP_LEVEL_EXCEPTION_FILTER Restored = SetUnhandledExceptionFilter(NULL);
        CHECK(Restored == PreviousUnhandledFilter, "previous crash handler restoration");
        SetUnhandledExceptionFilter(Restored);
    }
#endif

    memset(&Schedule, 0, sizeof(Schedule));
    Schedule.StructSize = (uint32_t)sizeof(Schedule);
    Schedule.AbiVersion = 1;
    CHECK(Api.GetPerformanceSchedule(&Schedule) == TELEMETRY_OK, "performance schedule");
    CHECK(Schedule.NextDueUptimeMilliseconds >= 10u * 60u * 1000u &&
          Schedule.NextDueUptimeMilliseconds <= 15u * 60u * 1000u, "first performance window");
    memset(&Performance, 0, sizeof(Performance));
    Performance.StructSize = (uint32_t)sizeof(Performance);
    Performance.AbiVersion = 1;
    CHECK(Api.SubmitPerformanceSnapshot(&Performance) == TELEMETRY_NOT_DUE, "early performance rejection");
    CHECK(Calibration.Table.Submit(&Aggregate) == TELEMETRY_DISABLED, "performance consent stays separate");
    CHECK(Calibration.Table.SetConsent(2) == TELEMETRY_INVALID_ARGUMENT, "invalid calibration consent");
    CHECK(Calibration.Table.SetConsent(1) == TELEMETRY_OK, "explicit calibration opt-in");
    CHECK(Calibration.Table.Submit(NULL) == TELEMETRY_INVALID_ARGUMENT, "null aggregate");
    CHECK(Calibration.Table.Submit((const TelemetryCalibrationSampleV1*)&ShortInput) == TELEMETRY_INVALID_ARGUMENT,
          "short aggregate");
    Aggregate.Reserved = 1;
    CHECK(Calibration.Table.Submit(&Aggregate) == TELEMETRY_INVALID_ARGUMENT, "reserved denied");
    Aggregate.Reserved = 0;
    Aggregate.SyncCostBand = 3;
    CHECK(Calibration.Table.Submit(&Aggregate) == TELEMETRY_INVALID_ARGUMENT, "unknown bucket denied");
    Aggregate.SyncCostBand = 0;
    CHECK(Calibration.Table.Submit(&Aggregate) == TELEMETRY_OK, "in-memory aggregate");
    CHECK(Calibration.Table.Submit(&Aggregate) == TELEMETRY_NOT_DUE, "single aggregate limit");
    CHECK(Calibration.Table.SetConsent(0) == TELEMETRY_OK && Calibration.Table.Submit(&Aggregate) == TELEMETRY_DISABLED,
          "calibration revocation");
    CHECK(Calibration.Table.SetConsent(1) == TELEMETRY_DISABLED, "no restart after revocation");
    CHECK(Api.GetPerformanceSchedule(&Schedule) == TELEMETRY_OK, "other categories stay active");
    CHECK(Api.FlushBestEffort(1) == TELEMETRY_OK, "bounded flush");
    CHECK(Api.SetConsent(0, 0) == TELEMETRY_OK, "full revocation");
    CHECK(Api.Shutdown() == TELEMETRY_OK, "shutdown");
    CHECK(Api.Shutdown() == TELEMETRY_OK, "repeated shutdown");
    CloseLibrary(Library);
    return 0;
}
