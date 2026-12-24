use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

const OUTPUT_LIMIT: usize = 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(3);

pub(super) fn run(args: &[&str], cancelled: &AtomicBool) -> io::Result<String> {
    run_command(Command::new("docker").args(args), TIMEOUT, cancelled)
}

pub(super) fn run_command(
    command: &mut Command,
    timeout: Duration,
    cancelled: &AtomicBool,
) -> io::Result<String> {
    if cancelled.load(Ordering::Relaxed) {
        return Err(io::Error::from(io::ErrorKind::Interrupted));
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let stdout = child.stdout.take().expect("stdout is piped");
    let result = read_output(&mut child, stdout, timeout, cancelled);
    if result.is_err() {
        // Only Ferret's own read-only CLI helper, never an observed workload.
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

fn read_output(
    child: &mut Child,
    mut stdout: ChildStdout,
    timeout: Duration,
    cancelled: &AtomicBool,
) -> io::Result<String> {
    let fd = stdout.as_raw_fd();
    // SAFETY: stdout owns this valid descriptor for the entire observation.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags == -1 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } == -1 {
        return Err(io::Error::last_os_error());
    }
    let deadline = Instant::now() + timeout;
    let mut bytes = Vec::new();
    let mut eof = false;
    loop {
        if cancelled.load(Ordering::Relaxed) {
            return Err(io::Error::from(io::ErrorKind::Interrupted));
        }
        let mut chunk = [0; 8192];
        // Bound work between deadline checks, even for a continuously writing CLI.
        for _ in 0..8 {
            match stdout.read(&mut chunk) {
                Ok(0) => {
                    eof = true;
                    break;
                }
                Ok(count) => {
                    bytes.extend_from_slice(&chunk[..count]);
                    if bytes.len() > OUTPUT_LIMIT {
                        return Err(io::Error::other("Docker output limit exceeded"));
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            }
        }
        if let Some(status) = child.try_wait()? {
            if !status.success() {
                return Err(io::Error::other("Docker observation failed"));
            }
            if eof {
                return String::from_utf8(bytes)
                    .map_err(|_| io::Error::other("Docker output is not UTF-8"));
            }
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Docker observation timed out",
            ));
        }
        thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deadline_terminates_and_reaps_own_slow_helper() {
        let started = Instant::now();
        let error = run_command(
            Command::new("sleep").arg("10"),
            Duration::from_millis(40),
            &AtomicBool::new(false),
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn inherited_stdout_cannot_extend_deadline_after_helper_exits() {
        let started = Instant::now();
        let error = run_command(
            Command::new("sh").args(["-c", "sleep 0.2 & exit 0"]),
            Duration::from_millis(40),
            &AtomicBool::new(false),
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert!(started.elapsed() < Duration::from_millis(180));
    }

    #[test]
    fn oversized_output_cannot_fill_a_pipe_and_hang_collection() {
        let error = run_command(
            &mut Command::new("yes"),
            Duration::from_secs(1),
            &AtomicBool::new(false),
        )
        .unwrap_err();
        assert!(error.to_string().contains("output limit"));
    }
}
