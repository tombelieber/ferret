use std::collections::BTreeSet;

use super::advisor_view::{render_advisor_dashboard, render_help_overlay};
use super::inspector::{append_inspector, inline_row_badges, memory_cell, system_memory_summary};
use super::{
    ACTIVE_ROW, BAR_WIDTH, BOLD, CYAN, CheckState, DIM, GREEN, NodeId, PURPLE, RED, RESET,
    ROOTS_PER_WINDOW, TuiNode, TuiSortMode, TuiState, TuiTab, TuiTarget, YELLOW, find_node,
    node_process_count, visible_rows,
};
use crate::render::SystemSummary;
use crate::thermal::ThermalState;

/// Renders a fixed-width interactive view. The caller owns alternate-screen,
/// cursor visibility, colors, and terminal flushing.
pub fn render(state: &TuiState, terminal_width: usize) -> String {
    let width = terminal_width.clamp(48, 160);
    let active_roots = state.active_roots();
    let mut lines = vec![
        cut(
            &format!(
                "❊ Ferret · investigate active workloads · {} selected",
                state.selected.len()
            ),
            width,
        ),
        String::new(),
    ];
    for row in visible_rows(&active_roots, &state.expanded) {
        let Some(node) = find_node(&active_roots, &row.id) else {
            continue;
        };
        let cursor = cursor_marker(state.cursor.as_deref() == Some(row.id.as_str()), false);
        let branch = branch_marker(node, state.is_expanded(&row.id));
        let marker = selection_marker(state.check_state(&row.id), false);
        let indent = "  ".repeat(row.depth);
        lines.push(cut(
            &format!(
                "{cursor} {marker} {}{branch} {}",
                row.tree_prefix, node.label
            ),
            width,
        ));
        lines.push(cut(
            &format!(
                "  {indent}  runtime {} · RSS {} · trend {} · {}",
                node.runtime, node.rss, node.memory_trend, node.confidence
            ),
            width,
        ));
        for evidence in &node.evidence {
            lines.push(cut(&format!("  {indent}  ↳ {evidence}"), width));
        }
    }

    if !state.outcome.is_empty() {
        lines.push(String::new());
        lines.extend(state.outcome.iter().map(|line| cut(line, width)));
    }

    if let Some(confirmation) = &state.confirmation {
        lines.push(String::new());
        lines.push(cut("┌ Confirm graceful stop", width));
        lines.push(cut("│ Exact frozen targets:", width));
        for (index, target) in confirmation.targets.iter().enumerate() {
            lines.extend(confirmation_target_lines(
                target,
                index,
                confirmation.targets.len(),
                width,
            ));
        }
        lines.push(cut("│ Enter confirm · Esc cancel", width));
        lines.push(cut(
            "└ No signal is sent until the caller revalidates this target.",
            width,
        ));
    } else {
        lines.push(String::new());
        lines.push(cut(&key_hints(state.selected.len()), width));
    }
    lines.join("\n") + "\n"
}

/// Renders the live screen using Ferret's compact Mole-inspired visual grammar
/// plus Time-Machine history waveforms and the Tab-switched 24h Advisor view.
pub fn render_dashboard(
    state: &TuiState,
    system: &SystemSummary,
    thermal: &ThermalState,
    terminal_width: usize,
    terminal_height: usize,
    color: bool,
) -> String {
    if state.help_open {
        return render_help_overlay(
            state,
            system,
            thermal,
            terminal_width,
            terminal_height,
            color,
        );
    }
    if state.tab == TuiTab::Advisor {
        return render_advisor_dashboard(
            state,
            system,
            thermal,
            terminal_width,
            terminal_height,
            color,
        );
    }

    let width = terminal_width.clamp(48, 160);
    let bar_width = dashboard_bar_width(width);
    let active_roots = state.active_roots();
    let activity_scale = shared_activity_scale(&active_roots, &state.expanded);
    let window = root_window(&active_roots, state.cursor.as_deref(), ROOTS_PER_WINDOW);
    let source_window = source_window_label(window.clone(), active_roots.len());
    let mut header = system_header_lines(state, system, width, color);

    let mut meta_parts = Vec::new();
    if state.sort_mode != TuiSortMode::Heat {
        meta_parts.push(format!("sort: {}", state.sort_mode.label()));
    }
    if state.paused {
        meta_parts.push("⏸ PAUSED".to_owned());
    }
    if !state.filter_query.is_empty() {
        meta_parts.push(format!("filter: \"{}\"", state.filter_query));
    }
    let meta_suffix = if meta_parts.is_empty() {
        String::new()
    } else {
        format!(" · {}", meta_parts.join(" · "))
    };
    header.extend([
        String::new(),
        section(
            &format!(
                "❊ Heat Sources · {} selected · shared 0–{activity_scale:.0}% scale{source_window}{meta_suffix}",
                state.selected.len(),
            ),
            width,
            color,
        ),
        heat_source_column_header(width, bar_width, color),
    ]);

    let mut body = Vec::new();
    let mut cursor_line = None;
    if active_roots.is_empty() && !state.filter_query.is_empty() {
        body.push(paint(
            &cut(
                &format!(
                    "  No live workloads match \"{}\" (press Esc to clear filter)",
                    state.filter_query
                ),
                width,
            ),
            DIM,
            color,
        ));
    }
    for row in visible_rows(&active_roots[window], &state.expanded) {
        let Some(node) = find_node(&active_roots, &row.id) else {
            continue;
        };
        let cursor = cursor_marker(state.cursor.as_deref() == Some(row.id.as_str()), color);
        let branch = branch_marker(node, state.is_expanded(&row.id));
        let check_state = state.check_state(&row.id);
        let marker = selection_marker(check_state, color);
        let label = format!(
            "{}{branch} {}{}",
            row.tree_prefix,
            node.label,
            inline_row_badges(node)
        );
        let label = match check_state {
            CheckState::Checked => paint(&label, BOLD, color),
            CheckState::Partial => paint(&label, YELLOW, color),
            CheckState::Disabled => paint(&label, DIM, color),
            CheckState::Empty => label,
        };
        let rendered_row = if row.depth == 0 {
            let rank = active_roots
                .iter()
                .position(|root| root.id == row.id)
                .map(|index| format!("#{}({})", index + 1, node_process_count(node)))
                .unwrap_or_default();
            format!(
                "{cursor} {marker} {rank:<8}{}  {:>5}  {:>7} {label}",
                activity_bar(node.cpu_percent, activity_scale, bar_width, color),
                crate::render::format_cpu_cell(node.cpu_percent),
                memory_cell(node),
            )
        } else {
            format!(
                "{cursor} {marker} {:8}{}  {:>5}  {:>7} {label}",
                "",
                activity_bar(node.cpu_percent, activity_scale, bar_width, color),
                crate::render::format_cpu_cell(node.cpu_percent),
                memory_cell(node),
            )
        };
        let is_cursor = state.cursor.as_deref() == Some(row.id.as_str());
        if is_cursor {
            cursor_line = Some(body.len());
        }
        let rendered_row = cut(&rendered_row, width);
        body.push(highlight_active_row(&rendered_row, width, is_cursor, color));
    }

    let height = terminal_height.max(12);
    let mut tail = Vec::new();
    if state.confirmation.is_none() && state.outcome.is_empty() && height >= 24 {
        let detail_limit = if height >= 45 {
            10
        } else if height >= 34 {
            8
        } else {
            6
        };
        append_inspector(state, system, &mut tail, width, detail_limit, color);
    }
    append_status_panel(state, &mut tail, width, color);
    tail.push(String::new());
    tail.push(thermal_footer_line(thermal, width, color));

    let available = height.saturating_sub(header.len() + tail.len()).max(1);
    let start = if body.len() <= available {
        0
    } else {
        cursor_line
            .unwrap_or(0)
            .saturating_sub(available / 2)
            .min(body.len() - available)
    };
    let end = (start + available).min(body.len());
    header.extend(body[start..end].iter().cloned());
    header.extend(tail);
    header.join("\n") + "\n"
}

pub(crate) fn system_header_lines(
    state: &TuiState,
    system: &SystemSummary,
    width: usize,
    color: bool,
) -> Vec<String> {
    let mut header = vec![cut(
        &format!(
            "Load   {:.2} / {:.2} / {:.2}, {} cores",
            system.load_one, system.load_five, system.load_fifteen, system.logical_cores
        ),
        width,
    )];
    if let Some(memory) = system_memory_summary(system) {
        header.push(cut(&memory, width));
    }
    if let Some(gpu) = system.gpu
        && let Some(line) = crate::render::gpu_summary_line(&gpu)
    {
        let shade = gpu
            .device_utilization_percent
            .map(crate::render::gpu_utilization_color)
            .unwrap_or(YELLOW);
        header.push(paint(&cut(&line, width), shade, color));
    }
    if let Some(strip) = &state.history_strip {
        let gpu_part = strip
            .gpu_sparkline
            .as_deref()
            .map(|g| format!("  GPU {g}"))
            .unwrap_or_default();
        let advisor_tag = state
            .advisor
            .as_ref()
            .filter(|a| !a.findings.is_empty())
            .map(|a| {
                format!(
                    " · Tab: {} finding{}",
                    a.findings.len(),
                    if a.findings.len() == 1 { "" } else { "s" }
                )
            })
            .unwrap_or_default();
        let line = format!(
            "History  CPU {}{gpu_part} · last {} ({} readings){advisor_tag}",
            strip.cpu_sparkline, strip.span_label, strip.sample_count
        );
        header.push(paint(&cut(&line, width), CYAN, color));
    }
    header
}

pub(crate) fn thermal_footer_line(thermal: &ThermalState, width: usize, color: bool) -> String {
    let thermal_line = format!("Therm  {} · {}", thermal.label, thermal.source);
    let thermal_color = match thermal.label.as_str() {
        "Critical" | "Serious" => RED,
        "Fair" => YELLOW,
        _ => GREEN,
    };
    paint(&cut(&thermal_line, width), thermal_color, color)
}

fn heat_source_column_header(width: usize, bar_width: usize, color: bool) -> String {
    let labels = format!(
        "{:>10}  {:<bar_width$}  {:<5}  {:>7} {}",
        "RANK(N)", "RECENT CPU", "CPU%", "MEMORY", "SOURCE"
    );
    paint(&cut(&labels, width), DIM, color)
}

fn dashboard_bar_width(width: usize) -> usize {
    BAR_WIDTH.min(width.saturating_sub(35).max(8))
}

fn root_window(
    roots: &[TuiNode],
    cursor: Option<&str>,
    window_size: usize,
) -> std::ops::Range<usize> {
    let total = roots.len();
    if total <= window_size || window_size == 0 {
        return 0..total;
    }
    let cursor_root = cursor
        .and_then(|c| {
            roots
                .iter()
                .position(|root| find_node(std::slice::from_ref(root), c).is_some())
        })
        .unwrap_or(0);
    let start = cursor_root
        .saturating_add(1)
        .saturating_sub(window_size)
        .min(total - window_size);
    start..start + window_size
}

fn source_window_label(window: std::ops::Range<usize>, total: usize) -> String {
    if total <= ROOTS_PER_WINDOW {
        String::new()
    } else {
        format!(" · showing {}–{} of {total}", window.start + 1, window.end)
    }
}

fn append_status_panel(state: &TuiState, lines: &mut Vec<String>, width: usize, color: bool) {
    if state.confirmation.is_none() && !state.outcome.is_empty() {
        lines.push(String::new());
        let start = state
            .outcome_offset
            .min(state.outcome.len().saturating_sub(1));
        let end = (start + 5).min(state.outcome.len());
        lines.extend(
            state.outcome[start..end]
                .iter()
                .map(|line| cut(line, width)),
        );
        if state.outcome.len() > 5 {
            lines.push(cut(
                &format!(
                    "  outcome lines {}–{} of {} · PgUp/PgDn review all",
                    start + 1,
                    end,
                    state.outcome.len()
                ),
                width,
            ));
        }
    }

    if let Some(confirmation) = &state.confirmation {
        lines.push(String::new());
        lines.push(cut("┌ Confirm graceful stop", width));
        lines.push(cut("│ Exact frozen targets:", width));
        let index = state
            .confirmation_index
            .min(confirmation.targets.len().saturating_sub(1));
        if let Some(target) = confirmation.targets.get(index) {
            lines.extend(confirmation_target_lines(
                target,
                index,
                confirmation.targets.len(),
                width,
            ));
        }
        if confirmation.targets.len() > 1 {
            lines.push(cut("│ ↑↓ review every exact target", width));
        }
        lines.push(cut("│ Enter confirm · Esc cancel", width));
        lines.push(cut(
            "└ No signal is sent until Ferret revalidates every target.",
            width,
        ));
    } else if state.filter_active {
        lines.push(String::new());
        lines.push(paint(
            &cut(
                &format!(
                    "Filter: {}_  (Enter lock · Esc clear · Backspace delete)",
                    state.filter_query
                ),
                width,
            ),
            CYAN,
            color,
        ));
    } else {
        lines.push(String::new());
        lines.push(cut(&key_hints(state.selected.len()), width));
        if let Some(notice) = &state.notice {
            lines.push(cut(notice, width));
        }
    }
}

fn confirmation_target_lines(
    target: &TuiTarget,
    index: usize,
    total: usize,
    width: usize,
) -> Vec<String> {
    let mut lines = vec![cut(
        &format!(
            "│ Target {}/{} · {} · PID {} · start {}",
            index + 1,
            total,
            target.label,
            target.pid,
            target.start_time_seconds
        ),
        width,
    )];
    push_wrapped_field(&mut lines, "│ command ", &target.command, width);
    push_wrapped_field(
        &mut lines,
        "│ cwd     ",
        target.cwd.as_deref().unwrap_or("unavailable"),
        width,
    );
    lines.push(cut(
        &format!(
            "│ owner   {}",
            target
                .owner_uid
                .map(|uid| format!("UID {uid}"))
                .unwrap_or_else(|| "unavailable".to_owned())
        ),
        width,
    ));
    lines
}

fn push_wrapped_field(lines: &mut Vec<String>, prefix: &str, value: &str, width: usize) {
    let continuation = " ".repeat(prefix.chars().count());
    let chunk_width = width.saturating_sub(prefix.chars().count()).max(1);
    let characters = value.chars().collect::<Vec<_>>();
    if characters.is_empty() {
        lines.push(prefix.to_owned());
        return;
    }
    for (index, chunk) in characters.chunks(chunk_width).enumerate() {
        let prefix = if index == 0 { prefix } else { &continuation };
        lines.push(format!("{prefix}{}", chunk.iter().collect::<String>()));
    }
}

pub(crate) fn section(title: &str, width: usize, color: bool) -> String {
    let prefix = format!("{title}  ");
    let divider = "╌".repeat(width.saturating_sub(prefix.chars().count()));
    format!(
        "{}{}",
        paint(&prefix, BOLD, color),
        paint(&divider, DIM, color)
    )
}

fn activity_bar(cpu_percent: f64, scale: f64, width: usize, color: bool) -> String {
    let filled = if cpu_percent <= 0.0 {
        0
    } else {
        ((cpu_percent.min(scale) / scale * width as f64).round() as usize).clamp(1, width)
    };
    let shade = if cpu_percent >= 100.0 {
        RED
    } else if cpu_percent >= 40.0 {
        YELLOW
    } else {
        GREEN
    };
    format!(
        "{}{}",
        paint(&"█".repeat(filled), shade, color),
        paint(&"░".repeat(width - filled), DIM, color)
    )
}

fn shared_activity_scale(roots: &[TuiNode], expanded: &BTreeSet<NodeId>) -> f64 {
    let maximum = visible_rows(roots, expanded)
        .into_iter()
        .filter_map(|row| find_node(roots, &row.id))
        .map(|node| node.cpu_percent)
        .fold(0.0_f64, f64::max);
    (maximum / 100.0).ceil().max(1.0) * 100.0
}

fn branch_marker(node: &TuiNode, expanded: bool) -> char {
    if node.children.is_empty() {
        '·'
    } else if expanded {
        '▾'
    } else {
        '▸'
    }
}

pub(crate) fn cursor_marker(active: bool, color: bool) -> String {
    if active {
        paint("➤", PURPLE, color)
    } else {
        " ".to_owned()
    }
}

fn selection_marker(state: CheckState, color: bool) -> String {
    match state {
        CheckState::Empty => paint("○", DIM, color),
        CheckState::Checked => paint("●", GREEN, color),
        CheckState::Partial => paint("◐", YELLOW, color),
        CheckState::Disabled => paint("×", DIM, color),
    }
}

fn key_hints(selected: usize) -> String {
    if selected == 0 {
        "↑↓ Move · ←→ Expand · Space Select · Tab Advisor · s Sort · / Filter · p Pause · e Copy for AI · ? Help · q Quit"
            .to_owned()
    } else {
        format!(
            "↑↓ Move · ←→ Expand · Space Toggle · Delete Stop {selected} selected · Tab Advisor · e Copy for AI · q Quit"
        )
    }
}

pub(crate) fn paint(value: &str, shade: &str, color: bool) -> String {
    if color {
        format!("{shade}{value}{RESET}")
    } else {
        value.to_owned()
    }
}

pub(crate) fn highlight_active_row(row: &str, width: usize, active: bool, color: bool) -> String {
    if !active || !color {
        return row.to_owned();
    }
    let padding = " ".repeat(width.saturating_sub(visible_width(row)));
    let persistent_row = row.replace(RESET, &format!("{RESET}{ACTIVE_ROW}"));
    format!("{ACTIVE_ROW}{persistent_row}{padding}{RESET}")
}

pub(crate) fn visible_width(value: &str) -> usize {
    let mut width = 0;
    let mut in_escape = false;
    for character in value.chars() {
        if character == '\x1b' {
            in_escape = true;
        } else if in_escape {
            if character == 'm' {
                in_escape = false;
            }
        } else {
            width += 1;
        }
    }
    width
}

pub(crate) fn cut(value: &str, width: usize) -> String {
    if value.chars().count() <= width {
        return value.to_owned();
    }
    value
        .chars()
        .take(width.saturating_sub(1))
        .collect::<String>()
        + "…"
}
