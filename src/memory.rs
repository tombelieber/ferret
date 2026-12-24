const GIGABYTE: f64 = 1_000_000_000.0;
const GIBIBYTE: f64 = 1024.0 * 1024.0 * 1024.0;

/// Consumer-facing process memory. One unit keeps ranked rows comparable.
pub(crate) fn usage(bytes: u64) -> String {
    if bytes == 0 {
        "0 GB".to_owned()
    } else if (bytes as f64) < GIGABYTE / 10.0 {
        "<0.1 GB".to_owned()
    } else {
        let gigabytes = bytes as f64 / GIGABYTE;
        if gigabytes >= 100.0 {
            format!("{gigabytes:.0} GB")
        } else {
            format!("{gigabytes:.1} GB")
        }
    }
}

/// Installed Mac capacity, expressed the way consumer hardware is labelled.
pub(crate) fn capacity(bytes: u64) -> String {
    format!("{:.0} GB", bytes as f64 / GIBIBYTE)
}

pub(crate) fn share(bytes: u64, total_bytes: u64) -> Option<String> {
    if total_bytes == 0 {
        return None;
    }
    let percent = bytes as f64 / total_bytes as f64 * 100.0;
    Some(if bytes > 0 && percent < 1.0 {
        "Less than 1% of this Mac".to_owned()
    } else {
        format!("About {percent:.0}% of this Mac")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_process_usage_in_one_consumer_unit() {
        assert_eq!(usage(0), "0 GB");
        assert_eq!(usage(50_000_000), "<0.1 GB");
        assert_eq!(usage(830_600_000), "0.8 GB");
        assert_eq!(usage(1_700_000_000), "1.7 GB");
        assert_eq!(usage(125_000_000_000), "125 GB");
        assert!(
            [0, 50_000_000, 830_600_000, 1_700_000_000, 125_000_000_000]
                .into_iter()
                .all(|bytes| usage(bytes).chars().count() <= 7)
        );
    }

    #[test]
    fn explains_usage_against_the_installed_mac_memory() {
        let total = 128 * 1024 * 1024 * 1024;
        assert_eq!(capacity(total), "128 GB");
        assert_eq!(
            share(10_800_000_000, total).as_deref(),
            Some("About 8% of this Mac")
        );
        assert_eq!(
            share(402_000_000, total).as_deref(),
            Some("Less than 1% of this Mac")
        );
    }
}
