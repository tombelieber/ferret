use crate::logging;
use serde_json::Value;
use std::io;
use std::path::Path;

pub(crate) fn format_duration(seconds: f64) -> String {
    let total = seconds.round() as u64;
    if total >= 3600 {
        format!("{}h{:02}m", total / 3600, (total % 3600) / 60)
    } else if total >= 60 {
        format!("{}m{:02}s", total / 60, total % 60)
    } else {
        format!("{total}s")
    }
}

pub(crate) fn render_report(directory: &Path, report: &Value, json_output: bool) -> io::Result<()> {
    if json_output {
        println!("{}", serde_json::to_string_pretty(report)?);
        return Ok(());
    }
    println!("Ferret workflow advisor · {}", directory.display());
    let win = &report["window"];
    let retained = win["retained_samples"].as_u64().unwrap_or(0);
    let disk_mib = win["disk_bytes"].as_u64().unwrap_or(0) as f64 / (1024.0 * 1024.0);
    let max_mib = win["max_disk_bytes"].as_u64().unwrap_or(0) as f64 / (1024.0 * 1024.0);
    if retained == 0 {
        println!(
            "No retained observations in the selected window. Run ferret monitor install or ferret record first."
        );
        for warning in report["warnings"].as_array().into_iter().flatten() {
            println!("Warning: {}", warning.as_str().unwrap_or("unavailable"));
        }
        return Ok(());
    }
    let from = win["from_ms"]
        .as_u64()
        .map(logging::format_timestamp_ms)
        .unwrap_or_else(|| "unavailable".to_owned());
    let to = win["to_ms"]
        .as_u64()
        .map(logging::format_timestamp_ms)
        .unwrap_or_else(|| "unavailable".to_owned());
    let dur = format_duration(win["observed_duration_seconds"].as_f64().unwrap_or(0.0));
    let sessions = win["sessions_inspected"].as_u64().unwrap_or(0);
    println!(
        "Window: {from} → {to} · {retained} readings ({dur}) · {sessions} session(s) · {disk_mib:.1}/{max_mib:.0} MiB"
    );

    println!("\nFindings:");
    let findings = report["findings"].as_array().into_iter().flatten();
    let mut any_finding = false;
    for (idx, item) in findings.enumerate() {
        any_finding = true;
        let sev = item["severity"]
            .as_str()
            .unwrap_or("info")
            .to_ascii_uppercase();
        println!(
            "  {}. [{sev}] {}",
            idx + 1,
            item["title"].as_str().unwrap_or("Finding")
        );
        println!("     Evidence: {}", item["evidence"].as_str().unwrap_or(""));
        println!(
            "     Action:   {}",
            item["recommendation"].as_str().unwrap_or("")
        );
    }
    if !any_finding {
        println!("  No bottlenecks detected in the observed window.");
    }

    let workloads = report["workloads"].as_array().cloned().unwrap_or_default();
    if !workloads.is_empty() {
        println!("\nHeaviest workloads (time-weighted):");
        println!(
            "  {:>8}  {:>7}  {:>13}  {:>8}  {:>8}  WORKLOAD",
            "CPU-S", "GPU-S", "AVG/PEAK CPU", "PEAK GPU", "PEAK RAM"
        );
        for item in workloads.iter().take(8) {
            let cpu_s = item["cpu_core_seconds"].as_f64().unwrap_or(0.0);
            let gpu_s = item["gpu_active_seconds"].as_f64().unwrap_or(0.0);
            let avg_cpu = item["avg_cpu_percent"].as_f64().unwrap_or(0.0);
            let peak_cpu = item["peak_cpu_percent"].as_f64().unwrap_or(0.0);
            let cpu_col = format!("{avg_cpu:.0}%/{peak_cpu:.0}%");
            let gpu_col = item["peak_gpu_percent"]
                .as_f64()
                .map(|g| format!("{g:.1}%"))
                .unwrap_or_else(|| "-".to_owned());
            let ram_col = item["peak_rss_bytes"]
                .as_u64()
                .filter(|&b| b > 0)
                .map(crate::memory::usage)
                .unwrap_or_else(|| "-".to_owned());
            println!(
                "  {cpu_s:>8.1}  {gpu_s:>7.1}  {cpu_col:>13}  {gpu_col:>8}  {ram_col:>8}  {}",
                item["label"].as_str().unwrap_or("?")
            );
        }
    }

    for warning in report["warnings"].as_array().into_iter().flatten() {
        println!("Warning: {}", warning.as_str().unwrap_or("unavailable"));
    }
    println!("\n{}", report["limits"].as_str().unwrap_or(""));
    Ok(())
}
