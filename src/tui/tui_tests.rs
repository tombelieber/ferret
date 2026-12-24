use super::dashboard::visible_width;
use super::*;
use crate::control::ProtectedReason;
use crate::render::SystemSummary;
use crate::thermal::ThermalState;

fn target(pid: u32) -> TuiTarget {
    TuiTarget {
        pid,
        start_time_seconds: 1_785_727_200,
        label: if pid == 100 {
            "bun test".to_owned()
        } else {
            "node worker.js".to_owned()
        },
        command: if pid == 100 {
            "bun test --watch".to_owned()
        } else {
            "node worker.js --verbose".to_owned()
        },
        cwd: Some("/opt/dev/ferret".to_owned()),
        owner_uid: Some(501),
    }
}

fn tree() -> TuiState {
    TuiState::new(vec![TuiNode {
        id: "parent".to_owned(),
        label: "bun test".to_owned(),
        cpu_percent: 76.2,
        gpu_percent: None,
        runtime: "6m 12s".to_owned(),
        rss: "1.4 GB".to_owned(),
        memory_bytes: 1_400_000_000,
        memory_trend: "+31.8M/m".to_owned(),
        confidence: "POSSIBLE".to_owned(),
        evidence: vec!["GROWING MEMORY · +320M / 10m".to_owned()],
        target: Some(target(100)),
        protected_reason: None,
        children: vec![TuiNode {
            id: "child".to_owned(),
            label: "node worker.js".to_owned(),
            cpu_percent: 82.0,
            gpu_percent: None,
            runtime: "6m 11s".to_owned(),
            rss: "0.8 GB".to_owned(),
            memory_bytes: 800_000_000,
            memory_trend: "+20.0M/m".to_owned(),
            confidence: "OBSERVED".to_owned(),
            evidence: vec!["HOT CPU · 82% for 6m".to_owned()],
            target: Some(target(101)),
            protected_reason: None,
            children: vec![],
        }],
    }])
}

#[test]
fn moves_through_a_tree_with_mole_style_keys() {
    let mut state = tree();
    assert_eq!(state.cursor(), Some("parent"));
    assert_eq!(state.handle(TuiKey::Right), TuiAction::None);
    assert_eq!(state.cursor(), Some("parent"));
    assert_eq!(state.handle(TuiKey::Right), TuiAction::None);
    assert_eq!(state.cursor(), Some("child"));
    assert_eq!(state.handle(TuiKey::Left), TuiAction::None);
    assert_eq!(state.cursor(), Some("parent"));
    assert_eq!(state.handle(TuiKey::Left), TuiAction::None);
    assert_eq!(state.handle(TuiKey::Down), TuiAction::None);
    assert_eq!(state.cursor(), Some("parent"));
}

#[test]
fn e_requests_a_plain_text_ai_export_without_changing_selection() {
    let mut state = tree();

    assert_eq!(state.handle(TuiKey::Export), TuiAction::ExportRequested);
    assert_eq!(state.cursor(), Some("parent"));
    assert_eq!(state.check_state("parent"), CheckState::Empty);
    assert!(render(&state, 120).contains("e Copy for AI"));
}

#[test]
fn cursor_wraps_in_both_directions_across_visible_rows() {
    let mut second = tree().roots.remove(0);
    second.id = "second".to_owned();
    second.label = "second source".to_owned();
    second.children.clear();
    let mut state = tree();
    state.roots.push(second);

    state.handle(TuiKey::Up);
    assert_eq!(state.cursor(), Some("second"));
    state.handle(TuiKey::Down);
    assert_eq!(state.cursor(), Some("parent"));

    state.handle(TuiKey::Right);
    state.handle(TuiKey::Up);
    assert_eq!(state.cursor(), Some("second"));
    state.handle(TuiKey::Down);
    assert_eq!(state.cursor(), Some("parent"));
}

#[test]
fn selection_uses_stable_ids_and_tri_state_subtrees() {
    let mut state = tree();
    state.handle(TuiKey::Space);
    assert_eq!(state.check_state("parent"), CheckState::Checked);
    assert_eq!(state.check_state("child"), CheckState::Checked);
    state.handle(TuiKey::Right);
    state.handle(TuiKey::Right);
    state.handle(TuiKey::Space);
    assert_eq!(state.check_state("parent"), CheckState::Partial);
    assert_eq!(state.check_state("child"), CheckState::Empty);
}

#[test]
fn confirmation_is_gated_and_never_sends_a_signal() {
    let mut state = tree();
    assert_eq!(state.handle(TuiKey::Delete), TuiAction::None);
    assert_eq!(state.handle(TuiKey::Quit), TuiAction::Exit);

    state.handle(TuiKey::Space);
    assert_eq!(
        state.handle(TuiKey::Backspace),
        TuiAction::OpenedConfirmation
    );
    let confirmation = state
        .pending_confirmation()
        .expect("pending confirmation")
        .clone();
    assert_eq!(confirmation.targets, vec![target(100), target(101)]);
    assert_eq!(state.handle(TuiKey::Esc), TuiAction::CancelledConfirmation);
    state.handle(TuiKey::Delete);
    assert_eq!(
        state.handle(TuiKey::Enter),
        TuiAction::Confirmed(confirmation.clone())
    );
}

#[test]
fn renderer_exposes_investigation_and_confirmation_evidence() {
    let mut state = tree();
    state.handle(TuiKey::Space);
    state.handle(TuiKey::Delete);
    let output = render(&state, 100);
    assert!(output.contains("➤ ● ▸ bun test"));
    assert!(output.contains("runtime 6m 12s · RSS 1.4 GB · trend +31.8M/m · POSSIBLE"));
    assert!(output.contains("GROWING MEMORY · +320M / 10m"));
    assert!(output.contains("Exact frozen targets:"));
    assert!(output.contains("Target 1/2 · bun test · PID 100 · start 1785727200"));
    assert!(output.contains("command bun test --watch"));
    assert!(output.contains("cwd     /opt/dev/ferret"));
    assert!(output.contains("owner   UID 501"));
    assert!(output.contains("Enter confirm · Esc cancel"));
}

#[test]
fn renderer_shows_verified_outcome_and_respawn_warning() {
    let mut state = tree();
    state.record_outcome(TuiOutcome {
        success: true,
        summary: "Stopped sample-web · bun".to_owned(),
        measurements: vec![
            ("CPU".to_owned(), "82%".to_owned(), "4%".to_owned()),
            (
                "Memory".to_owned(),
                "1.4G".to_owned(),
                "released".to_owned(),
            ),
        ],
        details: vec!["PID 101 · start 1785727200 · SIGTERM sent".to_owned()],
        respawn: Some("Process restarted after 1.2s · supervisor: bun --watch".to_owned()),
    });
    let output = render(&state, 100);
    assert!(output.contains("✓ Stopped sample-web · bun"));
    assert!(output.contains("CPU 82% → 4%"));
    assert!(output.contains("⚠ Process restarted after 1.2s"));
}

#[test]
fn live_dashboard_makes_selection_obvious_and_aligns_every_activity_bar() {
    let mut state = tree();
    state.roots[0].cpu_percent = 250.0;
    state.roots[0].children[0].cpu_percent = 125.0;
    state.handle(TuiKey::Right);
    state.handle(TuiKey::Space);

    let render_frame = |state: &TuiState| {
        render_dashboard(
            state,
            &SystemSummary {
                load_one: 1.0,
                load_five: 2.0,
                load_fifteen: 3.0,
                logical_cores: 8,
                memory_total_bytes: 0,
                gpu: None,
            },
            &ThermalState {
                label: "Nominal".to_owned(),
                detail: "test".to_owned(),
                source: "test",
            },
            120,
            40,
            false,
        )
    };
    let selected = render_frame(&state);
    let parent = selected
        .lines()
        .find(|line| line.contains("250.0%") && line.contains("bun test"))
        .expect("parent activity row");
    let child = selected
        .lines()
        .find(|line| line.contains("125.0%") && line.contains("node worker.js"))
        .expect("child activity row");
    let bar_column = |line: &str| {
        line.chars()
            .position(|character| character == '█')
            .expect("activity bar")
    };

    assert!(selected.contains("Heat Sources · 2 selected · shared 0–300% scale"));
    assert!(parent.starts_with("➤ ● #1"), "{parent}");
    assert!(child.starts_with("  ●"), "{child}");
    assert_eq!(bar_column(parent), bar_column(child));
    assert_eq!(
        parent.chars().filter(|character| *character == '█').count(),
        13
    );
    assert_eq!(
        child.chars().filter(|character| *character == '█').count(),
        7
    );
    assert!(selected.contains("Delete Stop 2 selected"));

    state.handle(TuiKey::Right);
    state.handle(TuiKey::Space);
    let partial = render_frame(&state);
    assert!(partial.contains("Heat Sources · 1 selected"));
    assert!(
        partial
            .lines()
            .any(|line| line.contains("◐ #1") && line.contains("bun test")),
        "{partial}"
    );
}

#[test]
fn live_dashboard_scrolls_a_five_source_window_and_shows_the_total() {
    let roots = (1..=8)
        .map(|rank| {
            let mut root = tree().roots.remove(0);
            root.id = format!("root-{rank}");
            root.label = format!("heat source {rank}");
            root.target = Some(target(200 + rank));
            root.children.clear();
            root
        })
        .collect();
    let mut state = TuiState::new(roots);
    let render_frame = |state: &TuiState| {
        render_dashboard(
            state,
            &SystemSummary {
                load_one: 1.0,
                load_five: 2.0,
                load_fifteen: 3.0,
                logical_cores: 8,
                memory_total_bytes: 0,
                gpu: None,
            },
            &ThermalState {
                label: "Nominal".to_owned(),
                detail: "test".to_owned(),
                source: "test",
            },
            120,
            60,
            false,
        )
    };

    let first = render_frame(&state);
    assert!(first.contains("showing 1–5 of 8"), "{first}");
    assert!(first.contains("#1"), "{first}");
    assert!(first.contains("#5"), "{first}");
    assert!(!first.contains("#6"), "{first}");

    for _ in 0..5 {
        state.handle(TuiKey::Down);
    }
    let scrolled = render_frame(&state);
    assert_eq!(state.cursor(), Some("root-6"));
    assert!(scrolled.contains("showing 2–6 of 8"), "{scrolled}");
    assert!(!scrolled.contains("#1"), "{scrolled}");
    assert!(scrolled.contains("#6"), "{scrolled}");
    assert!(!scrolled.contains("#7"), "{scrolled}");
}

#[test]
fn live_dashboard_highlights_the_entire_cursor_row() {
    let mut state = tree();
    state.handle(TuiKey::Right);

    let frame = |state: &TuiState| {
        render_dashboard(
            state,
            &SystemSummary {
                load_one: 1.0,
                load_five: 2.0,
                load_fifteen: 3.0,
                logical_cores: 8,
                memory_total_bytes: 0,
                gpu: None,
            },
            &ThermalState {
                label: "Nominal".to_owned(),
                detail: "test".to_owned(),
                source: "test",
            },
            120,
            40,
            true,
        )
    };

    let parent_frame = frame(&state);
    let parent = parent_frame
        .lines()
        .find(|line| line.contains("bun test") && line.contains("76.2%"))
        .expect("cursor parent row");
    let child = parent_frame
        .lines()
        .find(|line| line.contains("node worker.js"))
        .expect("non-cursor child row");
    assert!(parent.starts_with(ACTIVE_ROW), "{parent:?}");
    assert_eq!(visible_width(parent), 120, "{parent:?}");
    assert!(!child.starts_with(ACTIVE_ROW), "{child:?}");

    state.handle(TuiKey::Right);
    let child_frame = frame(&state);
    let child = child_frame
        .lines()
        .find(|line| line.contains("node worker.js"))
        .expect("cursor child row");
    let parent = child_frame
        .lines()
        .find(|line| line.contains("bun test"))
        .expect("non-cursor parent row");
    assert!(child.starts_with(ACTIVE_ROW), "{child:?}");
    assert_eq!(visible_width(child), 120, "{child:?}");
    assert!(!parent.starts_with(ACTIVE_ROW), "{parent:?}");
}

#[test]
fn live_dashboard_labels_and_aligns_every_heat_source_column() {
    let state = tree();
    let render_frame = |width| {
        render_dashboard(
            &state,
            &SystemSummary {
                load_one: 1.0,
                load_five: 2.0,
                load_fifteen: 3.0,
                logical_cores: 8,
                memory_total_bytes: 0,
                gpu: None,
            },
            &ThermalState {
                label: "Nominal".to_owned(),
                detail: "test".to_owned(),
                source: "test",
            },
            width,
            40,
            false,
        )
    };

    let output = render_frame(120);
    let columns = output
        .lines()
        .find(|line| line.contains("RECENT CPU") && line.contains("MEMORY"))
        .expect("heat source column header");
    let row = output
        .lines()
        .find(|line| line.contains("76.2%") && line.contains("bun test"))
        .expect("ranked heat source row");
    let column_of = |line: &str, needle: &str| {
        line.find(needle)
            .map(|byte_index| line[..byte_index].chars().count())
    };

    assert!(row.contains("#1(2)"), "{row}");
    assert_eq!(column_of(columns, "RECENT CPU"), column_of(row, "█"));
    assert_eq!(column_of(columns, "CPU%"), column_of(row, "76.2%"));
    assert_eq!(column_of(columns, "MEMORY"), column_of(row, "1.4 GB"));
    assert_eq!(column_of(columns, "SOURCE"), column_of(row, "▸"));

    let narrow = render_frame(48);
    assert!(
        narrow.contains("   RANK(N)  RECENT CPU     CPU%    MEMORY SOURCE"),
        "{narrow}"
    );
    let narrow_columns = narrow
        .lines()
        .find(|line| line.contains("RECENT CPU"))
        .expect("narrow heat source column header");
    assert_eq!(narrow_columns.chars().count(), 48);
}

#[test]
fn live_dashboard_draws_nested_tree_depth_without_moving_activity_bars() {
    let mut state = tree();
    state.roots[0].children[0].children = vec![TuiNode {
        id: "grandchild".to_owned(),
        label: "renderer helper".to_owned(),
        cpu_percent: 41.0,
        gpu_percent: None,
        runtime: "2m 0s".to_owned(),
        rss: "0.2 GB".to_owned(),
        memory_bytes: 200_000_000,
        memory_trend: "STABLE".to_owned(),
        confidence: "OBSERVED".to_owned(),
        evidence: vec![],
        target: Some(target(102)),
        protected_reason: None,
        children: vec![],
    }];
    state.roots[0].children.push(TuiNode {
        id: "sibling".to_owned(),
        label: "watch server".to_owned(),
        cpu_percent: 20.0,
        gpu_percent: None,
        runtime: "1m 0s".to_owned(),
        rss: "0.1 GB".to_owned(),
        memory_bytes: 100_000_000,
        memory_trend: "STABLE".to_owned(),
        confidence: "OBSERVED".to_owned(),
        evidence: vec![],
        target: Some(target(103)),
        protected_reason: None,
        children: vec![],
    });
    state.handle(TuiKey::Right);
    state.handle(TuiKey::Right);
    state.handle(TuiKey::Right);

    let output = render_dashboard(
        &state,
        &SystemSummary {
            load_one: 1.0,
            load_five: 2.0,
            load_fifteen: 3.0,
            logical_cores: 8,
            memory_total_bytes: 0,
            gpu: None,
        },
        &ThermalState {
            label: "Nominal".to_owned(),
            detail: "test".to_owned(),
            source: "test",
        },
        160,
        50,
        false,
    );

    let activity_row = |label: &str| {
        output
            .lines()
            .find(|line| line.contains(label) && line.contains('%'))
            .expect("activity row")
    };
    let parent = activity_row("bun test");
    let child = activity_row("node worker.js");
    let grandchild = activity_row("renderer helper");
    let sibling = activity_row("watch server");
    let bar_column = |line: &str| {
        line.chars()
            .position(|character| character == '█')
            .expect("activity bar")
    };

    assert!(parent.contains("▾ bun test"), "{output}");
    assert!(child.contains("├─ ▾ node worker.js"), "{output}");
    assert!(grandchild.contains("│  └─ · renderer helper"), "{output}");
    assert!(sibling.contains("└─ · watch server"), "{output}");
    assert_eq!(bar_column(parent), bar_column(child));
    assert_eq!(bar_column(parent), bar_column(grandchild));
    assert_eq!(bar_column(parent), bar_column(sibling));
}

#[test]
fn live_dashboard_colors_suspected_leak_status_like_a_warning() {
    let mut state = tree();
    state.roots[0].memory_trend = "POSSIBLE LEAK".to_owned();
    state.roots[0].evidence = vec!["POSSIBLE LEAK · PID 100 · 10m evidence".to_owned()];

    let frame = |color| {
        render_dashboard(
            &state,
            &SystemSummary {
                load_one: 1.0,
                load_five: 2.0,
                load_fifteen: 3.0,
                logical_cores: 8,
                memory_total_bytes: 0,
                gpu: None,
            },
            &ThermalState {
                label: "Nominal".to_owned(),
                detail: "test".to_owned(),
                source: "test",
            },
            140,
            45,
            color,
        )
    };

    let colored = frame(true);
    assert!(
        colored.contains("\x1b[33m⚠ SUSPECTED LEAK\x1b[0m"),
        "{colored:?}"
    );
    assert!(
        colored
            .contains("\x1b[33m⚠ Suspected leak · process 100 · tracked for at least 10m\x1b[0m"),
        "{colored:?}"
    );

    let plain = frame(false);
    assert!(plain.contains("⚠ SUSPECTED LEAK"), "{plain}");
    assert!(!plain.contains("\x1b[33m"), "{plain:?}");
}

#[test]
fn live_dashboard_keeps_children_contiguous_and_explains_details_in_plain_language() {
    let mut state = tree();
    state.roots[0].children[0].evidence = vec![
        "PID 101 · PPID 100 · node worker.js".to_owned(),
        "CPU history ▁▂▃ · 74 samples".to_owned(),
        "RSS history 700M → 800M · 74 samples".to_owned(),
        "I/O history ▁▁▂ · latest 0B/s · 74/74 samples available".to_owned(),
    ];
    state.roots.push(TuiNode {
        id: "second-root".to_owned(),
        label: "Docker · demo-api".to_owned(),
        cpu_percent: 31.0,
        gpu_percent: None,
        runtime: "2h 0m".to_owned(),
        rss: "4.0 GB".to_owned(),
        memory_bytes: 4_000_000_000,
        memory_trend: "STABLE".to_owned(),
        confidence: "LIKELY".to_owned(),
        evidence: vec!["8 processes".to_owned()],
        target: None,
        protected_reason: Some(ProtectedReason::DockerIntermediary),
        children: vec![],
    });
    state.handle(TuiKey::Right);

    let frame = |state: &TuiState| {
        render_dashboard(
            state,
            &SystemSummary {
                load_one: 1.0,
                load_five: 2.0,
                load_fifteen: 3.0,
                logical_cores: 8,
                memory_total_bytes: 0,
                gpu: None,
            },
            &ThermalState {
                label: "Nominal".to_owned(),
                detail: "test".to_owned(),
                source: "test",
            },
            160,
            50,
            false,
        )
    };

    let parent_frame = frame(&state);
    let lines: Vec<_> = parent_frame.lines().collect();
    let parent = lines
        .iter()
        .position(|line| line.contains("#1") && line.contains("bun test"))
        .expect("first ranked parent row");
    let child = lines
        .iter()
        .position(|line| line.contains("node worker.js") && line.contains("82.0%"))
        .expect("expanded child row");
    let second = lines
        .iter()
        .position(|line| line.contains("#2") && line.contains("Docker · demo-api"))
        .expect("second ranked parent row");
    let details = lines
        .iter()
        .position(|line| line.contains("❊ Details"))
        .expect("cursor details panel");

    assert_eq!(child, parent + 1, "{parent_frame}");
    assert_eq!(second, child + 1, "{parent_frame}");
    assert!(lines[second].contains("Shared"), "{parent_frame}");
    assert!(details > second, "{parent_frame}");
    assert!(!parent_frame.contains("OBSERVED"), "{parent_frame}");
    assert!(!parent_frame.contains("samples"), "{parent_frame}");

    state.handle(TuiKey::Right);
    let child_frame = frame(&state);
    assert!(child_frame.contains("Directly identified"), "{child_frame}");
    assert!(
        child_frame.contains("Workload  PID 101 · parent 100"),
        "{child_frame}"
    );
    assert!(child_frame.contains("CPU trend"), "{child_frame}");
    assert!(child_frame.contains("Mem trend"), "{child_frame}");
    assert!(child_frame.contains("Disk"), "{child_frame}");
    assert!(
        child_frame.contains("readings since Ferret opened"),
        "{child_frame}"
    );
    assert!(!child_frame.contains("OBSERVED"), "{child_frame}");
    assert!(!child_frame.contains("samples"), "{child_frame}");
}

#[test]
fn live_dashboard_turns_group_details_into_a_scannable_human_summary() {
    let mut state = tree();
    state.roots[0].label = "Codex / ChatGPT".to_owned();
    state.roots[0].cpu_percent = 51.8;
    state.roots[0].rss = "10.8 GB".to_owned();
    state.roots[0].memory_bytes = 10_800_000_000;
    state.roots[0].runtime = "1d 17h".to_owned();
    state.roots[0].memory_trend = "STABLE".to_owned();
    state.roots[0].confidence = "OBSERVED".to_owned();
    state.roots[0].evidence = vec![
        "39 processes".to_owned(),
        "72.9% CPU in current sample".to_owned(),
    ];

    let output = render_dashboard(
        &state,
        &SystemSummary {
            load_one: 1.0,
            load_five: 2.0,
            load_fifteen: 3.0,
            logical_cores: 18,
            memory_total_bytes: 128 * 1024 * 1024 * 1024,
            gpu: None,
        },
        &ThermalState {
            label: "Nominal".to_owned(),
            detail: "test".to_owned(),
            source: "test",
        },
        120,
        32,
        false,
    );

    assert!(output.contains("❊ Details · Codex / ChatGPT"), "{output}");
    assert!(
        output.contains("Status    Directly identified · Can stop after confirmation"),
        "{output}"
    );
    assert!(
        output.contains("CPU       51.8% recent · 72.9% now"),
        "{output}"
    );
    assert!(
        output.contains("Memory  128 GB installed · app use below"),
        "{output}"
    );
    assert!(
        output.contains("Memory    10.8 GB · About 8% of this Mac · Stable"),
        "{output}"
    );
    assert!(
        output.contains("Workload  39 processes · Running 1d 17h"),
        "{output}"
    );
    assert!(!output.contains("Why:"), "{output}");
    assert!(!output.contains("39 processes\n"), "{output}");
    assert_eq!(output.matches("↑↓ Move").count(), 1, "{output}");
}

#[test]
fn retains_selection_by_stable_identity_across_telemetry_refreshes() {
    let mut state = tree();
    state.handle(TuiKey::Space);
    let mut refreshed = tree();
    refreshed.roots[0].label = "bun test (refreshed)".to_owned();
    state.replace_roots(refreshed.roots);
    assert_eq!(state.check_state("parent"), CheckState::Checked);
    assert_eq!(state.cursor(), Some("parent"));
}

#[test]
fn live_dashboard_keeps_large_confirmation_inside_terminal_height() {
    let mut root = tree().roots.remove(0);
    root.children = (101..111)
        .map(|pid| TuiNode {
            id: format!("child-{pid}"),
            label: format!("worker-{pid}"),
            cpu_percent: 1.0,
            gpu_percent: None,
            runtime: "1m 0s".to_owned(),
            rss: "<0.1 GB".to_owned(),
            memory_bytes: 10_000_000,
            memory_trend: "STABLE".to_owned(),
            confidence: "OBSERVED".to_owned(),
            evidence: vec![format!("PID {pid}")],
            target: Some(target(pid)),
            protected_reason: None,
            children: Vec::new(),
        })
        .collect();
    let mut state = TuiState::new(vec![root]);
    state.handle(TuiKey::Space);
    state.handle(TuiKey::Delete);
    let output = render_dashboard(
        &state,
        &SystemSummary {
            load_one: 1.0,
            load_five: 2.0,
            load_fifteen: 3.0,
            logical_cores: 8,
            memory_total_bytes: 0,
            gpu: None,
        },
        &ThermalState {
            label: "Nominal".to_owned(),
            detail: "test".to_owned(),
            source: "test",
        },
        80,
        24,
        false,
    );

    assert!(output.lines().count() <= 24);
    assert!(output.contains("Target 1/11 · bun test · PID 100"));
    assert!(output.contains("↑↓ review every exact target"));
    assert!(output.contains("Enter confirm · Esc cancel"));

    for _ in 0..10 {
        state.handle(TuiKey::Down);
    }
    let last = render_dashboard(
        &state,
        &SystemSummary {
            load_one: 1.0,
            load_five: 2.0,
            load_fifteen: 3.0,
            logical_cores: 8,
            memory_total_bytes: 0,
            gpu: None,
        },
        &ThermalState {
            label: "Nominal".to_owned(),
            detail: "test".to_owned(),
            source: "test",
        },
        80,
        24,
        false,
    );
    assert!(last.contains("Target 11/11 · node worker.js · PID 110"));
}

#[test]
fn live_dashboard_pages_every_per_target_outcome() {
    let mut state = tree();
    state.record_outcome(TuiOutcome {
        success: false,
        summary: "Stop incomplete · 1 target failure(s)".to_owned(),
        measurements: Vec::new(),
        details: (100..108)
            .map(|pid| format!("PID {pid} · audited outcome"))
            .collect(),
        respawn: None,
    });
    let render_frame = |state: &TuiState| {
        render_dashboard(
            state,
            &SystemSummary {
                load_one: 1.0,
                load_five: 2.0,
                load_fifteen: 3.0,
                logical_cores: 8,
                memory_total_bytes: 0,
                gpu: None,
            },
            &ThermalState {
                label: "Nominal".to_owned(),
                detail: "test".to_owned(),
                source: "test",
            },
            100,
            24,
            false,
        )
    };

    let first = render_frame(&state);
    assert!(first.contains("PID 100 · audited outcome"));
    assert!(first.contains("PgUp/PgDn review all"));
    state.handle(TuiKey::PageDown);
    let second = render_frame(&state);
    assert!(second.contains("PID 104 · audited outcome"));
    assert!(second.contains("PID 107 · audited outcome"));
}

#[test]
fn tab_switches_to_advisor_and_enter_jumps_to_live_pid_or_label() {
    use crate::history_hydrate::{AdvisorFindingItem, AdvisorSnapshot, AdvisorWorkloadItem};

    let mut state = tree();
    state.set_advisor(Some(AdvisorSnapshot {
        window_summary: "2h 15m · 810 readings".to_owned(),
        findings: vec![
            AdvisorFindingItem {
                id: "orphan_agent_workers".to_owned(),
                severity: "HIGH".to_owned(),
                title: "Likely orphaned agent/dev workers".to_owned(),
                evidence: "node (PID 101) active for 6m".to_owned(),
                recommendation: "Inspect PID 101 and stop if unused.".to_owned(),
                jump_pids: vec![101],
                jump_labels: vec!["node".to_owned()],
            },
            AdvisorFindingItem {
                id: "sustained_load".to_owned(),
                severity: "MEDIUM".to_owned(),
                title: "Sustained workload load".to_owned(),
                evidence: "bun test averaged 76% CPU".to_owned(),
                recommendation: "Limit watch concurrency.".to_owned(),
                jump_pids: vec![],
                jump_labels: vec!["bun test".to_owned()],
            },
            AdvisorFindingItem {
                id: "historical_only".to_owned(),
                severity: "LOW".to_owned(),
                title: "Historical-only process".to_owned(),
                evidence: "PID 99999 ran earlier".to_owned(),
                recommendation: "No action needed now.".to_owned(),
                jump_pids: vec![99999],
                jump_labels: vec!["gone-proc".to_owned()],
            },
        ],
        workloads: vec![AdvisorWorkloadItem {
            label: "bun test".to_owned(),
            cpu_core_seconds: 120.0,
            gpu_active_seconds: 0.0,
            avg_cpu_percent: 76.0,
            peak_cpu_percent: 95.0,
            peak_gpu_percent: None,
            peak_rss_bytes: 1_400_000_000,
        }],
        brief_text: "Ferret AI Agent Performance Brief\n".to_owned(),
    }));

    assert_eq!(
        state.handle(TuiKey::Tab),
        TuiAction::RefreshAdvisorRequested
    );
    assert_eq!(state.tab(), TuiTab::Advisor);

    let advisor_frame = render_dashboard(
        &state,
        &SystemSummary {
            load_one: 2.0,
            load_five: 2.1,
            load_fifteen: 2.2,
            logical_cores: 14,
            memory_total_bytes: 36 * 1024 * 1024 * 1024,
            gpu: None,
        },
        &ThermalState {
            label: "Nominal".to_owned(),
            detail: "test".to_owned(),
            source: "test",
        },
        120,
        36,
        false,
    );
    assert!(advisor_frame.contains("[2] 24h Advisor (3 findings)"));
    assert!(advisor_frame.contains("Likely orphaned agent/dev workers"));
    assert!(advisor_frame.contains("Heaviest Workloads"));

    // Enter on finding #1 jumps straight to child PID 101 and expands parent.
    assert_eq!(state.handle(TuiKey::Enter), TuiAction::None);
    assert_eq!(state.tab(), TuiTab::Live);
    assert!(state.is_expanded("parent"));
    assert_eq!(state.cursor(), Some("child"));

    // Jump to finding #2 by workload label.
    state.handle(TuiKey::Tab);
    state.handle(TuiKey::Down);
    state.handle(TuiKey::Enter);
    assert_eq!(state.tab(), TuiTab::Live);
    assert_eq!(state.cursor(), Some("parent"));

    // Finding #3 is not running -> stays on Advisor with honest read-only notice.
    state.handle(TuiKey::Tab);
    state.handle(TuiKey::Down);
    state.handle(TuiKey::Down);
    state.handle(TuiKey::Enter);
    assert_eq!(state.tab(), TuiTab::Advisor);
    assert!(
        state
            .notice
            .as_deref()
            .is_some_and(|n| n.contains("historical logs grant no stop authority"))
    );
}

#[test]
fn sort_filter_pause_and_time_machine_history_work_in_dashboard() {
    use crate::history_hydrate::{HistoryStrip, HydratedHistory};
    use std::collections::HashMap;

    let mut state = TuiState::new(vec![
        TuiNode {
            id: "alpha".to_owned(),
            label: "Alpha CPU".to_owned(),
            cpu_percent: 90.0,
            gpu_percent: Some(2.0),
            runtime: "5m".to_owned(),
            rss: "0.4 GB".to_owned(),
            memory_bytes: 400_000_000,
            memory_trend: "steady".to_owned(),
            confidence: "OBSERVED".to_owned(),
            evidence: vec!["1 process".to_owned()],
            target: Some(target(100)),
            protected_reason: None,
            children: vec![],
        },
        TuiNode {
            id: "beta".to_owned(),
            label: "Beta GPU RAM".to_owned(),
            cpu_percent: 15.0,
            gpu_percent: Some(68.0),
            runtime: "12m".to_owned(),
            rss: "4.2 GB".to_owned(),
            memory_bytes: 4_200_000_000,
            memory_trend: "steady".to_owned(),
            confidence: "OBSERVED".to_owned(),
            evidence: vec!["2 processes".to_owned()],
            target: Some(target(101)),
            protected_reason: None,
            children: vec![],
        },
    ]);

    let mut source_trends = HashMap::new();
    source_trends.insert(
        "Alpha CPU".to_owned(),
        "CPU ▁▃▅▇ (avg 62% · peak 90% · 10m)".to_owned(),
    );
    state.set_history(HydratedHistory {
        strip: Some(HistoryStrip {
            cpu_sparkline: "▁▂▄▆█".to_owned(),
            gpu_sparkline: Some("▁▁▃▆█".to_owned()),
            span_label: "10m".to_owned(),
            sample_count: 60,
        }),
        source_trends,
    });

    // Sort cycles: Heat -> CPU -> GPU -> RAM -> Heat.
    assert_eq!(state.sort_mode(), TuiSortMode::Heat);
    state.handle(TuiKey::Sort);
    assert_eq!(state.sort_mode(), TuiSortMode::Cpu);
    assert_eq!(state.roots()[0].id, "alpha");
    state.handle(TuiKey::Sort);
    assert_eq!(state.sort_mode(), TuiSortMode::Gpu);
    assert_eq!(state.roots()[0].id, "beta");
    state.handle(TuiKey::Sort);
    assert_eq!(state.sort_mode(), TuiSortMode::Memory);
    assert_eq!(state.roots()[0].id, "beta");
    state.handle(TuiKey::Sort);
    assert_eq!(state.sort_mode(), TuiSortMode::Heat);

    // Pause toggles cleanly.
    assert!(!state.is_paused());
    state.handle(TuiKey::Pause);
    assert!(state.is_paused());

    // Live filter narrows roots and Esc clears it.
    state.handle(TuiKey::FilterStart);
    assert!(state.is_filtering());
    for ch in "alpha".chars() {
        state.handle(TuiKey::FilterChar(ch));
    }
    state.handle(TuiKey::Enter);
    assert!(!state.is_filtering());
    assert_eq!(state.filter_query(), "alpha");
    assert_eq!(state.active_roots().len(), 1);
    assert_eq!(state.cursor(), Some("alpha"));

    let output = render_dashboard(
        &state,
        &SystemSummary {
            load_one: 2.5,
            load_five: 2.0,
            load_fifteen: 1.8,
            logical_cores: 14,
            memory_total_bytes: 36 * 1024 * 1024 * 1024,
            gpu: None,
        },
        &ThermalState {
            label: "Nominal".to_owned(),
            detail: "test".to_owned(),
            source: "test",
        },
        120,
        36,
        false,
    );
    assert!(output.contains("History  CPU ▁▂▄▆█  GPU ▁▁▃▆█ · last 10m (60 readings)"));
    assert!(output.contains("⏸ PAUSED"));
    assert!(output.contains("filter: \"alpha\""));
    assert!(output.contains("Monitor   CPU ▁▃▅▇ (avg 62% · peak 90% · 10m)"));

    state.handle(TuiKey::Esc);
    assert!(state.filter_query().is_empty());
    assert_eq!(state.active_roots().len(), 2);
}

#[test]
fn help_overlay_toggles_and_foreign_unavailable_metrics_are_honest() {
    let mut state = TuiState::new(vec![TuiNode {
        id: "source:fseventsd".to_owned(),
        label: "fseventsd".to_owned(),
        cpu_percent: 42.0,
        gpu_percent: None,
        runtime: "unavailable".to_owned(),
        rss: "0 GB".to_owned(),
        memory_bytes: 0,
        memory_trend: "STABLE".to_owned(),
        confidence: "UNKNOWN".to_owned(),
        evidence: vec!["1 process".to_owned()],
        target: None,
        protected_reason: Some(ProtectedReason::ForeignOrUnknownOwner),
        children: vec![],
    }]);

    let sys = SystemSummary {
        load_one: 2.0,
        load_five: 2.0,
        load_fifteen: 2.0,
        logical_cores: 18,
        memory_total_bytes: 128 * 1024 * 1024 * 1024,
        gpu: None,
    };
    let therm = ThermalState {
        label: "Nominal".to_owned(),
        detail: "test".to_owned(),
        source: "test",
    };

    let live = render_dashboard(&state, &sys, &therm, 120, 32, false);
    assert!(live.contains("— · fseventsd"), "{live}");
    assert!(
        live.contains("Memory    Unavailable · owned by another user"),
        "{live}"
    );
    assert!(
        live.contains("Workload  1 process · Runtime unavailable"),
        "{live}"
    );
    assert!(!live.contains("Running unavailable"), "{live}");

    state.handle(TuiKey::Help);
    let help = render_dashboard(&state, &sys, &therm, 120, 32, false);
    assert!(help.contains("Ferret Keyboard Shortcuts"), "{help}");
    assert!(help.contains("Switch [1] Live Heat"), "{help}");

    state.handle(TuiKey::Esc);
    let back = render_dashboard(&state, &sys, &therm, 120, 32, false);
    assert!(back.contains("Heat Sources"), "{back}");
}
