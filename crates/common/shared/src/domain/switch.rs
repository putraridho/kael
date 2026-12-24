//! Reading an on/off setting's text: the one place that says which words mean "off".

/// Whether a setting that is on by default was switched off: `off`, `0`, `false` or `no`,
/// in any case and with spaces around. Unset or any other text leaves it on.
pub fn switched_off(setting: Option<&str>) -> bool {
    setting.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "off" | "0" | "false" | "no"))
}

/// The value of a setting without the note after it, as in `0 # at home`, and without quotes.
pub fn without_note(value: &str) -> &str {
    let note = value.char_indices().find(|&(at, c)| c == '#' && (at == 0 || value[..at].ends_with(char::is_whitespace))).map_or(value.len(), |(at, _)| at);
    value[..note].trim().trim_matches(['"', '\''])
}

/// Whether `line` of a settings file, however it is written, is about local-only mode and doesn't
/// plainly say off. A line without a value isn't, nor one commented out in the way of another language.
pub fn means_local_only(line: &str) -> bool {
    let line = without_note(line);
    let value = line.rsplit(|c: char| !c.is_ascii_alphanumeric()).find(|word| !word.is_empty());
    squashed(line).contains("LOCALONLY") && !switched_off(value) && !line.ends_with('=') && ![";", "//"].iter().any(|start| line.starts_with(start))
}

/// `text` as it is known however its words are joined: `kael local-only` is `KAELLOCALONLY`. An older
/// `JEV_` name counts as its `KAEL_` one.
pub fn squashed(text: &str) -> String {
    let letters: String = text.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_uppercase()).collect();
    letters.strip_prefix("JEV").map(|rest| format!("KAEL{rest}")).unwrap_or(letters)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_about_local_only_mode_is_known_however_it_is_written() {
        for on in ["KAEL_LOCAL_ONLY=1", "local-only: on", "localonly on", "export JEV_LOCAL_ONLY=1", "local\u{2013}only on", "mode local-only", "KAEL_LOCAL_ONLY=\"on\" # not off"] {
            assert!(means_local_only(on), "{on}");
        }
        for not in ["KAEL_LOCAL_ONLY=0", "KAEL_LOCAL_ONLY=\"0\" # at home", "local-only\toff\t# at home", "; KAEL_LOCAL_ONLY=1", "// local-only on", "KAEL_BELL=on", "# KAEL_LOCAL_ONLY=1", "# turn on local-only mode here", "KAEL_LOCAL_ONLY=  # 1 keeps all here", "KAEL_LOCAL_ONLY=", "KAEL_LOCAL_ONLY=\"\""] {
            assert!(!means_local_only(not), "{not}");
        }
    }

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
