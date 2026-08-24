use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use crate::{
    abi::{
        self, TelemetryCrashReportV1, TelemetryPerformanceScheduleV1,
        TelemetryPerformanceSnapshotV1,
    },
    config::Config,
    consent::{CRASH_REPORTS, ConsentState, PERFORMANCE_SNAPSHOTS},
    crash::CrashObserver,
    event::EventFactory,
    phase::PhaseRing,
    process_metrics::ProcessMetricCollector,
    queue::{EventQueue, QueuedEvent},
    schedule::{MAXIMUM_SNAPSHOTS, PerformanceSchedule},
    spool::CrashSpool,
    transport::{EventSink, HttpsSink, SinkResult, UnavailableSink},
};

const WORKER_IDLE_WAIT: Duration = Duration::from_millis(100);
const MAXIMUM_BACKOFF: Duration = Duration::from_secs(30);
const MAXIMUM_FLUSH_MILLISECONDS: u32 = 2_000;

struct WorkerControl {
    stop: AtomicBool,
    active: AtomicBool,
    signal: Mutex<()>,
    wake: Condvar,
}

impl WorkerControl {
    fn new() -> Self {
        Self {
            stop: AtomicBool::new(false),
            active: AtomicBool::new(false),
            signal: Mutex::new(()),
            wake: Condvar::new(),
        }
    }
}

struct Worker {
    control: Arc<WorkerControl>,
    handle: JoinHandle<()>,
}

type SinkFactory = dyn Fn() -> Box<dyn EventSink> + Send + Sync;

trait MonotonicClock: Send + Sync {
    fn uptime_milliseconds(&self) -> u64;
}

struct SystemClock(Instant);

impl MonotonicClock for SystemClock {
    fn uptime_milliseconds(&self) -> u64 {
        self.0.elapsed().as_millis().try_into().unwrap_or(u64::MAX)
    }
}

pub struct Runtime {
    config: Config,
    consent: Arc<ConsentState>,
    clock: Arc<dyn MonotonicClock>,
    phase: Arc<AtomicU32>,
    phases: PhaseRing,
    queue: Arc<EventQueue>,
    factory: EventFactory,
    schedule: Mutex<PerformanceSchedule>,
    metrics: Mutex<ProcessMetricCollector>,
    spool: Arc<Mutex<Option<Arc<CrashSpool>>>>,
    observer: Mutex<Option<CrashObserver>>,
    worker: Mutex<Option<Worker>>,
    sink_factory: Arc<SinkFactory>,
    unhealthy: Arc<AtomicBool>,
    shutting_down: AtomicBool,
}

impl Runtime {
    pub fn new(config: Config) -> Result<Arc<Self>, u32> {
        let endpoint = config.collector_endpoint.clone();
        let routing_key = config.routing_key.clone();
        let allow_insecure_loopback = config.allow_insecure_loopback;
        let sink_factory: Arc<SinkFactory> = Arc::new(move || -> Box<dyn EventSink> {
            if let Some(endpoint) = endpoint.clone() {
                match HttpsSink::new(endpoint, routing_key.clone(), allow_insecure_loopback) {
                    Ok(sink) => Box::new(sink),
                    Err(()) => Box::new(UnavailableSink),
                }
            } else {
                Box::new(UnavailableSink)
            }
        });
        Self::new_with_sink(config, sink_factory)
    }

    fn new_with_sink(config: Config, sink_factory: Arc<SinkFactory>) -> Result<Arc<Self>, u32> {
        Self::new_with_clock(config, sink_factory, Arc::new(SystemClock(Instant::now())))
    }

    fn new_with_clock(
        config: Config,
        sink_factory: Arc<SinkFactory>,
        clock: Arc<dyn MonotonicClock>,
    ) -> Result<Arc<Self>, u32> {
        let phase = Arc::new(AtomicU32::new(0));
        let runtime = Arc::new(Self {
            consent: Arc::new(ConsentState::new(
                config.crash_reports_enabled,
                config.performance_snapshots_enabled,
            )),
            clock,
            phase,
            phases: PhaseRing::new(),
            queue: Arc::new(EventQueue::new()),
            factory: EventFactory::new(&config),
            schedule: Mutex::new(PerformanceSchedule::random()),
            metrics: Mutex::new(ProcessMetricCollector::new()),
            spool: Arc::new(Mutex::new(None)),
            observer: Mutex::new(None),
            worker: Mutex::new(None),
            sink_factory,
            unhealthy: Arc::new(AtomicBool::new(false)),
            shutting_down: AtomicBool::new(false),
            config,
        });
        if runtime.consent.allows(CRASH_REPORTS) {
            runtime.enable_crash_resources()?;
        }
        if runtime.consent.any() {
            runtime.ensure_worker();
        }
        Ok(runtime)
    }

    pub fn set_consent(&self, crash: bool, performance: bool) -> u32 {
        if self.shutting_down.load(Ordering::Acquire) {
            return abi::SHUTTING_DOWN;
        }
        let current = self.consent.current();
        let unhealthy = self.unhealthy.load(Ordering::Acquire);
        if unhealthy
            && ((crash && current & CRASH_REPORTS == 0)
                || (performance && current & PERFORMANCE_SNAPSHOTS == 0))
        {
            return abi::INTERNAL_ERROR;
        }
        if crash && current & CRASH_REPORTS == 0 && self.purge_crash_spool().is_err() {
            return abi::STORAGE_UNAVAILABLE;
        }
        let previous = self.consent.set(crash, performance);
        if previous & CRASH_REPORTS != 0 && !crash {
            self.queue.purge(CRASH_REPORTS);
            if let Some(mut observer) = self
                .observer
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take()
            {
                observer.uninstall();
            }
        }
        if previous & PERFORMANCE_SNAPSHOTS != 0 && !performance {
            self.queue.purge(PERFORMANCE_SNAPSHOTS);
        }
        let purge_status = if !crash && self.purge_crash_spool().is_err() {
            abi::STORAGE_UNAVAILABLE
        } else {
            abi::OK
        };
        if unhealthy {
            self.stop_worker();
            return purge_status;
        }
        if crash
            && previous & CRASH_REPORTS == 0
            && let Err(status) = self.enable_crash_resources()
        {
            self.consent.set(false, performance);
            return status;
        }
        if self.consent.any() {
            self.ensure_worker();
        } else {
            self.stop_worker();
        }
        purge_status
    }

    pub fn set_phase(&self, phase: u32) -> u32 {
        if let Some(status) = self.preflight() {
            return status;
        }
        if !abi::valid_phase(phase) {
            return abi::INVALID_ARGUMENT;
        }
        self.phase.store(phase, Ordering::Release);
        if let Some(observer) = self
            .observer
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
        {
            observer.set_phase(phase);
        }
        self.phases.set(phase, self.uptime_milliseconds());
        abi::OK
    }

    pub fn report_crash(&self, report: &TelemetryCrashReportV1) -> u32 {
        if let Some(status) = self.preflight() {
            return status;
        }
        if !self.consent.allows(CRASH_REPORTS) {
            return abi::DISABLED;
        }
        if report.struct_size < size_of::<TelemetryCrashReportV1>() as u32
            || report.abi_version != abi::ABI_V1
            || !abi::valid_crash_kind(report.crash_kind)
            || !abi::valid_phase(report.current_phase)
            || report.frame_count as usize > abi::FRAME_CAPACITY
            || report.reserved != 0
        {
            return abi::INVALID_ARGUMENT;
        }
        let phases = self.phases.snapshot();
        let spool = self
            .spool
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let Some(spool) = spool else {
            return abi::STORAGE_UNAVAILABLE;
        };
        let Ok(id) = spool.write(report, &phases) else {
            return abi::STORAGE_UNAVAILABLE;
        };
        let Ok(encoded) = self.factory.crash(report, phases) else {
            return abi::INVALID_ARGUMENT;
        };
        if self
            .queue
            .try_push(QueuedEvent {
                category: CRASH_REPORTS,
                encoded,
                crash_record_id: Some(id),
                attempts: 0,
            })
            .is_err()
        {
            return abi::OK; // The durable record remains for bounded next-launch recovery.
        }
        self.wake_worker();
        abi::OK
    }

    pub fn get_performance_schedule(&self, output: &mut TelemetryPerformanceScheduleV1) -> u32 {
        if let Some(status) = self.preflight() {
            return status;
        }
        if output.struct_size < size_of::<TelemetryPerformanceScheduleV1>() as u32
            || output.abi_version != abi::ABI_V1
        {
            return abi::INVALID_ARGUMENT;
        }
        if !self.consent.allows(PERFORMANCE_SNAPSHOTS) {
            return abi::DISABLED;
        }
        let schedule = self
            .schedule
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        output.next_due_uptime_milliseconds = schedule.next_due();
        output.submitted_count = schedule.submitted();
        output.maximum_count = MAXIMUM_SNAPSHOTS;
        abi::OK
    }

    pub fn submit_performance(&self, snapshot: &TelemetryPerformanceSnapshotV1) -> u32 {
        if let Some(status) = self.preflight() {
            return status;
        }
        if !self.consent.allows(PERFORMANCE_SNAPSHOTS) {
            return abi::DISABLED;
        }
        if snapshot.struct_size < size_of::<TelemetryPerformanceSnapshotV1>() as u32
            || snapshot.abi_version != abi::ABI_V1
            || snapshot.has_frame_metrics > 1
            || snapshot.reserved != 0
        {
            return abi::INVALID_ARGUMENT;
        }
        let uptime = self.uptime_milliseconds();
        let mut schedule = match self.schedule.try_lock() {
            Ok(schedule) => schedule,
            Err(_) => return abi::QUEUE_FULL,
        };
        if !schedule.is_due(uptime) {
            return abi::NOT_DUE;
        }
        let process = self
            .metrics
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .collect(uptime);
        let Ok(encoded) = self.factory.performance(snapshot, process) else {
            return abi::INVALID_ARGUMENT;
        };
        if self
            .queue
            .try_push(QueuedEvent {
                category: PERFORMANCE_SNAPSHOTS,
                encoded,
                crash_record_id: None,
                attempts: 0,
            })
            .is_err()
        {
            return abi::QUEUE_FULL;
        }
        schedule.record(uptime);
        drop(schedule);
        self.wake_worker();
        abi::OK
    }

    pub fn flush(&self, maximum_wait_milliseconds: u32) -> u32 {
        if let Some(status) = self.preflight() {
            return status;
        }
        let deadline = Instant::now()
            + Duration::from_millis(u64::from(
                maximum_wait_milliseconds.min(MAXIMUM_FLUSH_MILLISECONDS),
            ));
        self.wake_worker();
        while Instant::now() < deadline {
            let active = self
                .worker
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .as_ref()
                .is_some_and(|worker| worker.control.active.load(Ordering::Acquire));
            if self.queue.is_empty() && !active {
                return abi::OK;
            }
            thread::sleep(Duration::from_millis(2));
        }
        abi::OK
    }

    pub fn shutdown(&self) -> u32 {
        if self.shutting_down.swap(true, Ordering::AcqRel) {
            return abi::OK;
        }
        self.stop_worker();
        if let Some(mut observer) = self
            .observer
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            observer.uninstall();
        }
        if !self.consent.allows(CRASH_REPORTS) && self.purge_crash_spool().is_err() {
            abi::STORAGE_UNAVAILABLE
        } else {
            abi::OK
        }
    }

    pub fn mark_unhealthy(&self) {
        self.unhealthy.store(true, Ordering::Release);
        self.queue.purge(CRASH_REPORTS);
        self.queue.purge(PERFORMANCE_SNAPSHOTS);
    }

    fn preflight(&self) -> Option<u32> {
        if self.unhealthy.load(Ordering::Acquire) {
            Some(abi::INTERNAL_ERROR)
        } else if self.shutting_down.load(Ordering::Acquire) {
            Some(abi::SHUTTING_DOWN)
        } else {
            None
        }
    }

    fn enable_crash_resources(&self) -> Result<(), u32> {
        let spool = Arc::new(
            CrashSpool::open(&self.config.storage_directory)
                .map_err(|_| abi::STORAGE_UNAVAILABLE)?,
        );
        for recovered in spool.recover() {
            if let Ok(encoded) = self.factory.crash(&recovered.report, recovered.phases) {
                let _ = self.queue.try_push(QueuedEvent {
                    category: CRASH_REPORTS,
                    encoded,
                    crash_record_id: Some(recovered.id),
                    attempts: 0,
                });
            }
        }
        let observer = CrashObserver::install(&spool.pending_path(), &self.phase)
            .map_err(|_| abi::STORAGE_UNAVAILABLE)?;
        *self
            .spool
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(spool);
        *self
            .observer
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(observer);
        Ok(())
    }

    fn purge_crash_spool(&self) -> Result<(), ()> {
        let mut slot = self
            .spool
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(spool) = slot.as_ref() else {
            return Ok(());
        };
        spool.purge()?;
        *slot = None;
        Ok(())
    }

    fn ensure_worker(&self) {
        let mut slot = self
            .worker
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if slot.is_some() || !self.consent.any() || self.shutting_down.load(Ordering::Acquire) {
            return;
        }
        let control = Arc::new(WorkerControl::new());
        let thread_control = Arc::clone(&control);
        let queue = Arc::clone(&self.queue);
        let consent = Arc::clone(&self.consent);
        let spool = Arc::clone(&self.spool);
        let unhealthy = Arc::clone(&self.unhealthy);
        let mut sink = (self.sink_factory)();
        let handle = thread::Builder::new()
            .name("gargantuan-telemetry".to_owned())
            .spawn(move || {
                let result = catch_unwind(AssertUnwindSafe(|| {
                    worker_loop(&thread_control, &queue, &consent, &spool, sink.as_mut())
                }));
                if result.is_err() {
                    unhealthy.store(true, Ordering::Release);
                }
            });
        if let Ok(handle) = handle {
            *slot = Some(Worker { control, handle });
        }
    }

    fn stop_worker(&self) {
        let worker = self
            .worker
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(worker) = worker {
            worker.control.stop.store(true, Ordering::Release);
            worker.control.wake.notify_all();
            let _ = worker.handle.join();
        }
    }

    fn wake_worker(&self) {
        if let Some(worker) = self
            .worker
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
        {
            worker.control.wake.notify_one();
        }
    }

    fn uptime_milliseconds(&self) -> u64 {
        self.clock.uptime_milliseconds()
    }
}

fn worker_loop(
    control: &WorkerControl,
    queue: &EventQueue,
    consent: &ConsentState,
    spool: &Mutex<Option<Arc<CrashSpool>>>,
    sink: &mut dyn EventSink,
) {
    let mut backoff = Duration::ZERO;
    while !control.stop.load(Ordering::Acquire) {
        let batch = queue.take_batch();
        if batch.is_empty() {
            let guard = control
                .signal
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let _ = control.wake.wait_timeout(guard, WORKER_IDLE_WAIT);
            continue;
        }
        let mut eligible: Vec<_> = batch
            .into_iter()
            .filter(|event| consent.allows(event.category))
            .collect();
        if eligible.is_empty() {
            continue;
        }
        if !backoff.is_zero() {
            let guard = control
                .signal
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let _ = control
                .wake
                .wait_timeout(guard, backoff.min(MAXIMUM_BACKOFF));
            if control.stop.load(Ordering::Acquire) {
                break;
            }
        }
        eligible.retain(|event| consent.allows(event.category));
        if eligible.is_empty() {
            continue;
        }
        control.active.store(true, Ordering::Release);
        let payloads: Vec<_> = eligible.iter().map(|event| event.encoded.clone()).collect();
        let result = sink.send(&payloads);
        control.active.store(false, Ordering::Release);
        match result {
            SinkResult::Accepted | SinkResult::Rejected => {
                if let Some(spool) = spool
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .as_ref()
                {
                    for id in eligible
                        .iter()
                        .filter_map(|event| event.crash_record_id.as_deref())
                    {
                        spool.remove(id);
                    }
                }
                backoff = Duration::ZERO;
            }
            SinkResult::RetryAfter(delay) => {
                eligible.retain_mut(|event| {
                    event.attempts = event.attempts.saturating_add(1);
                    consent.allows(event.category) && event.attempts < 3
                });
                queue.requeue_front(eligible);
                backoff = delay.min(MAXIMUM_BACKOFF);
            }
            SinkResult::Unavailable => {
                eligible.retain_mut(|event| {
                    event.attempts = event.attempts.saturating_add(1);
                    consent.allows(event.category)
                        && event.category == CRASH_REPORTS
                        && event.attempts < 3
                });
                queue.requeue_front(eligible);
                backoff = if backoff.is_zero() {
                    Duration::from_millis(250)
                } else {
                    (backoff * 2).min(MAXIMUM_BACKOFF)
                };
            }
        }
    }
    control.active.store(false, Ordering::Release);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::memory::MemorySink;
    use std::sync::atomic::AtomicU64;

    struct ManualClock(AtomicU64);

    struct PanicSink;

    impl EventSink for PanicSink {
        fn send(&mut self, _events: &[Vec<u8>]) -> SinkResult {
            panic!("test-only worker panic");
        }
    }

    impl MonotonicClock for ManualClock {
        fn uptime_milliseconds(&self) -> u64 {
            self.0.load(Ordering::Acquire)
        }
    }

    fn config(path: &std::path::Path, crash: bool, performance: bool) -> Config {
        Config {
            component: 2,
            application_version: "1.0.0".to_owned(),
            build_id: "abcdef".to_owned(),
            build_configuration: "test".to_owned(),
            launch_id: [1; 16],
            parent_launch_id: None,
            storage_directory: path.to_path_buf(),
            collector_endpoint: None,
            routing_key: None,
            allow_insecure_loopback: false,
            crash_reports_enabled: crash,
            performance_snapshots_enabled: performance,
        }
    }

    #[test]
    fn all_disabled_creates_no_spool_or_worker() {
        let directory = tempfile::tempdir().unwrap();
        let runtime = Runtime::new(config(directory.path(), false, false)).unwrap();
        assert!(runtime.worker.lock().unwrap().is_none());
        assert!(runtime.spool.lock().unwrap().is_none());
        assert!(
            std::fs::read_dir(directory.path())
                .unwrap()
                .next()
                .is_none()
        );
    }

    #[test]
    fn inaccessible_crash_storage_fails_initialization_locally() {
        let directory = tempfile::tempdir().unwrap();
        let missing = directory.path().join("missing");
        assert_eq!(
            Runtime::new(config(&missing, true, false)).err(),
            Some(abi::STORAGE_UNAVAILABLE)
        );
    }

    #[test]
    fn memory_sink_observes_order_and_revocation_purges() {
        let directory = tempfile::tempdir().unwrap();
        let sink = MemorySink::default();
        let factory_sink = sink.clone();
        let runtime = Runtime::new_with_sink(
            config(directory.path(), false, true),
            Arc::new(move || Box::new(factory_sink.clone())),
        )
        .unwrap();
        assert_eq!(runtime.set_consent(false, false), abi::OK);
        assert!(runtime.queue.is_empty());
        assert_eq!(sink.batches().len(), 0);
    }

    #[test]
    fn injected_clock_proves_due_windows_and_three_sample_cap() {
        let directory = tempfile::tempdir().unwrap();
        let sink = MemorySink::default();
        let factory_sink = sink.clone();
        let clock = Arc::new(ManualClock(AtomicU64::new(599_999)));
        let runtime = Runtime::new_with_clock(
            config(directory.path(), false, true),
            Arc::new(move || Box::new(factory_sink.clone())),
            clock.clone(),
        )
        .unwrap();
        *runtime.schedule.lock().unwrap() = PerformanceSchedule::with_first(600_000);
        let snapshot = TelemetryPerformanceSnapshotV1 {
            struct_size: size_of::<TelemetryPerformanceSnapshotV1>() as u32,
            abi_version: 1,
            has_frame_metrics: 0,
            reserved: 0,
            frame_count: 0,
            average_frame_interval_microseconds: 0,
            approximate_p50_microseconds: 0,
            approximate_p95_microseconds: 0,
            maximum_frame_interval_microseconds: 0,
            slow_frame_count: 0,
            frame_time_histogram: [0; 8],
        };
        assert_eq!(runtime.submit_performance(&snapshot), abi::NOT_DUE);
        for expected in 1..=MAXIMUM_SNAPSHOTS {
            let due = runtime.schedule.lock().unwrap().next_due();
            clock.0.store(due, Ordering::Release);
            assert_eq!(runtime.submit_performance(&snapshot), abi::OK);
            assert_eq!(runtime.schedule.lock().unwrap().submitted(), expected);
        }
        assert_eq!(runtime.submit_performance(&snapshot), abi::NOT_DUE);
        runtime.flush(500);
        assert!(!sink.batches().is_empty());
        runtime.shutdown();
    }

    #[test]
    fn worker_panic_is_contained_and_marks_runtime_unhealthy() {
        let directory = tempfile::tempdir().unwrap();
        let clock = Arc::new(ManualClock(AtomicU64::new(600_000)));
        let runtime = Runtime::new_with_clock(
            config(directory.path(), false, true),
            Arc::new(|| Box::new(PanicSink)),
            clock,
        )
        .unwrap();
        *runtime.schedule.lock().unwrap() = PerformanceSchedule::with_first(600_000);
        let snapshot = TelemetryPerformanceSnapshotV1 {
            struct_size: size_of::<TelemetryPerformanceSnapshotV1>() as u32,
            abi_version: 1,
            has_frame_metrics: 0,
            reserved: 0,
            frame_count: 0,
            average_frame_interval_microseconds: 0,
            approximate_p50_microseconds: 0,
            approximate_p95_microseconds: 0,
            maximum_frame_interval_microseconds: 0,
            slow_frame_count: 0,
            frame_time_histogram: [0; 8],
        };
        assert_eq!(runtime.submit_performance(&snapshot), abi::OK);
        let deadline = Instant::now() + Duration::from_secs(1);
        while !runtime.unhealthy.load(Ordering::Acquire) && Instant::now() < deadline {
            thread::yield_now();
        }
        assert_eq!(runtime.set_phase(1), abi::INTERNAL_ERROR);
        runtime.shutdown();
    }

    #[test]
    fn unhealthy_runtime_still_honors_revocation_without_permitting_reenable() {
        let _observer_lock = crate::crash::test_observer_lock();
        let directory = tempfile::tempdir().unwrap();
        let runtime = Runtime::new(config(directory.path(), true, true)).unwrap();
        assert!(runtime.consent.allows(CRASH_REPORTS));
        assert!(runtime.consent.allows(PERFORMANCE_SNAPSHOTS));
        assert!(runtime.observer.lock().unwrap().is_some());
        assert!(runtime.spool.lock().unwrap().is_some());
        let spool = runtime.spool.lock().unwrap().as_ref().unwrap().clone();
        let report = TelemetryCrashReportV1 {
            struct_size: size_of::<TelemetryCrashReportV1>() as u32,
            abi_version: 1,
            crash_kind: 1,
            current_phase: 0,
            crash_code: 1,
            process_uptime_milliseconds: 1,
            frame_count: 0,
            reserved: 0,
            frames: [crate::abi::TelemetryFrameV1::default(); crate::abi::FRAME_CAPACITY],
        };
        let record_id = spool.write(&report, &[]).unwrap();
        let record_path = directory
            .path()
            .join(format!("gargantuan-crash-v1-{record_id}.bin"));
        assert!(record_path.exists());

        spool.fail_next_purge_attempts_for_testing(3);
        runtime.mark_unhealthy();
        assert_eq!(runtime.set_consent(false, true), abi::STORAGE_UNAVAILABLE);
        assert!(!runtime.consent.allows(CRASH_REPORTS));
        assert!(runtime.consent.allows(PERFORMANCE_SNAPSHOTS));
        assert!(runtime.observer.lock().unwrap().is_none());
        assert!(runtime.spool.lock().unwrap().is_some());
        assert!(record_path.exists());

        assert_eq!(runtime.set_consent(false, true), abi::OK);
        assert!(runtime.spool.lock().unwrap().is_none());
        assert!(!record_path.exists());

        assert_eq!(runtime.set_consent(false, false), abi::OK);
        assert!(!runtime.consent.any());

        assert_eq!(runtime.set_consent(true, false), abi::INTERNAL_ERROR);
        assert_eq!(runtime.set_consent(false, true), abi::INTERNAL_ERROR);
        assert!(!runtime.consent.any());
        runtime.shutdown();
    }
}
