use ferret::gpu::{GpuSnapshot, GpuTracker};
use std::collections::HashMap;
use std::time::{Duration, Instant};

#[test]
fn gpu_tracker_clamps_overlapping_queue_deltas_to_100_percent() {
    let mut tracker = GpuTracker::new();
    let t0 = Instant::now();
    let procs = vec![(607, 1000)];
    tracker.seed(
        GpuSnapshot {
            summary: None,
            per_pid_ns: HashMap::from([(607, 1_000_000_000)]),
        },
        &procs,
        t0,
    );

    // 9.643s of accumulatedGPUTime across overlapping queues in a 1s wall window
    // must clamp to 100.0% instead of emitting 964.3%.
    let t1 = t0 + Duration::from_secs(1);
    let (_, deltas) = tracker.update(
        GpuSnapshot {
            summary: None,
            per_pid_ns: HashMap::from([(607, 10_643_000_000)]),
        },
        &procs,
        t1,
    );
    assert!((deltas[&(607, 1000)] - 100.0).abs() < 1e-6);
}
