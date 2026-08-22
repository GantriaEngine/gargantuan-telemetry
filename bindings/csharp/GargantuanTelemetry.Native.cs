using System;
using System.Runtime.InteropServices;

namespace GargantuanTelemetry;

public static unsafe class NativeTelemetry
{
    public const uint AbiV1 = 1;
    public const uint Ok = 0;
    public const uint Disabled = 1;
    public const uint AlreadyInitialized = 3;
    public const uint InvalidArgument = 4;
    public const uint UnsupportedAbi = 5;
    public const uint NotDue = 6;

    [StructLayout(LayoutKind.Sequential)]
    public struct Utf8Span
    {
        public byte* Ptr;
        public uint Length;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct InitializeV1
    {
        public uint StructSize;
        public uint AbiVersion;
        public uint Component;
        public uint CrashReportsEnabled;
        public uint PerformanceSnapshotsEnabled;
        public uint HasParentLaunchId;
        public fixed byte LaunchId[16];
        public fixed byte ParentLaunchId[16];
        public Utf8Span ApplicationVersion;
        public Utf8Span BuildId;
        public Utf8Span BuildConfiguration;
        public Utf8Span StorageDirectory;
        public Utf8Span CollectorEndpoint;
        public Utf8Span RoutingKey;
        public uint AllowInsecureLoopback;
        public uint Reserved;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct FrameV1
    {
        public fixed byte ModuleIdentifier[16];
        public ulong ModuleRelativeOffset;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct CrashReportV1
    {
        public uint StructSize;
        public uint AbiVersion;
        public uint CrashKind;
        public uint CurrentPhase;
        public ulong CrashCode;
        public ulong ProcessUptimeMilliseconds;
        public uint FrameCount;
        public uint Reserved;
        public fixed byte Frames[32 * 24];
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct PerformanceSnapshotV1
    {
        public uint StructSize;
        public uint AbiVersion;
        public uint HasFrameMetrics;
        public uint Reserved;
        public ulong FrameCount;
        public ulong AverageFrameIntervalMicroseconds;
        public ulong ApproximateP50Microseconds;
        public ulong ApproximateP95Microseconds;
        public ulong MaximumFrameIntervalMicroseconds;
        public ulong SlowFrameCount;
        public fixed ulong FrameTimeHistogram[8];
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct PerformanceScheduleV1
    {
        public uint StructSize;
        public uint AbiVersion;
        public ulong NextDueUptimeMilliseconds;
        public uint SubmittedCount;
        public uint MaximumCount;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct ApiV1
    {
        public uint StructSize;
        public uint AbiVersion;
        public nint Initialize;
        public nint SetConsent;
        public nint SetPhase;
        public nint ReportCrash;
        public nint GetPerformanceSchedule;
        public nint SubmitPerformanceSnapshot;
        public nint FlushBestEffort;
        public nint Shutdown;
    }

    [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
    public delegate uint GetApiDelegate(uint RequestedAbi, uint ApiStructSize, ApiV1* Api);
    [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
    public delegate uint InitializeDelegate(InitializeV1* Initialize);
    [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
    public delegate uint SetConsentDelegate(uint CrashReportsEnabled, uint PerformanceSnapshotsEnabled);
    [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
    public delegate uint SetPhaseDelegate(uint Phase);
    [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
    public delegate uint ReportCrashDelegate(CrashReportV1* Report);
    [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
    public delegate uint GetPerformanceScheduleDelegate(PerformanceScheduleV1* Schedule);
    [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
    public delegate uint SubmitPerformanceSnapshotDelegate(PerformanceSnapshotV1* Snapshot);
    [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
    public delegate uint FlushBestEffortDelegate(uint MaximumWaitMilliseconds);
    [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
    public delegate uint ShutdownDelegate();

    public static T Bind<T>(nint Pointer) where T : Delegate => Marshal.GetDelegateForFunctionPointer<T>(Pointer);
}
