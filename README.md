---
status: current
authority: repository
owner: process-integration
implementation_status: standalone-v1
targets:
  - gargantuan
  - gargantuan-studio
  - gargantuan-telemetry
---

# Gargantuan Optional Telemetry Boundary

This repository contains the standalone Gargantuan Telemetry V1 implementation and its normative C ABI. The Rust library, C consumer harness, C# binding/smoke harness, privacy schema, bounded queue/worker, coarse process metrics, HTTPS transport, crash spool, and Windows unhandled-crash observer are implemented here.

Engine and EditorHost have an executable-adjacent V1 adapter in the Engine
repository. See its `devdocs/CurrentArchitecture/TelemetryIntegration.md`.
Consumers own their consent controls. The separate optional calibration
table described in [the ABI](docs/ABI.md#optional-calibration-table) is
an in-memory sink. It has no network delivery. Existing V1 consent never
enables it.

## Build and verify

```text
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-features
cargo build --release
```

The normative contract is [`include/gargantuan_telemetry.h`](include/gargantuan_telemetry.h). See [`docs/ABI.md`](docs/ABI.md), [`docs/PrivacySchema.md`](docs/PrivacySchema.md), [`docs/CrashSafety.md`](docs/CrashSafety.md), and [`docs/Operations.md`](docs/Operations.md).

## 1. Decision

Gargantuan telemetry is an optional process-level native component implemented as an independently replaceable Rust dynamic library behind a versioned C ABI. Engine and Studio discover it only at an application-owned absolute path and fall back to a no-op implementation whenever it is absent or rejects initialization.

Telemetry has no DataModel, project, Luau, EditorHost-protocol, gameplay, persistence, or authentication authority. Consent is category-specific and fail-closed. V1 is restricted to sanitized crash reports and infrequent bounded performance snapshots; it performs no general product analytics.

## 2. Purpose and non-goals

V1 may report only:

1. crash records; and
2. coarse, infrequent performance snapshots.

The facility must be optional, removable, safe to omit from packaged games, explicitly rejectable, independent of project contents, bounded in CPU/memory/disk/network use, usable from the C++ Engine and C# Studio, and replaceable without binding either host to one backend.

It is not an Engine subsystem, gameplay service, Studio authority, analytics framework, profiler, remote-control channel, or execution requirement. Tracy remains the deep local profiler.

## 3. Failure contract

### Host availability fails open

An absent library, invalid image, unsupported ABI, initialization or storage failure, DNS or endpoint failure, full queue, corrupt spool, or recoverable internal error disables telemetry and does not prevent Engine, EditorHost, Studio, or a packaged game from starting or continuing.

```text
Telemetry requested
    -> optional exact-path load
        -> unavailable or rejected
            -> NullTelemetry
            -> normal startup continues
```

There is no normal import-table or static link dependency. Expected failures at every ABI call are contained and permanently degrade that host adapter to no-op when the library is unhealthy. Because the library executes in-process, no design can guarantee survival of arbitrary native memory corruption or malicious replacement code; exact-path discovery, ABI validation, Rust memory safety, bounded inputs, and panic containment reduce that risk without overstating isolation.

### Consent fails closed

No saved preference, first launch, malformed or unsupported preference data, explicit opt-out, or revocation means collect nothing. Unknown consent never becomes enabled consent.

Crash Reports and Performance Snapshots are independent categories and both default to disabled. There is no required or “essential” telemetry exemption.

## 4. Component and ownership

The public component is `gmoddev/gargantuan-telemetry`. It is implemented as a Rust `cdylib` exposing only a C-compatible ABI:

```toml
[lib]
crate-type = ["cdylib"]

[profile.release]
panic = "unwind"
```

Expected filenames are `gargantuan_telemetry.dll`, `libgargantuan_telemetry.so`, and `libgargantuan_telemetry.dylib`. The product-specific Windows name avoids generic-name collisions.

Rust avoids a CLR requirement in Engine and the runtime/GC footprint of Go `c-shared`, offers a straightforward portable C ABI, and reduces memory-safety risk relative to an equivalent new C++ implementation. C++, Go, and Zig remain possible replacement implementations if they honor the ABI.

Telemetry belongs to the process bootstrap layer. Its lifetime is the Studio, Engine, or EditorHost process lifetime—not a DataModel, Engine instance, project, document, or PlaySession. EditorHost may create and destroy Play Engine instances while its process-level telemetry remains alive.

## 5. Dynamic loading and safe discovery

Engine uses `LoadLibraryEx` on Windows or `dlopen` on Unix-like systems. Studio uses `NativeLibrary.TryLoad` and `NativeLibrary.GetExport`. Each host:

1. derives an absolute application-owned library path from its executable/install location;
2. loads only that exact path;
3. resolves `GargantuanTelemetry_GetApi`;
4. validates the requested ABI and returned structure sizes; and
5. otherwise selects `NullTelemetry`.

Never search the current directory, project root, `.gargantuan/`, script directories, `PATH`, or arbitrary plugin locations. Project input must never select native telemetry code. A development override may exist only as an explicit process-level developer setting and must not be accepted from a project.

Deleting the library before launch is supported. Install repair must not restore it solely because it is absent. Packaged games may omit it. V1 does not hot-unload a mapped library; disabling stops collection and transmission, and the next launch does not load it.

## 6. ABI contract

The only required export is:

```c
TelemetryStatus GargantuanTelemetry_GetApi(
    uint32_t RequestedAbi,
    uint32_t ApiStructSize,
    TelemetryApiV1* Api);
```

The additional `ApiStructSize` lets the library bound writes before it can inspect the output structure. Every versioned ABI structure begins with `StructSize` and `AbiVersion`; compatible versions append fields only. The normative header will define calling convention, integer values, ownership, thread-safety, lifetime, nullability, UTF-8 validity, and maximum lengths.

Only fixed-width primitives and bounded pointer/`uint32_t` length UTF-8 byte spans cross the boundary. No C++ classes, standard-library objects, Rust/C# objects, exceptions, engine pointers, DataModel/Instance pointers, callbacks into host runtime state, GPU handles, or filesystem objects cross it. Input memory is borrowed only for the duration of a call, and submitted data is copied before return.

V1 approximately provides:

```text
Initialize
SetConsent
SetPhase
ReportCrash
SubmitPerformanceSnapshot
FlushBestEffort
Shutdown
```

`Initialize` accepts bounded component/build/configuration/platform/architecture metadata, a random launch ID, enabled categories, and an optional parent launch relationship. It does not accept a DataModel, service container, project root, endpoint secret, or general host callback.

All Rust exports call a non-`extern` implementation inside `std::panic::catch_unwind`. Release profiles must not use `panic = "abort"`. A panic returns `TELEMETRY_INTERNAL_ERROR`; it must not unwind across FFI or intentionally abort the host.

## 7. Host adapters

Engine integration belongs privately near executable bootstrap, for example:

```text
src/telemetry/TelemetryBridge.hpp
src/telemetry/TelemetryBridge.cpp
src/telemetry/PerformanceAccumulator.hpp
src/Main.cpp
```

`Main.cpp` owns initialization, phase updates, top-level fatal adaptation, bounded flush, and process shutdown. The DLL is not linked into `gargantuan_core`, and `Engine` does not own endpoint, queue, consent, spool, or library-handle policy.

Studio owns a narrow native wrapper, global persisted consent, top-level managed-failure adaptation, process lifetime, and child launch policy, for example:

```text
Telemetry/TelemetryService.cs
Telemetry/NativeTelemetry.cs
Telemetry/TelemetrySettings.cs
```

Restricted Studio Luau receives no native pointer or network capability. If it authors consent UI, it may call only narrow settings operations for the two categories; it cannot choose DLL paths, endpoints, exports, or arbitrary fields.

## 8. Studio and EditorHost policy propagation

No EditorHost protocol revision is required. Studio may pass category policy and a random per-Studio-launch correlation ID through the child process environment:

```text
GARGANTUAN_TELEMETRY_CRASHES=1
GARGANTUAN_TELEMETRY_PERFORMANCE=1
GARGANTUAN_TELEMETRY_LAUNCH_ID=<random UUID>
```

These variables are policy, not credentials. Engine accepts them as consent only when it is in EditorHost mode with a valid nonempty Studio-generated session token; standalone Engine and packaged games must not treat ambient environment values as positive user consent. Tests and non-Studio launchers use an explicit trusted test/developer policy path.

Studio settings are global application settings, never project data. A packaged game is an independent product and must package an implementation, configure it, and establish its own appropriate consent. Merely using Gargantuan never enables official Gargantuan telemetry.

V1 creates no persistent user, account, hardware, machine, advertising, or installation identifier. A random launch ID may correlate Studio and its EditorHost children and is never persisted as identity. Crash deduplication uses build, normalized modules/offsets, and exception type.

## 9. V1 data policy

The schema is an allowlist. A versioned envelope contains schema version, random event ID, random launch ID, UTC timestamp, component (`studio`, `engine`, or `editor_host`), event type, and bounded build metadata. Payload shape is fixed by event type.

V1 never collects button/feature usage, project names or paths, filenames, Instance names, script source, Attributes/tags, chat/input/keystrokes/mouse positions, network or RemoteEvent payloads, DataStores, tokens, EditorHost session token, account identity, machine name, username, environment contents, clipboard, screenshots, arbitrary logs, or minidumps.

The library receives no project root and does not inspect `.gargantuan/`, scripts, instances, assets, saves, or DataStores. Spool storage is application-owned, never project-relative.

Automated privacy-schema tests reject forbidden fields and require an explicit test/schema change for every newly serialized field. New categories such as usage analytics, compatibility diagnostics, or network quality require separate schema, privacy, bounds, and consent review; Performance consent cannot be reinterpreted as product analytics.

## 10. Crash reporting

Crash reporting is best effort observation, never recovery. It does not swallow, reinterpret, or delay the fatal path to preserve telemetry.

- Studio reports only at its existing top-level boundary and may observe `AppDomain.CurrentDomain.UnhandledException`; caught errors and log entries are not crashes.
- Engine and EditorHost top-level boundaries may submit sanitized controlled-fatal records. Raw `exception.what()` and managed exception messages are excluded because they may contain user data or paths.
- Windows may install a minimal unhandled-exception filter, not a first-chance vectored recorder. It records only when crash consent is enabled, writes a fixed record using crash-safe OS operations, chains/invokes the previously installed filter where applicable, and returns to normal fatal handling. Handler ownership and replacement behavior must be tested and documented.

The handler performs no HTTPS, allocation-heavy JSON, locking, symbolication, or general filesystem work. Initialization preallocates state and prepares a bounded local spool. A `CrashRecordV1` may contain schema version, timestamp, component/build ID, uptime, exception or signal code, instruction module and relative offset, safely available bounded module/offset frames, and a small enumerated phase ring.

The next opted-in launch validates and uploads prior records. V1 stores no minidump; dumps can expose heap, source, credentials, project state, and network data and would require separate consent and retention policy.

Frames use module identifiers and module-relative offsets, never local symbol/source paths. Managed normalization removes filesystem and line metadata. Hosts may set only enumerated phases such as `Startup`, `RuntimeSchemaBootstrap`, `EditorHostLoop`, `ProjectOpen`, `PlaySession`, `EngineLoop`, `Rendering`, `StudioBootstrap`, `StudioUI`, `StudioIPC`, `Shutdown`, and `Unknown`; arbitrary breadcrumb strings are forbidden.

## 11. Performance snapshots

No sample occurs before ten minutes uptime. The first is jittered across roughly 10–15 minutes; later samples occur roughly every 30–45 minutes, with at most three per process session. Short sessions emit none.

The library may gather coarse process uptime, CPU utilization over a sample window, resident/working-set memory, and thread count. Engine may submit frame count, average frame interval, a fixed bounded histogram, approximate p50/p95, maximum interval, and slow-frame count.

Engine updates a host-side fixed-size accumulator per frame with no allocation, lock, FFI, or network activity. FFI occurs only when a snapshot is due. Studio V1 initially supplies process metrics only; managed heap, UI latency, and EditorHost latency are deferred pending separate review.

## 12. Runtime bounds and I/O

Default ceilings are one worker, 64 queued events, 8 KiB per event, approximately 512 KiB queued bytes, 2 MiB total spool, bounded crash-record count, three performance events per session, 16 events per HTTPS batch, and 64 KiB encoded requests.

ABI submissions validate, bounded-copy, try-enqueue, and return. They never synchronously perform DNS, HTTP/TLS, uploads, large writes, or retries. Contended/full queues drop performance events rather than block host threads. Crash records prefer their separate bounded crash-safe spool. Telemetry does not recursively report its own drops.

A single blocking HTTPS worker is sufficient; Tokio is not required. Production uses HTTPS with normal certificate verification and no bypass. Loopback HTTP is developer-only and explicit. Any client ingestion key is routing metadata, not a secret; the server treats every request as attacker-controlled.

Performance data is discarded offline. Crash records may remain for at most seven days within the 2 MiB total bound, with oldest records evicted. Retry and backoff are bounded.

## 13. Revocation and shutdown

Revocation immediately disables new collection, prevents new requests from being scheduled, removes matching in-memory events, and schedules bounded deletion of matching unsent spool records. An HTTPS request already handed to the operating system may complete; the UI/policy must not falsely promise recall of an in-flight or completed upload. When all categories are disabled, the worker exits after cancellation/purge handling and is not restarted.

Normal shutdown may request a strictly bounded best-effort flush. Unsent performance data may be discarded; committed crash records may remain for the next launch. The library remains mapped until process exit.

## 14. Transport and backend independence

The internal shape is `event producer -> bounded queue -> EventSink`. V1 provides `HttpsSink` and a test-only `MemorySink`; no production file fallback exists. Custom builds may use a self-hosted collector, OpenTelemetry/Sentry bridge, local crash database, or enterprise sink while preserving the ABI.

The DLL does not require Gargantuan Node semantics. An official service may later use `gargantuan-node`, but server placement does not alter Engine/Studio integration.

Server responses are limited to success/failure and bounded retry/backoff advice. V1 has no feature flags, commands, code execution, configuration mutation, project/schema configuration, DLL replacement, plugin installation, or automatic download/repair.

EditorHost stdout is a protocol channel. Production telemetry emits no console output. Explicit developer diagnostics are bounded and file-based or host-routed, never stdout.

## 15. Standalone V1 scope

This repository implements the Rust C ABI, consent state, envelope, bounded queue, at most one worker, HTTPS and memory test sinks, bounded crash spool, Windows minimal unhandled crash observer, coarse process metrics, and standalone C/C# contract harnesses.

Future Engine integration includes exact-path loading, process initialization, phase updates, controlled-fatal reporting, optional crash observation, frame accumulation, and EditorHost launch-policy handling without a protocol change. Future Studio integration includes exact-path `NativeLibrary` loading, null fallback, persisted consent, managed fatal reporting, process snapshots, and child policy propagation. None of that host integration is implemented here.

Deferred: minidumps, screenshots, logs, arbitrary/custom events, project statistics, usage analytics, identity, remote configuration/flags, dynamic plugins, DLL download/repair, project/game Luau exposure, telemetry RPC, per-frame FFI, and Tracy uploads.

## 16. Repository structure

```text
Cargo.toml
rust-toolchain.toml
LICENSE
README.md
include/gargantuan_telemetry.h
src/{lib,abi,config,consent,event,queue,spool,process_metrics}.rs
src/crash/{mod,windows}.rs
src/transport/{mod,https}.rs
bindings/csharp/GargantuanTelemetry.Native.cs
tests/
```

The C header is the normative ABI contract. C# layout is generated from or directly conformance-tested against it.

## 17. Required verification

Tests must cover:

- absent, deleted, invalid, unsupported, and initialization-failing libraries;
- all categories disabled producing no load requirement, worker, spool, or network;
- revocation clearing queued/spooled data and stopping new collection;
- fake DLLs in working/project/`.gargantuan/` locations never loading;
- EditorHost stdout remaining protocol-valid when telemetry is disabled, enabled, missing, or failing;
- DNS/timeouts/500/invalid response/full queue/unwritable or corrupt spool/internal error never stalling expected host execution;
- no per-frame allocation or FFI, jitter/frequency ceiling, maximum three samples, and memory bounds;
- controlled C++ and managed fatal records, Windows unhandled record, prior-handler behavior, next-launch recovery, and disabled-consent denial;
- ABI size negotiation, old/new compatible tables, unsupported major versions, invalid pointer/length and UTF-8 rejection;
- the fixed schema allowlist and forbidden-field denial; and
- standalone environment spoofing never establishing consent.

## 18. Architecture invariants

1. Telemetry availability is never required for host availability.
2. No telemetry data is collected without enabled category consent.
3. Telemetry has no DataModel, Instance, project, Luau, gameplay, persistence, or authentication authority.
4. Project input cannot influence native-library discovery.
5. Normal submission never waits on network or slow telemetry work.
6. Queues, payloads, batches, retries, and local storage are bounded.
7. Server responses never modify application behavior beyond telemetry backoff.
8. EditorHost stdout is never a telemetry transport.
9. Expected ABI/library failure degrades permanently to no-op for that process.
10. V1 contains no general usage analytics or persistent user identifier.
11. Removing the binary leaves a valid installation.
12. Packaged games do not inherit official Gargantuan consent.

## 19. Relationship to current Gargantuan architecture

This implementation realizes the standalone side of the planned “Optional crash diagnostics and telemetry” direction in Gargantuan’s future-architecture document. It preserves the current verified boundaries: EditorHost remains the versioned public process boundary, Studio remains a non-authoritative projection, process/platform handles do not cross public boundaries implicitly, and bounded inputs/queues/failure behavior are part of every boundary.

No current Engine, Studio, EditorHost protocol, or Node implementation is changed by this document.
