//! Time-Machine history hydration and live Advisor snapshot builder for the TUI.
//!
//! Reads the newest 1–2 journal segments on startup (`< 20 ms`) to eliminate
//! cold-start single-bar sparklines, and converts `ferret advise` output into
//! jump-capable live TUI findings and privacy-safe AI optimization briefs.

use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;
use std::path::Path;

use serde_json::Value;

use crate::advise::{self, AdviseFilter};
use crate::logging;
use crate::memory;

const STRIP_WIDTH: usize = 20;
const SOURCE_SPARK_WIDTH: usize = 12;
const SPARK_BLOCKS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryStrip {
    pub cpu_sparkline: String,
    pub gpu_sparkline: Option<String>,
    pub span_label: String,
    pub sample_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HydratedHistory {
    pub strip: Option<HistoryStrip>,
    pub source_trends: HashMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdvisorFindingItem {
    pub id: String,
    pub severity: String,
    pub title: String,
    pub evidence: String,
    pub recommendation: String,
    pub jump_labels: Vec<String>,
    pub jump_pids: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AdvisorWorkloadItem {
    pub label: String,
    pub cpu_core_seconds: f64,
    pub gpu_active_seconds: f64,
    pub avg_cpu_percent: f64,
    pub peak_cpu_percent: f64,
    pub peak_gpu_percent: Option<f64>,
    pub peak_rss_bytes: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AdvisorSnapshot {
    pub window_summary: String,
    pub findings: Vec<AdvisorFindingItem>,
    pub workloads: Vec<AdvisorWorkloadItem>,
    pub brief_text: String,
}

pub fn load_recent_history(directory: &Path) -> HydratedHistory {
    let Ok(samples) = logging::read_recent_samples(directory, 6, 60) else {
        return HydratedHistory::default();
    };
    if samples.len() < 2 {
        return HydratedHistory::default();
    }
    let first_ms = samples.first().map(|s| s.timestamp_ms).unwrap_or(0);
    let last_ms = samples.last().map(|s| s.timestamp_ms).unwrap_or(0);
    let span_secs = last_ms.saturating_sub(first_ms) / 1000;
    let span_label = format_span(span_secs);

    let mut loads = Vec::with_capacity(samples.len());
    let mut gpus = Vec::new();
    let mut per_source_cpu: HashMap<String, Vec<f64>> = HashMap::new();
    let mut per_source_gpu: HashMap<String, Vec<f64>> = HashMap::new();

    for sample in &samples {
        let load = sample.row["load"]
            .as_array()
            .and_then(|arr| arr.first())
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite() && *v >= 0.0)
            .unwrap_or(0.0);
        loads.push(load);
        if let Some(g) = sample.row["gpu"]["device_percent"]
            .as_f64()
            .filter(|v| v.is_finite() && *v >= 0.0)
        {
            gpus.push(g);
        }
        for src in sample.row["sources"].as_array().into_iter().flatten() {
            let Some(label) = src["label"].as_str() else {
                continue;
            };
            let cpu = src["cpu_percent"]
                .as_f64()
                .filter(|v| v.is_finite() && *v >= 0.0)
                .unwrap_or(0.0);
            per_source_cpu
                .entry(label.to_owned())
                .or_default()
                .push(cpu);
            if let Some(g) = src["gpu_percent"]
                .as_f64()
                .filter(|v| v.is_finite() && *v >= 0.0)
                .map(|v| v.min(100.0))
            {
                per_source_gpu.entry(label.to_owned()).or_default().push(g);
            }
        }
    }

    let strip = HistoryStrip {
        cpu_sparkline: sparkline(&downsample(&loads, STRIP_WIDTH)),
        gpu_sparkline: (gpus.len() >= 2).then(|| sparkline(&downsample(&gpus, STRIP_WIDTH))),
        span_label: span_label.clone(),
        sample_count: samples.len(),
    };

    let mut source_trends = HashMap::new();
    for (label, cpus) in per_source_cpu {
        if cpus.len() < 2 {
            continue;
        }
        let cpu_bar = sparkline(&downsample(&cpus, SOURCE_SPARK_WIDTH));
        let gpu_part = per_source_gpu
            .get(&label)
            .filter(|vals| vals.len() >= 2 && vals.iter().any(|&v| v >= 1.0))
            .map(|vals| {
                format!(
                    " · GPU {}",
                    sparkline(&downsample(vals, SOURCE_SPARK_WIDTH))
                )
            })
            .unwrap_or_default();
        source_trends.insert(
            label,
            format!(
                "CPU {cpu_bar}{gpu_part} · {} readings ({span_label} monitor)",
                cpus.len()
            ),
        );
    }

    HydratedHistory {
        strip: Some(strip),
        source_trends,
    }
}

pub fn load_advisor_snapshot(directory: &Path) -> Option<AdvisorSnapshot> {
    let report = advise::analyze(directory, &AdviseFilter::default()).ok()?;
    Some(snapshot_from_report(&report))
}

pub fn snapshot_from_report(report: &Value) -> AdvisorSnapshot {
    let win = &report["window"];
    let retained = win["retained_samples"].as_u64().unwrap_or(0);
    let dur_secs = win["observed_duration_seconds"]
        .as_f64()
        .unwrap_or(0.0)
        .round() as u64;
    let sessions = win["sessions_inspected"].as_u64().unwrap_or(0);
    let disk_mib = win["disk_bytes"].as_u64().unwrap_or(0) as f64 / (1024.0 * 1024.0);
    let max_mib = win["max_disk_bytes"].as_u64().unwrap_or(0) as f64 / (1024.0 * 1024.0);
    let window_summary = if retained == 0 {
        "No retained history yet · run ferret monitor install or ferret record".to_owned()
    } else {
        format!(
            "last {} · {} readings · {} session(s) · {:.1}/{:.0} MiB",
            format_span(dur_secs),
            retained,
            sessions,
            disk_mib,
            max_mib
        )
    };

    let findings = report["findings"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|item| {
            let evidence = item["evidence"].as_str().unwrap_or("").to_owned();
            let (jump_pids, jump_labels) = extract_jump_targets(item, &evidence);
            AdvisorFindingItem {
                id: item["id"].as_str().unwrap_or("finding").to_owned(),
                severity: item["severity"]
                    .as_str()
                    .unwrap_or("info")
                    .to_ascii_uppercase(),
                title: item["title"].as_str().unwrap_or("Finding").to_owned(),
                evidence,
                recommendation: item["recommendation"].as_str().unwrap_or("").to_owned(),
                jump_labels,
                jump_pids,
            }
        })
        .collect::<Vec<_>>();

    let workloads = report["workloads"]
        .as_array()
        .into_iter()
        .flatten()
        .take(8)
        .map(|item| AdvisorWorkloadItem {
            label: item["label"].as_str().unwrap_or("?").to_owned(),
            cpu_core_seconds: item["cpu_core_seconds"].as_f64().unwrap_or(0.0),
            gpu_active_seconds: item["gpu_active_seconds"].as_f64().unwrap_or(0.0),
            avg_cpu_percent: item["avg_cpu_percent"].as_f64().unwrap_or(0.0),
            peak_cpu_percent: item["peak_cpu_percent"].as_f64().unwrap_or(0.0),
            peak_gpu_percent: item["peak_gpu_percent"].as_f64(),
            peak_rss_bytes: item["peak_rss_bytes"].as_u64().unwrap_or(0),
        })
        .collect::<Vec<_>>();

    let brief_text = build_agent_brief(&window_summary, &findings, &workloads);
    AdvisorSnapshot {
        window_summary,
        findings,
        workloads,
        brief_text,
    }
}

fn extract_jump_targets(item: &Value, evidence: &str) -> (Vec<u32>, Vec<String>) {
    let mut pids = Vec::new();
    let mut seen_pids = BTreeSet::new();
    let mut rest = evidence;
    while let Some(pos) = rest.find("PID ") {
        rest = &rest[pos + 4..];
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(pid) = digits.parse::<u32>()
            && seen_pids.insert(pid)
        {
            pids.push(pid);
        }
    }

    let mut labels = Vec::new();
    let mut push_label = |label: &str| {
        if !label.is_empty() && !labels.iter().any(|existing| existing == label) {
            labels.push(label.to_owned());
        }
    };
    if let Some(sources) = item["metrics"]["top_sources"].as_array() {
        for src in sources {
            if let Some(lbl) = src["label"].as_str() {
                push_label(lbl);
            }
        }
    }
    if let Some(pairs) = item["metrics"]["top_pairs"].as_array() {
        for entry in pairs {
            for lbl in entry["pair"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                push_label(lbl);
            }
        }
    }
    if item["id"].as_str() == Some("spotlight_dev_churn") {
        push_label("spotlight");
    }
    (pids, labels)
}

fn build_agent_brief(
    window_summary: &str,
    findings: &[AdvisorFindingItem],
    workloads: &[AdvisorWorkloadItem],
) -> String {
    let mut out = String::from("Ferret AI Agent Performance Brief\n\n");
    let _ = writeln!(out, "Observed window: {window_summary}");
    out.push_str("\nDetected bottlenecks:\n");
    if findings.is_empty() {
        out.push_str("- None detected in the observed window.\n");
    } else {
        for (i, item) in findings.iter().enumerate() {
            let _ = writeln!(out, "{}. [{}] {}", i + 1, item.severity, item.title);
            let _ = writeln!(out, "   Evidence: {}", item.evidence);
            let _ = writeln!(out, "   Action:   {}", item.recommendation);
        }
    }
    if !workloads.is_empty() {
        out.push_str("\nHeaviest time-weighted workloads:\n");
        for w in workloads {
            let gpu = w
                .peak_gpu_percent
                .map(|g| format!(" | GPU {:.1}s (peak {g:.1}%)", w.gpu_active_seconds))
                .unwrap_or_default();
            let ram = if w.peak_rss_bytes > 0 {
                format!(" | peak RAM {}", memory::usage(w.peak_rss_bytes))
            } else {
                String::new()
            };
            let _ = writeln!(
                out,
                "- {} | CPU {:.1} core-s (avg {:.0}% / peak {:.0}%){gpu}{ram}",
                w.label, w.cpu_core_seconds, w.avg_cpu_percent, w.peak_cpu_percent
            );
        }
    }
    out.push_str("\nNote: Derived strictly from observed CPU/GPU/RSS/thermal readings (no args/cwd/secrets). Historical logs grant no stop authority.\n");
    out
}

pub(crate) fn sparkline(values: &[f64]) -> String {
    if values.is_empty() {
        return String::new();
    }
    let min = values.iter().copied().fold(f64::INFINITY, f64::min);
    let max = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let span = max - min;
    values
        .iter()
        .map(|&v| {
            let idx = if span <= f64::EPSILON {
                if v <= 0.0 { 0 } else { 3 }
            } else {
                (((v - min) / span) * 7.0).round().clamp(0.0, 7.0) as usize
            };
            SPARK_BLOCKS[idx]
        })
        .collect()
}

fn downsample(values: &[f64], max_points: usize) -> Vec<f64> {
    if values.len() <= max_points || max_points == 0 {
        return values.to_vec();
    }
    let step = values.len() as f64 / max_points as f64;
    (0..max_points)
        .map(|i| {
            let start = (i as f64 * step).floor() as usize;
            let end = (((i + 1) as f64 * step).ceil() as usize)
                .min(values.len())
                .max(start + 1);
            let slice = &values[start..end];
            slice.iter().sum::<f64>() / slice.len() as f64
        })
        .collect()
}

fn format_span(seconds: u64) -> String {
    if seconds >= 3600 {
        format!("{}h{:02}m", seconds / 3600, (seconds % 3600) / 60)
    } else if seconds >= 60 {
        format!("{}m", seconds / 60)
    } else {
        format!("{seconds}s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn builds_sparklines_and_extracts_jump_targets() {
        assert_eq!(sparkline(&[0.0, 25.0, 50.0, 100.0]), "▁▃▅█");
        assert_eq!(downsample(&[1.0, 3.0, 5.0, 7.0], 2), vec![2.0, 6.0]);

        let report = json!({
            "window": {
                "retained_samples": 120,
                "observed_duration_seconds": 1200.0,
                "sessions_inspected": 1,
                "disk_bytes": 1024 * 1024,
                "max_disk_bytes": 64 * 1024 * 1024
            },
            "findings": [{
                "id": "orphan_or_leak",
                "severity": "high",
                "title": "Orphan detected",
                "evidence": "1 orphan process(es): node (PID 28963, 15.3% CPU, 1.0 GB).",
                "recommendation": "Inspect live owners in ferret status.",
                "metrics": {}
            }, {
                "id": "chronic_gpu_contention",
                "severity": "high",
                "title": "GPU hot",
                "evidence": "Browser rendering hot",
                "recommendation": "Close WebGL tabs.",
                "metrics": { "top_sources": [{"label": "Browser rendering"}] }
            }],
            "workloads": [{
                "label": "Browser rendering",
                "cpu_core_seconds": 100.0,
                "gpu_active_seconds": 50.0,
                "avg_cpu_percent": 20.0,
                "peak_cpu_percent": 80.0,
                "peak_gpu_percent": 60.0,
                "peak_rss_bytes": 2 * 1024 * 1024 * 1024_u64
            }]
        });
        let snap = snapshot_from_report(&report);
        assert_eq!(snap.findings[0].jump_pids, vec![28963]);
        assert_eq!(snap.findings[1].jump_labels, vec!["Browser rendering"]);
        assert!(
            snap.brief_text
                .contains("Ferret AI Agent Performance Brief")
        );
        assert!(snap.brief_text.contains("PID 28963"));
    }

    #[test]
    fn missing_directory_hydrates_cleanly_to_empty() {
        let missing = std::env::temp_dir().join("ferret-definitely-missing-dir-v040");
        assert!(load_recent_history(&missing).strip.is_none());
    }
}
