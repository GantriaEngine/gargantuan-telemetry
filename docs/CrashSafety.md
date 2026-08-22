# Crash Safety

## Controlled path

`ReportCrash` accepts only the fixed sanitized V1 structure. It validates version, enum values, reserved fields, frame count, and fixed module identifiers; exception text cannot be submitted. The call creates a bounded binary spool record and may nonblockingly enqueue its typed representation. It never performs HTTPS.

## Windows observer

When Crash Reports consent is enabled and confined storage opens, V1 prepares one application-owned pending file and installs `SetUnhandledExceptionFilter`. It does not use a vectored/first-chance recorder, attempt recovery, symbolicate, or swallow the fatal exception.

The callback uses atomic process-lifetime state, a fixed stack buffer, `SetFilePointerEx`, `WriteFile`, and `FlushFileBuffers`. It performs no heap allocation, JSON, HTTPS, DNS, DbgHelp lookup, mutex acquisition, arbitrary logging, or path discovery. It records exception code and current enumerated phase; uptime, frames, and unavailable values are omitted/zero. Arbitrary memory corruption can still prevent successful observation.

The previous top-level filter is retained and invoked. On revocation/shutdown, V1 probes ownership by restoring the previous filter and observing the replaced value; if another component installed a later filter, that later filter is restored rather than clobbered. Windows exposes no race-free ownership token, so simultaneous third-party filter mutation remains an OS-level limitation.

Non-Windows V1 supports explicit `ReportCrash` but installs no signal handler.

## Spool

Records use a fixed versioned binary format with magic, timestamp, closed fields, bounded phase/frame arrays, and checksum. Scanning is nonrecursive and limited to library-generated names. The supplied directory must already exist, be absolute, canonicalizable, and not itself a symlink/reparse alias; otherwise persistence is disabled with `STORAGE_UNAVAILABLE`.

At most 128 records and 2 MiB are retained for at most seven days; oldest records are evicted. Corrupt, truncated, oversized, unsupported, expired, or unowned files are rejected without blocking initialization. A valid Windows pending record is normalized on the next crash-consented launch. Recovered records are never inspected/uploaded under performance-only consent, and revocation deletes unsent crash files.

No minidump, source path, symbol path, arbitrary address, or project-derived filename is stored.
