use crate::logging;
use serde_json::json;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub const LABEL: &str = "com.ferret.monitor";
pub const DEFAULT_INTERVAL_SECS: u64 = 10;
pub const DEFAULT_DURATION_SECS: u64 = 86_400;

static TMP_NONCE: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LaunchctlState {
    pub loaded: bool,
    pub running: bool,
    pub pid: Option<u32>,
    pub state: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlistConfig {
    pub binary: Option<String>,
    pub interval_secs: Option<u64>,
    pub log_dir: Option<PathBuf>,
}

pub fn plist_path() -> io::Result<PathBuf> {
    std::env::var_os("HOME")
        .map(|home| {
            PathBuf::from(home)
                .join("Library/LaunchAgents")
                .join(format!("{LABEL}.plist"))
        })
        .ok_or_else(|| io::Error::other("HOME is unavailable; cannot locate LaunchAgents"))
}

fn validate_path_text(path: &Path) -> io::Result<&str> {
    let text = path
        .to_str()
        .ok_or_else(|| io::Error::other("path must be valid UTF-8 for LaunchAgent plist"))?;
    if text.chars().any(char::is_control) {
        return Err(io::Error::other("path contains control characters"));
    }
    Ok(text)
}

fn xml_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

fn xml_unescape(input: &str) -> String {
    input
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

pub fn render_launch_agent_plist(
    binary: &Path,
    interval_secs: u64,
    log_dir: &Path,
) -> io::Result<String> {
    if !(1..=60).contains(&interval_secs) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "interval must be between 1 and 60 seconds",
        ));
    }
    let bin = xml_escape(validate_path_text(binary)?);
    let dir = xml_escape(validate_path_text(log_dir)?);
    Ok(format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{LABEL}</string>
  <key>ProgramArguments</key>
  <array>
    <string>{bin}</string>
    <string>record</string>
    <string>--duration</string>
    <string>{DEFAULT_DURATION_SECS}</string>
    <string>--interval</string>
    <string>{interval_secs}</string>
    <string>--log-dir</string>
    <string>{dir}</string>
  </array>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <true/>
  <key>ThrottleInterval</key>
  <integer>30</integer>
  <key>ProcessType</key>
  <string>Background</string>
  <key>LowPriorityIO</key>
  <true/>
  <key>Nice</key>
  <integer>10</integer>
  <key>StandardOutPath</key>
  <string>/dev/null</string>
  <key>StandardErrorPath</key>
  <string>/dev/null</string>
</dict>
</plist>
"#
    ))
}

pub fn parse_plist_config(xml: &str) -> PlistConfig {
    let mut cfg = PlistConfig::default();
    let Some(key_pos) = xml.find("<key>ProgramArguments</key>") else {
        return cfg;
    };
    let after_key = &xml[key_pos..];
    let Some(array_start) = after_key.find("<array>") else {
        return cfg;
    };
    let body = &after_key[array_start + "<array>".len()..];
    let Some(array_end) = body.find("</array>") else {
        return cfg;
    };
    let mut items = Vec::new();
    let mut rest = &body[..array_end];
    while let Some(start) = rest.find("<string>") {
        let after_start = &rest[start + "<string>".len()..];
        let Some(end) = after_start.find("</string>") else {
            break;
        };
        items.push(xml_unescape(&after_start[..end]));
        rest = &after_start[end + "</string>".len()..];
    }
    cfg.binary = items.first().cloned();
    let mut i = 1;
    while i + 1 < items.len() {
        match items[i].as_str() {
            "--interval" => {
                cfg.interval_secs = items[i + 1].parse::<u64>().ok();
                i += 2;
            }
            "--log-dir" => {
                cfg.log_dir = Some(PathBuf::from(&items[i + 1]));
                i += 2;
            }
            _ => i += 1,
        }
    }
    cfg
}

pub fn write_plist_safely(path: &Path, content: &str) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("LaunchAgent plist path has no parent directory"))?;
    fs::create_dir_all(parent)?;
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(io::Error::other(
                "refusing to overwrite symlink at LaunchAgent plist",
            ));
        }
        Ok(meta) if !meta.is_file() => {
            return Err(io::Error::other(
                "refusing to overwrite non-regular file at LaunchAgent plist",
            ));
        }
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let tmp_name = format!(
        "{LABEL}.plist.tmp.{}.{}",
        std::process::id(),
        TMP_NONCE.fetch_add(1, Ordering::Relaxed)
    );
    let tmp_path = parent.join(tmp_name);
    let write_res = (|| -> io::Result<()> {
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&tmp_path)?;
        file.write_all(content.as_bytes())?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(())
}

pub fn remove_plist_safely(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => Err(io::Error::other(
            "refusing to remove symlink at LaunchAgent plist",
        )),
        Ok(meta) if !meta.is_file() => Err(io::Error::other(
            "refusing to remove non-regular file at LaunchAgent plist",
        )),
        Ok(_) => {
            fs::remove_file(path)?;
            Ok(true)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

pub fn parse_launchctl_print(stdout: &str) -> LaunchctlState {
    let mut state = LaunchctlState {
        loaded: true,
        ..LaunchctlState::default()
    };
    for line in stdout.lines() {
        let trimmed = line.trim();
        if state.state.is_none()
            && let Some(val) = trimmed.strip_prefix("state = ")
        {
            let clean = val.trim();
            state.running = clean == "running";
            state.state = Some(clean.to_owned());
        } else if state.pid.is_none()
            && let Some(val) = trimmed.strip_prefix("pid = ")
        {
            state.pid = val.trim().parse::<u32>().ok();
        }
    }
    state
}

fn read_existing_plist(path: &Path) -> (bool, PlistConfig) {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() && !meta.file_type().is_symlink() => {
            let cfg = fs::read_to_string(path)
                .map(|xml| parse_plist_config(&xml))
                .unwrap_or_default();
            (true, cfg)
        }
        _ => (false, PlistConfig::default()),
    }
}

#[cfg(target_os = "macos")]
fn gui_domain() -> String {
    // SAFETY: geteuid is a side-effect-free identity query.
    let uid = unsafe { libc::geteuid() };
    format!("gui/{uid}")
}

#[cfg(target_os = "macos")]
fn query_launchctl() -> LaunchctlState {
    let service = format!("{}/{LABEL}", gui_domain());
    let Ok(output) = std::process::Command::new("launchctl")
        .args(["print", &service])
        .output()
    else {
        return LaunchctlState::default();
    };
    if !output.status.success() {
        return LaunchctlState::default();
    }
    parse_launchctl_print(&String::from_utf8_lossy(&output.stdout))
}

#[cfg(not(target_os = "macos"))]
fn query_launchctl() -> LaunchctlState {
    LaunchctlState::default()
}

fn resolve_log_dir(explicit: Option<PathBuf>) -> io::Result<PathBuf> {
    let path = match explicit {
        Some(p) => p,
        None => logging::default_directory()?,
    };
    if path.is_absolute() {
        Ok(path)
    } else {
        Ok(std::env::current_dir()?.join(path))
    }
}

fn check_not_symlink(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => Err(io::Error::other(format!(
            "refusing to use symlink log directory: {}",
            path.display()
        ))),
        Ok(_) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

#[cfg(target_os = "macos")]
pub fn install(interval_secs: u64, log_dir: Option<PathBuf>) -> io::Result<()> {
    let binary = std::env::current_exe()?.canonicalize()?;
    let log_dir = resolve_log_dir(log_dir)?;
    check_not_symlink(&log_dir)?;
    let plist = plist_path()?;
    let xml = render_launch_agent_plist(&binary, interval_secs, &log_dir)?;
    write_plist_safely(&plist, &xml)?;

    let domain = gui_domain();
    let service = format!("{domain}/{LABEL}");
    let was_loaded = query_launchctl().loaded;
    let _ = std::process::Command::new("launchctl")
        .args(["bootout", &service])
        .output();
    if was_loaded {
        for _ in 0..15 {
            if !query_launchctl().loaded {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }

    let bootstrap = std::process::Command::new("launchctl")
        .args(["bootstrap", &domain])
        .arg(&plist)
        .output()?;
    if !bootstrap.status.success() {
        let stderr = String::from_utf8_lossy(&bootstrap.stderr);
        return Err(io::Error::other(format!(
            "launchctl bootstrap failed: {}",
            stderr.trim()
        )));
    }

    let mut live = query_launchctl();
    for _ in 0..10 {
        if live.running {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
        live = query_launchctl();
    }

    let state_label = match (live.running, live.pid) {
        (true, Some(pid)) => format!("running (PID {pid})"),
        (true, None) => "running".to_owned(),
        (false, _) if live.loaded => live.state.unwrap_or_else(|| "loaded".to_owned()),
        (false, _) => "bootstrapped".to_owned(),
    };
    println!("Ferret background monitor installed · {LABEL}");
    println!("  State:    {state_label}");
    println!("  Interval: {interval_secs}s (read-only 24h rolling record cycles)");
    println!("  Binary:   {}", binary.display());
    println!("  Log dir:  {}", log_dir.display());
    println!("  Plist:    {}", plist.display());
    println!("Stop anytime: ferret monitor uninstall (saved logs are kept)");
    Ok(())
}

#[cfg(not(target_os = "macos"))]
pub fn install(_interval_secs: u64, _log_dir: Option<PathBuf>) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "ferret monitor requires macOS launchd",
    ))
}

#[cfg(target_os = "macos")]
pub fn uninstall() -> io::Result<()> {
    let service = format!("{}/{LABEL}", gui_domain());
    let _ = std::process::Command::new("launchctl")
        .args(["bootout", &service])
        .output();
    let plist = plist_path()?;
    let removed = remove_plist_safely(&plist)?;
    let log_dir = logging::default_directory().ok();
    if removed {
        println!("Ferret background monitor stopped and removed ({LABEL})");
    } else {
        println!("Ferret background monitor was not installed ({LABEL})");
    }
    if let Some(dir) = log_dir {
        println!("Saved logs preserved at {}", dir.display());
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
pub fn uninstall() -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "ferret monitor requires macOS launchd",
    ))
}

pub fn status(log_dir: Option<PathBuf>, json_output: bool) -> io::Result<()> {
    let plist = plist_path()?;
    let (installed, cfg) = read_existing_plist(&plist);
    let effective_log_dir = match log_dir.or_else(|| cfg.log_dir.clone()) {
        Some(path) => path,
        None => logging::default_directory()?,
    };
    let live = query_launchctl();
    let corpus = logging::read_retained_samples(&effective_log_dir)?;
    let retained_samples = corpus.samples.len() as u64;
    let first_ms = corpus.samples.first().map(|s| s.timestamp_ms);
    let last_ms = corpus.samples.last().map(|s| s.timestamp_ms);
    let interval_secs = cfg.interval_secs.unwrap_or(DEFAULT_INTERVAL_SECS);
    let avg_bytes_per_sample = (retained_samples > 0)
        .then_some((corpus.disk_bytes as f64 / retained_samples as f64).round() as u64);
    let latest_bytes_per_sample = (corpus.latest_segment_samples > 0).then_some(
        (corpus.latest_segment_bytes as f64 / corpus.latest_segment_samples as f64).round() as u64,
    );
    let capacity_basis_bytes = latest_bytes_per_sample.or(avg_bytes_per_sample);
    let estimated_capacity_hours = capacity_basis_bytes.filter(|&b| b > 0).map(|bytes| {
        let cap_samples = corpus.max_disk_bytes as f64 / bytes as f64;
        ((cap_samples * interval_secs as f64 / 3600.0) * 10.0).round() / 10.0
    });

    if json_output {
        let payload = json!({
            "schema_version": 1,
            "label": LABEL,
            "plist_path": plist,
            "installed": installed,
            "loaded": live.loaded,
            "running": live.running,
            "pid": live.pid,
            "state": live.state,
            "binary": cfg.binary,
            "interval_secs": cfg.interval_secs,
            "log_dir": effective_log_dir,
            "retention": {
                "retained_samples": retained_samples,
                "retained_from_ms": first_ms,
                "retained_to_ms": last_ms,
                "files_inspected": corpus.files_inspected,
                "disk_bytes": corpus.disk_bytes,
                "max_disk_bytes": corpus.max_disk_bytes,
                "avg_bytes_per_sample": avg_bytes_per_sample,
                "latest_bytes_per_sample": latest_bytes_per_sample,
                "estimated_capacity_hours": estimated_capacity_hours,
            },
            "warnings": corpus.warnings,
        });
        println!("{}", serde_json::to_string_pretty(&payload)?);
        return Ok(());
    }

    let state_text = match (installed, live.running, live.pid) {
        (_, true, Some(pid)) => format!("running (PID {pid})"),
        (_, true, None) => "running".to_owned(),
        (true, false, _) if live.loaded => live.state.unwrap_or_else(|| "loaded".to_owned()),
        (true, false, _) => "installed (not loaded)".to_owned(),
        (false, false, _) => "not installed".to_owned(),
    };
    println!("Ferret monitor · {LABEL}");
    println!("  State:    {state_text}");
    if let Some(secs) = cfg.interval_secs {
        println!("  Interval: {secs}s");
    }
    if let Some(bin) = &cfg.binary {
        println!("  Binary:   {bin}");
    }
    println!("  Plist:    {}", plist.display());
    println!("  Log dir:  {}", effective_log_dir.display());
    let used_mib = corpus.disk_bytes as f64 / (1024.0 * 1024.0);
    let max_mib = corpus.max_disk_bytes as f64 / (1024.0 * 1024.0);
    let avg_part = match (latest_bytes_per_sample, avg_bytes_per_sample) {
        (Some(latest), Some(avg)) if corpus.files_inspected > 1 && latest != avg => {
            format!(" · ~{:.1} KiB/sample (latest)", latest as f64 / 1024.0)
        }
        (Some(latest), _) => format!(" · ~{:.1} KiB/sample", latest as f64 / 1024.0),
        (None, Some(avg)) => format!(" · ~{:.1} KiB/sample", avg as f64 / 1024.0),
        (None, None) => String::new(),
    };
    let cap_part = estimated_capacity_hours
        .map(|h| format!(" · ~{h:.1}h cap @ {interval_secs}s"))
        .unwrap_or_default();
    println!(
        "  Storage:  {used_mib:.1}/{max_mib:.0} MiB across {} segment(s){avg_part}{cap_part}",
        corpus.files_inspected
    );
    if let (Some(from), Some(to)) = (first_ms, last_ms) {
        println!(
            "  Window:   {} → {} ({retained_samples} readings)",
            logging::format_timestamp_ms(from),
            logging::format_timestamp_ms(to)
        );
    } else {
        println!("  Window:   no retained readings");
    }
    for warning in &corpus.warnings {
        println!("  Warning:  {warning}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    fn temp_dir(tag: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "ferret-monitor-svc-{tag}-{}-{}",
            std::process::id(),
            TMP_NONCE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn renders_valid_low_priority_plist_and_escapes_xml() {
        let xml = render_launch_agent_plist(
            Path::new("/usr/local/bin/ferret&test"),
            10,
            Path::new("/var/tmp/ferret-logs/<Ferret>"),
        )
        .unwrap();
        assert!(xml.contains("<string>com.ferret.monitor</string>"));
        assert!(xml.contains("<string>record</string>"));
        assert!(xml.contains("<string>--duration</string>"));
        assert!(xml.contains("<string>86400</string>"));
        assert!(xml.contains("<string>--interval</string>"));
        assert!(xml.contains("<string>10</string>"));
        assert!(xml.contains("<key>RunAtLoad</key>\n  <true/>"));
        assert!(xml.contains("<key>KeepAlive</key>\n  <true/>"));
        assert!(xml.contains("<key>ThrottleInterval</key>\n  <integer>30</integer>"));
        assert!(xml.contains("<key>ProcessType</key>\n  <string>Background</string>"));
        assert!(xml.contains("<key>LowPriorityIO</key>\n  <true/>"));
        assert!(xml.contains("<key>Nice</key>\n  <integer>10</integer>"));
        assert!(xml.contains("/usr/local/bin/ferret&amp;test"));
        assert!(xml.contains("/var/tmp/ferret-logs/&lt;Ferret&gt;"));

        let parsed = parse_plist_config(&xml);
        assert_eq!(parsed.binary.as_deref(), Some("/usr/local/bin/ferret&test"));
        assert_eq!(parsed.interval_secs, Some(10));
        assert_eq!(
            parsed.log_dir.as_deref(),
            Some(Path::new("/var/tmp/ferret-logs/<Ferret>"))
        );
    }

    #[test]
    fn rejects_invalid_interval_in_plist_render() {
        assert!(render_launch_agent_plist(Path::new("/bin/ferret"), 0, Path::new("/tmp")).is_err());
        assert!(
            render_launch_agent_plist(Path::new("/bin/ferret"), 61, Path::new("/tmp")).is_err()
        );
    }

    #[test]
    fn parses_launchctl_print_states() {
        let running = parse_launchctl_print(
            "gui/501/com.ferret.monitor = {\n\tstate = running\n\tpid = 12345\n}\n",
        );
        assert_eq!(
            running,
            LaunchctlState {
                loaded: true,
                running: true,
                pid: Some(12345),
                state: Some("running".into()),
            }
        );

        let idle = parse_launchctl_print(
            "gui/501/com.ferret.monitor = {\n\tstate = waiting\n\tlast exit code = 0\n}\n",
        );
        assert_eq!(
            idle,
            LaunchctlState {
                loaded: true,
                running: false,
                pid: None,
                state: Some("waiting".into()),
            }
        );

        let nested = parse_launchctl_print(
            "gui/501/com.ferret.monitor = {\n\tstate = running\n\tpid = 73443\n\tendpoints = {\n\t\tstate = active\n\t}\n\t\tstate = active\n}\n",
        );
        assert_eq!(
            nested,
            LaunchctlState {
                loaded: true,
                running: true,
                pid: Some(73443),
                state: Some("running".into()),
            }
        );
    }

    #[test]
    fn safe_plist_write_and_remove_enforce_mode_and_refuse_symlinks() {
        let dir = temp_dir("safe");
        let plist = dir.join("com.ferret.monitor.plist");
        write_plist_safely(&plist, "<plist/>").unwrap();
        assert_eq!(
            fs::metadata(&plist).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert!(remove_plist_safely(&plist).unwrap());
        assert!(!remove_plist_safely(&plist).unwrap());

        let target = dir.join("outside.txt");
        fs::write(&target, "untouched").unwrap();
        symlink(&target, &plist).unwrap();
        assert!(write_plist_safely(&plist, "<plist/>").is_err());
        assert!(remove_plist_safely(&plist).is_err());
        assert_eq!(fs::read_to_string(&target).unwrap(), "untouched");
        let _ = fs::remove_dir_all(&dir);
    }
}
