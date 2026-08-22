use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

#[derive(Clone, serde::Serialize)]
pub struct ProcessMetrics {
    pub process_uptime_milliseconds: u64,
    pub cpu_utilization_percent: f32,
    pub resident_memory_bytes: u64,
    pub thread_count: u32,
}

pub struct ProcessMetricCollector {
    system: System,
    pid: Pid,
}

impl ProcessMetricCollector {
    pub fn new() -> Self {
        let pid = Pid::from_u32(std::process::id());
        let mut system = System::new();
        system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&[pid]),
            true,
            ProcessRefreshKind::nothing()
                .with_cpu()
                .with_memory()
                .with_tasks(),
        );
        Self { system, pid }
    }

    pub fn collect(&mut self, uptime_milliseconds: u64) -> ProcessMetrics {
        self.system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&[self.pid]),
            true,
            ProcessRefreshKind::nothing()
                .with_cpu()
                .with_memory()
                .with_tasks(),
        );
        let process = self.system.process(self.pid);
        ProcessMetrics {
            process_uptime_milliseconds: uptime_milliseconds,
            cpu_utilization_percent: process
                .map_or(0.0, sysinfo::Process::cpu_usage)
                .clamp(0.0, 100_000.0),
            resident_memory_bytes: process.map_or(0, sysinfo::Process::memory),
            thread_count: process
                .and_then(sysinfo::Process::tasks)
                .map_or(0, |tasks| tasks.len().try_into().unwrap_or(u32::MAX)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_process_metrics_are_bounded() {
        let metrics = ProcessMetricCollector::new().collect(123);
        assert_eq!(metrics.process_uptime_milliseconds, 123);
        assert!(metrics.cpu_utilization_percent.is_finite());
        assert!(metrics.cpu_utilization_percent >= 0.0);
    }
}
