//! Safety-first, opt-in process control for the interactive UI.
//!
//! This module deliberately has no terminal or collection dependency. Callers build a process
//! snapshot, show the resulting plan to the user, and pass [`Confirmation::Approved`] only after
//! an explicit confirmation action. Only `SIGTERM` is ever sent here.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::OsStr;
use std::thread;
use std::time::Duration;

use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, Signal, System, UpdateKind};

/// A process identity that remains valid only for one process lifetime.
///
/// `start_time` is the operating-system start time, not a runtime duration. Rechecking both
/// fields prevents a stale UI selection from signaling a later process that reused the PID.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ProcessIdentity {
    pub pid: u32,
    pub start_time: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttributionConfidence {
    Observed,
    Likely,
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProcessProtection {
    pub is_ferret: bool,
    pub is_system: bool,
    pub is_explicitly_protected: bool,
    pub is_foreign_or_unknown_owner: bool,
}

/// The process-tree information supplied by the dashboard snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessNode {
    pub identity: ProcessIdentity,
    pub parent_pid: Option<u32>,
    pub command: String,
    pub cwd: Option<String>,
    pub owner_uid: Option<u32>,
    pub confidence: AttributionConfidence,
    pub protection: ProcessProtection,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProtectedReason {
    FerretSelf,
    ReservedPid,
    SystemProcess,
    ExplicitlyProtected,
    ForeignOrUnknownOwner,
    UncertainAttribution,
    WindowServerIntermediary,
    DockerIntermediary,
    VirtualizationIntermediary,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Actionability {
    Actionable,
    Protected(ProtectedReason),
}

/// Returns a user-presentable safety classification for one dashboard node.
pub fn actionability(node: &ProcessNode) -> Actionability {
    if node.protection.is_ferret {
        return Actionability::Protected(ProtectedReason::FerretSelf);
    }
    if matches!(node.identity.pid, 0 | 1) {
        return Actionability::Protected(ProtectedReason::ReservedPid);
    }
    if node.protection.is_system {
        return Actionability::Protected(ProtectedReason::SystemProcess);
    }
    if node.protection.is_explicitly_protected {
        return Actionability::Protected(ProtectedReason::ExplicitlyProtected);
    }
    if node.protection.is_foreign_or_unknown_owner {
        return Actionability::Protected(ProtectedReason::ForeignOrUnknownOwner);
    }

    let command = node.command.to_ascii_lowercase();
    if command.contains("windowserver") {
        return Actionability::Protected(ProtectedReason::WindowServerIntermediary);
    }
    if is_docker_intermediary(&command) {
        return Actionability::Protected(ProtectedReason::DockerIntermediary);
    }
    if is_virtualization_intermediary(&command) {
        return Actionability::Protected(ProtectedReason::VirtualizationIntermediary);
    }
    if node.confidence != AttributionConfidence::Observed {
        return Actionability::Protected(ProtectedReason::UncertainAttribution);
    }

    Actionability::Actionable
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StopTarget {
    pub identity: ProcessIdentity,
    pub command: String,
    pub cwd: Option<String>,
    pub owner_uid: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlanIssue {
    EmptySelection,
    MissingFromSnapshot(ProcessIdentity),
    Protected {
        selected: ProcessIdentity,
        target: ProcessIdentity,
        reason: ProtectedReason,
    },
}

/// A deterministic, descendants-first `SIGTERM` plan.
///
/// Any issue makes the whole plan non-executable. This avoids silently applying only part of a
/// multi-selection after the confirmation screen described a broader selection.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StopPlan {
    pub targets: Vec<StopTarget>,
    pub issues: Vec<PlanIssue>,
}

impl StopPlan {
    pub fn is_executable(&self) -> bool {
        !self.targets.is_empty() && self.issues.is_empty()
    }
}

/// Resolves selected nodes into exact process targets. Selecting a parent includes its entire
/// snapshot subtree. Selecting both a parent and child signals each process once.
pub fn plan_graceful_stop(nodes: &[ProcessNode], selected: &[ProcessIdentity]) -> StopPlan {
    let by_pid: HashMap<u32, &ProcessNode> =
        nodes.iter().map(|node| (node.identity.pid, node)).collect();
    let selected: BTreeSet<_> = selected.iter().copied().collect();
    if selected.is_empty() {
        return StopPlan {
            targets: Vec::new(),
            issues: vec![PlanIssue::EmptySelection],
        };
    }

    let mut issues = Vec::new();
    let mut selected_nodes = Vec::new();
    for identity in selected {
        match by_pid.get(&identity.pid) {
            Some(node) if node.identity == identity => selected_nodes.push(*node),
            _ => issues.push(PlanIssue::MissingFromSnapshot(identity)),
        }
    }

    let selected_pids: HashSet<_> = selected_nodes
        .iter()
        .map(|node| node.identity.pid)
        .collect();
    let mut roots: Vec<_> = selected_nodes
        .into_iter()
        .filter(|node| !has_selected_ancestor(node, &by_pid, &selected_pids))
        .collect();
    roots.sort_by_key(|node| node.identity.pid);

    let children = children_by_parent(nodes);
    let mut targets = Vec::new();
    for root in roots {
        let subtree = descendants_first(root, &children);
        let protected = subtree.iter().find_map(|node| match actionability(node) {
            Actionability::Actionable => None,
            Actionability::Protected(reason) => Some((node.identity, reason)),
        });
        if let Some((target, reason)) = protected {
            issues.push(PlanIssue::Protected {
                selected: root.identity,
                target,
                reason,
            });
            continue;
        }
        targets.extend(subtree.into_iter().map(|node| StopTarget {
            identity: node.identity,
            command: node.command.clone(),
            cwd: node.cwd.clone(),
            owner_uid: node.owner_uid,
        }));
    }

    StopPlan { targets, issues }
}

fn has_selected_ancestor(
    node: &ProcessNode,
    by_pid: &HashMap<u32, &ProcessNode>,
    selected_pids: &HashSet<u32>,
) -> bool {
    let mut parent_pid = node.parent_pid;
    let mut visited = HashSet::new();
    while let Some(pid) = parent_pid {
        if !visited.insert(pid) {
            return false;
        }
        if selected_pids.contains(&pid) {
            return true;
        }
        parent_pid = by_pid.get(&pid).and_then(|parent| parent.parent_pid);
    }
    false
}

fn children_by_parent(nodes: &[ProcessNode]) -> HashMap<u32, Vec<&ProcessNode>> {
    let mut children: HashMap<u32, Vec<&ProcessNode>> = HashMap::new();
    for node in nodes {
        if let Some(parent_pid) = node.parent_pid {
            children.entry(parent_pid).or_default().push(node);
        }
    }
    for siblings in children.values_mut() {
        siblings.sort_by_key(|node| node.identity.pid);
    }
    children
}

fn descendants_first<'a>(
    root: &'a ProcessNode,
    children: &HashMap<u32, Vec<&'a ProcessNode>>,
) -> Vec<&'a ProcessNode> {
    let mut ordered = Vec::new();
    let mut stack = vec![(root, false)];
    let mut visited = HashSet::new();
    while let Some((node, expanded)) = stack.pop() {
        if expanded {
            ordered.push(node);
            continue;
        }
        if !visited.insert(node.identity.pid) {
            continue;
        }
        stack.push((node, true));
        if let Some(children) = children.get(&node.identity.pid) {
            for child in children.iter().rev() {
                stack.push((child, false));
            }
        }
    }
    ordered
}

/// A backend is injectable so tests and UI logic can never signal a real process by accident.
pub trait SignalBackend {
    fn current_process(&mut self, pid: u32) -> Result<Option<StopTarget>, String>;
    fn send_sigterm(&mut self, pid: u32) -> Result<(), String>;

    /// Gives an approved process a short grace period before one bounded retry.
    /// Test backends keep this deterministic and fast by using the no-op default.
    fn wait_for_sigterm_retry(&mut self) {}
}

/// The explicit decision from the confirmation dialog. `Approved` must never be inferred.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Confirmation {
    #[default]
    NotApproved,
    Approved,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SignalOutcomeKind {
    NotApproved,
    PlanHasIssues,
    NotRunning,
    IdentityChanged { observed: ProcessIdentity },
    FingerprintChanged { observed: StopTarget },
    RevalidationFailed { detail: String },
    SigtermSent,
    SignalFailed { detail: String },
}

/// A signal result, not a termination claim. Use [`classify_follow_up`] with later samples to
/// report whether the workload stopped, remains alive, or has respawned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignalOutcome {
    pub target: StopTarget,
    pub kind: SignalOutcomeKind,
    /// Zero when no signal was sent, one for the initial signal, and two when
    /// the same fully revalidated frozen identity needed the bounded retry.
    pub sigterm_attempts: u8,
    /// A retry problem never erases the fact that the initial SIGTERM was sent.
    /// Follow-up sampling remains the source of truth for whether it stopped.
    pub retry_issue: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StopExecution {
    pub outcomes: Vec<SignalOutcome>,
}

/// Revalidates each exact process fingerprint immediately before sending `SIGTERM`.
pub fn execute_graceful_stop<B: SignalBackend>(
    plan: &StopPlan,
    confirmation: Confirmation,
    backend: &mut B,
) -> StopExecution {
    let skipped = match confirmation {
        Confirmation::NotApproved => Some(SignalOutcomeKind::NotApproved),
        Confirmation::Approved if !plan.issues.is_empty() => Some(SignalOutcomeKind::PlanHasIssues),
        Confirmation::Approved => None,
    };
    if let Some(kind) = skipped {
        return StopExecution {
            outcomes: plan
                .targets
                .iter()
                .cloned()
                .map(|target| SignalOutcome {
                    target,
                    kind: kind.clone(),
                    sigterm_attempts: 0,
                    retry_issue: None,
                })
                .collect(),
        };
    }

    let mut outcomes = plan
        .targets
        .iter()
        .cloned()
        .map(|target| {
            let kind = match backend.current_process(target.identity.pid) {
                Ok(None) => SignalOutcomeKind::NotRunning,
                Ok(Some(observed)) if observed.identity != target.identity => {
                    SignalOutcomeKind::IdentityChanged {
                        observed: observed.identity,
                    }
                }
                Ok(Some(observed)) if observed != target => {
                    SignalOutcomeKind::FingerprintChanged { observed }
                }
                Ok(Some(_)) => match backend.send_sigterm(target.identity.pid) {
                    Ok(()) => SignalOutcomeKind::SigtermSent,
                    Err(detail) => SignalOutcomeKind::SignalFailed { detail },
                },
                Err(detail) => SignalOutcomeKind::RevalidationFailed { detail },
            };
            let sigterm_attempts = u8::from(kind == SignalOutcomeKind::SigtermSent);
            SignalOutcome {
                target,
                kind,
                sigterm_attempts,
                retry_issue: None,
            }
        })
        .collect::<Vec<_>>();

    if outcomes.iter().any(|outcome| outcome.sigterm_attempts == 1) {
        backend.wait_for_sigterm_retry();
    }
    for outcome in outcomes
        .iter_mut()
        .filter(|outcome| outcome.sigterm_attempts == 1)
    {
        let retry = match backend.current_process(outcome.target.identity.pid) {
            Ok(None) => continue,
            Ok(Some(observed)) if observed.identity != outcome.target.identity => Err(format!(
                "retry skipped: PID now has start time {}",
                observed.identity.start_time
            )),
            Ok(Some(observed)) if observed != outcome.target => Err(format!(
                "retry skipped: command/cwd/owner changed to {:?}, {:?}, UID {:?}",
                observed.command, observed.cwd, observed.owner_uid
            )),
            Ok(Some(_)) => backend.send_sigterm(outcome.target.identity.pid),
            Err(detail) => Err(format!("retry revalidation failed: {detail}")),
        };
        match retry {
            Ok(()) => outcome.sigterm_attempts = 2,
            Err(detail) => outcome.retry_issue = Some(detail),
        }
    }
    StopExecution { outcomes }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FollowUpStatus {
    Stopped,
    StillRunning,
    Respawned { replacement: ProcessIdentity },
}

/// Classifies a later process observation for the before/after inspector.
///
/// A caller can pass a replacement identity from either the original PID or a supervisor-aware
/// tree scan; any different identity is reported as a respawn rather than a successful stop.
pub fn classify_follow_up(
    expected: ProcessIdentity,
    observed: Option<ProcessIdentity>,
) -> FollowUpStatus {
    match observed {
        None => FollowUpStatus::Stopped,
        Some(identity) if identity == expected => FollowUpStatus::StillRunning,
        Some(replacement) => FollowUpStatus::Respawned { replacement },
    }
}

/// Production backend. It only offers fresh fingerprint lookup and `SIGTERM`; callers still must
/// pass an explicit approval through [`execute_graceful_stop`].
pub struct SysinfoSignalBackend {
    system: System,
}

impl SysinfoSignalBackend {
    pub fn new() -> Self {
        Self {
            system: System::new(),
        }
    }
}

impl Default for SysinfoSignalBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl SignalBackend for SysinfoSignalBackend {
    fn current_process(&mut self, pid: u32) -> Result<Option<StopTarget>, String> {
        let pid = Pid::from_u32(pid);
        let refresh_kind = ProcessRefreshKind::nothing()
            .with_user(UpdateKind::Always)
            .with_cmd(UpdateKind::Always)
            .with_cwd(UpdateKind::Always)
            .with_exe(UpdateKind::Always);
        self.system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&[pid]),
            true,
            refresh_kind,
        );
        Ok(self.system.process(pid).map(|process| StopTarget {
            identity: ProcessIdentity {
                pid: pid.as_u32(),
                start_time: process.start_time(),
            },
            command: if process.cmd().is_empty() {
                process.name().to_string_lossy().into_owned()
            } else {
                join_os_strings(process.cmd())
            },
            cwd: process.cwd().map(|cwd| cwd.display().to_string()),
            owner_uid: process_user_id(process),
        }))
    }

    fn send_sigterm(&mut self, pid: u32) -> Result<(), String> {
        let pid = Pid::from_u32(pid);
        let Some(process) = self.system.process(pid) else {
            return Err("process disappeared before SIGTERM".to_owned());
        };
        match process.kill_with(Signal::Term) {
            Some(true) => Ok(()),
            Some(false) => Err("operating system rejected SIGTERM".to_owned()),
            None => Err("SIGTERM is not supported on this platform".to_owned()),
        }
    }

    fn wait_for_sigterm_retry(&mut self) {
        thread::sleep(Duration::from_millis(750));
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

fn join_os_strings(values: &[impl AsRef<OsStr>]) -> String {
    values
        .iter()
        .map(|value| value.as_ref().to_string_lossy())
        .collect::<Vec<_>>()
        .join(" ")
}

fn is_docker_intermediary(command: &str) -> bool {
    command.contains("com.docker")
        || command.contains("docker desktop")
        || command.contains("vpnkit")
        || command.contains("containerd")
        || command.contains("com.apple.virtualization.virtualmachine")
}

fn is_virtualization_intermediary(command: &str) -> bool {
    [
        "qemu",
        "vmware",
        "virtualbox",
        "orbstack",
        "orb stack",
        "colima",
        "lima",
        "vzvirtualmachine",
        "virtualization.framework",
    ]
    .iter()
    .any(|marker| command.contains(marker))
}
