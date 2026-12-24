use std::fmt::Write as _;

use crate::clipboard::ClipboardBackend;
use crate::memory;
use crate::render::SystemSummary;
use crate::thermal::ThermalState;
use crate::tui::{TuiNode, TuiState, TuiTab, node_process_count};

/// Copies either the 24h Advisor AI brief (when on the Advisor tab) or the live
/// diagnostic report to the clipboard and returns a compact status notice.
pub fn copy_tui_export<C: ClipboardBackend>(
    state: &TuiState,
    gpu: Option<crate::gpu::GpuSummary>,
    thermal: &ThermalState,
    clipboard: &mut C,
) -> String {
    if state.tab() == TuiTab::Advisor {
        return match state.advisor() {
            Some(advisor) => match clipboard.copy_text(&advisor.brief_text) {
                Ok(()) => format!(
                    "✓ Copied 24h AI brief · {} finding(s)",
                    advisor.findings.len()
                ),
                Err(error) => format!("⚠ Copy failed · {error}"),
            },
            None => "⚠ No 24h advisor history to copy".to_owned(),
        };
    }
    let report = diagnostic_report(state, &SystemSummary::current_with_gpu(gpu), thermal);
    match clipboard.copy_text(&report.text) {
        Ok(()) => format!(
            "✓ Copied for AI · {} · {} process{}",
            report.focus_label,
            report.process_count,
            if report.process_count == 1 { "" } else { "es" }
        ),
        Err(error) => format!("⚠ Copy failed · {error}"),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagnosticReport {
    pub text: String,
    pub focus_label: String,
    pub process_count: usize,
}

/// Builds a privacy-conscious, plain-text snapshot for pasting into an AI.
/// It deliberately omits full commands, arguments, working directories, and
/// owner details because those fields can contain local paths or secrets.
pub fn diagnostic_report(
    state: &TuiState,
    system: &SystemSummary,
    thermal: &ThermalState,
) -> DiagnosticReport {
    let focused = focused_root(state);
    let focus_label = focused
        .map(|node| node.label.clone())
        .unwrap_or_else(|| "No heat source available".to_owned());
    let process_count = focused.map(node_process_count).unwrap_or(0);
    let mut text = String::from("Ferret AI diagnostic report\n\n");
    let _ = writeln!(
        text,
        "System: {} logical cores · {} installed memory",
        system.logical_cores,
        memory::capacity(system.memory_total_bytes)
    );
    let _ = writeln!(
        text,
        "Load: {:.2} / {:.2} / {:.2}",
        system.load_one, system.load_five, system.load_fifteen
    );
    let _ = writeln!(
        text,
        "Thermal: {} · source {}",
        thermal.label, thermal.source
    );
    if let Some(gpu) = system.gpu
        && let Some(line) = crate::render::gpu_summary_line(&gpu)
    {
        let _ = writeln!(
            text,
            "GPU: {} ({})",
            line.trim_start_matches("GPU").trim(),
            gpu.source
        );
    }
    text.push_str("\nMeasurement notes:\n");
    text.push_str(
        "- Rank #1 is the strongest recent CPU + GPU activity heat proxy, not measured watts.\n",
    );
    text.push_str("- GPU percentages come from macOS IOKit IOAccelerator active time; they are activity evidence, not measured watts.\n");
    text.push_str("- CPU can exceed 100% because multiple cores can work at once.\n");
    text.push_str(
        "- Group memory is aggregate RSS; shared pages can overlap, so it is not unique physical memory.\n",
    );
    text.push_str("- Group totals use raw bytes; on-screen process rows are rounded to 0.1 GB.\n");

    text.push_str("\nHeat sources:\n");
    if state.roots().is_empty() {
        text.push_str("- none observed\n");
    }
    for (index, root) in state.roots().iter().enumerate() {
        let gpu_part = root
            .gpu_percent
            .filter(|&g| g >= 0.1)
            .map(|g| format!(" | GPU {g:.1}%"))
            .unwrap_or_default();
        let anomaly_part = anomaly_badges(&root.evidence);
        let _ = writeln!(
            text,
            "#{}({}) {} | recent CPU {:.1}%{gpu_part}{anomaly_part} | aggregate RSS {} ({} bytes) | memory trend {} | evidence {}",
            index + 1,
            node_process_count(root),
            root.label,
            root.cpu_percent,
            root.rss,
            root.memory_bytes,
            root.memory_trend,
            root.confidence,
        );
        for evidence in root.evidence.iter().filter(|e| e.starts_with("Container ")) {
            let _ = writeln!(text, "  {evidence}");
        }
    }

    if let Some(root) = focused {
        let listed_sum = process_memory_sum(root);
        let difference = i128::from(root.memory_bytes) - i128::from(listed_sum);
        let _ = writeln!(text, "\nFocused source: {}", root.label);
        let _ = writeln!(
            text,
            "Memory accounting: group raw: {} bytes · listed process raw sum: {} bytes · difference: {} bytes",
            root.memory_bytes, listed_sum, difference
        );
        text.push_str("Complete focused process tree (including rows not visible on screen):\n");
        if root.children.is_empty() {
            text.push_str("- no child process rows available\n");
        } else {
            for child in &root.children {
                write_process_tree(&mut text, child, 0);
            }
        }
    }

    text.push_str("\nAI task:\n");
    text.push_str(
        "Explain what is most likely heating this Mac, why this workload has many processes, whether the evidence suggests a leak, and the safest next checks. Distinguish normal multi-process architecture from sustained growth. Do not recommend stopping protected macOS or shared intermediary processes.\n",
    );

    DiagnosticReport {
        text,
        focus_label,
        process_count,
    }
}

fn focused_root(state: &TuiState) -> Option<&TuiNode> {
    let cursor = state.cursor();
    state
        .roots()
        .iter()
        .find(|root| cursor.is_some_and(|id| contains_id(root, id)))
        .or_else(|| state.roots().first())
}

fn contains_id(node: &TuiNode, id: &str) -> bool {
    node.id == id || node.children.iter().any(|child| contains_id(child, id))
}

fn process_memory_sum(node: &TuiNode) -> u64 {
    let own = if node.id.starts_with("process:") || node.target.is_some() {
        node.memory_bytes
    } else {
        0
    };
    node.children.iter().fold(own, |total, child| {
        total.saturating_add(process_memory_sum(child))
    })
}

fn write_process_tree(text: &mut String, node: &TuiNode, depth: usize) {
    let indent = "  ".repeat(depth);
    let pid = node.target.as_ref().map(|target| target.pid).or_else(|| {
        node.id
            .strip_prefix("process:")?
            .split(':')
            .next()?
            .parse()
            .ok()
    });
    let identity = pid.map(|pid| format!("PID {pid} · ")).unwrap_or_default();
    let gpu_part = node
        .gpu_percent
        .filter(|&g| g >= 0.1)
        .map(|g| format!(" | GPU {g:.1}%"))
        .unwrap_or_default();
    let anomaly_part = anomaly_badges(&node.evidence);
    let _ = writeln!(
        text,
        "{indent}- {identity}{} | CPU {:.1}%{gpu_part}{anomaly_part} | RSS {} ({} bytes) | runtime {} | memory trend {}",
        node.label, node.cpu_percent, node.rss, node.memory_bytes, node.runtime, node.memory_trend,
    );
    for child in &node.children {
        write_process_tree(text, child, depth + 1);
    }
}

fn anomaly_badges(evidence: &[String]) -> String {
    let mut tags = Vec::new();
    for (prefix, label) in [
        ("STUCK", "STUCK"),
        ("ORPHAN", "ORPHAN"),
        ("ZOMBIE", "ZOMBIE"),
        ("HOT GPU", "HOT GPU"),
    ] {
        if evidence.iter().any(|item| item.starts_with(prefix)) {
            tags.push(label);
        }
    }
    if tags.is_empty() {
        String::new()
    } else {
        format!(" | flags {}", tags.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use crate::render::SystemSummary;
    use crate::thermal::ThermalState;
    use crate::tui::{TuiNode, TuiState, TuiTarget};

    fn process(pid: u32, label: &str, memory_bytes: u64) -> TuiNode {
        TuiNode {
            id: format!("process:{pid}:1"),
            label: label.to_owned(),
            cpu_percent: 10.0,
            gpu_percent: None,
            runtime: "2m 0s".to_owned(),
            rss: crate::memory::usage(memory_bytes),
            memory_bytes,
            memory_trend: "STABLE".to_owned(),
            confidence: "OBSERVED".to_owned(),
            evidence: Vec::new(),
            target: Some(TuiTarget {
                pid,
                start_time_seconds: 1,
                label: label.to_owned(),
                command: label.to_owned(),
                cwd: None,
                owner_uid: Some(501),
            }),
            protected_reason: None,
            children: Vec::new(),
        }
    }

    #[test]
    fn report_exports_exact_group_accounting_and_the_complete_focused_tree() {
        let children = vec![
            process(10, "Chrome Renderer", 1_340_000_000),
            process(11, "Chrome GPU", 260_000_000),
            process(12, "Chrome Utility", 56_000_000),
        ];
        let state = TuiState::new(vec![TuiNode {
            id: "source:browser-rendering".to_owned(),
            label: "Browser rendering".to_owned(),
            cpu_percent: 72.5,
            gpu_percent: None,
            runtime: "2h 0m".to_owned(),
            rss: "1.7 GB".to_owned(),
            memory_bytes: 1_656_000_000,
            memory_trend: "STABLE".to_owned(),
            confidence: "OBSERVED".to_owned(),
            evidence: vec!["3 processes".to_owned()],
            target: None,
            protected_reason: None,
            children,
        }]);
        let report = super::diagnostic_report(
            &state,
            &SystemSummary {
                load_one: 2.0,
                load_five: 1.5,
                load_fifteen: 1.0,
                logical_cores: 8,
                memory_total_bytes: 16 * 1024 * 1024 * 1024,
                gpu: None,
            },
            &ThermalState {
                label: "Fair".to_owned(),
                detail: "test".to_owned(),
                source: "test",
            },
        );

        assert!(report.text.starts_with("Ferret AI diagnostic report\n"));
        assert!(report.text.contains("#1(3) Browser rendering"));
        assert!(report.text.contains("group raw: 1656000000 bytes"));
        assert!(
            report
                .text
                .contains("listed process raw sum: 1656000000 bytes")
        );
        assert!(report.text.contains("difference: 0 bytes"));
        assert!(report.text.contains("PID 10 · Chrome Renderer"));
        assert!(report.text.contains("PID 11 · Chrome GPU"));
        assert!(report.text.contains("PID 12 · Chrome Utility"));
        assert!(
            report
                .text
                .contains("aggregate RSS; shared pages can overlap")
        );
        assert!(!report.text.contains('\u{1b}'));
        assert_eq!(report.focus_label, "Browser rendering");
        assert_eq!(report.process_count, 3);
    }
}
