use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use uuid::Uuid;

use crate::{
    abi::{FRAME_CAPACITY, PHASE_HISTORY_CAPACITY, TelemetryCrashReportV1, TelemetryFrameV1},
    phase::PhaseEntry,
};

const MAGIC: &[u8; 8] = b"GTLCRS1\0";
const RECORD_VERSION: u32 = 1;
const MAXIMUM_SPOOL_BYTES: u64 = 2 * 1024 * 1024;
const MAXIMUM_RECORDS: usize = 128;
const MAXIMUM_PURGE_ATTEMPTS: usize = 3;
const RETENTION: Duration = Duration::from_secs(7 * 24 * 60 * 60);
const FILE_PREFIX: &str = "gargantuan-crash-v1-";
const FILE_SUFFIX: &str = ".bin";

#[derive(Clone)]
pub struct RecoveredCrash {
    pub id: String,
    pub report: TelemetryCrashReportV1,
    pub phases: Vec<PhaseEntry>,
}

pub struct CrashSpool {
    root: PathBuf,
    #[cfg(test)]
    purge_failures: std::sync::atomic::AtomicUsize,
}

impl CrashSpool {
    pub fn open(root: &Path) -> Result<Self, ()> {
        let metadata = fs::symlink_metadata(root).map_err(|_| ())?;
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            return Err(());
        }
        let canonical = fs::canonicalize(root).map_err(|_| ())?;
        if !canonical.is_absolute() {
            return Err(());
        }
        Ok(Self {
            root: canonical,
            #[cfg(test)]
            purge_failures: std::sync::atomic::AtomicUsize::new(0),
        })
    }

    pub fn write(
        &self,
        report: &TelemetryCrashReportV1,
        phases: &[PhaseEntry],
    ) -> Result<String, ()> {
        let encoded = encode_record(report, phases, now_milliseconds());
        self.maintain(encoded.len() as u64)?;
        let id = Uuid::new_v4().simple().to_string();
        let path = self.path_for(&id);
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|_| ())?;
        file.write_all(&encoded).map_err(|_| ())?;
        file.sync_data().map_err(|_| ())?;
        Ok(id)
    }

    pub fn recover(&self) -> Vec<RecoveredCrash> {
        self.normalize_pending();
        if self.maintain(0).is_err() {
            return Vec::new();
        }
        self.owned_files()
            .into_iter()
            .take(MAXIMUM_RECORDS)
            .filter_map(|path| {
                let id = id_from_path(&path)?;
                let mut bytes = Vec::new();
                let parsed = File::open(&path)
                    .and_then(|mut file| {
                        Read::by_ref(&mut file)
                            .take(16 * 1024)
                            .read_to_end(&mut bytes)
                    })
                    .ok()
                    .and_then(|_| decode_record(&bytes).ok());
                match parsed {
                    Some((report, phases, timestamp)) if !expired(timestamp) => {
                        Some(RecoveredCrash { id, report, phases })
                    }
                    _ => {
                        let _ = fs::remove_file(path);
                        None
                    }
                }
            })
            .collect()
    }

    pub fn remove(&self, id: &str) {
        if valid_id(id) {
            let _ = fs::remove_file(self.path_for(id));
        }
    }

    pub fn purge(&self) -> Result<(), ()> {
        for _ in 0..MAXIMUM_PURGE_ATTEMPTS {
            if self.purge_once().is_ok() {
                return Ok(());
            }
        }
        Err(())
    }

    fn purge_once(&self) -> Result<(), ()> {
        #[cfg(test)]
        if self
            .purge_failures
            .fetch_update(
                std::sync::atomic::Ordering::AcqRel,
                std::sync::atomic::Ordering::Acquire,
                |remaining| (remaining > 0).then(|| remaining - 1),
            )
            .is_ok()
        {
            return Err(());
        }
        let entries = fs::read_dir(&self.root).map_err(|_| ())?;
        let mut failed = false;
        for entry in entries {
            let Ok(entry) = entry else {
                failed = true;
                continue;
            };
            let path = entry.path();
            if id_from_path(&path).is_some() && fs::remove_file(path).is_err() {
                failed = true;
            }
        }
        if let Err(error) = fs::remove_file(self.pending_path())
            && error.kind() != std::io::ErrorKind::NotFound
        {
            failed = true;
        }
        if failed { Err(()) } else { Ok(()) }
    }

    pub fn pending_path(&self) -> PathBuf {
        self.root.join("gargantuan-crash-v1-pending.bin")
    }

    fn normalize_pending(&self) {
        let path = self.pending_path();
        let mut bytes = Vec::new();
        let decoded = File::open(&path)
            .and_then(|mut file| {
                Read::by_ref(&mut file)
                    .take(16 * 1024)
                    .read_to_end(&mut bytes)
            })
            .ok()
            .and_then(|_| decode_record(&bytes).ok());
        if let Some((report, phases, timestamp)) = decoded {
            let effective_timestamp = if timestamp == 0 {
                fs::metadata(&path)
                    .and_then(|metadata| metadata.modified())
                    .ok()
                    .and_then(|modified| modified.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |duration| {
                        duration.as_millis().try_into().unwrap_or(u64::MAX)
                    })
            } else {
                timestamp
            };
            if !expired(effective_timestamp) {
                let _ = self.write(&report, &phases);
            }
        }
        let _ = fs::remove_file(path);
    }

    fn maintain(&self, incoming_bytes: u64) -> Result<(), ()> {
        if incoming_bytes > MAXIMUM_SPOOL_BYTES {
            return Err(());
        }
        let maximum_existing_records =
            MAXIMUM_RECORDS.saturating_sub(usize::from(incoming_bytes > 0));
        let maximum_existing_bytes = MAXIMUM_SPOOL_BYTES - incoming_bytes;
        let entries = fs::read_dir(&self.root).map_err(|_| ())?;
        let now = SystemTime::now();
        let mut files = Vec::with_capacity(maximum_existing_records.saturating_add(1));
        let mut total = 0_u64;
        for entry in entries {
            let path = entry.map_err(|_| ())?.path();
            if id_from_path(&path).is_none() {
                continue;
            }
            let metadata = fs::symlink_metadata(&path).map_err(|_| ())?;
            if !metadata.file_type().is_file() || metadata.file_type().is_symlink() {
                fs::remove_file(path).map_err(|_| ())?;
                continue;
            }
            let modified = metadata.modified().unwrap_or(UNIX_EPOCH);
            if now.duration_since(modified).unwrap_or_default() > RETENTION {
                fs::remove_file(path).map_err(|_| ())?;
                continue;
            }
            total = total.checked_add(metadata.len()).ok_or(())?;
            files.push((path, modified, metadata.len()));
            files.sort_by(|left, right| left.1.cmp(&right.1).then_with(|| left.0.cmp(&right.0)));
            while files.len() > maximum_existing_records || total > maximum_existing_bytes {
                let (path, _, length) = files.remove(0);
                fs::remove_file(path).map_err(|_| ())?;
                total = total.saturating_sub(length);
            }
        }
        Ok(())
    }

    #[cfg(test)]
    pub fn fail_next_purge_attempts_for_testing(&self, count: usize) {
        self.purge_failures
            .store(count, std::sync::atomic::Ordering::Release);
    }

    fn owned_files(&self) -> Vec<PathBuf> {
        let Ok(entries) = fs::read_dir(&self.root) else {
            return Vec::new();
        };
        entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| id_from_path(path).is_some())
            .collect()
    }

    fn path_for(&self, id: &str) -> PathBuf {
        self.root.join(format!("{FILE_PREFIX}{id}{FILE_SUFFIX}"))
    }
}

pub fn encode_record(
    report: &TelemetryCrashReportV1,
    phases: &[PhaseEntry],
    timestamp: u64,
) -> Vec<u8> {
    let phase_count = phases.len().min(PHASE_HISTORY_CAPACITY);
    let frame_count = (report.frame_count as usize).min(FRAME_CAPACITY);
    let mut output = Vec::with_capacity(1024);
    output.extend_from_slice(MAGIC);
    put_u32(&mut output, RECORD_VERSION);
    put_u64(&mut output, timestamp);
    put_u32(&mut output, report.crash_kind);
    put_u32(&mut output, report.current_phase);
    put_u64(&mut output, report.crash_code);
    put_u64(&mut output, report.process_uptime_milliseconds);
    put_u32(&mut output, phase_count as u32);
    put_u32(&mut output, frame_count as u32);
    for phase in phases.iter().take(phase_count) {
        put_u32(&mut output, phase.phase);
        put_u64(&mut output, phase.uptime_milliseconds);
    }
    for frame in report.frames.iter().take(frame_count) {
        output.extend_from_slice(&frame.module_identifier);
        put_u64(&mut output, frame.module_relative_offset);
    }
    let checksum = checksum(&output);
    put_u32(&mut output, checksum);
    output
}

fn decode_record(bytes: &[u8]) -> Result<(TelemetryCrashReportV1, Vec<PhaseEntry>, u64), ()> {
    if bytes.len() < 52 || bytes.get(..8) != Some(MAGIC) {
        return Err(());
    }
    let (content, encoded_checksum) = bytes.split_at(bytes.len() - 4);
    if checksum(content) != u32::from_le_bytes(encoded_checksum.try_into().map_err(|_| ())?) {
        return Err(());
    }
    let mut cursor = 8;
    if take_u32(content, &mut cursor)? != RECORD_VERSION {
        return Err(());
    }
    let timestamp = take_u64(content, &mut cursor)?;
    let crash_kind = take_u32(content, &mut cursor)?;
    let current_phase = take_u32(content, &mut cursor)?;
    let crash_code = take_u64(content, &mut cursor)?;
    let process_uptime_milliseconds = take_u64(content, &mut cursor)?;
    let phase_count = take_u32(content, &mut cursor)? as usize;
    let frame_count = take_u32(content, &mut cursor)? as usize;
    if phase_count > PHASE_HISTORY_CAPACITY || frame_count > FRAME_CAPACITY {
        return Err(());
    }
    let mut phases = Vec::with_capacity(phase_count);
    for _ in 0..phase_count {
        phases.push(PhaseEntry {
            phase: take_u32(content, &mut cursor)?,
            uptime_milliseconds: take_u64(content, &mut cursor)?,
        });
    }
    let mut frames = [TelemetryFrameV1::default(); FRAME_CAPACITY];
    for frame in frames.iter_mut().take(frame_count) {
        frame
            .module_identifier
            .copy_from_slice(take_bytes(content, &mut cursor, 16)?);
        frame.module_relative_offset = take_u64(content, &mut cursor)?;
    }
    if cursor != content.len() {
        return Err(());
    }
    Ok((
        TelemetryCrashReportV1 {
            struct_size: size_of::<TelemetryCrashReportV1>() as u32,
            abi_version: 1,
            crash_kind,
            current_phase,
            crash_code,
            process_uptime_milliseconds,
            frame_count: frame_count as u32,
            reserved: 0,
            frames,
        },
        phases,
        timestamp,
    ))
}

fn put_u32(output: &mut Vec<u8>, value: u32) {
    output.extend_from_slice(&value.to_le_bytes());
}
fn put_u64(output: &mut Vec<u8>, value: u64) {
    output.extend_from_slice(&value.to_le_bytes());
}

fn take_bytes<'a>(bytes: &'a [u8], cursor: &mut usize, count: usize) -> Result<&'a [u8], ()> {
    let end = cursor.checked_add(count).ok_or(())?;
    let value = bytes.get(*cursor..end).ok_or(())?;
    *cursor = end;
    Ok(value)
}

fn take_u32(bytes: &[u8], cursor: &mut usize) -> Result<u32, ()> {
    Ok(u32::from_le_bytes(
        take_bytes(bytes, cursor, 4)?.try_into().map_err(|_| ())?,
    ))
}

fn take_u64(bytes: &[u8], cursor: &mut usize) -> Result<u64, ()> {
    Ok(u64::from_le_bytes(
        take_bytes(bytes, cursor, 8)?.try_into().map_err(|_| ())?,
    ))
}

fn checksum(bytes: &[u8]) -> u32 {
    let mut value = 0x811c_9dc5_u32;
    for byte in bytes {
        value ^= u32::from(*byte);
        value = value.wrapping_mul(0x0100_0193);
    }
    value
}

fn now_milliseconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .try_into()
        .unwrap_or(u64::MAX)
}

fn expired(timestamp: u64) -> bool {
    now_milliseconds().saturating_sub(timestamp) > RETENTION.as_millis() as u64
}

fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn id_from_path(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    let id = name.strip_prefix(FILE_PREFIX)?.strip_suffix(FILE_SUFFIX)?;
    valid_id(id).then(|| id.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn actual_owned_files(root: &Path) -> Vec<PathBuf> {
        fs::read_dir(root)
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| id_from_path(path).is_some())
            .collect()
    }

    fn report() -> TelemetryCrashReportV1 {
        TelemetryCrashReportV1 {
            struct_size: size_of::<TelemetryCrashReportV1>() as u32,
            abi_version: 1,
            crash_kind: 1,
            current_phase: 2,
            crash_code: 99,
            process_uptime_milliseconds: 1234,
            frame_count: 1,
            reserved: 0,
            frames: {
                let mut frames = [TelemetryFrameV1::default(); FRAME_CAPACITY];
                frames[0] = TelemetryFrameV1 {
                    module_identifier: [7; 16],
                    module_relative_offset: 55,
                };
                frames
            },
        }
    }

    #[test]
    fn fixed_record_round_trips_and_rejects_corruption() {
        let encoded = encode_record(
            &report(),
            &[PhaseEntry {
                phase: 2,
                uptime_milliseconds: 12,
            }],
            now_milliseconds(),
        );
        let (decoded, phases, _) = decode_record(&encoded).unwrap();
        assert_eq!(decoded.crash_code, 99);
        assert_eq!(decoded.frames[0].module_relative_offset, 55);
        assert_eq!(phases.len(), 1);
        let mut corrupt = encoded;
        corrupt[20] ^= 1;
        assert!(decode_record(&corrupt).is_err());
        assert!(decode_record(&corrupt[..12]).is_err());
    }

    #[test]
    fn spool_is_nonrecursive_and_owned() {
        let directory = tempfile::tempdir().unwrap();
        let spool = CrashSpool::open(directory.path()).unwrap();
        let id = spool.write(&report(), &[]).unwrap();
        assert_eq!(spool.recover().len(), 1);
        spool.remove(&id);
        assert!(spool.recover().is_empty());
    }

    #[test]
    fn expired_unsupported_and_truncated_records_are_removed() {
        let directory = tempfile::tempdir().unwrap();
        let spool = CrashSpool::open(directory.path()).unwrap();
        let expired_id = "11111111111111111111111111111111";
        let expired = encode_record(&report(), &[], 1);
        fs::write(spool.path_for(expired_id), expired).unwrap();

        let unsupported_id = "22222222222222222222222222222222";
        let mut unsupported = encode_record(&report(), &[], now_milliseconds());
        unsupported[8..12].copy_from_slice(&2_u32.to_le_bytes());
        let length = unsupported.len();
        let replacement = checksum(&unsupported[..length - 4]).to_le_bytes();
        unsupported[length - 4..].copy_from_slice(&replacement);
        fs::write(spool.path_for(unsupported_id), unsupported).unwrap();

        let truncated_id = "33333333333333333333333333333333";
        fs::write(spool.path_for(truncated_id), b"GTLCRS1").unwrap();
        assert!(spool.recover().is_empty());
        assert!(spool.owned_files().is_empty());
    }

    #[test]
    fn record_count_is_bounded_with_oldest_eviction() {
        let directory = tempfile::tempdir().unwrap();
        let spool = CrashSpool::open(directory.path()).unwrap();
        for _ in 0..(MAXIMUM_RECORDS + 8) {
            spool.write(&report(), &[]).unwrap();
        }
        assert!(actual_owned_files(directory.path()).len() <= MAXIMUM_RECORDS);
    }

    #[test]
    fn unrelated_directory_clutter_cannot_hide_owned_files_from_purge() {
        let directory = tempfile::tempdir().unwrap();
        let spool = CrashSpool::open(directory.path()).unwrap();
        for index in 0..(MAXIMUM_RECORDS + 256) {
            fs::write(
                directory
                    .path()
                    .join(format!("0000-unrelated-{index:04}.tmp")),
                b"x",
            )
            .unwrap();
        }
        let owned = spool.path_for("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        fs::write(&owned, encode_record(&report(), &[], now_milliseconds())).unwrap();

        spool.purge().unwrap();

        assert!(!owned.exists());
        assert!(directory.path().join("0000-unrelated-0000.tmp").exists());
    }

    #[test]
    fn incoming_record_is_included_in_the_exact_byte_bound() {
        let directory = tempfile::tempdir().unwrap();
        let spool = CrashSpool::open(directory.path()).unwrap();
        let incoming = encode_record(&report(), &[], now_milliseconds());
        let existing_length = MAXIMUM_SPOOL_BYTES - incoming.len() as u64 + 1;
        fs::write(
            spool.path_for("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"),
            vec![0_u8; existing_length as usize],
        )
        .unwrap();

        spool.write(&report(), &[]).unwrap();

        let total: u64 = actual_owned_files(directory.path())
            .iter()
            .map(|path| fs::metadata(path).unwrap().len())
            .sum();
        assert!(total <= MAXIMUM_SPOOL_BYTES, "spool uses {total} bytes");
    }

    #[test]
    fn owned_name_flood_is_reduced_to_the_record_bound_despite_clutter() {
        let directory = tempfile::tempdir().unwrap();
        let spool = CrashSpool::open(directory.path()).unwrap();
        for index in 0..(MAXIMUM_RECORDS + 256) {
            fs::write(
                directory
                    .path()
                    .join(format!("0000-unrelated-{index:04}.tmp")),
                b"x",
            )
            .unwrap();
        }
        for index in 0..(MAXIMUM_RECORDS + 32) {
            fs::write(spool.path_for(&format!("{index:032x}")), b"x").unwrap();
        }

        spool.write(&report(), &[]).unwrap();

        assert!(actual_owned_files(directory.path()).len() <= MAXIMUM_RECORDS);
    }
}
