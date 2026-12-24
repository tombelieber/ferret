use std::process::Command;
use std::time::{Duration, Instant};

#[test]
fn bounded_recording_is_readable_after_the_recorder_exits() {
    let dir = std::env::temp_dir().join(format!("ferret-recording-e2e-{}", std::process::id()));
    let output = Command::new(env!("CARGO_BIN_EXE_ferret"))
        .args([
            "record",
            "--duration",
            "1",
            "--interval",
            "0.25",
            "--log-dir",
        ])
        .arg(&dir)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let output = Command::new(env!("CARGO_BIN_EXE_ferret"))
        .args(["logs", "--json", "--log-dir"])
        .arg(&dir)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("retained_samples"), "{text}");
    assert!(text.contains("duration_elapsed"), "{text}");
    let output = Command::new(env!("CARGO_BIN_EXE_ferret"))
        .args(["logs", "--log-dir"])
        .arg(&dir)
        .output()
        .unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(output.status.success(), "{text}");
    assert!(text.contains("UTC"), "{text}");
    assert!(text.contains("Process CPU peaks"), "{text}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn sigint_finishes_and_releases_the_recording_lock() {
    let dir = std::env::temp_dir().join(format!("ferret-interrupt-e2e-{}", std::process::id()));
    let mut child = Command::new(env!("CARGO_BIN_EXE_ferret"))
        .args([
            "record",
            "--duration",
            "30",
            "--interval",
            "0.25",
            "--log-dir",
        ])
        .arg(&dir)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if let Ok(report) = ferret::logging::read_report(&dir, 1)
            && report["sessions"][0]["retained_samples"]
                .as_u64()
                .unwrap_or(0)
                > 0
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "recorder did not produce a sample"
        );
        std::thread::sleep(Duration::from_millis(30));
    }
    // SAFETY: only this test's own freshly created recorder receives SIGINT.
    assert_eq!(unsafe { libc::kill(child.id() as i32, libc::SIGINT) }, 0);
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(status.success());
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "recorder did not stop"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let report = ferret::logging::read_report(&dir, 1).unwrap();
    assert_eq!(report["sessions"][0]["end_reason"], "interrupted");
    assert!(ferret::logging::SessionLog::open(&dir).is_ok());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn no_log_snapshot_does_not_create_a_log_directory() {
    let dir = std::env::temp_dir().join(format!("ferret-no-log-e2e-{}", std::process::id()));
    let output = Command::new(env!("CARGO_BIN_EXE_ferret"))
        .args(["status", "--once", "--no-log", "--log-dir"])
        .arg(&dir)
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(!dir.exists());
}

#[test]
fn rejects_unbounded_duration_and_invalid_sampling_before_creating_logs() {
    for args in [
        vec!["record", "--duration", "0"],
        vec!["record", "--duration", "86401"],
        vec!["record", "--interval", "NaN"],
        vec!["logs", "--last", "0"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_ferret"))
            .args(args)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2));
    }
}
