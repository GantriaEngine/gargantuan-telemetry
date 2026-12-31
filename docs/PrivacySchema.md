# V1 Privacy Schema

V1 has exactly two consent categories: Crash Reports and Performance Snapshots. Both default disabled and authorize only their own schema.

## Common envelope

| Field | Purpose | Bound/source |
| --- | --- | --- |
| `schema_version` | Decoder version | Fixed `1` |
| `event_id` | Per-event deduplication | Random UUID, never reused as identity |
| `launch_id` | One-launch correlation | Trusted bootstrap UUID; not persisted as identity |
| `parent_launch_id` | Optional one-launch parent correlation | Trusted bootstrap UUID |
| `utc_timestamp_milliseconds` | Event ordering | Local UTC clock |
| `component` | Process role | Closed enum |
| `event_type` | Payload discriminator | `crash` or `performance_snapshot` |
| `build` | Version/build/configuration/platform/architecture | Token-bounded bootstrap values plus compile target |
| `payload` | Typed event payload | Schema below |

Bootstrap tokens accept only ASCII alphanumeric characters plus `.`, `_`, `+`, and `-`; path-looking metadata is rejected.

## Crash payload

`crash_kind`, numeric `crash_code`, process uptime, closed current phase, at most 16 closed phase transitions, and at most 32 frames. Each frame is a 16-byte module/build identifier rendered as lowercase hexadecimal plus a module-relative offset. Raw virtual addresses and source/symbol paths are not fallbacks.

## Performance payload

Process uptime, CPU utilization percentage, resident memory bytes, and available thread count. An optional fixed host block contains frame count, average/p50/p95/maximum frame interval in microseconds, slow-frame count, and exactly eight histogram buckets. There are no arbitrary metric names.

## Explicitly absent

The ABI and typed Rust structures have no fields for project/user/account/installation/hardware identity; paths or filenames; script/Instance/Attribute/tag/DataStore contents; logs or exception messages; environment or command line; input/clipboard/screenshots; network/RemoteEvent payloads; tokens; source/symbol names; IP/MAC fields; hardware inventory; or minidumps.

Tests inspect exact serialized keys and aggressive forbidden concepts. This is a regression lock in addition to—not a substitute for—the closed typed model. Adding a serialized field requires an explicit schema and test update.

## Calibration aggregate

The separate calibration opt-in is off by default. There is no V1 event,
common envelope, endpoint, routing key, identifier, dimension, setting,
absolute time, relative time, frame count, source, project, device, driver,
location or free text. Host measurements stay local. The complete
serialized representation has exactly four bytes, in this fixed order.

| Byte | Allowed values | Meaning |
| --- | --- | --- |
| 0 | 1 | Aggregate format version |
| 1 | 0, 1, 2 | Total host mesh application time per MiB, below 1 ms, 1 to below 4 ms, or at least 4 ms |
| 2 | 0, 1, 2 | Mean host submit cost as a fraction of the target frame budget, below 1/64, 1/64 to below 1/16, or at least 1/16 |
| 3 | 0, 1, 2 | Mean completion and presentation wait fraction, below 1/8, 1/8 to below 1/4, or at least 1/4 |

No native structure, padding or extension data is copied. All 27 possible
records have exhaustive byte checks. The host requires a complete window
of simulation-independent rendering samples with healthy pressure signals.
Missing support or inadequate history must produce no submission.

This is a memory-only qualification boundary. Coarse fields reduce
specificity, but an individual report does not establish anonymity.
Collectors and intermediaries could link addresses, timing, connection
metadata and rare combinations. See [RFC 9458](https://www.ietf.org/ietf-ftp/rfc/rfc9458.html#section-1).
No transport has been qualified for these data. This table never invokes
the V1 runtime, storage, event queue or transport. A future transport
would require separate review and explicit permission.
