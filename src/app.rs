use std::collections::{HashMap, HashSet};

use crate::anomaly::{self, AnomalyKind};
use crate::clipboard::{ClipboardBackend, SystemClipboard};
use crate::control::{
    self, Actionability, AttributionConfidence, Confirmation as ControlConfirmation, PlanIssue,
    ProcessIdentity as ControlIdentity, ProcessNode, ProcessProtection, SignalBackend,
    SignalOutcome, SignalOutcomeKind, StopTarget,
};
use crate::export;
use crate::memory;
use crate::monitor::{MemoryTrend, ProcessIdentity, ProcessRegistry, SourceHistory};
use crate::process::{
    self, DockerContext, HeatSource, ProcessAttribution, ProcessSample, process_attributions,
};
use crate::thermal::ThermalState;
use crate::tui::{Confirmation, TuiAction, TuiKey, TuiNode, TuiOutcome, TuiState, TuiTarget};

const HEAVY_IO_BYTES_PER_SECOND: f64 = 10.0 * 1024.0 * 1024.0;
const FOLLOW_UP_SAMPLES: usize = 3;

#[derive(Debug)]
struct PendingStop {
    targets: Vec<StopTarget>,
    before_cpu: f64,
    before_memory: u64,
    before_thermal: String,
    checks_remaining: usize,
    execution_details: Vec<String>,
    signal_failures: usize,
}

#[derive(Debug)]
pub struct DashboardApp {
    registry: ProcessRegistry,
    source_history: SourceHistory,
    tui: TuiState,
    samples: Vec<ProcessSample>,
    attributions: HashMap<u32, ProcessAttribution>,
    thermal: ThermalState,
    gpu: Option<crate::gpu::GpuSummary>,
    pending_stop: Option<PendingStop>,
}

impl DashboardApp {
    pub fn new(
        cpu_window_samples: usize,
        process_history_samples: usize,
        grace_samples: usize,
    ) -> Self {
        Self {
            registry: ProcessRegistry::new(process_history_samples, grace_samples),
            source_history: SourceHistory::new(cpu_window_samples, grace_samples),
            tui: TuiState::new(Vec::new()),
            samples: Vec::new(),
            attributions: HashMap::new(),
            thermal: ThermalState {
                label: "Unavailable".to_owned(),
                detail: "No thermal sample yet".to_owned(),
                source: "unavailable",
            },
            gpu: None,
            pending_stop: None,
        }
    }

    pub fn set_gpu(&mut self, gpu: Option<crate::gpu::GpuSummary>) {
        self.gpu = gpu;
    }

    pub fn gpu(&self) -> Option<crate::gpu::GpuSummary> {
        self.gpu
    }

    pub fn hydrate_from_log_dir(&mut self, directory: &std::path::Path) {
        self.tui
            .set_history(crate::history_hydrate::load_recent_history(directory));
        self.tui
            .set_advisor(crate::history_hydrate::load_advisor_snapshot(directory));
    }

    pub fn refresh_advisor(&mut self, directory: &std::path::Path) {
        self.tui
            .set_advisor(crate::history_hydrate::load_advisor_snapshot(directory));
    }

    pub fn update(
        &mut self,
        samples: Vec<ProcessSample>,
        docker: &DockerContext,
        thermal: ThermalState,
        limit: usize,
    ) {
        self.registry.update(&samples);
        self.attributions = process_attributions(&samples, docker);
        let mut sources = process::attribute(&samples, docker);
        add_temporal_signal_sources(&mut sources, &samples, &self.attributions, &self.registry);
        let sources = self.source_history.update(sources);
        if !self.tui.is_paused() {
            let mut roots = build_roots(&sources, &samples, &self.attributions, &self.registry);
            crate::tui::sort_nodes(&mut roots, self.tui.sort_mode());
            roots.truncate(limit);
            self.tui.replace_roots(roots);
        }
        self.samples = samples;
        self.thermal = thermal;
        self.update_pending_stop();
    }

    pub fn tui(&self) -> &TuiState {
        &self.tui
    }

    pub fn set_notice(&mut self, notice: String) {
        self.tui.record_notice(notice);
    }

    pub fn thermal(&self) -> &ThermalState {
        &self.thermal
    }

    pub fn handle_key<B: SignalBackend>(&mut self, key: TuiKey, backend: &mut B) -> bool {
        let mut clipboard = SystemClipboard;
        self.handle_key_with_clipboard(key, backend, &mut clipboard)
    }

    pub fn handle_key_with_clipboard<B: SignalBackend, C: ClipboardBackend>(
        &mut self,
        key: TuiKey,
        backend: &mut B,
        clipboard: &mut C,
    ) -> bool {
        match self.tui.handle(key) {
            TuiAction::Exit => true,
            TuiAction::Confirmed(confirmation) => {
                self.execute_confirmation(confirmation, backend);
                false
            }
            TuiAction::ExportRequested => {
                let notice = export::copy_tui_export(&self.tui, self.gpu, &self.thermal, clipboard);
                self.tui.record_notice(notice);
                false
            }
            TuiAction::RefreshAdvisorRequested => {
                if let Ok(dir) = crate::logging::default_directory() {
                    self.refresh_advisor(&dir);
                }
                false
            }
            _ => false,
        }
    }

    fn execute_confirmation<B: SignalBackend>(
        &mut self,
        confirmation: Confirmation,
        backend: &mut B,
    ) {
        let selected = confirmation
            .targets
            .iter()
            .map(|target| ControlIdentity {
                pid: target.pid,
                start_time: target.start_time_seconds,
            })
            .collect::<Vec<_>>();
        // The confirmation is the complete authority boundary. Rebuild the
        // plan from exactly those identities so a child that appeared after
        // the prompt can never be signalled without a new confirmation.
        let confirmed: HashSet<_> = selected.iter().copied().collect();
        let frozen: HashMap<_, _> = confirmation
            .targets
            .iter()
            .map(|target| ((target.pid, target.start_time_seconds), target))
            .collect();
        let exact_samples = self
            .samples
            .iter()
            .filter(|sample| {
                frozen
                    .get(&(sample.pid, sample.start_time_seconds))
                    .is_some_and(|target| sample_matches_confirmation(sample, target))
            })
            .cloned()
            .collect::<Vec<_>>();
        let nodes = control_nodes(&exact_samples, &self.attributions)
            .into_iter()
            .filter(|node| confirmed.contains(&node.identity))
            .collect::<Vec<_>>();
        let plan = control::plan_graceful_stop(&nodes, &selected);
        if !plan.is_executable() {
            self.tui.record_outcome(TuiOutcome {
                success: false,
                summary: format!(
                    "Stop blocked: {} safety issue{}",
                    plan.issues.len(),
                    if plan.issues.len() == 1 { "" } else { "s" }
                ),
                measurements: Vec::new(),
                details: plan.issues.iter().map(describe_plan_issue).collect(),
                respawn: None,
            });
            return;
        }

        let before_cpu = metric_cpu(&self.samples, &plan.targets);
        let before_memory = metric_memory(&self.samples, &plan.targets);
        let execution =
            control::execute_graceful_stop(&plan, ControlConfirmation::Approved, backend);
        let sent = execution
            .outcomes
            .iter()
            .filter(|outcome| outcome.kind == SignalOutcomeKind::SigtermSent)
            .map(|outcome| outcome.target.clone())
            .collect::<Vec<_>>();
        let failures = execution.outcomes.len().saturating_sub(sent.len());
        let execution_details = execution
            .outcomes
            .iter()
            .map(describe_signal_outcome)
            .collect::<Vec<_>>();

        self.tui.record_outcome(TuiOutcome {
            success: !sent.is_empty() && failures == 0,
            summary: if sent.is_empty() {
                format!("No signal sent · {failures} target failure(s)")
            } else {
                format!(
                    "SIGTERM sent to {} process{}{}",
                    sent.len(),
                    if sent.len() == 1 { "" } else { "es" },
                    if failures == 0 {
                        String::new()
                    } else {
                        format!(" · {failures} failed")
                    }
                )
            },
            measurements: Vec::new(),
            details: execution_details.clone(),
            respawn: None,
        });

        if !sent.is_empty() {
            self.pending_stop = Some(PendingStop {
                targets: sent,
                before_cpu,
                before_memory,
                before_thermal: self.thermal.label.clone(),
                checks_remaining: FOLLOW_UP_SAMPLES,
                execution_details,
                signal_failures: failures,
            });
        }
    }

    fn update_pending_stop(&mut self) {
        let Some(mut pending) = self.pending_stop.take() else {
            return;
        };
        let live: HashSet<_> = self
            .samples
            .iter()
            .map(|sample| (sample.pid, sample.start_time_seconds))
            .collect();
        let still_running = pending
            .targets
            .iter()
            .filter(|target| live.contains(&(target.identity.pid, target.identity.start_time)))
            .count();

        if still_running > 0 && pending.checks_remaining > 1 {
            pending.checks_remaining -= 1;
            self.pending_stop = Some(pending);
            return;
        }

        let mut respawn_messages = Vec::new();
        let commands: HashSet<_> = pending
            .targets
            .iter()
            .map(|target| target.command.as_str())
            .collect();
        let mut after_cpu = metric_cpu(&self.samples, &pending.targets);
        let mut after_memory = metric_memory(&self.samples, &pending.targets);
        for record in self.registry.processes() {
            if record.respawn().restart_count == 0
                || !commands.contains(record.sample().command.as_str())
            {
                continue;
            }
            if !live.contains(&(record.identity().pid, record.identity().start_time_seconds)) {
                continue;
            }
            after_cpu += record.sample().cpu_percent;
            after_memory = after_memory.saturating_add(record.sample().memory_bytes);
            let supervisor = record
                .respawn()
                .supervisor_command
                .as_deref()
                .unwrap_or("unknown supervisor");
            respawn_messages.push(format!(
                "{} respawned {} time(s) · supervisor: {supervisor}",
                executable_label(&record.sample().command),
                record.respawn().restart_count
            ));
        }
        if after_cpu.abs() < 0.05 {
            after_cpu = 0.0;
        }

        self.tui.record_outcome(TuiOutcome {
            success: pending.signal_failures == 0
                && still_running == 0
                && respawn_messages.is_empty(),
            summary: if pending.signal_failures > 0 {
                format!(
                    "Stop incomplete · {} target failure(s)",
                    pending.signal_failures
                )
            } else if !respawn_messages.is_empty() {
                "Workload respawned after graceful stop".to_owned()
            } else if still_running == 0 {
                format!(
                    "Stopped {} process{}",
                    pending.targets.len(),
                    if pending.targets.len() == 1 { "" } else { "es" }
                )
            } else {
                format!("{still_running} process(es) still running after SIGTERM")
            },
            measurements: vec![
                (
                    "CPU".to_owned(),
                    format!("{:.1}%", pending.before_cpu),
                    format!("{after_cpu:.1}%"),
                ),
                (
                    "Memory".to_owned(),
                    memory::usage(pending.before_memory),
                    memory::usage(after_memory),
                ),
                (
                    "Thermal".to_owned(),
                    pending.before_thermal,
                    self.thermal.label.clone(),
                ),
            ],
            details: pending.execution_details,
            respawn: (!respawn_messages.is_empty()).then(|| respawn_messages.join(" · ")),
        });
    }
}

fn sample_matches_confirmation(sample: &ProcessSample, target: &TuiTarget) -> bool {
    sample.pid == target.pid
        && sample.start_time_seconds == target.start_time_seconds
        && sample.command == target.command
        && sample.cwd.as_ref().map(|cwd| cwd.display().to_string()) == target.cwd
        && sample.owner_uid == target.owner_uid
        && sample.owner_is_current_user
}

fn describe_plan_issue(issue: &PlanIssue) -> String {
    match issue {
        PlanIssue::EmptySelection => "No confirmed target".to_owned(),
        PlanIssue::MissingFromSnapshot(identity) => format!(
            "PID {} · start {} missing or changed since confirmation",
            identity.pid, identity.start_time
        ),
        PlanIssue::Protected { target, reason, .. } => format!(
            "PID {} · start {} protected: {reason:?}",
            target.pid, target.start_time
        ),
    }
}

fn describe_signal_outcome(outcome: &SignalOutcome) -> String {
    let prefix = format!(
        "PID {} · start {}",
        outcome.target.identity.pid, outcome.target.identity.start_time
    );
    match &outcome.kind {
        SignalOutcomeKind::NotApproved => format!("{prefix} · not approved"),
        SignalOutcomeKind::PlanHasIssues => format!("{prefix} · blocked by safety plan"),
        SignalOutcomeKind::NotRunning => format!("{prefix} · already exited; no signal sent"),
        SignalOutcomeKind::IdentityChanged { observed } => format!(
            "{prefix} · stale identity; now start {} · no signal sent",
            observed.start_time
        ),
        SignalOutcomeKind::FingerprintChanged { observed } => format!(
            "{prefix} · command/cwd/owner changed (now command {:?}, cwd {:?}, UID {:?}) · no signal sent",
            observed.command, observed.cwd, observed.owner_uid
        ),
        SignalOutcomeKind::RevalidationFailed { detail } => {
            format!("{prefix} · revalidation failed: {detail}")
        }
        SignalOutcomeKind::SigtermSent if outcome.sigterm_attempts == 2 => {
            format!("{prefix} · SIGTERM sent · bounded retry sent")
        }
        SignalOutcomeKind::SigtermSent => match &outcome.retry_issue {
            Some(detail) => format!("{prefix} · SIGTERM sent · {detail}"),
            None => format!("{prefix} · SIGTERM sent"),
        },
        SignalOutcomeKind::SignalFailed { detail } => {
            format!("{prefix} · SIGTERM failed: {detail}")
        }
    }
}

fn add_temporal_signal_sources(
    sources: &mut Vec<HeatSource>,
    samples: &[ProcessSample],
    attributions: &HashMap<u32, ProcessAttribution>,
    registry: &ProcessRegistry,
) {
    let launch_agents = crate::launch_agents::current_entries();
    let mut by_key: HashMap<String, Vec<&ProcessSample>> = HashMap::new();
    let mut signals: HashMap<String, Vec<String>> = HashMap::new();
    for sample in samples {
        let Some(attribution) = attributions.get(&sample.pid) else {
            continue;
        };
        by_key
            .entry(attribution.key.clone())
            .or_default()
            .push(sample);
        for kind in anomaly::detect_process_with_launch_agents(sample, &launch_agents) {
            signals
                .entry(attribution.key.clone())
                .or_default()
                .push(format_anomaly_evidence(kind, sample));
        }
        let identity = ProcessIdentity::new(sample.pid, sample.start_time_seconds);
        let Some(record) = registry.process(identity) else {
            continue;
        };
        match record.memory_trend() {
            MemoryTrend::Stable => {}
            MemoryTrend::Growing => signals
                .entry(attribution.key.clone())
                .or_default()
                .push(format!("GROWING MEMORY · PID {}", sample.pid)),
            MemoryTrend::PossibleLeak => signals
                .entry(attribution.key.clone())
                .or_default()
                .push(format!("POSSIBLE LEAK · PID {} · 10m evidence", sample.pid)),
        }
        if let Some(io) = sample.disk_io.as_ref()
            && io.read_bytes_per_second + io.written_bytes_per_second >= HEAVY_IO_BYTES_PER_SECOND
        {
            signals
                .entry(attribution.key.clone())
                .or_default()
                .push(format!(
                    "HEAVY I/O · {}",
                    bytes_per_second(io.read_bytes_per_second + io.written_bytes_per_second)
                ));
        }
        if record.respawn().restart_count > 0 {
            signals
                .entry(attribution.key.clone())
                .or_default()
                .push(format!(
                    "RESPAWNING · {} restart(s)",
                    record.respawn().restart_count
                ));
        }
    }

    for (key, evidence) in signals {
        if let Some(source) = sources.iter_mut().find(|source| source.key == key) {
            // Replace bare anomaly markers from `process::attribute` with the richer
            // evidence generated here so details never duplicate the same PID flag.
            source.evidence.retain(|existing| {
                !evidence
                    .iter()
                    .any(|rich| rich.starts_with(existing.as_str()) && rich.len() > existing.len())
                    && !evidence.contains(existing)
            });
            source.evidence.extend(evidence);
            continue;
        }
        let Some(samples) = by_key.get(&key) else {
            continue;
        };
        let Some(attribution) = samples
            .first()
            .and_then(|sample| attributions.get(&sample.pid))
        else {
            continue;
        };
        let top = samples
            .iter()
            .max_by(|left, right| left.cpu_percent.total_cmp(&right.cpu_percent));
        sources.push(HeatSource {
            key,
            label: attribution.label.clone(),
            cpu_percent: samples.iter().map(|sample| sample.cpu_percent).sum(),
            gpu_percent: sum_optional_gpu(samples.iter().copied()),
            memory_bytes: samples.iter().map(|sample| sample.memory_bytes).sum(),
            process_count: samples.len(),
            confidence: attribution.confidence,
            explanation: attribution.explanation.clone(),
            evidence,
            run_time_seconds: samples
                .iter()
                .map(|sample| sample.run_time_seconds)
                .max()
                .unwrap_or(0),
            primary_command: top.map(|sample| sample.command.clone()).unwrap_or_default(),
        });
    }
}

fn build_roots(
    sources: &[HeatSource],
    samples: &[ProcessSample],
    attributions: &HashMap<u32, ProcessAttribution>,
    registry: &ProcessRegistry,
) -> Vec<TuiNode> {
    let samples_by_pid: HashMap<u32, &ProcessSample> =
        samples.iter().map(|sample| (sample.pid, sample)).collect();
    let mut roots = Vec::new();
    for source in sources {
        let members: HashSet<u32> = samples
            .iter()
            .filter(|sample| {
                attributions
                    .get(&sample.pid)
                    .is_some_and(|attribution| attribution.key == source.key)
            })
            .map(|sample| sample.pid)
            .collect();
        let mut children_by_parent: HashMap<u32, Vec<u32>> = HashMap::new();
        let mut root_pids = Vec::new();
        for pid in &members {
            let sample = samples_by_pid[pid];
            match sample.parent_pid.filter(|parent| members.contains(parent)) {
                Some(parent) => children_by_parent.entry(parent).or_default().push(*pid),
                None => root_pids.push(*pid),
            }
        }
        let sort_processes = |left: &u32, right: &u32| {
            let l = samples_by_pid[left];
            let r = samples_by_pid[right];
            crate::process::heat_score(r.cpu_percent, r.gpu_percent)
                .total_cmp(&crate::process::heat_score(l.cpu_percent, l.gpu_percent))
                .then_with(|| r.memory_bytes.cmp(&l.memory_bytes))
                .then_with(|| l.pid.cmp(&r.pid))
        };
        root_pids.sort_by(sort_processes);
        for children in children_by_parent.values_mut() {
            children.sort_by(sort_processes);
        }
        let mut process_children = Vec::new();
        let mut visited = HashSet::new();
        for pid in root_pids {
            process_children.push(build_process_node(
                pid,
                &samples_by_pid,
                &children_by_parent,
                attributions,
                registry,
                &mut visited,
            ));
        }
        let trend = aggregate_trend(&members, &samples_by_pid, registry);
        let mut evidence = source
            .evidence
            .iter()
            .filter(|item| !item.ends_with(" process") && !item.ends_with(" processes"))
            .cloned()
            .collect::<Vec<_>>();
        evidence.push(format!(
            "{} process{}",
            members.len(),
            if members.len() == 1 { "" } else { "es" }
        ));
        if source.key != "docker" {
            evidence.sort();
            evidence.dedup();
        }
        evidence.sort_by_key(|item| {
            if item.contains("POSSIBLE LEAK")
                || item.contains("RESPAWNING")
                || item.starts_with("STUCK")
                || item.starts_with("ORPHAN")
                || item.starts_with("ZOMBIE")
                || item.starts_with("HOT GPU")
            {
                0
            } else if item.contains("GROWING MEMORY") || item.contains("HEAVY I/O") {
                1
            } else if item.starts_with("Container CPU ") {
                2
            } else {
                3
            }
        });
        // Docker already bounds its top-container and ownership evidence. Preserve
        // those readings and freshness instead of dropping them behind project labels.
        let evidence_limit = if source.key == "docker" { 12 } else { 4 };
        let mut evidence = evidence
            .into_iter()
            .take(evidence_limit)
            .collect::<Vec<_>>();
        evidence.extend(aggregate_history_evidence(
            &members,
            &samples_by_pid,
            registry,
        ));
        let protected_reason = source_protected_reason(source, &process_children);
        let memory_bytes = members
            .iter()
            .filter_map(|pid| samples_by_pid.get(pid))
            .map(|sample| sample.memory_bytes)
            .sum();
        let gpu_percent = source.gpu_percent.or_else(|| {
            sum_optional_gpu(
                members
                    .iter()
                    .filter_map(|pid| samples_by_pid.get(pid))
                    .copied(),
            )
        });
        roots.push(TuiNode {
            id: format!("source:{}", source.key),
            label: source.label.clone(),
            cpu_percent: source.cpu_percent,
            gpu_percent,
            runtime: root_runtime(&members, &samples_by_pid, source.run_time_seconds),
            rss: memory::usage(memory_bytes),
            memory_bytes,
            memory_trend: trend.label().to_owned(),
            confidence: source.confidence.to_owned(),
            evidence,
            target: None,
            protected_reason,
            children: process_children,
        });
    }
    roots
}

fn build_process_node(
    pid: u32,
    samples: &HashMap<u32, &ProcessSample>,
    children: &HashMap<u32, Vec<u32>>,
    attributions: &HashMap<u32, ProcessAttribution>,
    registry: &ProcessRegistry,
    visited: &mut HashSet<u32>,
) -> TuiNode {
    let sample = samples[&pid];
    let identity = ProcessIdentity::new(pid, sample.start_time_seconds);
    if !visited.insert(pid) {
        return leaf_node(
            sample,
            attributions.get(&pid),
            registry.process(identity),
            None,
            None,
        );
    }
    let control = control_node(sample, attributions.get(&pid));
    let actionability = control::actionability(&control);
    let target = matches!(actionability, Actionability::Actionable).then(|| TuiTarget {
        pid,
        start_time_seconds: sample.start_time_seconds,
        label: executable_label(&sample.command),
        command: sample.command.clone(),
        cwd: sample.cwd.as_ref().map(|cwd| cwd.display().to_string()),
        owner_uid: sample.owner_uid,
    });
    let protected_reason = match actionability {
        Actionability::Actionable => None,
        Actionability::Protected(reason) => Some(reason),
    };
    let mut node = leaf_node(
        sample,
        attributions.get(&pid),
        registry.process(identity),
        target,
        protected_reason,
    );
    node.children = children
        .get(&pid)
        .into_iter()
        .flatten()
        .map(|child| build_process_node(*child, samples, children, attributions, registry, visited))
        .collect();
    node
}

fn leaf_node(
    sample: &ProcessSample,
    attribution: Option<&ProcessAttribution>,
    record: Option<&crate::monitor::ProcessRecord>,
    target: Option<TuiTarget>,
    protected_reason: Option<control::ProtectedReason>,
) -> TuiNode {
    let trend = record
        .map(|record| record.memory_trend())
        .unwrap_or(MemoryTrend::Stable);
    let mut evidence = vec![format!(
        "PID {}{} · {}",
        sample.pid,
        sample
            .parent_pid
            .map(|pid| format!(" · PPID {pid}"))
            .unwrap_or_default(),
        sample.command
    )];
    if let Some(cwd) = sample.cwd.as_ref() {
        evidence.push(format!("cwd {}", cwd.display()));
    }
    evidence.push(
        sample
            .owner_uid
            .map(|uid| format!("owner UID {uid}"))
            .unwrap_or_else(|| "owner unavailable".to_owned()),
    );
    if let Some(record) = record {
        evidence.push(format!(
            "CPU history {} · {} samples",
            sparkline(record.cpu_history()),
            record.cpu_history().len()
        ));
        if record.gpu_history().iter().any(Option::is_some) {
            let values: Vec<f64> = record
                .gpu_history()
                .iter()
                .map(|v| v.unwrap_or(0.0))
                .collect();
            evidence.push(format!(
                "GPU history {} · {} samples",
                sparkline(&values),
                values.len()
            ));
        }
        evidence.push(format!(
            "RSS history {} → {} · {} · {} samples",
            record
                .rss_history()
                .first()
                .copied()
                .map(memory::usage)
                .unwrap_or_else(|| "unavailable".to_owned()),
            record
                .rss_history()
                .last()
                .copied()
                .map(memory::usage)
                .unwrap_or_else(|| "unavailable".to_owned()),
            sparkline_u64(record.rss_history()),
            record.rss_history().len()
        ));
        evidence.push(io_history_summary(record.io_history()));
    }
    if let Some(io) = sample.disk_io.as_ref()
        && io.read_bytes_per_second + io.written_bytes_per_second >= HEAVY_IO_BYTES_PER_SECOND
    {
        evidence.push(format!(
            "HEAVY I/O · {}",
            bytes_per_second(io.read_bytes_per_second + io.written_bytes_per_second)
        ));
    }
    if let Some(record) = record
        && record.respawn().restart_count > 0
    {
        evidence.push(format!(
            "RESPAWNING · {} restart(s) · supervisor {}",
            record.respawn().restart_count,
            record
                .respawn()
                .supervisor_command
                .as_deref()
                .unwrap_or("unknown")
        ));
    }
    let launch_agents = crate::launch_agents::current_entries();
    for kind in anomaly::detect_process_with_launch_agents(sample, &launch_agents) {
        evidence.push(format_anomaly_evidence(kind, sample));
    }
    TuiNode {
        id: format!("process:{}:{}", sample.pid, sample.start_time_seconds),
        label: executable_label(&sample.command),
        cpu_percent: sample.cpu_percent,
        gpu_percent: sample.gpu_percent,
        runtime: process_runtime(sample),
        rss: memory::usage(sample.memory_bytes),
        memory_bytes: sample.memory_bytes,
        memory_trend: trend.label().to_owned(),
        confidence: attribution
            .map(|attribution| attribution.confidence)
            .unwrap_or("UNKNOWN")
            .to_owned(),
        evidence,
        target,
        protected_reason,
        children: Vec::new(),
    }
}

fn source_protected_reason(
    source: &HeatSource,
    children: &[TuiNode],
) -> Option<control::ProtectedReason> {
    if children.iter().any(has_actionable_target) {
        return None;
    }
    if source.key == "docker" {
        return Some(control::ProtectedReason::DockerIntermediary);
    }
    if source.key == "ui-rendering" {
        return Some(control::ProtectedReason::WindowServerIntermediary);
    }
    children
        .iter()
        .find_map(first_protected_reason)
        .or(Some(control::ProtectedReason::UncertainAttribution))
}

fn has_actionable_target(node: &TuiNode) -> bool {
    node.target.is_some() || node.children.iter().any(has_actionable_target)
}

fn first_protected_reason(node: &TuiNode) -> Option<control::ProtectedReason> {
    node.protected_reason
        .or_else(|| node.children.iter().find_map(first_protected_reason))
}

fn control_nodes(
    samples: &[ProcessSample],
    attributions: &HashMap<u32, ProcessAttribution>,
) -> Vec<ProcessNode> {
    samples
        .iter()
        .map(|sample| control_node(sample, attributions.get(&sample.pid)))
        .collect()
}

fn control_node(sample: &ProcessSample, attribution: Option<&ProcessAttribution>) -> ProcessNode {
    ProcessNode {
        identity: ControlIdentity {
            pid: sample.pid,
            start_time: sample.start_time_seconds,
        },
        parent_pid: sample.parent_pid,
        command: sample.command.clone(),
        cwd: sample.cwd.as_ref().map(|cwd| cwd.display().to_string()),
        owner_uid: sample.owner_uid,
        confidence: match attribution.map(|attribution| attribution.confidence) {
            Some("OBSERVED") => AttributionConfidence::Observed,
            Some("LIKELY") => AttributionConfidence::Likely,
            _ => AttributionConfidence::Unknown,
        },
        protection: ProcessProtection {
            is_ferret: executable_label(&sample.command) == "ferret",
            is_system: is_system_process(&sample.command),
            is_explicitly_protected: sample.pid == std::process::id(),
            is_foreign_or_unknown_owner: !sample.owner_is_current_user,
        },
    }
}

fn is_system_process(command: &str) -> bool {
    let executable = command.split_whitespace().next().unwrap_or(command);
    executable.starts_with("/System/")
        || executable.starts_with("/usr/libexec/")
        || executable.starts_with("/usr/sbin/")
        || executable.starts_with("/sbin/")
        || matches!(
            executable_label(command).as_str(),
            "launchd" | "kernel_task"
        )
}

fn aggregate_trend(
    members: &HashSet<u32>,
    samples: &HashMap<u32, &ProcessSample>,
    registry: &ProcessRegistry,
) -> MemoryTrend {
    members
        .iter()
        .filter_map(|pid| samples.get(pid))
        .filter_map(|sample| {
            registry.process(ProcessIdentity::new(sample.pid, sample.start_time_seconds))
        })
        .map(|record| record.memory_trend())
        .max_by_key(|trend| match trend {
            MemoryTrend::Stable => 0,
            MemoryTrend::Growing => 1,
            MemoryTrend::PossibleLeak => 2,
        })
        .unwrap_or(MemoryTrend::Stable)
}

fn aggregate_history_evidence(
    members: &HashSet<u32>,
    samples: &HashMap<u32, &ProcessSample>,
    registry: &ProcessRegistry,
) -> Vec<String> {
    let records = members
        .iter()
        .filter_map(|pid| samples.get(pid))
        .filter_map(|sample| {
            registry.process(ProcessIdentity::new(sample.pid, sample.start_time_seconds))
        })
        .collect::<Vec<_>>();
    let sample_count = records
        .iter()
        .map(|record| {
            record
                .cpu_history()
                .len()
                .min(record.rss_history().len())
                .min(record.io_history().len())
        })
        .max()
        .unwrap_or(0);
    if sample_count == 0 {
        return Vec::new();
    }

    let cpu_history = (0..sample_count)
        .map(|index| {
            records
                .iter()
                .filter_map(|record| aligned_sample(record.cpu_history(), sample_count, index))
                .copied()
                .sum::<f64>()
        })
        .collect::<Vec<_>>();
    let rss_history = (0..sample_count)
        .map(|index| {
            records.iter().fold(0_u64, |total, record| {
                aligned_sample(record.rss_history(), sample_count, index)
                    .copied()
                    .map(|value| total.saturating_add(value))
                    .unwrap_or(total)
            })
        })
        .collect::<Vec<_>>();
    let io_history = (0..sample_count)
        .map(|index| {
            let mut total = 0.0;
            let mut available = false;
            for record in &records {
                if let Some(Some(sample)) = aligned_sample(record.io_history(), sample_count, index)
                {
                    total += sample.read_bytes_per_second + sample.written_bytes_per_second;
                    available = true;
                }
            }
            available.then_some(total)
        })
        .collect::<Vec<_>>();

    let mut history_lines = vec![format!(
        "CPU history {} · {} samples",
        sparkline(&cpu_history),
        sample_count
    )];
    let has_gpu_history = records
        .iter()
        .any(|record| record.gpu_history().iter().any(Option::is_some));
    if has_gpu_history {
        let gpu_history = (0..sample_count)
            .map(|index| {
                records
                    .iter()
                    .filter_map(|record| aligned_sample(record.gpu_history(), sample_count, index))
                    .copied()
                    .flatten()
                    .sum::<f64>()
            })
            .collect::<Vec<_>>();
        history_lines.push(format!(
            "GPU history {} · {} samples",
            sparkline(&gpu_history),
            sample_count
        ));
    }
    history_lines.push(format!(
        "RSS history {} → {} · {} · {} samples",
        rss_history
            .first()
            .copied()
            .map(memory::usage)
            .unwrap_or_else(|| "unavailable".to_owned()),
        rss_history
            .last()
            .copied()
            .map(memory::usage)
            .unwrap_or_else(|| "unavailable".to_owned()),
        sparkline_u64(&rss_history),
        sample_count
    ));
    history_lines.push(io_rate_history_summary(&io_history));
    history_lines
}

fn sum_optional_gpu<'a>(samples: impl Iterator<Item = &'a ProcessSample>) -> Option<f64> {
    let mut total = 0.0;
    let mut found = false;
    for sample in samples {
        if let Some(gpu) = sample.gpu_percent.filter(|v| v.is_finite() && *v >= 0.0) {
            total = (total + gpu).min(100.0);
            found = true;
        }
    }
    found.then_some(total)
}

fn format_anomaly_evidence(kind: AnomalyKind, sample: &ProcessSample) -> String {
    match kind {
        AnomalyKind::HotGpu => format!(
            "HOT GPU · PID {} · {:.1}% active time",
            sample.pid,
            sample.gpu_percent.unwrap_or(0.0)
        ),
        AnomalyKind::StuckCommand => format!(
            "STUCK · PID {} · running {} at {:.0}% CPU",
            sample.pid,
            format_duration(sample.run_time_seconds),
            sample.cpu_percent
        ),
        AnomalyKind::OrphanWorker => {
            format!("ORPHAN · PID {} · parent PID 1 (launchd)", sample.pid)
        }
        AnomalyKind::OsZombie => format!("ZOMBIE · PID {} · defunct (0 CPU/RAM)", sample.pid),
    }
}

fn aligned_sample<T>(history: &[T], window: usize, index: usize) -> Option<&T> {
    let distance_from_latest = window.checked_sub(index + 1)?;
    let history_index = history.len().checked_sub(distance_from_latest + 1)?;
    history.get(history_index)
}

fn metric_cpu(samples: &[ProcessSample], targets: &[StopTarget]) -> f64 {
    let identities: HashSet<_> = targets
        .iter()
        .map(|target| (target.identity.pid, target.identity.start_time))
        .collect();
    samples
        .iter()
        .filter(|sample| identities.contains(&(sample.pid, sample.start_time_seconds)))
        .map(|sample| sample.cpu_percent)
        .sum()
}

fn metric_memory(samples: &[ProcessSample], targets: &[StopTarget]) -> u64 {
    let identities: HashSet<_> = targets
        .iter()
        .map(|target| (target.identity.pid, target.identity.start_time))
        .collect();
    samples
        .iter()
        .filter(|sample| identities.contains(&(sample.pid, sample.start_time_seconds)))
        .map(|sample| sample.memory_bytes)
        .sum()
}

fn executable_label(command: &str) -> String {
    if let Some(browser) = browser_family(command) {
        if command.contains("--type=renderer") {
            return format!("{browser} Renderer");
        }
        if command.contains("--type=gpu-process") {
            return format!("{browser} GPU");
        }
        if command.contains("--type=utility") {
            if command.contains("NetworkService") {
                return format!("{browser} Network");
            }
            if command.contains("AudioService") {
                return format!("{browser} Audio");
            }
            return format!("{browser} Utility");
        }
        if !command.contains("Helper") {
            return match browser {
                "Chrome" => "Google Chrome".to_owned(),
                name => name.to_owned(),
            };
        }
    }

    if let Some((_, executable)) = command.rsplit_once("/Contents/MacOS/") {
        let label = executable.split(" --").next().unwrap_or(executable).trim();
        if !label.is_empty() {
            return label.to_owned();
        }
    }

    command
        .split_whitespace()
        .next()
        .unwrap_or(command)
        .trim_matches('"')
        .rsplit('/')
        .next()
        .unwrap_or(command)
        .to_owned()
}

fn browser_family(command: &str) -> Option<&'static str> {
    if command.contains("Google Chrome") {
        Some("Chrome")
    } else if command.contains("Brave Browser") {
        Some("Brave")
    } else if command.contains("Microsoft Edge") {
        Some("Edge")
    } else if command.contains("Chromium") {
        Some("Chromium")
    } else if command.contains("Arc.app") {
        Some("Arc")
    } else {
        None
    }
}

fn root_runtime(members: &HashSet<u32>, by_pid: &HashMap<u32, &ProcessSample>, fb: u64) -> String {
    let items: Vec<_> = members.iter().filter_map(|p| by_pid.get(p)).collect();
    if !items.is_empty() && items.iter().all(|s| s.start_time_seconds == 0) {
        return "unavailable".to_owned();
    }
    format_duration(items.iter().map(|s| s.run_time_seconds).max().unwrap_or(fb))
}

fn process_runtime(sample: &ProcessSample) -> String {
    if sample.start_time_seconds == 0 && sample.run_time_seconds == 0 {
        "unavailable".to_owned()
    } else {
        format_duration(sample.run_time_seconds)
    }
}

fn format_duration(seconds: u64) -> String {
    let days = seconds / 86_400;
    let hours = seconds % 86_400 / 3_600;
    let minutes = seconds % 3_600 / 60;
    if days > 0 {
        format!("{days}d {hours}h")
    } else if hours > 0 {
        format!("{hours}h {minutes}m")
    } else {
        format!("{minutes}m {}s", seconds % 60)
    }
}

fn human_bytes(bytes: u64) -> String {
    const K: f64 = 1_000.0;
    const M: f64 = 1_000_000.0;
    const G: f64 = 1_000_000_000.0;
    let bytes = bytes as f64;
    if bytes >= G {
        format!("{:.1}G", bytes / G)
    } else if bytes >= M {
        format!("{:.1}M", bytes / M)
    } else if bytes >= K {
        format!("{:.1}K", bytes / K)
    } else {
        format!("{bytes:.0}B")
    }
}

fn bytes_per_second(bytes: f64) -> String {
    format!("{}/s", human_bytes(bytes.max(0.0) as u64))
}

fn sparkline(values: &[f64]) -> String {
    crate::history_hydrate::sparkline(&values[values.len().saturating_sub(12)..])
}

fn sparkline_u64(values: &[u64]) -> String {
    let values = values.iter().map(|value| *value as f64).collect::<Vec<_>>();
    sparkline(&values)
}

fn io_history_summary(history: &[Option<crate::process::DiskIoSample>]) -> String {
    let rates: Vec<_> = history
        .iter()
        .map(|s| {
            s.as_ref()
                .map(|io| io.read_bytes_per_second + io.written_bytes_per_second)
        })
        .collect();
    io_rate_history_summary(&rates)
}

fn io_rate_history_summary(history: &[Option<f64>]) -> String {
    let rates: Vec<_> = history.iter().filter_map(|rate| *rate).collect();
    if rates.is_empty() {
        return format!("I/O history unavailable · {} samples", history.len());
    }
    format!(
        "I/O history {} · latest {} · {}/{} samples available",
        sparkline(&rates),
        bytes_per_second(rates.last().copied().unwrap_or_default()),
        rates.len(),
        history.len()
    )
}
