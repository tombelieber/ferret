use std::collections::HashMap;
use std::path::PathBuf;

use ferret::app::DashboardApp;
use ferret::clipboard::ClipboardBackend;
use ferret::control::{ProcessIdentity, SignalBackend, StopTarget};
use ferret::process::{DiskIoSample, DockerContext, ProcessSample};
use ferret::render::SystemSummary;
use ferret::thermal::ThermalState;
use ferret::tui::{TuiKey, render_dashboard};

#[test]
fn docker_guest_readings_survive_live_details_export_and_protected_controls() {
    let mut app = DashboardApp::new(3, 10, 2);
    let mut backend = FakeBackend::default();
    let mut clipboard = FakeClipboard::default();
    let mut docker = ferret::docker::parse_container_rows(&format!(
        "{}\tdemo-api\t/private/secret-folder\tdb\n{}\t\t\tstandalone-worker\n",
        "a".repeat(64),
        "b".repeat(64)
    ));
    ferret::docker::apply_container_stats(
        &mut docker,
        &format!("{}\t0%\n{}\t125%\n", "a".repeat(64), "b".repeat(64)),
    );
    docker.sampled_at = Some(std::time::SystemTime::now());
    app.update(
        vec![sample(
            200,
            Some(1),
            80.0,
            1024,
            "com.apple.Virtualization.VirtualMachine",
        )],
        &docker,
        thermal(),
        10,
    );
    let output = ferret::tui::render_dashboard(
        app.tui(),
        &SystemSummary::current(),
        app.thermal(),
        130,
        45,
        false,
    );
    assert!(
        output.contains("CPU 125.0% · standalone-worker"),
        "{output}"
    );
    assert!(output.contains("sample 0s ago"), "{output}");
    for width in [80, 130] {
        let compact = render_dashboard(
            app.tui(),
            &SystemSummary::current(),
            app.thermal(),
            width,
            24,
            false,
        );
        assert!(compact.contains("125.0%"), "{compact}");
        assert!(compact.contains("Guest CPU"), "{compact}");
        assert!(compact.contains("0s ago"), "{compact}");
        assert!(compact.contains("standalone-worker"), "{compact}");
        assert!(compact.lines().all(|line| line.chars().count() <= width));
    }
    app.handle_key(TuiKey::Space, &mut backend);
    app.handle_key(TuiKey::Delete, &mut backend);
    app.handle_key(TuiKey::Enter, &mut backend);
    assert!(backend.signaled.is_empty());
    app.handle_key_with_clipboard(TuiKey::Export, &mut backend, &mut clipboard);
    assert!(clipboard.copied[0].contains("CPU 125.0% · standalone-worker"));
    assert!(clipboard.copied[0].contains("guest activity"));
    assert!(!clipboard.copied[0].contains("/private/secret-folder"));
}

#[derive(Default)]
struct FakeBackend {
    live: HashMap<u32, StopTarget>,
    signaled: Vec<u32>,
    survive_first_sigterm: bool,
}

#[derive(Default)]
struct FakeClipboard {
    copied: Vec<String>,
}

impl ClipboardBackend for FakeClipboard {
    fn copy_text(&mut self, text: &str) -> Result<(), String> {
        self.copied.push(text.to_owned());
        Ok(())
    }
}

impl SignalBackend for FakeBackend {
    fn current_process(&mut self, pid: u32) -> Result<Option<StopTarget>, String> {
        Ok(self.live.get(&pid).cloned())
    }

    fn send_sigterm(&mut self, pid: u32) -> Result<(), String> {
        self.signaled.push(pid);
        if !self.survive_first_sigterm
            || self.signaled.iter().filter(|sent| **sent == pid).count() > 1
        {
            self.live.remove(&pid);
        }
        Ok(())
    }
}

fn sample(
    pid: u32,
    parent_pid: Option<u32>,
    cpu: f64,
    memory: u64,
    command: &str,
) -> ProcessSample {
    ProcessSample {
        name: "fixture".into(),
        executable_path: None,
        pid,
        start_time_seconds: u64::from(pid) * 100,
        parent_pid,
        owner_uid: Some(501),
        owner_is_current_user: true,
        cpu_percent: cpu,
        gpu_percent: None,
        memory_bytes: memory,
        disk_io: None,
        command: command.to_owned(),
        cwd: Some(PathBuf::from("/tmp/ferret-fixture")),
        run_time_seconds: 600,
        state: ferret::process::ProcessState::Active,
    }
}

fn live_target(sample: &ProcessSample) -> StopTarget {
    StopTarget {
        identity: ProcessIdentity {
            pid: sample.pid,
            start_time: sample.start_time_seconds,
        },
        command: sample.command.clone(),
        cwd: sample.cwd.as_ref().map(|cwd| cwd.display().to_string()),
        owner_uid: sample.owner_uid,
    }
}

fn thermal() -> ThermalState {
    ThermalState {
        label: "Fair".to_owned(),
        detail: "test".to_owned(),
        source: "test",
    }
}

fn frame(app: &DashboardApp) -> String {
    render_dashboard(
        app.tui(),
        &SystemSummary {
            load_one: 1.0,
            load_five: 2.0,
            load_fifteen: 3.0,
            logical_cores: 8,
            memory_total_bytes: 0,
            gpu: None,
        },
        app.thermal(),
        120,
        200,
        false,
    )
}

#[test]
fn wires_tree_selection_confirmation_sigterm_and_before_after_proof() {
    let parent = sample(100, None, 70.0, 500_000_000, "bun test");
    let child = sample(101, Some(100), 30.0, 300_000_000, "node worker.js");
    let mut app = DashboardApp::new(5, 301, 3);
    app.update(
        vec![parent.clone(), child.clone()],
        &DockerContext::default(),
        thermal(),
        5,
    );
    assert!(frame(&app).contains("❊ Heat Sources"));
    assert!(frame(&app).contains("ferret-fixture · bun"));
    assert!(frame(&app).contains("0.8 GB"));

    let mut backend = FakeBackend {
        live: HashMap::from([(100, live_target(&parent)), (101, live_target(&child))]),
        ..FakeBackend::default()
    };
    assert!(!app.handle_key(TuiKey::Space, &mut backend));
    assert!(!app.handle_key(TuiKey::Backspace, &mut backend));
    assert!(frame(&app).contains("Confirm graceful stop"));
    assert!(frame(&app).contains("PID 100"));
    app.handle_key(TuiKey::Down, &mut backend);
    let confirmation = frame(&app);
    assert!(confirmation.contains("PID 101"), "{confirmation}");
    assert!(!app.handle_key(TuiKey::Enter, &mut backend));
    assert_eq!(backend.signaled, vec![101, 100]);
    assert!(frame(&app).contains("SIGTERM sent to 2 processes"));

    app.update(Vec::new(), &DockerContext::default(), thermal(), 5);
    assert!(frame(&app).contains("Stopped 2 processes"));
    let outcome = frame(&app);
    assert!(outcome.contains("CPU 100.0% → 0.0%"), "{outcome}");
    assert!(outcome.contains("Memory 0.8 GB → 0 GB"), "{outcome}");
}

#[test]
fn retries_an_approved_survivor_once_and_reports_the_bounded_retry() {
    let spotify = sample(
        100,
        None,
        30.0,
        1_400_000_000,
        "/Applications/Spotify.app/Contents/MacOS/Spotify",
    );
    let mut app = DashboardApp::new(5, 301, 3);
    app.update(
        vec![spotify.clone()],
        &DockerContext::default(),
        thermal(),
        5,
    );
    let mut backend = FakeBackend {
        live: HashMap::from([(100, live_target(&spotify))]),
        survive_first_sigterm: true,
        ..FakeBackend::default()
    };

    app.handle_key(TuiKey::Space, &mut backend);
    app.handle_key(TuiKey::Delete, &mut backend);
    app.handle_key(TuiKey::Enter, &mut backend);

    assert_eq!(backend.signaled, vec![100, 100]);
    assert!(frame(&app).contains("bounded retry sent"));

    app.update(Vec::new(), &DockerContext::default(), thermal(), 5);
    assert!(frame(&app).contains("Stopped 1 process"));
}

#[test]
fn ranks_the_highest_recent_cpu_workload_first_even_when_another_has_heavy_io() {
    let spotify = sample(
        100,
        None,
        80.0,
        1_000_000_000,
        "/Applications/Spotify.app/Contents/MacOS/Spotify",
    );
    let mut notion = sample(
        200,
        None,
        5.0,
        1_000_000_000,
        "/Applications/Notion.app/Contents/MacOS/Notion",
    );
    notion.disk_io = Some(DiskIoSample {
        read_bytes_delta: 40_000_000,
        written_bytes_delta: 0,
        read_bytes_per_second: 20_000_000.0,
        written_bytes_per_second: 0.0,
    });
    let mut app = DashboardApp::new(5, 301, 3);

    app.update(
        vec![spotify, notion],
        &DockerContext::default(),
        thermal(),
        5,
    );

    let output = frame(&app);
    assert!(
        output
            .lines()
            .any(|line| line.contains("#1") && line.contains("Spotify")),
        "{output}"
    );
    let mut backend = FakeBackend::default();
    app.handle_key(TuiKey::Down, &mut backend);
    let notion_details = frame(&app);
    assert!(
        notion_details.contains("Heavy disk activity"),
        "{notion_details}"
    );
}

#[test]
fn never_signals_a_child_that_appeared_after_confirmation() {
    let parent = sample(100, None, 70.0, 500_000_000, "node parent.js");
    let mut app = DashboardApp::new(5, 301, 3);
    app.update(
        vec![parent.clone()],
        &DockerContext::default(),
        thermal(),
        5,
    );

    let mut backend = FakeBackend {
        live: HashMap::from([
            (100, live_target(&parent)),
            (
                101,
                live_target(&sample(101, Some(100), 30.0, 300_000_000, "node child.js")),
            ),
        ]),
        ..FakeBackend::default()
    };
    app.handle_key(TuiKey::Space, &mut backend);
    app.handle_key(TuiKey::Delete, &mut backend);
    assert!(frame(&app).contains("PID 100"));
    assert!(!frame(&app).contains("PID 101"));

    let child = sample(101, Some(100), 30.0, 300_000_000, "node child.js");
    app.update(
        vec![parent.clone(), child],
        &DockerContext::default(),
        thermal(),
        5,
    );
    app.handle_key(TuiKey::Enter, &mut backend);

    assert_eq!(backend.signaled, vec![100]);
}

#[test]
fn changed_command_after_confirmation_fails_closed() {
    let parent = sample(100, None, 70.0, 500_000_000, "node parent.js");
    let mut app = DashboardApp::new(5, 301, 3);
    app.update(
        vec![parent.clone()],
        &DockerContext::default(),
        thermal(),
        5,
    );
    let mut backend = FakeBackend {
        live: HashMap::from([(100, live_target(&parent))]),
        ..FakeBackend::default()
    };
    app.handle_key(TuiKey::Space, &mut backend);
    app.handle_key(TuiKey::Delete, &mut backend);

    let mut changed = parent;
    changed.command = "node replacement.js".to_owned();
    app.update(vec![changed], &DockerContext::default(), thermal(), 5);
    app.handle_key(TuiKey::Enter, &mut backend);

    let output = frame(&app);
    assert!(output.contains("Stop blocked"), "{output}");
    assert!(
        output.contains("missing or changed since confirmation"),
        "{output}"
    );
    assert!(backend.signaled.is_empty());
}

#[test]
fn mixed_signal_result_is_a_failure_and_reports_every_target() {
    let parent = sample(100, None, 70.0, 500_000_000, "bun test");
    let child = sample(101, Some(100), 30.0, 300_000_000, "node worker.js");
    let mut app = DashboardApp::new(5, 301, 3);
    app.update(
        vec![parent.clone(), child],
        &DockerContext::default(),
        thermal(),
        5,
    );
    let mut backend = FakeBackend {
        live: HashMap::from([(100, live_target(&parent))]),
        ..FakeBackend::default()
    };
    app.handle_key(TuiKey::Space, &mut backend);
    app.handle_key(TuiKey::Delete, &mut backend);
    app.handle_key(TuiKey::Enter, &mut backend);

    let output = frame(&app);
    assert!(
        output.contains("⚠ SIGTERM sent to 1 process · 1 failed"),
        "{output}"
    );
    assert!(
        output.contains("PID 101 · start 10100 · already exited; no signal sent"),
        "{output}"
    );
    assert!(
        output.contains("PID 100 · start 10000 · SIGTERM sent"),
        "{output}"
    );
    assert_eq!(backend.signaled, vec![100]);
}

#[test]
fn protected_windowserver_cannot_enter_a_stop_confirmation() {
    let mut app = DashboardApp::new(5, 301, 3);
    app.update(
        vec![sample(88, Some(1), 42.0, 800_000_000, "WindowServer")],
        &DockerContext::default(),
        thermal(),
        5,
    );
    let mut backend = FakeBackend::default();
    app.handle_key(TuiKey::Space, &mut backend);
    app.handle_key(TuiKey::Delete, &mut backend);

    let output = frame(&app);
    assert!(output.contains("➤ ×"), "{output}");
    assert!(
        output.contains("Protected · Can't stop from Ferret"),
        "{output}"
    );
    assert!(
        output.contains("Shared macOS display renderer; stopping it ends the login session"),
        "{output}"
    );
    assert!(!frame(&app).contains("Confirm graceful stop"));
    assert!(backend.signaled.is_empty());
}

#[test]
fn foreign_or_unknown_owner_is_visible_but_never_actionable() {
    let mut foreign = sample(89, Some(1), 42.0, 800_000_000, "/usr/bin/python3 worker.py");
    foreign.owner_uid = Some(0);
    foreign.owner_is_current_user = false;
    let mut app = DashboardApp::new(5, 301, 3);
    app.update(vec![foreign], &DockerContext::default(), thermal(), 5);
    let mut backend = FakeBackend::default();
    app.handle_key(TuiKey::Space, &mut backend);
    app.handle_key(TuiKey::Delete, &mut backend);
    app.handle_key(TuiKey::Right, &mut backend);
    app.handle_key(TuiKey::Right, &mut backend);

    let output = frame(&app);
    assert!(output.contains("➤ ×"), "{output}");
    assert!(
        output.contains("Protected · Can't stop from Ferret"),
        "{output}"
    );
    assert!(
        output.contains("Owned by another user, or its owner is unavailable"),
        "{output}"
    );
    assert!(output.contains("Owner     0"), "{output}");
    assert!(output.contains("Disk      unavailable"), "{output}");
    assert!(!output.contains("Confirm graceful stop"));
    assert!(backend.signaled.is_empty());
}

#[test]
fn current_user_application_bundle_can_be_selected_for_confirmed_stop() {
    let spotify = sample(
        90,
        Some(1),
        42.0,
        800_000_000,
        "/Applications/Spotify.app/Contents/MacOS/Spotify",
    );
    let mut app = DashboardApp::new(5, 301, 3);
    app.update(vec![spotify], &DockerContext::default(), thermal(), 5);
    let mut backend = FakeBackend::default();

    let initial = frame(&app);
    assert!(initial.contains("➤ ○"), "{initial}");
    assert!(initial.contains("Directly identified"), "{initial}");
    app.handle_key(TuiKey::Space, &mut backend);
    assert!(frame(&app).contains("➤ ●"), "{}", frame(&app));
    app.handle_key(TuiKey::Delete, &mut backend);
    let confirmation = frame(&app);
    assert!(
        confirmation.contains("Confirm graceful stop"),
        "{confirmation}"
    );
    assert!(confirmation.contains("PID 90"), "{confirmation}");
    assert!(backend.signaled.is_empty());
}

#[test]
fn surfaces_memory_growth_and_heavy_io_without_high_cpu() {
    let mut app = DashboardApp::new(5, 301, 3);
    for memory in [300_000_000, 340_000_000, 380_000_000] {
        let mut process = sample(200, None, 0.0, memory, "node quiet-worker.js");
        process.disk_io = Some(DiskIoSample {
            read_bytes_delta: 20_000_000,
            written_bytes_delta: 0,
            read_bytes_per_second: 20_000_000.0,
            written_bytes_per_second: 0.0,
        });
        app.update(vec![process], &DockerContext::default(), thermal(), 5);
    }
    let root_output = frame(&app);
    assert!(root_output.contains("0.0%"));
    assert!(root_output.contains("Memory growing"));
    assert!(root_output.contains("Heavy disk activity"), "{root_output}");
    assert!(root_output.contains("CPU trend"), "{root_output}");
    assert!(root_output.contains("Mem trend"), "{root_output}");
    assert!(root_output.contains("Disk"), "{root_output}");
    assert!(
        root_output.contains("readings since Ferret opened"),
        "{root_output}"
    );

    app.handle_key(TuiKey::Right, &mut FakeBackend::default());
    app.handle_key(TuiKey::Right, &mut FakeBackend::default());

    let output = frame(&app);
    assert!(output.contains("CPU trend"), "{output}");
    assert!(output.contains("Mem trend"), "{output}");
    assert!(output.contains("Disk"), "{output}");
    assert!(output.contains("readings since Ferret opened"), "{output}");
    assert!(!output.contains("OBSERVED"), "{output}");
    assert!(!output.contains("samples"), "{output}");
    assert!(!output.contains("CONFIRMED LEAK"));
}

#[test]
fn deduplicates_identical_source_evidence_from_multiple_processes() {
    let mut first = sample(300, None, 1.0, 100_000_000, "node worker.js");
    let mut second = sample(301, None, 1.0, 100_000_000, "node worker.js");
    for process in [&mut first, &mut second] {
        process.disk_io = Some(DiskIoSample {
            read_bytes_delta: 20_000_000,
            written_bytes_delta: 0,
            read_bytes_per_second: 20_000_000.0,
            written_bytes_per_second: 0.0,
        });
    }

    let mut app = DashboardApp::new(5, 301, 3);
    app.update(vec![first, second], &DockerContext::default(), thermal(), 5);

    let output = frame(&app);
    assert_eq!(
        output.matches("Heavy disk activity · 20.0M/s").count(),
        1,
        "{output}"
    );
}

#[test]
fn e_copies_a_privacy_safe_ai_report_and_shows_success_in_the_tui() {
    let chrome = sample(
        707,
        Some(1),
        70.2,
        1_300_000_000,
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    );
    let renderer = sample(
        708,
        Some(707),
        46.7,
        800_000_000,
        "/Applications/Google Chrome.app/Contents/Frameworks/Google Chrome Helper (Renderer).app/Contents/MacOS/Google Chrome Helper (Renderer) --type=renderer --secret-token=do-not-copy",
    );
    let mut app = DashboardApp::new(5, 301, 3);
    app.update(
        vec![chrome, renderer],
        &DockerContext::default(),
        thermal(),
        5,
    );
    let mut signals = FakeBackend::default();
    let mut clipboard = FakeClipboard::default();

    assert!(!app.handle_key_with_clipboard(TuiKey::Export, &mut signals, &mut clipboard,));

    assert_eq!(clipboard.copied.len(), 1);
    let copied = &clipboard.copied[0];
    assert!(copied.contains("#1(2) Browser rendering"), "{copied}");
    assert!(copied.contains("PID 708 · Chrome Renderer"), "{copied}");
    assert!(!copied.contains("secret-token"), "{copied}");
    assert!(!copied.contains("/Applications/"), "{copied}");
    assert!(frame(&app).contains("Copied for AI · Browser rendering · 2 processes"));
    assert!(signals.signaled.is_empty());
}

#[test]
fn root_history_survives_a_new_child_joining_the_group() {
    let mut app = DashboardApp::new(5, 301, 3);
    for cpu in [20.0, 30.0] {
        app.update(
            vec![sample(
                707,
                Some(1),
                cpu,
                1_300_000_000,
                "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
            )],
            &DockerContext::default(),
            thermal(),
            5,
        );
    }
    app.update(
        vec![
            sample(
                707,
                Some(1),
                40.0,
                1_300_000_000,
                "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
            ),
            sample(
                708,
                Some(707),
                50.0,
                800_000_000,
                "/Applications/Google Chrome.app/Contents/Frameworks/Google Chrome Helper (Renderer).app/Contents/MacOS/Google Chrome Helper (Renderer) --type=renderer",
            ),
        ],
        &DockerContext::default(),
        thermal(),
        5,
    );

    let output = frame(&app);
    assert!(output.contains("❊ Details · Browser rendering"), "{output}");
    assert!(output.contains("CPU trend"), "{output}");
    assert!(
        output.contains("3 readings since Ferret opened"),
        "{output}"
    );
}

#[test]
fn ranks_gpu_heavy_workload_above_lower_combined_cpu_only_source_and_exports_gpu() {
    let mut app = DashboardApp::new(5, 301, 3);
    app.set_gpu(Some(ferret::gpu::GpuSummary {
        device_utilization_percent: Some(64.0),
        renderer_utilization_percent: Some(58.0),
        tiler_utilization_percent: Some(11.0),
        in_use_memory_bytes: Some(2_700_000_000),
        allocated_memory_bytes: Some(8_000_000_000),
        source: "IOKit IOAccelerator",
    }));
    let mut chrome_gpu = sample(
        401,
        Some(1),
        40.0,
        600_000_000,
        "/Applications/Google Chrome.app/Contents/Frameworks/Google Chrome Helper (GPU) --type=gpu-process",
    );
    chrome_gpu.gpu_percent = Some(62.0);
    let cpu_app = sample(
        402,
        Some(1),
        75.0,
        400_000_000,
        "/Applications/Spotify.app/Contents/MacOS/Spotify",
    );
    app.update(
        vec![chrome_gpu, cpu_app],
        &DockerContext::default(),
        thermal(),
        5,
    );

    let output = render_dashboard(
        app.tui(),
        &SystemSummary {
            load_one: 2.0,
            load_five: 2.0,
            load_fifteen: 2.0,
            logical_cores: 18,
            memory_total_bytes: 128 * 1024 * 1024 * 1024,
            gpu: app.gpu(),
        },
        app.thermal(),
        120,
        40,
        false,
    );
    assert!(output.contains("GPU    64% busy"), "{output}");
    assert!(
        output.contains("#1(1)") && output.contains("Browser rendering · GPU 62%"),
        "{output}"
    );
    assert!(
        output.contains("62.0% active time · IOKit IOAccelerator"),
        "{output}"
    );

    let mut backend = FakeBackend::default();
    let mut clipboard = FakeClipboard::default();
    app.handle_key_with_clipboard(TuiKey::Export, &mut backend, &mut clipboard);
    assert!(
        clipboard.copied[0].contains("GPU: 64% busy"),
        "{}",
        clipboard.copied[0]
    );
    assert!(
        clipboard.copied[0].contains("GPU 62.0%"),
        "{}",
        clipboard.copied[0]
    );
    assert!(
        clipboard.copied[0].contains("HOT GPU"),
        "{}",
        clipboard.copied[0]
    );
}

#[test]
fn surfaces_stuck_and_orphan_signals_without_making_unknown_targets_actionable() {
    let mut app = DashboardApp::new(5, 301, 3);
    let mut stuck_grep = sample(
        501,
        Some(1),
        95.0,
        5_000_000,
        "grep -rn secret_arg /private/path",
    );
    stuck_grep.name = "grep".into();
    stuck_grep.executable_path = Some(PathBuf::from("/usr/bin/grep"));
    stuck_grep.run_time_seconds = 180;
    app.update(vec![stuck_grep], &DockerContext::default(), thermal(), 5);

    let output = frame(&app);
    assert!(output.contains("STUCK"), "{output}");
    assert!(output.contains("ORPHAN"), "{output}");

    let mut backend = FakeBackend::default();
    app.handle_key(TuiKey::Space, &mut backend);
    app.handle_key(TuiKey::Delete, &mut backend);
    app.handle_key(TuiKey::Enter, &mut backend);
    assert!(backend.signaled.is_empty());
}

#[test]
fn compact_80x24_gpu_details_keep_workload_row_and_sort_gpu_children_first() {
    let mut app = DashboardApp::new(5, 301, 3);
    app.set_gpu(Some(ferret::gpu::GpuSummary {
        device_utilization_percent: Some(58.0),
        renderer_utilization_percent: Some(54.0),
        tiler_utilization_percent: Some(10.0),
        in_use_memory_bytes: Some(2_800_000_000),
        allocated_memory_bytes: Some(8_000_000_000),
        source: "IOKit IOAccelerator",
    }));
    let browser = sample(
        700,
        Some(1),
        2.0,
        1_200_000_000,
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    );
    let mut gpu_child = sample(
        701,
        Some(700),
        45.0,
        900_000_000,
        "/Applications/Google Chrome.app/Contents/Frameworks/Google Chrome Helper (GPU) --type=gpu-process",
    );
    gpu_child.gpu_percent = Some(52.0);
    let renderer_child = sample(
        702,
        Some(700),
        60.0,
        1_500_000_000,
        "/Applications/Google Chrome.app/Contents/Frameworks/Google Chrome Helper (Renderer) --type=renderer",
    );
    app.update(
        vec![browser, gpu_child, renderer_child],
        &DockerContext::default(),
        thermal(),
        5,
    );

    let compact = render_dashboard(
        app.tui(),
        &SystemSummary {
            load_one: 2.0,
            load_five: 2.0,
            load_fifteen: 2.0,
            logical_cores: 18,
            memory_total_bytes: 128 * 1024 * 1024 * 1024,
            gpu: app.gpu(),
        },
        app.thermal(),
        80,
        24,
        false,
    );
    assert!(compact.lines().count() <= 24, "{compact}");
    assert!(compact.contains("GPU       52.0% active time"), "{compact}");
    assert!(compact.contains("Workload  3 processes"), "{compact}");

    let mut backend = FakeBackend::default();
    app.handle_key(TuiKey::Right, &mut backend);
    app.handle_key(TuiKey::Right, &mut backend);
    app.handle_key(TuiKey::Right, &mut backend);
    let expanded = render_dashboard(
        app.tui(),
        &SystemSummary {
            load_one: 2.0,
            load_five: 2.0,
            load_fifteen: 2.0,
            logical_cores: 18,
            memory_total_bytes: 128 * 1024 * 1024 * 1024,
            gpu: app.gpu(),
        },
        app.thermal(),
        120,
        36,
        false,
    );
    let gpu_pos = expanded.find("Chrome GPU").expect("Chrome GPU present");
    let renderer_pos = expanded
        .find("Chrome Renderer")
        .expect("Chrome Renderer present");
    assert!(
        gpu_pos < renderer_pos,
        "GPU-heavy child should sort before lower combined CPU-only child:\n{expanded}"
    );
}
