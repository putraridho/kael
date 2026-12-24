//! Reading an on/off setting's text: the one place that says which words mean "off".

/// Whether a setting that is on by default was switched off: `off`, `0`, `false` or `no`,
/// in any case and with spaces around. Unset or any other text leaves it on.
pub fn switched_off(setting: Option<&str>) -> bool {
    setting.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "off" | "0" | "false" | "no"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_off_words_switch_a_setting_off() {
        for off in ["off", " OFF ", "0", "false", "No"] {
            assert!(switched_off(Some(off)), "{off}");
        }
        for on in [None, Some("on"), Some(""), Some("maybe"), Some("1")] {
            assert!(!switched_off(on), "{on:?}");
        }
    }
}
