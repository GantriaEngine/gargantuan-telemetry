use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use uuid::Uuid;

use crate::{
    abi::{HISTOGRAM_BUCKETS, TelemetryCrashReportV1, TelemetryPerformanceSnapshotV1},
    config::Config,
    phase::PhaseEntry,
    process_metrics::ProcessMetrics,
};

pub const SCHEMA_VERSION: u32 = 1;
pub const MAX_SERIALIZED_EVENT_BYTES: usize = 8 * 1024;

#[derive(Serialize)]
pub struct TelemetryEnvelopeV1<T: Serialize> {
    schema_version: u32,
    event_id: Uuid,
    launch_id: Uuid,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent_launch_id: Option<Uuid>,
    utc_timestamp_milliseconds: u64,
    component: &'static str,
    event_type: &'static str,
    build: BuildMetadataV1,
    payload: T,
}

#[derive(Clone, Serialize)]
struct BuildMetadataV1 {
    application_version: String,
    build_id: String,
    configuration: String,
    platform: &'static str,
    architecture: &'static str,
}

#[derive(Serialize)]
pub struct CrashEventV1 {
    crash_kind: &'static str,
    crash_code: u64,
    process_uptime_milliseconds: u64,
    current_phase: u32,
    phase_history: Vec<PhaseEntry>,
    frames: Vec<CrashFrameV1>,
}

#[derive(Serialize)]
struct CrashFrameV1 {
    module_identifier: String,
    module_relative_offset: u64,
}

#[derive(Serialize)]
pub struct PerformanceEventV1 {
    process: ProcessMetrics,
    #[serde(skip_serializing_if = "Option::is_none")]
    frame: Option<FrameMetricsV1>,
}

#[derive(Serialize)]
struct FrameMetricsV1 {
    frame_count: u64,
    average_frame_interval_microseconds: u64,
    approximate_p50_microseconds: u64,
    approximate_p95_microseconds: u64,
    maximum_frame_interval_microseconds: u64,
    slow_frame_count: u64,
    frame_time_histogram: [u64; HISTOGRAM_BUCKETS],
}

#[derive(Clone)]
pub struct EventFactory {
    launch_id: Uuid,
    parent_launch_id: Option<Uuid>,
    component: &'static str,
    build: BuildMetadataV1,
}

impl EventFactory {
    pub fn new(config: &Config) -> Self {
        Self {
            launch_id: Uuid::from_bytes(config.launch_id),
            parent_launch_id: config.parent_launch_id.map(Uuid::from_bytes),
            component: component_name(config.component),
            build: BuildMetadataV1 {
                application_version: config.application_version.clone(),
                build_id: config.build_id.clone(),
                configuration: config.build_configuration.clone(),
                platform: std::env::consts::OS,
                architecture: std::env::consts::ARCH,
            },
        }
    }

    pub fn crash(
        &self,
        report: &TelemetryCrashReportV1,
        phases: Vec<PhaseEntry>,
    ) -> Result<Vec<u8>, ()> {
        let frames = report.frames[..report.frame_count as usize]
            .iter()
            .map(|frame| CrashFrameV1 {
                module_identifier: encode_hex(&frame.module_identifier),
                module_relative_offset: frame.module_relative_offset,
            })
            .collect();
        self.encode(
            "crash",
            CrashEventV1 {
                crash_kind: crash_kind_name(report.crash_kind),
                crash_code: report.crash_code,
                process_uptime_milliseconds: report.process_uptime_milliseconds,
                current_phase: report.current_phase,
                phase_history: phases,
                frames,
            },
        )
    }

    pub fn performance(
        &self,
        snapshot: &TelemetryPerformanceSnapshotV1,
        process: ProcessMetrics,
    ) -> Result<Vec<u8>, ()> {
        let frame = (snapshot.has_frame_metrics == 1).then_some(FrameMetricsV1 {
            frame_count: snapshot.frame_count,
            average_frame_interval_microseconds: snapshot.average_frame_interval_microseconds,
            approximate_p50_microseconds: snapshot.approximate_p50_microseconds,
            approximate_p95_microseconds: snapshot.approximate_p95_microseconds,
            maximum_frame_interval_microseconds: snapshot.maximum_frame_interval_microseconds,
            slow_frame_count: snapshot.slow_frame_count,
            frame_time_histogram: snapshot.frame_time_histogram,
        });
        self.encode(
            "performance_snapshot",
            PerformanceEventV1 { process, frame },
        )
    }

    fn encode<T: Serialize>(&self, event_type: &'static str, payload: T) -> Result<Vec<u8>, ()> {
        let envelope = TelemetryEnvelopeV1 {
            schema_version: SCHEMA_VERSION,
            event_id: Uuid::new_v4(),
            launch_id: self.launch_id,
            parent_launch_id: self.parent_launch_id,
            utc_timestamp_milliseconds: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis()
                .try_into()
                .unwrap_or(u64::MAX),
            component: self.component,
            event_type,
            build: self.build.clone(),
            payload,
        };
        let encoded = serde_json::to_vec(&envelope).map_err(|_| ())?;
        (encoded.len() <= MAX_SERIALIZED_EVENT_BYTES)
            .then_some(encoded)
            .ok_or(())
    }
}

fn component_name(component: u32) -> &'static str {
    match component {
        1 => "studio",
        2 => "engine",
        3 => "editor_host",
        4 => "packaged_game",
        _ => "invalid",
    }
}

fn crash_kind_name(kind: u32) -> &'static str {
    match kind {
        1 => "controlled_fatal",
        2 => "native_unhandled",
        3 => "managed_unhandled",
        _ => "invalid",
    }
}

fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        output.push(HEX[(byte >> 4) as usize] as char);
        output.push(HEX[(byte & 0x0f) as usize] as char);
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::abi::{FRAME_CAPACITY, TelemetryFrameV1};

    fn config() -> Config {
        Config {
            component: 2,
            application_version: "1.0.0".to_owned(),
            build_id: "abcdef".to_owned(),
            build_configuration: "release".to_owned(),
            launch_id: [1; 16],
            parent_launch_id: None,
            storage_directory: std::env::temp_dir(),
            collector_endpoint: None,
            routing_key: None,
            allow_insecure_loopback: false,
            crash_reports_enabled: true,
            performance_snapshots_enabled: false,
        }
    }

    #[test]
    fn crash_schema_is_exact_and_forbidden_fields_are_absent() {
        let report = TelemetryCrashReportV1 {
            struct_size: size_of::<TelemetryCrashReportV1>() as u32,
            abi_version: 1,
            crash_kind: 1,
            current_phase: 1,
            crash_code: 42,
            process_uptime_milliseconds: 10,
            frame_count: 0,
            reserved: 0,
            frames: [TelemetryFrameV1::default(); FRAME_CAPACITY],
        };
        let encoded = EventFactory::new(&config()).crash(&report, vec![]).unwrap();
        let value: serde_json::Value = serde_json::from_slice(&encoded).unwrap();
        let top: Vec<_> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            top,
            [
                "build",
                "component",
                "event_id",
                "event_type",
                "launch_id",
                "payload",
                "schema_version",
                "utc_timestamp_milliseconds"
            ]
        );
        let text = String::from_utf8(encoded).unwrap();
        for forbidden in [
            "project_path",
            "project_name",
            "filename",
            "script_source",
            "username",
            "machine_name",
            "account_id",
            "installation_id",
            "hardware_id",
            "token",
            "session_token",
            "command_line",
            "environment",
            "\"log\"",
            "\"message\"",
            "exception_message",
            "minidump",
            "screenshot",
            "clipboard",
            "mouse_position",
        ] {
            assert!(
                !text.contains(forbidden),
                "forbidden schema concept: {forbidden}"
            );
        }
    }
}
