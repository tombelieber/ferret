use ferret::logging::{SessionLog, observation, read_report};
use ferret::process::{DockerContext, ProcessSample};
use ferret::render::SystemSummary;
use ferret::thermal::ThermalState;
use serde_json::{Value, json};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

static NONCE: AtomicU64 = AtomicU64::new(0);
struct Directory(PathBuf);
impl Directory {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "ferret-log-test-{}-{}",
            std::process::id(),
            NONCE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
        Self(path)
    }
}
impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn sample(at: u64, cpu: f64) -> Value {
    json!({"timestamp_ms":at,"thermal":"Nominal","sources":[{"label":"worker","cpu_percent":cpu}]})
}

#[test]
fn records_private_metrics_without_arguments_working_directory_or_owner() {
    let dir = Directory::new();
    let mut log = SessionLog::open(&dir.0).unwrap();
    let process = ProcessSample {
        name: "node".into(),
        executable_path: Some("/usr/bin/node".into()),
        pid: 42,
        start_time_seconds: 100,
        parent_pid: Some(1),
        owner_uid: Some(501),
        owner_is_current_user: true,
        cpu_percent: 125.0,
        gpu_percent: None,
        memory_bytes: 1024,
        disk_io: None,
        command: "/usr/bin/node --api-key=FERRET_SECRET_123.app/Contents/x".into(),
        cwd: Some("/private/sensitive/project".into()),
        run_time_seconds: 60,
        state: ferret::process::ProcessState::Active,
    };
    log.append(observation(
        &[process],
        &DockerContext::default(),
        &ThermalState {
            label: "Nominal".into(),
            detail: "normal".into(),
            source: "test",
        },
        &SystemSummary {
            load_one: 1.0,
            load_five: 2.0,
            load_fifteen: 3.0,
            logical_cores: 8,
            memory_total_bytes: 1024,
            gpu: None,
        },
    ))
    .unwrap();
    let text = fs::read_to_string(log.path()).unwrap();
    assert!(!text.contains("FERRET_SECRET_123"));
    assert!(!text.contains("/private/sensitive"));
    assert!(!text.contains("owner_uid"));
    let row: Value = serde_json::from_str(text.lines().nth(1).unwrap()).unwrap();
    assert_eq!(row["processes"][0]["pid"], 42);
    assert_eq!(row["processes"][0]["name"], "node");
    assert_eq!(row["processes"][0]["cpu_percent"], 125.0);
    assert_eq!(
        fs::metadata(&dir.0).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(
        fs::metadata(log.path()).unwrap().permissions().mode() & 0o777,
        0o600
    );
}

#[test]
fn only_one_writer_owns_a_directory_and_lock_recovers_after_exit() {
    let dir = Directory::new();
    let first = SessionLog::open(&dir.0).unwrap();
    assert_eq!(
        SessionLog::open(&dir.0).err().unwrap().kind(),
        std::io::ErrorKind::WouldBlock
    );
    drop(first);
    assert!(SessionLog::open(&dir.0).is_ok());
}

#[test]
fn incomplete_last_line_is_reported_without_losing_completed_readings() {
    let dir = Directory::new();
    let mut log = SessionLog::open(&dir.0).unwrap();
    log.append(sample(1000, 25.0)).unwrap();
    log.append(sample(2000, 75.0)).unwrap();
    let path = log.path().to_owned();
    drop(log);
    OpenOptions::new()
        .append(true)
        .open(path)
        .unwrap()
        .write_all(b"{\"kind\":")
        .unwrap();
    let report = read_report(&dir.0, 5).unwrap();
    let session = &report["sessions"][0];
    assert_eq!(session["retained_samples"], 2);
    assert_eq!(session["source_peaks"][0]["peak_cpu_percent"], 75.0);
    assert_eq!(session["source_peaks"][0]["at_ms"], 2000);
    assert_eq!(session["state"], "active_or_interrupted");
    assert_eq!(report["warnings"].as_array().unwrap().len(), 1);
}

#[test]
fn segments_rotate_and_retained_window_is_readable() {
    let dir = Directory::new();
    let mut log = SessionLog::open(&dir.0).unwrap();
    for at in 0..75 {
        let mut row = sample(at, 10.0);
        row["padding"] = json!("x".repeat(60000));
        log.append(row).unwrap();
    }
    log.finish("test_finished").unwrap();
    drop(log);
    let report = read_report(&dir.0, 5).unwrap();
    let session = &report["sessions"][0];
    assert_eq!(session["retained_samples"], 75);
    assert_eq!(session["files"].as_array().unwrap().len(), 2);
    assert_eq!(session["end_reason"], "test_finished");
    for entry in fs::read_dir(&dir.0).unwrap().flatten() {
        assert!(entry.metadata().unwrap().len() <= 4 * 1024 * 1024);
    }
}

fn owned_segment(path: &Path) {
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(path)
        .unwrap();
    writeln!(
        file,
        "{}",
        json!({"format":"ferret-observation","schema_version":1,"kind":"start","session":"fixture"})
    )
    .unwrap();
}

#[test]
fn retention_bounds_own_segments_and_keeps_unrelated_files() {
    let dir = Directory::new();
    fs::write(dir.0.join("keep.txt"), "user data").unwrap();
    for n in 0..17 {
        let path = dir.0.join(format!("ferret-{n}-1-0000.jsonl"));
        owned_segment(&path);
        OpenOptions::new()
            .write(true)
            .open(path)
            .unwrap()
            .set_len(4 * 1024 * 1024)
            .unwrap();
    }
    let log = SessionLog::open(&dir.0).unwrap();
    let files = fs::read_dir(&dir.0)
        .unwrap()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|v| v == "jsonl"))
        .collect::<Vec<_>>();
    assert!(files.len() <= 16);
    assert!(
        files
            .iter()
            .map(|e| e.metadata().unwrap().len())
            .sum::<u64>()
            <= 64 * 1024 * 1024
    );
    assert_eq!(
        fs::read_to_string(dir.0.join("keep.txt")).unwrap(),
        "user data"
    );
    drop(log);
}

#[test]
fn expired_segments_are_removed_but_symlink_targets_are_untouched() {
    let dir = Directory::new();
    let old = dir.0.join("ferret-1-1-0000.jsonl");
    owned_segment(&old);
    File::options()
        .write(true)
        .open(&old)
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(8 * 86400))
        .unwrap();
    let outside = Directory::new();
    let target = outside.0.join("private.txt");
    fs::write(&target, "do not read or remove").unwrap();
    symlink(&target, dir.0.join("ferret-2-1-0000.jsonl")).unwrap();
    let log = SessionLog::open(&dir.0).unwrap();
    assert!(!old.exists());
    assert_eq!(fs::read_to_string(target).unwrap(), "do not read or remove");
    drop(log);
    assert!(
        !read_report(&dir.0, 5).unwrap()["warnings"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn symlink_directory_or_lock_cannot_redirect_recording() {
    let dir = Directory::new();
    let outside = Directory::new();
    symlink(&outside.0, dir.0.join("link")).unwrap();
    assert!(SessionLog::open(&dir.0.join("link")).is_err());
    assert!(SessionLog::open(&dir.0.join("link/subdirectory")).is_err());
    assert!(!outside.0.join("subdirectory").exists());
    fs::write(outside.0.join("target"), "unchanged").unwrap();
    symlink(outside.0.join("target"), dir.0.join(".writer.lock")).unwrap();
    assert!(SessionLog::open(&dir.0).is_err());
    assert_eq!(
        fs::read_to_string(outside.0.join("target")).unwrap(),
        "unchanged"
    );
}

#[test]
fn cached_guest_peaks_keep_measurement_time_and_replacement_identity() {
    let dir = Directory::new();
    let mut log = SessionLog::open(&dir.0).unwrap();
    for (id, at, cpu) in [("a".repeat(64), 5000, 70.0), ("b".repeat(64), 6000, 90.0)] {
        let mut row = sample(at, 10.0);
        // A cached batch can predate both the awake-time age and a sleep/wake gap.
        row["docker"] = json!({"reading_age_ms":2000,"observed_at_ms":at-4000,"containers":[{"id":id,"name":"web","guest_cpu_percent":cpu}]});
        log.append(row).unwrap();
    }
    log.finish("test_finished").unwrap();
    let report = read_report(&dir.0, 1).unwrap();
    let peaks = report["sessions"][0]["guest_container_peaks"]
        .as_array()
        .unwrap();
    assert_eq!(peaks.len(), 2);
    assert_eq!(peaks[0]["at_ms"], 2000);
    assert_eq!(peaks[1]["at_ms"], 1000);
    assert!(
        peaks[0]["label"]
            .as_str()
            .unwrap()
            .contains(&"b".repeat(64))
    );
}

#[test]
fn records_gpu_anomalies_and_heat_episodes_while_preserving_privacy() {
    let dir = Directory::new();
    let mut log = SessionLog::open(&dir.0).unwrap();
    let stuck_grep = ProcessSample {
        name: "grep".into(),
        executable_path: Some("/usr/bin/grep".into()),
        pid: 700,
        start_time_seconds: 500,
        parent_pid: Some(1),
        owner_uid: Some(501),
        owner_is_current_user: true,
        cpu_percent: 96.0,
        gpu_percent: None,
        memory_bytes: 8 * 1024 * 1024,
        disk_io: None,
        command: "grep -rn TOKEN_SHOULD_NOT_LEAK /private/work".into(),
        cwd: Some("/private/work".into()),
        run_time_seconds: 120,
        state: ferret::process::ProcessState::Active,
    };
    let gpu_chrome = ProcessSample {
        name: "Google Chrome Helper".into(),
        executable_path: Some(
            "/Applications/Google Chrome.app/Contents/Frameworks/Google Chrome Helper".into(),
        ),
        pid: 701,
        start_time_seconds: 501,
        parent_pid: Some(10),
        owner_uid: Some(501),
        owner_is_current_user: true,
        cpu_percent: 55.0,
        gpu_percent: Some(61.5),
        memory_bytes: 512 * 1024 * 1024,
        disk_io: None,
        command:
            "/Applications/Google Chrome.app/Contents/Frameworks/Google Chrome Helper --secret=XYZ"
                .into(),
        cwd: Some("/private/browser".into()),
        run_time_seconds: 600,
        state: ferret::process::ProcessState::Active,
    };
    let obs = observation(
        &[stuck_grep, gpu_chrome],
        &DockerContext::default(),
        &ThermalState {
            label: "Fair".into(),
            detail: "elevated".into(),
            source: "test",
        },
        &SystemSummary {
            load_one: 8.5,
            load_five: 7.5,
            load_fifteen: 6.5,
            logical_cores: 18,
            memory_total_bytes: 128 * 1024 * 1024 * 1024,
            gpu: Some(ferret::gpu::GpuSummary {
                device_utilization_percent: Some(63.0),
                renderer_utilization_percent: Some(58.0),
                tiler_utilization_percent: Some(10.0),
                in_use_memory_bytes: Some(2_000_000_000),
                allocated_memory_bytes: Some(8_000_000_000),
                source: "IOKit IOAccelerator",
            }),
        },
    );
    log.append(obs).unwrap();
    log.finish("test_finished").unwrap();
    let raw = fs::read_to_string(log.path()).unwrap();
    assert!(!raw.contains("TOKEN_SHOULD_NOT_LEAK"));
    assert!(!raw.contains("--secret=XYZ"));
    assert!(!raw.contains("/private/work"));
    assert!(!raw.contains("owner_uid"));

    let report = read_report(&dir.0, 5).unwrap();
    let session = &report["sessions"][0];
    assert_eq!(session["gpu_peak"]["device_percent"], 63.0);
    assert_eq!(session["gpu_peak"]["renderer_percent"], 58.0);
    assert_eq!(session["episodes"].as_array().unwrap().len(), 1);
    let ep = &session["episodes"][0];
    assert_eq!(ep["peak_thermal"], "Fair");
    assert_eq!(ep["peak_gpu_percent"], 63.0);
    let triggers = ep["triggers"].to_string();
    assert!(triggers.contains("thermal=Fair"), "{triggers}");
    assert!(triggers.contains("gpu>=35%"), "{triggers}");
    assert!(triggers.contains("stuck"), "{triggers}");
    assert!(triggers.contains("orphan"), "{triggers}");

    let anomalies = session["anomalies"].to_string();
    assert!(anomalies.contains("hot_gpu"), "{anomalies}");
    assert!(anomalies.contains("stuck"), "{anomalies}");
    assert!(anomalies.contains("orphan"), "{anomalies}");
    assert_eq!(session["process_gpu_peaks"][0]["peak_gpu_percent"], 61.5);
}

#[test]
fn detects_possible_leak_across_session_only_when_monotonic_and_ten_minutes_plus() {
    let dir = Directory::new();
    let mut log = SessionLog::open(&dir.0).unwrap();
    let start_ms = 1_700_000_000_000_u64;
    let mib = 1024 * 1024_u64;
    for (idx, rss_mib) in [200, 220, 240, 260, 280].into_iter().enumerate() {
        let at = start_ms + idx as u64 * 150_000; // 4 * 150s = 600s (10m)
        log.append(json!({
            "timestamp_ms": at,
            "thermal": "Nominal",
            "gpu": null,
            "sources": [{"label": "worker", "cpu_percent": 12.0}],
            "processes": [
                {"pid": 900, "start_time_seconds": 100, "name": "node", "cpu_percent": 12.0, "rss_bytes": rss_mib * mib},
                {"pid": 901, "start_time_seconds": 100, "name": "dipper", "cpu_percent": 5.0, "rss_bytes": if idx == 2 { 190 * mib } else { rss_mib * mib }}
            ]
        }))
        .unwrap();
    }
    log.finish("test_finished").unwrap();
    let report = read_report(&dir.0, 5).unwrap();
    let anomalies = report["sessions"][0]["anomalies"].as_array().unwrap();
    assert_eq!(anomalies.len(), 1, "{anomalies:?}");
    assert_eq!(anomalies[0]["kind"], "possible_leak");
    assert_eq!(anomalies[0]["growth_bytes"], 80 * mib);

    // Fewer than 5 readings or shorter than 10 minutes must NOT flag possible_leak.
    let short_dir = Directory::new();
    let mut short_log = SessionLog::open(&short_dir.0).unwrap();
    for (idx, rss_mib) in [200, 220, 240, 260, 280].into_iter().enumerate() {
        let at = start_ms + idx as u64 * 60_000; // 4 minutes total
        short_log
            .append(json!({
                "timestamp_ms": at,
                "thermal": "Nominal",
                "processes": [{"pid": 902, "start_time_seconds": 100, "name": "node", "cpu_percent": 5.0, "rss_bytes": rss_mib * mib}]
            }))
            .unwrap();
    }
    short_log.finish("test_finished").unwrap();
    let short_report = read_report(&short_dir.0, 5).unwrap();
    assert!(
        short_report["sessions"][0]["anomalies"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn human_logs_report_summary_episode_gpu_culprit_and_hides_empty_docker_section() {
    let dir = Directory::new();
    let mut log = SessionLog::open(&dir.0).unwrap();
    log.append(json!({
        "timestamp_ms": 1_797_782_789_000_u64,
        "thermal": "Fair",
        "load": [10.0, 9.0, 8.0],
        "gpu": {"device_percent": 73.0, "renderer_percent": 59.0, "source": "IOKit IOAccelerator"},
        "sources": [
            {"label": "build-tool", "cpu_percent": 500.0, "gpu_percent": null},
            {"label": "Browser rendering", "cpu_percent": 150.0, "gpu_percent": 69.1}
        ],
        "processes": [
            {"pid": 72923, "start_time_seconds": 100, "name": "Chrome Helper", "cpu_percent": 90.0, "gpu_percent": 69.1, "anomalies": ["hot_gpu"]}
        ],
        "docker": {"containers": []}
    }))
    .unwrap();
    log.finish("duration_elapsed").unwrap();

    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ferret"))
        .args(["logs", "--log-dir"])
        .arg(&dir.0)
        .output()
        .unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(output.status.success(), "{text}");
    assert!(text.contains("Summary: 1 heat episode"), "{text}");
    assert!(
        text.contains("GPU #1 Browser rendering (69.1% GPU)"),
        "{text}"
    );
    assert!(text.contains("Workload GPU peaks:"), "{text}");
    assert!(text.contains("UTC"), "{text}");
    assert!(!text.contains("Docker guest CPU peaks"), "{text}");

    let json_report = read_report(&dir.0, 5).unwrap();
    let hygiene = &json_report["sessions"][0]["hygiene"];
    assert_eq!(hygiene["clean"], false);
    assert_eq!(hygiene["max_thermal"], "Fair");
    assert_eq!(hygiene["thermal_throttling_risk"], false);
    assert_eq!(hygiene["elevated_episodes"], 1);
    assert_eq!(hygiene["anomaly_counts"]["hot_gpu"], 1);

    // A calm session with no episodes, no anomalies, and Nominal thermal is clean.
    let calm_dir = Directory::new();
    let mut calm_log = SessionLog::open(&calm_dir.0).unwrap();
    calm_log
        .append(json!({
            "timestamp_ms": 1_797_782_800_000_u64,
            "thermal": "Nominal",
            "gpu": {"device_percent": 5.0, "renderer_percent": 3.0, "source": "IOKit IOAccelerator"},
            "sources": [{"label": "Finder", "cpu_percent": 2.0}],
            "processes": [{"pid": 10, "start_time_seconds": 1, "name": "Finder", "cpu_percent": 2.0}]
        }))
        .unwrap();
    calm_log.finish("duration_elapsed").unwrap();
    let calm_report = read_report(&calm_dir.0, 1).unwrap();
    assert_eq!(calm_report["sessions"][0]["hygiene"]["clean"], true);
    assert_eq!(
        calm_report["sessions"][0]["hygiene"]["max_thermal"],
        "Nominal"
    );
}

#[test]
fn compact_observation_omits_null_defaults_and_stays_under_6kib_for_64_active_processes() {
    let mut samples = Vec::new();
    for i in 0..64_u32 {
        samples.push(ProcessSample {
            name: format!("worker-{i}"),
            executable_path: Some(format!("/usr/local/bin/worker-{i}").into()),
            pid: 50_000 + i,
            start_time_seconds: 1_700_000_000 + u64::from(i),
            parent_pid: Some(100),
            owner_uid: Some(501),
            owner_is_current_user: true,
            cpu_percent: if i < 20 { 12.345 } else { 0.0 },
            gpu_percent: None,
            memory_bytes: if i < 30 {
                300 * 1024 * 1024
            } else {
                4 * 1024 * 1024
            },
            disk_io: None,
            command: format!("worker-{i} --secret=SHOULD_NOT_APPEAR"),
            cwd: None,
            run_time_seconds: 120,
            state: if i < 20 {
                ferret::process::ProcessState::Active
            } else {
                ferret::process::ProcessState::Sleeping
            },
        });
    }
    let obs = observation(
        &samples,
        &DockerContext::default(),
        &ThermalState {
            label: "Nominal".into(),
            detail: "normal".into(),
            source: "test",
        },
        &SystemSummary {
            load_one: 2.345,
            load_five: 1.987,
            load_fifteen: 1.543,
            logical_cores: 18,
            memory_total_bytes: 128 * 1024 * 1024 * 1024,
            gpu: None,
        },
    );
    let encoded = serde_json::to_vec(&obs).unwrap();
    assert!(
        encoded.len() < 6 * 1024,
        "expected compact sample < 6 KiB, got {} bytes",
        encoded.len()
    );
    // 30 processes qualify (20 active + 10 sleeping >= 256 MiB), capped at 24.
    let procs = obs["processes"].as_array().unwrap();
    assert_eq!(procs.len(), 24);
    assert_eq!(obs["omitted_processes"], 40);
    assert!(obs.get("gpu").is_none());
    assert!(obs.get("anomaly_counts").is_none());
    assert!(obs.get("docker").is_none());
    let first = &procs[0];
    assert!(first.get("gpu_percent").is_none());
    assert!(first.get("disk_io").is_none());
    assert!(first.get("anomalies").is_none());
    assert!(first.get("state").is_none());
    let sleeping = &procs[23];
    assert!(sleeping.get("state").is_none());
    assert!(sleeping.get("cpu_percent").is_none());
}

#[test]
fn filters_single_sample_nominal_mild_blip_from_episodes() {
    let dir = Directory::new();
    let mut log = SessionLog::open(&dir.0).unwrap();
    log.append(json!({
        "timestamp_ms": 1_797_782_800_000_u64,
        "thermal": "Nominal",
        "gpu": {"device_percent": 38.0, "source": "IOKit IOAccelerator"},
        "sources": [{"label": "contactsd", "cpu_percent": 120.0}],
        "processes": [{"pid": 100, "start_time_seconds": 1, "name": "contactsd", "cpu_percent": 120.0}]
    }))
    .unwrap();
    log.finish("duration_elapsed").unwrap();

    let report = read_report(&dir.0, 1).unwrap();
    assert_eq!(
        report["sessions"][0]["episodes"].as_array().unwrap().len(),
        0
    );
    assert_eq!(report["sessions"][0]["hygiene"]["clean"], true);
}
