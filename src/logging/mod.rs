mod directory;
mod reader;
mod report;
mod store;

use crate::anomaly::{self, AnomalyKind};
use crate::process::{DockerContext, ProcessSample, ProcessState, heat_score};
use crate::render::SystemSummary;
use crate::thermal::ThermalState;
use serde_json::{Map, Value, json};
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) use reader::{RetainedSample, read_recent_samples, read_retained_samples};
pub(crate) use report::format_timestamp_ms;
pub use report::{print_report, read_report};
pub use store::SessionLog;
pub(crate) use store::{MAX_RETAINED_FILES, MAX_TOTAL_BYTES};

pub const SAMPLE_PERIOD: std::time::Duration = std::time::Duration::from_secs(5);
pub(crate) const FORMAT: &str = "ferret-observation";
pub(crate) const MAX_LINE: usize = 64 * 1024;
const MAX_LOG_PROCESSES: usize = 24;
const MIN_LOG_RSS_BYTES: u64 = 256 * 1024 * 1024;
const MIN_LOG_ACTIVITY_PERCENT: f64 = 0.5;
const MIN_GPU_EMIT_PERCENT: f64 = 0.1;

pub fn default_directory() -> std::io::Result<PathBuf> {
    std::env::var_os("HOME")
        .map(|home| PathBuf::from(home).join("Library/Logs/Ferret"))
        .ok_or_else(|| std::io::Error::other("HOME is unavailable; specify --log-dir"))
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .try_into()
        .unwrap_or(u64::MAX)
}

pub(crate) fn clean(value: &str) -> String {
    value
        .chars()
        .filter(|c| !c.is_control())
        .take(100)
        .collect()
}

fn round1(value: f64) -> Option<f64> {
    value.is_finite().then_some((value * 10.0).round() / 10.0)
}

fn round2(value: f64) -> Option<f64> {
    value.is_finite().then_some((value * 100.0).round() / 100.0)
}

fn is_self_process(p: &ProcessSample) -> bool {
    p.pid == std::process::id() && p.name.eq_ignore_ascii_case("ferret")
}

/// Only diagnostic metrics and short names cross the persistence boundary.
/// Compact encoding omits null/empty/default fields and inert zero-activity rows
/// so the 64 MiB retention window spans multi-day continuous monitoring.
pub fn observation(
    samples: &[ProcessSample],
    docker: &DockerContext,
    thermal: &ThermalState,
    system: &SystemSummary,
) -> Value {
    let safe_samples = samples
        .iter()
        .map(|p| {
            let mut safe = p.clone();
            safe.command = p
                .executable_path
                .as_ref()
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_else(|| p.name.clone());
            safe
        })
        .collect::<Vec<_>>();
    let launch_agents = crate::launch_agents::current_entries();
    let attributions = crate::process::process_attributions(&safe_samples, docker);
    let mut anomaly_by_pid: HashMap<u32, Vec<AnomalyKind>> = HashMap::new();
    let mut source_anomalies: HashMap<String, BTreeSet<&'static str>> = HashMap::new();
    let (mut hot_gpu_count, mut stuck_count, mut orphan_count, mut zombie_count) =
        (0_u64, 0_u64, 0_u64, 0_u64);
    for sample in samples {
        if is_self_process(sample) {
            continue;
        }
        // Match registered LaunchAgents in memory only; never persist command arguments.
        let found = anomaly::detect_process_with_launch_agents(sample, &launch_agents);
        if found.is_empty() {
            continue;
        }
        for &kind in &found {
            match kind {
                AnomalyKind::HotGpu => hot_gpu_count += 1,
                AnomalyKind::StuckCommand => stuck_count += 1,
                AnomalyKind::OrphanWorker => orphan_count += 1,
                AnomalyKind::OsZombie => zombie_count += 1,
            }
            if let Some(attribution) = attributions.get(&sample.pid) {
                source_anomalies
                    .entry(attribution.key.clone())
                    .or_default()
                    .insert(kind.tag());
            }
        }
        anomaly_by_pid.insert(sample.pid, found);
    }
    let sources = crate::process::attribute(&safe_samples, docker)
        .into_iter()
        .take(10)
        .map(|s| {
            let mut obj = Map::new();
            obj.insert("label".into(), json!(clean(&s.label)));
            if let Some(cpu) = round1(s.cpu_percent) {
                obj.insert("cpu_percent".into(), json!(cpu));
            }
            if let Some(gpu) = s
                .gpu_percent
                .filter(|&g| g >= MIN_GPU_EMIT_PERCENT)
                .and_then(round1)
            {
                obj.insert("gpu_percent".into(), json!(gpu));
            }
            if s.memory_bytes > 0 {
                obj.insert("rss_bytes".into(), json!(s.memory_bytes));
            }
            obj.insert("process_count".into(), json!(s.process_count));
            obj.insert("confidence".into(), json!(s.confidence));
            if let Some(set) = source_anomalies.get(&s.key)
                && !set.is_empty()
            {
                let tags: Vec<&'static str> = set.iter().copied().collect();
                obj.insert("anomalies".into(), json!(tags));
            }
            Value::Object(obj)
        })
        .collect::<Vec<_>>();
    let by_pid = samples
        .iter()
        .map(|p| (p.pid, p.start_time_seconds))
        .collect::<HashMap<_, _>>();
    let mut ranked = safe_samples
        .iter()
        .filter(|p| {
            if is_self_process(p) {
                return false;
            }
            let has_io = p.owner_is_current_user
                && p.disk_io.as_ref().is_some_and(|v| {
                    v.read_bytes_per_second > 0.0 || v.written_bytes_per_second > 0.0
                });
            anomaly_by_pid.contains_key(&p.pid)
                || p.cpu_percent >= MIN_LOG_ACTIVITY_PERCENT
                || p.gpu_percent.is_some_and(|g| g >= MIN_LOG_ACTIVITY_PERCENT)
                || p.memory_bytes >= MIN_LOG_RSS_BYTES
                || p.state == ProcessState::Zombie
                || has_io
        })
        .collect::<Vec<_>>();
    ranked.sort_by(|a, b| {
        let a_anomalous = anomaly_by_pid.contains_key(&a.pid);
        let b_anomalous = anomaly_by_pid.contains_key(&b.pid);
        b_anomalous
            .cmp(&a_anomalous)
            .then_with(|| {
                heat_score(b.cpu_percent, b.gpu_percent)
                    .total_cmp(&heat_score(a.cpu_percent, a.gpu_percent))
            })
            .then(b.memory_bytes.cmp(&a.memory_bytes))
            .then(a.pid.cmp(&b.pid))
    });
    let processes = ranked
        .iter()
        .take(MAX_LOG_PROCESSES)
        .map(|p| {
            let mut obj = Map::new();
            obj.insert("pid".into(), json!(p.pid));
            obj.insert("start_time_seconds".into(), json!(p.start_time_seconds));
            if let Some(parent_pid) = p.parent_pid {
                obj.insert("parent_pid".into(), json!(parent_pid));
                if let Some(parent_start) = by_pid.get(&parent_pid) {
                    obj.insert("parent_start_time_seconds".into(), json!(parent_start));
                }
            }
            obj.insert("name".into(), json!(clean(&p.name)));
            if let Some(cpu) = round1(p.cpu_percent).filter(|&v| v > 0.0) {
                obj.insert("cpu_percent".into(), json!(cpu));
            }
            if let Some(gpu) = p
                .gpu_percent
                .filter(|&g| g >= MIN_GPU_EMIT_PERCENT)
                .and_then(round1)
            {
                obj.insert("gpu_percent".into(), json!(gpu));
            }
            if p.memory_bytes > 0 {
                obj.insert("rss_bytes".into(), json!(p.memory_bytes));
            }
            obj.insert("run_time_seconds".into(), json!(p.run_time_seconds));
            if !matches!(p.state, ProcessState::Active | ProcessState::Sleeping) {
                obj.insert("state".into(), json!(p.state.as_str()));
            }
            if let Some(items) = anomaly_by_pid.get(&p.pid)
                && !items.is_empty()
            {
                let tags: Vec<&'static str> = items.iter().map(|kind| kind.tag()).collect();
                obj.insert("anomalies".into(), json!(tags));
            }
            if p.owner_is_current_user
                && let Some(io) = p
                    .disk_io
                    .as_ref()
                    .filter(|v| v.read_bytes_per_second > 0.0 || v.written_bytes_per_second > 0.0)
            {
                obj.insert(
                    "disk_io".into(),
                    json!({
                        "read_bytes_per_second": round1(io.read_bytes_per_second),
                        "written_bytes_per_second": round1(io.written_bytes_per_second),
                    }),
                );
            }
            Value::Object(obj)
        })
        .collect::<Vec<_>>();
    let mut root = Map::new();
    root.insert("timestamp_ms".into(), json!(now_ms()));
    root.insert("thermal".into(), json!(clean(&thermal.label)));
    root.insert(
        "load".into(),
        json!([
            round2(system.load_one),
            round2(system.load_five),
            round2(system.load_fifteen)
        ]),
    );
    root.insert("logical_cores".into(), json!(system.logical_cores));
    if let Some(g) = system.gpu {
        let mut gpu_obj = Map::new();
        if let Some(v) = g.device_utilization_percent.and_then(round1) {
            gpu_obj.insert("device_percent".into(), json!(v));
        }
        if let Some(v) = g.renderer_utilization_percent.and_then(round1) {
            gpu_obj.insert("renderer_percent".into(), json!(v));
        }
        if let Some(v) = g.tiler_utilization_percent.and_then(round1) {
            gpu_obj.insert("tiler_percent".into(), json!(v));
        }
        if let Some(v) = g.in_use_memory_bytes {
            gpu_obj.insert("in_use_bytes".into(), json!(v));
        }
        if let Some(v) = g.allocated_memory_bytes {
            gpu_obj.insert("allocated_bytes".into(), json!(v));
        }
        gpu_obj.insert("source".into(), json!(g.source));
        root.insert("gpu".into(), Value::Object(gpu_obj));
    }
    if hot_gpu_count > 0 || stuck_count > 0 || orphan_count > 0 || zombie_count > 0 {
        let mut counts = Map::new();
        if hot_gpu_count > 0 {
            counts.insert("hot_gpu".into(), json!(hot_gpu_count));
        }
        if stuck_count > 0 {
            counts.insert("stuck".into(), json!(stuck_count));
        }
        if orphan_count > 0 {
            counts.insert("orphan".into(), json!(orphan_count));
        }
        if zombie_count > 0 {
            counts.insert("zombie".into(), json!(zombie_count));
        }
        root.insert("anomaly_counts".into(), Value::Object(counts));
    }
    root.insert("sources".into(), Value::Array(sources));
    let omitted = samples.len().saturating_sub(processes.len());
    root.insert("processes".into(), Value::Array(processes));
    root.insert("total_processes_seen".into(), json!(samples.len()));
    root.insert("omitted_processes".into(), json!(omitted));
    if !docker.containers.is_empty() || docker.sampled_at.is_some() {
        let containers = docker
            .containers
            .iter()
            .take(32)
            .map(|c| {
                json!({
                    "id": c.id,
                    "name": clean(&c.name),
                    "guest_cpu_percent": c.cpu_percent.and_then(round1)
                })
            })
            .collect::<Vec<_>>();
        root.insert(
            "docker".into(),
            json!({
                "observed_at_ms": docker.sampled_at.and_then(|at| at.duration_since(UNIX_EPOCH).ok()).map(|v| v.as_millis() as u64),
                "reading_age_ms": docker.sampled_at.and_then(|at| at.elapsed().ok()).map(|v| v.as_millis() as u64),
                "total_containers_seen": docker.containers.len(),
                "containers": containers,
                "note": "Guest CPU is separate from Mac VM CPU; active Docker CLI context"
            }),
        );
    }
    Value::Object(root)
}
