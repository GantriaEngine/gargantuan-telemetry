# Gargantuan Telemetry ABI V1

`include/gargantuan_telemetry.h` is normative. ABI V1 is `1`; the only required dynamic-library export is `GargantuanTelemetry_GetApi` using the C calling convention. It accepts the requested major ABI, caller buffer size, and a writable API table. A short or null table is rejected, while a larger caller table succeeds and only the V1 prefix is written.

Every versioned structure begins with `StructSize` and `AbiVersion`. Evolution is append-only: existing fields, numeric values, and meanings cannot be reordered or reinterpreted. Inputs are borrowed only for a call; retained values are copied. Strings use pointer plus `uint32_t` byte length and must be bounded valid UTF-8. A null pointer is valid only for an optional zero-length span.

A native ABI cannot prove that an arbitrary non-null address is readable. The caller must provide readable, correctly aligned structures and readable spans for their declared lengths. The library rejects null/length inconsistencies, oversize spans, malformed UTF-8, invalid enums, reserved fields, and incompatible structure versions before semantic use.

## API table

- `Initialize`: process-singleton initialization from trusted bootstrap configuration.
- `SetConsent`: independently enables/revokes Crash Reports and Performance Snapshots.
- `SetPhase`: records one closed numeric phase in a fixed ring.
- `ReportCrash`: validates and persists a sanitized controlled crash record without network I/O.
- `GetPerformanceSchedule`: returns the next due process-uptime point and session count.
- `SubmitPerformanceSnapshot`: independently enforces schedule and queues a typed snapshot.
- `FlushBestEffort`: waits no longer than the caller deadline or the hard two-second cap.
- `Shutdown`: idempotently rejects new work, stops the worker, and restores owned crash state.

All intended concurrent operations are thread-safe. Initialization is single-success; a duplicate returns `ALREADY_INITIALIZED`. V1 does not support reinitialization after `Shutdown` in the same mapped process.

## Status values

| Value | Name | Meaning |
| ---: | --- | --- |
| 0 | `OK` | Operation accepted/completed |
| 1 | `DISABLED` | Relevant consent is disabled |
| 2 | `NOT_INITIALIZED` | No successful initialization |
| 3 | `ALREADY_INITIALIZED` | Process singleton already exists |
| 4 | `INVALID_ARGUMENT` | Bounds, UTF-8, enum, pointer pair, or structure is invalid |
| 5 | `UNSUPPORTED_ABI` | Requested major ABI is unsupported |
| 6 | `NOT_DUE` | Performance schedule rejects an early/excess sample |
| 7 | `QUEUE_FULL` | Nonblocking producer could not accept work |
| 8 | `STORAGE_UNAVAILABLE` | Crash persistence could not be confined/opened |
| 9 | `NETWORK_UNAVAILABLE` | Reserved closed status for transport availability |
| 10 | `INTERNAL_ERROR` | Panic/unhealthy state was contained |
| 11 | `SHUTTING_DOWN` | Collection is no longer accepted |

Invalid caller input and storage/transport failures are operation-local unless they reveal unsafe continuation. A caught panic or worker panic marks the process singleton unhealthy; later collection returns `INTERNAL_ERROR`. No internal Rust error string crosses the ABI.

## Layout proof

Rust unit tests, `tests/native/abi_harness.c`, and the standalone C# smoke project verify sizes, offsets, numeric values, calling convention, export discovery, short/large negotiation, and function pointers. The C and C# consumers use no Gargantuan host headers or assemblies.
