use ferret::monitor::SourceHistory;
use ferret::process::HeatSource;

fn source(cpu_percent: f64) -> HeatSource {
    HeatSource {
        key: "browser".to_owned(),
        label: "Browser rendering".to_owned(),
        cpu_percent,
        gpu_percent: None,
        memory_bytes: 0,
        process_count: 2,
        confidence: "OBSERVED",
        explanation: "Browser activity".to_owned(),
        evidence: vec![],
        run_time_seconds: 60,
        primary_command: "Google Chrome Helper --type=renderer".to_owned(),
    }
}

#[test]
fn smooths_activity_and_removes_a_stopped_source_after_grace_samples() {
    let mut history = SourceHistory::new(5, 2);

    history.update(vec![source(20.0)]);
    history.update(vec![source(100.0)]);
    let visible = history.update(vec![source(40.0)]);

    assert_eq!(visible.len(), 1);
    assert!((visible[0].cpu_percent - 53.3).abs() < 0.1);
    assert!(
        visible[0]
            .evidence
            .iter()
            .any(|item| item == "3-sample average")
    );

    let grace = history.update(vec![]);
    assert_eq!(grace.len(), 1);
    assert!(
        grace[0]
            .evidence
            .iter()
            .any(|item| item == "not observed in latest sample")
    );
    assert!(history.update(vec![]).is_empty());
}
