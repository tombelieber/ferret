use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::memory;
use crate::process_classify::{
    ai_agent_name, developer_runtime, executable_label, is_browser, is_dev_server,
    is_developer_tooling, is_docker, is_ferret, is_system_executable, is_test_automation,
    macos_user_application, native_build_tool,
};

const MINIMUM_CPU_CANDIDATE_PERCENT: f64 = 0.5;
const MINIMUM_GPU_CANDIDATE_PERCENT: f64 = 1.0;
const MINIMUM_MEMORY_CANDIDATE_BYTES: u64 = 256 * 1024 * 1024;

/// Coarse OS process lifecycle state mapped from platform telemetry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProcessState {
    #[default]
    Active,
    Sleeping,
    Stopped,
    Zombie,
    Unknown,
}

impl ProcessState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Sleeping => "sleeping",
            Self::Stopped => "stopped",
            Self::Zombie => "zombie",
            Self::Unknown => "unknown",
        }
    }
}

/// Combined CPU + GPU activity score used for heat-first ranking.
pub fn heat_score(cpu_percent: f64, gpu_percent: Option<f64>) -> f64 {
    cpu_percent + gpu_percent.unwrap_or(0.0).max(0.0)
}

/// Disk I/O observed during the collector's most recent interval.
///
/// Values are absent when the platform cannot provide them without extra
/// privilege. Rates are derived from that interval; they are not energy data.
#[derive(Debug, Clone, PartialEq)]
pub struct DiskIoSample {
    pub read_bytes_delta: u64,
    pub written_bytes_delta: u64,
    pub read_bytes_per_second: f64,
    pub written_bytes_per_second: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProcessSample {
    /// Native OS name and executable identity, independent of command arguments.
    pub name: String,
    pub executable_path: Option<PathBuf>,
    pub pid: u32,
    /// Seconds since the Unix epoch when this process instance started.
    /// Together with `pid`, this prevents PID reuse from being treated as the
    /// same process.
    pub start_time_seconds: u64,
    pub parent_pid: Option<u32>,
    /// Numeric effective owner when macOS exposes it.
    pub owner_uid: Option<u32>,
    /// Whether that owner matches Ferret's own effective user. Missing or
    /// foreign ownership fails closed for process control.
    pub owner_is_current_user: bool,
    pub cpu_percent: f64,
    /// Measured GPU active-time percentage derived from `IOAccelerator` deltas, when available.
    pub gpu_percent: Option<f64>,
    pub memory_bytes: u64,
    pub disk_io: Option<DiskIoSample>,
    pub command: String,
    pub cwd: Option<PathBuf>,
    pub run_time_seconds: u64,
    pub state: ProcessState,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct DockerContext {
    pub projects: Vec<DockerProject>,
    pub containers: Vec<DockerContainer>,
    pub sampled_at: Option<std::time::SystemTime>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DockerContainer {
    pub id: String,
    pub name: String,
    /// Docker guest CPU; never added to the host VM's CPU or heat ranking.
    pub cpu_percent: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockerProject {
    pub name: String,
    pub working_dir: Option<PathBuf>,
    pub running_containers: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HeatSource {
    pub key: String,
    pub label: String,
    pub cpu_percent: f64,
    pub gpu_percent: Option<f64>,
    pub memory_bytes: u64,
    pub process_count: usize,
    pub confidence: &'static str,
    pub explanation: String,
    pub evidence: Vec<String>,
    pub run_time_seconds: u64,
    pub primary_command: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessAttribution {
    pub key: String,
    pub label: String,
    pub confidence: &'static str,
    pub explanation: String,
}

pub fn process_attributions(
    samples: &[ProcessSample],
    docker: &DockerContext,
) -> HashMap<u32, ProcessAttribution> {
    let by_pid: HashMap<u32, &ProcessSample> =
        samples.iter().map(|sample| (sample.pid, sample)).collect();
    let mut attributions: HashMap<u32, ProcessAttribution> = samples
        .iter()
        .filter(|sample| !is_ferret(&sample.command))
        .map(|sample| (sample.pid, classify(sample, &by_pid, docker)))
        .collect();

    // A developer workload should remain one expandable tree even when its
    // children use a different generic runtime (for example bun -> node).
    // Inheritance is deliberately limited to a shared working directory and
    // directly observed developer runtimes.
    for _ in 0..12 {
        let mut changed = false;
        for sample in samples {
            let Some(parent) = sample.parent_pid.and_then(|pid| by_pid.get(&pid).copied()) else {
                continue;
            };
            if sample.cwd.is_none() || sample.cwd != parent.cwd {
                continue;
            }
            if native_build_tool(&sample.command.to_ascii_lowercase()).is_some()
                || developer_runtime(&sample.command.to_ascii_lowercase()).is_none()
                || developer_runtime(&parent.command.to_ascii_lowercase()).is_none()
            {
                continue;
            }
            let Some(parent_attribution) = attributions.get(&parent.pid).cloned() else {
                continue;
            };
            if parent_attribution.confidence != "OBSERVED" {
                continue;
            }
            let should_replace = attributions
                .get(&sample.pid)
                .is_some_and(|current| current.key != parent_attribution.key);
            if should_replace {
                attributions.insert(sample.pid, parent_attribution);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    attributions
}

pub fn attribute(samples: &[ProcessSample], docker: &DockerContext) -> Vec<HeatSource> {
    let launch_agents = crate::launch_agents::current_entries();
    let attributions = process_attributions(samples, docker);
    let mut groups: HashMap<String, HeatSource> = HashMap::new();
    let mut top_score_by_key: HashMap<String, f64> = HashMap::new();
    let mut anomalies_by_key: HashMap<String, Vec<String>> = HashMap::new();

    for sample in samples.iter().filter(|sample| {
        (sample.cpu_percent >= MINIMUM_CPU_CANDIDATE_PERCENT
            || sample.memory_bytes >= MINIMUM_MEMORY_CANDIDATE_BYTES
            || sample
                .gpu_percent
                .is_some_and(|gpu| gpu >= MINIMUM_GPU_CANDIDATE_PERCENT)
            || sample.state == ProcessState::Zombie
            || !crate::anomaly::detect_process_with_launch_agents(sample, &launch_agents)
                .is_empty())
            && !is_ferret(&sample.command)
    }) {
        let Some(classification) = attributions.get(&sample.pid).cloned() else {
            continue;
        };
        let key = classification.key.clone();
        let detected = crate::anomaly::detect_process_with_launch_agents(sample, &launch_agents);
        if !detected.is_empty() {
            let entries = anomalies_by_key.entry(key.clone()).or_default();
            for kind in detected {
                let item = format!("{} · PID {}", kind.badge(), sample.pid);
                if !entries.contains(&item) {
                    entries.push(item);
                }
            }
        }
        let group = groups.entry(key.clone()).or_insert_with(|| HeatSource {
            key: classification.key,
            label: classification.label,
            cpu_percent: 0.0,
            gpu_percent: None,
            memory_bytes: 0,
            process_count: 0,
            confidence: classification.confidence,
            explanation: classification.explanation,
            evidence: Vec::new(),
            run_time_seconds: 0,
            primary_command: String::new(),
        });
        let score = heat_score(sample.cpu_percent, sample.gpu_percent);
        let top_score = top_score_by_key.entry(key).or_insert(f64::NEG_INFINITY);
        if score > *top_score {
            *top_score = score;
            group.primary_command = sample.command.clone();
        }
        group.cpu_percent += sample.cpu_percent;
        if let Some(gpu) = sample.gpu_percent.filter(|v| v.is_finite() && *v >= 0.0) {
            group.gpu_percent = Some((group.gpu_percent.unwrap_or(0.0) + gpu).min(100.0));
        }
        group.memory_bytes = group.memory_bytes.saturating_add(sample.memory_bytes);
        group.process_count += 1;
        group.run_time_seconds = group.run_time_seconds.max(sample.run_time_seconds);
    }

    for group in groups.values_mut() {
        group.evidence = vec![format!(
            "{} process{}",
            group.process_count,
            if group.process_count == 1 { "" } else { "es" }
        )];
        if group.cpu_percent >= MINIMUM_CPU_CANDIDATE_PERCENT {
            group
                .evidence
                .push(format!("{:.1}% CPU in current sample", group.cpu_percent));
        } else if group
            .gpu_percent
            .is_none_or(|g| g < MINIMUM_GPU_CANDIDATE_PERCENT)
        {
            group.evidence.push(format!(
                "{} RSS in current sample",
                memory::usage(group.memory_bytes)
            ));
        }
        if let Some(gpu) = group
            .gpu_percent
            .filter(|g| *g >= MINIMUM_GPU_CANDIDATE_PERCENT)
        {
            group
                .evidence
                .push(format!("{gpu:.1}% GPU in current sample"));
        }
        if let Some(anomalies) = anomalies_by_key.remove(&group.key) {
            group.evidence.extend(anomalies);
        }
        if group.key == "docker" {
            group.evidence.extend(crate::docker::evidence(docker));
        }
    }

    let correlated_renderer = groups
        .values()
        .filter(|group| matches!(group.key.as_str(), "browser-rendering" | "codex-chatgpt"))
        .max_by(|left, right| {
            heat_score(left.cpu_percent, left.gpu_percent)
                .total_cmp(&heat_score(right.cpu_percent, right.gpu_percent))
        })
        .map(|group| (group.label.clone(), group.cpu_percent, group.gpu_percent));
    if let (Some(rendering), Some((label, cpu_percent, gpu_percent))) =
        (groups.get_mut("ui-rendering"), correlated_renderer)
    {
        if let Some(gpu) = gpu_percent.filter(|g| *g >= MINIMUM_GPU_CANDIDATE_PERCENT) {
            rendering.evidence.push(format!(
                "correlated renderer: {label} ({cpu_percent:.1}% CPU · {gpu:.1}% GPU)"
            ));
        } else {
            rendering.evidence.push(format!(
                "correlated renderer: {label} ({cpu_percent:.1}% CPU)"
            ));
        }
    }

    let mut groups: Vec<_> = groups.into_values().collect();
    groups.sort_by(|left, right| {
        heat_score(right.cpu_percent, right.gpu_percent)
            .total_cmp(&heat_score(left.cpu_percent, left.gpu_percent))
            .then_with(|| left.label.cmp(&right.label))
    });
    groups
}

fn classify(
    sample: &ProcessSample,
    by_pid: &HashMap<u32, &ProcessSample>,
    _docker: &DockerContext,
) -> ProcessAttribution {
    let ancestry = ancestry(sample, by_pid);
    let combined = ancestry
        .iter()
        .map(|process| process.command.as_str())
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    let cwd = ancestry.iter().find_map(|process| process.cwd.as_deref());

    if is_test_automation(&combined) {
        let project = cwd.and_then(project_name);
        let label = project
            .map(|name| format!("{name} · test automation"))
            .unwrap_or_else(|| "Browser / test automation".to_owned());
        return ProcessAttribution {
            key: label.to_ascii_lowercase(),
            label,
            confidence: "OBSERVED",
            explanation: "Playwright, headless browser, or recording process activity".to_owned(),
        };
    }

    let own_command = sample.command.to_ascii_lowercase();
    if own_command.contains("windowserver") {
        return ProcessAttribution {
            key: "ui-rendering".to_owned(),
            label: "UI rendering".to_owned(),
            confidence: "LIKELY",
            explanation: "WindowServer is an intermediary for app and display rendering".to_owned(),
        };
    }

    if is_docker(&own_command) {
        return ProcessAttribution {
            key: "docker".to_owned(),
            label: "Docker VM · shared".to_owned(),
            confidence: "LIKELY",
            explanation: "Shared Docker VM activity; container CPU is separate guest evidence"
                .to_owned(),
        };
    }

    if is_browser(&own_command) {
        return ProcessAttribution {
            key: "browser-rendering".to_owned(),
            label: "Browser rendering".to_owned(),
            confidence: "OBSERVED",
            explanation: "Browser processes are actively consuming CPU".to_owned(),
        };
    }

    if own_command.contains("codex") || own_command.contains("chatgpt") {
        return ProcessAttribution {
            key: "codex-chatgpt".to_owned(),
            label: "Codex / ChatGPT".to_owned(),
            confidence: "OBSERVED",
            explanation: "Application and renderer processes are actively consuming CPU".to_owned(),
        };
    }

    if is_dev_server(&combined) {
        let project = cwd.map(project_label);
        let label = project
            .map(|name| format!("{name} · dev server"))
            .unwrap_or_else(|| "Development server".to_owned());
        return ProcessAttribution {
            key: label.to_ascii_lowercase(),
            label,
            confidence: "OBSERVED",
            explanation: "Local development server is actively consuming CPU".to_owned(),
        };
    }

    if let (Some(tool), Some(cwd)) = (native_build_tool(&own_command), cwd) {
        let project = project_label(cwd);
        let label = format!("{project} · {tool}");
        return ProcessAttribution {
            key: label.to_ascii_lowercase(),
            label,
            confidence: "OBSERVED",
            explanation: format!("{tool} build or compiler process active from {project}"),
        };
    }

    if let (Some(runtime), Some(cwd)) = (developer_runtime(&combined), cwd) {
        let project = project_label(cwd);
        let label = format!("{project} · {runtime}");
        return ProcessAttribution {
            key: label.to_ascii_lowercase(),
            label,
            confidence: "OBSERVED",
            explanation: format!(
                "{runtime} process tree is active from the {project} working directory"
            ),
        };
    }

    if is_developer_tooling(&combined) {
        let project = cwd.map(project_label);
        let label = project
            .map(|name| format!("{name} · developer tooling"))
            .unwrap_or_else(|| "Developer tooling".to_owned());
        return ProcessAttribution {
            key: label.to_ascii_lowercase(),
            label,
            confidence: "OBSERVED",
            explanation: "Compiler or build processes are actively consuming CPU".to_owned(),
        };
    }

    if sample.owner_is_current_user
        && let Some(agent @ ("Claude Code" | "OpenCode" | "Aider")) = ai_agent_name(sample)
    {
        return ProcessAttribution {
            key: format!("agent:{}", agent.to_ascii_lowercase()),
            label: agent.to_owned(),
            confidence: "OBSERVED",
            explanation: format!("{agent} CLI session is actively consuming CPU"),
        };
    }

    if let Some(application) = macos_user_application(&sample.command) {
        return ProcessAttribution {
            key: format!("application:{}", application.to_ascii_lowercase()),
            label: application.to_owned(),
            confidence: "OBSERVED",
            explanation: "Application executable path directly identifies this workload".to_owned(),
        };
    }

    if sample.owner_is_current_user
        && !is_system_executable(sample)
        && let Some(agent) = ancestry
            .iter()
            .skip(1)
            .filter(|ancestor| ancestor.owner_is_current_user)
            .find_map(|ancestor| ai_agent_name(ancestor))
    {
        let (key, label) = if let Some(project) = cwd.and_then(git_project_name) {
            (
                format!(
                    "agent-task:{}:{}",
                    project.to_ascii_lowercase(),
                    agent.to_ascii_lowercase()
                ),
                format!("{project} · {agent} task"),
            )
        } else {
            (
                format!("agent-task:{}", agent.to_ascii_lowercase()),
                format!("{agent} · agent task"),
            )
        };
        return ProcessAttribution {
            key,
            label,
            confidence: "OBSERVED",
            explanation: format!("Subprocess spawned by {agent}"),
        };
    }

    let label = executable_label(&sample.command);
    ProcessAttribution {
        key: format!("process:{}", label.to_ascii_lowercase()),
        label,
        confidence: "UNKNOWN",
        explanation: "Activity is observed, but workload ownership is not attributed".to_owned(),
    }
}

fn ancestry<'a>(
    sample: &'a ProcessSample,
    by_pid: &HashMap<u32, &'a ProcessSample>,
) -> Vec<&'a ProcessSample> {
    let mut chain = vec![sample];
    let mut current = sample;
    for _ in 0..12 {
        let Some(parent_pid) = current.parent_pid else {
            break;
        };
        let Some(parent) = by_pid.get(&parent_pid).copied() else {
            break;
        };
        if chain.iter().any(|existing| existing.pid == parent.pid) {
            break;
        }
        chain.push(parent);
        current = parent;
    }
    chain
}

fn project_name(path: &Path) -> Option<&str> {
    path.file_name()?.to_str().filter(|name| !name.is_empty())
}

fn project_label(path: &Path) -> String {
    git_project_name(path)
        .or_else(|| project_name(path))
        .unwrap_or("unknown project")
        .to_owned()
}

fn git_project_name(path: &Path) -> Option<&str> {
    path.ancestors()
        .find(|ancestor| ancestor.join(".git").exists())
        .and_then(project_name)
}
