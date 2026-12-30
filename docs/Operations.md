# V1 Operations

## Bounds

| Resource | Hard limit |
| --- | ---: |
| Worker threads | 1 |
| Queued events | 64 |
| Serialized event | 8 KiB |
| Queued bytes | 512 KiB |
| Events per batch | 16 |
| Encoded HTTP request | 64 KiB |
| Response body read | 1 KiB |
| Crash spool | 2 MiB total including an incoming record / 128 records / 7 days |
| Performance events | 3 per process launch |
| Flush wait | caller deadline capped at 2 seconds |

Producer calls validate, typed-encode/copy, try-lock/try-enqueue, and return. Queue contention or pressure never waits for the worker. Crash persistence is the explicit exception: controlled fatal reporting performs one bounded local record write before returning.

## Worker and transport

An enabled category creates at most one named blocking worker; all-disabled initialization creates none. The worker batches typed JSON and owns HTTPS, recovered crash delivery, bounded retry/backoff, and successful/rejected crash-file removal. There is no async runtime.

The production sink accepts HTTPS only, uses rustls certificate verification, disables redirects and ambient proxy discovery, has a five-second global request timeout, bounded headers/body, no cookies, and no credential logging. The optional `developer-http` build feature permits only explicitly requested numeric loopback HTTP. It never silently downgrades.

2xx accepts only an empty 204 or the closed response `{ "accepted": true|false }`; unknown response fields are rejected. 4xx rejects a batch except 429, whose numeric `Retry-After` is capped at 30 seconds. 5xx/connection/TLS/DNS failures use deterministic exponential backoff from 250 milliseconds capped at 30 seconds. Each queued crash batch gets at most three in-process attempts before its durable record is left for a later launch. Performance data is discarded on network unavailability and all retries are bounded. Shutdown/revocation wakes backoff waits. Responses cannot carry application configuration or commands.

## Scheduling and metrics

The first due uptime is OS-randomly jittered over 10–15 minutes. Later points are jittered 30–45 minutes after accepted submission, with a three-event cap. `SubmitPerformanceSnapshot` enforces this even if a host ignores `GetPerformanceSchedule`; early calls have no collection or network effect.

Only current-process CPU percentage, resident memory, available thread count, and uptime are collected. The host block is fixed and optional. No persistent identity or system hardware inventory is queried.

## Consent and lifecycle

Categories are independent atomic bits. Enabling Crash Reports opens/recovers confined storage and installs the Windows observer; enabling Performance Snapshots does neither. Revocation immediately stops new category collection, purges its queue, restores/purges crash state when applicable, and stops the worker when neither category remains. Durable crash deletion makes at most three passes per call. If any owned entry cannot be enumerated or removed, revocation remains effective, retained cleanup state is retried by a later consent call or the first shutdown transition, and the call reports `STORAGE_UNAVAILABLE` rather than silently claiming deletion. A runtime already marked unhealthy still accepts each category's monotonic consent reduction independently and performs the same durable crash purge; it rejects any attempt to add a category while degraded. A request already handed to the OS may finish; completed/in-flight uploads cannot be recalled.

Shutdown is thread-safe and idempotent. It rejects new collection, interrupts the worker/backoff, joins the single worker (bounded by the transport timeout when already in-flight), restores observer state, and leaves the dynamic library mapped. V1 is a one-initialization lifecycle per mapped process.

## Independent calibration opt-in

The [calibration table](ABI.md#optional-calibration-table) owns one
process-local atomic word. It performs zero I/O, creates no workers,
allocates no queue and has no timers, retries or flush operation.
One successful offer exhausts the session allowance. Shutdown and reset
require an explicit calibration revocation by the host. Omit the library
or the export to run offline calibration alone. Startup, gameplay and
the two V1 categories must remain available if this extension is absent.
Only build with `--features calibration-test-sink` in isolated tests.
Production and test builds both lack a calibration network path.
