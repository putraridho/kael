//! What the person's local settings hold besides folders: the allow rules, and the rest (hooks,
//! `env`, other rules). Codex's commands can write there without a question, so what turns up
//! after Codex began to work there counts only once the person says yes to it (`/hooks trust`).
//! Kael has what it knew before in [`Kept::known`]: each rule, and a hash of each other setting.

use std::path::Path;

use kael_shared::application::host::Host;
use kael_shared::domain::sha256;
use serde_json::{json, Map, Value};

use super::folders::{codex_could_write, Kept};
use crate::application::extension_hooks::trust::settings_preview;
use crate::domain::listing::NewSettings;
use crate::domain::settings_document::{local_settings_path, SettingsError, LOCAL_SETTINGS};

const RULE: &str = "rule\t";
const REST: &str = "rest\t";

/// The settings in one file.
enum Contents {
    /// Each allow rule, and each other setting but the folders with its name, those in
    /// `permissions` as `permissions.<name>`.
    Settings { rules: Vec<String>, rest: Vec<(String, Value)> },
    /// Nobody can tell what it holds.
    Broken,
}

impl Contents {
    /// `None` without a file.
    fn read(holder: &Path) -> Option<Self> {
        let bytes = std::fs::read(local_settings_path(holder)).ok()?;
        let Ok(text) = std::str::from_utf8(&bytes) else { return Some(Self::Broken) };
        let settings = match text.trim_start_matches('\u{feff}') {
            text if text.trim().is_empty() => Map::new(),
            text => match serde_json::from_str(text) {
                Ok(Value::Object(settings)) => settings,
                _ => return Some(Self::Broken),
            },
        };
        let (mut rules, mut rest) = (Vec::new(), Vec::new());
        for (name, value) in settings {
            match value {
                Value::Object(permissions) if name == "permissions" => {
                    for (name, value) in permissions {
                        let others = match (name.as_str(), value) {
                            ("allow" | "additionalDirectories", Value::Array(list)) => {
                                let (texts, others): (Vec<Value>, Vec<Value>) = list.into_iter().partition(Value::is_string);
                                if name == "allow" {
                                    rules.extend(texts.iter().filter_map(Value::as_str).map(String::from));
                                }
                                Some(Value::Array(others)).filter(|others| others.as_array().is_some_and(|others| !others.is_empty()))
                            }
                            (_, value) => Some(value),
                        };
                        rest.extend(others.map(|value| (format!("permissions.{name}"), value)));
                    }
                }
                value => rest.push((name, value)),
            }
        }
        Some(Self::Settings { rules, rest })
    }

    fn marks(&self) -> Vec<String> {
        match self {
            Self::Settings { rules, rest } => rules.iter().map(|rule| rule_mark(rule)).chain(rest.iter().map(rest_mark)).collect(),
            Self::Broken => Vec::new(),
        }
    }
}

fn rule_mark(rule: &str) -> String {
    format!("{RULE}{rule}")
}

fn rest_mark((name, value): &(String, Value)) -> String {
    format!("{REST}{name}\t{}", sha256::hex(value.to_string().as_bytes()))
}

/// Have `known` say this of what the file holds besides folders.
fn knows(kept: &mut Kept, marks: impl IntoIterator<Item = String>) {
    kept.known.retain(|known| !known.starts_with(RULE) && !known.starts_with(REST));
    kept.known.extend(marks);
}

/// Whether Codex could write the settings in `holder`, and Kael knows something that was in them
/// before. Then only what is new since is not the person's.
pub(super) fn has_known(host: &dyn Host, holder: &Path) -> bool {
    let kept = Kept::read(host, holder);
    kept.known.iter().any(|known| known.starts_with(RULE) || known.starts_with(REST)) && codex_could_write(host, &kept, holder, LOCAL_SETTINGS)
}

/// Remember all that the person's own local settings in `holder` hold, while Codex could not write
/// there.
pub(super) fn remember(host: &dyn Host, holder: &Path) {
    let Some(contents) = Contents::read(holder).filter(|contents| !matches!(contents, Contents::Broken)) else { return };
    let _ = Kept::change(host, holder, |kept| {
        if !codex_could_write(host, kept, holder, LOCAL_SETTINGS) {
            knows(kept, contents.marks());
        }
    });
}

/// What is new in the local settings in `holder` since Codex could write there.
pub(super) fn new_in(host: &dyn Host, holder: &Path) -> Option<NewSettings> {
    let contents = Contents::read(holder)?;
    let kept = Kept::read(host, holder);
    if !codex_could_write(host, &kept, holder, LOCAL_SETTINGS) {
        return None;
    }
    let mut new = NewSettings { holder: holder.to_path_buf(), file: local_settings_path(holder), is_broken: false, rules: Vec::new(), lines: Vec::new(), marks: Vec::new() };
    let Contents::Settings { rules, rest } = contents else { return Some(NewSettings { is_broken: true, marks: vec!["broken".into()], ..new }) };
    new.rules = rules.into_iter().filter(|rule| !kept.known.contains(&rule_mark(rule))).collect();
    new.marks.extend(new.rules.iter().map(|rule| rule_mark(rule)));
    new.lines.extend(new.rules.iter().map(|rule| ("permissions.allow".to_string(), rule.clone())));
    for setting in rest.into_iter().filter(|setting| !kept.known.contains(&rest_mark(setting))) {
        new.marks.push(rest_mark(&setting));
        let (name, value) = setting;
        let whole = match name.strip_prefix("permissions.") {
            Some(name) => json!({ "permissions": { name: value } }),
            None => json!({ name: value }),
        };
        new.lines.extend(settings_preview(whole.to_string().as_bytes()));
    }
    (!new.marks.is_empty()).then_some(new)
}

/// Forget what was taken out since, before Codex can write to the file again.
pub(super) fn remember_before_codex(host: &dyn Host, holder: &Path) {
    let now = match Contents::read(holder) {
        Some(Contents::Broken) => return,
        contents => contents.map(|contents| contents.marks()).unwrap_or_default(),
    };
    let _ = Kept::change(host, holder, |kept| {
        let still: Vec<String> = kept.known.iter().filter(|known| now.contains(known)).cloned().collect();
        knows(kept, still);
    });
}

/// Keep the person's yes to `new`, as it was then. A file that is broken gets none: it has to be
/// repaired.
pub(super) fn trust(host: &dyn Host, new: &NewSettings) -> Result<(), SettingsError> {
    Kept::change(host, &new.holder, |kept| kept.known.extend(new.marks.iter().filter(|_| !new.is_broken).cloned())).1
}

/// Remember that the person has `rules` in the file, or has them no more. Whether one was new. It
/// has to be kept only once Codex could write there.
pub(super) fn wrote(host: &dyn Host, holder: &Path, rules: &[String], there: bool) -> Result<bool, SettingsError> {
    let marks: Vec<String> = rules.iter().map(|rule| rule_mark(rule)).collect();
    let kept = Kept::read(host, holder);
    let matters = codex_could_write(host, &kept, holder, LOCAL_SETTINGS);
    let (_, saved) = Kept::change(host, holder, |kept| {
        if there {
            kept.known.extend(marks.iter().cloned());
        } else {
            kept.known.retain(|known| !marks.contains(known));
        }
    });
    if matters {
        saved?;
    }
    Ok(matters && there && marks.iter().any(|mark| !kept.known.contains(mark)))
}

/// Run `change`, which has Kael write other settings into the file. What was new before stays so,
/// also when `change` adds to it.
pub(super) fn while_kael_writes<T>(host: &dyn Host, holder: &Path, change: impl FnOnce() -> T) -> T {
    let name_of = |mark: &str| mark.strip_prefix(REST).and_then(|rest| rest.split_once('\t')).map(|(name, _)| name.to_string());
    let before = Contents::read(holder).map(|contents| contents.marks()).unwrap_or_default();
    let new: Vec<String> = new_in(host, holder).into_iter().flat_map(|new| new.marks).filter_map(|mark| name_of(&mark)).collect();
    let done = change();
    let after = Contents::read(holder).map(|contents| contents.marks()).unwrap_or_default();
    let written: Vec<String> = after.into_iter().filter(|mark| !before.contains(mark) && name_of(mark).is_some_and(|name| !new.contains(&name))).collect();
    let _ = Kept::change(host, holder, |kept| kept.known.extend(written.iter().cloned()));
    done
}
