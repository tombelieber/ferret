use std::ffi::OsStr;
use std::time::{Duration, Instant};

use sysinfo::{ProcessRefreshKind, ProcessStatus, ProcessesToUpdate, System, UpdateKind};

use crate::gpu::{self, GpuSummary, GpuTracker};
use crate::process::{DiskIoSample, ProcessSample, ProcessState};

pub const MINIMUM_SAMPLE_INTERVAL: Duration = sysinfo::MINIMUM_CPU_UPDATE_INTERVAL;

pub struct ProcessCollector {
    system: System,
    refresh_kind: ProcessRefreshKind,
    last_refresh: Instant,
    current_user_id: Option<u32>,
    gpu_tracker: GpuTracker,
}

impl ProcessCollector {
    pub fn new() -> Self {
        let refresh_kind = ProcessRefreshKind::nothing()
            .with_cpu()
            .with_memory()
            .with_disk_usage()
            .with_user(UpdateKind::OnlyIfNotSet)
            .with_cmd(UpdateKind::OnlyIfNotSet)
            .with_cwd(UpdateKind::OnlyIfNotSet)
            .with_exe(UpdateKind::OnlyIfNotSet);
        let mut system = System::new();
        system.refresh_processes_specifics(ProcessesToUpdate::All, true, refresh_kind);
        let now = Instant::now();
        let current_user_id = sysinfo::get_current_pid()
            .ok()
            .and_then(|pid| system.process(pid))
            .and_then(process_user_id);
        let mut gpu_tracker = GpuTracker::new();
        let identities: Vec<(u32, u64)> = system
            .processes()
            .values()
            .map(|process| (process.pid().as_u32(), process.start_time()))
            .collect();
        gpu_tracker.seed(gpu::collect_snapshot(), &identities, now);
        Self {
            system,
            refresh_kind,
            last_refresh: now,
            current_user_id,
            gpu_tracker,
        }
    }

    pub fn gpu_summary(&self) -> Option<GpuSummary> {
        self.gpu_tracker.latest_summary()
    }

    pub fn sample(&mut self) -> Vec<ProcessSample> {
        let now = Instant::now();
        let elapsed = now.duration_since(self.last_refresh);
        self.system
            .refresh_processes_specifics(ProcessesToUpdate::All, true, self.refresh_kind);
        self.last_refresh = now;
        let identities: Vec<(u32, u64)> = self
            .system
            .processes()
            .values()
            .map(|process| (process.pid().as_u32(), process.start_time()))
            .collect();
        let (_, per_process_gpu) =
            self.gpu_tracker
                .update(gpu::collect_snapshot(), &identities, now);
        let current_user_id = self.current_user_id;
        let foreign_cpu = crate::macos_cpu::collect_foreign_cpu(current_user_id);
        self.system
            .processes()
            .values()
            .map(|process| {
                let command = if process.cmd().is_empty() {
                    process.name().to_string_lossy().into_owned()
                } else {
                    join_os_strings(process.cmd())
                };
                let pid = process.pid().as_u32();
                let start_time_seconds = process.start_time();
                let owner_uid = process_user_id(process);
                let owner_is_current_user = owner_uid.is_some() && owner_uid == current_user_id;
                let mut cpu_percent = f64::from(process.cpu_usage());
                if !owner_is_current_user
                    && cpu_percent <= 0.0
                    && let Some(&(ps_uid, ps_cpu)) = foreign_cpu.get(&pid)
                    && owner_uid.is_none_or(|uid| uid == ps_uid)
                {
                    cpu_percent = ps_cpu;
                }
                let gpu_percent = per_process_gpu
                    .get(&(pid, start_time_seconds))
                    .copied()
                    .filter(|&value| value >= 0.1);
                ProcessSample {
                    name: process.name().to_string_lossy().into_owned(),
                    executable_path: process.exe().map(ToOwned::to_owned),
                    pid,
                    start_time_seconds,
                    parent_pid: process.parent().map(|pid| pid.as_u32()),
                    owner_uid,
                    owner_is_current_user,
                    cpu_percent,
                    gpu_percent,
                    memory_bytes: process.memory(),
                    disk_io: disk_io_sample(process, elapsed),
                    command,
                    cwd: process.cwd().map(ToOwned::to_owned),
                    run_time_seconds: if start_time_seconds == 0 {
                        0
                    } else {
                        process.run_time()
                    },
                    state: map_process_state(process.status()),
                }
            })
            .collect()
    }
}

fn map_process_state(status: ProcessStatus) -> ProcessState {
    match status {
        ProcessStatus::Zombie => ProcessState::Zombie,
        ProcessStatus::Stop | ProcessStatus::Tracing => ProcessState::Stopped,
        ProcessStatus::Run => ProcessState::Active,
        ProcessStatus::Sleep | ProcessStatus::Idle => ProcessState::Sleeping,
        _ => ProcessState::Unknown,
    }
}

#[cfg(unix)]
fn process_user_id(process: &sysinfo::Process) -> Option<u32> {
    process
        .effective_user_id()
        .or_else(|| process.user_id())
        .map(|user_id| **user_id)
}

#[cfg(not(unix))]
fn process_user_id(_: &sysinfo::Process) -> Option<u32> {
    None
}

#[cfg(target_os = "macos")]
fn disk_io_sample(process: &sysinfo::Process, elapsed: Duration) -> Option<DiskIoSample> {
    let elapsed_seconds = elapsed.as_secs_f64();
    if elapsed_seconds <= f64::EPSILON {
        return None;
    }
    let usage = process.disk_usage();
    Some(DiskIoSample {
        read_bytes_delta: usage.read_bytes,
        written_bytes_delta: usage.written_bytes,
        read_bytes_per_second: usage.read_bytes as f64 / elapsed_seconds,
        written_bytes_per_second: usage.written_bytes as f64 / elapsed_seconds,
    })
}

#[cfg(not(target_os = "macos"))]
fn disk_io_sample(_: &sysinfo::Process, _: Duration) -> Option<DiskIoSample> {
    None
}

impl Default for ProcessCollector {
    fn default() -> Self {
        Self::new()
    }
}

fn join_os_strings(values: &[impl AsRef<OsStr>]) -> String {
    values
        .iter()
        .map(|value| value.as_ref().to_string_lossy())
        .collect::<Vec<_>>()
        .join(" ")
}
