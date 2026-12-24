use crate::cli::RecordOptions;
use crate::collector::{MINIMUM_SAMPLE_INTERVAL, ProcessCollector};
use crate::docker::DockerInspector;
use crate::logging::{self, SessionLog};
use crate::render::SystemSummary;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

static STOP: AtomicBool = AtomicBool::new(false);
extern "C" fn stop_recording(_: libc::c_int) {
    STOP.store(true, Ordering::Relaxed);
}

struct SignalGuard {
    int: libc::sigaction,
    term: libc::sigaction,
}
impl SignalGuard {
    fn install() -> io::Result<Self> {
        STOP.store(false, Ordering::Relaxed);
        // SAFETY: sigaction structs are initialized, handlers only store to a lock-free
        // atomic, and the previous dispositions are restored by this guard.
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = stop_recording as *const () as usize;
            libc::sigemptyset(&mut action.sa_mask);
            let mut int = std::mem::zeroed();
            let mut term = std::mem::zeroed();
            if libc::sigaction(libc::SIGINT, &action, &mut int) != 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::sigaction(libc::SIGTERM, &action, &mut term) != 0 {
                let error = io::Error::last_os_error();
                libc::sigaction(libc::SIGINT, &int, std::ptr::null_mut());
                return Err(error);
            }
            Ok(Self { int, term })
        }
    }
}
impl Drop for SignalGuard {
    fn drop(&mut self) {
        // SAFETY: these are the saved dispositions from the successful install.
        unsafe {
            libc::sigaction(libc::SIGINT, &self.int, std::ptr::null_mut());
            libc::sigaction(libc::SIGTERM, &self.term, std::ptr::null_mut());
        }
    }
}

fn remaining_budget(limit: Duration, awake: Duration, wall: Option<Duration>) -> Duration {
    limit.saturating_sub(awake.max(wall.unwrap_or_default()))
}

pub fn run(options: RecordOptions) -> io::Result<()> {
    let _signals = SignalGuard::install()?;
    let directory = options
        .log_dir
        .map(Ok)
        .unwrap_or_else(logging::default_directory)?;
    let mut log = SessionLog::open(&directory)?;
    let mut collector = ProcessCollector::new();
    let mut docker = DockerInspector::new(Duration::from_secs(10));
    let started = Instant::now();
    let wall_started = SystemTime::now();
    // Include suspend time without allowing wall-clock rollback to extend the
    // awake-time limit. A sleeping Mac exits on its first check after waking.
    let remaining = || {
        remaining_budget(
            options.duration,
            started.elapsed(),
            wall_started.elapsed().ok(),
        )
    };
    println!(
        "Recording for at most {}s · {}\nRead with: ferret logs",
        options.duration.as_secs(),
        log.path().display()
    );
    std::thread::sleep(MINIMUM_SAMPLE_INTERVAL);
    while !STOP.load(Ordering::Relaxed) && !remaining().is_zero() {
        let cycle = Instant::now();
        let samples = collector.sample();
        let context = docker.context();
        log.append(logging::observation(
            &samples,
            &context,
            &crate::thermal::collect(),
            &SystemSummary::current_with_gpu(collector.gpu_summary()),
        ))?;
        let wait = options
            .interval
            .saturating_sub(cycle.elapsed())
            .min(remaining());
        let until = Instant::now() + wait;
        while !STOP.load(Ordering::Relaxed) && !remaining().is_zero() && Instant::now() < until {
            std::thread::sleep(
                until
                    .saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(100)),
            );
        }
    }
    let reason = if STOP.load(Ordering::Relaxed) {
        "interrupted"
    } else {
        "duration_elapsed"
    };
    log.finish(reason)?;
    println!("Recording finished: {reason}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deadline_counts_sleep_without_extending_on_a_wall_clock_rollback() {
        let limit = Duration::from_secs(30);
        assert_eq!(
            remaining_budget(limit, Duration::from_secs(2), Some(Duration::from_secs(40))),
            Duration::ZERO
        );
        assert_eq!(
            remaining_budget(limit, Duration::from_secs(31), None),
            Duration::ZERO
        );
        assert_eq!(
            remaining_budget(limit, Duration::from_secs(2), Some(Duration::from_secs(12))),
            Duration::from_secs(18)
        );
    }
}
