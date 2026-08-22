using System.Runtime.InteropServices;
using System.Text;
using GargantuanTelemetry;

if (args.Length != 2) throw new ArgumentException("Usage: smoke <library> <absolute-storage-directory>");
if (!Path.IsPathFullyQualified(args[1])) throw new ArgumentException("Storage path must be absolute.");

var Library = NativeLibrary.Load(Path.GetFullPath(args[0]));
try
{
    var Export = NativeLibrary.GetExport(Library, "GargantuanTelemetry_GetApi");
    var GetApi = NativeTelemetry.Bind<NativeTelemetry.GetApiDelegate>(Export);
    unsafe
    {
        Check(sizeof(NativeTelemetry.ApiV1) == 8 + 8 * IntPtr.Size, "API table layout");
        Check(sizeof(NativeTelemetry.InitializeV1) == (IntPtr.Size == 8 ? 160 : 112), "initialize layout");
        Check(sizeof(NativeTelemetry.CrashReportV1) == 808, "crash layout");
        Check(sizeof(NativeTelemetry.PerformanceSnapshotV1) == 128, "performance layout");
        Check(sizeof(NativeTelemetry.PerformanceScheduleV1) == 24, "schedule layout");

        NativeTelemetry.ApiV1 Api = default;
        Check(GetApi(2, (uint)sizeof(NativeTelemetry.ApiV1), &Api) == NativeTelemetry.UnsupportedAbi, "unsupported ABI");
        Check(GetApi(1, 1, &Api) == NativeTelemetry.InvalidArgument, "short API table");
        Check(GetApi(1, (uint)sizeof(NativeTelemetry.ApiV1), &Api) == NativeTelemetry.Ok, "ABI V1 negotiation");
        Check(Api.Initialize != 0 && Api.Shutdown != 0, "function pointers");

        var Initialize = NativeTelemetry.Bind<NativeTelemetry.InitializeDelegate>(Api.Initialize);
        var SetConsent = NativeTelemetry.Bind<NativeTelemetry.SetConsentDelegate>(Api.SetConsent);
        var SetPhase = NativeTelemetry.Bind<NativeTelemetry.SetPhaseDelegate>(Api.SetPhase);
        var GetSchedule = NativeTelemetry.Bind<NativeTelemetry.GetPerformanceScheduleDelegate>(Api.GetPerformanceSchedule);
        var SubmitPerformance = NativeTelemetry.Bind<NativeTelemetry.SubmitPerformanceSnapshotDelegate>(Api.SubmitPerformanceSnapshot);
        var Shutdown = NativeTelemetry.Bind<NativeTelemetry.ShutdownDelegate>(Api.Shutdown);

        var Version = Encoding.UTF8.GetBytes("1.0.0");
        var Build = Encoding.UTF8.GetBytes("csharp-smoke");
        var Configuration = Encoding.UTF8.GetBytes("test");
        var Storage = Encoding.UTF8.GetBytes(Path.GetFullPath(args[1]));
        fixed (byte* VersionPtr = Version)
        fixed (byte* BuildPtr = Build)
        fixed (byte* ConfigurationPtr = Configuration)
        fixed (byte* StoragePtr = Storage)
        {
            NativeTelemetry.InitializeV1 Value = default;
            Value.StructSize = (uint)sizeof(NativeTelemetry.InitializeV1);
            Value.AbiVersion = 1;
            Value.Component = 2;
            for (var Index = 0; Index < 16; ++Index) Value.LaunchId[Index] = 9;
            Value.ApplicationVersion = new() { Ptr = VersionPtr, Length = (uint)Version.Length };
            Value.BuildId = new() { Ptr = BuildPtr, Length = (uint)Build.Length };
            Value.BuildConfiguration = new() { Ptr = ConfigurationPtr, Length = (uint)Configuration.Length };
            Value.StorageDirectory = new() { Ptr = StoragePtr, Length = (uint)Storage.Length };
            Check(Initialize(&Value) == NativeTelemetry.Ok, "initialize");
            Check(Initialize(&Value) == NativeTelemetry.AlreadyInitialized, "duplicate initialize");
        }
        Check(SetPhase(1) == NativeTelemetry.Ok, "phase update");
        Check(SetConsent(0, 1) == NativeTelemetry.Ok, "performance-only consent");
        NativeTelemetry.PerformanceScheduleV1 Schedule = new()
        {
            StructSize = (uint)sizeof(NativeTelemetry.PerformanceScheduleV1),
            AbiVersion = 1,
        };
        Check(GetSchedule(&Schedule) == NativeTelemetry.Ok && Schedule.MaximumCount == 3, "schedule query");
        NativeTelemetry.PerformanceSnapshotV1 Performance = new()
        {
            StructSize = (uint)sizeof(NativeTelemetry.PerformanceSnapshotV1),
            AbiVersion = 1,
        };
        Check(SubmitPerformance(&Performance) == NativeTelemetry.NotDue, "early performance rejection");
        Check(SetConsent(0, 0) == NativeTelemetry.Ok, "revocation");
        Check(Shutdown() == NativeTelemetry.Ok && Shutdown() == NativeTelemetry.Ok, "idempotent shutdown");
    }
}
finally
{
    NativeLibrary.Free(Library);
}

static void Check(bool Condition, string Name)
{
    if (!Condition) throw new InvalidOperationException($"C# ABI smoke failed: {Name}");
}
