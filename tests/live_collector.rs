use std::time::Duration;

use ferret::collector::ProcessCollector;

#[test]
fn collects_the_current_process_with_its_working_directory() {
    let mut collector = ProcessCollector::new();
    std::thread::sleep(Duration::from_millis(250));
    let samples = collector.sample();
    let current_pid = std::process::id();
    let current = samples
        .iter()
        .find(|sample| sample.pid == current_pid)
        .expect("current test process should be present");

    assert!(
        current
            .cwd
            .as_deref()
            .is_some_and(|cwd| cwd.ends_with("ferret"))
    );
    assert!(current.run_time_seconds <= 60);
    assert!(current.start_time_seconds > 0);
    assert!(current.owner_uid.is_some());
    assert!(current.owner_is_current_user);

    #[cfg(target_os = "macos")]
    assert!(
        current.disk_io.is_some(),
        "macOS exposes per-process I/O deltas"
    );

    #[cfg(not(target_os = "macos"))]
    assert!(
        current.disk_io.is_none(),
        "unsupported platforms stay explicit"
    );
}
