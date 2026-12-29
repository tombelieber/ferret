use super::directory::Directory;
use super::{FORMAT, MAX_LINE, clean};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, BufRead, BufReader, Read};
use std::path::Path;

const EPISODE_GAP_MS: u64 = 30_000;
const EPISODE_GPU_THRESHOLD: f64 = 35.0;
const EPISODE_SOURCE_CPU_THRESHOLD: f64 = 100.0;
const EPISODE_SOURCE_GPU_THRESHOLD: f64 = 25.0;
const EPISODE_ORPHAN_ACTIVITY_THRESHOLD: f64 = 25.0;
const MAX_EPISODES: usize = 10;
const LEAK_MIN_SAMPLES: u64 = 5;
const LEAK_MIN_DURATION_MS: u64 = 10 * 60 * 1000;
const LEAK_MIN_GROWTH_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Default)]
struct AnomalySummary {
    samples: u64,
    peak_cpu_percent: f64,
    peak_gpu_percent: Option<f64>,
    peak_rss_bytes: u64,
    first_rss_bytes: Option<u64>,
    growth_bytes: Option<u64>,
    first_ms: u64,
    last_ms: u64,
}

struct RssSeries {
    label: String,
    samples: u64,
    first_ms: u64,
    last_ms: u64,
    first_rss: u64,
    last_rss: u64,
    peak_rss: u64,
    monotonic_non_decreasing: bool,
    peak_cpu: f64,
    peak_gpu: Option<f64>,
}

#[derive(Default)]
struct EpisodeSourcePeak {
    peak_cpu_percent: f64,
    peak_gpu_percent: Option<f64>,
}

struct Episode {
    from_ms: u64,
    to_ms: u64,
    samples: u64,
    peak_thermal: String,
    peak_gpu_percent: Option<f64>,
    peak_load_one: Option<f64>,
    triggers: BTreeSet<String>,
    sources: BTreeMap<String, EpisodeSourcePeak>,
}

#[derive(Default)]
struct Summary {
    files: Vec<String>,
    samples: u64,
    first: Option<u64>,
    last: Option<u64>,
    reason: Option<String>,
    thermal: BTreeMap<String, u64>,
    gpu_peak: Option<(f64, Option<f64>, u64)>,
    sources: BTreeMap<String, (f64, u64)>,
    source_gpu: BTreeMap<String, (f64, u64)>,
    processes: BTreeMap<String, (f64, u64)>,
    process_gpu: BTreeMap<String, (f64, u64)>,
    containers: BTreeMap<String, (f64, u64)>,
    anomalies: BTreeMap<(String, String), AnomalySummary>,
    rss_series: BTreeMap<(u64, u64, String), RssSeries>,
    episodes: Vec<Episode>,
}

fn thermal_rank(label: &str) -> u8 {
    match label {
        "Critical" => 4,
        "Serious" => 3,
        "Fair" => 2,
        "Nominal" => 1,
        _ => 0,
    }
}

fn process_label(row: &Value, name_key: &str) -> Option<String> {
    let label = row[name_key].as_str()?;
    Some(
        if let (Some(pid), Some(start)) = (row["pid"].as_u64(), row["start_time_seconds"].as_u64())
        {
            format!("{} · PID {pid} · start {start}", clean(label))
        } else if let Some(id) = row["id"].as_str() {
            format!("{} · ID {}", clean(label), clean(id))
        } else {
            clean(label)
        },
    )
}

fn peaks(
    target: &mut BTreeMap<String, (f64, u64)>,
    rows: Option<&Vec<Value>>,
    name: &str,
    metric: &str,
    require_positive: bool,
    at: u64,
) {
    for row in rows.into_iter().flatten() {
        let Some(label) = process_label(row, name) else {
            continue;
        };
        let Some(raw_value) = row[metric].as_f64().filter(|v| v.is_finite() && *v >= 0.0) else {
            continue;
        };
        let value = if metric == "gpu_percent" {
            raw_value.min(100.0)
        } else {
            raw_value
        };
        if require_positive && value <= 0.0 {
            continue;
        }
        let entry = target.entry(label).or_insert((value, at));
        if value > entry.0 {
            *entry = (value, at);
        }
    }
}

fn top_metric(peaks: BTreeMap<String, (f64, u64)>, field: &str) -> Vec<Value> {
    let mut rows = peaks.into_iter().collect::<Vec<_>>();
    rows.sort_by(|a, b| b.1.0.total_cmp(&a.1.0).then(a.0.cmp(&b.0)));
    rows.into_iter()
        .take(5)
        .map(|(label, (val, at))| json!({ "label": label, field: val, "at_ms": at }))
        .collect()
}

fn record_anomalies(summary: &mut Summary, row: &Value, at: u64) -> (bool, bool) {
    let mut has_stuck = row["anomaly_counts"]["stuck"].as_u64().unwrap_or(0) > 0;
    let mut has_hot_orphan = false;
    for proc_row in row["processes"].as_array().into_iter().flatten() {
        let Some(tags) = proc_row["anomalies"].as_array() else {
            continue;
        };
        if tags.is_empty() {
            continue;
        }
        let Some(label) = process_label(proc_row, "name") else {
            continue;
        };
        let cpu = proc_row["cpu_percent"]
            .as_f64()
            .filter(|v| v.is_finite() && *v >= 0.0)
            .unwrap_or(0.0);
        let gpu = proc_row["gpu_percent"]
            .as_f64()
            .filter(|v| v.is_finite() && *v >= 0.0)
            .map(|v| v.min(100.0));
        let rss = proc_row["rss_bytes"].as_u64().unwrap_or(0);
        for tag in tags.iter().filter_map(Value::as_str) {
            let kind = clean(tag);
            if kind == "stuck" {
                has_stuck = true;
            }
            if kind == "orphan"
                && (cpu >= EPISODE_ORPHAN_ACTIVITY_THRESHOLD
                    || gpu.is_some_and(|g| g >= EPISODE_ORPHAN_ACTIVITY_THRESHOLD))
            {
                has_hot_orphan = true;
            }
            let entry = summary
                .anomalies
                .entry((kind, label.clone()))
                .or_insert(AnomalySummary {
                    first_ms: at,
                    last_ms: at,
                    ..AnomalySummary::default()
                });
            entry.samples += 1;
            entry.peak_cpu_percent = entry.peak_cpu_percent.max(cpu);
            if let Some(gpu_val) = gpu {
                entry.peak_gpu_percent = Some(entry.peak_gpu_percent.unwrap_or(0.0).max(gpu_val));
            }
            entry.peak_rss_bytes = entry.peak_rss_bytes.max(rss);
            entry.first_ms = entry.first_ms.min(at);
            entry.last_ms = entry.last_ms.max(at);
        }
    }
    (has_stuck, has_hot_orphan)
}

fn record_rss_series(summary: &mut Summary, row: &Value, at: u64) {
    for proc_row in row["processes"].as_array().into_iter().flatten() {
        let (Some(pid), Some(start), Some(raw_name), Some(rss)) = (
            proc_row["pid"].as_u64(),
            proc_row["start_time_seconds"].as_u64(),
            proc_row["name"].as_str(),
            proc_row["rss_bytes"].as_u64(),
        ) else {
            continue;
        };
        if rss == 0 {
            continue;
        }
        let name = clean(raw_name);
        let cpu = proc_row["cpu_percent"]
            .as_f64()
            .filter(|v| v.is_finite() && *v >= 0.0)
            .unwrap_or(0.0);
        let gpu = proc_row["gpu_percent"]
            .as_f64()
            .filter(|v| v.is_finite() && *v >= 0.0)
            .map(|v| v.min(100.0));
        let key = (pid, start, name.clone());
        let entry = summary.rss_series.entry(key).or_insert_with(|| RssSeries {
            label: format!("{name} · PID {pid} · start {start}"),
            samples: 0,
            first_ms: at,
            last_ms: at,
            first_rss: rss,
            last_rss: rss,
            peak_rss: rss,
            monotonic_non_decreasing: true,
            peak_cpu: cpu,
            peak_gpu: gpu,
        });
        if entry.samples > 0 && rss < entry.last_rss {
            entry.monotonic_non_decreasing = false;
        }
        if at < entry.first_ms {
            entry.first_ms = at;
            entry.first_rss = rss;
        }
        if at >= entry.last_ms {
            entry.last_ms = at;
            entry.last_rss = rss;
        }
        entry.samples += 1;
        entry.peak_rss = entry.peak_rss.max(rss);
        entry.peak_cpu = entry.peak_cpu.max(cpu);
        if let Some(g) = gpu {
            entry.peak_gpu = Some(entry.peak_gpu.unwrap_or(0.0).max(g));
        }
    }
}

fn finalize_possible_leaks(summary: &mut Summary) {
    let series = std::mem::take(&mut summary.rss_series);
    for item in series.into_values() {
        let growth = item.last_rss.saturating_sub(item.first_rss);
        let min_growth = LEAK_MIN_GROWTH_BYTES.max(item.first_rss / 10);
        if item.samples >= LEAK_MIN_SAMPLES
            && item.monotonic_non_decreasing
            && item.last_ms.saturating_sub(item.first_ms) >= LEAK_MIN_DURATION_MS
            && growth >= min_growth
        {
            summary.anomalies.insert(
                ("possible_leak".to_owned(), item.label),
                AnomalySummary {
                    samples: item.samples,
                    peak_cpu_percent: item.peak_cpu,
                    peak_gpu_percent: item.peak_gpu,
                    peak_rss_bytes: item.peak_rss,
                    first_rss_bytes: Some(item.first_rss),
                    growth_bytes: Some(growth),
                    first_ms: item.first_ms,
                    last_ms: item.last_ms,
                },
            );
        }
    }
}

fn record_episode(
    summary: &mut Summary,
    row: &Value,
    at: u64,
    has_stuck: bool,
    has_hot_orphan: bool,
) {
    let thermal = row["thermal"].as_str().map(clean).unwrap_or_default();
    let gpu_device = row["gpu"]["device_percent"]
        .as_f64()
        .filter(|v| v.is_finite() && *v >= 0.0);
    let load_one = row["load"]
        .as_array()
        .and_then(|arr| arr.first())
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite() && *v >= 0.0);

    let mut triggers = BTreeSet::new();
    if matches!(thermal.as_str(), "Fair" | "Serious" | "Critical") {
        triggers.insert(format!("thermal={thermal}"));
    }
    if gpu_device.is_some_and(|g| g >= EPISODE_GPU_THRESHOLD) {
        triggers.insert(format!("gpu>={EPISODE_GPU_THRESHOLD:.0}%"));
    }
    let sources = row["sources"].as_array();
    if sources.into_iter().flatten().any(|s| {
        s["cpu_percent"]
            .as_f64()
            .is_some_and(|c| c.is_finite() && c >= EPISODE_SOURCE_CPU_THRESHOLD)
    }) {
        triggers.insert(format!("cpu>={EPISODE_SOURCE_CPU_THRESHOLD:.0}%"));
    }
    if sources.into_iter().flatten().any(|s| {
        s["gpu_percent"]
            .as_f64()
            .is_some_and(|g| g.is_finite() && g >= EPISODE_SOURCE_GPU_THRESHOLD)
    }) {
        triggers.insert(format!("source_gpu>={EPISODE_SOURCE_GPU_THRESHOLD:.0}%"));
    }
    if has_stuck {
        triggers.insert("stuck".to_owned());
    }
    if has_hot_orphan {
        triggers.insert("orphan".to_owned());
    }
    if triggers.is_empty() {
        return;
    }

    let can_merge = summary
        .episodes
        .last()
        .is_some_and(|ep| at >= ep.to_ms && at.saturating_sub(ep.to_ms) <= EPISODE_GAP_MS);
    let episode = if can_merge {
        summary.episodes.last_mut().expect("checked last episode")
    } else {
        summary.episodes.push(Episode {
            from_ms: at,
            to_ms: at,
            samples: 0,
            peak_thermal: thermal.clone(),
            peak_gpu_percent: None,
            peak_load_one: None,
            triggers: BTreeSet::new(),
            sources: BTreeMap::new(),
        });
        summary.episodes.last_mut().expect("pushed episode")
    };

    episode.from_ms = episode.from_ms.min(at);
    episode.to_ms = episode.to_ms.max(at);
    episode.samples += 1;
    if thermal_rank(&thermal) > thermal_rank(&episode.peak_thermal) {
        episode.peak_thermal = thermal;
    }
    if let Some(g) = gpu_device {
        episode.peak_gpu_percent = Some(episode.peak_gpu_percent.unwrap_or(0.0).max(g));
    }
    if let Some(load) = load_one {
        episode.peak_load_one = Some(episode.peak_load_one.unwrap_or(0.0).max(load));
    }
    episode.triggers.extend(triggers);

    for src in sources.into_iter().flatten() {
        let Some(label) = src["label"].as_str().map(clean) else {
            continue;
        };
        let cpu = src["cpu_percent"]
            .as_f64()
            .filter(|v| v.is_finite() && *v >= 0.0)
            .unwrap_or(0.0);
        let gpu = src["gpu_percent"]
            .as_f64()
            .filter(|v| v.is_finite() && *v >= 0.0)
            .map(|v| v.min(100.0));
        let entry = episode.sources.entry(label).or_default();
        entry.peak_cpu_percent = entry.peak_cpu_percent.max(cpu);
        if let Some(g) = gpu {
            entry.peak_gpu_percent = Some(entry.peak_gpu_percent.unwrap_or(0.0).max(g));
        }
    }
}

fn serialize_anomalies(anomalies: BTreeMap<(String, String), AnomalySummary>) -> Vec<Value> {
    let mut rows = anomalies.into_iter().collect::<Vec<_>>();
    rows.sort_by(|a, b| {
        let a_score = a.1.peak_cpu_percent + a.1.peak_gpu_percent.unwrap_or(0.0);
        let b_score = b.1.peak_cpu_percent + b.1.peak_gpu_percent.unwrap_or(0.0);
        b.1.samples
            .cmp(&a.1.samples)
            .then_with(|| b_score.total_cmp(&a_score))
            .then_with(|| a.0.cmp(&b.0))
    });
    rows.into_iter()
        .take(10)
        .map(|((kind, label), info)| {
            json!({
                "kind": kind,
                "label": label,
                "samples": info.samples,
                "peak_cpu_percent": info.peak_cpu_percent,
                "peak_gpu_percent": info.peak_gpu_percent,
                "first_rss_bytes": info.first_rss_bytes,
                "peak_rss_bytes": info.peak_rss_bytes,
                "growth_bytes": info.growth_bytes,
                "first_ms": info.first_ms,
                "last_ms": info.last_ms,
            })
        })
        .collect()
}

fn session_hygiene(summary: &Summary) -> Value {
    let max_thermal = summary
        .thermal
        .keys()
        .max_by_key(|label| thermal_rank(label))
        .map(String::as_str)
        .unwrap_or("Unknown");
    let thermal_throttling_risk = matches!(max_thermal, "Serious" | "Critical");
    let (mut hot_gpu, mut stuck, mut orphan, mut possible_leak, mut zombie) =
        (0_u64, 0_u64, 0_u64, 0_u64, 0_u64);
    for (kind, _) in summary.anomalies.keys() {
        match kind.as_str() {
            "hot_gpu" => hot_gpu += 1,
            "stuck" => stuck += 1,
            "orphan" => orphan += 1,
            "possible_leak" => possible_leak += 1,
            "zombie" => zombie += 1,
            _ => {}
        }
    }
    let elevated_episodes = summary.episodes.len();
    let clean = elevated_episodes == 0 && summary.anomalies.is_empty() && !thermal_throttling_risk;
    json!({
        "clean": clean,
        "max_thermal": max_thermal,
        "thermal_throttling_risk": thermal_throttling_risk,
        "elevated_episodes": elevated_episodes,
        "anomaly_counts": {
            "hot_gpu": hot_gpu,
            "stuck": stuck,
            "orphan": orphan,
            "possible_leak": possible_leak,
            "zombie": zombie,
        }
    })
}

fn serialize_episodes(mut episodes: Vec<Episode>) -> Vec<Value> {
    if episodes.len() > MAX_EPISODES {
        episodes = episodes.split_off(episodes.len() - MAX_EPISODES);
    }
    episodes
        .into_iter()
        .map(|ep| {
            let mut top_sources = ep.sources.into_iter().collect::<Vec<_>>();
            top_sources.sort_by(|a, b| {
                let a_score = a.1.peak_cpu_percent + a.1.peak_gpu_percent.unwrap_or(0.0);
                let b_score = b.1.peak_cpu_percent + b.1.peak_gpu_percent.unwrap_or(0.0);
                b_score.total_cmp(&a_score).then_with(|| a.0.cmp(&b.0))
            });
            let top_sources = top_sources
                .into_iter()
                .take(3)
                .map(|(label, peak)| {
                    json!({
                        "label": label,
                        "peak_cpu_percent": peak.peak_cpu_percent,
                        "peak_gpu_percent": peak.peak_gpu_percent,
                    })
                })
                .collect::<Vec<_>>();
            json!({
                "from_ms": ep.from_ms,
                "to_ms": ep.to_ms,
                "samples": ep.samples,
                "peak_thermal": ep.peak_thermal,
                "peak_gpu_percent": ep.peak_gpu_percent,
                "peak_load_one": ep.peak_load_one,
                "triggers": ep.triggers.into_iter().collect::<Vec<_>>(),
                "top_sources": top_sources,
            })
        })
        .collect()
}

fn is_transient_nominal_blip(ep: &Episode) -> bool {
    let max_source_cpu = ep
        .sources
        .values()
        .map(|s| s.peak_cpu_percent)
        .fold(0.0_f64, f64::max);
    ep.samples == 1
        && ep.peak_thermal == "Nominal"
        && ep.peak_gpu_percent.unwrap_or(0.0) < 50.0
        && max_source_cpu < 200.0
        && !ep.triggers.contains("stuck")
        && !ep.triggers.contains("orphan")
}

pub fn read_report(directory: &Path, last: usize) -> io::Result<Value> {
    let mut sessions: BTreeMap<String, Summary> = BTreeMap::new();
    let mut warnings = Vec::new();
    let opened = match Directory::open(directory, false) {
        Ok(value) => Some(value),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let mut paths = match &opened {
        Some(dir) => dir.names()?,
        None => Vec::new(),
    };
    if paths.len() > 16 {
        warnings.push("Only the newest 16 log segments were inspected".to_owned());
        paths = paths.split_off(paths.len() - 16);
    }
    for name in paths {
        let dir = opened.as_ref().expect("paths require directory");
        let path = dir.path.join(&name);
        let file = match dir.read(&name) {
            Ok(f) => f,
            Err(e) => {
                warnings.push(format!("Skipped {}: {e}", path.display()));
                continue;
            }
        };
        let size = file.metadata()?.len();
        let mut reader = BufReader::new(file.take(size));
        let mut header_session = None;
        loop {
            let mut line = Vec::new();
            let count = (&mut reader)
                .take((MAX_LINE + 1) as u64)
                .read_until(b'\n', &mut line)?;
            if count == 0 {
                break;
            }
            if count > MAX_LINE {
                warnings.push(format!("Oversized record in {}", path.display()));
                break;
            }
            if !line.ends_with(b"\n") {
                warnings.push(format!("Incomplete final record in {}", path.display()));
                break;
            }
            let row: Value = match serde_json::from_slice(&line) {
                Ok(v) => v,
                Err(_) => {
                    warnings.push(format!("Invalid record in {}", path.display()));
                    break;
                }
            };
            if row["format"] != FORMAT || row["schema_version"] != 1 {
                warnings.push(format!("Unsupported log schema in {}", path.display()));
                break;
            }
            let Some(id) = row["session"].as_str() else {
                warnings.push("Record without session identity".to_owned());
                break;
            };
            if header_session.is_none() {
                if row["kind"] != "start" {
                    warnings.push(format!("Missing header in {}", path.display()));
                    break;
                }
                header_session = Some(id.to_owned());
                sessions
                    .entry(id.to_owned())
                    .or_default()
                    .files
                    .push(path.to_string_lossy().into_owned());
            }
            if header_session.as_deref() != Some(id) {
                warnings.push("Session identity changed inside a segment".to_owned());
                break;
            }
            let summary = sessions.get_mut(id).expect("header created summary");
            if row["kind"] == "end" {
                summary.reason = row["reason"].as_str().map(clean);
            }
            if row["kind"] != "sample" {
                continue;
            }
            let Some(at) = row["timestamp_ms"].as_u64() else {
                warnings.push("Sample without timestamp".to_owned());
                continue;
            };
            summary.samples += 1;
            summary.first = Some(summary.first.map_or(at, |v| v.min(at)));
            summary.last = Some(summary.last.map_or(at, |v| v.max(at)));
            if let Some(thermal) = row["thermal"].as_str() {
                *summary.thermal.entry(clean(thermal)).or_default() += 1;
            }
            if let Some(device_gpu) = row["gpu"]["device_percent"]
                .as_f64()
                .filter(|v| v.is_finite() && *v >= 0.0)
            {
                let renderer_gpu = row["gpu"]["renderer_percent"]
                    .as_f64()
                    .filter(|v| v.is_finite() && *v >= 0.0);
                if summary
                    .gpu_peak
                    .is_none_or(|(current, _, _)| device_gpu > current)
                {
                    summary.gpu_peak = Some((device_gpu, renderer_gpu, at));
                }
            }
            peaks(
                &mut summary.sources,
                row["sources"].as_array(),
                "label",
                "cpu_percent",
                false,
                at,
            );
            peaks(
                &mut summary.source_gpu,
                row["sources"].as_array(),
                "label",
                "gpu_percent",
                true,
                at,
            );
            peaks(
                &mut summary.processes,
                row["processes"].as_array(),
                "name",
                "cpu_percent",
                false,
                at,
            );
            peaks(
                &mut summary.process_gpu,
                row["processes"].as_array(),
                "name",
                "gpu_percent",
                true,
                at,
            );
            if let Some(observed_at) = row["docker"]["observed_at_ms"].as_u64() {
                peaks(
                    &mut summary.containers,
                    row["docker"]["containers"].as_array(),
                    "name",
                    "guest_cpu_percent",
                    false,
                    observed_at,
                );
            }
            let (has_stuck, has_hot_orphan) = record_anomalies(summary, &row, at);
            record_rss_series(summary, &row, at);
            record_episode(summary, &row, at, has_stuck, has_hot_orphan);
        }
    }
    let mut sessions = sessions
        .into_iter()
        .map(|(id, mut s)| {
            finalize_possible_leaks(&mut s);
            s.episodes.retain(|ep| !is_transient_nominal_blip(ep));
            let gpu_peak = s.gpu_peak.map(|(device, renderer, at)| {
                json!({
                    "device_percent": device,
                    "renderer_percent": renderer,
                    "at_ms": at,
                })
            });
            let hygiene = session_hygiene(&s);
            json!({
                "session": id,
                "files": s.files,
                "retained_samples": s.samples,
                "retained_from_ms": s.first,
                "retained_to_ms": s.last,
                "end_reason": s.reason,
                "state": if s.reason.is_some() { "finished" } else { "active_or_interrupted" },
                "hygiene": hygiene,
                "thermal_readings": s.thermal,
                "gpu_peak": gpu_peak,
                "source_peaks": top_metric(s.sources, "peak_cpu_percent"),
                "source_gpu_peaks": top_metric(s.source_gpu, "peak_gpu_percent"),
                "process_peaks": top_metric(s.processes, "peak_cpu_percent"),
                "process_gpu_peaks": top_metric(s.process_gpu, "peak_gpu_percent"),
                "guest_container_peaks": top_metric(s.containers, "peak_cpu_percent"),
                "anomalies": serialize_anomalies(s.anomalies),
                "episodes": serialize_episodes(s.episodes),
            })
        })
        .collect::<Vec<_>>();
    sessions.sort_by_key(|s| std::cmp::Reverse(s["retained_to_ms"].as_u64().unwrap_or(0)));
    sessions.truncate(last);
    Ok(json!({
        "schema_version": 1,
        "directory": directory,
        "sessions": sessions,
        "warnings": warnings,
        "limits": "Only observed readings are retained; missing intervals and pre-launch activity are unknown. Guest CPU is not host VM CPU."
    }))
}

pub fn print_report(directory: &Path, last: usize, json_output: bool) -> io::Result<()> {
    let report = read_report(directory, last)?;
    if json_output {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }
    println!("Ferret recorded observations · {}", directory.display());
    let sessions = report["sessions"]
        .as_array()
        .expect("report contains sessions");
    if sessions.is_empty() {
        println!("No saved observations. Run ferret record or ferret status first.");
    }
    for session in sessions {
        println!(
            "\nSession {} · {} retained readings · {}",
            session["session"].as_str().unwrap_or("?"),
            session["retained_samples"],
            session["end_reason"]
                .as_str()
                .unwrap_or("active or interrupted; no completion marker")
        );
        println!(
            "Observed: {} → {}",
            display_time(&session["retained_from_ms"]),
            display_time(&session["retained_to_ms"])
        );
        if let Some(device) = session["gpu_peak"]["device_percent"].as_f64() {
            let renderer = session["gpu_peak"]["renderer_percent"]
                .as_f64()
                .map(|r| format!(" ({r:.1}% renderer)"))
                .unwrap_or_default();
            println!(
                "Peak GPU: {device:.1}% device{renderer} · {}",
                display_time(&session["gpu_peak"]["at_ms"])
            );
        }
        println!("Summary: {}", session_summary_line(session));
        println!("Heat episodes:");
        let episodes = session["episodes"].as_array().into_iter().flatten();
        let mut had_episode = false;
        for episode in episodes {
            had_episode = true;
            let gpu_part = episode["peak_gpu_percent"]
                .as_f64()
                .map(|g| format!(" · GPU {g:.1}%"))
                .unwrap_or_default();
            let triggers = episode["triggers"]
                .as_array()
                .map(|items| {
                    items
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default();
            let culprits = episode_culprits(episode);
            println!(
                "  {} → {} · {} readings · Therm {}{gpu_part} · [{triggers}] · {culprits}",
                display_time(&episode["from_ms"]),
                display_time(&episode["to_ms"]),
                episode["samples"],
                episode["peak_thermal"].as_str().unwrap_or("?"),
            );
        }
        if !had_episode {
            println!("  none recorded");
        }
        if let Some(anomalies) = session["anomalies"].as_array()
            && !anomalies.is_empty()
        {
            println!("Anomalies (hot GPU / stuck / orphan / possible leak / zombie):");
            for item in anomalies {
                let gpu = item["peak_gpu_percent"]
                    .as_f64()
                    .filter(|&g| g >= 0.1)
                    .map(|g| format!(" · GPU {g:.1}%"))
                    .unwrap_or_default();
                let growth = item["growth_bytes"]
                    .as_u64()
                    .filter(|&b| b > 0)
                    .map(|b| format!(" · +{} growth", crate::memory::usage(b)))
                    .unwrap_or_default();
                let rss = item["peak_rss_bytes"]
                    .as_u64()
                    .filter(|&b| b > 0)
                    .map(|b| format!(" · {}", crate::memory::usage(b)))
                    .unwrap_or_default();
                println!(
                    "  [{}] {} · {} reading(s) · CPU {:.1}%{gpu}{rss}{growth}",
                    item["kind"].as_str().unwrap_or("?"),
                    item["label"].as_str().unwrap_or("?"),
                    item["samples"],
                    item["peak_cpu_percent"].as_f64().unwrap_or(0.0),
                );
            }
        }
        for (key, title, field, skip_empty) in [
            (
                "source_peaks",
                "Workload CPU peaks",
                "peak_cpu_percent",
                false,
            ),
            (
                "source_gpu_peaks",
                "Workload GPU peaks",
                "peak_gpu_percent",
                true,
            ),
            (
                "process_peaks",
                "Process CPU peaks",
                "peak_cpu_percent",
                false,
            ),
            (
                "process_gpu_peaks",
                "Process GPU peaks",
                "peak_gpu_percent",
                true,
            ),
            (
                "guest_container_peaks",
                "Docker guest CPU peaks (separate metric)",
                "peak_cpu_percent",
                true,
            ),
        ] {
            let items = session[key].as_array().cloned().unwrap_or_default();
            if skip_empty && items.is_empty() {
                continue;
            }
            println!("{title}:");
            for peak in items {
                println!(
                    "  {:.1}% · {} · {}",
                    peak[field].as_f64().unwrap_or(0.0),
                    peak["label"].as_str().unwrap_or("?"),
                    display_time(&peak["at_ms"])
                );
            }
        }
        for path in session["files"].as_array().into_iter().flatten() {
            println!("  Log: {}", path.as_str().unwrap_or("?"));
        }
    }
    for warning in report["warnings"].as_array().into_iter().flatten() {
        println!("Warning: {}", warning.as_str().unwrap_or("unavailable"));
    }
    println!("\n{}", report["limits"].as_str().unwrap_or(""));
    Ok(())
}

fn episode_culprits(episode: &Value) -> String {
    let Some(items) = episode["top_sources"].as_array() else {
        return String::new();
    };
    let cpu_leader = items.iter().max_by(|a, b| {
        a["peak_cpu_percent"]
            .as_f64()
            .unwrap_or(0.0)
            .total_cmp(&b["peak_cpu_percent"].as_f64().unwrap_or(0.0))
    });
    let gpu_leader = items
        .iter()
        .filter(|s| s["peak_gpu_percent"].as_f64().is_some_and(|g| g >= 1.0))
        .max_by(|a, b| {
            a["peak_gpu_percent"]
                .as_f64()
                .unwrap_or(0.0)
                .total_cmp(&b["peak_gpu_percent"].as_f64().unwrap_or(0.0))
        });
    let mut parts = Vec::new();
    let cpu_label = cpu_leader.and_then(|s| s["label"].as_str());
    if let Some(cpu_src) = cpu_leader {
        let same_as_gpu = gpu_leader
            .and_then(|g| g["label"].as_str())
            .is_some_and(|gl| cpu_label == Some(gl));
        let gpu_suffix = if same_as_gpu {
            gpu_leader
                .and_then(|g| g["peak_gpu_percent"].as_f64())
                .map(|g| format!(" / GPU {g:.1}%"))
                .unwrap_or_default()
        } else {
            String::new()
        };
        parts.push(format!(
            "#1 {} ({:.1}% CPU{gpu_suffix})",
            cpu_src["label"].as_str().unwrap_or("?"),
            cpu_src["peak_cpu_percent"].as_f64().unwrap_or(0.0),
        ));
    }
    if let Some(gpu_src) = gpu_leader
        && gpu_src["label"].as_str() != cpu_label
    {
        parts.push(format!(
            "GPU #1 {} ({:.1}% GPU)",
            gpu_src["label"].as_str().unwrap_or("?"),
            gpu_src["peak_gpu_percent"].as_f64().unwrap_or(0.0),
        ));
    }
    parts.join(" · ")
}

fn session_summary_line(session: &Value) -> String {
    let episode_count = session["episodes"].as_array().map_or(0, Vec::len);
    let anomalies = session["anomalies"].as_array();
    let anomaly_count = anomalies.map_or(0, Vec::len);
    if episode_count == 0 && anomaly_count == 0 {
        return "calm · no elevated heat episodes or anomalies recorded".to_owned();
    }
    let mut parts = Vec::new();
    if episode_count > 0 {
        parts.push(format!(
            "{episode_count} heat episode{}",
            if episode_count == 1 { "" } else { "s" }
        ));
    }
    if let Some(readings) = session["thermal_readings"].as_object()
        && let Some((worst, count)) = readings
            .iter()
            .filter(|(label, _)| thermal_rank(label) >= 2)
            .max_by_key(|(label, _)| thermal_rank(label))
    {
        let total = session["retained_samples"].as_u64().unwrap_or(0);
        parts.push(format!(
            "Therm {worst} ({}/{total})",
            count.as_u64().unwrap_or(0)
        ));
    }
    if let Some(top_cpu) = session["source_peaks"].as_array().and_then(|a| a.first()) {
        parts.push(format!(
            "CPU #1 {} ({:.1}%)",
            top_cpu["label"].as_str().unwrap_or("?"),
            top_cpu["peak_cpu_percent"].as_f64().unwrap_or(0.0)
        ));
    }
    if let Some(top_gpu) = session["source_gpu_peaks"]
        .as_array()
        .and_then(|a| a.first())
    {
        parts.push(format!(
            "GPU #1 {} ({:.1}%)",
            top_gpu["label"].as_str().unwrap_or("?"),
            top_gpu["peak_gpu_percent"].as_f64().unwrap_or(0.0)
        ));
    }
    if anomaly_count > 0 {
        let mut kinds = BTreeSet::new();
        for item in anomalies.into_iter().flatten() {
            if let Some(k) = item["kind"].as_str() {
                kinds.insert(k);
            }
        }
        let kind_list = kinds.into_iter().collect::<Vec<_>>().join(", ");
        parts.push(format!(
            "{anomaly_count} anomal{} ({kind_list})",
            if anomaly_count == 1 { "y" } else { "ies" }
        ));
    }
    parts.join(" · ")
}

pub(crate) fn format_timestamp_ms(ms: u64) -> String {
    let Ok(seconds) = libc::time_t::try_from(ms / 1000) else {
        return "unavailable".to_owned();
    };
    // SAFETY: localtime_r writes to our initialized tm and receives a valid time pointer.
    let mut local_date: libc::tm = unsafe { std::mem::zeroed() };
    if !unsafe { libc::localtime_r(&seconds, &mut local_date) }.is_null() {
        let offset = local_date.tm_gmtoff;
        let zone = if offset == 0 {
            "UTC".to_owned()
        } else {
            let sign = if offset > 0 { '+' } else { '-' };
            let abs = offset.unsigned_abs();
            format!("UTC{sign}{:02}:{:02}", abs / 3600, (abs % 3600) / 60)
        };
        return format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02} {zone}",
            local_date.tm_year + 1900,
            local_date.tm_mon + 1,
            local_date.tm_mday,
            local_date.tm_hour,
            local_date.tm_min,
            local_date.tm_sec
        );
    }
    // SAFETY: gmtime_r writes to our initialized tm and receives a valid time pointer.
    let mut date: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::gmtime_r(&seconds, &mut date) }.is_null() {
        return "unavailable".to_owned();
    }
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02} UTC",
        date.tm_year + 1900,
        date.tm_mon + 1,
        date.tm_mday,
        date.tm_hour,
        date.tm_min,
        date.tm_sec
    )
}

fn display_time(value: &Value) -> String {
    value
        .as_u64()
        .map(format_timestamp_ms)
        .unwrap_or_else(|| "unavailable".to_owned())
}
