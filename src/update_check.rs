use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::monitor_service;

pub const UPDATE_CHECK_ENDPOINT: &str = "https://tomtang3.ai/api/ferret/version";
pub const CHECK_INTERVAL_SECS: u64 = 86_400;
const CACHE_FILE_NAME: &str = ".update-check.json";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateNotice {
    pub latest: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoarseEnvInfo {
    pub version: String,
    pub arch: &'static str,
    pub macos_major: String,
    pub ram_bucket: &'static str,
    pub monitor_enabled: bool,
}

pub fn is_disabled_by_env<F>(get_var: F) -> bool
where
    F: Fn(&str) -> Option<String>,
{
    let truthy = |name: &str| {
        get_var(name).is_some_and(|v| {
            let trimmed = v.trim();
            !trimmed.is_empty()
                && !matches!(trimmed.to_ascii_lowercase().as_str(), "0" | "false" | "no")
        })
    };
    truthy("FERRET_NO_UPDATE_CHECK") || truthy("DO_NOT_TRACK") || truthy("CI")
}

pub fn ram_bucket(total_memory_bytes: u64) -> &'static str {
    let gib = total_memory_bytes / (1024 * 1024 * 1024);
    if gib == 0 {
        "unknown"
    } else if gib <= 16 {
        "<=16"
    } else if gib <= 36 {
        "24-36"
    } else if gib <= 64 {
        "48-64"
    } else {
        "96+"
    }
}

pub fn current_arch() -> &'static str {
    match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x86_64",
        _ => "unknown",
    }
}

pub fn parse_macos_major(raw: &str) -> String {
    let first = raw.trim().split('.').next().unwrap_or("");
    if let Ok(major) = first.parse::<u16>()
        && (10..=99).contains(&major)
    {
        return major.to_string();
    }
    "unknown".to_owned()
}

fn detect_macos_major() -> String {
    let Ok(out) = Command::new("/usr/bin/sw_vers")
        .arg("-productVersion")
        .output()
    else {
        return "unknown".to_owned();
    };
    if !out.status.success() {
        return "unknown".to_owned();
    }
    parse_macos_major(&String::from_utf8_lossy(&out.stdout))
}

pub fn build_query_url(info: &CoarseEnvInfo) -> String {
    format!(
        "{UPDATE_CHECK_ENDPOINT}?v={}&arch={}&macos={}&ram={}&mon={}",
        info.version,
        info.arch,
        info.macos_major,
        info.ram_bucket,
        if info.monitor_enabled { "1" } else { "0" }
    )
}

pub fn parse_semver(raw: &str) -> Option<(u16, u16, u16)> {
    let trimmed = raw.trim().strip_prefix('v').unwrap_or(raw.trim());
    let mut parts = trimmed.split('.');
    let major = parts.next()?.parse::<u16>().ok()?;
    let minor = parts.next()?.parse::<u16>().ok()?;
    let patch = parts.next()?.parse::<u16>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

pub fn is_newer_version(current: &str, latest: &str) -> bool {
    match (parse_semver(current), parse_semver(latest)) {
        (Some(cur), Some(lat)) => lat > cur,
        _ => false,
    }
}

pub fn format_update_notice(current: &str, latest: &str) -> Option<UpdateNotice> {
    if !is_newer_version(current, latest) {
        return None;
    }
    let clean = latest.trim().strip_prefix('v').unwrap_or(latest.trim());
    Some(UpdateNotice {
        latest: clean.to_owned(),
        message: format!(
            "Update available: ferret v{clean} (curl -fsSL https://tomtang3.ai/ferret/install.sh | bash)"
        ),
    })
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn cache_path(log_dir: &Path) -> PathBuf {
    log_dir.join(CACHE_FILE_NAME)
}

fn read_cached_latest(path: &Path, now_secs: u64) -> Option<String> {
    let raw = fs::read_to_string(path).ok()?;
    let parsed: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let checked_at = parsed.get("checked_at_secs")?.as_u64()?;
    if now_secs.saturating_sub(checked_at) >= CHECK_INTERVAL_SECS {
        return None;
    }
    let latest = parsed.get("latest")?.as_str()?;
    parse_semver(latest)?;
    Some(latest.to_owned())
}

fn write_cache(path: &Path, now_secs: u64, latest: &str) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if fs::symlink_metadata(path)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
    {
        return;
    }
    let payload = serde_json::json!({
        "checked_at_secs": now_secs,
        "latest": latest,
    });
    if let Ok(mut file) = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
    {
        let _ = writeln!(file, "{payload}");
    }
}

fn fetch_latest_version(url: &str) -> Option<String> {
    let output = Command::new("/usr/bin/curl")
        .args([
            "-fsS",
            "--connect-timeout",
            "1",
            "--max-time",
            "2",
            "-H",
            "Accept: application/json",
            url,
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let parsed: serde_json::Value = serde_json::from_slice(&output.stdout).ok()?;
    let latest = parsed.get("latest")?.as_str()?;
    parse_semver(latest)?;
    Some(latest.to_owned())
}

/// Spawns at most one non-blocking 24-hour version check during interactive TUI launch.
/// Never runs in background monitor/record/once/CI modes or when DO_NOT_TRACK / FERRET_NO_UPDATE_CHECK is set.
pub fn spawn_interactive_check(
    log_dir: Option<PathBuf>,
    total_memory_bytes: u64,
) -> Option<Receiver<UpdateNotice>> {
    if is_disabled_by_env(|k| std::env::var(k).ok()) {
        return None;
    }
    let dir = log_dir?;
    let current = env!("CARGO_PKG_VERSION").to_owned();
    let monitor_enabled = monitor_service::plist_path()
        .map(|p| p.exists())
        .unwrap_or(false);
    let ram = ram_bucket(total_memory_bytes);
    let arch = current_arch();

    let (tx, rx) = mpsc::channel();
    let _ = thread::Builder::new()
        .name("ferret-update-check".to_owned())
        .spawn(move || {
            let now = now_unix_secs();
            let path = cache_path(&dir);
            let latest = if let Some(cached) = read_cached_latest(&path, now) {
                cached
            } else {
                let info = CoarseEnvInfo {
                    version: current.clone(),
                    arch,
                    macos_major: detect_macos_major(),
                    ram_bucket: ram,
                    monitor_enabled,
                };
                let url = build_query_url(&info);
                let Some(fetched) = fetch_latest_version(&url) else {
                    return;
                };
                write_cache(&path, now, &fetched);
                fetched
            };
            if let Some(notice) = format_update_notice(&current, &latest) {
                let _ = tx.send(notice);
            }
        });
    Some(rx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn respects_opt_out_and_ci_env_vars() {
        assert!(!is_disabled_by_env(|_| None));
        assert!(is_disabled_by_env(
            |k| (k == "DO_NOT_TRACK").then(|| "1".to_owned())
        ));
        assert!(is_disabled_by_env(|k| {
            (k == "FERRET_NO_UPDATE_CHECK").then(|| "true".to_owned())
        }));
        assert!(is_disabled_by_env(
            |k| (k == "CI").then(|| "true".to_owned())
        ));
        assert!(!is_disabled_by_env(
            |k| (k == "DO_NOT_TRACK").then(|| "0".to_owned())
        ));
    }

    #[test]
    fn buckets_ram_and_macos_major_coarsely_without_fingerprinting() {
        assert_eq!(ram_bucket(16 * 1024 * 1024 * 1024), "<=16");
        assert_eq!(ram_bucket(24 * 1024 * 1024 * 1024), "24-36");
        assert_eq!(ram_bucket(64 * 1024 * 1024 * 1024), "48-64");
        assert_eq!(ram_bucket(128 * 1024 * 1024 * 1024), "96+");
        assert_eq!(parse_macos_major("15.4.1"), "15");
        assert_eq!(parse_macos_major("26.0.1"), "26");
        assert_eq!(parse_macos_major("invalid"), "unknown");
    }

    #[test]
    fn builds_strict_zero_pii_query_url_and_compares_semver() {
        let url = build_query_url(&CoarseEnvInfo {
            version: "1.0.1".to_owned(),
            arch: "arm64",
            macos_major: "15".to_owned(),
            ram_bucket: "48-64",
            monitor_enabled: true,
        });
        assert_eq!(
            url,
            "https://tomtang3.ai/api/ferret/version?v=1.0.1&arch=arm64&macos=15&ram=48-64&mon=1"
        );
        assert!(is_newer_version("1.0.0", "1.0.1"));
        assert!(!is_newer_version("1.0.1", "1.0.1"));
        assert!(!is_newer_version("1.1.0", "1.0.9"));
        assert!(format_update_notice("1.0.0", "1.0.1").is_some());
        assert!(format_update_notice("1.0.1", "1.0.1").is_none());
    }
}
