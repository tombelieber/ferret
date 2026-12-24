use std::path::PathBuf;
use std::time::{Duration, Instant};

use ferret::monitor::{MemoryTrend, ProcessIdentity, ProcessRegistry};
use ferret::process::{DiskIoSample, ProcessSample};

fn process(
    pid: u32,
    start_time_seconds: u64,
    parent_pid: Option<u32>,
    cpu_percent: f64,
    memory_bytes: u64,
    command: &str,
) -> ProcessSample {
    ProcessSample {
        name: "fixture".into(),
        executable_path: None,
        pid,
        start_time_seconds,
        parent_pid,
        owner_uid: Some(501),
        owner_is_current_user: true,
        cpu_percent,
        gpu_percent: None,
        memory_bytes,
        disk_io: None,
        command: command.to_owned(),
        cwd: Some(PathBuf::from("/opt/dev/ferret")),
        run_time_seconds: 60,
        state: ferret::process::ProcessState::Active,
    }
}

#[test]
fn retains_available_disk_io_evidence_and_marks_missing_data_unavailable() {
    let mut registry = ProcessRegistry::new(2, 2);
    let mut sample = process(10, 100, Some(1), 0.0, 10, "node worker.js");
    sample.disk_io = Some(DiskIoSample {
        read_bytes_delta: 4_096,
        written_bytes_delta: 8_192,
        read_bytes_per_second: 2_048.0,
        written_bytes_per_second: 4_096.0,
    });
    registry.update(&[sample]);
    registry.update(&[process(10, 100, Some(1), 0.0, 10, "node worker.js")]);

    let io_history = registry
        .process(ProcessIdentity::new(10, 100))
        .expect("process should remain tracked")
        .io_history();
    assert_eq!(io_history.len(), 2);
    assert_eq!(
        io_history[0].as_ref().map(|io| io.written_bytes_delta),
        Some(8_192)
    );
    assert!(io_history[1].is_none());
}

#[test]
fn keeps_bounded_cpu_and_rss_history_for_low_cpu_processes() {
    let mut registry = ProcessRegistry::new(3, 2);

    for (cpu, rss) in [(0.0, 10), (0.0, 20), (0.1, 30), (0.0, 40)] {
        registry.update(&[process(10, 100, Some(1), cpu, rss, "node worker.js")]);
    }

    let record = registry
        .process(ProcessIdentity::new(10, 100))
        .expect("low CPU process remains tracked");
    assert_eq!(record.cpu_history(), &[0.0, 0.1, 0.0]);
    assert_eq!(record.rss_history(), &[20, 30, 40]);
}

#[test]
fn classifies_memory_growth_without_claiming_a_confirmed_leak() {
    let mut registry = ProcessRegistry::new(6, 2);
    let started = Instant::now();

    for (index, memory_bytes) in [100, 120, 140, 160, 180].into_iter().enumerate() {
        registry.update_at(
            &[process(
                10,
                100,
                Some(1),
                0.0,
                memory_bytes * 1024 * 1024,
                "node worker.js",
            )],
            started + Duration::from_secs(index as u64 * 150),
        );
    }

    let record = registry
        .process(ProcessIdentity::new(10, 100))
        .expect("process should remain tracked");
    assert_eq!(record.memory_trend(), MemoryTrend::PossibleLeak);
    assert_eq!(record.memory_trend().label(), "POSSIBLE LEAK");
}

#[test]
fn distinguishes_shorter_growth_from_a_possible_leak() {
    let mut registry = ProcessRegistry::new(6, 2);

    for memory_bytes in [100, 120, 140] {
        registry.update(&[process(
            10,
            100,
            Some(1),
            0.0,
            memory_bytes * 1024 * 1024,
            "node worker.js",
        )]);
    }

    let record = registry
        .process(ProcessIdentity::new(10, 100))
        .expect("process should remain tracked");
    assert_eq!(record.memory_trend(), MemoryTrend::Growing);
}

#[test]
fn does_not_call_a_rapid_growth_a_possible_leak() {
    let mut registry = ProcessRegistry::new(6, 2);

    for memory_bytes in [100, 120, 140, 160, 180] {
        registry.update(&[process(
            10,
            100,
            Some(1),
            0.0,
            memory_bytes * 1024 * 1024,
            "node worker.js",
        )]);
    }

    let record = registry
        .process(ProcessIdentity::new(10, 100))
        .expect("process should remain tracked");
    assert_eq!(record.memory_trend(), MemoryTrend::Growing);
}

#[test]
fn treats_a_new_start_time_as_a_distinct_process_identity() {
    let mut registry = ProcessRegistry::new(3, 2);

    registry.update(&[process(10, 100, Some(1), 0.0, 10, "node old.js")]);
    registry.update(&[process(10, 200, Some(1), 0.0, 10, "node new.js")]);

    assert!(registry.process(ProcessIdentity::new(10, 100)).is_some());
    assert!(registry.process(ProcessIdentity::new(10, 200)).is_some());
}

#[test]
fn records_a_child_respawn_only_when_its_same_parent_survives() {
    let mut registry = ProcessRegistry::new(4, 3);
    let parent = process(10, 100, Some(1), 0.0, 10, "bun --watch");
    let first_child = process(20, 200, Some(10), 0.0, 10, "node worker.js");

    registry.update(&[parent.clone(), first_child]);
    registry.update(std::slice::from_ref(&parent));
    registry.update(&[
        parent,
        process(21, 300, Some(10), 0.0, 10, "node worker.js"),
    ]);

    let record = registry
        .process(ProcessIdentity::new(21, 300))
        .expect("replacement child should be tracked");
    assert_eq!(record.respawn().restart_count, 1);
    assert_eq!(
        record.respawn().supervisor,
        Some(ProcessIdentity::new(10, 100))
    );
    assert_eq!(
        record.respawn().supervisor_command.as_deref(),
        Some("bun --watch")
    );
    assert_eq!(registry.children_of(ProcessIdentity::new(10, 100)).len(), 1);
}

#[test]
fn does_not_infer_a_supervisor_when_the_parent_was_replaced_too() {
    let mut registry = ProcessRegistry::new(4, 3);
    registry.update(&[
        process(10, 100, Some(1), 0.0, 10, "bun --watch"),
        process(20, 200, Some(10), 0.0, 10, "node worker.js"),
    ]);
    registry.update(&[]);
    registry.update(&[
        process(11, 300, Some(1), 0.0, 10, "bun --watch"),
        process(21, 400, Some(11), 0.0, 10, "node worker.js"),
    ]);

    let record = registry
        .process(ProcessIdentity::new(21, 400))
        .expect("replacement child should be tracked");
    assert_eq!(record.respawn().restart_count, 0);
    assert!(record.respawn().supervisor.is_none());
}
