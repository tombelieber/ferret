use std::path::Path;

use crate::launch_agents::LaunchAgentEntry;
use crate::process::{ProcessSample, ProcessState};

pub const HOT_GPU_PERCENT: f64 = 25.0;
pub const STUCK_MIN_RUNTIME_SECONDS: u64 = 60;
pub const STUCK_MIN_CPU_PERCENT: f64 = 50.0;
pub const ORPHAN_MIN_RUNTIME_SECONDS: u64 = 30;
pub const ORPHAN_MIN_CPU_PERCENT: f64 = 5.0;
pub const ORPHAN_MIN_MEMORY_BYTES: u64 = 128 * 1024 * 1024;
pub const ORPHAN_MIN_GPU_PERCENT: f64 = 1.0;

const EPHEMERAL_CLI: &[&str] = &[
    "grep", "egrep", "fgrep", "rg", "ag", "find", "fd", "du", "ls", "tar", "gzip", "bzip2", "xz",
    "zip", "unzip", "rsync", "cp", "mv", "awk", "sed", "sort", "wc", "shasum", "md5", "cksum",
];

const ORPHAN_WORKER_BINARIES: &[&str] = &[
    "node",
    "bun",
    "deno",
    "python",
    "python3",
    "ruby",
    "java",
    "go",
    "cargo",
    "rustc",
    "tsc",
    "esbuild",
    "vite",
    "webpack",
    "playwright",
    "chromium",
    "headless_shell",
    "chromedriver",
    "geckodriver",
    "ffmpeg",
    "grep",
    "rg",
    "find",
    "du",
    "tsx",
    "vitest",
    "jest",
    "pytest",
    "uvicorn",
    "next-server",
    "workerd",
    "wrangler",
    "miniflare",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum AnomalyKind {
    HotGpu,
    StuckCommand,
    OrphanWorker,
    OsZombie,
}

impl AnomalyKind {
    pub const fn tag(self) -> &'static str {
        match self {
            Self::HotGpu => "hot_gpu",
            Self::StuckCommand => "stuck",
            Self::OrphanWorker => "orphan",
            Self::OsZombie => "zombie",
        }
    }

    pub const fn badge(self) -> &'static str {
        match self {
            Self::HotGpu => "HOT GPU",
            Self::StuckCommand => "STUCK",
            Self::OrphanWorker => "ORPHAN",
            Self::OsZombie => "ZOMBIE",
        }
    }

    pub const fn summary(self) -> &'static str {
        match self {
            Self::HotGpu => "Sustained measured GPU activity",
            Self::StuckCommand => "Short-lived CLI running hot past expected duration",
            Self::OrphanWorker => "User dev/worker reparented to PID 1 (launchd)",
            Self::OsZombie => "Exited process waiting for parent to reap (0 CPU/RAM)",
        }
    }
}

/// Privacy-safe process anomaly detector (deterministic, without host LaunchAgent lookup).
pub fn detect_process(sample: &ProcessSample) -> Vec<AnomalyKind> {
    detect_process_with_launch_agents(sample, &[])
}

/// Privacy-safe process anomaly detector that excludes registered macOS LaunchAgents
/// from `OrphanWorker` flags so intentional user services are not falsely marked.
pub fn detect_process_with_launch_agents(
    sample: &ProcessSample,
    launch_agents: &[LaunchAgentEntry],
) -> Vec<AnomalyKind> {
    let mut findings = Vec::new();
    let base = executable_basename(sample);
    let protected_path = is_app_bundle_or_system(sample);

    if sample.state == ProcessState::Zombie {
        findings.push(AnomalyKind::OsZombie);
    }

    if sample
        .gpu_percent
        .is_some_and(|gpu| gpu.is_finite() && gpu >= HOT_GPU_PERCENT)
    {
        findings.push(AnomalyKind::HotGpu);
    }

    if !protected_path
        && EPHEMERAL_CLI.contains(&base.as_str())
        && sample.run_time_seconds >= STUCK_MIN_RUNTIME_SECONDS
        && sample.cpu_percent >= STUCK_MIN_CPU_PERCENT
    {
        findings.push(AnomalyKind::StuckCommand);
    }

    if sample.parent_pid == Some(1)
        && sample.owner_is_current_user
        && !protected_path
        && ORPHAN_WORKER_BINARIES.contains(&base.as_str())
        && sample.run_time_seconds >= ORPHAN_MIN_RUNTIME_SECONDS
        && (sample.cpu_percent >= ORPHAN_MIN_CPU_PERCENT
            || sample.memory_bytes >= ORPHAN_MIN_MEMORY_BYTES
            || sample
                .gpu_percent
                .is_some_and(|gpu| gpu.is_finite() && gpu >= ORPHAN_MIN_GPU_PERCENT))
        && crate::launch_agents::matches_process(launch_agents, sample).is_none()
    {
        findings.push(AnomalyKind::OrphanWorker);
    }

    findings
}

fn executable_basename(sample: &ProcessSample) -> String {
    if let Some(path) = sample.executable_path.as_deref()
        && let Some(name) = path.file_name().and_then(|value| value.to_str())
        && !name.is_empty()
    {
        return name.to_ascii_lowercase();
    }
    sample
        .name
        .trim()
        .rsplit('/')
        .next()
        .unwrap_or(sample.name.trim())
        .to_ascii_lowercase()
}

fn is_app_bundle_or_system(sample: &ProcessSample) -> bool {
    if let Some(path) = sample.executable_path.as_deref() {
        return is_bundle_or_system_path(path);
    }
    let executable = sample
        .command
        .split_whitespace()
        .next()
        .unwrap_or(&sample.command);
    is_bundle_or_system_path(Path::new(executable))
}

fn is_bundle_or_system_path(path: &Path) -> bool {
    let text = path.to_string_lossy();
    text.contains(".app/Contents/")
        || text.starts_with("/System/")
        || text.starts_with("/usr/libexec/")
        || text.starts_with("/usr/sbin/")
        || text.starts_with("/sbin/")
        || text.starts_with("/Library/Apple/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn fixture(name: &str, exe: Option<&str>) -> ProcessSample {
        ProcessSample {
            name: name.to_owned(),
            executable_path: exe.map(PathBuf::from),
            pid: 500,
            start_time_seconds: 1000,
            parent_pid: Some(10),
            owner_uid: Some(501),
            owner_is_current_user: true,
            cpu_percent: 0.0,
            gpu_percent: None,
            memory_bytes: 0,
            disk_io: None,
            command: exe.unwrap_or(name).to_owned(),
            cwd: None,
            run_time_seconds: 120,
            state: ProcessState::Active,
        }
    }

    #[test]
    fn flags_stuck_ephemeral_cli_only_when_hot_past_runtime_threshold() {
        let mut fast = fixture("grep", Some("/usr/bin/grep"));
        fast.cpu_percent = 95.0;
        fast.run_time_seconds = 10;
        assert!(detect_process(&fast).is_empty());

        let mut stuck = fixture("grep", Some("/usr/bin/grep"));
        stuck.cpu_percent = 95.0;
        stuck.run_time_seconds = 90;
        assert_eq!(detect_process(&stuck), vec![AnomalyKind::StuckCommand]);
    }

    #[test]
    fn flags_user_orphan_worker_but_not_apps_system_services_or_foreign_users() {
        let mut orphan_cpu = fixture("node", Some("/opt/homebrew/bin/node"));
        orphan_cpu.parent_pid = Some(1);
        orphan_cpu.cpu_percent = 12.0;
        orphan_cpu.run_time_seconds = 60;
        assert_eq!(detect_process(&orphan_cpu), vec![AnomalyKind::OrphanWorker]);

        let mut orphan_mem = fixture("playwright", Some("/usr/local/bin/playwright"));
        orphan_mem.parent_pid = Some(1);
        orphan_mem.memory_bytes = 256 * 1024 * 1024;
        orphan_mem.run_time_seconds = 45;
        assert_eq!(detect_process(&orphan_mem), vec![AnomalyKind::OrphanWorker]);

        let mut app = fixture(
            "node",
            Some("/Applications/SomeApp.app/Contents/MacOS/node"),
        );
        app.parent_pid = Some(1);
        app.cpu_percent = 50.0;
        assert!(detect_process(&app).is_empty());

        let mut system = fixture("python3", Some("/usr/libexec/python3"));
        system.parent_pid = Some(1);
        system.cpu_percent = 50.0;
        assert!(detect_process(&system).is_empty());

        let mut foreign = fixture("node", Some("/opt/homebrew/bin/node"));
        foreign.parent_pid = Some(1);
        foreign.owner_is_current_user = false;
        foreign.cpu_percent = 50.0;
        assert!(detect_process(&foreign).is_empty());
    }

    #[test]
    fn flags_hot_gpu_and_os_zombies() {
        let mut gpu = fixture(
            "Google Chrome Helper",
            Some("/Applications/Google Chrome.app/Contents/Frameworks/Google Chrome Helper"),
        );
        gpu.gpu_percent = Some(58.0);
        assert_eq!(detect_process(&gpu), vec![AnomalyKind::HotGpu]);

        let mut mild_gpu = gpu.clone();
        mild_gpu.gpu_percent = Some(10.0);
        assert!(detect_process(&mild_gpu).is_empty());

        let mut zombie = fixture("defunct-worker", None);
        zombie.state = ProcessState::Zombie;
        assert_eq!(detect_process(&zombie), vec![AnomalyKind::OsZombie]);
    }

    #[test]
    fn launch_agent_allowlist_exempts_registered_service_but_keeps_real_orphans() {
        let entry = LaunchAgentEntry {
            label: "local.agent-rsi.observer".to_owned(),
            program: None,
            program_arguments: vec![
                "/opt/homebrew/bin/node".to_owned(),
                "/opt/agent-rsi/current/cli.mts".to_owned(),
                "serve".to_owned(),
            ],
        };
        let mut service = fixture("node", Some("/opt/homebrew/bin/node"));
        service.parent_pid = Some(1);
        service.memory_bytes = 200 * 1024 * 1024;
        service.command = "/opt/homebrew/bin/node /opt/agent-rsi/current/cli.mts serve".to_owned();
        assert!(
            detect_process_with_launch_agents(&service, std::slice::from_ref(&entry)).is_empty()
        );

        let mut real_orphan = fixture("node", Some("/opt/homebrew/bin/node"));
        real_orphan.parent_pid = Some(1);
        real_orphan.memory_bytes = 200 * 1024 * 1024;
        real_orphan.command = "/opt/homebrew/bin/node /tmp/leftover-worker.js".to_owned();
        assert_eq!(
            detect_process_with_launch_agents(&real_orphan, &[entry]),
            vec![AnomalyKind::OrphanWorker]
        );
    }
}
