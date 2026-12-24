//! Root-free macOS foreign-UID CPU supplement via `/bin/ps`.
//!
//! `sysinfo` reads per-process CPU through `proc_pidinfo(PROC_PIDTASKINFO)`,
//! which returns `EPERM` (0.0% CPU) for processes owned by another UID such as
//! `WindowServer` (`_windowserver`, UID 88) or `mds_stores` (root) when Ferret
//! runs without `sudo`. Reading `/bin/ps -ax -o pid=,uid=,%cpu=` takes ~15 ms
//! and supplies accurate CPU% for foreign-UID processes without requiring root.

use std::collections::HashMap;

pub(crate) fn parse_ps_cpu_output(
    stdout: &str,
    current_uid: Option<u32>,
) -> HashMap<u32, (u32, f64)> {
    let mut map = HashMap::new();
    for line in stdout.lines() {
        let mut parts = line.split_whitespace();
        let (Some(pid_s), Some(uid_s), Some(cpu_s)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let (Ok(pid), Ok(uid), Ok(cpu)) = (
            pid_s.parse::<u32>(),
            uid_s.parse::<u32>(),
            cpu_s.parse::<f64>(),
        ) else {
            continue;
        };
        if current_uid.is_some_and(|me| uid == me) || !cpu.is_finite() || cpu < 0.5 {
            continue;
        }
        map.insert(pid, (uid, (cpu * 10.0).round() / 10.0));
    }
    map
}

#[cfg(target_os = "macos")]
pub(crate) fn collect_foreign_cpu(current_uid: Option<u32>) -> HashMap<u32, (u32, f64)> {
    let Ok(output) = std::process::Command::new("/bin/ps")
        .args(["-ax", "-o", "pid=,uid=,%cpu="])
        .env("LC_ALL", "C")
        .output()
    else {
        return HashMap::new();
    };
    if !output.status.success() {
        return HashMap::new();
    }
    parse_ps_cpu_output(&String::from_utf8_lossy(&output.stdout), current_uid)
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn collect_foreign_cpu(_current_uid: Option<u32>) -> HashMap<u32, (u32, f64)> {
    HashMap::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_foreign_uid_cpu_and_skips_current_user() {
        let sample = "  607    88  47.1\n  100   501  92.3\n  150     0   0.2\n  200     0  12.46\nbad line\n";
        let map = parse_ps_cpu_output(sample, Some(501));
        assert_eq!(map.get(&607), Some(&(88, 47.1)));
        assert_eq!(map.get(&200), Some(&(0, 12.5)));
        assert!(!map.contains_key(&100));
        assert!(!map.contains_key(&150));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn invokes_system_ps_without_root() {
        let _map = collect_foreign_cpu(Some(unsafe { libc::geteuid() }));
    }
}
