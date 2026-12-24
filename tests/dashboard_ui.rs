use ferret::process::HeatSource;
use ferret::render::{SystemSummary, dashboard};
use ferret::thermal::ThermalState;

#[test]
fn renders_the_mo_status_visual_grammar_at_terminal_width() {
    let sources = vec![HeatSource {
        key: "browser-rendering".to_owned(),
        label: "Browser rendering".to_owned(),
        cpu_percent: 81.2,
        gpu_percent: None,
        memory_bytes: 1_700_000_000,
        process_count: 2,
        confidence: "OBSERVED",
        explanation: "Browser processes are active".to_owned(),
        evidence: vec!["2 processes".to_owned(), "5-sample average".to_owned()],
        run_time_seconds: 60,
        primary_command: "Google Chrome Helper --type=renderer".to_owned(),
    }];
    let thermal = ThermalState {
        label: "Nominal".to_owned(),
        detail: "macOS reports normal thermal conditions".to_owned(),
        source: "ProcessInfo.thermalState",
    };
    let summary = SystemSummary {
        load_one: 1.0,
        load_five: 2.0,
        load_fifteen: 3.0,
        logical_cores: 18,
        memory_total_bytes: 128 * 1024 * 1024 * 1024,
        gpu: None,
    };

    let output = dashboard(&sources, &thermal, &summary, 5, 72, false);

    assert!(output.starts_with(
        "Load   1.00 / 2.00 / 3.00, 18 cores\nMemory  128 GB installed · app use below\n\n"
    ));
    assert!(output.contains("❊ Heat Sources  ╌╌╌╌"));
    assert!(output.contains("RANK(N) RECENT CPU        CPU%    MEMORY SOURCE"));
    assert!(output.contains("#1(2)   █████████████░░░  81.2%"));
    assert!(output.contains(" 1.7 GB Browser rendering"));
    assert!(output.contains("        OBSERVED · 2 processes · 5-sample average"));
    assert!(output.contains("        ↳ Google Chrome Helper --type=renderer"));
    assert!(output.contains("Therm  Nominal · ProcessInfo.thermalState"));
    assert!(!output.contains("FERRET"));
    assert!(output.lines().all(|line| line.chars().count() <= 72));

    let colored = dashboard(&sources, &thermal, &summary, 5, 72, true);
    assert!(colored.contains("\x1b[33m█████████████\x1b[0m"));
    assert!(colored.contains("\x1b[2m░░░\x1b[0m"));
    assert!(colored.contains("\x1b[32mTherm  Nominal"));
}

#[test]
fn renders_gpu_summary_line_within_width_when_available() {
    let mut sources = vec![HeatSource {
        key: "browser-rendering".to_owned(),
        label: "Browser rendering".to_owned(),
        cpu_percent: 50.0,
        gpu_percent: Some(58.4),
        memory_bytes: 1_700_000_000,
        process_count: 2,
        confidence: "OBSERVED",
        explanation: "Browser processes are active".to_owned(),
        evidence: vec![
            "2 processes".to_owned(),
            "58.4% GPU in current sample".to_owned(),
        ],
        run_time_seconds: 60,
        primary_command: "Google Chrome Helper --type=gpu-process".to_owned(),
    }];
    let thermal = ThermalState {
        label: "Fair".to_owned(),
        detail: "elevated".to_owned(),
        source: "ProcessInfo.thermalState",
    };
    let summary = SystemSummary {
        load_one: 2.0,
        load_five: 2.0,
        load_fifteen: 2.0,
        logical_cores: 18,
        memory_total_bytes: 128 * 1024 * 1024 * 1024,
        gpu: Some(ferret::gpu::GpuSummary {
            device_utilization_percent: Some(63.0),
            renderer_utilization_percent: Some(59.0),
            tiler_utilization_percent: Some(12.0),
            in_use_memory_bytes: Some(2_500_000_000),
            allocated_memory_bytes: Some(8_000_000_000),
            source: "IOKit IOAccelerator",
        }),
    };
    let output = dashboard(&sources, &thermal, &summary, 5, 72, false);
    assert!(
        output.contains("GPU    63% busy · Renderer 59% · Tiler 12%"),
        "{output}"
    );
    assert!(output.contains("GPU 58%"), "{output}");
    assert!(
        output.lines().all(|line| line.chars().count() <= 72),
        "{output}"
    );
    sources[0].gpu_percent = None;
    let no_row_gpu = dashboard(&sources, &thermal, &summary, 5, 72, false);
    assert!(!no_row_gpu.contains("GPU 58%"));
}

#[test]
fn formats_large_cpu_cells_without_jitter_and_shows_inline_anomaly_and_low_gpu_badges() {
    assert_eq!(ferret::render::format_cpu_cell(250.0), "250.0%");
    assert_eq!(ferret::render::format_cpu_cell(999.9), "999.9%");
    assert_eq!(ferret::render::format_cpu_cell(1230.3), "1230%");

    let sources = vec![
        HeatSource {
            key: "stuck-grep".to_owned(),
            label: "grep".to_owned(),
            cpu_percent: 1230.3,
            gpu_percent: None,
            memory_bytes: 50_000_000,
            process_count: 1,
            confidence: "UNKNOWN",
            explanation: "test".to_owned(),
            evidence: vec![
                "1 process".to_owned(),
                "STUCK · PID 10".to_owned(),
                "ORPHAN · PID 10".to_owned(),
            ],
            run_time_seconds: 120,
            primary_command: "grep".to_owned(),
        },
        HeatSource {
            key: "ui-rendering".to_owned(),
            label: "UI rendering".to_owned(),
            cpu_percent: 0.0,
            gpu_percent: Some(4.3),
            memory_bytes: 1_000_000_000,
            process_count: 1,
            confidence: "LIKELY",
            explanation: "test".to_owned(),
            evidence: vec![
                "1 process".to_owned(),
                "4.3% GPU in current sample".to_owned(),
            ],
            run_time_seconds: 600,
            primary_command: "WindowServer".to_owned(),
        },
    ];
    let thermal = ThermalState {
        label: "Nominal".to_owned(),
        detail: "ok".to_owned(),
        source: "ProcessInfo.thermalState",
    };
    let summary = SystemSummary {
        load_one: 1.0,
        load_five: 1.0,
        load_fifteen: 1.0,
        logical_cores: 18,
        memory_total_bytes: 128 * 1024 * 1024 * 1024,
        gpu: None,
    };
    let output = dashboard(&sources, &thermal, &summary, 5, 100, false);
    assert!(output.contains(" 1230% "), "{output}");
    assert!(output.contains("grep · STUCK · ORPHAN"), "{output}");
    assert!(output.contains("UI rendering · GPU 4%"), "{output}");
    assert!(
        output.lines().all(|line| line.chars().count() <= 100),
        "{output}"
    );
}
