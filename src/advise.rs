use crate::logging::{self, RetainedSample};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::Path;

const MAX_GAP_SECONDS: f64 = 60.0;
const MIN_GAP_SECONDS: f64 = 1.0;
const DEFAULT_GAP_SECONDS: f64 = 5.0;
const LEAK_MIN_SAMPLES: u64 = 5;
const LEAK_MIN_DURATION_MS: u64 = 10 * 60 * 1000;
const LEAK_MIN_GROWTH_BYTES: u64 = 64 * 1024 * 1024;
const HIGH_ORPHAN_RSS_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct AdviseFilter {
    pub since_hours: Option<f64>,
    pub from_ms: Option<u64>,
    pub to_ms: Option<u64>,
}

#[derive(Default)]
struct WorkloadStats {
    active_samples: u64,
    observed_seconds: f64,
    cpu_sum: f64,
    gpu_sum: f64,
    gpu_samples: u64,
    peak_cpu_percent: f64,
    peak_gpu_percent: f64,
    peak_rss_bytes: u64,
    cpu_core_seconds: f64,
    gpu_active_seconds: f64,
}

#[derive(Default)]
struct GpuContentionStats {
    hot_samples: u64,
    gpu_active_seconds: f64,
    gpu_sum: f64,
    peak_gpu_percent: f64,
}

#[derive(Default)]
struct DuplicateToolStats {
    samples: u64,
    peak_concurrent: usize,
    peak_combined_cpu: f64,
}

#[derive(Default)]
struct OrphanStats {
    name: String,
    samples: u64,
    peak_cpu: f64,
    peak_rss: u64,
}

struct RssTrack {
    name: String,
    pid: u64,
    start: u64,
    samples: u64,
    first_ms: u64,
    last_ms: u64,
    first_rss: u64,
    last_rss: u64,
    monotonic_non_decreasing: bool,
}

struct Finding {
    id: &'static str,
    severity: &'static str,
    title: String,
    evidence: String,
    recommendation: String,
    metrics: Value,
}

fn severity_rank(severity: &str) -> u8 {
    match severity {
        "high" => 3,
        "medium" => 2,
        "info" => 1,
        _ => 0,
    }
}

fn round1(value: f64) -> f64 {
    if value.is_finite() {
        (value * 10.0).round() / 10.0
    } else {
        0.0
    }
}

fn round2(value: f64) -> f64 {
    if value.is_finite() {
        (value * 100.0).round() / 100.0
    } else {
        0.0
    }
}

fn is_dev_build_test_label(label: &str) -> bool {
    let lower = label.to_ascii_lowercase();
    [
        "test automation",
        "developer tooling",
        "dev server",
        " · node",
        " · bun",
        " · python",
        " · agent task",
        "cargo",
        "rustc",
        "playwright",
        "vitest",
        "jest",
        "tsc",
        "webpack",
        "vite",
        "xcodebuild",
        "swift",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn is_search_cli_name(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "grep" | "rg" | "find" | "du" | "mdfind"
    )
}

fn is_build_lint_cli_name(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "tsc" | "cargo" | "rustc" | "eslint" | "prettier"
    )
}

fn is_cli_scanner_name(name: &str) -> bool {
    is_search_cli_name(name) || is_build_lint_cli_name(name)
}

fn is_spotlight_name(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "spotlightknowledged"
            | "corespotlightd"
            | "mdworker_shared"
            | "mds_stores"
            | "mds"
            | "spotlightknowledged.updater"
    )
}

fn is_window_server_label(label: &str) -> bool {
    let lower = label.to_ascii_lowercase();
    lower.contains("windowserver") || lower == "ui rendering" || lower == "shared ui rendering"
}

fn is_browser_label(label: &str) -> bool {
    let lower = label.to_ascii_lowercase();
    lower.contains("browser")
        || lower.contains("chrome")
        || lower.contains("safari")
        || lower.contains("arc")
        || lower.contains("firefox")
}

fn median_sample_dt(samples: &[&RetainedSample]) -> f64 {
    let mut diffs = Vec::new();
    for pair in samples.windows(2) {
        if pair[0].session == pair[1].session && pair[1].timestamp_ms > pair[0].timestamp_ms {
            let dt = (pair[1].timestamp_ms - pair[0].timestamp_ms) as f64 / 1000.0;
            if (0.25..=MAX_GAP_SECONDS).contains(&dt) {
                diffs.push(dt);
            }
        }
    }
    if diffs.is_empty() {
        return DEFAULT_GAP_SECONDS;
    }
    diffs.sort_by(f64::total_cmp);
    diffs[diffs.len() / 2].clamp(MIN_GAP_SECONDS, MAX_GAP_SECONDS)
}

fn sample_dt(samples: &[&RetainedSample], index: usize, median_dt: f64) -> f64 {
    if let Some(next) = samples.get(index + 1)
        && next.session == samples[index].session
        && next.timestamp_ms > samples[index].timestamp_ms
    {
        let dt = (next.timestamp_ms - samples[index].timestamp_ms) as f64 / 1000.0;
        if (0.25..=MAX_GAP_SECONDS).contains(&dt) {
            return dt;
        }
    }
    median_dt
}

pub fn analyze(directory: &Path, filter: &AdviseFilter) -> io::Result<Value> {
    analyze_at(directory, filter, logging::now_ms())
}

pub fn analyze_at(directory: &Path, filter: &AdviseFilter, now_ms: u64) -> io::Result<Value> {
    let corpus = logging::read_retained_samples(directory)?;
    let lower_bound = filter
        .since_hours
        .map(|hours| now_ms.saturating_sub((hours * 3_600_000.0).round() as u64))
        .or(filter.from_ms);
    let upper_bound = filter.to_ms;

    let filtered = corpus
        .samples
        .iter()
        .filter(|sample| {
            lower_bound.is_none_or(|lo| sample.timestamp_ms >= lo)
                && upper_bound.is_none_or(|hi| sample.timestamp_ms <= hi)
        })
        .collect::<Vec<_>>();

    let mut sessions_in_window = BTreeSet::new();
    for sample in &filtered {
        sessions_in_window.insert(sample.session.as_str());
    }

    let median_dt = median_sample_dt(&filtered);
    let total_samples = filtered.len() as u64;
    let mut observed_duration_seconds = 0.0_f64;

    let mut workloads: BTreeMap<String, WorkloadStats> = BTreeMap::new();
    let mut concurrent_samples = 0_u64;
    let mut concurrent_peak_cpu = 0.0_f64;
    let mut concurrent_peak_load = 0.0_f64;
    let mut concurrent_pairs: BTreeMap<(String, String), u64> = BTreeMap::new();

    let mut stuck_samples = 0_u64;
    let mut stuck_labels: BTreeSet<String> = BTreeSet::new();
    let mut duplicate_tools: BTreeMap<String, DuplicateToolStats> = BTreeMap::new();
    let mut duplicate_total_samples = 0_u64;
    let mut duplicate_peak_cpu = 0.0_f64;

    let mut gpu_hot: BTreeMap<String, GpuContentionStats> = BTreeMap::new();

    let mut orphans: BTreeMap<(u64, u64, String), OrphanStats> = BTreeMap::new();
    let mut rss_tracks: BTreeMap<(String, u64, u64, String), RssTrack> = BTreeMap::new();

    let mut spotlight_hot_samples = 0_u64;
    let mut spotlight_peak_cpu = 0.0_f64;
    let mut spotlight_core_seconds = 0.0_f64;

    let mut fair_samples = 0_u64;
    let mut serious_samples = 0_u64;
    let mut critical_samples = 0_u64;
    let mut thermal_culprits: BTreeMap<String, f64> = BTreeMap::new();

    for (idx, sample) in filtered.iter().enumerate() {
        let dt = sample_dt(&filtered, idx, median_dt);
        observed_duration_seconds += dt;
        let row = &sample.row;
        let load_one = row["load"]
            .as_array()
            .and_then(|arr| arr.first())
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite() && *v >= 0.0)
            .unwrap_or(0.0);
        let thermal = row["thermal"].as_str().unwrap_or("");
        let is_elevated_thermal = matches!(thermal, "Fair" | "Serious" | "Critical");
        match thermal {
            "Fair" => fair_samples += 1,
            "Serious" => serious_samples += 1,
            "Critical" => critical_samples += 1,
            _ => {}
        }

        let mut active_dev_sources: Vec<(String, f64)> = Vec::new();
        for src in row["sources"].as_array().into_iter().flatten() {
            let Some(label) = src["label"].as_str().map(logging::clean) else {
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
            let rss = src["rss_bytes"].as_u64().unwrap_or(0);

            let entry = workloads.entry(label.clone()).or_default();
            entry.active_samples += 1;
            entry.observed_seconds += dt;
            entry.cpu_sum += cpu;
            entry.peak_cpu_percent = entry.peak_cpu_percent.max(cpu);
            entry.peak_rss_bytes = entry.peak_rss_bytes.max(rss);
            entry.cpu_core_seconds += (cpu / 100.0) * dt;
            if let Some(g) = gpu {
                entry.gpu_sum += g;
                entry.gpu_samples += 1;
                entry.peak_gpu_percent = entry.peak_gpu_percent.max(g);
                entry.gpu_active_seconds += (g / 100.0) * dt;
                if g >= 25.0 && !is_window_server_label(&label) {
                    let g_entry = gpu_hot.entry(label.clone()).or_default();
                    g_entry.hot_samples += 1;
                    g_entry.gpu_active_seconds += (g / 100.0) * dt;
                    g_entry.gpu_sum += g;
                    g_entry.peak_gpu_percent = g_entry.peak_gpu_percent.max(g);
                }
            }
            if is_elevated_thermal {
                *thermal_culprits.entry(label.clone()).or_default() +=
                    (cpu + gpu.unwrap_or(0.0)) * dt;
            }
            if cpu >= 50.0 && is_dev_build_test_label(&label) {
                active_dev_sources.push((label, cpu));
            }
        }

        if active_dev_sources.len() >= 2 {
            let combined: f64 = active_dev_sources.iter().map(|(_, cpu)| *cpu).sum();
            if combined >= 250.0 {
                concurrent_samples += 1;
                concurrent_peak_cpu = concurrent_peak_cpu.max(combined);
                concurrent_peak_load = concurrent_peak_load.max(load_one);
                active_dev_sources.sort_by(|a, b| a.0.cmp(&b.0));
                for i in 0..active_dev_sources.len() {
                    for j in (i + 1)..active_dev_sources.len() {
                        *concurrent_pairs
                            .entry((
                                active_dev_sources[i].0.clone(),
                                active_dev_sources[j].0.clone(),
                            ))
                            .or_default() += 1;
                    }
                }
            }
        }

        let mut sample_stuck = false;
        let mut tool_buckets: BTreeMap<String, (usize, f64)> = BTreeMap::new();
        let mut spotlight_cpu = 0.0_f64;

        for proc_row in row["processes"].as_array().into_iter().flatten() {
            let Some(raw_name) = proc_row["name"].as_str() else {
                continue;
            };
            let name = logging::clean(raw_name);
            let cpu = proc_row["cpu_percent"]
                .as_f64()
                .filter(|v| v.is_finite() && *v >= 0.0)
                .unwrap_or(0.0);
            let rss = proc_row["rss_bytes"].as_u64().unwrap_or(0);
            let pid = proc_row["pid"].as_u64().unwrap_or(0);
            let start = proc_row["start_time_seconds"].as_u64().unwrap_or(0);

            if is_cli_scanner_name(&name) && cpu >= 50.0 {
                let bucket = tool_buckets.entry(name.to_ascii_lowercase()).or_default();
                bucket.0 += 1;
                bucket.1 += cpu;
            }
            if is_spotlight_name(&name) {
                spotlight_cpu += cpu;
            }

            if let Some(tags) = proc_row["anomalies"].as_array() {
                for tag in tags.iter().filter_map(Value::as_str) {
                    if tag == "stuck" {
                        sample_stuck = true;
                        stuck_labels.insert(format!("{name} (PID {pid})"));
                    } else if tag == "orphan" {
                        let o = orphans
                            .entry((pid, start, name.clone()))
                            .or_insert_with(|| OrphanStats {
                                name: name.clone(),
                                ..OrphanStats::default()
                            });
                        o.samples += 1;
                        o.peak_cpu = o.peak_cpu.max(cpu);
                        o.peak_rss = o.peak_rss.max(rss);
                    }
                }
            }

            if rss > 0 && pid > 0 {
                let key = (sample.session.clone(), pid, start, name.clone());
                let track = rss_tracks.entry(key).or_insert_with(|| RssTrack {
                    name: name.clone(),
                    pid,
                    start,
                    samples: 0,
                    first_ms: sample.timestamp_ms,
                    last_ms: sample.timestamp_ms,
                    first_rss: rss,
                    last_rss: rss,
                    monotonic_non_decreasing: true,
                });
                if track.samples > 0 && rss < track.last_rss {
                    track.monotonic_non_decreasing = false;
                }
                if sample.timestamp_ms < track.first_ms {
                    track.first_ms = sample.timestamp_ms;
                    track.first_rss = rss;
                }
                if sample.timestamp_ms >= track.last_ms {
                    track.last_ms = sample.timestamp_ms;
                    track.last_rss = rss;
                }
                track.samples += 1;
            }
        }

        if sample_stuck {
            stuck_samples += 1;
        }
        let mut had_dup = false;
        for (tool, (count, combined)) in tool_buckets {
            if count >= 2 {
                had_dup = true;
                duplicate_peak_cpu = duplicate_peak_cpu.max(combined);
                let stat = duplicate_tools.entry(tool).or_default();
                stat.samples += 1;
                stat.peak_concurrent = stat.peak_concurrent.max(count);
                stat.peak_combined_cpu = stat.peak_combined_cpu.max(combined);
            }
        }
        if had_dup {
            duplicate_total_samples += 1;
        }
        if spotlight_cpu >= 80.0 {
            spotlight_hot_samples += 1;
            spotlight_peak_cpu = spotlight_peak_cpu.max(spotlight_cpu);
            spotlight_core_seconds += (spotlight_cpu / 100.0) * dt;
        }
    }

    let mut possible_leaks = Vec::new();
    for track in rss_tracks.into_values() {
        let growth = track.last_rss.saturating_sub(track.first_rss);
        let min_growth = LEAK_MIN_GROWTH_BYTES.max(track.first_rss / 10);
        if track.samples >= LEAK_MIN_SAMPLES
            && track.monotonic_non_decreasing
            && track.last_ms.saturating_sub(track.first_ms) >= LEAK_MIN_DURATION_MS
            && growth >= min_growth
        {
            possible_leaks.push((track.name, track.pid, track.start, growth, track.last_rss));
        }
    }
    possible_leaks.sort_by(|a, b| b.3.cmp(&a.3).then_with(|| a.0.cmp(&b.0)));

    let mut findings = Vec::new();

    // 1. Concurrent builds/tests
    if concurrent_samples >= 2 || (concurrent_samples >= 1 && concurrent_peak_cpu >= 500.0) {
        let mut pairs = concurrent_pairs.into_iter().collect::<Vec<_>>();
        pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let top_pair = pairs
            .first()
            .map(|((a, b), count)| format!("{a} + {b} ({count} readings)"))
            .unwrap_or_default();
        let severity = if concurrent_peak_cpu >= 400.0 || concurrent_samples >= 5 {
            "high"
        } else {
            "medium"
        };
        let load_note = if concurrent_peak_load > 0.0 {
            format!(", peak Load {concurrent_peak_load:.2}")
        } else {
            String::new()
        };
        findings.push(Finding {
            id: "concurrent_build_test",
            severity,
            title: "Concurrent build/test workloads overlapping".to_owned(),
            evidence: format!(
                "{concurrent_samples} reading(s) had >=2 dev/test workloads >=50% CPU at once (peak combined {concurrent_peak_cpu:.1}% CPU{load_note}); top pair: {top_pair}."
            ),
            recommendation: "Serialize heavy build/test jobs across agent worktrees (shared lock/queue or fewer parallel Playwright/test shards) to cut contention and heat spikes.".to_owned(),
            metrics: json!({
                "overlap_samples": concurrent_samples,
                "peak_combined_cpu_percent": round1(concurrent_peak_cpu),
                "peak_load_one": round2(concurrent_peak_load),
                "top_pairs": pairs.iter().take(3).map(|((a, b), count)| json!({"pair": [a, b], "samples": count})).collect::<Vec<_>>(),
            }),
        });
    }

    // 2. Duplicate or stuck CLI scans
    if stuck_samples >= 1 || duplicate_total_samples >= 1 {
        let total_events = stuck_samples.max(duplicate_total_samples);
        let severity = if total_events >= 3 || duplicate_peak_cpu >= 250.0 {
            "high"
        } else {
            "medium"
        };
        let mut has_search = stuck_samples > 0;
        let mut has_build = false;
        let mut parts = Vec::new();
        if stuck_samples > 0 {
            let names = stuck_labels
                .iter()
                .take(3)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ");
            parts.push(format!(
                "{stuck_samples} reading(s) with stuck CLI command(s): {names}"
            ));
        }
        if duplicate_total_samples > 0 {
            let mut tools = duplicate_tools.into_iter().collect::<Vec<_>>();
            tools.sort_by(|a, b| b.1.samples.cmp(&a.1.samples).then_with(|| a.0.cmp(&b.0)));
            for (tool, _) in &tools {
                has_search |= is_search_cli_name(tool);
                has_build |= is_build_lint_cli_name(tool);
            }
            let desc = tools
                .iter()
                .take(3)
                .map(|(tool, st)| {
                    format!(
                        "{}× {tool} (peak {:.1}% CPU, {} reading(s))",
                        st.peak_concurrent, st.peak_combined_cpu, st.samples
                    )
                })
                .collect::<Vec<_>>()
                .join(", ");
            let kind_word = if has_build && !has_search {
                "build/lint commands"
            } else {
                "CLI commands"
            };
            parts.push(format!("duplicate concurrent {kind_word}: {desc}"));
        }
        let (title, recommendation) = match (has_search, has_build) {
            (false, true) => (
                "Duplicate concurrent build/lint commands burning CPU",
                "Deduplicate or serialize concurrent build/typecheck jobs across worktrees (shared lock/queue or diff-scoped verify:affected).",
            ),
            (true, true) => (
                "Stuck or duplicate CLI and build commands burning CPU",
                "Switch recursive grep/find scans to scoped rg with timeouts, and serialize concurrent cargo/tsc/lint jobs across worktrees.",
            ),
            _ => (
                "Stuck or duplicate CLI scans burning CPU",
                "Switch recursive grep/find scans to scoped rg with .gitignore/timeout guards and deduplicate concurrent agent searches.",
            ),
        };
        findings.push(Finding {
            id: "duplicate_or_stuck_cli",
            severity,
            title: title.to_owned(),
            evidence: format!("{}.", parts.join("; ")),
            recommendation: recommendation.to_owned(),
            metrics: json!({
                "stuck_samples": stuck_samples,
                "duplicate_samples": duplicate_total_samples,
                "peak_duplicate_cpu_percent": round1(duplicate_peak_cpu),
            }),
        });
    }

    // 3. Chronic GPU contention (non-WindowServer)
    if total_samples > 0 {
        let mut gpu_candidates = gpu_hot
            .into_iter()
            .filter(|(_, st)| {
                let share = st.hot_samples as f64 / total_samples as f64;
                st.hot_samples >= 3 && (share >= 0.10 || st.gpu_active_seconds >= 120.0)
            })
            .collect::<Vec<_>>();
        gpu_candidates.sort_by(|a, b| {
            b.1.gpu_active_seconds
                .total_cmp(&a.1.gpu_active_seconds)
                .then_with(|| a.0.cmp(&b.0))
        });
        if let Some((top_label, top_stat)) = gpu_candidates.first() {
            let share = top_stat.hot_samples as f64 / total_samples as f64;
            let avg_hot_gpu = top_stat.gpu_sum / top_stat.hot_samples as f64;
            let severity = if share >= 0.25
                || top_stat.gpu_active_seconds >= 300.0
                || top_stat.peak_gpu_percent >= 60.0
            {
                "high"
            } else {
                "medium"
            };
            let recommendation = if is_browser_label(top_label) {
                "Close or suspend idle WebGL/3D preview tabs (e.g. duplicate localhost dev previews) when not actively inspecting them.".to_owned()
            } else {
                "Pause or throttle continuous GPU rendering in this workload while running long agent/build sessions.".to_owned()
            };
            let second_note = gpu_candidates
                .get(1)
                .map(|(lbl, st)| {
                    format!(
                        "; also {lbl} ({:.1}s active GPU, peak {:.1}%)",
                        st.gpu_active_seconds, st.peak_gpu_percent
                    )
                })
                .unwrap_or_default();
            findings.push(Finding {
                id: "chronic_gpu_contention",
                severity,
                title: "Sustained GPU contention from non-system workload".to_owned(),
                evidence: format!(
                    "{top_label} stayed >=25% GPU in {}/{total_samples} readings ({:.1}%, avg {:.1}%, peak {:.1}%, {:.1} GPU-active s){second_note}.",
                    top_stat.hot_samples,
                    share * 100.0,
                    avg_hot_gpu,
                    top_stat.peak_gpu_percent,
                    top_stat.gpu_active_seconds,
                ),
                recommendation,
                metrics: json!({
                    "top_sources": gpu_candidates.iter().take(2).map(|(label, st)| json!({
                        "label": label,
                        "hot_samples": st.hot_samples,
                        "share_percent": round1(st.hot_samples as f64 / total_samples as f64 * 100.0),
                        "peak_gpu_percent": round1(st.peak_gpu_percent),
                        "gpu_active_seconds": round1(st.gpu_active_seconds),
                    })).collect::<Vec<_>>(),
                }),
            });
        }
    }

    // 4. Orphan or POSSIBLE LEAK
    if !orphans.is_empty() || !possible_leaks.is_empty() {
        let max_orphan_cpu = orphans.values().map(|o| o.peak_cpu).fold(0.0_f64, f64::max);
        let max_orphan_rss = orphans.values().map(|o| o.peak_rss).fold(0_u64, u64::max);
        let severity = if !possible_leaks.is_empty()
            || max_orphan_cpu >= 50.0
            || max_orphan_rss >= HIGH_ORPHAN_RSS_BYTES
        {
            "high"
        } else {
            "medium"
        };
        let mut parts = Vec::new();
        if !orphans.is_empty() {
            let mut list = orphans.iter().collect::<Vec<_>>();
            list.sort_by(|a, b| {
                b.1.peak_rss
                    .cmp(&a.1.peak_rss)
                    .then_with(|| b.1.peak_cpu.total_cmp(&a.1.peak_cpu))
            });
            let top = list
                .iter()
                .take(3)
                .map(|((pid, _, _), st)| {
                    format!(
                        "{} (PID {pid}, {:.1}% CPU, {})",
                        st.name,
                        st.peak_cpu,
                        crate::memory::usage(st.peak_rss)
                    )
                })
                .collect::<Vec<_>>()
                .join(", ");
            parts.push(format!("{} orphan process(es): {top}", orphans.len()));
        }
        if !possible_leaks.is_empty() {
            let top = possible_leaks
                .iter()
                .take(2)
                .map(|(name, pid, _, growth, last)| {
                    format!(
                        "{name} (PID {pid}, POSSIBLE LEAK +{} to {})",
                        crate::memory::usage(*growth),
                        crate::memory::usage(*last)
                    )
                })
                .collect::<Vec<_>>()
                .join(", ");
            parts.push(top);
        }
        findings.push(Finding {
            id: "orphan_or_leak",
            severity,
            title: "Orphan workers or POSSIBLE LEAK growth detected".to_owned(),
            evidence: format!("{}.", parts.join("; ")),
            recommendation: "Inspect live owners in ferret status before manually confirming graceful stop (Delete → Enter); historical logs grant no stop authority.".to_owned(),
            metrics: json!({
                "orphan_count": orphans.len(),
                "possible_leak_count": possible_leaks.len(),
                "max_orphan_cpu_percent": round1(max_orphan_cpu),
                "max_orphan_rss_bytes": max_orphan_rss,
            }),
        });
    }

    // 5. Spotlight dev churn
    if spotlight_hot_samples >= 3 {
        let severity = if spotlight_hot_samples >= 10 || spotlight_peak_cpu >= 150.0 {
            "medium"
        } else {
            "info"
        };
        findings.push(Finding {
            id: "spotlight_dev_churn",
            severity,
            title: "Spotlight indexing elevated during observed work".to_owned(),
            evidence: format!(
                "Spotlight indexers reached >=80% combined CPU in {spotlight_hot_samples} reading(s) (peak {spotlight_peak_cpu:.1}% CPU, {spotlight_core_seconds:.1} core-s)."
            ),
            recommendation: "Exclude heavy build artifact directories (target/, node_modules/, .git worktrees) in System Settings → Spotlight → Search Privacy.".to_owned(),
            metrics: json!({
                "hot_samples": spotlight_hot_samples,
                "peak_cpu_percent": round1(spotlight_peak_cpu),
                "cpu_core_seconds": round1(spotlight_core_seconds),
            }),
        });
    }

    // 6. Thermal pressure
    let severe_samples = serious_samples + critical_samples;
    if total_samples > 0
        && (severe_samples >= 1
            || (fair_samples >= 5 && (fair_samples as f64 / total_samples as f64) >= 0.20))
    {
        let elevated = fair_samples + severe_samples;
        let share = elevated as f64 / total_samples as f64;
        let severity = if severe_samples >= 1 {
            "high"
        } else {
            "medium"
        };
        let mut culprits = thermal_culprits.into_iter().collect::<Vec<_>>();
        culprits.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let top_culprits = culprits
            .iter()
            .take(2)
            .map(|(label, _)| label.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let culprit_note = if top_culprits.is_empty() {
            String::new()
        } else {
            format!("; busiest during elevated state: {top_culprits}")
        };
        findings.push(Finding {
            id: "thermal_pressure",
            severity,
            title: "Elevated macOS thermal state observed".to_owned(),
            evidence: format!(
                "{elevated}/{total_samples} readings ({:.1}%) above Nominal (Fair={fair_samples}, Serious={serious_samples}, Critical={critical_samples}){culprit_note}.",
                share * 100.0
            ),
            recommendation: "Reduce concurrent CPU/GPU load and verify vents/ambient cooling before sustained batch runs.".to_owned(),
            metrics: json!({
                "fair_samples": fair_samples,
                "serious_samples": serious_samples,
                "critical_samples": critical_samples,
                "elevated_share_percent": round1(share * 100.0),
            }),
        });
    }

    findings.sort_by(|a, b| {
        severity_rank(b.severity)
            .cmp(&severity_rank(a.severity))
            .then_with(|| a.id.cmp(b.id))
    });

    let mut ranked_workloads = workloads.into_iter().collect::<Vec<_>>();
    ranked_workloads.sort_by(|a, b| {
        let a_cost = a.1.cpu_core_seconds + a.1.gpu_active_seconds;
        let b_cost = b.1.cpu_core_seconds + b.1.gpu_active_seconds;
        b_cost.total_cmp(&a_cost).then_with(|| a.0.cmp(&b.0))
    });
    let top_workloads = ranked_workloads
        .into_iter()
        .take(10)
        .map(|(label, st)| {
            let avg_cpu = if st.active_samples > 0 {
                st.cpu_sum / st.active_samples as f64
            } else {
                0.0
            };
            let avg_gpu = (st.gpu_samples > 0).then(|| round1(st.gpu_sum / st.gpu_samples as f64));
            let peak_gpu = (st.peak_gpu_percent >= 0.1).then(|| round1(st.peak_gpu_percent));
            json!({
                "label": label,
                "active_samples": st.active_samples,
                "observed_seconds": round1(st.observed_seconds),
                "avg_cpu_percent": round1(avg_cpu),
                "peak_cpu_percent": round1(st.peak_cpu_percent),
                "avg_gpu_percent": avg_gpu,
                "peak_gpu_percent": peak_gpu,
                "peak_rss_bytes": st.peak_rss_bytes,
                "cpu_core_seconds": round1(st.cpu_core_seconds),
                "gpu_active_seconds": round1(st.gpu_active_seconds),
            })
        })
        .collect::<Vec<_>>();

    let serialized_findings = findings
        .into_iter()
        .map(|f| {
            json!({
                "id": f.id,
                "severity": f.severity,
                "title": f.title,
                "evidence": f.evidence,
                "recommendation": f.recommendation,
                "metrics": f.metrics,
            })
        })
        .collect::<Vec<_>>();

    Ok(json!({
        "schema_version": 1,
        "directory": directory,
        "window": {
            "from_ms": filtered.first().map(|s| s.timestamp_ms),
            "to_ms": filtered.last().map(|s| s.timestamp_ms),
            "retained_samples": total_samples,
            "observed_duration_seconds": round1(observed_duration_seconds),
            "sessions_inspected": sessions_in_window.len(),
            "files_inspected": corpus.files_inspected,
            "disk_bytes": corpus.disk_bytes,
            "max_disk_bytes": corpus.max_disk_bytes,
        },
        "findings": serialized_findings,
        "workloads": top_workloads,
        "warnings": corpus.warnings,
        "limits": "Advice is derived strictly from observed CPU/GPU/RSS/thermal readings; unrecorded gaps, command arguments, and exact per-process watts are unknown. Historical logs grant no stop authority."
    }))
}

pub fn print_advice(directory: &Path, filter: &AdviseFilter, json_output: bool) -> io::Result<()> {
    let report = analyze(directory, filter)?;
    crate::advise_format::render_report(directory, &report, json_output)
}
