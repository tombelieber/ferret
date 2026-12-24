use std::path::PathBuf;

use ferret::process::{DockerContext, DockerProject, ProcessSample, attribute};

fn process(
    pid: u32,
    parent_pid: Option<u32>,
    cpu_percent: f64,
    command: &str,
    cwd: Option<&str>,
) -> ProcessSample {
    ProcessSample {
        name: "fixture".into(),
        executable_path: None,
        pid,
        start_time_seconds: 1,
        parent_pid,
        owner_uid: Some(501),
        owner_is_current_user: true,
        cpu_percent,
        gpu_percent: None,
        memory_bytes: 0,
        disk_io: None,
        command: command.to_owned(),
        cwd: cwd.map(PathBuf::from),
        run_time_seconds: 60,
        state: ferret::process::ProcessState::Active,
    }
}

#[test]
fn attributes_browser_automation_to_its_repository() {
    let samples = vec![
        process(
            100,
            Some(1),
            2.0,
            "node ./node_modules/.bin/playwright test",
            Some("/opt/dev/sample-web"),
        ),
        process(
            101,
            Some(100),
            140.0,
            "headless_shell --headless --remote-debugging-pipe",
            None,
        ),
        process(102, Some(100), 80.0, "ffmpeg -y test.webm", None),
    ];

    let sources = attribute(&samples, &DockerContext::default());

    assert_eq!(sources[0].label, "sample-web · test automation");
    assert_eq!(sources[0].cpu_percent, 222.0);
    assert!(sources[0].evidence.iter().any(|item| item == "3 processes"));
}

#[test]
fn generic_activity_has_unknown_workload_attribution() {
    let sources = attribute(
        &[process(777, None, 50.0, "mystery-daemon", None)],
        &DockerContext::default(),
    );

    assert_eq!(sources[0].confidence, "UNKNOWN");
}

#[test]
fn directly_identifies_and_groups_a_user_application_bundle() {
    let samples = vec![
        process(
            800,
            Some(1),
            1.0,
            "/Applications/Spotify.app/Contents/MacOS/Spotify",
            None,
        ),
        process(
            801,
            Some(800),
            42.0,
            "/Applications/Spotify.app/Contents/Frameworks/Spotify Helper.app/Contents/MacOS/Spotify Helper --type=renderer",
            None,
        ),
    ];

    let sources = attribute(&samples, &DockerContext::default());

    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0].label, "Spotify");
    assert_eq!(sources[0].confidence, "OBSERVED");
    assert_eq!(sources[0].process_count, 2);
    assert_eq!(sources[0].cpu_percent, 43.0);
}

#[test]
fn system_application_path_does_not_gain_user_app_attribution() {
    let sources = attribute(
        &[process(
            802,
            Some(1),
            50.0,
            "/System/Applications/Mail.app/Contents/MacOS/Mail",
            None,
        )],
        &DockerContext::default(),
    );

    assert_eq!(sources[0].confidence, "UNKNOWN");
}

#[test]
fn names_running_compose_projects_without_claiming_their_cpu_share() {
    let samples = vec![
        process(
            200,
            Some(1),
            75.0,
            "/Applications/Docker.app/Contents/MacOS/com.docker.backend",
            None,
        ),
        process(
            201,
            Some(200),
            25.0,
            "com.apple.Virtualization.VirtualMachine",
            None,
        ),
    ];
    let docker = DockerContext {
        projects: vec![
            DockerProject {
                name: "demo-api".to_owned(),
                working_dir: Some(PathBuf::from("/opt/dev/demo-api")),
                running_containers: 8,
            },
            DockerProject {
                name: "sample-web".to_owned(),
                working_dir: Some(PathBuf::from("/opt/dev/sample-web")),
                running_containers: 12,
            },
        ],
        ..DockerContext::default()
    };

    let sources = attribute(&samples, &docker);

    assert_eq!(sources[0].label, "Docker VM · shared");
    assert_eq!(sources[0].cpu_percent, 100.0);
    assert_eq!(sources[0].process_count, 2);
    assert_eq!(sources[0].confidence, "LIKELY");
    assert!(
        sources[0]
            .evidence
            .iter()
            .any(|item| item == "Compose ownership only: demo-api · 8 containers")
    );
    assert!(
        sources[0]
            .evidence
            .iter()
            .any(|item| item == "Compose ownership only: sample-web · 12 containers")
    );
}

#[test]
fn attributes_a_developer_runtime_to_its_repository() {
    let samples = vec![
        process(
            300,
            Some(1),
            130.0,
            "bun run typecheck",
            Some("/opt/dev/demo-api"),
        ),
        process(301, Some(300), 40.0, "worker-thread", None),
    ];

    let sources = attribute(&samples, &DockerContext::default());

    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0].label, "demo-api · bun");
    assert_eq!(sources[0].cpu_percent, 170.0);
}

#[test]
fn excludes_ferret_from_its_own_heat_ranking() {
    let samples = vec![process(
        400,
        Some(1),
        90.0,
        "/usr/local/bin/ferret status --watch",
        Some("/opt/dev/ferret"),
    )];

    let sources = attribute(&samples, &DockerContext::default());

    assert!(sources.is_empty());
}

#[test]
fn names_a_node_dev_server_and_preserves_the_top_command_as_evidence() {
    let samples = vec![process(
        500,
        Some(1),
        85.0,
        "node ./node_modules/.bin/vite --host 127.0.0.1",
        Some("/opt/dev/demo-api"),
    )];

    let sources = attribute(&samples, &DockerContext::default());

    assert_eq!(sources[0].label, "demo-api · dev server");
    assert!(
        sources[0]
            .primary_command
            .contains("node_modules/.bin/vite")
    );
}

#[test]
fn admits_a_memory_heavy_process_even_when_current_cpu_is_idle() {
    let mut sample = process(
        550,
        Some(1),
        0.0,
        "node worker.js",
        Some("/opt/dev/demo-api"),
    );
    sample.memory_bytes = 512 * 1024 * 1024;

    let sources = attribute(&[sample], &DockerContext::default());

    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0].label, "demo-api · node");
    assert!(
        sources[0]
            .evidence
            .iter()
            .any(|item| item == "0.5 GB RSS in current sample")
    );
}

#[test]
fn correlates_windowserver_with_the_busiest_observed_renderer() {
    let samples = vec![
        process(
            600,
            Some(1),
            60.0,
            "/System/Library/PrivateFrameworks/SkyLight.framework/Resources/WindowServer",
            None,
        ),
        process(
            601,
            Some(1),
            80.0,
            "/Applications/ChatGPT.app/Contents/Frameworks/Codex Renderer --type=renderer",
            None,
        ),
    ];

    let sources = attribute(&samples, &DockerContext::default());
    let rendering = sources
        .iter()
        .find(|source| source.key == "ui-rendering")
        .expect("WindowServer should produce a UI rendering source");

    assert_eq!(rendering.confidence, "LIKELY");
    assert!(
        rendering
            .evidence
            .iter()
            .any(|item| item == "correlated renderer: Codex / ChatGPT (80.0% CPU)")
    );
}

#[test]
fn attributes_ai_agent_subprocesses_separately_and_ignores_macos_cursor_ui_service() {
    let samples = vec![
        process(
            900,
            Some(1),
            12.0,
            "/Applications/Antigravity.app/Contents/Resources/bin/language_server --override_ide_name antigravity",
            None,
        ),
        process(901, Some(900), 1.0, "/bin/zsh -c grep -rn foo .", None),
        process(902, Some(901), 95.0, "/usr/bin/grep -rn foo .", None),
        process(
            903,
            Some(1),
            40.0,
            "/opt/local/bin/claude --dangerously-skip-permissions",
            None,
        ),
        process(
            904,
            Some(1),
            10.0,
            "/System/Library/PrivateFrameworks/TextInputUIMacHelper.framework/Versions/A/XPCServices/CursorUIViewService.xpc/Contents/MacOS/CursorUIViewService",
            None,
        ),
    ];

    let sources = attribute(&samples, &DockerContext::default());
    let agent_task = sources
        .iter()
        .find(|s| s.label == "Antigravity · agent task")
        .expect("grep/zsh spawned by Antigravity should be attributed as an agent task");
    assert_eq!(agent_task.confidence, "OBSERVED");
    assert_eq!(agent_task.process_count, 2);

    let antigravity_ide = sources
        .iter()
        .find(|s| s.label == "Antigravity")
        .expect("Antigravity IDE stays separate from its agent subprocesses");
    assert_eq!(antigravity_ide.process_count, 1);

    let claude = sources
        .iter()
        .find(|s| s.label == "Claude Code")
        .expect("claude CLI should be directly attributed");
    assert_eq!(claude.confidence, "OBSERVED");

    let cursor_ui = sources
        .iter()
        .find(|s| s.label == "CursorUIViewService")
        .expect("Apple CursorUIViewService should remain UNKNOWN, not Cursor IDE");
    assert_eq!(cursor_ui.confidence, "UNKNOWN");
}

#[test]
fn native_cargo_build_under_node_harness_attributes_as_cargo_not_node() {
    let samples = vec![
        process(
            200,
            Some(1),
            1.5,
            "node tools/harness/bin/tom-harness.mts check",
            Some("/opt/dev/ferret"),
        ),
        process(
            201,
            Some(200),
            65.0,
            "cargo test --quiet",
            Some("/opt/dev/ferret"),
        ),
        process(
            202,
            Some(201),
            180.0,
            "rustc --crate-name ferret src/lib.rs",
            Some("/opt/dev/ferret"),
        ),
    ];

    let sources = attribute(&samples, &DockerContext::default());
    let cargo = sources
        .iter()
        .find(|s| s.label == "ferret · cargo")
        .expect("cargo/rustc under a node wrapper should attribute as ferret · cargo");
    assert!((cargo.cpu_percent - 245.0).abs() < 0.01);
    assert_eq!(cargo.confidence, "OBSERVED");
    assert!(
        !sources
            .iter()
            .any(|s| s.label == "ferret · node" && s.cpu_percent > 10.0),
        "cargo/rustc CPU should not fold into ferret · node: {sources:?}"
    );
}
