use crate::memory;
use crate::process::HeatSource;
use crate::thermal::ThermalState;
use std::sync::OnceLock;

const RESET: &str = "\x1b[0m";
const BOLD: &str = "\x1b[1m";
const DIM: &str = "\x1b[2m";
const GREEN: &str = "\x1b[32m";
const YELLOW: &str = "\x1b[33m";
const RED: &str = "\x1b[31m";
const CYAN: &str = "\x1b[36m";

const BAR_WIDTH: usize = 16;
const MIN_WIDTH: usize = 48;
const MAX_WIDTH: usize = 160;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SystemSummary {
    pub load_one: f64,
    pub load_five: f64,
    pub load_fifteen: f64,
    pub logical_cores: usize,
    pub memory_total_bytes: u64,
    pub gpu: Option<crate::gpu::GpuSummary>,
}

impl SystemSummary {
    pub fn current() -> Self {
        let load = sysinfo::System::load_average();
        Self {
            load_one: load.one,
            load_five: load.five,
            load_fifteen: load.fifteen,
            logical_cores: std::thread::available_parallelism()
                .map(usize::from)
                .unwrap_or(1),
            memory_total_bytes: installed_memory_bytes(),
            gpu: None,
        }
    }

    pub fn current_with_gpu(gpu: Option<crate::gpu::GpuSummary>) -> Self {
        let mut summary = Self::current();
        summary.gpu = gpu;
        summary
    }
}

/// Formats a compact single-line GPU summary when any hardware metric is present.
pub fn gpu_summary_line(gpu: &crate::gpu::GpuSummary) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(device) = gpu.device_utilization_percent {
        parts.push(format!("{device:.0}% busy"));
    }
    if let Some(renderer) = gpu.renderer_utilization_percent {
        parts.push(format!("Renderer {renderer:.0}%"));
    }
    if let Some(tiler) = gpu.tiler_utilization_percent {
        parts.push(format!("Tiler {tiler:.0}%"));
    }
    if let Some(in_use) = gpu.in_use_memory_bytes {
        parts.push(format!("{} in use", memory::usage(in_use)));
    }
    if parts.is_empty() {
        return None;
    }
    Some(format!("GPU    {}", parts.join(" · ")))
}

pub fn gpu_utilization_color(percent: f64) -> &'static str {
    if percent >= 60.0 {
        RED
    } else if percent >= 30.0 {
        YELLOW
    } else {
        GREEN
    }
}

/// Formats a CPU percentage to fit cleanly inside the 5-character `CPU%` cell.
/// Multi-core totals at or above 1000% drop the decimal digit to prevent column jitter.
pub fn format_cpu_cell(cpu_percent: f64) -> String {
    if cpu_percent >= 1000.0 {
        format!("{cpu_percent:.0}%")
    } else {
        format!("{cpu_percent:.1}%")
    }
}

fn installed_memory_bytes() -> u64 {
    static INSTALLED_MEMORY_BYTES: OnceLock<u64> = OnceLock::new();
    *INSTALLED_MEMORY_BYTES.get_or_init(|| {
        let mut system = sysinfo::System::new();
        system.refresh_memory();
        system.total_memory()
    })
}

pub fn dashboard(
    sources: &[HeatSource],
    thermal: &ThermalState,
    system: &SystemSummary,
    limit: usize,
    terminal_width: usize,
    color: bool,
) -> String {
    let width = terminal_width.clamp(MIN_WIDTH, MAX_WIDTH);
    let mut lines = Vec::new();

    lines.push(truncate(
        &format!(
            "Load   {:.2} / {:.2} / {:.2}, {} cores",
            system.load_one, system.load_five, system.load_fifteen, system.logical_cores
        ),
        width,
    ));
    if let Some(memory) = memory_summary(system) {
        lines.push(truncate(&memory, width));
    }
    if let Some(gpu) = system.gpu
        && let Some(line) = gpu_summary_line(&gpu)
    {
        let shade = gpu
            .device_utilization_percent
            .map(gpu_utilization_color)
            .unwrap_or(CYAN);
        lines.push(paint(&truncate(&line, width), shade, color));
    }
    lines.push(String::new());
    lines.push(section("❊ Heat Sources", width, color));
    lines.push(column_header(width, color));

    if sources.is_empty() {
        lines.push(paint(
            &truncate("Normal No sustained heat sources", width),
            GREEN,
            color,
        ));
    } else {
        for (index, source) in sources.iter().take(limit).enumerate() {
            lines.push(source_row(index + 1, source, width, color));
            lines.push(detail_row(source, width, color));
            for evidence in source
                .evidence
                .iter()
                .filter(|e| e.starts_with("Container "))
            {
                lines.push(format!(
                    "        {}",
                    truncate(evidence, width.saturating_sub(8))
                ));
            }
            if !source.primary_command.is_empty() {
                lines.push(command_row(&source.primary_command, width, color));
            }
        }
    }

    lines.push(String::new());
    lines.push(thermal_row(thermal, width, color));
    lines.join("\n") + "\n"
}

fn column_header(width: usize, color: bool) -> String {
    let labels = format!(
        "{:<8}{:<16}  {:<5}  {:>7} {}",
        "RANK(N)", "RECENT CPU", "CPU%", "MEMORY", "SOURCE"
    );
    paint(&truncate(&labels, width), DIM, color)
}

fn section(title: &str, width: usize, color: bool) -> String {
    let visible_prefix = format!("{title}  ");
    let divider = "╌".repeat(width.saturating_sub(visible_prefix.chars().count()));
    format!(
        "{}{}",
        paint(&visible_prefix, BOLD, color),
        paint(&divider, DIM, color)
    )
}

fn source_row(rank: usize, source: &HeatSource, width: usize, color: bool) -> String {
    let rank = format!("#{rank}({})", source.process_count);
    let cpu = format!("{:>5}", format_cpu_cell(source.cpu_percent));
    let memory = if matches!(source.key.as_str(), "docker" | "ui-rendering") {
        "Shared".to_owned()
    } else if source.memory_bytes == 0 && source.confidence == "UNKNOWN" {
        "—".to_owned()
    } else {
        memory::usage(source.memory_bytes)
    };
    let fixed_width = 8 + BAR_WIDTH + 2 + 5 + 2 + 7 + 1;
    let label_width = width.saturating_sub(fixed_width);
    let mut full_label = source.label.clone();
    if let Some(gpu) = source.gpu_percent.filter(|g| *g >= 1.0) {
        full_label.push_str(&format!(" · GPU {gpu:.0}%"));
    }
    for (prefix, badge) in [
        ("STUCK", "STUCK"),
        ("ORPHAN", "ORPHAN"),
        ("ZOMBIE", "ZOMBIE"),
    ] {
        if source.evidence.iter().any(|item| item.starts_with(prefix)) {
            full_label.push_str(&format!(" · {badge}"));
        }
    }
    let label = truncate(&full_label, label_width.max(1));
    let bar = activity_bar(source.cpu_percent, color);
    format!("{rank:<8}{bar}  {cpu}  {memory:>7} {label}")
}

fn detail_row(source: &HeatSource, width: usize, color: bool) -> String {
    let evidence = if source.evidence.is_empty() {
        source.explanation.clone()
    } else {
        source.evidence.join(" · ")
    };
    let content = truncate(
        &format!("{} · {evidence}", source.confidence),
        width.saturating_sub(8),
    );
    let confidence_color = if source.confidence == "LIKELY" {
        YELLOW
    } else {
        CYAN
    };
    format!("        {}", paint(&content, confidence_color, color))
}

fn command_row(command: &str, width: usize, color: bool) -> String {
    let content = truncate(&format!("↳ {command}"), width.saturating_sub(8));
    format!("        {}", paint(&content, DIM, color))
}

fn thermal_row(thermal: &ThermalState, width: usize, color: bool) -> String {
    let text = truncate(
        &format!("Therm  {} · {}", thermal.label, thermal.source),
        width,
    );
    let shade = match thermal.label.as_str() {
        "Critical" | "Serious" => RED,
        "Fair" => YELLOW,
        _ => GREEN,
    };
    paint(&text, shade, color)
}

fn activity_bar(cpu_percent: f64, color: bool) -> String {
    let filled = if cpu_percent <= 0.0 {
        0
    } else {
        ((cpu_percent.min(100.0) / 100.0 * BAR_WIDTH as f64).round() as usize).clamp(1, BAR_WIDTH)
    };
    let empty = BAR_WIDTH - filled;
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
        paint(&"░".repeat(empty), DIM, color)
    )
}

fn memory_summary(system: &SystemSummary) -> Option<String> {
    if system.memory_total_bytes == 0 {
        return None;
    }
    Some(format!(
        "Memory  {} installed · app use below",
        memory::capacity(system.memory_total_bytes)
    ))
}

fn paint(text: &str, shade: &str, enabled: bool) -> String {
    if enabled {
        format!("{shade}{text}{RESET}")
    } else {
        text.to_owned()
    }
}

fn truncate(value: &str, width: usize) -> String {
    let count = value.chars().count();
    if count <= width {
        return value.to_owned();
    }
    if width == 0 {
        return String::new();
    }
    value
        .chars()
        .take(width.saturating_sub(1))
        .collect::<String>()
        + "…"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scales_cpu_to_the_sixteen_cell_bar() {
        assert_eq!(activity_bar(0.0, false), "░░░░░░░░░░░░░░░░");
        assert_eq!(activity_bar(51.0, false), "████████░░░░░░░░");
        assert_eq!(activity_bar(100.0, false), "████████████████");
        assert_eq!(activity_bar(250.0, false), "████████████████");
    }

    #[test]
    fn formats_memory_in_one_consumer_unit() {
        assert_eq!(memory::usage(0), "0 GB");
        assert_eq!(memory::usage(50_000_000), "<0.1 GB");
        assert_eq!(memory::usage(830_600_000), "0.8 GB");
        assert_eq!(memory::usage(1_700_000_000), "1.7 GB");
    }
}
