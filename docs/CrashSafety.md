# Crash Safety

## Controlled path

`ReportCrash` accepts only the fixed sanitized V1 structure. It validates version, enum values, reserved fields, frame count, and fixed module identifiers; exception text cannot be submitted. The call creates a bounded binary spool record and may nonblockingly enqueue its typed representation. It never performs HTTPS.

## Windows observer

When Crash Reports consent is enabled and confined storage opens, V1 prepares one application-owned pending file and installs `SetUnhandledExceptionFilter`. It does not use a vectored/first-chance recorder, attempt recovery, symbolicate, or swallow the fatal exception.

The callback uses atomic process-lifetime state, a fixed stack buffer, `SetFilePointerEx`, `WriteFile`, and `FlushFileBuffers`. The current phase is copied into a process-lifetime atomic rather than retaining a pointer into runtime-owned storage. Callback admission uses a lock-free active-call count: revocation first closes admission, restores the prior filter, and waits at most 250 milliseconds for admitted callbacks before closing the prepared file. If a fatal callback cannot drain within that bound, V1 deliberately retains that one handle until process exit instead of risking a use-after-close. It performs no heap allocation, JSON, HTTPS, DNS, DbgHelp lookup, mutex acquisition, arbitrary logging, or path discovery. It records exception code and current enumerated phase; uptime, frames, and unavailable values are omitted/zero. Arbitrary memory corruption can still prevent successful observation.

The previous top-level filter is retained and invoked. On revocation/shutdown, V1 probes ownership by restoring the previous filter and observing the replaced value; if another component installed a later filter, that later filter is restored rather than clobbered. Windows exposes no race-free ownership token, so simultaneous third-party filter mutation remains an OS-level limitation. A Windows-only subprocess regression repeats a barrier-controlled callback/uninstall race and verifies that both the prepared handle and phase snapshot remain valid until the callback returns.

Non-Windows V1 supports explicit `ReportCrash` but installs no signal handler.

## Spool

Records use a fixed versioned binary format with magic, timestamp, closed fields, bounded phase/frame arrays, and checksum. Scanning is nonrecursive and limited to library-generated names. The supplied directory must already exist, be absolute, canonicalizable, and not itself a symlink/reparse alias; otherwise persistence is disabled with `STORAGE_UNAVAILABLE`.

At most 128 records and 2 MiB are retained for at most seven days; an incoming record is reserved inside both exact limits before it is written and oldest records are evicted. Directory enumeration is complete but streamed with at most 129 owned-file candidates retained in memory, so unrelated clutter cannot hide owned records from retention or purge while memory stays bounded. Recovery fails closed if that maintenance pass cannot complete. Corrupt, truncated, oversized, unsupported, expired, or unowned files are rejected without blocking initialization. A valid Windows pending record is normalized on the next crash-consented launch. Recovered records are never inspected/uploaded under performance-only consent. Revocation disables collection before deleting unsent crash files, including after runtime degradation; deletion receives three bounded passes, reports `STORAGE_UNAVAILABLE` on failure, and retains only the cleanup state needed for retry on a later consent call or the first shutdown transition.

No minidump, source path, symbol path, arbitrary address, or project-derived filename is stored.
