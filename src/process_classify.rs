use crate::process::ProcessSample;

pub(crate) fn macos_user_application(command: &str) -> Option<&str> {
    let app_end = command.find(".app/Contents/")?;
    let bundle_without_extension = &command[..app_end];
    let is_global_application = bundle_without_extension.starts_with("/Applications/");
    let is_user_application = bundle_without_extension.starts_with("/Users/")
        && bundle_without_extension.contains("/Applications/");
    if !is_global_application && !is_user_application {
        return None;
    }

    bundle_without_extension
        .rsplit('/')
        .next()
        .filter(|name| !name.is_empty())
}

pub(crate) fn is_system_executable(sample: &ProcessSample) -> bool {
    let exe = sample
        .executable_path
        .as_deref()
        .and_then(|path| path.to_str())
        .unwrap_or_else(|| {
            sample
                .command
                .split_whitespace()
                .next()
                .unwrap_or(&sample.command)
        });
    exe.starts_with("/System/")
        || exe.starts_with("/usr/libexec/")
        || exe.starts_with("/usr/sbin/")
        || exe.starts_with("/sbin/")
        || exe.starts_with("/Library/Apple/")
}

pub(crate) fn ai_agent_name(sample: &ProcessSample) -> Option<&'static str> {
    if is_system_executable(sample) {
        return None;
    }
    let exe_str = sample
        .executable_path
        .as_deref()
        .map(|p| p.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let cmd_lower = sample.command.to_ascii_lowercase();
    let exe_base = sample
        .executable_path
        .as_deref()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_else(|| executable_label(&sample.command).to_ascii_lowercase());

    if exe_str.contains("/antigravity.app/contents/")
        || cmd_lower.contains("/antigravity.app/contents/")
        || exe_base == "agy"
        || (exe_base == "language_server" && cmd_lower.contains("antigravity"))
    {
        return Some("Antigravity");
    }
    if exe_str.contains("/claude.app/contents/")
        || cmd_lower.contains("/claude.app/contents/")
        || exe_base == "claude"
        || cmd_lower.contains("claude-code")
    {
        return Some("Claude Code");
    }
    if exe_base == "codex"
        || exe_base == "codex-code-mode-host"
        || exe_str.contains("/codex-cli/")
        || cmd_lower.contains("/codex-cli/")
        || exe_str.contains("/codex framework.framework/")
        || cmd_lower.contains("/codex framework.framework/")
    {
        return Some("Codex");
    }
    if exe_str.contains("/cursor.app/contents/") || cmd_lower.contains("/cursor.app/contents/") {
        return Some("Cursor");
    }
    if exe_str.contains("/windsurf.app/contents/") || cmd_lower.contains("/windsurf.app/contents/")
    {
        return Some("Windsurf");
    }
    if exe_base == "opencode" {
        return Some("OpenCode");
    }
    if exe_base == "aider" {
        return Some("Aider");
    }
    None
}

pub(crate) fn is_test_automation(command: &str) -> bool {
    command.contains("playwright")
        || command.contains("headless_shell")
        || command.contains("chromium") && command.contains("--headless")
        || command.contains("ffmpeg") && command.contains("test")
}

pub(crate) fn is_docker(command: &str) -> bool {
    command.contains("com.docker")
        || command.contains("docker desktop")
        || command.contains("vpnkit")
        || command.contains("containerd")
        || command.contains("com.apple.virtualization.virtualmachine")
}

pub(crate) fn is_browser(command: &str) -> bool {
    command.contains("google chrome")
        || command.contains("chrome helper")
        || command.contains("brave browser")
        || command.contains("arc helper")
}

pub(crate) fn native_build_tool(command: &str) -> Option<&'static str> {
    let first = command.split_whitespace().next().unwrap_or(command);
    match first.rsplit('/').next().unwrap_or(first) {
        "cargo" | "rustc" => Some("cargo"),
        "xcodebuild" | "swiftc" => Some("xcodebuild"),
        _ => None,
    }
}

pub(crate) fn is_developer_tooling(command: &str) -> bool {
    command.contains("/tsc")
        || command.contains("typescript")
        || command.contains("rustc")
        || command.contains("cargo test")
        || command.contains("xcodebuild")
}

pub(crate) fn is_dev_server(command: &str) -> bool {
    command.contains("node_modules/.bin/vite")
        || command.contains("vite dev")
        || command.contains("next dev")
        || command.contains("wrangler dev")
}

pub(crate) fn developer_runtime(command: &str) -> Option<&'static str> {
    command
        .split_whitespace()
        .find_map(|token| match token.rsplit('/').next().unwrap_or(token) {
            "bun" => Some("bun"),
            "node" => Some("node"),
            "python" | "python3" => Some("python"),
            _ => None,
        })
}

pub(crate) fn is_ferret(command: &str) -> bool {
    executable_label(command) == "ferret"
}

pub(crate) fn executable_label(command: &str) -> String {
    let executable = command.split_whitespace().next().unwrap_or(command);
    let label = executable.rsplit('/').next().unwrap_or(executable);
    if label.is_empty() {
        "Unknown process".to_owned()
    } else {
        label.to_owned()
    }
}
