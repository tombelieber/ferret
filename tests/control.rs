use std::collections::HashMap;

use ferret::control::{
    Actionability, AttributionConfidence, Confirmation, FollowUpStatus, PlanIssue, ProcessIdentity,
    ProcessNode, ProcessProtection, ProtectedReason, SignalBackend, SignalOutcomeKind, StopTarget,
    actionability, classify_follow_up, execute_graceful_stop, plan_graceful_stop,
};

fn identity(pid: u32) -> ProcessIdentity {
    ProcessIdentity {
        pid,
        start_time: u64::from(pid) * 100,
    }
}

fn node(pid: u32, parent_pid: Option<u32>) -> ProcessNode {
    ProcessNode {
        identity: identity(pid),
        parent_pid,
        command: format!("bun worker-{pid}.js"),
        cwd: Some("/tmp/ferret".to_owned()),
        owner_uid: Some(501),
        confidence: AttributionConfidence::Observed,
        protection: ProcessProtection::default(),
    }
}

fn observed(pid: u32) -> StopTarget {
    StopTarget {
        identity: identity(pid),
        command: format!("bun worker-{pid}.js"),
        cwd: Some("/tmp/ferret".to_owned()),
        owner_uid: Some(501),
    }
}

#[derive(Default)]
struct FakeBackend {
    live: HashMap<u32, StopTarget>,
    revalidation_error: Option<String>,
    signal_error: Option<String>,
    signaled: Vec<u32>,
    survive_first_sigterm: bool,
    replacement_after_first: Option<StopTarget>,
}

impl SignalBackend for FakeBackend {
    fn current_process(&mut self, pid: u32) -> Result<Option<StopTarget>, String> {
        if let Some(error) = self.revalidation_error.clone() {
            return Err(error);
        }
        Ok(self.live.get(&pid).cloned())
    }

    fn send_sigterm(&mut self, pid: u32) -> Result<(), String> {
        self.signaled.push(pid);
        if let Some(error) = self.signal_error.clone() {
            return Err(error);
        }
        if self.signaled.iter().filter(|sent| **sent == pid).count() == 1
            && let Some(replacement) = self.replacement_after_first.clone()
        {
            self.live.insert(pid, replacement);
            return Ok(());
        }
        if !self.survive_first_sigterm
            || self.signaled.iter().filter(|sent| **sent == pid).count() > 1
        {
            self.live.remove(&pid);
        }
        Ok(())
    }
}

#[test]
fn parent_selection_deduplicates_children_and_stops_descendants_first() {
    let nodes = vec![node(10, None), node(11, Some(10)), node(12, Some(11))];
    let plan = plan_graceful_stop(&nodes, &[identity(10), identity(11), identity(10)]);

    assert!(plan.issues.is_empty());
    assert!(plan.is_executable());
    assert_eq!(
        plan.targets
            .iter()
            .map(|target| target.identity.pid)
            .collect::<Vec<_>>(),
        vec![12, 11, 10]
    );
}

#[test]
fn protected_nodes_are_rejected_with_a_specific_reason() {
    let cases = vec![
        (node(0, None), ProtectedReason::ReservedPid),
        (node(1, None), ProtectedReason::ReservedPid),
        (
            ProcessNode {
                protection: ProcessProtection {
                    is_ferret: true,
                    ..ProcessProtection::default()
                },
                ..node(10, None)
            },
            ProtectedReason::FerretSelf,
        ),
        (
            ProcessNode {
                protection: ProcessProtection {
                    is_system: true,
                    ..ProcessProtection::default()
                },
                ..node(11, None)
            },
            ProtectedReason::SystemProcess,
        ),
        (
            ProcessNode {
                protection: ProcessProtection {
                    is_explicitly_protected: true,
                    ..ProcessProtection::default()
                },
                ..node(12, None)
            },
            ProtectedReason::ExplicitlyProtected,
        ),
        (
            ProcessNode {
                protection: ProcessProtection {
                    is_foreign_or_unknown_owner: true,
                    ..ProcessProtection::default()
                },
                ..node(16, None)
            },
            ProtectedReason::ForeignOrUnknownOwner,
        ),
        (
            ProcessNode {
                confidence: AttributionConfidence::Likely,
                ..node(13, None)
            },
            ProtectedReason::UncertainAttribution,
        ),
        (
            ProcessNode {
                command: "WindowServer".to_owned(),
                ..node(14, None)
            },
            ProtectedReason::WindowServerIntermediary,
        ),
        (
            ProcessNode {
                command: "com.docker.backend".to_owned(),
                ..node(15, None)
            },
            ProtectedReason::DockerIntermediary,
        ),
        (
            ProcessNode {
                command: "qemu-system-aarch64 -machine virt".to_owned(),
                ..node(17, None)
            },
            ProtectedReason::VirtualizationIntermediary,
        ),
    ];

    for (node, expected) in cases {
        assert_eq!(actionability(&node), Actionability::Protected(expected));
        let plan = plan_graceful_stop(std::slice::from_ref(&node), &[node.identity]);
        assert_eq!(plan.targets, Vec::new());
        assert_eq!(
            plan.issues,
            vec![PlanIssue::Protected {
                selected: node.identity,
                target: node.identity,
                reason: expected,
            }]
        );
    }
}

#[test]
fn intermediary_reason_wins_over_generic_uncertain_attribution() {
    let docker = ProcessNode {
        command: "com.docker.backend".to_owned(),
        confidence: AttributionConfidence::Likely,
        ..node(18, None)
    };
    let window_server = ProcessNode {
        command: "WindowServer".to_owned(),
        confidence: AttributionConfidence::Likely,
        ..node(19, None)
    };

    assert_eq!(
        actionability(&docker),
        Actionability::Protected(ProtectedReason::DockerIntermediary)
    );
    assert_eq!(
        actionability(&window_server),
        Actionability::Protected(ProtectedReason::WindowServerIntermediary)
    );
}

#[test]
fn protected_descendant_blocks_the_whole_parent_subtree() {
    let mut protected_child = node(11, Some(10));
    protected_child.confidence = AttributionConfidence::Unknown;
    let plan = plan_graceful_stop(&[node(10, None), protected_child.clone()], &[identity(10)]);

    assert!(!plan.is_executable());
    assert!(plan.targets.is_empty());
    assert_eq!(
        plan.issues,
        vec![PlanIssue::Protected {
            selected: identity(10),
            target: protected_child.identity,
            reason: ProtectedReason::UncertainAttribution,
        }]
    );
}

#[test]
fn confirmation_is_required_before_the_backend_is_touched() {
    let plan = plan_graceful_stop(&[node(10, None)], &[identity(10)]);
    let mut backend = FakeBackend {
        live: HashMap::from([(10, observed(10))]),
        ..FakeBackend::default()
    };

    let result = execute_graceful_stop(&plan, Confirmation::NotApproved, &mut backend);

    assert!(backend.signaled.is_empty());
    assert_eq!(result.outcomes[0].kind, SignalOutcomeKind::NotApproved);
}

#[test]
fn any_protected_selection_fails_closed_for_the_entire_confirmation() {
    let protected = ProcessNode {
        command: "WindowServer".to_owned(),
        ..node(11, None)
    };
    let plan = plan_graceful_stop(
        &[node(10, None), protected.clone()],
        &[identity(10), identity(11)],
    );
    let mut backend = FakeBackend {
        live: HashMap::from([(10, observed(10))]),
        ..FakeBackend::default()
    };

    let result = execute_graceful_stop(&plan, Confirmation::Approved, &mut backend);

    assert!(matches!(plan.issues[0], PlanIssue::Protected { .. }));
    assert!(backend.signaled.is_empty());
    assert_eq!(result.outcomes[0].kind, SignalOutcomeKind::PlanHasIssues);
}

#[test]
fn revalidates_identity_before_sigterm_and_never_signals_reused_pids() {
    let plan = plan_graceful_stop(&[node(10, None)], &[identity(10)]);
    let mut replacement = observed(10);
    replacement.identity.start_time = 9_999;
    let mut backend = FakeBackend {
        live: HashMap::from([(10, replacement.clone())]),
        ..FakeBackend::default()
    };

    let result = execute_graceful_stop(&plan, Confirmation::Approved, &mut backend);

    assert!(backend.signaled.is_empty());
    assert_eq!(
        result.outcomes[0].kind,
        SignalOutcomeKind::IdentityChanged {
            observed: replacement.identity
        }
    );
}

#[test]
fn revalidates_full_fingerprint_and_never_signals_changed_process_metadata() {
    let plan = plan_graceful_stop(&[node(10, None)], &[identity(10)]);
    let mut replacement = observed(10);
    replacement.command = "bun replacement.js".to_owned();
    replacement.cwd = Some("/tmp/replacement".to_owned());
    replacement.owner_uid = Some(502);
    let mut backend = FakeBackend {
        live: HashMap::from([(10, replacement.clone())]),
        ..FakeBackend::default()
    };

    let result = execute_graceful_stop(&plan, Confirmation::Approved, &mut backend);

    assert!(backend.signaled.is_empty());
    assert_eq!(
        result.outcomes[0].kind,
        SignalOutcomeKind::FingerprintChanged {
            observed: replacement
        }
    );
}

#[test]
fn sends_only_sigterm_after_approval_and_reports_follow_up_states() {
    let plan = plan_graceful_stop(&[node(10, None)], &[identity(10)]);
    let mut backend = FakeBackend {
        live: HashMap::from([(10, observed(10))]),
        ..FakeBackend::default()
    };

    let result = execute_graceful_stop(&plan, Confirmation::Approved, &mut backend);

    assert_eq!(backend.signaled, vec![10]);
    assert_eq!(result.outcomes[0].kind, SignalOutcomeKind::SigtermSent);
    assert_eq!(
        classify_follow_up(identity(10), None),
        FollowUpStatus::Stopped
    );
    assert_eq!(
        classify_follow_up(identity(10), Some(identity(10))),
        FollowUpStatus::StillRunning
    );
    let replacement = ProcessIdentity {
        pid: 18,
        start_time: 1_800,
    };
    assert_eq!(
        classify_follow_up(identity(10), Some(replacement)),
        FollowUpStatus::Respawned { replacement }
    );
}

#[test]
fn retries_the_same_frozen_identity_once_when_the_first_sigterm_does_not_stop_it() {
    let plan = plan_graceful_stop(&[node(10, None)], &[identity(10)]);
    let mut backend = FakeBackend {
        live: HashMap::from([(10, observed(10))]),
        survive_first_sigterm: true,
        ..FakeBackend::default()
    };

    let result = execute_graceful_stop(&plan, Confirmation::Approved, &mut backend);

    assert_eq!(backend.signaled, vec![10, 10]);
    assert_eq!(result.outcomes[0].kind, SignalOutcomeKind::SigtermSent);
    assert_eq!(result.outcomes[0].sigterm_attempts, 2);
    assert_eq!(result.outcomes[0].retry_issue, None);
}

#[test]
fn never_retries_a_pid_whose_fingerprint_changed_after_the_first_sigterm() {
    let plan = plan_graceful_stop(&[node(10, None)], &[identity(10)]);
    let mut replacement = observed(10);
    replacement.command = "bun replacement.js".to_owned();
    let mut backend = FakeBackend {
        live: HashMap::from([(10, observed(10))]),
        replacement_after_first: Some(replacement),
        ..FakeBackend::default()
    };

    let result = execute_graceful_stop(&plan, Confirmation::Approved, &mut backend);

    assert_eq!(backend.signaled, vec![10]);
    assert_eq!(result.outcomes[0].sigterm_attempts, 1);
    assert!(
        result.outcomes[0]
            .retry_issue
            .as_deref()
            .is_some_and(|detail| detail.contains("retry skipped: command/cwd/owner changed"))
    );
}
