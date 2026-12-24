use std::path::PathBuf;

use ferret::docker::{apply_container_stats, parse_container_rows};
use ferret::process::{ProcessSample, attribute};

#[test]
fn standalone_container_cannot_be_hidden_behind_an_idle_compose_project() {
    let context = parse_container_rows(&format!(
        "{}demo-api\t/opt/dev/demo-api\tdb\n{}\t\tstandalone-worker\n",
        id('a'),
        id('b')
    ));
    let source = attribute(
        &[ProcessSample {
            name: "fixture".into(),
            executable_path: None,
            pid: 200,
            start_time_seconds: 1,
            parent_pid: Some(1),
            owner_uid: Some(501),
            owner_is_current_user: true,
            cpu_percent: 100.0,
            gpu_percent: None,
            memory_bytes: 1024,
            disk_io: None,
            command: "com.apple.Virtualization.VirtualMachine".into(),
            cwd: None,
            run_time_seconds: 10,
            state: ferret::process::ProcessState::Active,
        }],
        &context,
    )
    .remove(0);

    assert!(!source.label.contains("demo-api"), "{}", source.label);
    assert_eq!(source.cpu_percent, 100.0);
    assert_eq!(source.confidence, "LIKELY");
    assert!(
        source
            .evidence
            .iter()
            .any(|e| e.contains("standalone-worker"))
    );
}

#[test]
fn groups_running_containers_by_compose_project() {
    let context = parse_container_rows(&format!(
        "{}demo-api\t/opt/dev/demo-api\tdb\n{}demo-api\t/opt/dev/demo-api\tstudio\n{}sample-web\t/opt/dev/sample-web\tapi\n",
        id('a'),
        id('b'),
        id('c')
    ));

    assert_eq!(context.projects.len(), 2);
    assert_eq!(context.projects[0].name, "demo-api");
    assert_eq!(context.projects[0].running_containers, 2);
    assert_eq!(
        context.projects[0].working_dir,
        Some(PathBuf::from("/opt/dev/demo-api"))
    );
    assert_eq!(context.projects[1].name, "sample-web");
    assert_eq!(context.projects[1].running_containers, 1);
}

fn id(value: char) -> String {
    format!("{}\t", value.to_string().repeat(64))
}

#[test]
fn busy_standalone_container_uses_its_own_exact_id_and_guest_cpu() {
    let mut context = parse_container_rows(&format!(
        "{}demo-api\t/private/project\tdb\n{}\t\tstandalone-worker\n",
        id('a'),
        id('b')
    ));
    apply_container_stats(
        &mut context,
        &format!("{}0.0%\n{}125.5%\n", id('a'), id('b')),
    );
    let evidence = ferret::docker::evidence(&context);
    let container_rows = evidence
        .iter()
        .filter(|e| e.starts_with("Container CPU "))
        .collect::<Vec<_>>();
    assert_eq!(
        container_rows[0].as_str(),
        "Container CPU 125.5% · standalone-worker"
    );
    assert_eq!(container_rows[1].as_str(), "Container CPU 0.0% · db");
    assert!(evidence.iter().any(|e| e.contains("guest activity")));
}

#[test]
fn missing_invalid_and_replaced_container_readings_are_unavailable_not_zero() {
    for raw in ["NaN%", "inf%", "-1%", "--", "broken", "1%\textra"] {
        let mut context = parse_container_rows(&format!("{}\t\tworker\n", id('a')));
        apply_container_stats(&mut context, &format!("{}{raw}\n", id('a')));
        assert_eq!(context.containers[0].cpu_percent, None, "{raw}");
        assert!(
            ferret::docker::evidence(&context)
                .iter()
                .any(|e| e.contains("CPU unavailable"))
        );
    }
    let mut context = parse_container_rows(&format!("{}\t\tworker\n", id('a')));
    apply_container_stats(&mut context, &format!("{}99%\n", id('b')));
    assert_eq!(context.containers[0].cpu_percent, None);
    apply_container_stats(&mut context, &format!("{}10%\n{}20%\n", id('a'), id('a')));
    assert_eq!(context.containers[0].cpu_percent, None);
}

#[test]
fn fresh_batch_does_not_reuse_a_missing_old_metric() {
    let mut context = parse_container_rows(&format!("{}\t\tworker\n", id('a')));
    apply_container_stats(&mut context, &format!("{}40%\n", id('a')));
    apply_container_stats(&mut context, "");
    assert_eq!(context.containers[0].cpu_percent, None);
}

#[test]
fn inventory_rejects_bad_identity_and_terminal_escape_names_and_deduplicates_ids() {
    let row = format!("{}project\t/private/project\tworker\n", id('a'));
    let context = parse_container_rows(&format!(
        "{row}{row}bad-id\t\t\tbad\n{}\t\tbad\x1b[31m\n",
        id('b')
    ));
    assert_eq!(context.containers.len(), 1);
    assert_eq!(context.projects[0].running_containers, 1);
}

#[test]
fn details_bound_container_rows_and_mark_omitted_inventory() {
    let input = ('a'..='f')
        .map(|c| format!("{}\t\tworker-{c}\n", id(c)))
        .collect::<String>();
    let context = parse_container_rows(&input);
    let evidence = ferret::docker::evidence(&context);
    assert_eq!(
        evidence
            .iter()
            .filter(|e| e.starts_with("Container CPU "))
            .count(),
        3
    );
    assert!(evidence.iter().any(|e| e.contains("3 of 6")));
}
