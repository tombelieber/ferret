use ferret::thermal;

#[test]
#[cfg(target_os = "macos")]
fn reports_the_live_apple_thermal_state() {
    let state = thermal::collect();

    assert!(["Nominal", "Fair", "Serious", "Critical"].contains(&state.label.as_str()));
    assert_eq!(state.source, "ProcessInfo.thermalState");
}
