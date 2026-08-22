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
