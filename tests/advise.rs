use ferret::advise::{AdviseFilter, analyze_at};
use ferret::cli::{self, AdviseOptions, MonitorCommand, ParseResult};
use ferret::logging::SessionLog;
use serde_json::{Value, json};
use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static NONCE: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "ferret-advise-test-{tag}-{}-{}",
            std::process::id(),
            NONCE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn finding_ids(report: &Value) -> Vec<&str> {
    report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|f| f["id"].as_str())
        .collect()
}

#[test]
fn calm_window_emits_zero_findings_and_human_message() {
    let dir = TempDir::new("calm");
    let mut log = SessionLog::open(&dir.0).unwrap();
    let base = ferret::logging::now_ms().saturating_sub(30_000);
    for i in 0..4_u64 {
        log.append(json!({
            "timestamp_ms": base + i * 5_000,
            "thermal": "Nominal",
            "load": [1.5, 1.4, 1.3],
            "sources": [{"label": "Finder", "cpu_percent": 2.0, "process_count": 1, "confidence": "OBSERVED"}],
            "processes": [{"pid": 100, "start_time_seconds": 1, "name": "Finder", "cpu_percent": 2.0, "rss_bytes": 64 * 1024 * 1024}]
        }))
        .unwrap();
    }
    log.finish("duration_elapsed").unwrap();

    let report = analyze_at(&dir.0, &AdviseFilter::default(), base + 40_000).unwrap();
    assert!(report["findings"].as_array().unwrap().is_empty());
    assert_eq!(report["window"]["retained_samples"], 4);

    let out = Command::new(env!("CARGO_BIN_EXE_ferret"))
        .args(["advise", "--log-dir"])
        .arg(&dir.0)
        .output()
        .unwrap();
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(out.status.success(), "{stdout}");
    assert!(
        stdout.contains("No bottlenecks detected in the observed window."),
        "{stdout}"
    );
}

#[test]
fn triggers_all_six_evidence_backed_findings() {
    let dir = TempDir::new("all6");
    let mut log = SessionLog::open(&dir.0).unwrap();
    let start_ms = 1_750_000_000_000_u64;
    let mib = 1024 * 1024_u64;

    // 6 samples spaced 150s apart -> spans 12.5m (exceeds 10m possible_leak threshold)
    for (idx, rss_mib) in [200_u64, 220, 240, 260, 280, 300].into_iter().enumerate() {
        let thermal = if idx == 5 { "Serious" } else { "Fair" };
        log.append(json!({
            "timestamp_ms": start_ms + idx as u64 * 150_000,
            "thermal": thermal,
            "load": [12.5, 9.0, 7.0],
            "sources": [
                {"label": "app-a · node", "cpu_percent": 220.0, "rss_bytes": 512 * mib, "process_count": 3, "confidence": "OBSERVED"},
                {"label": "app-b · bun", "cpu_percent": 180.0, "rss_bytes": 256 * mib, "process_count": 2, "confidence": "OBSERVED"},
                {"label": "Browser rendering", "cpu_percent": 60.0, "gpu_percent": 65.0, "rss_bytes": 1024 * mib, "process_count": 4, "confidence": "LIKELY"}
            ],
            "processes": [
                {"pid": 2001, "start_time_seconds": 10, "name": "grep", "cpu_percent": 90.0, "anomalies": ["stuck"]},
                {"pid": 2002, "start_time_seconds": 11, "name": "grep", "cpu_percent": 85.0},
                {"pid": 2003, "start_time_seconds": 12, "name": "node", "cpu_percent": 35.0, "rss_bytes": 600 * mib, "anomalies": ["orphan"]},
                {"pid": 2004, "start_time_seconds": 13, "name": "worker", "cpu_percent": 10.0, "rss_bytes": rss_mib * mib},
                {"pid": 2005, "start_time_seconds": 14, "name": "spotlightknowledged", "cpu_percent": 110.0}
            ]
        }))
        .unwrap();
    }
    log.finish("duration_elapsed").unwrap();

    let report = analyze_at(&dir.0, &AdviseFilter::default(), start_ms + 900_000).unwrap();
    let ids = finding_ids(&report);
    for expected in [
        "concurrent_build_test",
        "duplicate_or_stuck_cli",
        "chronic_gpu_contention",
        "orphan_or_leak",
        "spotlight_dev_churn",
        "thermal_pressure",
    ] {
        assert!(ids.contains(&expected), "missing {expected} in {ids:?}");
    }
    let rendered = report.to_string();
    assert!(rendered.contains("POSSIBLE LEAK"), "{rendered}");
    assert!(!rendered.contains("CONFIRMED LEAK"), "{rendered}");
}

#[test]
fn time_weighted_metrics_clamp_sleep_gaps_and_respect_window_filters() {
    let dir = TempDir::new("weights");
    let mut log = SessionLog::open(&dir.0).unwrap();
    let base = 1_750_000_000_000_u64;
    // Two samples 10s apart, then a 1-hour sleep gap, then two samples 10s apart.
    for ts in [base, base + 10_000, base + 3_610_000, base + 3_620_000] {
        log.append(json!({
            "timestamp_ms": ts,
            "thermal": "Nominal",
            "sources": [
                {"label": "demo · cargo", "cpu_percent": 200.0, "gpu_percent": 50.0, "rss_bytes": 128 * 1024 * 1024}
            ],
            "processes": []
        }))
        .unwrap();
    }
    log.finish("duration_elapsed").unwrap();

    // Each of the 4 samples gets dt=10s (sleep gap clamped to median 10s) => 40s observed.
    let full = analyze_at(&dir.0, &AdviseFilter::default(), base + 4_000_000).unwrap();
    assert_eq!(full["window"]["observed_duration_seconds"], 40.0);
    assert_eq!(full["workloads"][0]["cpu_core_seconds"], 80.0);
    assert_eq!(full["workloads"][0]["gpu_active_seconds"], 20.0);

    // --since 0.5h anchored at base + 3_625_000 includes only the last 2 samples.
    let recent = analyze_at(
        &dir.0,
        &AdviseFilter {
            since_hours: Some(0.5),
            ..AdviseFilter::default()
        },
        base + 3_625_000,
    )
    .unwrap();
    assert_eq!(recent["window"]["retained_samples"], 2);

    // Explicit --from/--to selects only the first 2 samples.
    let sliced = analyze_at(
        &dir.0,
        &AdviseFilter {
            from_ms: Some(base),
            to_ms: Some(base + 10_000),
            ..AdviseFilter::default()
        },
        base + 4_000_000,
    )
    .unwrap();
    assert_eq!(sliced["window"]["retained_samples"], 2);

    // Binary --json mode works cleanly.
    let out = Command::new(env!("CARGO_BIN_EXE_ferret"))
        .args(["advise", "--json", "--log-dir"])
        .arg(&dir.0)
        .output()
        .unwrap();
    assert!(out.status.success());
    let parsed: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(parsed["schema_version"], 1);
    assert_eq!(parsed["workloads"][0]["cpu_core_seconds"], 80.0);
}

#[test]
fn parses_monitor_and_advise_cli_and_rejects_invalid_args() {
    let args = |values: &[&str]| values.iter().map(ToString::to_string).collect::<Vec<_>>();
    assert_eq!(
        cli::parse(args(&["monitor", "install", "--interval", "15"])).unwrap(),
        ParseResult::Monitor(MonitorCommand::Install {
            interval_secs: 15,
            log_dir: None,
        })
    );
    assert_eq!(
        cli::parse(args(&["monitor", "status", "--json"])).unwrap(),
        ParseResult::Monitor(MonitorCommand::Status {
            json: true,
            log_dir: None,
        })
    );
    assert_eq!(
        cli::parse(args(&["monitor", "uninstall"])).unwrap(),
        ParseResult::Monitor(MonitorCommand::Uninstall)
    );
    assert_eq!(
        cli::parse(args(&["advise", "--since", "2.5", "--json"])).unwrap(),
        ParseResult::Advise(AdviseOptions {
            since_hours: Some(2.5),
            from_ms: None,
            to_ms: None,
            json: true,
            log_dir: None,
        })
    );

    for bad in [
        vec!["monitor"],
        vec!["monitor", "bogus"],
        vec!["monitor", "install", "--interval", "0"],
        vec!["monitor", "install", "--interval", "61"],
        vec!["advise", "--since", "0.01"],
        vec!["advise", "--since", "1", "--from", "100"],
        vec!["advise", "--from", "200", "--to", "100"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_ferret"))
            .args(bad)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2));
    }
}

#[test]
fn build_cli_duplicates_recommend_build_serialization_not_rg() {
    let dir = TempDir::new("build-cli-dup");
    let mut log = SessionLog::open(&dir.0).unwrap();
    let base = ferret::logging::now_ms().saturating_sub(60_000);
    for i in 0..4_u64 {
        let mut procs = Vec::new();
        for j in 0..6_u32 {
            procs.push(json!({
                "pid": 5000 + j,
                "start_time_seconds": 100,
                "name": "cargo",
                "cpu_percent": 65.0,
                "rss_bytes": 120 * 1024 * 1024
            }));
        }
        log.append(json!({
            "timestamp_ms": base + i * 10_000,
            "thermal": "Fair",
            "load": [12.0, 10.0, 8.0],
            "sources": [{"label": "ferret · cargo", "cpu_percent": 390.0, "process_count": 6, "confidence": "OBSERVED"}],
            "processes": procs
        }))
        .unwrap();
    }
    log.finish("duration_elapsed").unwrap();

    let report = analyze_at(&dir.0, &AdviseFilter::default(), base + 50_000).unwrap();
    let findings = report["findings"].as_array().unwrap();
    let dup = findings
        .iter()
        .find(|f| f["id"] == "duplicate_or_stuck_cli")
        .expect("should report duplicate build CLIs");
    let title = dup["title"].as_str().unwrap();
    let rec = dup["recommendation"].as_str().unwrap();
    assert!(
        title.contains("build/lint"),
        "expected build/lint title, got {title:?}"
    );
    assert!(
        rec.contains("serialize concurrent build/typecheck jobs"),
        "expected build serialization guidance, got {rec:?}"
    );
    assert!(
        !rec.contains("rg") && !rec.contains("grep"),
        "build-only duplicates should not advise grep -> rg: {rec:?}"
    );
}

#[test]
fn clamps_legacy_gpu_percent_and_excludes_ui_rendering_from_non_system_gpu_contention() {
    let dir = TempDir::new("gpu-clamp");
    let mut log = SessionLog::open(&dir.0).unwrap();
    let base = 1_750_000_000_000_u64;
    for i in 0..5_u64 {
        log.append(json!({
            "timestamp_ms": base + i * 10_000,
            "thermal": "Nominal",
            "sources": [
                {"label": "UI rendering", "cpu_percent": 70.0, "gpu_percent": 994.5, "rss_bytes": 1024 * 1024 * 1024},
                {"label": "Shared UI rendering", "cpu_percent": 60.0, "gpu_percent": 250.0, "rss_bytes": 1024 * 1024 * 1024}
            ],
            "processes": []
        }))
        .unwrap();
    }
    log.finish("duration_elapsed").unwrap();

    let report = analyze_at(&dir.0, &AdviseFilter::default(), base + 60_000).unwrap();
    let ids = finding_ids(&report);
    assert!(
        !ids.contains(&"chronic_gpu_contention"),
        "UI rendering (WindowServer) must not be flagged as non-system GPU contention: {ids:?}"
    );
    let ui = report["workloads"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["label"] == "UI rendering")
        .expect("UI rendering workload present");
    assert_eq!(ui["peak_gpu_percent"].as_f64(), Some(100.0));
    assert!(
        ui["gpu_active_seconds"].as_f64().unwrap()
            <= ui["observed_seconds"].as_f64().unwrap() + 0.1,
        "clamped gpu_active_seconds must not exceed observed_seconds: {ui}"
    );
}
