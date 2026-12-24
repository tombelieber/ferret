use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use crate::process::ProcessSample;

const MAX_PLIST_BYTES: u64 = 256 * 1024;
const CACHE_TTL: Duration = Duration::from_secs(60);

const GENERIC_RUNTIMES: &[&str] = &[
    "node", "bun", "deno", "python", "python3", "ruby", "sh", "zsh", "bash", "env",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchAgentEntry {
    pub label: String,
    pub program: Option<PathBuf>,
    pub program_arguments: Vec<String>,
}

/// Parses an XML macOS LaunchAgent `.plist` for `Label`, `Program`, and
/// `ProgramArguments`. Returns `None` if no executable specification exists.
pub fn parse_xml_plist(xml: &str) -> Option<LaunchAgentEntry> {
    let label = extract_key_string(xml, "Label").unwrap_or_default();
    let program = extract_key_string(xml, "Program")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let program_arguments = extract_key_string_array(xml, "ProgramArguments").unwrap_or_default();
    if program.is_none() && program_arguments.is_empty() {
        return None;
    }
    Some(LaunchAgentEntry {
        label,
        program,
        program_arguments,
    })
}

/// Loads registered LaunchAgent definitions from the given directories,
/// skipping symlinks and files larger than 256 KiB.
pub fn load_from_directories(dirs: &[PathBuf]) -> Vec<LaunchAgentEntry> {
    let mut entries = Vec::new();
    for dir in dirs {
        let Ok(read_dir) = fs::read_dir(dir) else {
            continue;
        };
        for item in read_dir.flatten() {
            let path = item.path();
            if path.extension().and_then(|e| e.to_str()) != Some("plist") {
                continue;
            }
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if !meta.file_type().is_file() || meta.len() > MAX_PLIST_BYTES {
                continue;
            }
            let Ok(bytes) = fs::read(&path) else {
                continue;
            };
            if let Some(entry) = parse_plist_bytes(&bytes) {
                entries.push(entry);
            }
        }
    }
    entries
}

pub fn default_directories() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(home) = std::env::var_os("HOME") {
        dirs.push(PathBuf::from(home).join("Library/LaunchAgents"));
    }
    dirs.push(PathBuf::from("/Library/LaunchAgents"));
    dirs
}

struct CachedAgents {
    entries: Vec<LaunchAgentEntry>,
    loaded_at: Instant,
    dir_mtimes: Vec<Option<SystemTime>>,
}

/// Returns cached LaunchAgent entries for the current host, refreshing at most
/// once every 60 seconds or whenever a LaunchAgents directory changes.
pub fn current_entries() -> Vec<LaunchAgentEntry> {
    static CACHE: OnceLock<Mutex<Option<CachedAgents>>> = OnceLock::new();
    let dirs = default_directories();
    let mtimes = dir_mtimes(&dirs);
    let lock = CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(mut guard) = lock.lock() {
        if let Some(cached) = guard.as_ref()
            && cached.loaded_at.elapsed() < CACHE_TTL
            && cached.dir_mtimes == mtimes
        {
            return cached.entries.clone();
        }
        let entries = load_from_directories(&dirs);
        *guard = Some(CachedAgents {
            entries: entries.clone(),
            loaded_at: Instant::now(),
            dir_mtimes: mtimes,
        });
        return entries;
    }
    load_from_directories(&dirs)
}

/// Returns the matching LaunchAgent label when a `PPID=1` process matches a
/// registered LaunchAgent definition.
///
/// Generic runtimes (`node`, `python`, `bun`, etc.) require matching the
/// registered script/entrypoint argument as well as the interpreter path so an
/// abandoned script sharing the same `node` binary is still flagged as an orphan.
pub fn matches_process<'a>(
    entries: &'a [LaunchAgentEntry],
    sample: &ProcessSample,
) -> Option<&'a str> {
    if sample.parent_pid != Some(1) {
        return None;
    }
    let sample_exe = sample
        .executable_path
        .as_deref()
        .or_else(|| sample.command.split_whitespace().next().map(Path::new))?;

    for entry in entries {
        let (program, script_arg) = if !entry.program_arguments.is_empty() {
            (
                Path::new(entry.program_arguments[0].as_str()),
                entry.program_arguments.get(1).map(String::as_str),
            )
        } else if let Some(program) = entry.program.as_deref() {
            (program, None)
        } else {
            continue;
        };

        if !paths_match(sample_exe, program) {
            continue;
        }

        if let Some(expected_arg) = script_arg {
            if command_contains_arg(&sample.command, expected_arg) {
                return Some(entry.label.as_str());
            }
            continue;
        }

        let base = program
            .file_name()
            .and_then(|v| v.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if !GENERIC_RUNTIMES.contains(&base.as_str()) {
            return Some(entry.label.as_str());
        }
    }
    None
}

fn dir_mtimes(dirs: &[PathBuf]) -> Vec<Option<SystemTime>> {
    dirs.iter()
        .map(|dir| fs::metadata(dir).ok().and_then(|m| m.modified().ok()))
        .collect()
}

fn paths_match(sample_exe: &Path, registered: &Path) -> bool {
    if sample_exe == registered {
        return true;
    }
    if let (Ok(a), Ok(b)) = (fs::canonicalize(sample_exe), fs::canonicalize(registered)) {
        return a == b;
    }
    false
}

fn command_contains_arg(command: &str, expected_arg: &str) -> bool {
    if expected_arg.is_empty() {
        return false;
    }
    if command.contains(expected_arg) {
        return true;
    }
    if expected_arg.starts_with('/')
        && let Ok(canonical) = fs::canonicalize(expected_arg)
        && let Some(text) = canonical.to_str()
    {
        return command.contains(text);
    }
    false
}

fn parse_plist_bytes(bytes: &[u8]) -> Option<LaunchAgentEntry> {
    if bytes.starts_with(b"bplist") {
        #[cfg(target_os = "macos")]
        return macos::parse_binary_plist(bytes);
        #[cfg(not(target_os = "macos"))]
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?;
    parse_xml_plist(text)
}

fn extract_key_string(xml: &str, key: &str) -> Option<String> {
    let needle = format!("<key>{key}</key>");
    let start = xml.find(&needle)? + needle.len();
    let rest = xml[start..].trim_start();
    let rest = rest.strip_prefix("<string>")?;
    let end = rest.find("</string>")?;
    Some(unescape_xml(&rest[..end]))
}

fn extract_key_string_array(xml: &str, key: &str) -> Option<Vec<String>> {
    let needle = format!("<key>{key}</key>");
    let start = xml.find(&needle)? + needle.len();
    let rest = xml[start..].trim_start();
    let rest = rest.strip_prefix("<array>")?;
    let end = rest.find("</array>")?;
    let mut body = &rest[..end];
    let mut items = Vec::new();
    while let Some(open) = body.find("<string>") {
        let after_open = &body[open + "<string>".len()..];
        let Some(close) = after_open.find("</string>") else {
            break;
        };
        items.push(unescape_xml(&after_open[..close]));
        body = &after_open[close + "</string>".len()..];
    }
    Some(items)
}

fn unescape_xml(value: &str) -> String {
    value
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

#[cfg(target_os = "macos")]
mod macos {
    use super::LaunchAgentEntry;
    use std::ffi::{CStr, c_char, c_void};
    use std::path::PathBuf;
    use std::ptr;

    type CfTypeId = usize;
    type CfIndex = isize;
    type CfStringEncoding = u32;
    const K_CF_STRING_ENCODING_UTF8: CfStringEncoding = 0x0800_0100;

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(cf: *const c_void);
        fn CFGetTypeID(cf: *const c_void) -> CfTypeId;
        fn CFDictionaryGetTypeID() -> CfTypeId;
        fn CFArrayGetTypeID() -> CfTypeId;
        fn CFStringGetTypeID() -> CfTypeId;
        fn CFDataCreate(alloc: *const c_void, bytes: *const u8, length: CfIndex) -> *const c_void;
        fn CFPropertyListCreateWithData(
            allocator: *const c_void,
            data: *const c_void,
            options: usize,
            format: *mut isize,
            error: *mut *const c_void,
        ) -> *const c_void;
        fn CFDictionaryGetValue(the_dict: *const c_void, key: *const c_void) -> *const c_void;
        fn CFArrayGetCount(the_array: *const c_void) -> CfIndex;
        fn CFArrayGetValueAtIndex(the_array: *const c_void, idx: CfIndex) -> *const c_void;
        fn CFStringCreateWithCString(
            alloc: *const c_void,
            c_str: *const c_char,
            encoding: CfStringEncoding,
        ) -> *const c_void;
        fn CFStringGetCString(
            the_string: *const c_void,
            buffer: *mut c_char,
            buffer_size: CfIndex,
            encoding: CfStringEncoding,
        ) -> u8;
    }

    struct CfRef(*const c_void);

    impl CfRef {
        fn from_c_str(value: &CStr) -> Option<Self> {
            // SAFETY: `value` is a valid NUL-terminated C string.
            let ptr = unsafe {
                CFStringCreateWithCString(ptr::null(), value.as_ptr(), K_CF_STRING_ENCODING_UTF8)
            };
            (!ptr.is_null()).then_some(Self(ptr))
        }
    }

    impl Drop for CfRef {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` is an owned CoreFoundation reference created by a Create rule API.
                unsafe {
                    CFRelease(self.0);
                }
            }
        }
    }

    fn cf_string(ptr: *const c_void) -> Option<String> {
        if ptr.is_null() {
            return None;
        }
        // SAFETY: `ptr` is non-null and borrowed from a live CoreFoundation container.
        if unsafe { CFGetTypeID(ptr) != CFStringGetTypeID() } {
            return None;
        }
        let mut buf = [0 as c_char; 1024];
        // SAFETY: `ptr` is verified to be a CFString and `buf` is valid for 1024 bytes.
        let ok = unsafe {
            CFStringGetCString(
                ptr,
                buf.as_mut_ptr(),
                buf.len() as CfIndex,
                K_CF_STRING_ENCODING_UTF8,
            )
        };
        if ok == 0 {
            return None;
        }
        // SAFETY: `CFStringGetCString` writes a NUL-terminated UTF-8 string on success.
        Some(
            unsafe { CStr::from_ptr(buf.as_ptr()) }
                .to_string_lossy()
                .into_owned(),
        )
    }

    pub(super) fn parse_binary_plist(bytes: &[u8]) -> Option<LaunchAgentEntry> {
        // SAFETY: `bytes` is valid for `bytes.len()` bytes; `CFDataCreate` copies the buffer.
        let data_ptr = unsafe { CFDataCreate(ptr::null(), bytes.as_ptr(), bytes.len() as CfIndex) };
        if data_ptr.is_null() {
            return None;
        }
        let _data = CfRef(data_ptr);
        let mut error_ptr: *const c_void = ptr::null();
        // SAFETY: `data_ptr` is a valid CFData; returned plist and optional error are owned.
        let plist_ptr = unsafe {
            CFPropertyListCreateWithData(ptr::null(), data_ptr, 0, ptr::null_mut(), &mut error_ptr)
        };
        if !error_ptr.is_null() {
            let _err = CfRef(error_ptr);
        }
        if plist_ptr.is_null() {
            return None;
        }
        let _plist = CfRef(plist_ptr);
        // SAFETY: `plist_ptr` is non-null and owned.
        if unsafe { CFGetTypeID(plist_ptr) != CFDictionaryGetTypeID() } {
            return None;
        }

        let k_label = CfRef::from_c_str(c"Label")?;
        let k_program = CfRef::from_c_str(c"Program")?;
        let k_args = CfRef::from_c_str(c"ProgramArguments")?;

        // SAFETY: `plist_ptr` is verified CFDictionary and keys are valid CFStrings.
        let label =
            cf_string(unsafe { CFDictionaryGetValue(plist_ptr, k_label.0) }).unwrap_or_default();
        // SAFETY: `plist_ptr` is verified CFDictionary.
        let program = cf_string(unsafe { CFDictionaryGetValue(plist_ptr, k_program.0) })
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let mut program_arguments = Vec::new();
        // SAFETY: `plist_ptr` is verified CFDictionary.
        let args_ptr = unsafe { CFDictionaryGetValue(plist_ptr, k_args.0) };
        // SAFETY: checking type ID of non-null borrowed CFTypeRef.
        if !args_ptr.is_null() && unsafe { CFGetTypeID(args_ptr) == CFArrayGetTypeID() } {
            // SAFETY: `args_ptr` is verified CFArray.
            let count = unsafe { CFArrayGetCount(args_ptr) };
            for i in 0..count {
                // SAFETY: `i` is within `0..count`.
                if let Some(s) = cf_string(unsafe { CFArrayGetValueAtIndex(args_ptr, i) }) {
                    program_arguments.push(s);
                }
            }
        }
        if program.is_none() && program_arguments.is_empty() {
            return None;
        }
        Some(LaunchAgentEntry {
            label,
            program,
            program_arguments,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::ProcessState;

    fn sample(pid: u32, parent_pid: Option<u32>, exe: &str, command: &str) -> ProcessSample {
        ProcessSample {
            name: Path::new(exe)
                .file_name()
                .and_then(|v| v.to_str())
                .unwrap_or("node")
                .to_owned(),
            executable_path: Some(PathBuf::from(exe)),
            pid,
            start_time_seconds: 1000,
            parent_pid,
            owner_uid: Some(501),
            owner_is_current_user: true,
            cpu_percent: 0.1,
            gpu_percent: None,
            memory_bytes: 200 * 1024 * 1024,
            disk_io: None,
            command: command.to_owned(),
            cwd: None,
            run_time_seconds: 600,
            state: ProcessState::Sleeping,
        }
    }

    #[test]
    fn parses_xml_launch_agent_and_matches_only_registered_script() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>Label</key><string>local.agent-rsi.observer</string>
<key>ProgramArguments</key><array>
<string>/opt/node/v26/bin/node</string>
<string>/opt/agent-rsi/current/cli.mts</string>
<string>serve</string>
</array>
</dict></plist>"#;
        let entry = parse_xml_plist(xml).expect("valid xml plist");
        assert_eq!(entry.label, "local.agent-rsi.observer");
        assert_eq!(entry.program_arguments.len(), 3);

        let registered = sample(
            30293,
            Some(1),
            "/opt/node/v26/bin/node",
            "/opt/node/v26/bin/node /opt/agent-rsi/current/cli.mts serve",
        );
        assert_eq!(
            matches_process(std::slice::from_ref(&entry), &registered),
            Some("local.agent-rsi.observer")
        );

        // An unrelated orphan sharing the same `node` binary MUST NOT be exempted.
        let real_orphan = sample(
            30999,
            Some(1),
            "/opt/node/v26/bin/node",
            "/opt/node/v26/bin/node /tmp/abandoned-worker.js",
        );
        assert_eq!(
            matches_process(std::slice::from_ref(&entry), &real_orphan),
            None
        );

        // Non-PPID-1 processes are not LaunchAgent matches.
        let child = sample(
            31000,
            Some(500),
            "/opt/node/v26/bin/node",
            "/opt/node/v26/bin/node /opt/agent-rsi/current/cli.mts serve",
        );
        assert_eq!(matches_process(&[entry], &child), None);
    }
}
