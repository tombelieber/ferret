#[derive(Debug, Clone, PartialEq)]
pub struct ThermalState {
    pub label: String,
    pub detail: String,
    pub source: &'static str,
}

#[cfg(target_os = "macos")]
pub fn collect() -> ThermalState {
    use objc2_foundation::NSProcessInfo;

    from_apple_state(NSProcessInfo::processInfo().thermalState().0)
}

#[cfg(not(target_os = "macos"))]
pub fn collect() -> ThermalState {
    ThermalState {
        label: "Unavailable".to_owned(),
        detail: "Ferret thermal monitoring currently requires macOS".to_owned(),
        source: "unavailable",
    }
}

fn from_apple_state(raw: isize) -> ThermalState {
    let (label, detail) = match raw {
        0 => ("Nominal", "macOS reports normal thermal conditions"),
        1 => ("Fair", "macOS reports elevated thermal pressure"),
        2 => ("Serious", "macOS recommends reducing sustained system work"),
        3 => ("Critical", "macOS reports critical thermal pressure"),
        _ => ("Unknown", "macOS returned an unrecognized thermal state"),
    };
    ThermalState {
        label: label.to_owned(),
        detail: detail.to_owned(),
        source: "ProcessInfo.thermalState",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_all_documented_apple_states() {
        assert_eq!(from_apple_state(0).label, "Nominal");
        assert_eq!(from_apple_state(1).label, "Fair");
        assert_eq!(from_apple_state(2).label, "Serious");
        assert_eq!(from_apple_state(3).label, "Critical");
    }
}
