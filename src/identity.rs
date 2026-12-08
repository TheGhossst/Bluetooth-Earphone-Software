/// True for the Nord Buds 3R. The 3 Pro name does not match.
pub(crate) fn is_nord_buds_3r(name: &str) -> bool {
    name.to_ascii_lowercase().contains("nord buds 3r")
}

/// Compare a MAC, a Windows device id, and the strings we persist for them.
pub(crate) fn same_device(candidate: &str, wanted: &str) -> bool {
    if candidate.eq_ignore_ascii_case(wanted) {
        return true;
    }
    let candidate_hex = hex_digits(candidate);
    let wanted_hex = hex_digits(wanted);
    if candidate_hex.len() >= 12 && wanted_hex.len() >= 12 {
        candidate_hex.contains(&wanted_hex) || wanted_hex.contains(&candidate_hex)
    } else {
        false
    }
}

fn hex_digits(value: &str) -> String {
    value
        .chars()
        .filter(|ch| ch.is_ascii_hexdigit())
        .map(|ch| ch.to_ascii_lowercase())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{is_nord_buds_3r, same_device};

    #[test]
    fn matches_mac_formats_and_device_ids() {
        assert!(same_device("AA:BB:CC:DD:EE:FF", "aa-bb-cc-dd-ee-ff"));
        assert!(same_device(
            r"BTHLEDevice#aabbccddeeff",
            "AA:BB:CC:DD:EE:FF"
        ));
        assert!(same_device(
            "AA:BB:CC:DD:EE:FF",
            r"BTHLEDevice#aabbccddeeff"
        ));
        assert!(!same_device("11:22:33:44:55:66", "AA:BB:CC:DD:EE:FF"));
        assert!(!same_device("ab", "cd"));
    }

    #[test]
    fn name_is_3r_and_not_the_pro() {
        assert!(is_nord_buds_3r("OnePlus Nord Buds 3R"));
        assert!(is_nord_buds_3r("nord buds 3r"));
        assert!(!is_nord_buds_3r("OnePlus Nord Buds 3 Pro"));
        assert!(!is_nord_buds_3r("Nord Buds 2"));
    }
}
