use super::dashboard::{cut, paint, section};
use super::{CYAN, CheckState, DIM, GREEN, RED, TuiNode, TuiState, YELLOW, find_node};
use crate::control::ProtectedReason;
use crate::memory;
use crate::render::SystemSummary;

pub(crate) fn append_inspector(
    state: &TuiState,
    system: &SystemSummary,
    lines: &mut Vec<String>,
    width: usize,
    detail_limit: usize,
    color: bool,
) {
    let Some(id) = state.cursor.as_deref() else {
        return;
    };
    let Some(node) = find_node(&state.roots, id) else {
        return;
    };
    let read_only = state.check_state(id) == CheckState::Disabled;
    let monitor_trend = state.source_history.get(&node.label).map(String::as_str);

    lines.push(String::new());
    lines.push(section(
        &format!("❊ Details · {}", node.label),
        width,
        color,
    ));
    for detail in inspector_rows(
        node,
        system.memory_total_bytes,
        read_only,
        monitor_trend,
        color,
    )
    .into_iter()
    .take(detail_limit)
    {
        lines.push(cut(&detail, width));
    }
}

fn inspector_rows(
    node: &TuiNode,
    total_memory_bytes: u64,
    read_only: bool,
    monitor_trend: Option<&str>,
    color: bool,
) -> Vec<String> {
    let mut rows = vec![detail_row(
        "Status",
        &status_explanation(&node.confidence, read_only, node.protected_reason, color),
    )];
    if let Some(reason) = node.protected_reason {
        rows.push(detail_row(
            "Why",
            &protection_explanation(reason, &node.confidence),
        ));
    }
    rows.push(detail_row("CPU", &cpu_explanation(node, color)));
    if let Some(gpu) = node.gpu_percent.filter(|&g| g >= 0.1) {
        let shade = crate::render::gpu_utilization_color(gpu);
        rows.push(detail_row(
            "GPU",
            &paint(
                &format!("{gpu:.1}% active time · IOKit IOAccelerator"),
                shade,
                color,
            ),
        ));
    }
    if node.id == "source:docker"
        && let Some(reading) = node
            .evidence
            .iter()
            .find_map(|e| e.strip_prefix("Container CPU "))
    {
        let (cpu, name) = reading.split_once(" · ").unwrap_or((reading, ""));
        let age = node
            .evidence
            .iter()
            .find_map(|e| e.strip_prefix("Container sample "))
            .and_then(|e| e.split(" · ").next())
            .unwrap_or("age unavailable");
        rows.push(detail_row("Guest CPU", &format!("{cpu} · {age} · {name}")));
    }
    rows.extend([
        detail_row("Memory", &memory_details(node, total_memory_bytes, color)),
        detail_row("Workload", &workload_explanation(node)),
    ]);
    if let Some(trend) = monitor_trend {
        rows.push(detail_row("Monitor", &paint(trend, CYAN, color)));
    }
    rows.extend(inspector_evidence(node, color));
    rows
}

pub(crate) fn system_memory_summary(system: &SystemSummary) -> Option<String> {
    if system.memory_total_bytes == 0 {
        return None;
    }
    Some(format!(
        "Memory  {} installed · app use below",
        memory::capacity(system.memory_total_bytes)
    ))
}

pub(crate) fn memory_cell(node: &TuiNode) -> &str {
    if has_shared_memory(node) {
        "Shared"
    } else if has_unavailable_memory(node) {
        "—"
    } else {
        &node.rss
    }
}

fn memory_details(node: &TuiNode, total_memory_bytes: u64, color: bool) -> String {
    let trend = memory_explanation(&node.memory_trend, color);
    if has_shared_memory(node) {
        return format!("Shared · raw RSS {} · {trend}", node.rss);
    }
    if has_unavailable_memory(node) {
        return "Unavailable · owned by another user".to_owned();
    }
    match memory::share(node.memory_bytes, total_memory_bytes) {
        Some(share) => format!("{} · {share} · {trend}", node.rss),
        None => format!("{} · {trend}", node.rss),
    }
}

fn has_unavailable_memory(node: &TuiNode) -> bool {
    node.memory_bytes == 0
        && matches!(
            node.protected_reason,
            Some(ProtectedReason::ForeignOrUnknownOwner | ProtectedReason::SystemProcess)
        )
}

fn has_shared_memory(node: &TuiNode) -> bool {
    matches!(
        node.protected_reason,
        Some(
            ProtectedReason::WindowServerIntermediary
                | ProtectedReason::DockerIntermediary
                | ProtectedReason::VirtualizationIntermediary
        )
    )
}

fn detail_row(label: &str, value: &str) -> String {
    format!("  {label:<10}{value}")
}

fn status_explanation(
    confidence: &str,
    read_only: bool,
    protected_reason: Option<ProtectedReason>,
    color: bool,
) -> String {
    if protected_reason.is_some() {
        return format!(
            "{} · Can't stop from Ferret",
            paint("Protected", YELLOW, color)
        );
    }
    let (status, shade) = match confidence {
        "OBSERVED" => ("Directly identified", GREEN),
        "LIKELY" => ("Likely related · not proven", YELLOW),
        "UNKNOWN" => ("Heat source not identified", DIM),
        other => return format!("Evidence level {other}"),
    };
    let control = if read_only {
        "Read-only"
    } else {
        "Can stop after confirmation"
    };
    format!("{} · {control}", paint(status, shade, color))
}

fn protection_explanation(reason: ProtectedReason, confidence: &str) -> String {
    match reason {
        ProtectedReason::FerretSelf => "Ferret never stops itself".to_owned(),
        ProtectedReason::ReservedPid => "Critical macOS process".to_owned(),
        ProtectedReason::SystemProcess => {
            "Owned by macOS; stopping it may disrupt the system".to_owned()
        }
        ProtectedReason::ExplicitlyProtected => "Ferret's own active process".to_owned(),
        ProtectedReason::ForeignOrUnknownOwner => {
            "Owned by another user, or its owner is unavailable".to_owned()
        }
        ProtectedReason::UncertainAttribution if confidence == "LIKELY" => {
            "Connection to this workload is likely, not proven".to_owned()
        }
        ProtectedReason::UncertainAttribution => {
            "Workload identity is not reliable enough to stop".to_owned()
        }
        ProtectedReason::WindowServerIntermediary => {
            "Shared macOS display renderer; stopping it ends the login session".to_owned()
        }
        ProtectedReason::DockerIntermediary => {
            "Shared Docker backend; stop the responsible container with Docker instead".to_owned()
        }
        ProtectedReason::VirtualizationIntermediary => {
            "Shared virtual machine; choose the workload inside it instead".to_owned()
        }
    }
}

fn cpu_explanation(node: &TuiNode, color: bool) -> String {
    let recent = format!("{:.1}%", node.cpu_percent);
    let value = match current_cpu(&node.evidence) {
        Some(current) if current != recent => format!("{recent} recent · {current} now"),
        Some(current) => format!("{current} now"),
        None => format!("{recent} now"),
    };
    let shade = if node.cpu_percent >= 100.0 {
        RED
    } else if node.cpu_percent >= 40.0 {
        YELLOW
    } else {
        GREEN
    };
    paint(&value, shade, color)
}

fn current_cpu(evidence: &[String]) -> Option<String> {
    evidence.iter().find_map(|item| {
        item.strip_suffix(" CPU in current sample")
            .map(str::to_owned)
    })
}

fn workload_explanation(node: &TuiNode) -> String {
    let runtime = if node.runtime == "unavailable" {
        "Runtime unavailable".to_owned()
    } else {
        format!("Running {}", node.runtime)
    };
    if let Some(count) = process_count(&node.evidence) {
        return format!("{count} · {runtime}");
    }
    if let Some(identity) = process_identity(&node.evidence) {
        return format!("{identity} · {runtime}");
    }
    runtime
}

fn process_count(evidence: &[String]) -> Option<String> {
    evidence.iter().find_map(|item| {
        let value = item
            .strip_suffix(" processes")
            .or_else(|| item.strip_suffix(" process"))?;
        value
            .parse::<usize>()
            .ok()
            .map(|count| format!("{count} process{}", if count == 1 { "" } else { "es" }))
    })
}

fn process_identity(evidence: &[String]) -> Option<String> {
    let item = evidence.iter().find(|item| item.starts_with("PID "))?;
    let mut parts = item.split(" · ");
    let pid = parts.next()?;
    let parent = parts.next().filter(|part| part.starts_with("PPID "));
    Some(match parent {
        Some(parent) => format!("{pid} · {}", parent.replace("PPID", "parent")),
        None => pid.to_owned(),
    })
}

fn memory_explanation(value: &str, color: bool) -> String {
    match value {
        "STABLE" => "Stable".to_owned(),
        "GROWING" => paint("Growing", YELLOW, color),
        "POSSIBLE LEAK" => paint("⚠ SUSPECTED LEAK", YELLOW, color),
        other if other.starts_with('+') => paint(
            &format!("Growing {}", other.replace("/m", "/min")),
            YELLOW,
            color,
        ),
        other => other.to_owned(),
    }
}

fn inspector_evidence(node: &TuiNode, color: bool) -> Vec<String> {
    let mut growing_pids = Vec::new();
    let mut possible_leak_pids = Vec::new();
    let mut details = Vec::new();

    for evidence in &node.evidence {
        if let Some(pid) = signal_pid(evidence, "GROWING MEMORY · PID ") {
            growing_pids.push(pid);
            continue;
        }
        if let Some(pid) = signal_pid(evidence, "POSSIBLE LEAK · PID ") {
            possible_leak_pids.push(pid);
            continue;
        }
        if evidence.starts_with("PID ")
            || evidence.ends_with(" CPU in current sample")
            || evidence.ends_with(" GPU in current sample")
            || evidence.ends_with(" process")
            || evidence.ends_with(" processes")
        {
            continue;
        }
        if let Some(detail) = humanize_evidence(evidence) {
            details.push(detail);
        }
    }

    let mut grouped = Vec::new();
    if !possible_leak_pids.is_empty() {
        grouped.push(detail_row(
            "Evidence",
            &paint(
                &format!(
                    "⚠ Suspected leak · process{} {} · tracked for at least 10m",
                    if possible_leak_pids.len() == 1 {
                        ""
                    } else {
                        "es"
                    },
                    possible_leak_pids.join(", ")
                ),
                YELLOW,
                color,
            ),
        ));
    }
    if !growing_pids.is_empty() {
        grouped.push(detail_row(
            "Evidence",
            &paint(
                &format!(
                    "Memory growing · process{} {}",
                    if growing_pids.len() == 1 { "" } else { "es" },
                    growing_pids.join(", ")
                ),
                YELLOW,
                color,
            ),
        ));
    }
    details.sort_by_key(|detail| inspector_detail_priority(detail));
    grouped.extend(details.into_iter().map(|detail| {
        let (label, value) = split_inspector_detail(&detail);
        detail_row(label, value)
    }));
    grouped
}

fn inspector_detail_priority(detail: &str) -> usize {
    [
        "Process ",
        "Container ",
        "CPU trend",
        "GPU trend",
        "Memory trend",
        "Disk activity",
        "Folder ",
        "Owner UID",
    ]
    .iter()
    .position(|prefix| detail.starts_with(prefix))
    .unwrap_or(usize::MAX)
}

fn split_inspector_detail(detail: &str) -> (&str, &str) {
    for (prefix, label) in [
        ("Process ", "Process"),
        ("CPU trend ", "CPU trend"),
        ("GPU trend ", "GPU trend"),
        ("Memory trend ", "Mem trend"),
        ("Disk activity ", "Disk"),
        ("Folder ", "Folder"),
        ("Owner UID ", "Owner"),
    ] {
        if let Some(value) = detail.strip_prefix(prefix) {
            return (label, value);
        }
    }
    ("Evidence", detail)
}

fn signal_pid(evidence: &str, prefix: &str) -> Option<String> {
    evidence
        .strip_prefix(prefix)
        .and_then(|rest| rest.split_whitespace().next())
        .map(str::to_owned)
}

pub(crate) fn inline_row_badges(node: &TuiNode) -> String {
    let mut badges = Vec::new();
    if let Some(gpu) = node.gpu_percent.filter(|&g| g >= 1.0) {
        badges.push(format!("GPU {gpu:.0}%"));
    }
    for (prefix, label) in [
        ("STUCK", "STUCK"),
        ("ORPHAN", "ORPHAN"),
        ("ZOMBIE", "ZOMBIE"),
    ] {
        if node.evidence.iter().any(|item| item.starts_with(prefix)) {
            badges.push(label.to_owned());
        }
    }
    if badges.is_empty() {
        String::new()
    } else {
        format!(" · {}", badges.join(" · "))
    }
}

fn humanize_evidence(evidence: &str) -> Option<String> {
    if evidence.contains("-sample average") {
        return None;
    }
    let detail = evidence
        .replace("CPU in current sample", "CPU now")
        .replace("RSS in current sample", "memory now")
        .replace("1 samples available", "1 reading since Ferret opened")
        .replace("1 samples", "1 reading since Ferret opened")
        .replace(" samples available", " readings since Ferret opened")
        .replace(" samples", " readings since Ferret opened")
        .replace("CPU history", "CPU trend")
        .replace("GPU history", "GPU trend")
        .replace("RSS history", "Memory trend")
        .replace("I/O history", "Disk activity")
        .replace("HOT CPU", "Sustained CPU activity")
        .replace("HOT GPU", "Sustained GPU activity")
        .replace("STUCK", "⚠ Stuck command")
        .replace("ORPHAN", "⚠ Orphan worker")
        .replace("ZOMBIE", "OS zombie (defunct)")
        .replace("HEAVY I/O", "Heavy disk activity")
        .replace("RESPAWNING", "Restarting")
        .replace("PPID", "parent")
        .replace("cwd ", "Folder ")
        .replace("owner UID", "Owner UID");
    Some(if let Some(rest) = detail.strip_prefix("PID ") {
        format!("Process {rest}")
    } else {
        detail
    })
}
