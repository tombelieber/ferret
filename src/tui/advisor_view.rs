use super::dashboard::{
    cursor_marker, cut, highlight_active_row, paint, section, system_header_lines,
    thermal_footer_line,
};
use super::{CYAN, DIM, GREEN, RED, TuiState, YELLOW};
use crate::memory;
use crate::render::SystemSummary;
use crate::thermal::ThermalState;

pub(crate) fn render_help_overlay(
    state: &TuiState,
    system: &SystemSummary,
    thermal: &ThermalState,
    terminal_width: usize,
    terminal_height: usize,
    color: bool,
) -> String {
    let width = terminal_width.clamp(48, 160);
    let height = terminal_height.max(14);
    let mut lines = system_header_lines(state, system, width, color);
    lines.push(String::new());
    lines.push(section("❊ Ferret Keyboard Shortcuts", width, color));
    let rows = [
        (
            "↑ / ↓",
            "Move cursor · review frozen targets · pick Advisor finding",
        ),
        ("→ / ←", "Expand / collapse process tree, or jump to parent"),
        ("Tab", "Switch [1] Live Heat ⇄ [2] 24h Advisor"),
        (
            "Enter",
            "In Advisor: jump to live PID · In Confirmation: stop target",
        ),
        ("s", "Cycle sort mode: Heat (CPU+GPU) → CPU → GPU → RAM"),
        ("/", "Live incremental filter (Enter locks · Esc clears)"),
        ("p", "Pause / resume live telemetry updates"),
        (
            "Space",
            "Toggle selection on an actionable subtree (○ / ● / ◐)",
        ),
        (
            "Delete",
            "Open exact full-fingerprint SIGTERM stop confirmation",
        ),
        (
            "r",
            "Refresh 24h Advisor findings from retained monitor logs",
        ),
        (
            "e",
            "Copy privacy-safe AI report (Live) or 24h AI Brief (Advisor)",
        ),
        ("? / Esc", "Toggle or close this help sheet"),
        ("q", "Quit cleanly without changing any process"),
    ];
    for (key, desc) in rows {
        let styled_key = paint(&format!("{key:<9}"), CYAN, color);
        lines.push(cut(&format!("  {styled_key} {desc}"), width));
    }
    lines.push(String::new());
    lines.push(paint(
        &cut(
            "  Trust contract: read-only until exact stop confirmation · SIGTERM only · × targets protected",
            width,
        ),
        DIM,
        color,
    ));
    lines.push(String::new());
    lines.push(cut("Press ? or Esc to return · q Quit", width));
    lines.push(thermal_footer_line(thermal, width, color));
    lines.truncate(height);
    lines.join("\n") + "\n"
}

pub(crate) fn render_advisor_dashboard(
    state: &TuiState,
    system: &SystemSummary,
    thermal: &ThermalState,
    terminal_width: usize,
    terminal_height: usize,
    color: bool,
) -> String {
    let width = terminal_width.clamp(48, 160);
    let height = terminal_height.max(14);
    let mut lines = system_header_lines(state, system, width, color);
    let finding_count = state
        .advisor
        .as_ref()
        .map(|a| a.findings.len())
        .unwrap_or(0);
    lines.push(String::new());
    lines.push(section(
        &format!(
            "❊ [1] Live Heat   [2] 24h Advisor ({finding_count} finding{})",
            if finding_count == 1 { "" } else { "s" }
        ),
        width,
        color,
    ));

    let Some(advisor) = &state.advisor else {
        lines.push(cut(
            "  No retained monitor history found. Run `ferret monitor install` to enable 24h advising.",
            width,
        ));
        lines.push(String::new());
        lines.push(cut("Tab Live Heat · r Refresh · q Quit", width));
        lines.push(thermal_footer_line(thermal, width, color));
        return lines.join("\n") + "\n";
    };

    lines.push(paint(
        &cut(&format!("  Window  {}", advisor.window_summary), width),
        DIM,
        color,
    ));
    lines.push(String::new());

    if advisor.findings.is_empty() {
        lines.push(paint(
            &cut("  ✓ No bottlenecks detected in the retained window.", width),
            GREEN,
            color,
        ));
    } else {
        for (idx, item) in advisor.findings.iter().take(6).enumerate() {
            let is_cursor = idx == state.advisor_cursor;
            let cursor = cursor_marker(is_cursor, color);
            let sev_color = match item.severity.as_str() {
                "HIGH" => RED,
                "MEDIUM" => YELLOW,
                _ => CYAN,
            };
            let sev_badge = paint(&format!("[{}]", item.severity), sev_color, color);
            let jump_hint = if !item.jump_pids.is_empty() || !item.jump_labels.is_empty() {
                paint("  ↵ jump", DIM, color)
            } else {
                String::new()
            };
            let row = cut(
                &format!(
                    "{cursor} {}. {sev_badge} {}{jump_hint}",
                    idx + 1,
                    item.title
                ),
                width,
            );
            lines.push(highlight_active_row(&row, width, is_cursor, color));
        }
        if let Some(focused) = advisor.findings.get(state.advisor_cursor) {
            lines.push(String::new());
            lines.push(section(
                &format!("❊ Finding · {}", focused.title),
                width,
                color,
            ));
            for line in wrap_words("  Evidence  ", &focused.evidence, width, 2) {
                lines.push(line);
            }
            for line in wrap_words("  Action    ", &focused.recommendation, width, 2) {
                lines.push(paint(&line, CYAN, color));
            }
        }
    }

    if !advisor.workloads.is_empty() && height >= 26 {
        lines.push(String::new());
        lines.push(section(
            "❊ Heaviest Workloads (time-weighted)",
            width,
            color,
        ));
        lines.push(paint(
            &cut(
                &format!(
                    "  {:>8}  {:>7}  {:>11}  {:>8}  {:>8}  WORKLOAD",
                    "CPU-S", "GPU-S", "AVG/PK CPU", "PEAK GPU", "PEAK RAM"
                ),
                width,
            ),
            DIM,
            color,
        ));
        let room = height.saturating_sub(lines.len() + 5).clamp(2, 6);
        for w in advisor.workloads.iter().take(room) {
            let cpu_col = format!("{:.0}%/{:.0}%", w.avg_cpu_percent, w.peak_cpu_percent);
            let gpu_col = w
                .peak_gpu_percent
                .map(|g| format!("{g:.1}%"))
                .unwrap_or_else(|| "-".to_owned());
            let ram_col = if w.peak_rss_bytes > 0 {
                memory::usage(w.peak_rss_bytes)
            } else {
                "-".to_owned()
            };
            lines.push(cut(
                &format!(
                    "  {:>8.1}  {:>7.1}  {:>11}  {:>8}  {:>8}  {}",
                    w.cpu_core_seconds, w.gpu_active_seconds, cpu_col, gpu_col, ram_col, w.label
                ),
                width,
            ));
        }
    }

    lines.push(String::new());
    lines.push(cut(
        "↑↓ Select · Enter Jump to live process · e Copy AI brief · Tab Live Heat · r Refresh · q Quit",
        width,
    ));
    if let Some(notice) = &state.notice {
        lines.push(cut(notice, width));
    }
    lines.push(thermal_footer_line(thermal, width, color));
    lines.truncate(height);
    lines.join("\n") + "\n"
}

fn wrap_words(prefix: &str, text: &str, width: usize, max_lines: usize) -> Vec<String> {
    let indent = " ".repeat(prefix.chars().count());
    let limit = width.saturating_sub(prefix.chars().count()).max(16);
    let mut rows = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        let needed = if current.is_empty() {
            word.chars().count()
        } else {
            current.chars().count() + 1 + word.chars().count()
        };
        if !current.is_empty() && needed > limit {
            rows.push(current);
            current = word.to_owned();
        } else {
            if !current.is_empty() {
                current.push(' ');
            }
            current.push_str(word);
        }
    }
    if !current.is_empty() {
        rows.push(current);
    }
    if rows.is_empty() {
        return vec![prefix.to_owned()];
    }
    if rows.len() > max_lines {
        let tail = rows.split_off(max_lines - 1).join(" ");
        rows.push(cut(&tail, limit));
    }
    rows.into_iter()
        .enumerate()
        .map(|(idx, line)| {
            let lead = if idx == 0 { prefix } else { &indent };
            cut(&format!("{lead}{line}"), width)
        })
        .collect()
}
